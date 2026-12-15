mod config;
mod labeler_api;
mod mcp;
mod preview;
mod printer;
mod security;
mod state;

use crate::config::Config;
use crate::labeler_api::{
    api_php_handler, approve_job, delete_preset, get_job_preview, get_settings, get_tape,
    health_route, list_jobs, post_preset, put_settings, put_tape, reject_job, AppState,
};
use crate::mcp::PtouchMcpServer;
use crate::printer::PrinterService;
use crate::security::{security_middleware, SecurityConfig};
use crate::state::StateStore;
use anyhow::Result;
use axum::{
    body::Body,
    extract::State,
    http::{header, StatusCode},
    middleware,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Router,
};
use clap::Parser;
use rmcp::transport::streamable_http_server::{
    session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
};
use std::sync::Arc;
use tower_http::services::ServeDir;
use tracing_subscriber::EnvFilter;

pub fn build_router(app_state: AppState) -> Router {
    let sec_cfg = SecurityConfig {
        api_token: app_state.config.token.clone(),
    };

    let mcp_state = app_state.clone();
    let mcp_service = StreamableHttpService::new(
        move || Ok(PtouchMcpServer::new(mcp_state.clone())),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default().disable_allowed_hosts(),
    );

    let web_dir = app_state.config.resolved_web_dir();
    let static_files = ServeDir::new(web_dir).append_index_html_on_directories(true);

    Router::new()
        .route("/", get(serve_index))
        .route("/index.html", get(serve_index))
        .route("/sw.js", get(serve_sw))
        .route("/ptouch-server-addon.js", get(serve_addon_js))
        .route("/ptouch-server-addon.css", get(serve_addon_css))
        .route("/health", get(health_route))
        .route("/api.php", get(api_php_handler).post(api_php_handler))
        .route("/api/ptouch-server/tape", get(get_tape).put(put_tape))
        .route("/api/ptouch-server/presets", post(post_preset))
        .route("/api/ptouch-server/presets/{id}", delete(delete_preset))
        .route("/api/ptouch-server/jobs", get(list_jobs))
        .route("/api/ptouch-server/jobs/{id}/preview.png", get(get_job_preview))
        .route("/api/ptouch-server/jobs/{id}/approve", post(approve_job))
        .route("/api/ptouch-server/jobs/{id}/reject", post(reject_job))
        .route("/api/ptouch-server/settings", get(get_settings).put(put_settings))
        .nest_service("/mcp", mcp_service)
        .fallback_service(static_files)
        .layer(middleware::from_fn_with_state(sec_cfg, security_middleware))
        .with_state(app_state)
}

async fn serve_index(State(app): State<AppState>) -> Response {
    let path = app.config.resolved_web_dir().join("index.html");
    let Ok(mut html) = std::fs::read_to_string(&path) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "Labeler Web UI assets not found. Run: git submodule update --init --recursive",
        )
            .into_response();
    };
    if !html.contains("ptouch-server-addon.js") {
        let injection = "<link rel=\"stylesheet\" href=\"ptouch-server-addon.css\">\n  <script src=\"ptouch-server-addon.js\"></script>\n  ";
        let marker = "<script type=\"module\" src=\"js/main.js\"></script>";
        if let Some(idx) = html.find(marker) {
            html.insert_str(idx, injection);
        } else if let Some(idx) = html.find("</head>") {
            html.insert_str(idx, injection);
        }
    }
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from(html),
    )
        .into_response()
}

async fn serve_sw(State(app): State<AppState>) -> Response {
    let path = app.config.resolved_web_dir().join("sw.js");
    let Ok(mut js) = std::fs::read_to_string(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !js.contains("url.pathname.startsWith('/api/')") {
        let marker = "url.pathname.endsWith('/api.php')";
        if let Some(idx) = js.find(marker) {
            let end = idx + marker.len();
            js.insert_str(
                end,
                " || url.pathname.starts_with_fix",
            );
        }
    }
    js = js.replace(
        " || url.pathname.starts_with_fix",
        " || url.pathname.startsWith('/api/') || url.pathname === '/mcp'",
    );
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from(js),
    )
        .into_response()
}

async fn serve_addon_js(State(app): State<AppState>) -> Response {
    serve_addon_file(&app, "ptouch-server-addon.js", "application/javascript; charset=utf-8")
}

async fn serve_addon_css(State(app): State<AppState>) -> Response {
    serve_addon_file(&app, "ptouch-server-addon.css", "text/css; charset=utf-8")
}

