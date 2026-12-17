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

fn main() {
    println!("cargo:rerun-if-changed=assets/hunger-overlay.ico");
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
        std::fs::write(&rc_path, format!("1 ICON \"{icon}\"\n"))
            .expect("write app.rc");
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
