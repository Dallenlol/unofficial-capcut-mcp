//! What differs between a Mac and a Windows PC: where CapCut keeps its files, what it calls them, and how to tell it is running.
//! Each system has its own file with the same names in it, so the rest of the code never asks which one it is on.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(not(any(target_os = "macos", windows)))]
compile_error!("CapCut desktop only runs on macOS and Windows");

use std::path::{Path, PathBuf};

/// ffmpeg or ffprobe. Apps don't always hand their PATH on, so the usual places are tried first.
pub fn tool(name: &str) -> PathBuf {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    tool_folders().into_iter().map(|d| d.join(&file)).find(|p| p.is_file()).unwrap_or_else(|| name.into())
}

/// A path the way CapCut writes it in its own files: with forward slashes on both systems.
pub fn text(path: impl AsRef<Path>) -> String {
    let s = path.as_ref().to_string_lossy();
    if cfg!(windows) { s.replace('\\', "/") } else { s.into_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_written_as_capcut_does() {
        if cfg!(windows) {
            assert_eq!(text(r"C:\Users\a b\clip.mp4"), "C:/Users/a b/clip.mp4");
        } else {
            assert_eq!(text("/Users/a\\b/clip.mp4"), "/Users/a\\b/clip.mp4");
        }
    }

    #[test]
    fn a_lock_counts_only_while_it_is_held() {
        let file = std::env::temp_dir().join(format!("capcut-mcp-lock-{}", crate::draft::uid()));
        std::fs::write(&file, "").unwrap();
        assert!(!is_held(&file).unwrap(), "a leftover file");
        let held = std::fs::File::open(&file).unwrap();
        assert!(is_held(&file).unwrap(), "a file someone has open");
        drop(held);
        assert!(!is_held(&file).unwrap(), "let go again");
        std::fs::remove_file(&file).unwrap();
    }
}
