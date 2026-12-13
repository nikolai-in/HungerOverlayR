// Quest marker response classification and map index merging.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

const SITE_HOST: &str = "hunger-companion.com";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapHit {
    pub file: String,
    pub build: Option<String>,
    pub map_id: Option<String>,
    pub slug: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapIndex {
    pub build: Option<String>,
    pub maps: BTreeMap<String, String>,
    #[serde(rename = "capturedAt")]
    pub captured_at: Option<String>,
}

fn parse_url_host_and_path(url: &str) -> Option<(&str, &str)> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let (host, tail) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if host.is_empty() || host.contains(['?', '#']) {
        return None;
    }
    let path = tail.split(['?', '#']).next().unwrap_or("/");
    if path.split('/').any(|seg| seg == ".." || seg == ".") {
        return None;
    }
    Some((host, path))
}

pub fn classify_map_response(url: &str, document_url: &str, current_url: &str) -> Option<MapHit> {
    let (host, path) = parse_url_host_and_path(url)?;
    if host != SITE_HOST && !host.ends_with(&format!(".{SITE_HOST}")) {
        return None;
    }

    if let Some(rest) = path.strip_prefix("/api/expedition/v1/") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() == 2 {
            let build = parts[0];
            let file_name = parts[1];
            if !build.is_empty()
                && build
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
                && is_expedition_json(file_name)
            {
                return Some(MapHit {
                    file: format!("expedition/{file_name}"),
                    build: Some(build.to_string()),
                    map_id: None,
                    slug: None,
                });
            }
        }
    }

    let trimmed = path.trim_end_matches('/');
    if let Some(rest) = trimmed.strip_prefix("/api/maps/") {
        if let Some(id) = rest.strip_suffix("/points") {
            if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
                let slug = slug_from_page(current_url)
                    .or_else(|| slug_from_page(document_url))
                    .or_else(|| {
                        if is_tracker_home(current_url) {
                            Some("default".to_string())
                        } else {
                            None
                        }
                    });
                return Some(MapHit {
                    file: format!("points/{id}.json"),
                    build: None,
                    map_id: Some(id.to_string()),
                    slug,
                });
            }
        }
    }
    None
}

fn is_expedition_json(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".json") else {
        return false;
    };
    if let Some(lang) = stem
        .strip_prefix("quests.")
        .or_else(|| stem.strip_prefix("items."))
    {
        return lang.len() == 2 && lang.chars().all(|c| c.is_ascii_lowercase());
    }
    if let Some(map_name) = stem.strip_prefix("geo.") {
        return !map_name.is_empty()
            && map_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_');
    }
    if let Some(rest) = stem.strip_prefix("str.") {
        if let Some((map_name, lang)) = rest.rsplit_once('.') {
            return !map_name.is_empty()
                && map_name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
                && lang.len() == 2
                && lang.chars().all(|c| c.is_ascii_lowercase());
        }
    }
    false
}

pub fn slug_from_page(page_url: &str) -> Option<String> {
    let (_, path) = parse_url_host_and_path(page_url)?;
    let trimmed = path.trim_end_matches('/');
    let slug = trimmed
        .strip_prefix("/quest-tracker/")
        .or_else(|| trimmed.strip_prefix("/maps/"))?;
    if slug.is_empty()
        || slug == "group"
        || slug.contains('/')
        || !slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return None;
    }
    Some(slug.to_string())
}

fn is_tracker_home(page_url: &str) -> bool {
    parse_url_host_and_path(page_url)
        .map(|(_, path)| path.trim_end_matches('/') == "/quest-tracker")
        .unwrap_or(false)
}

