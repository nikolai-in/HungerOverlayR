// Semver comparison and release asset selection for self-updates.
use std::{fs, io, path::Path};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Semver {
    nums: [i32; 3],
    pre: Option<String>,
}

fn parse_version(v: &str) -> Option<Semver> {
    let trimmed = v.trim().strip_prefix('v').unwrap_or_else(|| v.trim());
    let (core, pre) = match trimmed.split_once('-') {
        Some((c, p)) => {
            if p.is_empty()
                || !p
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-'))
            {
                return None;
            }
            (c, Some(p.to_string()))
        }
        None => (trimmed, None),
    };
    let mut parts = core.split('.');
    let major: i32 = parts.next()?.parse().ok()?;
    let minor: i32 = parts.next()?.parse().ok()?;
    let patch: i32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(Semver {
        nums: [major, minor, patch],
        pre,
    })
}

pub fn compare_versions(a: &str, b: &str) -> i32 {
    let (Some(pa), Some(pb)) = (parse_version(a), parse_version(b)) else {
        return 0;
    };
    for i in 0..3 {
        if pa.nums[i] != pb.nums[i] {
            return pa.nums[i] - pb.nums[i];
        }
    }
    match (&pa.pre, &pb.pre) {
        (None, None) => 0,
        (None, Some(_)) => 1,
        (Some(_), None) => -1,
        (Some(sa), Some(sb)) => compare_prerelease(sa, sb),
    }
}

