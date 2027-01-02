//! CapCut on a Windows PC. Learned from CapCut 10.1.0 on Windows 11 (see FORMAT.md).

use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::{
    fs,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use windows::Win32::{
    Foundation::{CloseHandle, ERROR_SHARING_VIOLATION},
    System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
};

/// The timeline file in a project folder.
pub const DRAFT: &str = "draft_content.json";
pub const COMPUTER: &str = "PC";
pub const GET_FFMPEG: &str = "winget install Gyan.FFmpeg";

fn folder(variable: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(variable).unwrap_or_default())
}

pub fn capcut() -> PathBuf {
    folder("LOCALAPPDATA").join("CapCut")
}

pub fn user_data() -> PathBuf {
    capcut().join("User Data")
}

/// CapCut lets people move their projects to another drive, and notes where in its settings.
pub fn projects(user_data: &Path) -> PathBuf {
    let usual = user_data.join("Projects/com.lveditor.draft");
    let settings = fs::read_to_string(user_data.join("Config/globalSetting")).unwrap_or_default();
    moved_to(&settings).filter(|p| p.is_dir()).unwrap_or(usual)
}

fn moved_to(settings: &str) -> Option<PathBuf> {
    let value = settings.lines().find_map(|l| l.strip_prefix("currentCustomDraftPath="))?.trim().trim_matches('"');
    (!value.is_empty()).then(|| PathBuf::from(unescape(value)))
}

/// The settings file writes `\` as `\\` and letters outside ASCII as `\x` and their code.
fn unescape(s: &str) -> String {
    let (mut out, mut rest) = (String::new(), s.chars().peekable());
    while let Some(c) = rest.next() {
        if c != '\\' {
            out.push(c);
        } else if rest.next_if_eq(&'x').is_some() {
            let mut code = 0;
            while let Some(d) = rest.peek().and_then(|c| c.to_digit(16)).filter(|_| code < 0x1000) {
                code = code * 16 + d;
                rest.next();
            }
            out.extend(char::from_u32(code));
        } else {
            out.extend(rest.next());
        }
    }
    out
}

/// In the home folder and not in AppData: Windows deletes what a Store app, such as Claude, makes in AppData when that app is removed,
/// and backups have to outlive it.
pub fn state_dir() -> PathBuf {
    folder("USERPROFILE").join(".capcut-mcp")
}

pub fn tool_folders() -> Vec<PathBuf> {
    vec![folder("LOCALAPPDATA").join("Microsoft/WinGet/Links"), folder("ProgramFiles").join("ffmpeg/bin")]
}

/// The newest version installed. CapCut updates into a new folder and can leave the old one behind.
fn version() -> Result<(Vec<u32>, PathBuf)> {
    fs::read_dir(capcut().join("Apps"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().to_str()?.split('.').map(str::parse).collect::<Result<Vec<u32>, _>>().ok()?, e.path())))
        .filter(|v| v.1.join("CapCut.exe").is_file())
        .max()
        .ok_or_else(|| anyhow!("CapCut isn't installed in {}", capcut().display()))
}

/// The files that come with the app, such as blend modes.
pub fn resources() -> Result<PathBuf> {
    Ok(version()?.1.join("Resources"))
}

/// LUTs are drawn by the colour engine CapCut downloads, as all other colour is.
pub const LUT_ENGINE: Option<&str> = None;

/// The blank project came from a newer CapCut for Mac. Mark it as made here, or this CapCut can take it for a project from the future.
pub fn stamp(draft: &mut Value) {
    let app = version().map_or_else(|_| "10.1.0".into(), |v| v.0.iter().take(3).map(u32::to_string).collect::<Vec<_>>().join("."));
    draft["new_version"] = json!("199.0.0");
    for made_by in ["platform", "last_modified_platform"] {
        draft[made_by]["os"] = json!("windows");
        draft[made_by]["app_version"] = json!(app);
    }
}

/// CapCut's processes, as (id, the process that started it).
pub fn processes() -> Result<Vec<(u32, u32)>> {
    let list = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.context("could not check whether CapCut is running")?;
    let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut out = vec![];
    let mut more = unsafe { Process32FirstW(list, &raw mut p) };
    while more.is_ok() {
        let name = String::from_utf16_lossy(p.szExeFile.split(|c| *c == 0).next().unwrap_or_default());
        if name.eq_ignore_ascii_case("CapCut.exe") {
            out.push((p.th32ProcessID, p.th32ParentProcessID));
        }
        more = unsafe { Process32NextW(list, &raw mut p) };
    }
    let _ = unsafe { CloseHandle(list) };
    Ok(out)
}

pub fn capcut_running() -> Result<bool> {
    Ok(!processes()?.is_empty())
}

/// Whether any program has this file open: Windows then refuses to open it for us alone.
pub fn is_held(file: &Path) -> Result<bool> {
    match fs::File::options().read(true).share_mode(0).open(file) {
        Ok(_) => Ok(false),
        Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).context("could not check whether the project is open"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moved_project_folder_is_found() {
        let at = |s: &str| moved_to(&format!("[General]\nhas=1\n{s}\n"));
        assert_eq!(at(r"currentCustomDraftPath=D:\\Video\\CapCut Drafts"), Some(r"D:\Video\CapCut Drafts".into()));
        assert_eq!(at(r#"currentCustomDraftPath="D:/Caf\xe9, work/x""#), Some("D:/Caf\u{e9}, work/x".into()));
        assert_eq!(at("currentCustomDraftPath="), None);
        assert_eq!(at("other=1"), None);
    }
}
