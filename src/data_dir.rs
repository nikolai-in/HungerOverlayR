// Where the overlay keeps data/ and settings.
//
// The per-user home is %APPDATA%/hunger-overlay-r — deliberately
// NOT %APPDATA%/hunger-overlay, which is the Electron app's
// userData folder: sharing it made the two apps collide over the
// data/ tree (seed stamps, downloads, user files). On first run
// under the new name, user-owned files (settings, progress, Teach
// icons) are copied over from the legacy folder — see
// migrate_legacy_user_files. Game data is not copied: it re-seeds
// from the bundled release data (or re-downloads).
//
// Game data comes in two layouts (see db::has_game_data): the
// HungerMine split files (items.json, quests.json, ... plus icons/)
// and the legacy companion db.json (+ images/, maps/ sidecars).
// The loader prefers the HungerMine layout when both are present.
//
// Resolution order (resolve_data_dir):
// 1. HUNGER_OVERLAY_DATA env var if set (and it exists)
// 2. %APPDATA%/hunger-overlay-r/data, once populated (seeded from
//    the bundled release data or downloaded — see below); this is
//    the long-term home so data survives exe replacement/self-update
// 3. Development layouts: ./data, ../HungerOverlay/data (sibling
//    repo), ../HungerMine/data, exe-relative equivalents — used
//    directly here, never seeded
// 4. Bundled release data next to the exe (<exe>/data)
// 5. The %APPDATA% path (empty; the Settings download fills it)
//
// resolve_with_seed additionally copies a bundled release data/
// into %APPDATA% on first run (see seed_data), so a release zip's
// data outlives the folder the zip was extracted to. In a dev
// checkout it instead seeds the HungerMine sibling (../HungerMine/
// data) into %APPDATA% once per HungerMine manifest generation
// (see seed_mine_data), preserving overlay files already there.
use std::{
    env, fs, io, thread,
    path::{Path, PathBuf},
    time::Duration,
};

const STAMP: &str = ".seed-version";

/// Per-user folder name under %APPDATA% (this app only — distinct
/// from the Electron overlay's `hunger-overlay`).
const APP_DIR: &str = "hunger-overlay-r";
/// Pre-rename shared folder (the Electron app's userData).
const LEGACY_APP_DIR: &str = "hunger-overlay";
/// Sentinel recording that legacy user files were migrated here.
const MIGRATED_STAMP: &str = ".migrated-from-hunger-overlay";

/// The long-term per-user data folder: %APPDATA%/hunger-overlay-r/data.
pub fn appdata_data_dir() -> PathBuf {
    user_data_dir().join("data")
}

