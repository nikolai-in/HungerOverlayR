// Where the overlay keeps data/ and settings.
// In development / portable layout it looks for:
// 1. HUNGER_OVERLAY_DATA env var if set
// 2. ./data
// 3. ../HungerOverlay/data (sibling repo data in workspace)
// 4. %APPDATA%/hunger-overlay/data
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

const STAMP: &str = ".seed-version";

pub fn resolve_data_dir() -> PathBuf {
    if let Ok(custom) = env::var("HUNGER_OVERLAY_DATA") {
        let p = PathBuf::from(custom);
        if p.exists() {
            return p;
        }
    }
    for candidate in ["data", "../HungerOverlay/data", "../../HungerOverlay/data"] {
        let p = PathBuf::from(candidate);
        if p.join("db.json").exists() || p.exists() {
            return p;
        }
    }
    if let Some(exe) = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        for rel in ["data", "../data", "../../HungerOverlay/data"] {
            let p = exe.join(rel);
            if p.join("db.json").exists() {
                return p;
            }
        }
    }
    user_data_dir().join("data")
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
