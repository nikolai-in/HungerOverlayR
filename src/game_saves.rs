// Reads Unreal SaveGame files (TrackedQuests.sav, VisitedItems.sav) and GameUserSettings.ini
// under %LOCALAPPDATA%\Hunger\Saved (read-only).
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::quest_markers::RawQuestsFile;

pub fn default_saved_dir() -> PathBuf {
    if let Ok(local) = env::var("LOCALAPPDATA") {
        return PathBuf::from(local).join("Hunger").join("Saved");
    }
    if let Ok(home) = env::var("USERPROFILE").or_else(|_| env::var("HOME")) {
        return PathBuf::from(home)
            .join("AppData")
            .join("Local")
            .join("Hunger")
            .join("Saved");
    }
    PathBuf::from("Hunger").join("Saved")
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeroProgress {
    pub pinned: Vec<String>,
    pub seen: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GameUserSettings {
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub fullscreen_mode: Option<i32>,
    pub culture: Option<String>,
    pub resolution_quality: Option<f64>,
    pub ultrawide: bool,
}

#[derive(Clone, Debug, Default)]
pub struct GameSavesState {
    pub tracked: BTreeMap<String, Vec<String>>,
    pub visited: BTreeMap<String, Vec<String>>,
    pub settings: Option<GameUserSettings>,
}

fn is_tag_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

pub fn hero_quest_tags(buf: &[u8], from: Option<&str>) -> Option<BTreeMap<String, Vec<String>>> {
    if !buf.starts_with(b"GVAS") {
        return None;
    }
    let slice = match from {
        Some(marker) => {
            let Some(at) = find_bytes(buf, marker.as_bytes()) else {
                return Some(BTreeMap::new());
            };
            &buf[at + marker.len()..]
        }
        None => buf,
    };

    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut current_hero: Option<String> = None;
    let mut i = 0;
    while i < slice.len() {
        if slice[i..].starts_with(b"Character.Hero.") {
            let start = i + b"Character.Hero.".len();
            let mut end = start;
            while end < slice.len() && is_tag_char(slice[end]) {
                end += 1;
            }
            if end > start {
                let hero = String::from_utf8_lossy(&slice[start..end]).to_ascii_lowercase();
                out.entry(hero.clone()).or_default();
                current_hero = Some(hero);
                i = end;
                continue;
            }
        } else if slice[i..].starts_with(b"Quest.") {
            let start = i + b"Quest.".len();
            let mut mid = start;
            while mid < slice.len() && is_tag_char(slice[mid]) {
                mid += 1;
            }
            if mid > start && mid < slice.len() && slice[mid] == b'.' {
                let mut end = mid + 1;
                while end < slice.len() && is_tag_char(slice[end]) {
                    end += 1;
                }
                if end > mid + 1 {
                    let tag = String::from_utf8_lossy(&slice[i..end]).to_string();
                    if let Some(hero) = &current_hero {
                        let list = out.entry(hero.clone()).or_default();
                        if !list.contains(&tag) {
                            list.push(tag);
                        }
                    }
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    Some(out)
}

pub fn parse_tracked_quests(buf: &[u8]) -> Option<BTreeMap<String, Vec<String>>> {
    hero_quest_tags(buf, Some("UserPinnedQuests"))
}

pub fn parse_visited_quests(buf: &[u8]) -> Option<BTreeMap<String, Vec<String>>> {
    hero_quest_tags(buf, Some("VisitedQuests"))
}

pub fn parse_user_settings(text: Option<&str>) -> Option<GameUserSettings> {
    let text = text.filter(|t| !t.is_empty())?;
    let get = |key: &str| -> Option<String> {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix(key).and_then(|r| r.strip_prefix('=')) {
                return Some(rest.trim().to_string());
            }
        }
        None
    };
    let num_i32 = |key: &str| -> Option<i32> { get(key)?.parse::<i32>().ok() };
    let num_f64 =
        |key: &str| -> Option<f64> { get(key)?.parse::<f64>().ok().filter(|v| v.is_finite()) };
    Some(GameUserSettings {
        width: num_i32("ResolutionSizeX"),
        height: num_i32("ResolutionSizeY"),
        fullscreen_mode: num_i32("FullscreenMode"),
        culture: get("Culture"),
        resolution_quality: num_f64("sg.ResolutionQuality"),
        ultrawide: get("bUltrawideMode").as_deref() == Some("True"),
    })
}

pub fn mode_name(mode: Option<i32>) -> Option<&'static str> {
    match mode {
        Some(0) => Some("fullscreen"),
        Some(1) => Some("borderless"),
        Some(2) => Some("windowed"),
        _ => None,
    }
}

pub fn settings_warnings(s: Option<&GameUserSettings>) -> Vec<String> {
    let Some(s) = s else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if s.fullscreen_mode == Some(0) {
        out.push("The game is in exclusive fullscreen: the overlay runs in non-activating mode (clicks and marker draws won't steal focus), but windowed fullscreen (borderless) is still smoother if the game flickers or reloads.".to_string());
    }
    if let Some(culture) = &s.culture {
        if !culture.is_empty() && !culture.to_ascii_lowercase().starts_with("en") {
            out.push(format!(
                "The game language is \"{culture}\": Journal sync reads English quest titles only."
            ));
        }
    }
    out
}

pub fn tags_to_slugs(tags: &[String], quests_json: Option<&RawQuestsFile>) -> Vec<String> {
    let Some(qj) = quests_json else {
        return Vec::new();
    };
    tags.iter()
        .filter_map(|t| qj.quests.get(t).map(|q| q.slug.clone()))
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn game_progress(
    state: &GameSavesState,
    quests_json: Option<&RawQuestsFile>,
) -> BTreeMap<String, HeroProgress> {
    let mut out: BTreeMap<String, HeroProgress> = BTreeMap::new();
    for (hero, tags) in &state.tracked {
        out.entry(hero.clone()).or_default().pinned = tags_to_slugs(tags, quests_json);
    }
    for (hero, tags) in &state.visited {
        out.entry(hero.clone()).or_default().seen = tags_to_slugs(tags, quests_json);
    }
    out
}

pub fn read_game_saves(dir: &Path) -> GameSavesState {
    let saves = dir.join("SaveGames");
    let ini = dir
        .join("Config")
        .join("Windows")
        .join("GameUserSettings.ini");
    let tracked = fs::read(saves.join("TrackedQuests.sav"))
        .ok()
        .and_then(|b| parse_tracked_quests(&b))
        .unwrap_or_default();
    let visited = fs::read(saves.join("VisitedItems.sav"))
        .ok()
        .and_then(|b| parse_visited_quests(&b))
        .unwrap_or_default();
    let settings = fs::read_to_string(ini)
        .ok()
        .and_then(|s| parse_user_settings(Some(&s)));
    GameSavesState {
        tracked,
        visited,
        settings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quest_markers::RawQuestDef;

    fn gvas(parts: &[&str]) -> Vec<u8> {
        let mut buf = b"GVAS\x03\x00\x00\x00++RLH+EA-1.0\x00".to_vec();
        for p in parts {
            buf.extend_from_slice(&[(p.len() + 1) as u8, 0, 0, 0]);
            buf.extend_from_slice(p.as_bytes());
            buf.push(0);
            buf.extend_from_slice(&[0x13, 0x37]);
        }
        buf
    }

    #[test]
    fn parses_tracked_and_visited_quests_and_converts_tags() {
        let tracked_buf = gvas(&[
            "/Script/Hunger.UserTrackedQuests",
            "UserPinnedQuests",
            "MapProperty",
            "HeroCharacterTag",
            "TagName",
            "Character.Hero.Eva",
            "Tags",
            "GameplayTag",
            "Quest.Eloise.Q02",
            "Quest.Louis.Q02",
            "Quest.Piro.Q03",
            "None",
            "Character.Hero.Gabriel",
            "Quest.Eloise.DQ01",
            "None",
        ]);
        let visited_buf = gvas(&[
            "/Script/Hunger.VisitedMenuItemsSaveGame",
            "VisitedMaps",
            "Character.Hero.Eva",
            "ID_Map_Epic_M02_01a",
            "VisitedQuests",
            "MapProperty",
            "Character.Hero.Eva",
            "VisitedQuestsArray",
            "Quest.Eloise.Q01",
            "Quest.Eloise.Q02",
            "Quest.Eloise.Q01",
        ]);

        let tracked = parse_tracked_quests(&tracked_buf).unwrap();
        assert_eq!(
            tracked["eva"],
            vec!["Quest.Eloise.Q02", "Quest.Louis.Q02", "Quest.Piro.Q03"]
        );
        assert_eq!(tracked["gabriel"], vec!["Quest.Eloise.DQ01"]);

        let visited = parse_visited_quests(&visited_buf).unwrap();
        assert_eq!(visited["eva"], vec!["Quest.Eloise.Q01", "Quest.Eloise.Q02"]);

        assert_eq!(parse_tracked_quests(b""), None);
        assert_eq!(parse_tracked_quests(b"\0\0\0\0Quest.Eloise.Q02"), None);

        let mut quests = BTreeMap::new();
        for (k, slug) in [
            ("Quest.Eloise.Q01", "the-gavroche-family"),
            ("Quest.Eloise.Q02", "last-embers"),
            ("Quest.Louis.Q02", "gardon-s-gambit"),
            ("Quest.Piro.Q03", "seeing-clearly"),
        ] {
            quests.insert(
                k.to_string(),
                RawQuestDef {
                    slug: slug.to_string(),
                    ..Default::default()
                },
            );
        }
        let qj = RawQuestsFile {
            quests,
            ..Default::default()
        };
        let gp = game_progress(
            &GameSavesState {
                tracked,
                visited,
                settings: None,
            },
            Some(&qj),
        );
        assert_eq!(
            gp["eva"],
            HeroProgress {
                pinned: vec![
                    "last-embers".to_string(),
                    "gardon-s-gambit".to_string(),
                    "seeing-clearly".to_string(),
                ],
                seen: vec!["the-gavroche-family".to_string(), "last-embers".to_string(),],
            }
        );
        assert_eq!(gp["gabriel"], HeroProgress::default());
    }

    #[test]
    fn parse_user_settings_and_warnings() {
        let ini = "[/Script/Hunger.RLHGameUserSettings]\nCulture=en\nResolutionSizeX=3440\nResolutionSizeY=1440\nFullscreenMode=1\nbUltrawideMode=False\n";
        let s = parse_user_settings(Some(ini)).unwrap();
        assert_eq!(s.width, Some(3440));
        assert_eq!(s.height, Some(1440));
        assert_eq!(s.fullscreen_mode, Some(1));
        assert_eq!(s.culture.as_deref(), Some("en"));
        assert!(settings_warnings(Some(&s)).is_empty());

        let warn_s = GameUserSettings {
            fullscreen_mode: Some(0),
            culture: Some("fr".to_string()),
            ..s
        };
        assert_eq!(settings_warnings(Some(&warn_s)).len(), 2);
        assert_eq!(parse_user_settings(None), None);
    }
}
