//! Operates the CapCut app itself, for what a project file can't do: opening a project, exporting, and any other button.
//! A Mac and a PC need different code for that, with the same functions in it. What both share is here.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::{close, export, learn_plan, look, open_project, operate};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{close, export, learn_plan, look, open_project, operate};

#[cfg(target_os = "macos")]
use crate::draft;
use anyhow::{Result, anyhow};
use schemars::JsonSchema;
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
    time::SystemTime,
};

/// Whether CapCut stays behind the user's other windows. On unless the MCP settings say otherwise.
static HEADLESS: LazyLock<bool> = LazyLock::new(|| !matches!(std::env::var("CAPCUT_HEADLESS").unwrap_or_default().to_lowercase().as_str(), "0" | "false" | "off" | "no"));
/// Pictures of the window are this wide, and click positions use the same scale.
const VIEW: f64 = 1400.0;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", tag = "do", deny_unknown_fields)]
pub enum Act {
    /// Press something by the name look_at_capcut gave it, or at a position in its picture. On Windows nothing has a name, so give x and y.
    Click {
        name: Option<String>,
        x: Option<f64>,
        y: Option<f64>,
        /// left (default), right or double.
        #[serde(default)]
        button: Button,
    },
    /// Hold at `from`, move to `to`, let go. Each is [x, y] in look_at_capcut's picture.
    Drag { from: [f64; 2], to: [f64; 2] },
    /// Positive scrolls down.
    Scroll { x: f64, y: f64, lines: i32 },
    /// Type into whatever has the text cursor.
    Type { text: String },
    /// Such as "space", "escape", "cmd+z" or "shift+left".
    Key { key: String },
    Wait { seconds: f64 },
}

#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    #[default]
    Left,
    Right,
    Double,
}

#[cfg(target_os = "macos")]
fn movies() -> PathBuf {
    draft::user_data().parent().map(PathBuf::from).unwrap_or_default()
}

/// Bytes CapCut has rendered so far. It works in a hidden folder next to the finished file.
fn rendered(folder: &Path) -> u64 {
    let files = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().collect::<Vec<_>>();
    let size = |f: &std::fs::DirEntry| f.metadata().map_or(0, |m| m.len());
    files(folder).iter().map(|f| if f.file_name().to_string_lossy().starts_with(".__capcut_export") { files(&f.path()).iter().map(size).sum() } else { size(f) }).sum()
}

/// The finished video, once CapCut says it is done.
fn exported(folder: &Path, name: &str, started: SystemTime) -> Result<PathBuf> {
    std::fs::read_dir(folder)?
        .flatten()
        .filter(|f| f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t >= started))
        .map(|f| f.path())
        .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(name) && (n.ends_with(".mp4") || n.ends_with(".mov"))))
        .ok_or_else(|| anyhow!("CapCut says it exported, but no new file is in {}", folder.display()))
}
