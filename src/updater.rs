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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateOffer {
    pub version: String,
    pub url: String,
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
    let sha256 = asset
        .digest
        .as_deref()
        .and_then(|d| {
            d.strip_prefix("sha256:")
                .or_else(|| d.strip_prefix("SHA256:"))
        })
        .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|h| h.to_ascii_lowercase());
    Some(UpdateOffer {
        version,
        url,
        size: asset.size,
        sha256,
        page: release.html_url.clone(),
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

const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/nikolai-in/HungerOverlayR/releases/latest";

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
}
