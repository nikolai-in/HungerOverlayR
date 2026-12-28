// Database schema and search logic for data/db.json.
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub fn path_of_url(url: &str) -> String {
    let without_query = url.split(['?', '#']).next().unwrap_or("");
    let path = if let Some(rest) = without_query
        .strip_prefix("https://")
        .or_else(|| without_query.strip_prefix("http://"))
    {
        match rest.find('/') {
            Some(idx) => &rest[idx..],
            None => "/",
        }
    } else {
        without_query
    };
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CoinPart {
    pub amount: Value,
    pub coin: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Odds {
    #[serde(default)]
    pub guaranteed: bool,
    pub pct: Option<f64>,
    #[serde(rename = "oneIn")]
    pub one_in: Option<f64>,
    pub per: Option<String>,
}

impl Odds {
    pub fn format_text(&self) -> Option<String> {
        if self.guaranteed {
            return Some("guaranteed".to_string());
        }
        if let Some(pct) = self.pct {
            return Some(format!("{}%", trim_float(pct)));
        }
        self.one_in.map(|o| format!("1/{}", trim_float(o)))
    }
}

fn trim_float(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}

pub fn format_money(val: &Value) -> Option<String> {
    let obj = val.as_object()?;
    if let Some(parts) = obj.get("parts").and_then(|v| v.as_array()) {
        let mut out = Vec::new();
        for p in parts {
            if let Some(s) = format_coin_obj(p) {
                out.push(s);
            }
        }
        if !out.is_empty() {
            return Some(out.join(" "));
        }
    }
    format_coin_obj(val)
}

fn format_coin_obj(val: &Value) -> Option<String> {
    let obj = val.as_object()?;
    let amount = value_to_display(obj.get("amount")?);
    let coin = obj.get("coin").and_then(|c| c.as_str()).unwrap_or("");
    Some(format!("{amount} {coin}").trim().to_string())
}

pub fn value_to_display(val: &Value) -> String {
    if let Some(m) = format_money(val) {
        return m;
    }
    match val {
        Value::Null => "—".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(arr) => arr
            .iter()
            .map(value_to_display)
            .collect::<Vec<_>>()
            .join(", "),
        Value::Object(_) => val.to_string(),
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ObjectiveItemLink {
    pub name: Option<String>,
    pub href: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ObjectiveBest {
    pub name: Option<String>,
    pub href: Option<String>,
    pub odds: Option<Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct QuestObjective {
    pub key: Option<String>,
    pub n: Option<i32>,
    #[serde(default)]
    pub text: String,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub items: Vec<ObjectiveItemLink>,
    pub best: Option<ObjectiveBest>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RecipeInput {
    pub name: String,
    pub href: Option<String>,
    pub qty: Option<Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EntryRow {
    #[serde(rename = "type")]
    pub row_type: Option<String>,
    #[serde(default)]
    pub name: String,
    pub href: Option<String>,
    pub sub: Option<String>,
    pub rarity: Option<String>,
    pub qty: Option<Value>,
    pub odds: Option<Odds>,
    pub price: Option<Value>,
    #[serde(default)]
    pub info: Vec<String>,
    #[serde(default)]
    pub inputs: Vec<RecipeInput>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EssentialRow {
    #[serde(default)]
    pub title: String,
    pub detail: Option<String>,
    pub value: Option<Value>,
    pub odds: Option<Odds>,
    pub price: Option<Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EssentialBlock {
    #[serde(default)]
    pub heading: String,
    pub note: Option<String>,
    pub text: Option<String>,
    #[serde(default)]
    pub rows: Vec<EssentialRow>,
    #[serde(default)]
    pub links: Vec<EntryRow>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Record {
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    pub kind: Option<String>,
    pub category: Option<String>,
    pub rarity: Option<String>,
    pub lore: Option<String>,
    pub image: Option<String>,
    pub giver: Option<String>,
    #[serde(rename = "giverName")]
    pub giver_name: Option<String>,
    #[serde(rename = "type")]
    pub record_type: Option<String>,
    pub after: Option<String>,
    pub difficulty: Option<String>,
    pub map: Option<String>,
    pub location: Option<String>,
    #[serde(default)]
    pub facts: BTreeMap<String, Value>,
    #[serde(default)]
    pub highlights: Vec<String>,
    #[serde(default)]
    pub objectives: Vec<QuestObjective>,
    #[serde(default)]
    pub rewards: Vec<EntryRow>,
    #[serde(default)]
    pub essentials: Vec<EssentialBlock>,
    #[serde(default)]
    pub tabs: BTreeMap<String, BTreeMap<String, Vec<EntryRow>>>,
}

impl Record {
    pub fn path(&self) -> String {
        path_of_url(&self.url)
    }
}

/// Compact sell-price text from the record's `Base value` fact:
/// `{amount, coin}` → `"3c"`, `{parts: [...]}` → `"3g 23s"` (coin initial
/// appended: c= copper, s= silver, g= gold). `None` when the record has
/// no usable Base value.
pub fn price_text(record: &Record) -> Option<String> {
    let value = record.facts.get("Base value")?;
    if let Some(parts) = value.get("parts").and_then(|p| p.as_array()) {
        let parts: Vec<String> = parts.iter().filter_map(format_coin_part).collect();
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" "))
        }
    } else {
        format_coin_part(value)
    }
}

fn format_coin_part(value: &Value) -> Option<String> {
    let amount = value
        .get("amount")?
        .as_i64()
        .or_else(|| value.get("amount")?.as_f64().map(|a| a.round() as i64))?;
    let coin = value.get("coin")?.as_str()?;
    let initial: String = coin.chars().next()?.to_lowercase().collect();
    Some(format!("{amount}{initial}"))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RawDatabase {
    pub source: Option<String>,
    #[serde(rename = "generatedAt")]
    pub generated_at: Option<String>,
    #[serde(default)]
    pub sections: BTreeMap<String, Vec<Record>>,
}

#[derive(Clone, Debug, Default)]
pub struct Database {
    /// True when loaded from the HungerMine split files (vs legacy
    /// `db.json`). Gates HungerMine-only enrichments like container
    /// drop synthesis in `quest_markers`.
    pub source_is_mine: bool,
    pub generated_at: Option<String>,
    pub section_names: Vec<String>,
    pub records: Vec<Record>,
    /// Lowercased titles, parallel to `records`. Built once at load
    /// so `search` (called every frame while the Search view is
    /// open) does not re-lowercase every title per query. If
    /// `records` is mutated after load the lengths diverge and
    /// `search` falls back to computing them on the fly.
    pub title_lower: Vec<String>,
    pub by_path: HashMap<String, usize>,
    pub quests_by_id: HashMap<String, usize>,
}

/// Whether `dir` holds game data: the HungerMine split-file layout
/// (`items.json`) is preferred, the legacy scraped `db.json` is the
/// fallback.
pub fn has_game_data(dir: &Path) -> bool {
    dir.join("items.json").exists() || dir.join("db.json").exists()
}

impl Database {
    pub fn load_from_file(path: &Path) -> Option<Self> {
        let content = fs::read_to_string(path).ok()?;
        Self::from_json_str(&content)
    }

    /// Load game data from a data directory: the HungerMine
    /// split-file layout (`items.json`, see `mine_db`) when present,
    /// else the legacy single-file `db.json`.
    pub fn load_from_dir(dir: &Path) -> Option<Self> {
        Self::load_from_dir_pref(dir, false)
    }

    /// Like `load_from_dir`, but with `prefer_legacy` the legacy
    /// `db.json` wins when both layouts are present (user setting).
    /// Falls back to whichever layout loads if the preferred one is
    /// missing/unparseable.
    pub fn load_from_dir_pref(dir: &Path, prefer_legacy: bool) -> Option<Self> {
        let mine = dir.join("items.json").exists();
        let legacy = dir.join("db.json").exists();
        if prefer_legacy && legacy {
            if let Some(db) = Self::load_from_file(&dir.join("db.json")) {
                return Some(db);
            }
        }
        if mine {
            if let Some(db) = crate::mine_db::load_from_dir(dir) {
                return Some(db);
            }
        }
        if legacy {
            return Self::load_from_file(&dir.join("db.json"));
        }
        None
    }

    pub fn from_json_str(json: &str) -> Option<Self> {
        let mut raw: RawDatabase = serde_json::from_str(json).ok()?;
        let section_order = [
            "professions",
            "quests",
            "recipes",
            "items",
            "npcs",
            "characters",
            "bestiary",
            "effects",
            "traps",
            "gathering",
            "loot",
            "containers",
        ];
        let mut section_names = Vec::new();
        for &known in &section_order {
            if raw.sections.contains_key(known) {
                section_names.push(known.to_string());
            }
        }
        for k in raw.sections.keys() {
            if !section_names.contains(k) {
                section_names.push(k.clone());
            }
        }
        // Consume each section list instead of cloning every record
        // just to iterate it.
        let sections: Vec<(String, Vec<Record>)> = section_names
            .iter()
            .map(|sec| {
                (
                    sec.clone(),
                    raw.sections.remove(sec).unwrap_or_default(),
                )
            })
            .collect();
        Some(Self::assemble(raw.generated_at, sections))
    }

    /// Build the search indexes from records grouped by section, in
    /// display order. Shared by the legacy `db.json` loader and the
    /// HungerMine split-file loader (`mine_db`).
    pub fn assemble(generated_at: Option<String>, sections: Vec<(String, Vec<Record>)>) -> Self {
        let mut section_names = Vec::new();
        let mut records = Vec::new();
        let mut title_lower = Vec::new();
        let mut by_path = HashMap::new();
        let mut quests_by_id = HashMap::new();
        for (sec, list) in sections {
            section_names.push(sec.clone());
            for mut rec in list {
                if rec.section.is_empty() {
                    rec.section = sec.clone();
                }
                let idx = records.len();
                let p = rec.path();
                if !p.is_empty() {
                    by_path.insert(p, idx);
                }
                if rec.section == "quests" && !rec.id.is_empty() {
                    quests_by_id.insert(rec.id.clone(), idx);
                }
                title_lower.push(rec.title.to_lowercase());
                records.push(rec);
            }
        }
        Self {
            source_is_mine: false,
            generated_at,
            section_names,
            records,
            title_lower,
            by_path,
            quests_by_id,
        }
    }

    pub fn search(&self, query: &str, active_section: Option<&str>, limit: usize) -> Vec<usize> {
        let q = query.trim().to_lowercase();
        if q.is_empty() && active_section.is_none() {
            return Vec::new();
        }
        // Cached lowercase titles (see `title_lower`); falls back to
        // computing one on the fly only if `records` was mutated
        // after load so the parallel vec no longer lines up.
        let cached = self.title_lower.len() == self.records.len();
        let lower_at = |idx: usize| -> std::borrow::Cow<'_, str> {
            match self.title_lower.get(idx) {
                Some(s) if cached => std::borrow::Cow::Borrowed(s.as_str()),
                _ => std::borrow::Cow::Owned(self.records[idx].title.to_lowercase()),
            }
        };
        let mut hits: Vec<(usize, usize)> = Vec::new();
        for (idx, r) in self.records.iter().enumerate() {
            if !active_section.is_none_or(|s| r.section == s) {
                continue;
            }
            if q.is_empty() {
                hits.push((0, idx));
            } else if let Some(pos) = lower_at(idx).find(&q) {
                hits.push((pos, idx));
            }
        }
        if limit == 0 {
            return Vec::new();
        }
        // Ordering: match position, then title. The record index is
        // the final tie-break, which reproduces the previous stable
        // sort exactly (hits are collected in record order).
        let cmp = |a: &(usize, usize), b: &(usize, usize)| {
            a.0.cmp(&b.0)
                .then_with(|| lower_at(a.1).cmp(&lower_at(b.1)))
                .then_with(|| a.1.cmp(&b.1))
        };
        // Callers only ever display `limit` hits, so when there are
        // more, partition the top `limit` out first (O(n)) instead
        // of sorting every hit (O(n log n)) just to truncate.
        if hits.len() > limit {
            hits.select_nth_unstable_by(limit - 1, |a, b| cmp(a, b));
            hits.truncate(limit);
        }
        hits.sort_by(|a, b| cmp(a, b));
        hits.into_iter().map(|(_, idx)| idx).collect()
    }

    /// Indices into `records` for one section, in record order.
    /// Lets callers work with a section's records through the
    /// shared database instead of cloning them into side vecs.
    pub fn section_indices(&self, section: &str) -> Vec<usize> {
        self.records
            .iter()
            .enumerate()
            .filter(|(_, r)| r.section == section)
            .map(|(idx, _)| idx)
            .collect()
    }

    pub fn quests(&self) -> impl Iterator<Item = &Record> {
        self.records.iter().filter(|r| r.section == "quests")
    }

    pub fn items(&self) -> impl Iterator<Item = &Record> {
        self.records.iter().filter(|r| r.section == "items")
    }

    pub fn record_by_path(&self, path: &str) -> Option<(usize, &Record)> {
        let clean = path_of_url(path);
        let idx = *self.by_path.get(&clean)?;
        self.records.get(idx).map(|r| (idx, r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_of_url_strips_domain_query_and_trailing_slash() {
        assert_eq!(
            path_of_url("https://hunger-companion.com/items/flour/?v=1"),
            "/items/flour"
        );
        assert_eq!(
            path_of_url("/containers/tooling-bin#top"),
            "/containers/tooling-bin"
        );
    }

    #[test]
    fn price_text_formats_single_and_multi_part_base_values() {
        let mut record = Record::default();
        record.facts.insert(
            "Base value".to_string(),
            serde_json::json!({ "amount": 3, "coin": "copper" }),
        );
        assert_eq!(price_text(&record).as_deref(), Some("3c"));
        record.facts.insert(
            "Base value".to_string(),
            serde_json::json!({ "parts": [
                { "amount": 3, "coin": "gold" },
                { "amount": 23, "coin": "silver" },
                { "amount": 7, "coin": "copper" }
            ] }),
        );
        assert_eq!(price_text(&record).as_deref(), Some("3g 23s 7c"));
        record.facts.clear();
        assert_eq!(price_text(&record), None);
    }

    #[test]
    fn search_orders_prefix_matches_first_and_filters_by_section() {
        let sample = r#"{
            "generatedAt": "2026-12-07T00:00:00Z",
            "sections": {
                "items": [
                    { "section": "items", "id": "grey-ham", "url": "https://hunger-companion.com/items/grey-ham", "title": "Grey Ham" },
                    { "section": "items", "id": "ham", "url": "https://hunger-companion.com/items/ham", "title": "Ham" }
                ],
                "quests": [
                    { "section": "quests", "id": "ham-hunt", "url": "https://hunger-companion.com/quests/x/ham-hunt", "title": "Ham Hunt" }
                ]
            }
        }"#;
        let db = Database::from_json_str(sample).unwrap();
        let hits = db.search("ham", None, 50);
        let titles: Vec<&str> = hits.iter().map(|&i| db.records[i].title.as_str()).collect();
        assert_eq!(titles, vec!["Ham", "Ham Hunt", "Grey Ham"]);

        let item_hits = db.search("", Some("items"), 50);
        assert_eq!(item_hits.len(), 2);
        assert!(db.search("", None, 50).is_empty());
    }

    #[test]
    fn load_from_dir_pref_honours_legacy_preference() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ho-db-pref-{unique}"));
        fs::create_dir_all(&dir).unwrap();
        // Both layouts present, distinguishable by item title.
        fs::write(
            dir.join("items.json"),
            r#"[{"id":"ID_Common_Flour","slug":"flour","name":"Mine Flour","category":"Generic/Common","properties":{}}]"#,
        )
        .unwrap();
        fs::write(
            dir.join("db.json"),
            r#"{"sections":{"items":[{"section":"items","id":"flour","url":"https://hunger-companion.com/items/flour","title":"Legacy Flour"}]}}"#,
        )
        .unwrap();
        let mine = Database::load_from_dir_pref(&dir, false).unwrap();
        assert_eq!(mine.records[0].title, "Mine Flour");
        let legacy = Database::load_from_dir_pref(&dir, true).unwrap();
        assert_eq!(legacy.records[0].title, "Legacy Flour");
        // Preferred layout missing -> falls back to the other.
        fs::remove_file(dir.join("db.json")).unwrap();
        let fallback = Database::load_from_dir_pref(&dir, true).unwrap();
        assert_eq!(fallback.records[0].title, "Mine Flour");
        let _ = fs::remove_dir_all(&dir);
    }
}
