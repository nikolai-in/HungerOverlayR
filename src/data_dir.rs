// Where the overlay keeps data/ and settings.
//
// Resolution order (resolve_data_dir):
// 1. HUNGER_OVERLAY_DATA env var if set (and it exists)
// 2. %APPDATA%/hunger-overlay/data, once populated (seeded from
//    the bundled release data or downloaded — see below); this is
//    the long-term home so data survives exe replacement/self-update
// 3. Development layouts: ./data, ../HungerOverlay/data (sibling
//    repo), exe-relative equivalents — used directly, never seeded
// 4. Bundled release data next to the exe (<exe>/data)
// 5. The %APPDATA% path (empty; the Settings download fills it)
//
// resolve_with_seed additionally copies a bundled release data/
// into %APPDATA% on first run (see seed_data), so a release zip's
// data outlives the folder the zip was extracted to.
use std::{
    env, fs, io, thread,
    path::{Path, PathBuf},
    time::Duration,
};

const STAMP: &str = ".seed-version";

/// The long-term per-user data folder: %APPDATA%/hunger-overlay/data.
pub fn appdata_data_dir() -> PathBuf {
    user_data_dir().join("data")
}

fn has_db(dir: &Path) -> bool {
    dir.join("db.json").exists()
}

fn env_data_dir() -> Option<PathBuf> {
    env::var_os("HUNGER_OVERLAY_DATA")
        .map(PathBuf::from)
        .filter(|p| p.exists())
}

fn exe_dir() -> Option<PathBuf> {
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

/// Development layouts (workspace-relative), used directly.
fn dev_data_dir() -> Option<PathBuf> {
    for candidate in ["data", "../HungerOverlay/data", "../../HungerOverlay/data"] {
        let p = PathBuf::from(candidate);
        if has_db(&p) {
            return Some(p);
        }
    }
    let exe = exe_dir()?;
    for rel in ["../data", "../../HungerOverlay/data"] {
        let p = exe.join(rel);
        if has_db(&p) {
            return Some(p);
        }
    }
    None
}

/// Game data bundled next to the exe in the release zip.
pub fn bundled_data_dir() -> Option<PathBuf> {
    let p = exe_dir()?.join("data");
    has_db(&p).then_some(p)
}

pub fn resolve_data_dir() -> PathBuf {
    if let Some(p) = env_data_dir() {
        return p;
    }
    let appdata = appdata_data_dir();
    if has_db(&appdata) {
        return appdata;
    }
    if let Some(dev) = dev_data_dir() {
        return dev;
    }
    if let Some(bundled) = bundled_data_dir() {
        return bundled;
    }
    appdata
}

/// Like resolve_data_dir, but a bundled release data/ is first
/// seeded into %APPDATA% (once per app version) and the seeded
/// copy is used from then on.
pub fn resolve_with_seed() -> PathBuf {
    if let Some(p) = env_data_dir() {
        return p;
    }
    let appdata = appdata_data_dir();
    if has_db(&appdata) {
        return appdata;
    }
    if let Some(dev) = dev_data_dir() {
        return dev;
    }
    if let Some(bundled) = bundled_data_dir() {
        return match seed_data(&bundled, &appdata, env!("CARGO_PKG_VERSION")) {
            Ok(_) => appdata,
            Err(_) => bundled,
        };
    }
    appdata
}

pub fn user_data_dir() -> PathBuf {
    if let Ok(appdata) = env::var("APPDATA") {
        return PathBuf::from(appdata).join("hunger-overlay");
    }
    if let Ok(home) = env::var("USERPROFILE").or_else(|_| env::var("HOME")) {
        return PathBuf::from(home).join(".hunger-overlay");
    }
    PathBuf::from(".")
}

pub fn settings_file() -> PathBuf {
    user_data_dir().join("overlay-settings.json")
}

// Copies every bundled file into `target` on first run and whenever `version` changes,
// so a new release brings its new game data. Files only the user has (progress.json,
// learned icons, captures) are never removed.
pub fn seed_data(bundled: &Path, target: &Path, version: &str) -> io::Result<bool> {
    let stamp_file = target.join(STAMP);
    if let Ok(last) = fs::read_to_string(&stamp_file) {
        if last.trim() == version {
            return Ok(false);
        }
    }
    copy_dir_recursive(bundled, target)?;
    fs::write(stamp_file, version)?;
    Ok(true)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else {
            fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

/// Upstream Electron repo archive (its data/ is the game data).
/// Fallback only, used when no published release carries a
/// `hunger-overlay-data.zip` asset yet (see data_zip_source).
pub const GAME_DATA_URL: &str =
    "https://codeload.github.com/CrimsonMods/HungerOverlay/zip/refs/heads/main";

/// Source zip for a game-data download: `$HUNGER_DATA_URL` if set,
/// else the `hunger-overlay-data.zip` asset of the newest published
/// release that has one (uploaded manually per release — the data
/// itself is never committed to git), else the upstream repo archive.
/// Returns (url, expected SHA-256 digest when GitHub provides one,
/// expected size when known).
fn data_zip_source() -> (String, Option<String>, Option<u64>) {
    if let Ok(url) = env::var("HUNGER_DATA_URL") {
        return (url, None, None);
    }
    if let Ok(releases) = crate::updater::fetch_releases() {
        if let Some(asset) = crate::updater::find_data_asset(&releases) {
            if let Some(url) = &asset.browser_download_url {
                return (
                    url.clone(),
                    crate::updater::asset_sha256(asset),
                    asset.size,
                );
            }
        }
    }
    (GAME_DATA_URL.to_string(), None, None)
}

/// Best-effort total size of the download URL (HEAD via curl), for
/// progress reporting when the release asset size is unavailable.
fn content_length_via_head(url: &str) -> Option<u64> {
    let out = crate::platform::curl_output(&["-sIL", "--fail", "--connect-timeout", "10", url])
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            line.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|v| v.trim().parse::<u64>().ok())
        })
        .flatten()
        .last()
}