fn has_db(dir: &Path) -> bool {
    crate::db::has_game_data(dir)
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
    for candidate in [
        "data",
        "../HungerOverlay/data",
        "../../HungerOverlay/data",
        "../HungerMine/data",
        "../../HungerMine/data",
    ] {
        let p = PathBuf::from(candidate);
        if has_db(&p) {
            return Some(p);
        }
    }
    let exe = exe_dir()?;
    for rel in [
        "../data",
        "../../HungerOverlay/data",
        "../HungerMine/data",
        "../../../HungerMine/data",
    ] {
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
    // One-time migration of user-owned files from the pre-rename
    // shared folder. Best-effort: a failure must not block startup
    // (settings simply fall back to defaults and game data seeds
    // as usual).
    if let Err(e) = migrate_legacy_user_files(&legacy_user_data_dir(), &user_data_dir()) {
        eprintln!("legacy user-data migration failed: {e}");
    }
    if let Some(p) = env_data_dir() {
        return p;
    }
    let appdata = appdata_data_dir();
    // Dev HungerMine sibling: seed its split files + icons into
    // %APPDATA% (once per manifest generation) and use the merged
    // folder, which keeps the legacy overlay files (db.json images,
    // maps sidecars, icon index, progress) alongside.
    if let Some(src) = mine_seed_source() {
        match seed_mine_data(&src, &appdata) {
            Ok(_) if has_db(&appdata) => return appdata,
            Ok(_) => {}
            Err(e) => eprintln!("HungerMine seed failed: {e}"),
        }
    }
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

fn user_dir_named(app_dir: &str, dot_dir: &str) -> PathBuf {
    if let Ok(appdata) = env::var("APPDATA") {
        return PathBuf::from(appdata).join(app_dir);
    }
    if let Ok(home) = env::var("USERPROFILE").or_else(|_| env::var("HOME")) {
        return PathBuf::from(home).join(dot_dir);
    }
    PathBuf::from(".")
}

pub fn user_data_dir() -> PathBuf {
    user_dir_named(APP_DIR, ".hunger-overlay-r")
}

/// The pre-rename shared per-user folder (Electron `userData`).
fn legacy_user_data_dir() -> PathBuf {
    user_dir_named(LEGACY_APP_DIR, ".hunger-overlay")
}

/// Copy user-owned files from the legacy shared folder into the
/// current one, once (guarded by `MIGRATED_STAMP` in `new`):
/// settings, imported/local progress, and the Teach icon tree.
/// Copy-if-missing only — files the user already has under the new
/// name win, and the legacy folder is left untouched (the Electron
/// app may still use it). Game data is deliberately not copied:
/// it re-seeds from the bundled release data or re-downloads, and
/// copying ~270 MB of images for a folder rename would be waste.
pub fn migrate_legacy_user_files(legacy: &Path, new: &Path) -> io::Result<()> {
    let stamp = new.join(MIGRATED_STAMP);
    if stamp.exists() {
        return Ok(());
    }
    fs::create_dir_all(new)?;
    copy_if_missing(
        &legacy.join("overlay-settings.json"),
        &new.join("overlay-settings.json"),
    )?;
    let legacy_data = legacy.join("data");
    let new_data = new.join("data");
    for file in ["progress.json", "journal-progress.json"] {
        copy_if_missing(&legacy_data.join(file), &new_data.join(file))?;
    }
    copy_tree_if_missing(&legacy_data.join("icons"), &new_data.join("icons"))?;
    fs::write(stamp, "")?;
    Ok(())
}

fn copy_if_missing(src: &Path, dst: &Path) -> io::Result<()> {
    if dst.exists() || !src.exists() {
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(src, dst)?;
    Ok(())
}

fn copy_tree_if_missing(src: &Path, dst: &Path) -> io::Result<()> {
    if !src.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree_if_missing(&entry.path(), &target)?;
        } else {
            copy_if_missing(&entry.path(), &target)?;
        }
    }
    Ok(())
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

/// Sentinel recording which HungerMine manifest generation was
/// last seeded into this data dir.
const MINE_STAMP: &str = ".hungermine-stamp";

/// Split-file JSONs copied from a HungerMine data dir. Map data
/// (`maps/`, `maps-img/`) is intentionally not copied yet — the
/// Map tab still uses the companion sidecars already in %APPDATA%.
const MINE_FILES: [&str; 23] = [
    "manifest.json",
    "items.json",
    "recipes.json",
    "quests.json",
    "characters.json",
    "professions.json",
    "npcs.json",
    "bestiary.json",
    "effects.json",
    "traps.json",
    "gathering.json",
    "loot.json",
    "containers.json",
    "categories.json",
    "skins.json",
    "mastery.json",
    "spawners.json",
    "raids.json",
    "brushes.json",
    "icons.json",
    "maps.json",
    "map-textures.json",
    "quest-points.json",
];

/// Locate a HungerMine data checkout to seed from: `$HUNGER_MINE_DATA`,
/// else the sibling repo relative to the working dir / exe.
pub fn mine_seed_source() -> Option<PathBuf> {
    if let Ok(d) = env::var("HUNGER_MINE_DATA") {
        let p = PathBuf::from(d);
        if p.join("items.json").exists() {
            return Some(p);
        }
    }
    for candidate in ["../HungerMine/data", "../../HungerMine/data"] {
        let p = PathBuf::from(candidate);
        if p.join("items.json").exists() {
            return Some(p);
        }
    }
    let exe = exe_dir()?;
    for rel in [
        "../HungerMine/data",
        "../../../HungerMine/data",
        "../../../../HungerMine/data",
    ] {
        let p = exe.join(rel);
        if p.join("items.json").exists() {
            return Some(p);
        }
    }
    None
}

fn mine_generated_at(src: &Path) -> Option<String> {
    let s = fs::read_to_string(src.join("manifest.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    v.get("generatedAt")?.as_str().map(str::to_string)
}

/// Copy the HungerMine split files + `icons/` tree from `src` into
/// `target` (%APPDATA% data dir) when the manifest generation
/// changed. Existing overlay files in `target` (legacy db.json,
/// hashed images, maps sidecars, icon index, user progress/Teach
/// icons) are preserved. Returns whether a copy happened.
pub fn seed_mine_data(src: &Path, target: &Path) -> io::Result<bool> {
    let stamp = mine_generated_at(src).unwrap_or_default();
    let stamp_file = target.join(MINE_STAMP);
    if !stamp.is_empty() {
        if let Ok(last) = fs::read_to_string(&stamp_file) {
            if last.trim() == stamp {
                return Ok(false);
            }
        }
    }
    fs::create_dir_all(target)?;
    for f in MINE_FILES {
        let s = src.join(f);
        if s.exists() {
            fs::copy(&s, target.join(f))?;
        }
    }
    let icons = src.join("icons");
    if icons.is_dir() {
        copy_dir_recursive(&icons, &target.join("icons"))?;
    }
    // Map point files (loot-spawner spots for container-drop
    // synthesis in quest_markers): only the JSONs, not maps-img/.
    // They sit alongside the legacy maps/raw + pois sidecars.
    let mine_maps = src.join("maps");
    if mine_maps.is_dir() {
        let dst_maps = target.join("maps");
        fs::create_dir_all(&dst_maps)?;
        for entry in fs::read_dir(&mine_maps)? {
            let entry = entry?;
            let name = entry.file_name();
            if entry.file_type()?.is_file()
                && name.to_string_lossy().ends_with(".json")
            {
                fs::copy(entry.path(), dst_maps.join(&name))?;
            }
        }
    }
    if !stamp.is_empty() {
        fs::write(&stamp_file, &stamp)?;
    }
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

/// Whether an on-disk partial download may be resumed: it must be
/// non-empty and (when the target size is known) strictly smaller
/// than the target — a partial at least as large as the target
/// cannot be a prefix of it (complete file from another asset, or
/// an oversized leftover), so resuming would splice two zips.
fn resumable_partial(partial_len: u64, expected_size: Option<u64>) -> bool {
    partial_len > 0 && expected_size.is_none_or(|expected| partial_len < expected)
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
    // A checksum mismatch after resuming usually means the partial
    // came from a *different* asset (an older release's data zip —
    // several share the exact same size — or the upstream archive):
    // the resumed file is a splice of two zips. Delete it and retry
    // fresh in-call instead of failing the whole download.
    let mut downloaded = false;
    let mut last_err = String::new();
    for attempt in 0..3 {
        let partial_len = fs::metadata(&zip).map(|m| m.len()).unwrap_or(0);
        let resume = attempt == 0 && resumable_partial(partial_len, expected_size);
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
            match &expected_sha256 {
                Some(expected) => match crate::updater::sha256_file(&zip) {
                    Ok(actual) if actual.eq_ignore_ascii_case(expected) => break,
                    Ok(actual) => {
                        let _ = fs::remove_file(&zip);
                        last_err = format!(
                            "game data download failed checksum mismatch (expected {expected}, got {actual})"
                        );
                        downloaded = false;
                        continue;
                    }
                    Err(e) => return Err(e),
                },
                None => break,
            }
        }
    }
    if !downloaded {
        return Err(last_err);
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
                Err("downloaded archive has no game data (items.json or db.json)".to_string())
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
    fn resumable_partial_rejects_empty_and_complete_or_oversized_files() {
        assert!(!resumable_partial(0, None));
        assert!(!resumable_partial(0, Some(100)));
        assert!(resumable_partial(1, None));
        assert!(resumable_partial(50, Some(100)));
        assert!(!resumable_partial(100, Some(100)));
        assert!(!resumable_partial(150, Some(100)));
    }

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

    #[test]
    fn migrate_legacy_copies_user_files_once_without_overwriting() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp = env::temp_dir().join(format!("ho-migrate-{unique}"));
        let legacy = tmp.join("hunger-overlay");
        let new = tmp.join("hunger-overlay-r");
        fs::create_dir_all(legacy.join("data/icons/learned")).unwrap();
        fs::create_dir_all(new.join("data")).unwrap();
        fs::write(legacy.join("overlay-settings.json"), "old-settings").unwrap();
        fs::write(legacy.join("data/progress.json"), "legacy-progress").unwrap();
        fs::write(legacy.join("data/journal-progress.json"), "legacy-journal").unwrap();
        fs::write(legacy.join("data/db.json"), "electron-db").unwrap();
        fs::write(legacy.join("data/icons/learned/a.png"), "png").unwrap();
        fs::write(legacy.join("data/icons/suggestions.json"), "{}").unwrap();
        // A file the user already has under the new name must win.
        fs::write(new.join("data/progress.json"), "mine").unwrap();

        migrate_legacy_user_files(&legacy, &new).unwrap();
        assert_eq!(
            fs::read_to_string(new.join("overlay-settings.json")).unwrap(),
            "old-settings"
        );
        assert_eq!(
            fs::read_to_string(new.join("data/progress.json")).unwrap(),
            "mine"
        );
        assert_eq!(
            fs::read_to_string(new.join("data/journal-progress.json")).unwrap(),
            "legacy-journal"
        );
        assert_eq!(
            fs::read_to_string(new.join("data/icons/learned/a.png")).unwrap(),
            "png"
        );
        // Game data is not migrated (it re-seeds/downloads), and the
        // legacy folder is left untouched for the Electron app.
        assert!(!new.join("data/db.json").exists());
        assert!(legacy.join("data/db.json").exists());
        assert!(new.join(MIGRATED_STAMP).exists());

        // Sentinel: later legacy changes are not picked up again.
        fs::write(legacy.join("overlay-settings.json"), "changed").unwrap();
        migrate_legacy_user_files(&legacy, &new).unwrap();
        assert_eq!(
            fs::read_to_string(new.join("overlay-settings.json")).unwrap(),
            "old-settings"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn seed_mine_data_copies_split_files_once_per_generation_keeping_user_files() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp = env::temp_dir().join(format!("ho-mine-seed-{unique}"));
        let src = tmp.join("HungerMine").join("data");
        let target = tmp.join("appdata").join("data");
        fs::create_dir_all(src.join("icons")).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(
            src.join("manifest.json"),
            r#"{"generatedAt":"2026-12-28T16:01:58.542Z"}"#,
        )
        .unwrap();
        fs::write(src.join("items.json"), "v1").unwrap();
        fs::write(src.join("icons").join("T_X.png"), "png").unwrap();
        fs::create_dir_all(src.join("maps")).unwrap();
        fs::write(src.join("maps").join("Map01.json"), "{}").unwrap();
        // Pre-existing overlay/user files must survive seeding.
        fs::write(target.join("progress.json"), "mine").unwrap();
        fs::write(target.join("db.json"), "legacy").unwrap();
        fs::create_dir_all(target.join("maps").join("raw")).unwrap();
        fs::write(target.join("maps").join("raw").join("keep.txt"), "keep").unwrap();

        assert!(seed_mine_data(&src, &target).unwrap());
        assert_eq!(fs::read_to_string(target.join("items.json")).unwrap(), "v1");
        assert_eq!(
            fs::read_to_string(target.join("icons").join("T_X.png")).unwrap(),
            "png"
        );
        assert_eq!(
            fs::read_to_string(target.join("progress.json")).unwrap(),
            "mine"
        );
        assert_eq!(fs::read_to_string(target.join("db.json")).unwrap(), "legacy");
        // HungerMine map point files land next to the legacy sidecars.
        assert_eq!(
            fs::read_to_string(target.join("maps").join("Map01.json")).unwrap(),
            "{}"
        );
        assert_eq!(
            fs::read_to_string(target.join("maps").join("raw").join("keep.txt")).unwrap(),
            "keep"
        );

        // Same generation: no re-copy.
        fs::write(src.join("items.json"), "v2").unwrap();
        assert!(!seed_mine_data(&src, &target).unwrap());
        assert_eq!(fs::read_to_string(target.join("items.json")).unwrap(), "v1");

        // New generation: re-copy.
        fs::write(
            src.join("manifest.json"),
            r#"{"generatedAt":"2026-12-29T00:00:00.000Z"}"#,
        )
        .unwrap();
        assert!(seed_mine_data(&src, &target).unwrap());
        assert_eq!(fs::read_to_string(target.join("items.json")).unwrap(), "v2");
        let _ = fs::remove_dir_all(&tmp);
    }
}
