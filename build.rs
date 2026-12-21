use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc() -> Option<PathBuf> {
    // On PATH?
    if Command::new("rc.exe")
        .arg("/?")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success() || s.code() == Some(1))
        .unwrap_or(false)
    {
        return Some(PathBuf::from("rc.exe"));
    }
    // Windows SDK installs (newest first).
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(kits)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    versions.sort();
    for v in versions.iter().rev() {
        let candidate = v.join("x64").join("rc.exe");
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

/// Ask a running overlay instance to exit before (re)linking.
///
/// Windows locks a running executable against being overwritten, so
/// `cargo run` cannot relink HungerOverlay.exe while a previous
/// instance launched from the target directory is running. Writing
/// the replace-request file makes that instance exit itself (it
/// polls for the file in its event loop — see platform.rs
/// `write_replace_request`); we then wait briefly for it to
/// acknowledge by deleting the file. No-op when nothing is running
/// (e.g. CI). Keep the file name in sync with platform.rs.
#[cfg(windows)]
fn signal_running_instance() {
    let mut running = false;
    for pat in ["HungerOverlay.exe", "hunger-overlay-native.exe"] {
        let found = Command::new("tasklist")
            .args(["/FI", &format!("IMAGENAME eq {pat}"), "/NH"])
            .output()
            .map(|out| {
                String::from_utf8_lossy(&out.stdout)
                    .to_lowercase()
                    .contains(&pat.to_lowercase())
            })
            .unwrap_or(false);
        if found {
            running = true;
            break;
        }
    }
    if !running {
        return;
    }
    let path = std::env::temp_dir().join("hunger-overlay-replace-request.txt");
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    if std::fs::write(&path, format!("{}:{millis}", std::process::id())).is_err() {
        return;
    }
    // The running instance deletes the file when it honours the
    // request (up to ~5 s: its poll tick can be 2 s while hidden).
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if !path.exists() {
            return;
        }
    }
    println!(
        "cargo:warning=a running overlay instance did not exit on replace request; \
         close it manually if linking HungerOverlay.exe fails"
    );
}

fn git_output(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn main() {
    // Dev builds (cargo run) show the commit in the version label:
    // GIT_COMMIT_HASH (short) + GIT_COMMIT_DIRTY=1 when the tree has
    // uncommitted or untracked changes. Absent outside a git checkout.
    // No rerun-if-changed for .git either (see below): the hash rides
    // the default rerun-on-any-package-change and refreshes on the
    // next build after a commit/edit.
    if let Some(hash) = git_output(&["rev-parse", "--short=8", "HEAD"]) {
        println!("cargo:rustc-env=GIT_COMMIT_HASH={hash}");
        let dirty = git_output(&["status", "--porcelain"]).is_some_and(|s| !s.is_empty());
        println!(
            "cargo:rustc-env=GIT_COMMIT_DIRTY={}",
            if dirty { "1" } else { "0" }
        );
    }
    // No rerun-if-changed directives on purpose: the default
    // (rerun when any package file changes) makes the icon compile
    // run before most links, which is also when
    // signal_running_instance must run to free the exe for relinking.
    #[cfg(windows)]
    signal_running_instance();
    #[cfg(windows)]
    {
        let Some(rc) = find_rc() else {
            println!("cargo:warning=rc.exe not found; building without embedded icon");
            return;
        };
        let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR set by cargo");
        let icon = std::path::absolute("assets/hunger-overlay.ico")
            .expect("absolute icon path")
            .to_string_lossy()
            .replace('\\', "/");
        let rc_path = Path::new(&out_dir).join("app.rc");
        let res_path = Path::new(&out_dir).join("app.res");
        std::fs::write(&rc_path, format!("1 ICON \"{icon}\"\n")).expect("write app.rc");
        let status = Command::new(&rc)
            .args(["/fo"])
            .arg(&res_path)
            .arg(&rc_path)
            .status()
            .expect("run rc.exe");
        assert!(status.success(), "rc.exe failed to compile resources");
        println!("cargo:rustc-link-arg={}", res_path.display());
    }
}
