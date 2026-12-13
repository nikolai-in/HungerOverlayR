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
    let asset = release
        .assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with("-portable.exe"))?;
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