fn compare_prerelease(a: &str, b: &str) -> i32 {
    for (pa, pb) in a.split('.').zip(b.split('.')) {
        if pa == pb {
            continue;
        }
        if let (Ok(na), Ok(nb)) = (pa.parse::<i64>(), pb.parse::<i64>()) {
            return if na > nb { 1 } else { -1 };
        }
        return if pa > pb { 1 } else { -1 };
    }
    let ca = a.split('.').count() as i32;
    let cb = b.split('.').count() as i32;
    ca - cb
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: Option<String>,
    pub size: Option<u64>,
    pub digest: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GithubRelease {
    pub tag_name: Option<String>,
    pub html_url: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

/// Command-line flag passed to the freshly installed executable when
/// it is relaunched by the old instance right before quitting. The old
/// instance still holds the single-instance mutex at that point, so
/// the new instance waits for it to be released (see
/// `platform::acquire_single_instance`) instead of exiting with
/// "already running".
pub const RELAUNCH_AFTER_UPDATE_ARG: &str = "--relaunched-after-update";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateOffer {
    pub version: String,
    pub url: String,
    /// Release asset file name, e.g. `HungerOverlay.exe`.
    /// Used as the install name when applying the update.
    pub asset_name: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
    pub page: Option<String>,
}

pub fn pick_update(release: Option<&GithubRelease>, current: &str) -> Option<UpdateOffer> {
    let release = release?;
    if release.draft || release.prerelease {
        return None;
    }
    let tag = release.tag_name.as_deref().unwrap_or("");
    let version = tag.strip_prefix('v').unwrap_or(tag).to_string();
    if parse_version(&version).is_none() || compare_versions(&version, current) <= 0 {
        return None;
    }
    let asset = release.assets.iter().find(|a| {
        let name = a.name.to_ascii_lowercase();
        // Current releases ship a plain HungerOverlay.exe (stable
        // name, updated in place); older ones used versioned names.
        name == "hungeroverlay.exe"
            || name.ends_with("-portable.exe")
            || name.ends_with("-windows-x64.exe")
    })?;
    let url = asset.browser_download_url.clone()?;
    let sha256 = asset_sha256(asset);
    Some(UpdateOffer {
        version,
        url,
        asset_name: asset.name.clone(),
        size: asset.size,
        sha256,
        page: release.html_url.clone(),
    })
}

/// SHA-256 hex digest of a release asset (GitHub's `digest` field),
/// normalised to lowercase; `None` when absent or malformed.
pub fn asset_sha256(asset: &ReleaseAsset) -> Option<String> {
    asset
        .digest
        .as_deref()
        .and_then(|d| {
            d.strip_prefix("sha256:")
                .or_else(|| d.strip_prefix("SHA256:"))
        })
        .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|h| h.to_ascii_lowercase())
}

/// Release asset carrying the downloadable game-data zip. The data
/// itself is never committed to git; the zip is uploaded manually to
/// each release (`hunger-overlay-data.zip`, versioned variants with
/// the same prefix accepted).
pub const DATA_ASSET_PREFIX: &str = "hunger-overlay-data";

/// First data-zip asset across `releases` (newest first, drafts
/// skipped), so a freshly published release whose data zip has not
/// been uploaded yet falls back to the previous release's data.
pub fn find_data_asset(releases: &[GithubRelease]) -> Option<&ReleaseAsset> {
    releases.iter().filter(|r| !r.draft).find_map(|r| {
        r.assets.iter().find(|a| {
            let n = a.name.to_ascii_lowercase();
            n == format!("{DATA_ASSET_PREFIX}.zip")
                || (n.starts_with(DATA_ASSET_PREFIX) && n.ends_with(".zip"))
        })
    })
}

pub fn swap_exe(exe: &Path, fresh: &Path) -> io::Result<()> {
    let old = exe.with_extension("exe.old");
    let _ = fs::remove_file(&old);
    fs::rename(exe, &old)?;
    if let Err(err) = fs::rename(fresh, exe) {
        let _ = fs::rename(&old, exe);
        return Err(err);
    }
    Ok(())
}

/// Destination path for installing `fresh` under the release asset
/// name (`HungerOverlay.exe` in the current exe's directory), so the
/// new version gets its proper file name instead of overwriting e.g.
/// a `...-v0.9.0-...` executable with new contents under the old
/// name. Only the file-name component of `asset_name` is used; an
/// empty or unusable name falls back to the current exe's file name.
fn beside_dest(exe: &Path, asset_name: &str) -> std::path::PathBuf {
    let name = Path::new(asset_name)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .or_else(|| exe.file_name().map(|n| n.to_string_lossy().into_owned()));
    match (exe.parent(), name) {
        (Some(dir), Some(name)) => dir.join(name),
        _ => exe.to_path_buf(),
    }
}

/// Install `fresh` next to `exe` under `asset_name`, leaving the
/// current (old) executable untouched, and return the installed path.
/// Falls back to `swap_exe` when the asset name resolves to the
/// current exe's own path (a running exe cannot be overwritten in
/// place, so it is renamed aside first, as in `swap_exe`).
pub fn install_beside(
    exe: &Path,
    fresh: &Path,
    asset_name: &str,
) -> io::Result<std::path::PathBuf> {
    let dest = beside_dest(exe, asset_name);
    if dest == exe {
        swap_exe(exe, fresh)?;
        return Ok(dest);
    }
    let _ = fs::remove_file(&dest);
    fs::rename(fresh, &dest)?;
    Ok(dest)
}

/// Install `fresh` as the replacement for `exe` under the release
/// asset name, renaming the current exe aside to `.exe.old` first
/// (a running exe cannot be overwritten in place). Falls back to
/// `swap_exe` when the asset name resolves to the current exe's
/// own path.
pub fn replace_exe(
    exe: &Path,
    fresh: &Path,
    asset_name: &str,
) -> io::Result<std::path::PathBuf> {
    let dest = beside_dest(exe, asset_name);
    if dest == exe {
        swap_exe(exe, fresh)?;
        return Ok(dest);
    }
    let _ = fs::remove_file(&dest);
    let old = exe.with_extension("exe.old");
    let _ = fs::remove_file(&old);
    fs::rename(exe, &old)?;
    if let Err(err) = fs::rename(fresh, &dest) {
        let _ = fs::rename(&old, exe);
        return Err(err);
    }
    Ok(dest)
}

const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/nikolai-in/HungerOverlayR/releases/latest";

const RELEASES_URL: &str =
    "https://api.github.com/repos/nikolai-in/HungerOverlayR/releases?per_page=10";

/// Fetch recent published releases (newest first) from GitHub, for
/// locating the manually uploaded game-data zip asset.
pub fn fetch_releases() -> Result<Vec<GithubRelease>, String> {
    #[cfg(windows)]
    {
        let output = crate::platform::hidden_command("curl.exe")
            .args([
                "-sL",
                "--fail",
                "-H",
                "Accept: application/vnd.github+json",
                "-H",
                "User-Agent: HungerOverlayR",
                RELEASES_URL,
            ])
            .output()
            .map_err(|e| format!("couldn't run curl: {e}"))?;
        if !output.status.success() {
            return Err(format!("GitHub request failed ({})", output.status));
        }
        serde_json::from_slice(&output.stdout).map_err(|e| format!("bad releases JSON: {e}"))
    }
    #[cfg(not(windows))]
    {
        Err("updates are only supported on Windows".to_string())
    }
}

/// Fetch the latest published release from GitHub (via curl.exe, like the
/// OCR/capture PowerShell integrations elsewhere in this codebase).
pub fn fetch_latest_release() -> Result<GithubRelease, String> {
    #[cfg(windows)]
    {
        let output = crate::platform::hidden_command("curl.exe")
            .args([
                "-sL",
                "--fail",
                "-H",
                "Accept: application/vnd.github+json",
                "-H",
                "User-Agent: HungerOverlayR",
                LATEST_RELEASE_URL,
            ])
            .output()
            .map_err(|e| format!("couldn't run curl: {e}"))?;
        if !output.status.success() {
            return Err(format!("GitHub request failed ({})", output.status));
        }
        serde_json::from_slice(&output.stdout).map_err(|e| format!("bad release JSON: {e}"))
    }
    #[cfg(not(windows))]
    {
        Err("updates are only supported on Windows".to_string())
    }
}

/// Download `url` to `dest` (following redirects), via curl.exe.
pub fn download_asset(url: &str, dest: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let status = crate::platform::hidden_command("curl.exe")
            .args(["-sL", "--fail", "-o"])
            .arg(dest)
            .arg(url)
            .status()
            .map_err(|e| format!("couldn't run curl: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("download failed ({status})"))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (url, dest);
        Err("updates are only supported on Windows".to_string())
    }
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let bytes = fs::read(path).map_err(|e| format!("couldn't read {}: {e}", path.display()))?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

pub fn cleanup(exe: &Path) {
    let old = exe.with_extension("exe.old");
    let part = exe.with_extension("exe.new.part");
    let _ = fs::remove_file(old);
    let _ = fs::remove_file(part);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_versions_orders_semver_releases_above_prereleases() {
        assert!(compare_versions("1.2.0", "1.1.9") > 0);
        assert!(compare_versions("v1.10.0", "1.9.0") > 0);
        assert_eq!(compare_versions("1.0.0", "v1.0.0"), 0);
        assert!(compare_versions("1.0.0", "1.0.0-beta.2") > 0);
        assert!(compare_versions("1.0.0-beta.10", "1.0.0-beta.2") > 0);
        assert_eq!(compare_versions("junk", "1.0.0"), 0);
    }

    #[test]
    fn parses_github_release_json_and_picks_windows_exe() {
        let sha = "b".repeat(64);
        let json = format!(
            r#"{{"tag_name":"v0.3.0","html_url":"https://github.com/o/r/releases/tag/v0.3.0","draft":false,"prerelease":false,"assets":[{{"name":"HungerOverlay-v0.3.0-windows-x64.zip","browser_download_url":"https://x/z.zip","size":10}},{{"name":"HungerOverlay-v0.3.0-windows-x64.exe","browser_download_url":"https://x/new.exe","size":20,"digest":"sha256:{sha}"}}]}}"#
        );
        let rel: GithubRelease = serde_json::from_str(&json).unwrap();
        let offer = pick_update(Some(&rel), "0.2.0").expect("windows exe asset selected");
        assert_eq!(offer.version, "0.3.0");
        assert_eq!(offer.asset_name, "HungerOverlay-v0.3.0-windows-x64.exe");
        assert_eq!(offer.url, "https://x/new.exe");
        assert_eq!(offer.sha256.as_deref(), Some(sha.as_str()));
    }

    #[test]
    fn pick_update_accepts_plain_hungeroverlay_exe_asset() {
        let rel = GithubRelease {
            tag_name: Some("v0.9.4".to_string()),
            html_url: None,
            draft: false,
            prerelease: false,
            assets: vec![
                ReleaseAsset {
                    name: "HungerOverlay-v0.9.4-windows-x64.zip".to_string(),
                    browser_download_url: Some("https://x/z.zip".to_string()),
                    size: Some(1),
                    digest: None,
                },
                ReleaseAsset {
                    name: "HungerOverlay.exe".to_string(),
                    browser_download_url: Some("https://x/HungerOverlay.exe".to_string()),
                    size: Some(3),
                    digest: None,
                },
            ],
        };
        let offer = pick_update(Some(&rel), "0.9.3").expect("plain HungerOverlay.exe selected");
        assert_eq!(offer.asset_name, "HungerOverlay.exe");
        assert_eq!(offer.url, "https://x/HungerOverlay.exe");
    }

    #[test]
    fn pick_update_takes_newer_release_with_portable_exe_and_digest() {
        let sha = "a".repeat(64);
        let rel = GithubRelease {
            tag_name: Some("v0.2.0".to_string()),
            html_url: Some("https://github.com/o/r/releases/tag/v0.2.0".to_string()),
            draft: false,
            prerelease: false,
            assets: vec![
                ReleaseAsset {
                    name: "notes.txt".to_string(),
                    browser_download_url: Some("https://x/notes.txt".to_string()),
                    size: Some(1),
                    digest: None,
                },
                ReleaseAsset {
                    name: "HungerOverlay-0.2.0-portable.exe".to_string(),
                    browser_download_url: Some("https://x/new.exe".to_string()),
                    size: Some(3),
                    digest: Some(format!("sha256:{sha}")),
                },
            ],
        };
        assert_eq!(
            pick_update(Some(&rel), "0.1.0"),
            Some(UpdateOffer {
                version: "0.2.0".to_string(),
                url: "https://x/new.exe".to_string(),
                asset_name: "HungerOverlay-0.2.0-portable.exe".to_string(),
                size: Some(3),
                sha256: Some(sha),
                page: Some("https://github.com/o/r/releases/tag/v0.2.0".to_string()),
            })
        );
        assert_eq!(pick_update(Some(&rel), "0.2.0"), None);
        let mut pre = rel.clone();
        pre.prerelease = true;
        assert_eq!(pick_update(Some(&pre), "0.1.0"), None);
    }

    #[test]
    fn find_data_asset_skips_releases_without_one_and_drafts() {
        let asset = |name: &str, url: &str| ReleaseAsset {
            name: name.to_string(),
            browser_download_url: Some(url.to_string()),
            size: Some(1),
            digest: Some(format!("sha256:{}", "c".repeat(64))),
        };
        let rel = |tag: &str, draft: bool, assets: Vec<ReleaseAsset>| GithubRelease {
            tag_name: Some(tag.to_string()),
            html_url: None,
            draft,
            prerelease: false,
            assets,
        };
        let releases = vec![
            // Newest release: data zip not uploaded yet.
            rel("v1.0.0", false, vec![asset("HungerOverlay.exe", "https://x/e.exe")]),
            // Draft with a data zip: skipped.
            rel(
                "v0.9.9",
                true,
                vec![asset("hunger-overlay-data.zip", "https://x/draft.zip")],
            ),
            // Previous published release carries the upload.
            rel(
                "v0.9.8",
                false,
                vec![
                    asset("HungerOverlay.exe", "https://x/e2.exe"),
                    asset("hunger-overlay-data-v0.9.8.zip", "https://x/data.zip"),
                ],
            ),
        ];
        let found = find_data_asset(&releases).expect("data asset from older release");
        assert_eq!(found.browser_download_url.as_deref(), Some("https://x/data.zip"));
        assert_eq!(asset_sha256(found).as_deref(), Some("c".repeat(64).as_str()));
        assert!(find_data_asset(&[]).is_none());
    }

    #[test]
    fn beside_dest_uses_sanitized_asset_name() {
        let exe = Path::new(r"C:\app\HungerOverlay-v0.9.1-windows-x64.exe");
        assert_eq!(
            beside_dest(exe, "HungerOverlay.exe"),
            Path::new(r"C:\app\HungerOverlay.exe")
        );
        // Path traversal in a hostile asset name is stripped.
        assert_eq!(
            beside_dest(exe, r"..\..\evil.exe"),
            Path::new(r"C:\app\evil.exe")
        );
        // Empty name falls back to the current exe path.
        assert_eq!(beside_dest(exe, ""), exe);
    }

    #[test]
    fn install_beside_keeps_old_exe_and_installs_under_asset_name() {
        let dir = std::env::temp_dir().join(format!(
            "hunger-overlay-updater-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        let exe = dir.join("HungerOverlay-v0.9.1-windows-x64.exe");
        let fresh = exe.with_extension("exe.new.part");
        fs::write(&exe, b"old").unwrap();
        fs::write(&fresh, b"new").unwrap();

        let dest = install_beside(&exe, &fresh, "HungerOverlay.exe").expect("install beside");
        assert_eq!(dest, dir.join("HungerOverlay.exe"));
        assert_eq!(fs::read(&exe).unwrap(), b"old");
        assert_eq!(fs::read(&dest).unwrap(), b"new");
        assert!(!fresh.exists());

        // Asset name resolving to the current exe falls back to swap:
        // current becomes `.exe.old`, fresh takes its place.
        let fresh2 = exe.with_extension("exe.new.part");
        fs::write(&fresh2, b"newer").unwrap();
        let dest2 = install_beside(&exe, &fresh2, "HungerOverlay-v0.9.1-windows-x64.exe")
            .expect("install over same name");
        assert_eq!(dest2, exe);
        assert_eq!(fs::read(&exe).unwrap(), b"newer");
        assert_eq!(fs::read(exe.with_extension("exe.old")).unwrap(), b"old");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_exe_installs_under_asset_name_and_renames_old_aside() {
        let dir = std::env::temp_dir().join(format!(
            "hunger-overlay-updater-replace-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        // A current binary still carrying an old versioned file name.
        let exe = dir.join("HungerOverlay-v0.9.0-windows-x64.exe");
        let fresh = exe.with_extension("exe.new.part");
        fs::write(&exe, b"v091").unwrap();
        fs::write(&fresh, b"v092").unwrap();

        let dest = replace_exe(&exe, &fresh, "HungerOverlay.exe").expect("replace exe");
        assert_eq!(dest, dir.join("HungerOverlay.exe"));
        assert_eq!(fs::read(&dest).unwrap(), b"v092");
        assert!(!exe.exists());
        assert_eq!(fs::read(exe.with_extension("exe.old")).unwrap(), b"v091");

        let _ = fs::remove_dir_all(&dir);
    }
}
