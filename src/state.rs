use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::RwLock;

const MAX_LOG_ENTRIES: usize = 200;
const MAX_STORED_JOBS: usize = 100;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TapeProfile {
    pub width_mm: f32,
    pub use_hardware_width: bool,
    pub bg_color: String,
    pub bg_name: String,
    pub fg_color: String,
    pub fg_name: String,
    pub media_type: String,
    pub sku: Option<String>,
    pub name: String,
    pub updated_at: DateTime<Utc>,
}

impl Default for TapeProfile {
    fn default() -> Self {
        Self {
            width_mm: 12.0,
            use_hardware_width: true,
            bg_color: "#fafaf7".to_string(),
            bg_name: "White".to_string(),
            fg_color: "#111111".to_string(),
            fg_name: "Black".to_string(),
            media_type: "Laminated tape".to_string(),
            sku: Some("TZe-231".to_string()),
            name: "12mm Black on White".to_string(),
            updated_at: Utc::now(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TapePreset {
    pub id: String,
    pub name: String,
    pub sku: Option<String>,
    pub width_mm: f32,
    pub bg_color: String,
    pub bg_name: String,
    pub fg_color: String,
    pub fg_name: String,
    pub media_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Pending,
    Printed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StagedJob {
    pub id: String,
    pub created_at: DateTime<Utc>,
    pub printed_at: Option<DateTime<Utc>>,
    pub description: String,
    pub width_mm: f32,
    pub length_mm: f32,
    pub width_px: u32,
    pub height_px: u32,
    pub copies: u32,
    pub chain: bool,
    pub precut: bool,
    pub mirror: bool,
    pub tape_snapshot: TapeProfile,
    pub status: JobStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrintLogEntry {
    pub time: DateTime<Utc>,
    pub source: String,
    pub args: Vec<String>,
    pub code: i32,
    pub output: String,
    pub ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedLabelEntry {
    pub label: Value,
    pub updated: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedState {
    pub active_tape: TapeProfile,
    pub presets: Vec<TapePreset>,
    pub require_web_approval: bool,
    pub jobs: Vec<StagedJob>,
    pub print_log: Vec<PrintLogEntry>,
    #[serde(default)]
    pub saved_labels: BTreeMap<String, SavedLabelEntry>,
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            active_tape: TapeProfile::default(),
            presets: default_presets(),
            require_web_approval: false,
            jobs: Vec::new(),
            print_log: Vec::new(),
            saved_labels: BTreeMap::new(),
        }
    }
}

pub fn default_presets() -> Vec<TapePreset> {
    vec![
        TapePreset {
            id: "tze-231".into(),
            name: "Black on White".into(),
            sku: Some("TZe-231".into()),
            width_mm: 12.0,
            bg_color: "#fafaf7".into(),
            bg_name: "White".into(),
            fg_color: "#111111".into(),
            fg_name: "Black".into(),
            media_type: "Laminated tape".into(),
        },
        TapePreset {
            id: "tze-241".into(),
            name: "Black on White".into(),
            sku: Some("TZe-241".into()),
            width_mm: 18.0,
            bg_color: "#fafaf7".into(),
            bg_name: "White".into(),
            fg_color: "#111111".into(),
            fg_name: "Black".into(),
            media_type: "Laminated tape".into(),
        },
        TapePreset {
            id: "tze-251".into(),
            name: "Black on White".into(),
            sku: Some("TZe-251".into()),
            width_mm: 24.0,
            bg_color: "#fafaf7".into(),
            bg_name: "White".into(),
            fg_color: "#111111".into(),
            fg_name: "Black".into(),
            media_type: "Laminated tape".into(),
        },
        TapePreset {
            id: "tze-335".into(),
            name: "White on Black".into(),
            sku: Some("TZe-335".into()),
            width_mm: 12.0,
            bg_color: "#1d1d1d".into(),
            bg_name: "Black".into(),
            fg_color: "#ffffff".into(),
            fg_name: "White".into(),
            media_type: "Laminated tape".into(),
        },
        TapePreset {
            id: "tze-131".into(),
            name: "Black on Clear".into(),
            sku: Some("TZe-131".into()),
            width_mm: 12.0,
            bg_color: "transparent".into(),
            bg_name: "Clear".into(),
            fg_color: "#111111".into(),
            fg_name: "Black".into(),
            media_type: "Laminated tape".into(),
        },
        TapePreset {
            id: "tze-631".into(),
            name: "Black on Yellow".into(),
            sku: Some("TZe-631".into()),
            width_mm: 12.0,
            bg_color: "#f5d327".into(),
            bg_name: "Yellow".into(),
            fg_color: "#111111".into(),
            fg_name: "Black".into(),
            media_type: "Laminated tape".into(),
        },
        TapePreset {
            id: "tze-221".into(),
            name: "Black on White".into(),
            sku: Some("TZe-221".into()),
            width_mm: 9.0,
            bg_color: "#fafaf7".into(),
            bg_name: "White".into(),
            fg_color: "#111111".into(),
            fg_name: "Black".into(),
            media_type: "Laminated tape".into(),
        },
        TapePreset {
            id: "tze-211".into(),
            name: "Black on White".into(),
            sku: Some("TZe-211".into()),
            width_mm: 6.0,
            bg_color: "#fafaf7".into(),
            bg_name: "White".into(),
            fg_color: "#111111".into(),
            fg_name: "Black".into(),
            media_type: "Laminated tape".into(),
        },
    ]
}

#[derive(Clone)]
pub struct StateStore {
    data_dir: PathBuf,
    state_file: PathBuf,
    inner: Arc<RwLock<PersistedState>>,
}

impl StateStore {
    pub fn load_or_init(data_dir: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&data_dir)
            .with_context(|| format!("failed to create data dir {}", data_dir.display()))?;
        std::fs::create_dir_all(data_dir.join("jobs"))?;

        let state_file = data_dir.join("state.json");
        let state = if state_file.exists() {
            let raw = std::fs::read_to_string(&state_file)
                .with_context(|| format!("failed to read {}", state_file.display()))?;
            serde_json::from_str::<PersistedState>(&raw).unwrap_or_default()
        } else {
            let initial = PersistedState::default();
            write_atomic_json(&state_file, &initial)?;
            initial
        };

        Ok(Self {
            data_dir,
            state_file,
            inner: Arc::new(RwLock::new(state)),
        })
    }

    pub fn jobs_dir(&self) -> PathBuf {
        self.data_dir.join("jobs")
    }

    pub fn job_dir(&self, job_id: &str) -> PathBuf {
        self.jobs_dir().join(job_id)
    }

    pub fn job_print_png(&self, job_id: &str) -> PathBuf {
        self.job_dir(job_id).join("print.png")
    }

    pub fn job_preview_png(&self, job_id: &str) -> PathBuf {
        self.job_dir(job_id).join("preview.png")
    }

    pub async fn read(&self) -> PersistedState {
        self.inner.read().await.clone()
    }

    pub async fn mutate<F, R>(&self, f: F) -> Result<R>
    where
        F: FnOnce(&mut PersistedState) -> R,
    {
        let mut guard = self.inner.write().await;
        let res = f(&mut guard);
        prune_jobs(&self.jobs_dir(), &mut guard.jobs);
        if guard.print_log.len() > MAX_LOG_ENTRIES {
            let overflow = guard.print_log.len() - MAX_LOG_ENTRIES;
            guard.print_log.drain(0..overflow);
        }
        write_atomic_json(&self.state_file, &*guard)?;
        Ok(res)
    }
}

fn prune_jobs(jobs_dir: &Path, jobs: &mut Vec<StagedJob>) {
    while jobs.len() > MAX_STORED_JOBS {
        // Remove oldest non-pending job first, or oldest overall
        let remove_idx = jobs
            .iter()
            .position(|j| j.status != JobStatus::Pending)
            .unwrap_or(0);
        let removed = jobs.remove(remove_idx);
        let _ = std::fs::remove_dir_all(jobs_dir.join(&removed.id));
    }
}

fn write_atomic_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(value)?;
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub fn tape_color_hex(name: &str) -> &'static str {
    match name.trim().to_ascii_lowercase().as_str() {
        "white" => "#fafaf7",
        "matte white" => "#f3f3ef",
        "clear" | "matte clear" | "transparent" => "transparent",
        "red" => "#d8342c",
        "blue" => "#2160c4",
        "yellow" => "#f5d327",
        "green" => "#2e9d4f",
        "black" => "#1d1d1d",
        "matte silver" => "#b9bdc3",
        "satin gold" => "#c9a648",
        "satin silver" => "#c4c7cc",
        "fluorescent orange" => "#ff7a1a",
        "fluorescent yellow" => "#e9f53b",
        "berry pink" => "#d6478a",
        "light gray" => "#cfd2d6",
        "lime green" => "#9ccc3c",
        "pink" => "#f4a3c0",
        _ => "#fafaf7",
    }
}

pub fn ink_color_hex(name: &str) -> &'static str {
    match name.trim().to_ascii_lowercase().as_str() {
        "black" => "#111111",
        "white" => "#ffffff",
        "red" => "#c62828",
        "blue" => "#1a4fa8",
        "gold" => "#b8902e",
        _ => "#111111",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn persists_tape_profile_and_presets() {
        let dir = tempdir().unwrap();
        let store = StateStore::load_or_init(dir.path().to_path_buf()).unwrap();
        let initial = store.read().await;
        assert_eq!(initial.active_tape.width_mm, 12.0);
        assert!(!initial.presets.is_empty());

        store
            .mutate(|s| {
                s.active_tape.bg_name = "Black".into();
                s.active_tape.bg_color = "#1d1d1d".into();
                s.active_tape.fg_name = "White".into();
                s.active_tape.fg_color = "#ffffff".into();
                s.require_web_approval = true;
            })
            .await
            .unwrap();

        let reloaded = StateStore::load_or_init(dir.path().to_path_buf()).unwrap();
        let state = reloaded.read().await;
        assert_eq!(state.active_tape.bg_name, "Black");
        assert_eq!(state.active_tape.fg_name, "White");
        assert!(state.require_web_approval);
    }
}
