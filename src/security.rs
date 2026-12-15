use axum::{
    extract::{Request, State},
    http::{header, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

#[derive(Clone, Default)]
pub struct SecurityConfig {
    pub api_token: Option<String>,
}

pub async fn security_middleware(
    State(cfg): State<SecurityConfig>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    let query = req.uri().query().unwrap_or("");

    let is_mcp = path == "/mcp" || path.starts_with("/mcp/");
    let is_api = path == "/api.php" || path.starts_with("/api/ptouch-server");

    if !is_mcp && !is_api {
        return next.run(req).await;
    }

    // 1. Origin validation against Host on mutating requests and all /mcp calls
    let requires_origin_check = is_mcp || !matches!(method, Method::GET | Method::HEAD);
    if requires_origin_check {
        if let Some(origin_val) = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
            let host_val = req
                .headers()
                .get(header::HOST)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            if !origin_matches_host(origin_val, host_val) {
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "cross-origin request rejected" })),
                )
                    .into_response();
            }
        }
    }

    // 2. Optional Bearer / X-Labeler-Token authentication
    if let Some(expected) = cfg.api_token.as_deref().filter(|t| !t.is_empty()) {
        let is_health = path == "/api.php" && query.contains("action=health");
        if !is_health {
            let auth_header = req
                .headers()
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| {
                    let trimmed = v.trim();
                    trimmed
                        .strip_prefix("Bearer ")
                        .or_else(|| trimmed.strip_prefix("bearer "))
                        .map(str::trim)
                });
            let alt_header = req
                .headers()
                .get("x-labeler-token")
                .and_then(|v| v.to_str().ok())
                .map(str::trim);

            let authorized = auth_header
                .map(|t| constant_time_eq(t.as_bytes(), expected.as_bytes()))
                .unwrap_or(false)
                || alt_header
                    .map(|t| constant_time_eq(t.as_bytes(), expected.as_bytes()))
                    .unwrap_or(false);

            if !authorized {
                return (
                    StatusCode::UNAUTHORIZED,
                    [(header::WWW_AUTHENTICATE, "Bearer")],
                    Json(json!({ "error": "access token missing or wrong" })),
                )
                    .into_response();
            }
        }
    }

    next.run(req).await
}

fn origin_matches_host(origin: &str, host: &str) -> bool {
    let origin_authority = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
        .unwrap_or(origin)
        .split('/')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let host_authority = host.trim().to_ascii_lowercase();

    if origin_authority.is_empty() || host_authority.is_empty() {
        return false;
    }
    if origin_authority == host_authority {
        return true;
    }

    // Allow localhost <-> 127.0.0.1 <-> [::1] on the same port
    let (o_host, o_port) = split_authority(&origin_authority);
    let (h_host, h_port) = split_authority(&host_authority);
    is_loopback(o_host) && is_loopback(h_host) && o_port == h_port
}

fn split_authority(authority: &str) -> (&str, Option<&str>) {
    if let Some(rest) = authority.strip_prefix('[') {
        if let Some((ip, after)) = rest.split_once(']') {
            let port = after.strip_prefix(':');
            return (ip, port);
        }
    }
    if let Some((h, p)) = authority.rsplit_once(':') {
        (h, Some(p))
    } else {
        (authority, None)
    }
}

fn is_loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_checks_same_host_and_loopback() {
        assert!(origin_matches_host("http://127.0.0.1:8080", "127.0.0.1:8080"));
        assert!(origin_matches_host("http://localhost:8080", "127.0.0.1:8080"));
        assert!(origin_matches_host("http://mac-mini.local:8080", "mac-mini.local:8080"));
        assert!(!origin_matches_host("https://evil.example", "127.0.0.1:8080"));
        assert!(!origin_matches_host("http://localhost:3000", "127.0.0.1:8080"));
    }
}
