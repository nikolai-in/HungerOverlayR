// Decodes the site's local-storage progress (data/progress.json) into per-character sets,
// and merges local Journal syncs, hand marks, and in-game save pins.
use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{db::Record, game_saves::HeroProgress, journal::prerequisites};

pub const LOCAL_CHARACTER: &str = "me";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawProgressFile {
    #[serde(rename = "importedAt")]
    pub imported_at: Option<String>,
    #[serde(default)]
    pub keys: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CharacterProgress {
    #[serde(default)]
    pub done: Vec<String>,
    #[serde(default)]
    pub tracked: Vec<String>,
    #[serde(rename = "objDone", default)]
    pub obj_done: Vec<String>,
    #[serde(default)]
    pub active: Vec<String>,
    #[serde(default)]
    pub marked: Vec<String>,
    #[serde(default)]
    pub unmarked: Vec<String>,
    #[serde(rename = "gamePinned", default)]
    pub game_pinned: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodedProgress {
    #[serde(rename = "importedAt")]
    pub imported_at: Option<String>,
    pub account: bool,
    pub characters: BTreeMap<String, CharacterProgress>,
    #[serde(rename = "syncedAt")]
    pub synced_at: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalCharacterProgress {
    #[serde(default)]
    pub active: Vec<String>,
    #[serde(default)]
    pub done: Vec<String>,
    #[serde(default)]
    pub marked: Vec<String>,
    #[serde(default)]
    pub unmarked: Vec<String>,
    /// Objectives ticked off locally (merged over imported obj_done).
    #[serde(rename = "objDone", default)]
    pub obj_done: Vec<String>,
    /// Imported/game objective-dones the user unticked locally.
    #[serde(rename = "objUndone", default)]
    pub obj_undone: Vec<String>,
    #[serde(rename = "syncedAt")]
    pub synced_at: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalProgress {
    #[serde(default)]
    pub characters: BTreeMap<String, LocalCharacterProgress>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncChange {
    pub added: Vec<String>,
    pub active: usize,
}

fn parse_set(raw: &str) -> Vec<String> {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    match val {
        Value::Array(arr) => arr
            .into_iter()
            .map(|v| match v {
                Value::String(s) => s,
                other => other.to_string(),
            })
            .collect(),
        Value::Object(map) => map
            .into_iter()
            .filter(|(_, v)| is_truthy(v))
            .map(|(k, _)| k)
            .collect(),
        _ => Vec::new(),
    }
}

fn is_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn parse_key(k: &str) -> Option<(&str, &str, &str)> {
    let rest = k.strip_prefix("hc_progress:")?;
    let mut parts = rest.split(':');
    let owner = parts.next()?;
    let character = parts.next()?;
    let suffix = parts.next()?;
    if parts.next().is_some() || owner.is_empty() || character.is_empty() {
        return None;
    }
    let kind = suffix.strip_prefix("hunger_")?;
    if matches!(kind, "quest_done" | "quest_tracked" | "obj_done") {
        Some((owner, character, kind))
    } else {
        None
    }
}

pub fn decode_progress(progress: Option<&RawProgressFile>) -> Option<DecodedProgress> {
    let progress = progress?;
    if progress.keys.is_empty() && progress.imported_at.is_none() {
        return None;
    }
    let mut by_owner: BTreeMap<String, BTreeMap<String, CharacterProgress>> = BTreeMap::new();
    for (k, raw) in &progress.keys {
        let Some((owner, character, kind)) = parse_key(k) else {
            continue;
        };
        let c = by_owner
            .entry(owner.to_string())
            .or_default()
            .entry(character.to_string())
            .or_default();
        let parsed = parse_set(raw);
        match kind {
            "quest_done" => c.done = parsed,
            "quest_tracked" => c.tracked = parsed,
            "obj_done" => c.obj_done = parsed,
            _ => {}
        }
    }
    let mut owners: Vec<String> = by_owner.keys().cloned().collect();
    owners.sort_by_key(|o| o == "guest");
    let account = owners.iter().any(|o| o != "guest");
    let mut characters = BTreeMap::new();
    for o in owners {
        if let Some(chars) = by_owner.remove(&o) {
            for (name, c) in chars {
                characters.entry(name).or_insert(c);
            }
        }
    }
    Some(DecodedProgress {
        imported_at: progress.imported_at.clone(),
        account,
        characters,
        synced_at: None,
    })
}

pub fn available_quests<'a>(quests: &'a [Record], done: &[String]) -> Vec<&'a Record> {
    let done_set: HashSet<&str> = done.iter().map(String::as_str).collect();
    quests
        .iter()
        .filter(|q| {
            !done_set.contains(q.id.as_str())
                && q.after
                    .as_deref()
                    .is_none_or(|after| after.is_empty() || done_set.contains(after))
        })
        .collect()
}

pub fn empty_local() -> LocalProgress {
    LocalProgress::default()
}

fn dedup_push(target: &mut Vec<String>, items: impl IntoIterator<Item = String>) {
    // Order-preserving dedup against a set built once, instead of a
    // linear `contains` scan per item. The set owns its strings
    // (the lists here are small quest-id vecs).
    let mut seen: HashSet<String> = target.iter().cloned().collect();
    for item in items {
        if !seen.contains(item.as_str()) {
            seen.insert(item.clone());
            target.push(item);
        }
    }
}

pub fn apply_sync(
    local: &mut LocalProgress,
    name: &str,
    kind: &str,
    ids: &[String],
    quests: &[Record],
    at: &str,
) -> SyncChange {
    let c = local.characters.entry(name.to_string()).or_default();
    let before: HashSet<String> = c.done.iter().cloned().collect();
    let ids_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let prereqs = prerequisites(ids, quests);
    if kind == "active" {
        c.active = ids.to_vec();
        let mut next_done: Vec<String> = c
            .done
            .iter()
            .filter(|id| !ids_set.contains(id.as_str()))
            .cloned()
            .collect();
        dedup_push(&mut next_done, prereqs);
        c.done = next_done;
    } else {
        let mut next_done = c.done.clone();
        dedup_push(&mut next_done, ids.iter().cloned());
        dedup_push(&mut next_done, prereqs);
        c.done = next_done;
        c.active.retain(|id| !ids_set.contains(id.as_str()));
    }
    let seen_done: HashSet<&str> = c.done.iter().map(String::as_str).collect();
    c.unmarked.retain(|id| !seen_done.contains(id.as_str()));
    if kind == "active" {
        c.marked.retain(|id| !ids_set.contains(id.as_str()));
    }
    c.synced_at = Some(at.to_string());
    let added = c
        .done
        .iter()
        .filter(|id| !before.contains(*id))
        .cloned()
        .collect();
    SyncChange {
        added,
        active: c.active.len(),
    }
}

pub fn set_marked(local: &mut LocalProgress, name: &str, id: &str, done: bool) {
    let c = local.characters.entry(name.to_string()).or_default();
    c.marked.retain(|x| x != id);
    c.unmarked.retain(|x| x != id);
    if done {
        c.marked.push(id.to_string());
        c.active.retain(|x| x != id);
    } else {
        c.unmarked.push(id.to_string());
    }
}

/// Whether an objective key is in an obj_done list. Db objective keys
/// can be combined ("quest|#2 quest|BP03" — collect+inspect pair for
/// one location), so match on any whitespace-separated token.
pub fn obj_done_contains(list: &[String], key: &str) -> bool {
    key.split_whitespace()
        .any(|token| list.iter().any(|d| d == token))
}

/// Tick/untick a single quest objective locally (mirrors set_marked).
/// Combined db keys are stored as their individual tokens, matching
/// the per-objective okeys used by game saves and map spots.
pub fn set_obj_done(local: &mut LocalProgress, name: &str, key: &str, done: bool) {
    let c = local.characters.entry(name.to_string()).or_default();
    for token in key.split_whitespace() {
        c.obj_done.retain(|x| x != token);
        c.obj_undone.retain(|x| x != token);
        if done {
            c.obj_done.push(token.to_string());
        } else {
            c.obj_undone.push(token.to_string());
        }
    }
}

pub fn merge_progress(
    decoded: Option<&DecodedProgress>,
    local: Option<&LocalProgress>,
    game: Option<&BTreeMap<String, HeroProgress>>,
) -> DecodedProgress {
    let mut characters: BTreeMap<String, CharacterProgress> = BTreeMap::new();
    if let Some(d) = decoded {
        for (name, c) in &d.characters {
            characters.insert(name.clone(), c.clone());
        }
    }
    let mut synced_at: Option<String> = None;
    if let Some(l_all) = local {
        for (name, l) in &l_all.characters {
            let c = characters.entry(name.clone()).or_default();
            let off: HashSet<&str> = l.unmarked.iter().map(String::as_str).collect();
            let mut merged_done = Vec::new();
            dedup_push(&mut merged_done, c.done.iter().cloned());
            dedup_push(&mut merged_done, l.done.iter().cloned());
            dedup_push(&mut merged_done, l.marked.iter().cloned());
            merged_done.retain(|id| !off.contains(id.as_str()));
            c.done = merged_done;

            let mut merged_tracked = Vec::new();
            dedup_push(&mut merged_tracked, c.tracked.iter().cloned());
            dedup_push(&mut merged_tracked, l.active.iter().cloned());
            c.tracked = merged_tracked;
            c.active = l.active.clone();
            c.marked = l.marked.clone();
            c.unmarked = l.unmarked.clone();
            // Objective dones: imported/game ∪ local ticks − local unticks.
            // Entries are normalised to individual okeys (older local
            // writes stored combined db keys verbatim).
            let obj_off: HashSet<String> = l
                .obj_undone
                .iter()
                .flat_map(|e| e.split_whitespace().map(|t| t.to_string()))
                .collect();
            let mut merged_obj = Vec::new();
            dedup_push(
                &mut merged_obj,
                c.obj_done
                    .iter()
                    .chain(&l.obj_done)
                    .flat_map(|e| e.split_whitespace().map(|t| t.to_string())),
            );
            merged_obj.retain(|id| !obj_off.contains(id.as_str()));
            c.obj_done = merged_obj;
            if let Some(ts) = &l.synced_at {
                if synced_at.as_ref().is_none_or(|cur| ts > cur) {
                    synced_at = Some(ts.clone());
                }
            }
        }
    }

    if let Some(game_map) = game {
        for (name, g) in game_map {
            if g.pinned.is_empty() && g.seen.is_empty() {
                continue;
            }
            let c = characters.entry(name.clone()).or_default();
            let done_set: HashSet<&str> = c.done.iter().map(String::as_str).collect();
            c.game_pinned = g
                .pinned
                .iter()
                .filter(|id| !done_set.contains(id.as_str()))
                .cloned()
                .collect();
            let mut tracked = c.tracked.clone();
            dedup_push(&mut tracked, c.game_pinned.iter().cloned());
            c.tracked = tracked;
        }
    }

    if characters.is_empty() {
        characters.insert(LOCAL_CHARACTER.to_string(), CharacterProgress::default());
    }

    let imported_at = match (
        decoded.and_then(|d| d.imported_at.clone()),
        synced_at.clone(),
    ) {
        (Some(a), Some(b)) => Some(if a > b { a } else { b }),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };

    DecodedProgress {
        imported_at,
        account: decoded.is_some_and(|d| d.account),
        characters,
        synced_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_progress() -> RawProgressFile {
        let mut keys = BTreeMap::new();
        keys.insert(
            "hc_progress:u1:eva:hunger_quest_done".to_string(),
            r#"{"a-warm-welcome":1,"making-dough":1,"old":0}"#.to_string(),
        );
        keys.insert(
            "hc_progress:u1:eva:hunger_quest_done_base".to_string(),
            r#"{"stale":1}"#.to_string(),
        );
        keys.insert(
            "hc_progress:u1:eva:hunger_quest_tracked".to_string(),
            r#"{}"#.to_string(),
        );
        keys.insert(
            "hc_progress:u1:eva:hunger_obj_done".to_string(),
            r#"{"still-alive|#0":1}"#.to_string(),
        );
        keys.insert(
            "hc_progress:guest:eva:hunger_quest_done".to_string(),
            r#"{"guest-only":1}"#.to_string(),
        );
        keys.insert(
            "hc_progress:guest:hugo:hunger_quest_done".to_string(),
            r#"{"x":1}"#.to_string(),
        );
        keys.insert("hc.support.views".to_string(), "7".to_string());
        RawProgressFile {
            imported_at: Some("2026-12-07T00:00:00Z".to_string()),
            keys,
        }
    }

    #[test]
    fn decodes_per_character_ignores_base_and_zero_flags_account_wins() {
        let raw = sample_progress();
        let p = decode_progress(Some(&raw)).unwrap();
        assert!(p.account);
        let eva = &p.characters["eva"];
        assert_eq!(eva.done, vec!["a-warm-welcome", "making-dough"]);
        assert_eq!(eva.obj_done, vec!["still-alive|#0"]);
        assert!(eva.tracked.is_empty());
        assert!(!eva.done.contains(&"guest-only".to_string()));
        assert_eq!(p.characters["hugo"].done, vec!["x"]);
    }

    #[test]
    fn local_obj_done_ticks_and_unticks_merge_over_imported() {
        let mut local = LocalProgress::default();
        set_obj_done(&mut local, "eva", "still-alive|#1", true);
        set_obj_done(&mut local, "eva", "still-alive|#0", false);
        let merged = merge_progress(
            Some(&decode_progress(Some(&sample_progress())).unwrap()),
            Some(&local),
            None,
        );
        let eva = &merged.characters["eva"];
        assert!(eva.obj_done.contains(&"still-alive|#1".to_string()));
        assert!(!eva.obj_done.contains(&"still-alive|#0".to_string()));

        // Combined db keys ("q|#2 q|BP03") are stored/matched per token,
        // and legacy combined entries normalise on merge.
        let mut local2 = LocalProgress::default();
        set_obj_done(&mut local2, "eva", "testing|#2 testing|BP03", true);
        let eva_local = &local2.characters["eva"];
        assert!(eva_local.obj_done.contains(&"testing|#2".to_string()));
        assert!(eva_local.obj_done.contains(&"testing|BP03".to_string()));
        assert!(obj_done_contains(
            &eva_local.obj_done,
            "testing|#2 testing|BP03"
        ));
        assert!(obj_done_contains(&eva_local.obj_done, "testing|BP03"));
        let mut legacy = LocalProgress::default();
        legacy
            .characters
            .entry("eva".to_string())
            .or_default()
            .obj_done
            .push("testing|#2 testing|BP03".to_string());
        let merged2 = merge_progress(None, Some(&legacy), None);
        let eva2 = &merged2.characters["eva"];
        assert!(eva2.obj_done.contains(&"testing|#2".to_string()));
        assert!(eva2.obj_done.contains(&"testing|BP03".to_string()));
    }

    #[test]
    fn available_not_done_and_prerequisite_met() {
        let quests = vec![
            Record {
                id: "a-warm-welcome".to_string(),
                after: None,
                ..Default::default()
            },
            Record {
                id: "making-dough".to_string(),
                after: Some("a-warm-welcome".to_string()),
                ..Default::default()
            },
            Record {
                id: "the-gavroche-family".to_string(),
                after: Some("making-dough".to_string()),
                ..Default::default()
            },
            Record {
                id: "last-embers".to_string(),
                after: Some("the-gavroche-family".to_string()),
                ..Default::default()
            },
            Record {
                id: "mushroom-hunting".to_string(),
                after: None,
                ..Default::default()
            },
        ];
        let done = vec!["a-warm-welcome".to_string(), "making-dough".to_string()];
        let ids: Vec<&str> = available_quests(&quests, &done)
            .into_iter()
            .map(|q| q.id.as_str())
            .collect();
        assert_eq!(ids, vec!["the-gavroche-family", "mushroom-hunting"]);
    }
}
