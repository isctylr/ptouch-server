use crate::preview;
use crate::state::{ink_color_hex, tape_color_hex, TapeProfile};
use anyhow::{Context, Result};
use serde::Serialize;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::process::Command;
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
pub struct HardwareStatus {
    pub connected: bool,
    pub ready: bool,
    pub model: Option<String>,
    pub hardware_width_mm: Option<f32>,
    pub effective_width_mm: f32,
    pub tape_px: u32,
    pub max_px: u32,
    pub dpi: u32,
    pub hardware_media_type: Option<String>,
    pub hardware_tape_color: Option<String>,
    pub hardware_text_color: Option<String>,
    pub width_mismatch: bool,
    pub errors: Vec<String>,
    pub message: String,
    pub mock: bool,
    pub raw_info: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LabelRenderSpec {
    pub lines: Vec<String>,
    pub font: Option<String>,
    pub size: Option<u32>,
    pub align: Option<String>,
    pub qr_data: Option<String>,
    pub cut_mark: bool,
    pub pad_px: Option<u32>,
    pub mirror: bool,
    pub png_bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct PrintCommandResult {
    pub ok: bool,
    pub code: i32,
    pub output: String,
    pub ms: u64,
    pub args: Vec<String>,
}

#[derive(Clone)]
pub struct PrinterService {
    ptouch_bin: String,
    mock: bool,
    usb_lock: Arc<Mutex<()>>,
}

impl PrinterService {
    pub fn new(ptouch_bin: String, mock: bool) -> Self {
        Self {
            ptouch_bin,
            mock,
            usb_lock: Arc::new(Mutex::new(())),
        }
    }

    pub async fn ptouch_version(&self) -> Option<String> {
        if self.mock {
            return Some("ptouch-rs 0.16.1 (mock)".to_string());
        }
        let out = tokio::time::timeout(
            Duration::from_secs(5),
            Command::new(&self.ptouch_bin).arg("--version").output(),
        )
        .await
        .ok()?
        .ok()?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }

    pub async fn query_status(&self, active_tape: &TapeProfile) -> HardwareStatus {
        if self.mock {
            let w = active_tape.width_mm;
            let px = tape_px_for_mm(w);
            return HardwareStatus {
                connected: true,
                ready: true,
                model: Some("PT-2430PC".to_string()),
                hardware_width_mm: Some(w),
                effective_width_mm: w,
                tape_px: px,
                max_px: 128,
                dpi: 180,
                hardware_media_type: Some("Laminated tape".to_string()),
                hardware_tape_color: None,
                hardware_text_color: None,
                width_mismatch: false,
                errors: Vec::new(),
                message: String::new(),
                mock: true,
                raw_info: Some("Mock PT-2430PC active".to_string()),
            };
        }

        let _guard = self.usb_lock.lock().await;
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            Command::new(&self.ptouch_bin)
                .args(["info", "--timeout", "2"])
                .output(),
        )
        .await;

        match result {
            Ok(Ok(output)) => {
                let stdout = String::from_utf8_lossy(&output.stdout).to_string();
                let stderr = String::from_utf8_lossy(&output.stderr).to_string();
                let combined = if stderr.trim().is_empty() {
                    stdout.clone()
                } else {
                    format!("{stdout}\n{stderr}")
                };
                parse_ptouch_info(&combined, output.status.code(), active_tape)
            }
            Ok(Err(err)) => HardwareStatus {
                connected: false,
                ready: false,
                model: None,
                hardware_width_mm: None,
                effective_width_mm: active_tape.width_mm,
                tape_px: tape_px_for_mm(active_tape.width_mm),
                max_px: 128,
                dpi: 180,
                hardware_media_type: None,
                hardware_tape_color: None,
                hardware_text_color: None,
                width_mismatch: false,
                errors: vec![format!("Failed to run {}: {err}", self.ptouch_bin)],
                message: format!("Failed to run `{}`: {err}", self.ptouch_bin),
                mock: false,
                raw_info: None,
            },
            Err(_) => HardwareStatus {
                connected: false,
                ready: false,
                model: None,
                hardware_width_mm: None,
                effective_width_mm: active_tape.width_mm,
                tape_px: tape_px_for_mm(active_tape.width_mm),
                max_px: 128,
                dpi: 180,
                hardware_media_type: None,
                hardware_tape_color: None,
                hardware_text_color: None,
                width_mismatch: false,
                errors: vec!["Timed out querying printer".to_string()],
                message: "Timed out querying printer over USB.".to_string(),
                mock: false,
                raw_info: None,
            },
        }
    }

    /// Renders a label specification offline into a monochrome print-ready PNG at `tape_px` height.
    pub async fn render_to_png(
        &self,
        spec: &LabelRenderSpec,
        effective_width_mm: f32,
        out_path: &Path,
    ) -> Result<(u32, u32)> {
        let tape_px = tape_px_for_mm(effective_width_mm);

        if let Some(bytes) = &spec.png_bytes {
            return preview::normalize_png_for_print(bytes, tape_px, out_path);
        }

        let clean_lines: Vec<String> = spec
            .lines
            .iter()
            .map(|l| l.trim_end().to_string())
            .filter(|l| !l.is_empty())
            .take(4)
            .collect();

        if clean_lines.is_empty() && spec.qr_data.as_deref().unwrap_or("").trim().is_empty() {
            anyhow::bail!("Provide at least one non-empty text line, qr_data, or png_base64");
        }

        if let Some(qr_data) = spec.qr_data.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let text_tmp = if clean_lines.is_empty() {
                None
            } else {
                let tmp = out_path.with_extension("text.png");
                self.render_text_via_ptouch(&clean_lines, spec, tape_px, false, &tmp)
                    .await?;
                Some(tmp)
            };
            let res = preview::compose_qr_label_png(
                qr_data,
                text_tmp.as_deref(),
                tape_px,
                spec.mirror,
                out_path,
            );
            if let Some(tmp) = text_tmp {
                let _ = std::fs::remove_file(tmp);
            }
            return res;
        }

        self.render_text_via_ptouch(&clean_lines, spec, tape_px, spec.mirror, out_path)
            .await?;
        let dims = image::image_dimensions(out_path)
            .with_context(|| format!("failed to read rendered PNG {}", out_path.display()))?;
        Ok(dims)
    }

