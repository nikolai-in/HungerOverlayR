// "Items to keep": items your unfinished quests will ask for, with quantities,
// plus in-game badge resolution.
use std::collections::{BTreeMap, HashSet};

use crate::db::{path_of_url, QuestObjective, Record};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectiveNeed {
    pub path: String,
    pub qty: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeepQuestNeed {
    pub id: String,
    pub title: String,
    pub qty: i32,
    pub group: String, // "story" | "repeat"
    pub pinned: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeepEntry {
    pub need: i32,
    pub quests: Vec<KeepQuestNeed>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeepTabEntry {
    pub path: String,
    pub need: i32,
    pub quests: Vec<KeepQuestNeed>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemBadge {
    pub kind: String, // "pinned" | "story" | "repeat" | "done"
    pub left: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkerKinds {
    pub pinned: bool,
    pub story: bool,
    pub repeat: bool,
    pub done: bool,
}

impl Default for MarkerKinds {
    fn default() -> Self {
        Self {
            pinned: true,
            story: true,
            repeat: true,
            done: false,
        }
    }
}

impl MarkerKinds {
    pub fn enabled(&self, kind: &str) -> bool {
        match kind {
            "pinned" => self.pinned,
            "story" => self.story,
            "repeat" => self.repeat,
            "done" => self.done,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedBadge {
    pub kind: String,
    pub text: String,
}

fn qty_in(text: &str) -> i32 {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let num_str = &text[start..i];
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && matches!(bytes[j], b'x' | b'X') {
                let next_ok = j + 1 >= bytes.len()
                    || (!bytes[j + 1].is_ascii_alphanumeric() && bytes[j + 1] != b'_');
                if next_ok {
                    if let Ok(n) = num_str.parse::<i32>() {
                        return n;
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    1
}

pub fn item_name_index(items: &[&Record]) -> Vec<(String, String)> {
    let mut list: Vec<(String, String)> = items
        .iter()
        .filter(|i| i.title.chars().count() >= 4)
        .map(|i| (i.title.to_lowercase(), path_of_url(&i.url)))
        .collect();
    list.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    list
}

pub fn objective_needs(
    o: &QuestObjective,
    items_by_name: &[(String, String)],
) -> Vec<ObjectiveNeed> {
    let kind = o.kind.as_deref().unwrap_or("");
    if kind != "Collect" && kind != "Deposit" {
        return Vec::new();
    }
    if let Some(first) = o.items.first() {
        if let Some(href) = &first.href {
            let p = path_of_url(href);
            if !p.is_empty() {
                return vec![ObjectiveNeed {
                    path: p,
                    qty: qty_in(&o.text),
                }];
            }
        }
    }
    if kind != "Deposit" {
        return Vec::new();
    }
    struct Found {
        path: String,
        qty: i32,
        at: usize,
        len: usize,
    }
    let mut found: Vec<Found> = Vec::new();
    // All matching happens in lowercased-text coordinates (names in
    // the index are lowercased too): lowercasing can change byte
    // lengths (e.g. 'İ'), so offsets must never be applied back to
    // the original text.
    let lower = o.text.to_lowercase();
    for (name, path) in items_by_name {
        if name.is_empty() {
            continue;
        }
        // Every occurrence counts (an item deposited in two places
        // with different quantities); ranges already claimed by a
        // longer name are skipped so "Ham" inside "Grey Ham" does
        // not double-count.
        for (at, _) in lower.match_indices(name.as_str()) {
            let end = at + name.len();
            if found
                .iter()
                .any(|f| at < f.at + f.len && f.at < end)
            {
                continue;
            }
            let mut start = at.saturating_sub(6);
            while start < at && !lower.is_char_boundary(start) {
                start += 1;
            }
            let before = lower.get(start..at).unwrap_or("");
            found.push(Found {
                path: path.clone(),
                qty: qty_in(before),
                at,
                len: name.len(),
            });
        }
    }
    found
        .into_iter()
        .map(|f| ObjectiveNeed {
            path: f.path,
            qty: f.qty,
        })
        .collect()
}

pub fn items_to_keep(
    quests: &[&Record],
    items: &[&Record],
    done: &[String],
    obj_done: &[String],
    pinned: &[String],
) -> BTreeMap<String, KeepEntry> {
    let done_set: HashSet<&str> = done.iter().map(String::as_str).collect();
    let obj_set: HashSet<&str> = obj_done.iter().map(String::as_str).collect();
    let pin_set: HashSet<&str> = pinned.iter().map(String::as_str).collect();
    let names = item_name_index(items);
    let mut out: BTreeMap<String, KeepEntry> = BTreeMap::new();

    for q in quests {
        if done_set.contains(q.id.as_str()) {
            continue;
        }
        let group = if q.record_type.as_deref() == Some("Standalone") {
            "repeat"
        } else {
            "story"
        };
        for o in &q.objectives {
            if let Some(key) = &o.key {
                // Db keys can be combined pairs ("quest|#2 quest|BP03");
                // done if any token is recorded done.
                if key.split_whitespace().any(|t| obj_set.contains(t)) {
                    continue;
                }
            }
            for need in objective_needs(o, &names) {
                if need.path.is_empty() {
                    continue;
                }
                let entry = out.entry(need.path).or_default();
                entry.need += need.qty;
                if let Some(prev) = entry.quests.iter_mut().find(|x| x.id == q.id) {
                    prev.qty += need.qty;
                } else {
                    entry.quests.push(KeepQuestNeed {
                        id: q.id.clone(),
                        title: q.title.clone(),
                        qty: need.qty,
                        group: group.to_string(),
                        pinned: pin_set.contains(q.id.as_str()),
                    });
                }
            }
        }
    }
    out
}

pub fn badge_map<F>(keep: &BTreeMap<String, KeepEntry>, mut have: F) -> BTreeMap<String, ItemBadge>
where
    F: FnMut(&str) -> i32,
{
    let mut out = BTreeMap::new();
    for (path, e) in keep {
        let left = (e.need - have(path).max(0)).max(0);
        let kind = if left == 0 {
            "done"
        } else if e.quests.iter().any(|q| q.pinned) {
            "pinned"
        } else if e.quests.iter().any(|q| q.group == "story") {
            "story"
        } else {
            "repeat"
        };
        out.insert(
            path.clone(),
            ItemBadge {
                kind: kind.to_string(),
                left,
            },
        );
    }
    out
}

pub fn keep_tab(keep: &BTreeMap<String, KeepEntry>, tab: &str) -> Vec<KeepTabEntry> {
    let mut res = Vec::new();
    for (path, e) in keep {
        let qs: Vec<KeepQuestNeed> = e
            .quests
            .iter()
            .filter(|q| {
                tab == "all"
                    || if tab == "pinned" {
                        q.pinned
                    } else {
                        q.group == tab
                    }
            })
            .cloned()
            .collect();
        if !qs.is_empty() {
            let need = qs.iter().map(|q| q.qty).sum();
            res.push(KeepTabEntry {
                path: path.clone(),
                need,
                quests: qs,
            });
        }
    }
    res
}

fn kind_rank(kind: &str) -> usize {
    match kind {
        "pinned" => 0,
        "story" => 1,
        "repeat" => 2,
        "done" => 3,
        _ => 4,
    }
}

pub fn badge_for(
    items: &[String],
    badges: &BTreeMap<String, ItemBadge>,
    kinds: &MarkerKinds,
) -> Option<ResolvedBadge> {
    let mut best: Option<&ItemBadge> = None;
    for p in items {
        let Some(b) = badges.get(p) else {
            continue;
        };
        if !kinds.enabled(&b.kind) {
            continue;
        }
        let take = match best {
            None => true,
            Some(cur) => {
                let r_new = kind_rank(&b.kind);
                let r_cur = kind_rank(&cur.kind);
                r_new < r_cur || (r_new == r_cur && b.left > cur.left)
            }
        };
        if take {
            best = Some(b);
        }
    }
    let best = best?;
    let text = match best.kind.as_str() {
        "pinned" => format!("★ {}", best.left),
        "story" => format!("{}", best.left),
        "repeat" => format!("R {}", best.left),
        "done" => "✓".to_string(),
        _ => return None,
    };
    Some(ResolvedBadge {
        kind: best.kind.clone(),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ObjectiveItemLink;

    fn sample_items() -> Vec<Record> {
        [
            "Flour",
            "Robust Ampoule",
            "Fresh Baguette",
            "Boiled Water",
            "Grey Ham",
            "Ham",
            "Heavy Ammunition",
        ]
        .into_iter()
        .map(|t| Record {
            title: t.to_string(),
            url: format!(
                "https://hunger-companion.com/items/{}",
                t.to_lowercase().replace(' ', "-")
            ),
            ..Default::default()
        })
        .collect()
    }

    fn sample_quests() -> Vec<Record> {
        vec![
            Record {
                id: "making-dough".to_string(),
                title: "Making Dough".to_string(),
                record_type: Some("Story Quest".to_string()),
                objectives: vec![QuestObjective {
                    key: Some("making-dough|ID_Common_Flour".to_string()),
                    kind: Some("Collect".to_string()),
                    text: "Find 10x Flour.".to_string(),
                    items: vec![ObjectiveItemLink {
                        name: None,
                        href: Some("/items/flour".to_string()),
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            },
            Record {
                id: "bearing-arms".to_string(),
                title: "Bearing Arms".to_string(),
                record_type: Some("Story Quest".to_string()),
                objectives: vec![QuestObjective {
                    key: Some("bearing-arms|x".to_string()),
                    kind: Some("Collect".to_string()),
                    text: "Find 10x Heavy Ammunition.".to_string(),
                    items: vec![ObjectiveItemLink {
                        name: None,
                        href: Some("/items/heavy-ammunition".to_string()),
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            },
            Record {
                id: "cache".to_string(),
                title: "Cache".to_string(),
                record_type: Some("Standalone".to_string()),
                objectives: vec![
                    QuestObjective {
                        key: Some("cache|a".to_string()),
                        kind: Some("Deposit".to_string()),
                        text: "Deposit 1x Robust Ampoule, 1x Fresh Baguette, 1x Boiled Water in the strongbox".to_string(),
                        ..Default::default()
                    },
                    QuestObjective {
                        key: Some("cache|b".to_string()),
                        kind: Some("Deposit".to_string()),
                        text: "Deposit 1x Robust Ampoule, 1x Fresh Baguette, 1x Boiled Water in the other strongbox".to_string(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            Record {
                id: "bait".to_string(),
                title: "Bait".to_string(),
                record_type: Some("Standalone".to_string()),
                objectives: vec![QuestObjective {
                    key: Some("bait|a".to_string()),
                    kind: Some("Deposit".to_string()),
                    text: "Deposit Grey Ham in the hollow stump.".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            Record {
                id: "talk".to_string(),
                title: "Talk".to_string(),
                record_type: Some("Story Quest".to_string()),
                objectives: vec![QuestObjective {
                    key: Some("talk|a".to_string()),
                    kind: Some("Talk".to_string()),
                    text: "Talk to Flour merchant".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        ]
    }

    #[test]
    fn linked_item_and_unlinked_deposit_matching() {
        let items = sample_items();
        let quests = sample_quests();
        assert_eq!(
            objective_needs(&quests[0].objectives[0], &[]),
            vec![ObjectiveNeed {
                path: "/items/flour".to_string(),
                qty: 10
            }]
        );
        let item_refs: Vec<&Record> = items.iter().collect();
        let idx = item_name_index(&item_refs);
        assert_eq!(
            objective_needs(&quests[3].objectives[0], &idx),
            vec![ObjectiveNeed {
                path: "/items/grey-ham".to_string(),
                qty: 1
            }]
        );
        assert_eq!(objective_needs(&quests[2].objectives[0], &idx).len(), 3);
    }

    #[test]
    fn deposit_scans_all_occurrences_and_handles_unicode_offsets() {
        let items = sample_items();
        let item_refs: Vec<&Record> = items.iter().collect();
        let idx = item_name_index(&item_refs);
        // Same item mentioned twice with different quantities: both
        // occurrences count (previously only the first was found).
        let twice = QuestObjective {
            kind: Some("Deposit".to_string()),
            text: "Deposit 2x Grey Ham, then 3x Grey Ham in the other stump.".to_string(),
            ..Default::default()
        };
        assert_eq!(
            objective_needs(&twice, &idx),
            vec![
                ObjectiveNeed {
                    path: "/items/grey-ham".to_string(),
                    qty: 2
                },
                ObjectiveNeed {
                    path: "/items/grey-ham".to_string(),
                    qty: 3
                },
            ]
        );
        // 'İ' lowercases to two chars (byte length grows), shifting
        // offsets in the lowercased text vs the original. Matching
        // and quantity extraction must stay self-consistent.
        let unicode = QuestObjective {
            kind: Some("Deposit".to_string()),
            text: "\u{130} 4x Boiled Water into the pot.".to_string(),
            ..Default::default()
        };
        assert_eq!(
            objective_needs(&unicode, &idx),
            vec![ObjectiveNeed {
                path: "/items/boiled-water".to_string(),
                qty: 4
            }]
        );
    }

    #[test]
    fn sums_across_objectives_and_splits_tabs() {
        let items = sample_items();
        let quests = sample_quests();
        let item_refs: Vec<&Record> = items.iter().collect();
        let quest_refs: Vec<&Record> = quests.iter().collect();
        let keep = items_to_keep(
            &quest_refs,
            &item_refs,
            &["making-dough".to_string()],
            &["cache|b".to_string()],
            &["bearing-arms".to_string()],
        );
        assert!(!keep.contains_key("/items/flour"));
        assert_eq!(keep["/items/robust-ampoule"].need, 1);
        assert_eq!(keep["/items/heavy-ammunition"].need, 10);

        let full = items_to_keep(
            &quest_refs,
            &item_refs,
            &[],
            &[],
            &["bearing-arms".to_string()],
        );
        let story: Vec<String> = keep_tab(&full, "story")
            .into_iter()
            .map(|e| e.path)
            .collect();
        assert_eq!(story, vec!["/items/flour", "/items/heavy-ammunition"]);
        let pinned: Vec<String> = keep_tab(&full, "pinned")
            .into_iter()
            .map(|e| e.path)
            .collect();
        assert_eq!(pinned, vec!["/items/heavy-ammunition"]);
        assert_eq!(
            keep_tab(&full, "repeat")
                .into_iter()
                .find(|e| e.path == "/items/robust-ampoule")
                .unwrap()
                .need,
            2
        );
        assert_eq!(keep_tab(&full, "all").len(), 6);
    }

    #[test]
    fn badge_map_and_badge_for_follow_priority() {
        let mut keep = BTreeMap::new();
        keep.insert(
            "/items/flour".to_string(),
            KeepEntry {
                need: 10,
                quests: vec![KeepQuestNeed {
                    id: "a".to_string(),
                    title: "A".to_string(),
                    qty: 10,
                    group: "story".to_string(),
                    pinned: true,
                }],
            },
        );
        keep.insert(
            "/items/rye".to_string(),
            KeepEntry {
                need: 4,
                quests: vec![KeepQuestNeed {
                    id: "b".to_string(),
                    title: "B".to_string(),
                    qty: 4,
                    group: "story".to_string(),
                    pinned: false,
                }],
            },
        );
        keep.insert(
            "/items/lead-bar".to_string(),
            KeepEntry {
                need: 2,
                quests: vec![KeepQuestNeed {
                    id: "c".to_string(),
                    title: "C".to_string(),
                    qty: 2,
                    group: "repeat".to_string(),
                    pinned: false,
                }],
            },
        );
        keep.insert(
            "/items/wine".to_string(),
            KeepEntry {
                need: 3,
                quests: vec![KeepQuestNeed {
                    id: "d".to_string(),
                    title: "D".to_string(),
                    qty: 3,
                    group: "story".to_string(),
                    pinned: false,
                }],
            },
        );

        let b = badge_map(&keep, |p| match p {
            "/items/flour" => 7,
            "/items/wine" => 5,
            _ => 0,
        });
        let all = MarkerKinds {
            pinned: true,
            story: true,
            repeat: true,
            done: true,
        };
        assert_eq!(
            badge_for(&["/items/flour".to_string()], &b, &all),
            Some(ResolvedBadge {
                kind: "pinned".to_string(),
                text: "★ 3".to_string()
            })
        );
        assert_eq!(
            badge_for(&["/items/rye".to_string()], &b, &all),
            Some(ResolvedBadge {
                kind: "story".to_string(),
                text: "4".to_string()
            })
        );
        assert_eq!(
            badge_for(&["/items/lead-bar".to_string()], &b, &all),
            Some(ResolvedBadge {
                kind: "repeat".to_string(),
                text: "R 2".to_string()
            })
        );
        assert_eq!(
            badge_for(&["/items/wine".to_string()], &b, &all),
            Some(ResolvedBadge {
                kind: "done".to_string(),
                text: "✓".to_string()
            })
        );
        assert_eq!(
            badge_for(
                &["/items/wine".to_string()],
                &b,
                &MarkerKinds { done: false, ..all }
            ),
            None
        );
        assert_eq!(
            badge_for(
                &["/items/lead-bar".to_string(), "/items/rye".to_string()],
                &b,
                &all
            ),
            Some(ResolvedBadge {
                kind: "story".to_string(),
                text: "4".to_string()
            })
        );
    }
}
