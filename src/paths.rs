//! Cross-platform application data, cache, and home directory resolution.
//!
//! - **macOS:** `~/Library/Application Support/nostube-native/` and `~/Library/Caches/nostube-native/`
//! - **Linux / Unix:** `$XDG_CONFIG_HOME/nostube-native/` (fallback `~/.config/nostube-native/`)
//!   and `$XDG_CACHE_HOME/nostube-native/` (fallback `~/.cache/nostube-native/`)
//! - **Windows:** `%APPDATA%\nostube-native\` and `%LOCALAPPDATA%\nostube-native\Cache\`

use std::ffi::OsString;
use std::path::{Path, PathBuf};

const APP_DIR_NAME: &str = "nostube-native";

fn non_empty_env(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}

/// Returns the user's home directory, checking `USERPROFILE` on Windows and `HOME` elsewhere.
pub(crate) fn home_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        if let Some(profile) = non_empty_env("USERPROFILE") {
            return Some(PathBuf::from(profile));
        }
        if let (Some(drive), Some(path)) = (non_empty_env("HOMEDRIVE"), non_empty_env("HOMEPATH")) {
            let mut combined = drive;
            combined.push(path);
            return Some(PathBuf::from(combined));
        }
        non_empty_env("HOME").map(PathBuf::from)
    }
    #[cfg(not(target_os = "windows"))]
    {
        non_empty_env("HOME").map(PathBuf::from)
    }
}

/// Returns the per-user configuration/data directory for `nostube-native`.
pub(crate) fn data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        resolve_macos_data_dir(home_dir().as_deref())
    }
    #[cfg(target_os = "windows")]
    {
        let appdata = non_empty_env("APPDATA").map(PathBuf::from);
        resolve_windows_data_dir(appdata.as_deref(), home_dir().as_deref())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let xdg = non_empty_env("XDG_CONFIG_HOME").map(PathBuf::from);
        resolve_xdg_dir(xdg.as_deref(), home_dir().as_deref(), ".config")
    }
}

/// Returns the per-user cache directory for `nostube-native`.
pub(crate) fn cache_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        resolve_macos_cache_dir(home_dir().as_deref())
    }
    #[cfg(target_os = "windows")]
    {
        let local_appdata = non_empty_env("LOCALAPPDATA").map(PathBuf::from);
        resolve_windows_cache_dir(local_appdata.as_deref(), home_dir().as_deref())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let xdg = non_empty_env("XDG_CACHE_HOME").map(PathBuf::from);
        resolve_xdg_dir(xdg.as_deref(), home_dir().as_deref(), ".cache")
    }
}

#[cfg(any(target_os = "macos", test))]
fn resolve_macos_data_dir(home: Option<&Path>) -> Option<PathBuf> {
    home.map(|h| {
        h.join("Library")
            .join("Application Support")
            .join(APP_DIR_NAME)
    })
}

#[cfg(any(target_os = "macos", test))]
fn resolve_macos_cache_dir(home: Option<&Path>) -> Option<PathBuf> {
    home.map(|h| h.join("Library").join("Caches").join(APP_DIR_NAME))
}

#[cfg(any(not(any(target_os = "macos", target_os = "windows")), test))]
fn resolve_xdg_dir(
    xdg_override: Option<&Path>,
    home: Option<&Path>,
    dotdir: &str,
) -> Option<PathBuf> {
    // Per the XDG Base Directory Specification, relative paths must be ignored.
    if let Some(dir) = xdg_override.filter(|d| d.is_absolute()) {
        return Some(dir.join(APP_DIR_NAME));
    }
    home.map(|h| h.join(dotdir).join(APP_DIR_NAME))
}

#[cfg(any(target_os = "windows", test))]
fn resolve_windows_data_dir(appdata: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = appdata {
        return Some(dir.join(APP_DIR_NAME));
    }
    home.map(|h| h.join("AppData").join("Roaming").join(APP_DIR_NAME))
}

#[cfg(any(target_os = "windows", test))]
fn resolve_windows_cache_dir(local_appdata: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = local_appdata {
        return Some(dir.join(APP_DIR_NAME).join("Cache"));
    }
    home.map(|h| {
        h.join("AppData")
            .join("Local")
            .join(APP_DIR_NAME)
            .join("Cache")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_paths_match_existing_layout() {
        let home = Path::new("/Users/test");
        assert_eq!(
            resolve_macos_data_dir(Some(home)),
            Some(PathBuf::from(
                "/Users/test/Library/Application Support/nostube-native"
            ))
        );
        assert_eq!(
            resolve_macos_cache_dir(Some(home)),
            Some(PathBuf::from("/Users/test/Library/Caches/nostube-native"))
        );
        assert_eq!(resolve_macos_data_dir(None), None);
        assert_eq!(resolve_macos_cache_dir(None), None);
    }

    #[test]
    fn xdg_paths_respect_absolute_override_and_ignore_relative() {
        let home = Path::new("/home/test");
        // Windows only considers paths with a drive absolute.
        let custom = Path::new(if cfg!(windows) {
            "C:/custom/config"
        } else {
            "/custom/config"
        });
        assert_eq!(
            resolve_xdg_dir(Some(custom), Some(home), ".config"),
            Some(custom.join("nostube-native"))
        );
        assert_eq!(
            resolve_xdg_dir(Some(Path::new("relative/config")), Some(home), ".config"),
            Some(PathBuf::from("/home/test/.config/nostube-native"))
        );
        assert_eq!(
            resolve_xdg_dir(None, Some(home), ".cache"),
            Some(PathBuf::from("/home/test/.cache/nostube-native"))
        );
        assert_eq!(resolve_xdg_dir(None, None, ".cache"), None);
    }

    #[test]
    fn windows_paths_prefer_appdata_and_fall_back_to_userprofile() {
        let home = Path::new("/Users/winuser");
        assert_eq!(
            resolve_windows_data_dir(Some(Path::new("/roaming")), Some(home)),
            Some(PathBuf::from("/roaming/nostube-native"))
        );
        assert_eq!(
            resolve_windows_data_dir(None, Some(home)),
            Some(PathBuf::from(
                "/Users/winuser/AppData/Roaming/nostube-native"
            ))
        );
        assert_eq!(
            resolve_windows_cache_dir(Some(Path::new("/local")), Some(home)),
            Some(PathBuf::from("/local/nostube-native/Cache"))
        );
        assert_eq!(
            resolve_windows_cache_dir(None, Some(home)),
            Some(PathBuf::from(
                "/Users/winuser/AppData/Local/nostube-native/Cache"
            ))
        );
    }
}