pub fn merge_index(existing: Option<&MapIndex>, hit: &MapHit, now: &str) -> MapIndex {
    let mut out = existing.cloned().unwrap_or_default();
    out.captured_at = Some(now.to_string());
    if let Some(build) = &hit.build {
        out.build = Some(build.clone());
    }
    if let (Some(map_id), Some(slug)) = (&hit.map_id, &hit.slug) {
        if !(slug == "default" && out.maps.contains_key(map_id)) {
            out.maps.insert(map_id.clone(), slug.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: &str = "https://hunger-companion.com";
    const B: &str = "https://hunger-companion.com/api/expedition/v1/ea-51749-hotfix-r1.c22aca72";

    #[test]
    fn keeps_expedition_files_under_their_own_names() {
        assert_eq!(
            classify_map_response(
                &format!("{B}/geo.Map02.json"),
                &format!("{S}/quest-tracker/chateau"),
                ""
            ),
            Some(MapHit {
                file: "expedition/geo.Map02.json".to_string(),
                build: Some("ea-51749-hotfix-r1.c22aca72".to_string()),
                map_id: None,
                slug: None,
            })
        );
        assert_eq!(
            classify_map_response(&format!("{B}/str.Chateau.en.json"), "", "")
                .unwrap()
                .file,
            "expedition/str.Chateau.en.json"
        );
        assert_eq!(
            classify_map_response(&format!("{B}/quests.en.json"), "", "")
                .unwrap()
                .file,
            "expedition/quests.en.json"
        );
        assert_eq!(
            classify_map_response(&format!("{B}/items.en.json"), "", "")
                .unwrap()
                .file,
            "expedition/items.en.json"
        );
    }

    #[test]
    fn points_are_tied_to_the_map_slug_of_the_page_on_screen() {
        assert_eq!(
            classify_map_response(
                &format!("{S}/api/maps/7/points"),
                &format!("{S}/"),
                &format!("{S}/quest-tracker/chateau?quest=Q")
            ),
            Some(MapHit {
                file: "points/7.json".to_string(),
                build: None,
                map_id: Some("7".to_string()),
                slug: Some("chateau".to_string()),
            })
        );
        assert_eq!(
            classify_map_response(
                &format!("{S}/api/maps/2/points"),
                &format!("{S}/quest-tracker"),
                &format!("{S}/quest-tracker")
            )
            .unwrap()
            .slug
            .as_deref(),
            Some("default")
        );
        assert_eq!(
            classify_map_response(
                &format!("{S}/api/maps/9/points"),
                &format!("{S}/"),
                &format!("{S}/")
            )
            .unwrap()
            .slug,
            None
        );
    }

    #[test]
    fn ignores_other_endpoints_other_hosts_and_odd_paths() {
        assert_eq!(
            classify_map_response(&format!("{S}/api/ev"), &format!("{S}/maps/chateau"), ""),
            None
        );
        assert_eq!(
            classify_map_response(&format!("{S}/api/preferences/gather"), "", ""),
            None
        );
        assert_eq!(
            classify_map_response(&format!("{B}/../secret.json"), "", ""),
            None
        );
        assert_eq!(
            classify_map_response(&format!("{B}/sub/geo.Map01.json"), "", ""),
            None
        );
        assert_eq!(
            classify_map_response(
                "https://evil.example/api/maps/7/points",
                &format!("{S}/maps/chateau"),
                ""
            ),
            None
        );
        assert_eq!(
            slug_from_page(&format!("{S}/quest-tracker/group/abc")),
            None
        );
        assert_eq!(classify_map_response("not a url", "", ""), None);
    }

    #[test]
    fn index_keeps_build_and_map_ids_real_slug_beats_default() {
        let i = merge_index(
            None,
            &MapHit {
                file: "x".to_string(),
                build: Some("b1".to_string()),
                map_id: None,
                slug: None,
            },
            "t1",
        );
        let i = merge_index(
            Some(&i),
            &MapHit {
                file: "points/2.json".to_string(),
                build: None,
                map_id: Some("2".to_string()),
                slug: Some("jacques-bridge".to_string()),
            },
            "t2",
        );
        let i = merge_index(
            Some(&i),
            &MapHit {
                file: "points/2.json".to_string(),
                build: None,
                map_id: Some("2".to_string()),
                slug: Some("default".to_string()),
            },
            "t3",
        );
        let i = merge_index(
            Some(&i),
            &MapHit {
                file: "points/7.json".to_string(),
                build: None,
                map_id: Some("7".to_string()),
                slug: Some("chateau".to_string()),
            },
            "t4",
        );
        assert_eq!(i.build.as_deref(), Some("b1"));
        assert_eq!(i.captured_at.as_deref(), Some("t4"));
        assert_eq!(i.maps.get("2").map(String::as_str), Some("jacques-bridge"));
        assert_eq!(i.maps.get("7").map(String::as_str), Some("chateau"));
    }
}