    async fn render_text_via_ptouch(
        &self,
        lines: &[String],
        spec: &LabelRenderSpec,
        tape_px: u32,
        mirror: bool,
        out_path: &Path,
    ) -> Result<()> {
        let mut cmd = Command::new(&self.ptouch_bin);
        cmd.arg("print");
        for line in lines {
            cmd.arg(line);
        }
        cmd.arg("-w").arg(tape_px.to_string());
        cmd.arg("-o").arg(out_path);
        if let Some(font) = spec.font.as_deref().filter(|s| !s.trim().is_empty()) {
            cmd.arg("-f").arg(font.trim());
        }
        if let Some(size) = spec.size.filter(|&s| s > 0) {
            cmd.arg("-s").arg(size.to_string());
        }
        if let Some(align) = spec.align.as_deref().filter(|s| !s.trim().is_empty()) {
            cmd.arg("-a").arg(align.trim());
        }
        if let Some(pad) = spec.pad_px.filter(|&p| p > 0) {
            cmd.arg("-p").arg(pad.to_string());
        }
        if spec.cut_mark {
            cmd.arg("-c");
        }
        if mirror {
            cmd.arg("--flip-h");
        }

        let output = tokio::time::timeout(Duration::from_secs(20), cmd.output())
            .await
            .context("ptouch render timed out")?
            .with_context(|| format!("failed to spawn {}", self.ptouch_bin))?;

        if !output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("ptouch render failed: {} {}", stdout.trim(), stderr.trim());
        }
        Ok(())
    }

    pub async fn print_png(
        &self,
        png_path: &Path,
        media_width_mm: f32,
        copies: u32,
        chain: bool,
        precut: bool,
    ) -> PrintCommandResult {
        let copies = copies.clamp(1, 50);
        let mut args = vec![
            "print".to_string(),
            "-i".to_string(),
            png_path.display().to_string(),
            "--media-width".to_string(),
            format_mm(media_width_mm),
        ];
        if copies > 1 {
            args.push("--copies".to_string());
            args.push(copies.to_string());
        }
        if chain {
            args.push("--chain".to_string());
        }
        if precut {
            args.push("--precut".to_string());
        }

        let start = Instant::now();
        if self.mock {
            tokio::time::sleep(Duration::from_millis(40)).await;
            return PrintCommandResult {
                ok: true,
                code: 0,
                output: format!(
                    "[mock] Printed {} copy/copies of {} ({} mm)",
                    copies,
                    png_path.display(),
                    format_mm(media_width_mm)
                ),
                ms: start.elapsed().as_millis() as u64,
                args,
            };
        }

        let _guard = self.usb_lock.lock().await;
        let res = tokio::time::timeout(
            Duration::from_secs(90),
            Command::new(&self.ptouch_bin).args(&args).output(),
        )
        .await;

        let ms = start.elapsed().as_millis() as u64;
        match res {
            Ok(Ok(output)) => {
                let code = output.status.code().unwrap_or(1);
                let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                let combined = match (stdout.is_empty(), stderr.is_empty()) {
                    (false, false) => format!("{stdout}\n{stderr}"),
                    (false, true) => stdout,
                    (true, false) => stderr,
                    (true, true) => String::new(),
                };
                PrintCommandResult {
                    ok: output.status.success(),
                    code,
                    output: combined,
                    ms,
                    args,
                }
            }
            Ok(Err(err)) => PrintCommandResult {
                ok: false,
                code: 127,
                output: format!("Failed to invoke {}: {err}", self.ptouch_bin),
                ms,
                args,
            },
            Err(_) => PrintCommandResult {
                ok: false,
                code: 124,
                output: "Timed out waiting for ptouch print command".to_string(),
                ms,
                args,
            },
        }
    }
}