fn serve_addon_file(app: &AppState, name: &str, content_type: &'static str) -> Response {
    let path = app.config.resolved_addon_dir().join(name);
    let Ok(bytes) = std::fs::read(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from(bytes),
    )
        .into_response()
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cfg = Config::parse();
    let data_dir = cfg.resolved_data_dir();
    let web_dir = cfg.resolved_web_dir();
    let addon_dir = cfg.resolved_addon_dir();
    let fonts_dir = cfg.resolved_fonts_dir();

    tracing::info!(
        bind = %cfg.bind,
        data_dir = %data_dir.display(),
        web_dir = %web_dir.display(),
        addon_dir = %addon_dir.display(),
        fonts_dir = %fonts_dir.display(),
        ptouch_bin = %cfg.ptouch_bin,
        mock = cfg.mock,
        auth_enabled = cfg.token.as_ref().map(|t| !t.is_empty()).unwrap_or(false),
        "starting ptouch-server"
    );

    let store = StateStore::load_or_init(data_dir)?;
    let printer = PrinterService::new(cfg.ptouch_bin.clone(), cfg.mock);
    let app_state = AppState {
        config: cfg.clone(),
        store,
        printer,
    };

    let router = build_router(app_state);
    let listener = tokio::net::TcpListener::bind(cfg.bind).await?;
    tracing::info!(
        "Web UI: http://{} | MCP: http://{}/mcp",
        cfg.bind,
        cfg.bind
    );

    axum::serve(listener, router).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use base64::Engine;
    use http_body_util::BodyExt;
    use image::{ImageBuffer, ImageFormat, Rgba};
    use serde_json::{json, Value};
    use std::io::Cursor;
    use tempfile::tempdir;
    use tower::ServiceExt;

    fn test_app(dir: &std::path::Path, token: Option<&str>) -> Router {
        let cfg = Config {
            bind: "127.0.0.1:8080".parse().unwrap(),
            public_url: Some("http://127.0.0.1:8080".to_string()),
            token: token.map(str::to_string),
            ptouch_bin: "ptouch".to_string(),
            data_dir: Some(dir.to_path_buf()),
            web_dir: Some(std::path::PathBuf::from("vendor/labeler/public")),
            addon_dir: Some(std::path::PathBuf::from("addon")),
            fonts_dir: Some(std::path::PathBuf::from("vendor/labeler/fonts")),
            mock: true,
        };
        let store = StateStore::load_or_init(dir.to_path_buf()).unwrap();
        let printer = PrinterService::new(cfg.ptouch_bin.clone(), cfg.mock);
        build_router(AppState {
            config: cfg,
            store,
            printer,
        })
    }

    async fn json_body(res: axum::response::Response) -> Value {
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    /// Parses either plain JSON or SSE `data: {...}` MCP Streamable HTTP response body.
    async fn mcp_json_body(res: axum::response::Response) -> Value {
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&bytes);
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            return v;
        }
        for line in text.lines() {
            if let Some(payload) = line.strip_prefix("data:") {
                let trimmed = payload.trim();
                if !trimmed.is_empty() {
                    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                        return v;
                    }
                }
            }
        }
        panic!("unexpected MCP response payload: {text}");
    }

    fn tiny_label_png_b64() -> String {
        let mut img: image::RgbaImage =
            ImageBuffer::from_pixel(40, 32, Rgba([255, 255, 255, 255]));
        for x in 5..35 {
            img.put_pixel(x, 16, Rgba([0, 0, 0, 255]));
        }
        let mut buf = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut buf, ImageFormat::Png)
            .unwrap();
        base64::engine::general_purpose::STANDARD.encode(buf.into_inner())
    }

    #[tokio::test]
    async fn labeler_api_tape_presets_and_security() {
        let dir = tempdir().unwrap();
        let app = test_app(dir.path(), None);

        // Index + injected addon + sw.js
        let res = app
            .clone()
            .oneshot(Request::get("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let html = String::from_utf8(
            res.into_body().collect().await.unwrap().to_bytes().to_vec(),
        )
        .unwrap();
        assert!(html.contains("ptouch-server-addon.js"));
        assert!(html.contains("ptouch-server-addon.css"));

        let res = app
            .clone()
            .oneshot(
                Request::get("/ptouch-server-addon.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(Request::get("/sw.js").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let sw = String::from_utf8(
            res.into_body().collect().await.unwrap().to_bytes().to_vec(),
        )
        .unwrap();
        assert!(sw.contains("url.pathname.startsWith('/api/')"));
        assert!(sw.contains("url.pathname === '/mcp'"));

        // Health
        let res = app
            .clone()
            .oneshot(Request::get("/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(json_body(res).await["ok"], true);

        let res = app
            .clone()
            .oneshot(
                Request::get("/api.php?action=health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(json_body(res).await["ok"], true);

        // Status reflects default White/Black tape
        let res = app
            .clone()
            .oneshot(
                Request::get("/api.php?action=status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let status_json = json_body(res).await;
        assert_eq!(status_json["printer"]["model"], "PT-2430PC");
        assert_eq!(status_json["printer"]["tape_color"]["name"], "White");
        assert_eq!(status_json["printer"]["text_color"]["name"], "Black");

        // Update remembered tape via /api/ptouch-server/tape
        let res = app
            .clone()
            .oneshot(
                Request::put("/api/ptouch-server/tape")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "width_mm": 12.0,
                            "use_hardware_width": true,
                            "bg_name": "Yellow",
                            "fg_name": "Black",
                            "sku": "TZe-631",
                            "name": "Yellow Caution",
                            "save_as_preset": false
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // Status immediately reflects Yellow bg
        let res = app
            .clone()
            .oneshot(
                Request::get("/api.php?action=status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(json_body(res).await["printer"]["tape_color"]["name"], "Yellow");

        // Presets create + delete
        let res = app
            .clone()
            .oneshot(
                Request::post("/api/ptouch-server/presets")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "name": "My Red Tape",
                            "sku": "TZe-431",
                            "width_mm": 12.0,
                            "bg_name": "Red",
                            "fg_name": "Black"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let preset_id = json_body(res).await["preset"]["id"].as_str().unwrap().to_string();

        let res = app
            .clone()
            .oneshot(
                Request::delete(format!("/api/ptouch-server/presets/{preset_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // Labeler print + log
        let res = app
            .clone()
            .oneshot(
                Request::post("/api.php?action=print")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "png": tiny_label_png_b64(),
                            "copies": 1
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(json_body(res).await["ok"], true);

        let res = app
            .clone()
            .oneshot(
                Request::get("/api.php?action=log")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let log_json = json_body(res).await;
        assert_eq!(log_json["entries"].as_array().unwrap().len(), 1);

        // Cross-origin rejection
        let res = app
            .clone()
            .oneshot(
                Request::put("/api/ptouch-server/settings")
                    .header(header::HOST, "127.0.0.1:8080")
                    .header(header::ORIGIN, "https://evil.example")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(json!({ "require_web_approval": true }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        // Token auth checks
        let auth_dir = tempdir().unwrap();
        let auth_app = test_app(auth_dir.path(), Some("secret-token"));
        let res = auth_app
            .clone()
            .oneshot(
                Request::get("/api/ptouch-server/tape")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        let res = auth_app
            .clone()
            .oneshot(
                Request::get("/api/ptouch-server/tape")
                    .header(header::AUTHORIZATION, "Bearer secret-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn mcp_streamable_http_preview_and_approval_flow() {
        let dir = tempdir().unwrap();
        let app = test_app(dir.path(), None);

        async fn mcp_post(app: &Router, session_id: Option<&str>, body: Value) -> axum::response::Response {
            let mut builder = Request::post("/mcp")
                .header(header::HOST, "127.0.0.1:8080")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, "application/json, text/event-stream");
            if let Some(sid) = session_id {
                builder = builder.header("mcp-session-id", sid);
            }
            app.clone()
                .oneshot(builder.body(Body::from(body.to_string())).unwrap())
                .await
                .unwrap()
        }

        // 1. Initialize MCP session
        let init_res = mcp_post(
            &app,
            None,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-03-26",
                    "capabilities": {},
                    "clientInfo": { "name": "test-client", "version": "1.0" }
                }
            }),
        )
        .await;
        assert_eq!(init_res.status(), StatusCode::OK);
        let session_id = init_res
            .headers()
            .get("mcp-session-id")
            .expect("mcp-session-id header")
            .to_str()
            .unwrap()
            .to_string();

        // 2. notifications/initialized
        let notif_res = mcp_post(
            &app,
            Some(&session_id),
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized"
            }),
        )
        .await;
        assert!(notif_res.status().is_success());

        // 3. tools/list
        let list_res = mcp_post(
            &app,
            Some(&session_id),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/list",
                "params": {}
            }),
        )
        .await;
        assert_eq!(list_res.status(), StatusCode::OK);
        let list_json = mcp_json_body(list_res).await;
        let tool_names: Vec<&str> = list_json["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        for expected in [
            "get_printer_status",
            "list_tape_presets",
            "set_loaded_tape",
            "preview_label",
            "print_label",
            "list_pending_jobs",
            "cancel_job",
        ] {
            assert!(tool_names.contains(&expected), "missing tool {expected}");
        }

        // 4. set_loaded_tape -> White on Black
        let tape_res = mcp_post(
            &app,
            Some(&session_id),
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "set_loaded_tape",
                    "arguments": {
                        "width_mm": 12.0,
                        "bg_name": "Black",
                        "fg_name": "White",
                        "sku": "TZe-335"
                    }
                }
            }),
        )
        .await;
        assert_eq!(tape_res.status(), StatusCode::OK);

        // 5. preview_label (QR-only so no external ptouch binary needed inside unit test)
        let preview_res = mcp_post(
            &app,
            Some(&session_id),
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "preview_label",
                    "arguments": {
                        "qr_data": "https://example.org/asset/42",
                        "description": "Asset #42 QR"
                    }
                }
            }),
        )
        .await;
        assert_eq!(preview_res.status(), StatusCode::OK);
        let prev_json = mcp_json_body(preview_res).await;
        let content = prev_json["result"]["content"].as_array().unwrap();
        let text_block = content[0]["text"].as_str().unwrap();
        assert_eq!(content[1]["type"], "image");
        assert_eq!(content[1]["mimeType"], "image/png");
        assert!(!content[1]["data"].as_str().unwrap().is_empty());

        let job_id = text_block
            .lines()
            .find_map(|l| l.strip_prefix("job_id: "))
            .unwrap()
            .trim()
            .to_string();

        // Preview PNG endpoint serves the staged image
        let img_res = app
            .clone()
            .oneshot(
                Request::get(format!("/api/ptouch-server/jobs/{job_id}/preview.png"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(img_res.status(), StatusCode::OK);

        // 6. Enable require_web_approval -> MCP print_label must refuse
        let set_res = app
            .clone()
            .oneshot(
                Request::put("/api/ptouch-server/settings")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(json!({ "require_web_approval": true }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(set_res.status(), StatusCode::OK);

        let blocked_print = mcp_post(
            &app,
            Some(&session_id),
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "print_label",
                    "arguments": { "job_id": job_id }
                }
            }),
        )
        .await;
        let blocked_json = mcp_json_body(blocked_print).await;
        assert_eq!(blocked_json["result"]["isError"], true);

        // 7. Disable require_web_approval -> MCP print_label succeeds in mock mode
        let _ = app
            .clone()
            .oneshot(
                Request::put("/api/ptouch-server/settings")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(json!({ "require_web_approval": false }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        let ok_print = mcp_post(
            &app,
            Some(&session_id),
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "print_label",
                    "arguments": { "job_id": job_id }
                }
            }),
        )
        .await;
        let ok_json = mcp_json_body(ok_print).await;
        assert_ne!(ok_json["result"]["isError"], true);

        // 8. Stage another job and test Web UI approve + reject endpoints
        let prev2 = mcp_post(
            &app,
            Some(&session_id),
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "preview_label",
                    "arguments": { "png_base64": tiny_label_png_b64(), "description": "Web approve test" }
                }
            }),
        )
        .await;
        let prev2_json = mcp_json_body(prev2).await;
        let job2_id = prev2_json["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .lines()
            .find_map(|l| l.strip_prefix("job_id: "))
            .unwrap()
            .trim()
            .to_string();

        let approve_res = app
            .clone()
            .oneshot(
                Request::post(format!("/api/ptouch-server/jobs/{job2_id}/approve"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(approve_res.status(), StatusCode::OK);
        assert_eq!(json_body(approve_res).await["job"]["status"], "printed");

        // Stage a third job and reject it
        let prev3 = mcp_post(
            &app,
            Some(&session_id),
            json!({
                "jsonrpc": "2.0",
                "id": 8,
                "method": "tools/call",
                "params": {
                    "name": "preview_label",
                    "arguments": { "png_base64": tiny_label_png_b64(), "description": "Reject test" }
                }
            }),
        )
        .await;
        let prev3_json = mcp_json_body(prev3).await;
        let job3_id = prev3_json["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .lines()
            .find_map(|l| l.strip_prefix("job_id: "))
            .unwrap()
            .trim()
            .to_string();

        let reject_res = app
            .clone()
            .oneshot(
                Request::post(format!("/api/ptouch-server/jobs/{job3_id}/reject"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(reject_res.status(), StatusCode::OK);
        assert_eq!(json_body(reject_res).await["job"]["status"], "cancelled");
    }
}