/// Files that are user state, never overwritten by a download:
/// local/journal progress and anything the Teach pipeline writes.
fn is_user_file(rel: &Path) -> bool {
    let s = rel.to_string_lossy().replace('\\', "/");
    s == "journal-progress.json"
        || s == "progress.json"
        || s == "icons/suggestions.json"
        || s.starts_with("icons/learned/")
        || s.starts_with("icons/inbox/")
        || s.starts_with("icons/ignored/")
}

fn copy_download_tree(src: &Path, dst: &Path, rel: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let child_rel = rel.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_download_tree(&entry.path(), &dst.join(entry.file_name()), &child_rel)?;
        } else if !is_user_file(&child_rel) {
            fs::copy(entry.path(), dst.join(entry.file_name()))?;
        }
    }
    Ok(())
}

fn ps_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Download the game data zip (see data_zip_source) and install its
/// data/ folder into `dest` (%APPDATA% data dir), preserving user
/// files (see is_user_file). Synchronous; call from a thread.
/// `on_progress` receives (bytes downloaded so far, total size when
/// known) roughly every 100 ms while downloading.
pub fn download_game_data(
    dest: &Path,
    on_progress: &dyn Fn(u64, Option<u64>),
) -> Result<(), String> {
    let base = user_data_dir();
    fs::create_dir_all(&base).map_err(|e| format!("couldn't create {}: {e}", base.display()))?;
    fs::create_dir_all(dest).map_err(|e| format!("couldn't create {}: {e}", dest.display()))?;
    let zip = base.join("game-data-download.zip");
    let (url, expected_sha256, mut expected_size) = data_zip_source();
    if expected_size.is_none() {
        expected_size = content_length_via_head(&url);
    }
    on_progress(0, expected_size);
    // Resume a partial download when one is already on disk; if
    // the server can't resume, drop the partial file and retry fresh.
    let mut downloaded = false;
    let mut last_err = String::new();
    for attempt in 0..2 {
        let resume = attempt == 0
            && fs::metadata(&zip).map(|m| m.len() > 0).unwrap_or(false);
        // Spawn (not curl_output) so progress can be polled from
        // the destination file size while curl runs — see
        // `platform::curl_command`.
        let mut cmd = crate::platform::curl_command(&[
            "-sSL",
            "--fail",
            "--retry",
            "3",
            "--connect-timeout",
            "30",
        ]);
        if resume {
            cmd.arg("-C").arg("-");
        }
        let mut child = match cmd.arg("-o").arg(&zip).arg(&url).spawn() {
            Ok(child) => child,
            Err(e) => {
                last_err = format!("couldn't run curl: {e}");
                break;
            }
        };
        loop {
            on_progress(
                fs::metadata(&zip).map(|m| m.len()).unwrap_or(0),
                expected_size,
            );
            match child.try_wait() {
                Ok(Some(status)) => {
                    if status.success() {
                        downloaded = true;
                    } else {
                        last_err = format!("game data download failed ({status})");
                        if resume {
                            let _ = fs::remove_file(&zip);
                        }
                    }
                    break;
                }
                Ok(None) => thread::sleep(Duration::from_millis(100)),
                Err(e) => {
                    last_err = format!("couldn't run curl: {e}");
                    break;
                }
            }
        }
        if downloaded {
            on_progress(
                fs::metadata(&zip).map(|m| m.len()).unwrap_or(0),
                expected_size,
            );
            break;
        }
    }
    if !downloaded {
        return Err(last_err);
    }
    if let Some(expected) = &expected_sha256 {
        match crate::updater::sha256_file(&zip) {
            Ok(actual) if actual.eq_ignore_ascii_case(expected) => {}
            Ok(actual) => {
                let _ = fs::remove_file(&zip);
                return Err(format!(
                    "game data download failed checksum mismatch (expected {expected}, got {actual})"
                ));
            }
            Err(e) => return Err(e),
        }
    }
    let tmp = base.join("game-data-extract");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| format!("couldn't create {}: {e}", tmp.display()))?;
    let cmd = format!(
        "Expand-Archive -LiteralPath {} -DestinationPath {} -Force",
        ps_single_quote(&zip.to_string_lossy()),
        ps_single_quote(&tmp.to_string_lossy())
    );
    let status = crate::platform::hidden_command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &cmd])
        .status()
        .map_err(|e| format!("couldn't run powershell: {e}"))?;
    let _ = fs::remove_file(&zip);
    if !status.success() {
        let _ = fs::remove_dir_all(&tmp);
        return Err(format!("extracting game data failed ({status})"));
    }
    // The archive extracts to a single <repo>-<branch>/ folder
    // (upstream zip), or a folder wrapping data/, or the data folder
    // itself (manually built hunger-overlay-data.zip).
    let root = fs::read_dir(&tmp)
        .map_err(|e| format!("couldn't read extracted archive: {e}"))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| p.is_dir());
    let result = match root {
        Some(root) => {
            let src = if has_db(&root) { root.clone() } else { root.join("data") };
            if !has_db(&src) {
                Err("downloaded archive has no data/db.json".to_string())
            } else {
                copy_download_tree(&src, dest, Path::new(""))
                    .map_err(|e| format!("installing game data failed: {e}"))
            }
        }
        None => Err("downloaded archive was empty".to_string()),
    };
    let _ = fs::remove_dir_all(&tmp);
    result?;
    let _ = fs::write(
        dest.join(STAMP),
        format!("downloaded-{}", env!("CARGO_PKG_VERSION")),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn seed_data_copies_on_first_run_and_new_version_keeping_user_files() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp = env::temp_dir().join(format!("ho-seed-{unique}"));
        let bundled = tmp.join("bundled");
        let target = tmp.join("target");
        fs::create_dir_all(bundled.join("images")).unwrap();
        fs::write(bundled.join("db.json"), "v1").unwrap();
        fs::write(bundled.join("images").join("a.png"), "png").unwrap();

        assert!(seed_data(&bundled, &target, "1.0.0").unwrap());
        assert_eq!(
            fs::read_to_string(target.join("images").join("a.png")).unwrap(),
            "png"
        );
        fs::write(target.join("progress.json"), "mine").unwrap();

        fs::write(bundled.join("db.json"), "v2").unwrap();
        assert!(!seed_data(&bundled, &target, "1.0.0").unwrap());
        assert_eq!(fs::read_to_string(target.join("db.json")).unwrap(), "v1");

        assert!(seed_data(&bundled, &target, "1.1.0").unwrap());
        assert_eq!(fs::read_to_string(target.join("db.json")).unwrap(), "v2");
        assert_eq!(
            fs::read_to_string(target.join("progress.json")).unwrap(),
            "mine"
        );
        let _ = fs::remove_dir_all(&tmp);
    }
}