pub fn format_mm(mm: f32) -> String {
    if (mm - 3.5).abs() < 0.05 {
        "3.5".to_string()
    } else {
        format!("{}", mm.round() as u32)
    }
}

pub fn tape_px_for_mm(mm: f32) -> u32 {
    if (mm - 3.5).abs() < 0.6 {
        24
    } else if (mm - 6.0).abs() < 0.6 {
        32
    } else if (mm - 9.0).abs() < 0.6 {
        52
    } else if (mm - 12.0).abs() < 0.6 {
        76
    } else if (mm - 18.0).abs() < 0.6 {
        120
    } else if (mm - 24.0).abs() < 0.6 {
        128
    } else if (mm - 36.0).abs() < 0.6 {
        192
    } else {
        76
    }
}

pub fn resolved_colors<'a>(
    hw: &'a HardwareStatus,
    profile: &'a TapeProfile,
) -> (String, String, String, String) {
    let bg_name = hw
        .hardware_tape_color
        .clone()
        .unwrap_or_else(|| profile.bg_name.clone());
    let bg_hex = if hw.hardware_tape_color.is_some() {
        tape_color_hex(&bg_name).to_string()
    } else {
        profile.bg_color.clone()
    };

    let fg_name = hw
        .hardware_text_color
        .clone()
        .unwrap_or_else(|| profile.fg_name.clone());
    let fg_hex = if hw.hardware_text_color.is_some() {
        ink_color_hex(&fg_name).to_string()
    } else {
        profile.fg_color.clone()
    };

    (bg_name, bg_hex, fg_name, fg_hex)
}

pub fn parse_ptouch_info(output: &str, exit_code: Option<i32>, active_tape: &TapeProfile) -> HardwareStatus {
    parse_ptouch_info_code(output, exit_code.unwrap_or(1), active_tape)
}

