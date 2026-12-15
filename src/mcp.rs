use crate::labeler_api::{execute_staged_job, AppState};
use crate::preview;
use crate::printer::{resolved_colors, LabelRenderSpec};
use crate::state::{ink_color_hex, tape_color_hex, JobStatus, StagedJob, TapePreset, TapeProfile};
use base64::Engine;
use chrono::Utc;
use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, ServerCapabilities, ServerConfig},
    schemars, tool, tool_handler, tool_router, ErrorData as McpError, ServerHandler,
};
use serde::Deserialize;
use serde_json::json;

#[derive(Clone)]
pub struct PtouchMcpServer {
    app: AppState,
    tool_router: ToolRouter<Self>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SetLoadedTapeArgs {
    /// Physical tape width in mm (3.5, 6, 9, 12, 18, or 24)
    pub width_mm: f32,
    /// Tape background color name (e.g. White, Clear, Black, Yellow, Red, Blue, Green)
    pub bg_name: String,
    /// Optional hex background color (e.g. #fafaf7 or transparent)
    pub bg_color: Option<String>,
    /// Text/ink color name (Black, White, Red, Blue, or Gold)
    pub fg_name: String,
    /// Optional hex text color (e.g. #111111)
    pub fg_color: Option<String>,
    /// Optional Brother TZe cassette SKU (e.g. TZe-231)
    pub sku: Option<String>,
    /// Friendly name for this cassette profile
    pub name: Option<String>,
    /// Use live hardware-detected width when printer is connected (default true)
    pub use_hardware_width: Option<bool>,
    /// Also save this configuration as a reusable preset (default false)
    pub save_as_preset: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PreviewLabelArgs {
    /// Lines of text to print (up to 4 lines). May be omitted if qr_data or png_base64 is provided.
    #[serde(default)]
    pub lines: Vec<String>,
    /// Optional single text string (split on newlines if `lines` is empty)
    pub text: Option<String>,
    /// Font name passed to ptouch CLI (e.g. DejaVuSans, Helvetica, Arial)
    pub font: Option<String>,
    /// Optional explicit font size in points
    pub font_size: Option<u32>,
    /// Horizontal text alignment: left, center, or right
    pub align: Option<String>,
    /// Optional QR code payload (rendered cleanly beside any text lines)
    pub qr_data: Option<String>,
    /// Optional pre-rendered monochrome PNG (base64, optionally with data:image/png;base64, prefix)
    pub png_base64: Option<String>,
    /// Mirror horizontally (for reading through clear tape)
    #[serde(default)]
    pub mirror: bool,
    /// Add a cut mark
    #[serde(default)]
    pub cut_mark: bool,
    /// Skip final feed/cut after printing (chain mode)
    #[serde(default)]
    pub chain: bool,
    /// Cut before label
    #[serde(default)]
    pub precut: bool,
    /// Number of copies to print upon approval (1..50, default 1)
    pub copies: Option<u32>,
    /// Optional tape width override in mm (defaults to live/remembered tape width)
    pub width_mm_override: Option<f32>,
    /// Short human-readable summary of what this label is for
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct JobIdArgs {
    /// Job ID returned by preview_label
    pub job_id: String,
}

#[tool_router]
impl PtouchMcpServer {
    pub fn new(app: AppState) -> Self {
        Self {
            app,
            tool_router: Self::tool_router(),
        }
    }

    #[tool(description = "Get live Brother PT-2430PC hardware status (detected tape width, media type, readiness) merged with the remembered tape background/foreground colors, mismatch warning, and pending approval queue count.")]
    async fn get_printer_status(&self) -> Result<CallToolResult, McpError> {
        let st = self.app.store.read().await;
        let hw = self.app.printer.query_status(&st.active_tape).await;
        let (bg_name, bg_hex, fg_name, fg_hex) = resolved_colors(&hw, &st.active_tape);
        let pending_jobs = st
            .jobs
            .iter()
            .filter(|j| j.status == JobStatus::Pending)
            .count();

        let payload = json!({
            "printer": hw,
            "remembered_tape": {
                "width_mm": st.active_tape.width_mm,
                "effective_width_mm": hw.effective_width_mm,
                "use_hardware_width": st.active_tape.use_hardware_width,
                "bg_name": bg_name,
                "bg_color": bg_hex,
                "fg_name": fg_name,
                "fg_color": fg_hex,
                "sku": st.active_tape.sku,
                "name": st.active_tape.name,
                "updated_at": st.active_tape.updated_at,
            },
            "require_web_approval": st.require_web_approval,
            "pending_jobs": pending_jobs,
            "web_ui_url": self.app.config.resolved_public_url(),
        });

        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&payload).unwrap_or_default(),
        )]))
    }

    #[tool(description = "List all saved Brother TZe tape cassette presets (width, background color, foreground color, SKU).")]
    async fn list_tape_presets(&self) -> Result<CallToolResult, McpError> {
        let st = self.app.store.read().await;
        let payload = json!({
            "active_tape": st.active_tape,
            "presets": st.presets,
        });
        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&payload).unwrap_or_default(),
        )]))
    }

    #[tool(description = "Update and remember the currently loaded tape cassette profile (width, background color, foreground color, optional SKU/preset) so label previews match the physical tape.")]
    async fn set_loaded_tape(
        &self,
        Parameters(args): Parameters<SetLoadedTapeArgs>,
    ) -> Result<CallToolResult, McpError> {
        if ![3.5, 6.0, 9.0, 12.0, 18.0, 24.0]
            .iter()
            .any(|&w| (args.width_mm - w).abs() < 0.05)
        {
            return Err(McpError::invalid_params(
                "width_mm must be one of 3.5, 6, 9, 12, 18, 24",
                None,
            ));
        }

        let bg_color = args
            .bg_color
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| tape_color_hex(&args.bg_name).to_string());
        let fg_color = args
            .fg_color
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| ink_color_hex(&args.fg_name).to_string());
        let name = args
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("{} on {}", args.fg_name.trim(), args.bg_name.trim()));
        let sku = args
            .sku
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let profile = TapeProfile {
            width_mm: args.width_mm,
            use_hardware_width: args.use_hardware_width.unwrap_or(true),
            bg_color: bg_color.clone(),
            bg_name: args.bg_name.trim().to_string(),
            fg_color: fg_color.clone(),
            fg_name: args.fg_name.trim().to_string(),
            media_type: "Laminated tape".to_string(),
            sku: sku.clone(),
            name: name.clone(),
            updated_at: Utc::now(),
        };

        let save_preset = args.save_as_preset.unwrap_or(false);
        self.app
            .store
            .mutate(|s| {
                s.active_tape = profile.clone();
                if save_preset {
                    s.presets.push(TapePreset {
                        id: format!("custom-{}", uuid::Uuid::new_v4().simple()),
                        name,
                        sku,
                        width_mm: args.width_mm,
                        bg_color,
                        bg_name: args.bg_name.trim().to_string(),
                        fg_color,
                        fg_name: args.fg_name.trim().to_string(),
                        media_type: "Laminated tape".to_string(),
                    });
                }
            })
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;

        let hw = self.app.printer.query_status(&profile).await;
        let payload = json!({
            "saved": profile,
            "hardware": hw,
        });
        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&payload).unwrap_or_default(),
        )]))
    }

    #[tool(description = "Lay out and render a label preview WITHOUT printing. Stages a pending job with an ID and returns a realistic PNG image using the current tape's width and remembered background/foreground colors. Always show the preview to the user and ask for confirmation before calling print_label.")]
    async fn preview_label(
        &self,
        Parameters(args): Parameters<PreviewLabelArgs>,
    ) -> Result<CallToolResult, McpError> {
        let st = self.app.store.read().await;
        let hw = self.app.printer.query_status(&st.active_tape).await;
        let effective_width = args.width_mm_override.unwrap_or(hw.effective_width_mm);
        let (bg_name, bg_hex, fg_name, fg_hex) = resolved_colors(&hw, &st.active_tape);

        let mut lines = args.lines;
        if lines.is_empty() {
            if let Some(txt) = &args.text {
                lines = txt.lines().map(|l| l.to_string()).collect();
            }
        }

        let png_bytes = if let Some(raw_b64) = &args.png_base64 {
            let trimmed = raw_b64
                .trim()
                .strip_prefix("data:image/png;base64,")
                .unwrap_or(raw_b64.trim());
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(trimmed)
                .map_err(|e| McpError::invalid_params(format!("invalid png_base64: {e}"), None))?;
            Some(decoded)
        } else {
            None
        };

        let job_id = format!("job_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let job_dir = self.app.store.job_dir(&job_id);
        std::fs::create_dir_all(&job_dir)
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;

        let print_png = self.app.store.job_print_png(&job_id);
        let preview_png = self.app.store.job_preview_png(&job_id);

        let spec = LabelRenderSpec {
            lines: lines.clone(),
            font: args.font,
            size: args.font_size,
            align: args.align,
            qr_data: args.qr_data.clone(),
            cut_mark: args.cut_mark,
            pad_px: None,
            mirror: args.mirror,
            png_bytes,
        };

        let (w_px, h_px) = self
            .app
            .printer
            .render_to_png(&spec, effective_width, &print_png)
            .await
            .map_err(|e| {
                let _ = std::fs::remove_dir_all(&job_dir);
                McpError::invalid_params(e.to_string(), None)
            })?;

        preview::compose_tape_preview(
            &print_png,
            &preview_png,
            effective_width,
            &bg_hex,
            &bg_name,
            &fg_hex,
        )
        .map_err(|e| {
            let _ = std::fs::remove_dir_all(&job_dir);
            McpError::internal_error(e.to_string(), None)
        })?;

        let preview_bytes = std::fs::read(&preview_png)
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        let preview_b64 = base64::engine::general_purpose::STANDARD.encode(&preview_bytes);

        let length_mm = ((w_px as f32 / 180.0 * 25.4) * 10.0).round() / 10.0;
        let copies = args.copies.unwrap_or(1).clamp(1, 50);
        let description = args
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                if !lines.is_empty() {
                    lines.join(" / ")
                } else if let Some(qr) = &args.qr_data {
                    format!("QR: {qr}")
                } else {
                    "Custom PNG label".to_string()
                }
            });

        let mut tape_snapshot = st.active_tape.clone();
        tape_snapshot.width_mm = effective_width;
        tape_snapshot.bg_name = bg_name.clone();
        tape_snapshot.bg_color = bg_hex;
        tape_snapshot.fg_name = fg_name.clone();
        tape_snapshot.fg_color = fg_hex;

        let staged = StagedJob {
            id: job_id.clone(),
            created_at: Utc::now(),
            printed_at: None,
            description: description.clone(),
            width_mm: effective_width,
            length_mm,
            width_px: w_px,
            height_px: h_px,
            copies,
            chain: args.chain,
            precut: args.precut,
            mirror: args.mirror,
            tape_snapshot,
            status: JobStatus::Pending,
        };

        self.app
            .store
            .mutate(|s| {
                s.jobs.push(staged.clone());
            })
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;

        let queue_url = format!("{}/?queue=1", self.app.config.resolved_public_url());
        let mismatch_note = if hw.width_mismatch {
            format!(
                "\nWARNING: Hardware detected {:?}mm tape while remembered colors were saved for {}mm.",
                hw.hardware_width_mm, st.active_tape.width_mm
            )
        } else {
            String::new()
        };
        let approval_note = if st.require_web_approval {
            format!("Web UI approval mode is ON. Ask the user to review and click 'Approve & Print' at {queue_url}")
        } else {
            "Show this preview to the user and ask for confirmation before calling `print_label` with this `job_id`.".to_string()
        };

        let summary = format!(
            "Staged label preview.\njob_id: {job_id}\ndescription: {description}\ndimensions: {effective_width} mm × {length_mm} mm ({w_px}×{h_px} px @ 180 DPI)\ntape: {fg_name} on {bg_name}\ncopies: {copies}\nweb_queue_url: {queue_url}{mismatch_note}\n\n{approval_note}"
        );

        Ok(CallToolResult::success(vec![
            ContentBlock::text(summary),
            ContentBlock::image(preview_b64, "image/png"),
        ]))
    }

    #[tool(description = "Print a previously previewed and user-approved staged label job by its job_id. Respects the server's require_web_approval safety setting.")]
    async fn print_label(
        &self,
        Parameters(args): Parameters<JobIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        let st = self.app.store.read().await;
        if st.require_web_approval {
            let queue_url = format!("{}/?queue=1", self.app.config.resolved_public_url());
            return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                "Direct MCP printing is disabled because `require_web_approval` is enabled. Ask the user to click 'Approve & Print' for job `{}` in the Web UI: {}",
                args.job_id, queue_url
            ))]));
        }
        drop(st);

        match execute_staged_job(&self.app, &args.job_id).await {
            Ok(job) => Ok(CallToolResult::success(vec![ContentBlock::text(format!(
                "Printed job `{}` ({}): {} mm × {} mm, {} copy/copies.",
                job.id, job.description, job.width_mm, job.length_mm, job.copies
            ))])),
            Err((_status, msg)) => Ok(CallToolResult::error(vec![ContentBlock::text(msg)])),
        }
    }

    #[tool(description = "List all pending staged label jobs waiting for approval/printing.")]
    async fn list_pending_jobs(&self) -> Result<CallToolResult, McpError> {
        let st = self.app.store.read().await;
        let base_url = self.app.config.resolved_public_url();
        let pending: Vec<_> = st
            .jobs
            .iter()
            .filter(|j| j.status == JobStatus::Pending)
            .map(|j| {
                json!({
                    "job_id": j.id,
                    "description": j.description,
                    "width_mm": j.width_mm,
                    "length_mm": j.length_mm,
                    "copies": j.copies,
                    "created_at": j.created_at,
                    "preview_url": format!("{base_url}/api/ptouch-server/jobs/{}/preview.png", j.id),
                })
            })
            .collect();
        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&json!({
                "require_web_approval": st.require_web_approval,
                "pending_jobs": pending
            }))
            .unwrap_or_default(),
        )]))
    }

    #[tool(description = "Cancel a pending staged label job by its job_id.")]
    async fn cancel_job(
        &self,
        Parameters(args): Parameters<JobIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        let updated = self
            .app
            .store
            .mutate(|s| {
                if let Some(job) = s.jobs.iter_mut().find(|j| j.id == args.job_id) {
                    if job.status == JobStatus::Pending {
                        job.status = JobStatus::Cancelled;
                        return true;
                    }
                }
                false
            })
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;

        if updated {
            Ok(CallToolResult::success(vec![ContentBlock::text(format!(
                "Cancelled job `{}`.",
                args.job_id
            ))]))
        } else {
            Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                "Pending job `{}` not found.",
                args.job_id
            ))]))
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for PtouchMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_instructions(
            "Brother PT-2430PC label printer server. Always call `get_printer_status` or `preview_label` before printing. Show the preview PNG to the user and confirm before calling `print_label`.",
        )
    }
}
