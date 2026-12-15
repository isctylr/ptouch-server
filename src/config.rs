use clap::Parser;
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Parser, Debug, Clone)]
#[command(
    name = "ptouch-server",
    version,
    about = "Cross-platform label server for Brother P-touch printers with Labeler Web UI and MCP server"
)]
pub struct Config {
    /// Address and port to bind the HTTP/MCP server
    #[arg(long, env = "PTOUCH_BIND", default_value = "[::]:8631")]
    pub bind: SocketAddr,

    /// Optional public base URL used in MCP approval links (e.g. http://label-server.local:8631)
    #[arg(long, env = "PTOUCH_PUBLIC_URL")]
    pub public_url: Option<String>,

    /// Optional Bearer token required for /mcp and API routes
    #[arg(long, env = "PTOUCH_API_TOKEN")]
    pub token: Option<String>,

    /// Path to the vowstar/ptouch-rs `ptouch` CLI binary
    #[arg(long, env = "PTOUCH_BIN", default_value = "ptouch")]
    pub ptouch_bin: String,

    /// Directory for persisted state, staged jobs, and print logs
    #[arg(long, env = "PTOUCH_DATA_DIR")]
    pub data_dir: Option<PathBuf>,

    /// Directory containing Labeler static web assets
    #[arg(long, env = "PTOUCH_WEB_DIR")]
    pub web_dir: Option<PathBuf>,

    /// Directory containing ptouch-server Web UI addon files (ptouch-server-addon.{js,css})
    #[arg(long, env = "PTOUCH_ADDON_DIR")]
    pub addon_dir: Option<PathBuf>,

    /// Directory containing custom font files served to Labeler
    #[arg(long, env = "PTOUCH_FONTS_DIR")]
    pub fonts_dir: Option<PathBuf>,

    /// Simulate a connected PT-2430PC without sending USB print commands
    #[arg(long, env = "PTOUCH_MOCK", default_value_t = false)]
    pub mock: bool,
}

impl Config {
    pub fn resolved_data_dir(&self) -> PathBuf {
        if let Some(dir) = &self.data_dir {
            return dir.clone();
        }
        default_os_data_dir()
    }

    pub fn resolved_web_dir(&self) -> PathBuf {
        if let Some(dir) = &self.web_dir {
            return dir.clone();
        }
        Self::resolve_asset_candidates(&["vendor/labeler/public", "web"])
    }

    pub fn resolved_addon_dir(&self) -> PathBuf {
        if let Some(dir) = &self.addon_dir {
            return dir.clone();
        }
        Self::resolve_asset_candidates(&["addon", "web"])
    }

    pub fn resolved_fonts_dir(&self) -> PathBuf {
        if let Some(dir) = &self.fonts_dir {
            return dir.clone();
        }
        Self::resolve_asset_candidates(&["vendor/labeler/fonts", "fonts"])
    }

    pub fn resolved_public_url(&self) -> String {
        if let Some(url) = &self.public_url {
            let trimmed = url.trim().trim_end_matches('/');
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        let port = self.bind.port();
        if self.bind.ip().is_unspecified() {
            format!("http://127.0.0.1:{port}")
        } else {
            format!("http://{}", self.bind)
        }
    }

    fn resolve_asset_candidates(candidates: &[&str]) -> PathBuf {
        for rel in candidates {
            let cwd_path = PathBuf::from(rel);
            if cwd_path.is_dir() {
                return cwd_path;
            }
            if let Ok(exe) = std::env::current_exe() {
                if let Some(parent) = exe.parent() {
                    let beside_exe = parent.join(rel);
                    if beside_exe.is_dir() {
                        return beside_exe;
                    }
                    if let Some(grandparent) = parent.parent() {
                        let up_one = grandparent.join(rel);
                        if up_one.is_dir() {
                            return up_one;
                        }
                    }
                }
            }
        }
        PathBuf::from(candidates[0])
    }
}

fn default_os_data_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("ptouch-server");
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(base) = std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()))
        {
            return PathBuf::from(base).join("ptouch-server");
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(xdg).join("ptouch-server");
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("ptouch-server");
        }
    }
    PathBuf::from("./data")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolved_data_dir_respects_override_and_uses_os_default() {
        let mut cfg = Config::parse_from(["ptouch-server", "--data-dir", "/tmp/custom-ptouch"]);
        assert_eq!(cfg.resolved_data_dir(), PathBuf::from("/tmp/custom-ptouch"));

        cfg.data_dir = None;
        let resolved = cfg.resolved_data_dir();
        assert!(
            resolved.ends_with("ptouch-server") || resolved == PathBuf::from("./data"),
            "unexpected default data dir: {}",
            resolved.display()
        );
    }
}