fn parse_ptouch_info_code(output: &str, code: i32, active_tape: &TapeProfile) -> HardwareStatus {
    let mut model: Option<String> = None;
    let mut media_type: Option<String> = None;
    let mut hw_width_mm: Option<f32> = None;
    let mut hw_tape_px: Option<u32> = None;
    let mut max_px: u32 = 128;
    let mut dpi: u32 = 180;
    let mut hw_tape_color: Option<String> = None;
    let mut hw_text_color: Option<String> = None;
    let mut errors: Vec<String> = Vec::new();

    for line in output.lines() {
        let trimmed = line.trim();
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            match key.as_str() {
                "model" if !val.is_empty() => model = Some(val.to_string()),
                "media type" if !val.is_empty() => media_type = Some(val.to_string()),
                "media width" | "tape size" => {
                    if let Some(mm) = parse_leading_f32(val) {
                        if mm > 0.0 {
                            hw_width_mm = Some(mm);
                        }
                    }
                }
                "tape width" => {
                    if let Some(px) = parse_leading_u32(val) {
                        if px > 0 {
                            hw_tape_px = Some(px);
                        }
                    }
                }
                "max printable" => {
                    if let Some(px) = parse_leading_u32(val) {
                        if px > 0 {
                            max_px = px;
                        }
                    }
                }
                "resolution" => {
                    if let Some(d) = parse_leading_u32(val) {
                        if d > 0 {
                            dpi = d;
                        }
                    }
                }
                "tape color" => {
                    if !val.is_empty() && !val.to_ascii_lowercase().contains("unknown") {
                        hw_tape_color = Some(val.to_string());
                    }
                }
                "text color" => {
                    if !val.is_empty() && !val.to_ascii_lowercase().contains("unknown") {
                        hw_text_color = Some(val.to_string());
                    }
                }
                "error" | "errors" => {
                    if !val.is_empty() && !val.eq_ignore_ascii_case("none") && val != "0" {
                        errors.push(val.to_string());
                    }
                }
                _ => {}
            }
        }
    }

    let lower = output.to_ascii_lowercase();
    let no_printer = code != 0
        && (lower.contains("no p-touch")
            || lower.contains("no printer")
            || lower.contains("not found")
            || model.is_none());

    if no_printer {
        let msg = if lower.contains("p-lite") || lower.contains("editor lite") {
            "Printer is in Editor Lite (EL) mode. Set the back mode switch to E.".to_string()
        } else if output.trim().is_empty() {
            "No printer detected on USB. Check cable, power, and ensure mode switch is set to E (not EL).".to_string()
        } else {
            format!(
                "No PT-2430PC ready ({}). Check USB, power, and mode switch (set to E, not EL).",
                output.lines().last().unwrap_or("").trim()
            )
        };
        return HardwareStatus {
            connected: false,
            ready: false,
            model: None,
            hardware_width_mm: None,
            effective_width_mm: active_tape.width_mm,
            tape_px: tape_px_for_mm(active_tape.width_mm),
            max_px,
            dpi,
            hardware_media_type: None,
            hardware_tape_color: None,
            hardware_text_color: None,
            width_mismatch: false,
            errors: vec![msg.clone()],
            message: msg,
            mock: false,
            raw_info: Some(output.trim().to_string()),
        };
    }

    let no_tape = hw_width_mm.is_none()
        || media_type
            .as_deref()
            .map(|m| m.to_ascii_lowercase().contains("no media") || m.to_ascii_lowercase().contains("no tape"))
            .unwrap_or(false);

    if no_tape {
        let msg = "No tape cassette inserted in printer.".to_string();
        return HardwareStatus {
            connected: true,
            ready: false,
            model,
            hardware_width_mm: None,
            effective_width_mm: active_tape.width_mm,
            tape_px: tape_px_for_mm(active_tape.width_mm),
            max_px,
            dpi,
            hardware_media_type: media_type,
            hardware_tape_color: hw_tape_color,
            hardware_text_color: hw_text_color,
            width_mismatch: false,
            errors: vec![msg.clone()],
            message: msg,
            mock: false,
            raw_info: Some(output.trim().to_string()),
        };
    }

    let effective_width_mm = if active_tape.use_hardware_width {
        hw_width_mm.unwrap_or(active_tape.width_mm)
    } else {
        active_tape.width_mm
    };

    let width_mismatch = hw_width_mm
        .map(|hw| (hw - active_tape.width_mm).abs() > 0.2)
        .unwrap_or(false);

    let tape_px = if (effective_width_mm - hw_width_mm.unwrap_or(0.0)).abs() < 0.2 {
        hw_tape_px.unwrap_or_else(|| tape_px_for_mm(effective_width_mm))
    } else {
        tape_px_for_mm(effective_width_mm)
    };

    let ready = code == 0 && errors.is_empty();
    let message = if ready {
        String::new()
    } else if !errors.is_empty() {
        errors.join("; ")
    } else {
        output.lines().last().unwrap_or("Printer not ready").trim().to_string()
    };

    HardwareStatus {
        connected: true,
        ready,
        model,
        hardware_width_mm: hw_width_mm,
        effective_width_mm,
        tape_px,
        max_px,
        dpi,
        hardware_media_type: media_type,
        hardware_tape_color: hw_tape_color,
        hardware_text_color: hw_text_color,
        width_mismatch,
        errors,
        message,
        mock: false,
        raw_info: Some(output.trim().to_string()),
    }
}

fn parse_leading_f32(s: &str) -> Option<f32> {
    s.split_whitespace().next()?.parse::<f32>().ok()
}

fn parse_leading_u32(s: &str) -> Option<u32> {
    s.split_whitespace().next()?.parse::<u32>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_INFO: &str = r#"Printer Information
  Model:          PT-2430PC
  Status:         Reply to status request
  Media type:     Laminated tape
  Media width:    12 mm
  Tape color:     Unknown tape color
  Text color:     Unknown text color

Tape Details
  Tape width:     76 px
  Max printable:  128 px
  Resolution:     180 DPI
  Tape size:      12 mm
  Margin:         2.0 mm
"#;

    #[test]
    fn parses_pt2430pc_info_and_detects_width_mismatch() {
        let mut tape = TapeProfile::default();
        let st = parse_ptouch_info_code(SAMPLE_INFO, 0, &tape);
        assert!(st.connected);
        assert!(st.ready);
        assert_eq!(st.model.as_deref(), Some("PT-2430PC"));
        assert_eq!(st.hardware_width_mm, Some(12.0));
        assert_eq!(st.tape_px, 76);
        assert_eq!(st.hardware_tape_color, None);
        assert!(!st.width_mismatch);

        tape.width_mm = 18.0;
        let st2 = parse_ptouch_info_code(SAMPLE_INFO, 0, &tape);
        assert!(st2.width_mismatch);
        assert_eq!(st2.effective_width_mm, 12.0);
    }

    #[test]
    fn handles_disconnected_printer() {
        let tape = TapeProfile::default();
        let st = parse_ptouch_info_code("Error: No P-Touch printer found", 1, &tape);
        assert!(!st.connected);
        assert!(!st.ready);
        assert_eq!(st.effective_width_mm, 12.0);
    }
}
