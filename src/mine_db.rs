// Loader for the HungerMine split-file database (../HungerMine/data):
// one JSON file per entity kind exported from the game itself, instead
// of the scraped hunger-companion `db.json`. This module synthesizes
// the overlay's existing `Record` shape from those files so search,
// detail views, quest progress, Items-to-Keep and map labels keep
// working unchanged: record ids stay slug-based (`/items/<slug>`,
// quest slugs, `slug|target` objective keys), and prices are emitted
// in the old `{amount, coin}` / `{parts}` money format.
//
// Sections are built best-effort from whatever files are present; a
// missing or unparseable file simply yields an empty section.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::Path,
};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::db::{
    Database, EntryRow, EssentialBlock, ObjectiveBest, ObjectiveItemLink, QuestObjective,
    Record, RecipeInput,
};

const SECTION_ORDER: [&str; 14] = [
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
    "skins",
    "mastery",
];

#[derive(Deserialize, Default)]
struct Manifest {
    #[serde(rename = "generatedAt", default)]
    generated_at: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineIcon {
    texture: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineItem {
    id: String,
    slug: String,
    name: String,
    description: Option<String>,
    flavour_text: Option<String>,
    #[serde(rename = "type")]
    def_type: String,
    category: String,
    rarity: Option<String>,
    value_copper: Option<i64>,
    max_stack: Option<i64>,
    loot_generation: Option<MineLootGen>,
    icon: Option<MineIcon>,
    tags: Vec<String>,
    properties: Value,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineLootGen {
    max: Option<i64>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineQty {
    item_id: String,
    qty: Option<i64>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineRecipe {
    id: String,
    slug: String,
    name: String,
    description: Option<String>,
    flavour_text: Option<String>,
    #[serde(rename = "type")]
    def_type: String,
    category: String,
    rarity: Option<String>,
    value_copper: Option<i64>,
    icon: Option<MineIcon>,
    professions: Vec<String>,
    crafted_item_id: Option<String>,
    cosmetic_id: Option<String>,
    materials: Vec<MineQty>,
    level: Option<i64>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineMoney {
    copper: Option<i64>,
    silver: Option<i64>,
    gold: Option<i64>,
    total_copper: Option<i64>,
}

impl MineMoney {
    fn total_copper(&self) -> i64 {
        if let Some(t) = self.total_copper {
            return t;
        }
        self.copper.unwrap_or(0) + 100 * self.silver.unwrap_or(0) + 10_000 * self.gold.unwrap_or(0)
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineRewards {
    items: Vec<MineQty>,
    money: Option<MineMoney>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl MineRewards {
    fn total_copper(&self) -> i64 {
        if let Some(m) = &self.money {
            let t = m.total_copper();
            if t != 0 {
                return t;
            }
        }
        let coin = |k: &str, mul: i64| {
            self.extra
                .get(k)
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .saturating_mul(mul)
        };
        coin("CopperCoins", 1) + coin("SilverCoins", 100) + coin("GoldCoins", 10_000)
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineObjective {
    #[serde(rename = "class")]
    class: String,
    kind: String,
    id: String,
    instruction: String,
    items: Vec<MineQty>,
    hand_in_npc_tag: Option<String>,
    target_npc_tag: Option<String>,
    target_item: Option<String>,
    location_tags_query: Option<Value>,
    properties: Value,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineStage {
    objectives: Vec<MineObjective>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineDialogueTurn {
    npc: Option<String>,
    player: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineDialogue {
    intro: Vec<MineDialogueTurn>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineQuest {
    tag: String,
    slug: String,
    name: String,
    kind: String,
    giver_tag: Option<String>,
    blurb: Option<String>,
    hand_in_instruction: Option<String>,
    difficulty: Option<String>,
    requires: Vec<String>,
    rewards: MineRewards,
    stages: Vec<MineStage>,
    dialogue: Option<MineDialogue>,
    giver: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineVendorItem {
    item_id: String,
    weight: Option<f64>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineNpc {
    id: String,
    tag: String,
    name: String,
    slug: String,
    function_title: Option<String>,
    portrait: Option<String>,
    vendor: Option<MineVendor>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineVendor {
    items: Vec<MineVendorItem>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineProfLevel {
    min_level: Option<i64>,
    max_level: Option<i64>,
    learn_price: Option<i64>,
    band: Option<String>,
    trainer: Option<String>,
    trainer_tag: Option<String>,
    rewards: Value,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineProfession {
    id: String,
    name: String,
    description: Option<String>,
    learn_text: Option<String>,
    forget_text: Option<String>,
    #[serde(rename = "type")]
    def_type: String,
    icon: Option<String>,
    levels: Vec<MineProfLevel>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineCharTextures {
    card: Option<String>,
    locked_card: Option<String>,
    portrait: Option<String>,
    portrait_dead: Option<String>,
    icon: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineCosmetics {
    default: Option<String>,
    unlockable: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineCharacter {
    id: String,
    slug: String,
    name: String,
    tagline: Option<String>,
    description: Option<String>,
    gender: Option<String>,
    disabled: bool,
    textures: MineCharTextures,
    cosmetics: MineCosmetics,
    rewards: Value,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineBestiary {
    id: String,
    creature: String,
    // Null for unnamed variants (permutations of a creature).
    name: Option<String>,
    health: Option<i64>,
    damage_profile: Option<String>,
    config_set: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineEffect {
    id: String,
    duration_policy: Option<String>,
    modifiers: Vec<Value>,
    tags: Value,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineTrap {
    id: String,
    properties: BTreeMap<String, Value>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineYield {
    item_id: String,
    profession: Option<String>,
    required_level: Option<i64>,
    chance_pct: Option<f64>,
    qty_min: Option<i64>,
    qty_max: Option<i64>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineGathering {
    yields: Vec<MineYield>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineLootEntry {
    // Null for generator-only entries (customGenerator instead).
    item_id: Option<String>,
    weight: Option<f64>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineLootTable {
    id: String,
    folder: String,
    weight_sum: Option<f64>,
    entries: Vec<MineLootEntry>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineLoot {
    tables: Vec<MineLootTable>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineContainerClass {
    properties: BTreeMap<String, Value>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineContainers {
    classes: BTreeMap<String, MineContainerClass>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineSkin {
    id: String,
    #[serde(rename = "type")]
    def_type: String,
    category: String,
    properties: Value,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineMasteryNode {
    id: String,
    branch: Option<String>,
    name: String,
    description_format: Option<String>,
    icon: Option<String>,
    max_points: Value,
    dependency: Value,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineMasteryTree {
    id: String,
    name: String,
    tiers: Vec<Value>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineMastery {
    trees: Vec<MineMasteryTree>,
    nodes: Vec<MineMasteryNode>,
}

/// Split a camelCase/underscore identifier into lowercase words:
/// `BP_SoundTrap_Corpse_Bagged` → `sound trap corpse bagged`,
/// `MrSweet` → `mr sweet`, `M02SmallCamp01` → `m02 small camp 01`.
fn words_of(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    for part in s.split(|c: char| !c.is_ascii_alphanumeric()) {
        if part.is_empty() {
            continue;
        }
        let chars: Vec<char> = part.chars().collect();
        let mut start = 0;
        for i in 1..chars.len() {
            let (prev, cur) = (chars[i - 1], chars[i]);
            let boundary = (prev.is_ascii_lowercase() && cur.is_ascii_uppercase())
                || (prev.is_ascii_alphabetic() && cur.is_ascii_digit())
                || (prev.is_ascii_digit() && cur.is_ascii_alphabetic())
                || (prev.is_ascii_uppercase()
                    && cur.is_ascii_uppercase()
                    && i + 1 < chars.len()
                    && chars[i + 1].is_ascii_lowercase());
            if boundary {
                words.push(chars[start..i].iter().collect::<String>().to_lowercase());
                start = i;
            }
        }
        words.push(chars[start..].iter().collect::<String>().to_lowercase());
    }
    words
}

fn slugify(s: &str) -> String {
    words_of(s).join("-")
}

/// Slug in the legacy companion db's style, derived from the display
/// name: accents transliterated, apostrophes become hyphens
/// ("Gardon's Gambit" → "gardon-s-gambit", "Évian" → "evian").
/// HungerMine's own slugs strip apostrophes instead
/// ("gardons-gambit"), which would break quest ids (progress keys)
/// and item paths shared with legacy map/icon data. Validated
/// against legacy db.json: quests 99/99, items 506/508 (two items
/// carry site-specific suffixes neither rule reproduces).
pub fn legacy_slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        let mapped: &str = match c {
            'à' | 'á' | 'â' | 'ä' | 'À' | 'Á' | 'Â' | 'Ä' => "a",
            'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => "e",
            'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => "i",
            'ò' | 'ó' | 'ô' | 'ö' | 'Ò' | 'Ó' | 'Ô' | 'Ö' => "o",
            'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => "u",
            'ç' | 'Ç' => "c",
            'ñ' | 'Ñ' => "n",
            'ÿ' | 'Ÿ' => "y",
            'æ' | 'Æ' => "ae",
            'œ' | 'Œ' => "oe",
            'ß' => "ss",
            '\'' | '’' | '‘' => "-",
            _ => "",
        };
        if !mapped.is_empty() {
            out.push_str(mapped);
            continue;
        }
        for lc in c.to_lowercase() {
            if lc.is_ascii_alphanumeric() {
                out.push(lc);
            } else if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
        }
    }
    out.trim_matches('-').to_string()
}

/// How well an item variant fits being the canonical holder of a
/// shared legacy slug (duplicate names in items.json: a tutorial
/// variant, a mechanism placeholder reusing another item's texture,
/// or an icon-less epic twin). Higher is better: name words found
/// in the texture name, then a non-tutorial asset id, then simply
/// having a texture. Map points and legacy ids were written against
/// the real item, so e.g. `blackened-striker` must be the rare
/// weapon (texture `…BlackenedStriker`), not the mech variant whose
/// texture is a saffron flower.
pub(crate) fn item_icon_rank(name: &str, texture: Option<&str>, id: &str) -> (usize, usize, usize) {
    let tex: String = texture
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let overlap = legacy_slug(name)
        .split('-')
        .filter(|w| w.len() >= 3 && tex.contains(w))
        .count();
    (
        overlap,
        usize::from(!id.starts_with("Tutorial_")),
        usize::from(texture.is_some()),
    )
}

fn humanize(s: &str) -> String {
    words_of(s)
        .iter()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Strip a known asset prefix (`BP_`, `GE_`, `DA_`, `LIT_`, `C_`) and
/// a trailing `_Spawner` before humanizing an asset id into a title.
fn humanize_asset(id: &str) -> String {
    let mut s = id;
    for p in ["BP_", "GE_", "DA_", "LIT_", "C_"] {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest;
            break;
        }
    }
    if let Some(rest) = s.strip_suffix("_Spawner") {
        s = rest;
    }
    humanize(s)
}

/// Copper total → old money value: `{amount, coin}` for a single
/// denomination, `{parts: [...]}` when several are needed
/// (100 copper = 1 silver, 100 silver = 1 gold).
pub fn money_value(total_copper: i64) -> Value {
    if total_copper <= 0 {
        return json!({ "amount": 0, "coin": "copper" });
    }
    let gold = total_copper / 10_000;
    let silver = (total_copper % 10_000) / 100;
    let copper = total_copper % 100;
    let mut parts = Vec::new();
    if gold > 0 {
        parts.push(json!({ "amount": gold, "coin": "gold" }));
    }
    if silver > 0 {
        parts.push(json!({ "amount": silver, "coin": "silver" }));
    }
    if copper > 0 {
        parts.push(json!({ "amount": copper, "coin": "copper" }));
    }
    if parts.len() == 1 {
        parts.into_iter().next().unwrap()
    } else {
        json!({ "parts": parts })
    }
}

fn clean_rarity(r: &str) -> String {
    r.strip_prefix("Rarity.").unwrap_or(r).to_lowercase()
}

fn unique_id(base: &str, used: &mut HashSet<String>) -> String {
    if used.insert(base.to_string()) {
        return base.to_string();
    }
    let mut n = 2;
    loop {
        let cand = format!("{base}-{n}");
        if used.insert(cand.clone()) {
            return cand;
        }
        n += 1;
    }
}

fn read_json<T: for<'de> Deserialize<'de> + Default>(dir: &Path, name: &str) -> T {
    let path = dir.join(name);
    let Ok(s) = fs::read_to_string(&path) else {
        return T::default();
    };
    match serde_json::from_str(&s) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("mine_db: {}: {e}", path.display());
            T::default()
        }
    }
}

fn read_list<T>(dir: &Path, name: &str) -> Vec<T>
where
    T: serde::de::DeserializeOwned + Default,
{
    let path = dir.join(name);
    let Ok(s) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    match serde_json::from_str::<Vec<T>>(&s) {
        Ok(v) => v,
        Err(e) => {
            // Per-entry fallback: one odd entry (new field shape)
            // must not sink the whole file.
            eprintln!("mine_db: {}: {e} (falling back to per-entry parse)", path.display());
            let Ok(values) = serde_json::from_str::<Vec<Value>>(&s) else {
                return Vec::new();
            };
            let total = values.len();
            let out: Vec<T> = values
                .into_iter()
                .filter_map(|v| serde_json::from_value(v).ok())
                .collect();
            if out.len() != total {
                eprintln!("mine_db: {}: skipped {} unparsable entries", path.display(), total - out.len());
            }
            out
        }
    }
}

struct Ctx {
    items: Vec<MineItem>,
    item_by_id: HashMap<String, usize>,
    recipes: Vec<MineRecipe>,
    recipe_by_id: HashMap<String, usize>,
    quests: Vec<MineQuest>,
    quest_by_tag: HashMap<String, usize>,
    npcs: Vec<MineNpc>,
    npc_by_tag: HashMap<String, usize>,
    professions: Vec<MineProfession>,
    prof_by_id: HashMap<String, usize>,
    skins: Vec<MineSkin>,
    skin_by_id: HashMap<String, usize>,
    icons: HashMap<String, String>,
    /// Record slugs (legacy style, see legacy_slug) keyed by the
    /// HungerMine asset id / quest tag / recipe id / NPC tag.
    item_slug: HashMap<String, String>,
    quest_slug: HashMap<String, String>,
    npc_slug: HashMap<String, String>,
    recipe_slug: HashMap<String, String>,
    // Reverse indexes for item Obtain/Uses tabs.
    recipes_by_crafted: HashMap<String, Vec<usize>>,
    recipes_using: HashMap<String, Vec<(usize, i64)>>,
    quests_rewarding: HashMap<String, Vec<(usize, i64)>>,
    quests_needing: HashMap<String, Vec<usize>>,
    vendors_by_item: HashMap<String, Vec<(usize, f64)>>,
    loot_by_item: HashMap<String, Vec<(usize, f64)>>,
    skins_using: HashMap<String, Vec<(usize, i64)>>,
}

impl Ctx {
    fn item(&self, item_id: &str) -> Option<&MineItem> {
        self.item_by_id.get(item_id).map(|&i| &self.items[i])
    }
    fn item_path(&self, item_id: &str) -> Option<String> {
        self.item_slug
            .get(item_id)
            .map(|s| format!("/items/{s}"))
            .or_else(|| self.item(item_id).map(|i| format!("/items/{}", i.slug)))
    }
    fn item_record_slug(&self, item_id: &str) -> String {
        self.item_slug
            .get(item_id)
            .cloned()
            .unwrap_or_else(|| self.item(item_id).map(|i| i.slug.clone()).unwrap_or_default())
    }
    fn quest_record_slug(&self, q: &MineQuest) -> String {
        self.quest_slug
            .get(&q.tag)
            .cloned()
            .unwrap_or_else(|| q.slug.clone())
    }
    fn item_name(&self, item_id: &str) -> String {
        self.item(item_id)
            .map(|i| i.name.clone())
            .unwrap_or_else(|| humanize_asset(item_id))
    }
    fn item_rarity(&self, item_id: &str) -> Option<String> {
        self.item(item_id)
            .and_then(|i| i.rarity.as_deref())
            .map(clean_rarity)
    }
    fn recipe_path(&self, idx: usize) -> String {
        let r = &self.recipes[idx];
        let slug = self.recipe_slug.get(&r.id).unwrap_or(&r.slug);
        format!("/recipes/{slug}")
    }
    fn npc(&self, tag: &str) -> Option<&MineNpc> {
        self.npc_by_tag.get(tag).map(|&i| &self.npcs[i])
    }
    fn npc_name(&self, tag: &str) -> String {
        self.npc(tag)
            .map(|n| n.name.clone())
            .unwrap_or_else(|| humanize(tag.rsplit('.').next().unwrap_or(tag)))
    }
    fn npc_path(&self, tag: &str) -> String {
        format!("/npcs/{}", self.npc_slug(tag))
    }
    fn npc_slug(&self, tag: &str) -> String {
        if let Some(s) = self.npc_slug.get(tag) {
            return s.clone();
        }
        match self.npc(tag) {
            Some(n) => n.slug.clone(),
            None => slugify(tag.rsplit('.').next().unwrap_or(tag)),
        }
    }
    fn profession_name(&self, id: &str) -> String {
        self.prof_by_id
            .get(id)
            .map(|&i| self.professions[i].name.clone())
            .unwrap_or_else(|| id.rsplit('.').next().unwrap_or(id).to_string())
    }
    fn quest_path(&self, idx: usize) -> String {
        let q = &self.quests[idx];
        let giver = q
            .giver_tag
            .as_deref()
            .map(|t| self.npc_slug(t))
            .unwrap_or_default();
        let slug = self.quest_record_slug(q);
        if giver.is_empty() {
            format!("/quests/{slug}")
        } else {
            format!("/quests/{giver}/{slug}")
        }
    }
    fn skin_path(&self, idx: usize) -> String {
        format!("/skins/{}", slugify(&self.skins[idx].id))
    }
    fn image_for_texture(&self, texture: &str) -> String {
        self.icons
            .get(texture)
            .cloned()
            .unwrap_or_else(|| format!("icons/{texture}.png"))
    }
    fn item_image(&self, item: &MineItem) -> Option<String> {
        item.icon
            .as_ref()
            .and_then(|i| i.texture.as_deref())
            .map(|t| self.image_for_texture(t))
    }
    fn recipe_image(&self, r: &MineRecipe) -> Option<String> {
        r.icon
            .as_ref()
            .and_then(|i| i.texture.as_deref())
            .map(|t| self.image_for_texture(t))
    }
}

fn row(
    name: impl Into<String>,
    href: Option<String>,
    sub: Option<String>,
    rarity: Option<String>,
) -> EntryRow {
    EntryRow {
        name: name.into(),
        href,
        sub,
        rarity,
        ..Default::default()
    }
}

fn qty_row(ctx: &Ctx, item_id: &str, qty: i64) -> EntryRow {
    let mut r = row(
        ctx.item_name(item_id),
        ctx.item_path(item_id),
        None,
        ctx.item_rarity(item_id),
    );
    r.qty = Some(json!(qty));
    r
}

fn quest_objective_kind(kind: &str) -> &str {
    match kind {
        "FetchGeneral" => "Collect",
        "Explore" => "Discover",
        "Interact" => "Inspect",
        "KillAllAIAtSpawner" => "Eliminate",
        other => other,
    }
}

fn objective_target_token(o: &MineObjective) -> Option<String> {
    match o.kind.as_str() {
        "FetchGeneral" => o.items.first().map(|i| i.item_id.clone()),
        "Talk" => o.target_npc_tag.clone(),
        "Explore" => o
            .location_tags_query
            .as_ref()
            .and_then(|q| q.get("TagDictionary"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            .map(str::to_string),
        "Interact" => o.target_item.as_ref().map(|t| {
            if t.ends_with("_C") {
                t.clone()
            } else {
                format!("{t}_C")
            }
        }),
        _ => None,
    }
}

struct SkinMeta {
    craft: Vec<MineQty>,
}

fn skin_base_data(skin: &MineSkin) -> Value {
    skin.properties
        .get("BaseData")
        .cloned()
        .unwrap_or(Value::Null)
}

fn skin_craft(skin: &MineSkin) -> Vec<MineQty> {
    let bd = skin_base_data(skin);
    bd.get("CraftIngredients")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| {
                    Some(MineQty {
                        item_id: v.get("Item")?.as_str()?.to_string(),
                        qty: v.get("Amount").and_then(Value::as_i64),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn loot_table_title(t: &MineLootTable) -> String {
    let folder_last = t.folder.rsplit('/').next().unwrap_or("");
    let suffix = t.id.rsplit('_').next().unwrap_or("");
    if folder_last.is_empty() {
        humanize_asset(&t.id)
    } else if suffix.is_empty() || suffix.eq_ignore_ascii_case(folder_last) {
        folder_last.to_string()
    } else {
        format!("{folder_last} {suffix}")
    }
}

fn loot_table_slug(t: &MineLootTable) -> String {
    let folder_last = t.folder.rsplit('/').next().unwrap_or("");
    let suffix = t.id.rsplit('_').next().unwrap_or("");
    if folder_last.is_empty() {
        slugify(&t.id)
    } else if suffix.is_empty() || suffix.eq_ignore_ascii_case(folder_last) {
        slugify(folder_last)
    } else {
        format!("{}-{}", slugify(folder_last), slugify(suffix))
    }
}

pub fn load_from_dir(dir: &Path) -> Option<Database> {
    if !dir.join("items.json").exists() {
        return None;
    }
    let manifest = read_json::<Manifest>(dir, "manifest.json");
    let items: Vec<MineItem> = read_list(dir, "items.json");
    if items.is_empty() {
        // A present-but-unparseable items.json should not silently
        // fall back to a legacy db.json next to it.
        eprintln!("mine_db: no items parsed from {}", dir.display());
        return None;
    }
    let recipes: Vec<MineRecipe> = read_list(dir, "recipes.json");
    let quests: Vec<MineQuest> = read_list(dir, "quests.json");
    let npcs: Vec<MineNpc> = read_list(dir, "npcs.json");
    let professions: Vec<MineProfession> = read_list(dir, "professions.json");
    let characters: Vec<MineCharacter> = read_list(dir, "characters.json");
    let bestiary: Vec<MineBestiary> = read_list(dir, "bestiary.json");
    let effects: Vec<MineEffect> = read_list(dir, "effects.json");
    let traps: Vec<MineTrap> = read_list(dir, "traps.json");
    let gathering = read_json::<MineGathering>(dir, "gathering.json");
    let loot = read_json::<MineLoot>(dir, "loot.json");
    let containers = read_json::<MineContainers>(dir, "containers.json");
    let skins: Vec<MineSkin> = read_list(dir, "skins.json");
    let mastery = read_json::<MineMastery>(dir, "mastery.json");
    let icons: HashMap<String, String> = read_json(dir, "icons.json");

    let mut ctx = Ctx {
        item_by_id: items
            .iter()
            .enumerate()
            .map(|(i, it)| (it.id.clone(), i))
            .collect(),
        recipe_by_id: recipes
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id.clone(), i))
            .collect(),
        quest_by_tag: quests
            .iter()
            .enumerate()
            .map(|(i, q)| (q.tag.clone(), i))
            .collect(),
        npc_by_tag: npcs
            .iter()
            .enumerate()
            .map(|(i, n)| (n.tag.clone(), i))
            .collect(),
        prof_by_id: professions
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.clone(), i))
            .collect(),
        skin_by_id: skins
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id.clone(), i))
            .collect(),
        items,
        recipes,
        quests,
        npcs,
        professions,
        skins,
        icons,
        item_slug: HashMap::new(),
        quest_slug: HashMap::new(),
        npc_slug: HashMap::new(),
        recipe_slug: HashMap::new(),
        recipes_by_crafted: HashMap::new(),
        recipes_using: HashMap::new(),
        quests_rewarding: HashMap::new(),
        quests_needing: HashMap::new(),
        vendors_by_item: HashMap::new(),
        loot_by_item: HashMap::new(),
        skins_using: HashMap::new(),
    };
    // Record slugs in legacy style (see legacy_slug), unique per
    // section with HungerMine slug as fallback.
    fn unique_slug(preferred: String, fallback: &str, used: &mut HashSet<String>) -> String {
        if used.insert(preferred.clone()) {
            return preferred;
        }
        if used.insert(fallback.to_string()) {
            return fallback.to_string();
        }
        unique_id(fallback, used)
    }
    {
        // Duplicate names share one legacy slug; the canonical
        // variant (see item_icon_rank) claims it first so map/icon
        // lookups written against the real item don't land on a
        // tutorial/mechanism/icon-less twin. Non-duplicates keep
        // file order, exactly as a plain sequential pass would.
        let rank_of = |it: &MineItem| {
            item_icon_rank(
                &it.name,
                it.icon.as_ref().and_then(|ic| ic.texture.as_deref()),
                &it.id,
            )
        };
        let mut winners: HashMap<String, (usize, (usize, usize, usize))> = HashMap::new();
        for (i, it) in ctx.items.iter().enumerate() {
            let legacy = legacy_slug(&it.name);
            let rank = rank_of(it);
            if winners.get(&legacy).is_none_or(|&(_, best)| rank > best) {
                winners.insert(legacy, (i, rank));
            }
        }
        let mut used = HashSet::new();
        let mut by_index: Vec<Option<String>> = vec![None; ctx.items.len()];
        for (i, it) in ctx.items.iter().enumerate() {
            if winners.get(&legacy_slug(&it.name)).is_some_and(|&(wi, _)| wi == i) {
                by_index[i] = Some(unique_slug(legacy_slug(&it.name), &it.slug, &mut used));
            }
        }
        ctx.item_slug = ctx
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let slug = match &by_index[i] {
                    Some(s) => s.clone(),
                    None => unique_slug(legacy_slug(&it.name), &it.slug, &mut used),
                };
                (it.id.clone(), slug)
            })
            .collect();
        let mut used = HashSet::new();
        ctx.quest_slug = ctx
            .quests
            .iter()
            .map(|q| {
                (
                    q.tag.clone(),
                    unique_slug(legacy_slug(&q.name), &q.slug, &mut used),
                )
            })
            .collect();
        let mut used = HashSet::new();
        ctx.npc_slug = ctx
            .npcs
            .iter()
            .map(|n| {
                (
                    n.tag.clone(),
                    unique_slug(legacy_slug(&n.name), &n.slug, &mut used),
                )
            })
            .collect();
        let mut used = HashSet::new();
        ctx.recipe_slug = ctx
            .recipes
            .iter()
            .map(|r| {
                (
                    r.id.clone(),
                    unique_slug(legacy_slug(&r.name), &r.slug, &mut used),
                )
            })
            .collect();
    }
    build_indexes(&mut ctx, &loot);

    let skin_metas: Vec<SkinMeta> = ctx
        .skins
        .iter()
        .map(|s| SkinMeta {
            craft: skin_craft(s),
        })
        .collect();

    let mut sections: Vec<(String, Vec<Record>)> = Vec::new();
    for name in SECTION_ORDER {
        let records = match name {
            "professions" => build_professions(&ctx),
            "quests" => build_quests(&ctx),
            "recipes" => build_recipes(&ctx, &skin_metas),
            "items" => build_items(&ctx, &loot),
            "npcs" => build_npcs(&ctx),
            "characters" => build_characters(&ctx, &characters),
            "bestiary" => build_bestiary(&bestiary),
            "effects" => build_effects(&effects),
            "traps" => build_traps(&traps),
            "gathering" => build_gathering(&ctx, &gathering),
            "loot" => build_loot(&ctx, &loot),
            "containers" => build_containers(&containers),
            "skins" => build_skins(&ctx, &skin_metas),
            "mastery" => build_mastery(&ctx, &mastery),
            _ => Vec::new(),
        };
        if !records.is_empty() {
            sections.push((name.to_string(), records));
        }
    }
    let mut db = Database::assemble(manifest.generated_at, sections);
    db.source_is_mine = true;
    Some(db)
}

fn build_indexes(ctx: &mut Ctx, loot: &MineLoot) {
    for (ri, r) in ctx.recipes.iter().enumerate() {
        if let Some(c) = &r.crafted_item_id {
            ctx.recipes_by_crafted.entry(c.clone()).or_default().push(ri);
        }
        for m in &r.materials {
            ctx.recipes_using
                .entry(m.item_id.clone())
                .or_default()
                .push((ri, m.qty.unwrap_or(1)));
        }
    }
    for (qi, q) in ctx.quests.iter().enumerate() {
        for it in &q.rewards.items {
            ctx.quests_rewarding
                .entry(it.item_id.clone())
                .or_default()
                .push((qi, it.qty.unwrap_or(1)));
        }
        for st in &q.stages {
            for o in &st.objectives {
                if o.kind == "FetchGeneral" {
                    for it in &o.items {
                        ctx.quests_needing
                            .entry(it.item_id.clone())
                            .or_default()
                            .push(qi);
                    }
                }
            }
        }
    }
    for (ni, n) in ctx.npcs.iter().enumerate() {
        if let Some(v) = &n.vendor {
            for vi in &v.items {
                ctx.vendors_by_item
                    .entry(vi.item_id.clone())
                    .or_default()
                    .push((ni, vi.weight.unwrap_or(0.0)));
            }
        }
    }
    for (ti, t) in loot.tables.iter().enumerate() {
        for e in &t.entries {
            if let Some(item_id) = &e.item_id {
                ctx.loot_by_item
                    .entry(item_id.clone())
                    .or_default()
                    .push((ti, e.weight.unwrap_or(0.0)));
            }
        }
    }
    for (si, s) in ctx.skins.iter().enumerate() {
        for m in skin_craft(s) {
            ctx.skins_using
                .entry(m.item_id.clone())
                .or_default()
                .push((si, m.qty.unwrap_or(1)));
        }
    }
}

fn base_record(section: &str, id: String, title: String) -> Record {
    let url = format!("/{section}/{id}");
    Record {
        section: section.to_string(),
        id,
        url,
        title,
        ..Default::default()
    }
}

fn build_professions(ctx: &Ctx) -> Vec<Record> {
    ctx.professions
        .iter()
        .map(|p| {
            let slug = legacy_slug(&p.name);
            let kind = p
                .def_type
                .strip_prefix("Profession.Type.")
                .unwrap_or(&p.def_type)
                .to_string();
            let mut rec = base_record("professions", slug, p.name.clone());
            rec.kind = Some(kind);
            rec.lore = p.description.clone();
            rec.image = p.icon.as_deref().map(|t| ctx.image_for_texture(t));
            if let (Some(lo), Some(hi)) = (
                p.levels.first().and_then(|l| l.min_level),
                p.levels.last().and_then(|l| l.max_level),
            ) {
                rec.facts
                    .insert("Ranks".to_string(), json!(format!("Lv {lo}-{hi}")));
            }
            // Who teaches it (distinct trainers across levels).
            let mut trainers: Vec<String> = Vec::new();
            for l in &p.levels {
                if let Some(tag) = &l.trainer_tag {
                    let name = ctx.npc_name(tag);
                    if !trainers.contains(&name) {
                        trainers.push(name);
                    }
                }
            }
            if !trainers.is_empty() {
                rec.essentials.push(EssentialBlock {
                    heading: "Who teaches it".to_string(),
                    text: Some(trainers.join(", ")),
                    ..Default::default()
                });
            }
            if let Some(t) = &p.learn_text {
                rec.essentials.push(EssentialBlock {
                    heading: "Learning".to_string(),
                    text: Some(t.clone()),
                    ..Default::default()
                });
            }
            // Recipes tab.
            let mut rows = Vec::new();
            for (ri, r) in ctx.recipes.iter().enumerate() {
                if !r.professions.contains(&p.id) {
                    continue;
                }
                let name = r
                    .crafted_item_id
                    .as_deref()
                    .map(|id| ctx.item_name(id))
                    .unwrap_or_else(|| r.name.clone());
                let sub = r.level.map(|lv| format!("Craft level required Lv {lv}"));
                rows.push(row(
                    name,
                    Some(ctx.recipe_path(ri)),
                    sub,
                    r.rarity.as_deref().map(clean_rarity),
                ));
            }
            if !rows.is_empty() {
                rec.tabs
                    .insert("Recipes".to_string(), BTreeMap::from([("Recipes".to_string(), rows)]));
            }
            // Training levels tab.
            let mut lv_rows = Vec::new();
            for l in &p.levels {
                let name = l.band.clone().unwrap_or_else(|| "Level".to_string());
                let mut sub = format!(
                    "Lv {}-{}",
                    l.min_level.unwrap_or(0),
                    l.max_level.unwrap_or(0)
                );
                if let Some(tag) = &l.trainer_tag {
                    sub.push_str(&format!(" · {}", ctx.npc_name(tag)));
                }
                if let Some(price) = l.learn_price {
                    if price > 0 {
                        sub.push_str(&format!(
                            " · {}",
                            crate::db::format_money(&money_value(price)).unwrap_or_default()
                        ));
                    }
                }
                lv_rows.push(row(name, None, Some(sub), None));
            }
            if !lv_rows.is_empty() {
                rec.tabs.insert(
                    "Training".to_string(),
                    BTreeMap::from([("Levels".to_string(), lv_rows)]),
                );
            }
            rec
        })
        .collect()
}

fn build_quests(ctx: &Ctx) -> Vec<Record> {
    ctx.quests
        .iter()
        .enumerate()
        .map(|(qi, q)| {
            let qslug = ctx.quest_record_slug(q);
            let mut rec = Record {
                section: "quests".to_string(),
                id: qslug.clone(),
                url: ctx.quest_path(qi),
                title: q.name.clone(),
                kind: Some(q.kind.clone()),
                record_type: Some(if q.kind == "story" {
                    "Story Quest".to_string()
                } else {
                    "Standalone".to_string()
                }),
                difficulty: q.difficulty.clone(),
                lore: q.blurb.clone(),
                ..Default::default()
            };
            if let Some(tag) = &q.giver_tag {
                rec.giver = Some(ctx.npc_slug(tag));
                rec.giver_name = Some(
                    q.giver
                        .clone()
                        .unwrap_or_else(|| ctx.npc_name(tag)),
                );
            } else if let Some(g) = &q.giver {
                rec.giver_name = Some(g.clone());
            }
            if let Some(first) = q.requires.first() {
                rec.after = ctx
                    .quest_by_tag
                    .get(first)
                    .map(|&i| ctx.quest_record_slug(&ctx.quests[i]));
            }
            if let Some(h) = &q.hand_in_instruction {
                if !h.is_empty() {
                    rec.facts.insert("Hand-in".to_string(), json!(h));
                }
            }
            if !q.requires.is_empty() {
                let titles: Vec<Value> = q
                    .requires
                    .iter()
                    .map(|t| {
                        json!(ctx
                            .quest_by_tag
                            .get(t)
                            .map(|&i| ctx.quests[i].name.clone())
                            .unwrap_or_else(|| t.clone()))
                    })
                    .collect();
                rec.facts.insert("Requires".to_string(), Value::Array(titles));
                let links: Vec<EntryRow> = q
                    .requires
                    .iter()
                    .filter_map(|t| ctx.quest_by_tag.get(t).copied())
                    .map(|i| {
                        row(
                            ctx.quests[i].name.clone(),
                            Some(ctx.quest_path(i)),
                            ctx.quests[i].giver.clone(),
                            None,
                        )
                    })
                    .collect();
                if !links.is_empty() {
                    rec.essentials.push(EssentialBlock {
                        heading: "Requires".to_string(),
                        links,
                        ..Default::default()
                    });
                }
            }
            let money = q.rewards.total_copper();
            if money > 0 {
                rec.facts.insert("Money".to_string(), money_value(money));
            }
            // Objectives, flattened across stages in order.
            let mut idx = 0usize;
            for st in &q.stages {
                for o in &st.objectives {
                    let kind = quest_objective_kind(&o.kind).to_string();
                    let mut key = format!("{qslug}|#{idx}");
                    if let Some(tok) = objective_target_token(o) {
                        key.push_str(&format!(" {qslug}|{tok}"));
                    }
                    idx += 1;
                    let mut items = Vec::new();
                    if kind == "Collect" {
                        for it in &o.items {
                            items.push(ObjectiveItemLink {
                                name: Some(ctx.item_name(&it.item_id)),
                                href: ctx.item_path(&it.item_id),
                            });
                        }
                    }
                    let npc_tag = o.hand_in_npc_tag.as_ref().or(o.target_npc_tag.as_ref());
                    let best = npc_tag.map(|tag| ObjectiveBest {
                        name: Some(ctx.npc_name(tag)),
                        href: Some(ctx.npc_path(tag)),
                        odds: None,
                    });
                    rec.objectives.push(QuestObjective {
                        key: Some(key),
                        n: Some(idx as i32),
                        text: o.instruction.clone(),
                        kind: Some(kind),
                        items,
                        best,
                    });
                }
            }
            // Rewards (items; money lives in facts like the old db).
            for it in &q.rewards.items {
                rec.rewards.push(qty_row(ctx, &it.item_id, it.qty.unwrap_or(1)));
            }
            // Dialogue intro as an essentials block.
            if let Some(d) = &q.dialogue {
                if !d.intro.is_empty() {
                    let mut lines = Vec::new();
                    for turn in d.intro.iter().take(8) {
                        if let Some(npc) = &turn.npc {
                            lines.push(npc.clone());
                        }
                        for p in &turn.player {
                            lines.push(format!("— {p}"));
                        }
                    }
                    if !lines.is_empty() {
                        rec.essentials.push(EssentialBlock {
                            heading: "Dialogue".to_string(),
                            text: Some(lines.join("\n")),
                            ..Default::default()
                        });
                    }
                }
            }
            rec
        })
        .collect()
}

fn build_recipes(ctx: &Ctx, skin_metas: &[SkinMeta]) -> Vec<Record> {
    ctx.recipes
        .iter()
        .map(|r| {
            let rec_slug = ctx.recipe_slug.get(&r.id).cloned().unwrap_or_else(|| r.slug.clone());
            let mut rec = base_record("recipes", rec_slug, r.name.clone());
            rec.kind = Some(
                r.def_type
                    .strip_prefix("InventoryDefinition_")
                    .or_else(|| r.def_type.strip_prefix("InventoryDef_"))
                    .unwrap_or(&r.def_type)
                    .to_string(),
            );
            rec.category = Some(r.category.clone());
            rec.rarity = r.rarity.as_deref().map(clean_rarity);
            rec.lore = r.description.clone().or_else(|| r.flavour_text.clone());
            rec.image = ctx.recipe_image(r);
            if let Some(v) = r.value_copper {
                if v > 0 {
                    rec.facts.insert("Base value".to_string(), money_value(v));
                }
            }
            if let Some(lv) = r.level {
                rec.facts.insert("Level".to_string(), json!(lv));
            }
            if !r.professions.is_empty() {
                let names: Vec<String> = r
                    .professions
                    .iter()
                    .map(|p| ctx.profession_name(p))
                    .collect();
                rec.facts
                    .insert("Profession".to_string(), json!(names.join(", ")));
            }
            // Materials tab (skin craft ingredients for cosmetic recipes).
            let mut mat_rows: Vec<EntryRow> = r
                .materials
                .iter()
                .map(|m| qty_row(ctx, &m.item_id, m.qty.unwrap_or(1)))
                .collect();
            if mat_rows.is_empty() {
                if let Some(sid) = &r.cosmetic_id {
                    if let Some(&si) = ctx.skin_by_id.get(sid) {
                        mat_rows = skin_metas[si]
                            .craft
                            .iter()
                            .map(|m| qty_row(ctx, &m.item_id, m.qty.unwrap_or(1)))
                            .collect();
                    }
                }
            }
            if !mat_rows.is_empty() {
                rec.tabs.insert(
                    "Materials".to_string(),
                    BTreeMap::from([("Materials".to_string(), mat_rows)]),
                );
            }
            // Output tab.
            let mut out_rows = Vec::new();
            if let (Some(cid), Some(item)) = (
                r.crafted_item_id.as_deref(),
                r.crafted_item_id.as_deref().and_then(|id| ctx.item(id)),
            ) {
                let _ = cid;
                out_rows.push(row(
                    item.name.clone(),
                    ctx.item_path(&item.id),
                    None,
                    item.rarity.as_deref().map(clean_rarity),
                ));
            } else if let Some(sid) = &r.cosmetic_id {
                if let Some(&si) = ctx.skin_by_id.get(sid) {
                    let bd = skin_base_data(&ctx.skins[si]);
                    let name = bd
                        .get("ItemName")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| humanize_asset(sid));
                    out_rows.push(row(name, Some(ctx.skin_path(si)), Some("Cosmetic".to_string()), None));
                }
            }
            if !out_rows.is_empty() {
                rec.tabs
                    .insert("Output".to_string(), BTreeMap::from([("Output".to_string(), out_rows)]));
            }
            rec
        })
        .collect()
}

fn build_items(ctx: &Ctx, loot: &MineLoot) -> Vec<Record> {
    ctx.items
        .iter()
        .map(|item| {
            let mut rec = base_record("items", ctx.item_record_slug(&item.id), item.name.clone());
            rec.kind = Some(
                item.category
                    .rsplit('/')
                    .next()
                    .unwrap_or(&item.category)
                    .to_string(),
            );
            rec.category = Some(format!("/items/{}", slugify(&item.category)));
            rec.rarity = item.rarity.as_deref().map(clean_rarity);
            rec.lore = item.flavour_text.clone().or_else(|| item.description.clone());
            rec.image = ctx.item_image(item);
            if let Some(v) = item.value_copper {
                if v > 0 {
                    rec.facts.insert("Base value".to_string(), money_value(v));
                }
            }
            if let Some(ms) = item.max_stack {
                rec.facts.insert("Max stack".to_string(), json!(ms));
            }
            let dtype = item
                .def_type
                .strip_prefix("InventoryDefinition_")
                .or_else(|| item.def_type.strip_prefix("InventoryDef_"))
                .unwrap_or(&item.def_type);
            if !dtype.is_empty() {
                rec.facts.insert("Type".to_string(), json!(dtype));
            }
            if !item.tags.is_empty() {
                rec.facts
                    .insert("Tags".to_string(), json!(item.tags.join(", ")));
            }
            if let Some(lg) = &item.loot_generation {
                if let Some(mx) = lg.max {
                    rec.facts
                        .insert("Loot generation".to_string(), json!(format!("up to {mx}")));
                }
            }
            // Scalar gameplay properties (damage, range, ...) as facts;
            // mesh/class/component references are noise here.
            if let Some(obj) = item.properties.as_object() {
                for (k, v) in obj {
                    if k.contains("Mesh") || k.contains("Class") || k.contains("Component") {
                        continue;
                    }
                    if v.is_number() || v.is_string() || v.is_boolean() {
                        rec.facts.insert(humanize(k), v.clone());
                    }
                }
            }

            // Obtain tab.
            let mut obtain = BTreeMap::new();
            if let Some(list) = ctx.recipes_by_crafted.get(&item.id) {
                let rows: Vec<EntryRow> = list
                    .iter()
                    .map(|&ri| {
                        let r = &ctx.recipes[ri];
                        let profs: Vec<String> = r
                            .professions
                            .iter()
                            .map(|p| ctx.profession_name(p))
                            .collect();
                        let mut row = row(
                            r.name.clone(),
                            Some(ctx.recipe_path(ri)),
                            Some(format!(
                                "{} · Lv {}",
                                profs.join(", "),
                                r.level.unwrap_or(1)
                            )),
                            r.rarity.as_deref().map(clean_rarity),
                        );
                        row.inputs = r
                            .materials
                            .iter()
                            .map(|m| RecipeInput {
                                name: ctx.item_name(&m.item_id),
                                href: ctx.item_path(&m.item_id),
                                qty: Some(json!(format!("×{}", m.qty.unwrap_or(1)))),
                            })
                            .collect();
                        row
                    })
                    .collect();
                obtain.insert("Guaranteed · Craft".to_string(), rows);
            }
            if let Some(list) = ctx.vendors_by_item.get(&item.id) {
                let rows: Vec<EntryRow> = list
                    .iter()
                    .map(|&(ni, w)| {
                        let mut r = row(
                            ctx.npcs[ni].name.clone(),
                            Some(ctx.npc_path(&ctx.npcs[ni].tag)),
                            Some("Vendor stock".to_string()),
                            None,
                        );
                        r.qty = Some(json!(w));
                        r
                    })
                    .collect();
                obtain.insert("Vendors".to_string(), rows);
            }
            if let Some(list) = ctx.quests_rewarding.get(&item.id) {
                let rows: Vec<EntryRow> = list
                    .iter()
                    .map(|&(qi, qty)| {
                        let mut r = row(
                            ctx.quests[qi].name.clone(),
                            Some(ctx.quest_path(qi)),
                            None,
                            None,
                        );
                        r.qty = Some(json!(qty));
                        r
                    })
                    .collect();
                obtain.insert("Quest rewards".to_string(), rows);
            }
            if let Some(list) = ctx.loot_by_item.get(&item.id) {
                let mut rows: Vec<EntryRow> = list
                    .iter()
                    .filter_map(|&(ti, w)| {
                        let t = &loot.tables[ti];
                        let sum = t.weight_sum.unwrap_or(0.0);
                        if w <= 0.0 || sum <= 0.0 {
                            return None;
                        }
                        let pct = w / sum * 100.0;
                        let mut r = row(
                            loot_table_title(t),
                            Some(format!("/loot/{}", loot_table_slug(t))),
                            Some(t.folder.clone()),
                            None,
                        );
                        r.odds = Some(crate::db::Odds {
                            guaranteed: false,
                            pct: Some(pct),
                            one_in: Some(sum / w),
                            per: Some("draws".to_string()),
                        });
                        Some(r)
                    })
                    .collect();
                rows.sort_by(|a, b| {
                    let pa = a.odds.as_ref().and_then(|o| o.pct).unwrap_or(0.0);
                    let pb = b.odds.as_ref().and_then(|o| o.pct).unwrap_or(0.0);
                    pb.partial_cmp(&pa).unwrap_or(std::cmp::Ordering::Equal)
                });
                rows.truncate(12);
                if !rows.is_empty() {
                    obtain.insert("Loot tables".to_string(), rows);
                }
            }
            if !obtain.is_empty() {
                rec.tabs.insert("Obtain".to_string(), obtain);
            }

            // Uses tab.
            let mut uses = BTreeMap::new();
            if let Some(list) = ctx.recipes_using.get(&item.id) {
                let mut seen = HashSet::new();
                let mut rows = Vec::new();
                for &(ri, qty) in list {
                    if !seen.insert(ri) {
                        continue;
                    }
                    rows.push(row(
                        ctx.recipes[ri].name.clone(),
                        Some(ctx.recipe_path(ri)),
                        Some(format!("×{qty} material")),
                        ctx.recipes[ri].rarity.as_deref().map(clean_rarity),
                    ));
                }
                uses.insert("Crafting".to_string(), rows);
            }
            if let Some(list) = ctx.quests_needing.get(&item.id) {
                let mut seen = HashSet::new();
                let mut rows = Vec::new();
                for &qi in list {
                    if !seen.insert(qi) {
                        continue;
                    }
                    rows.push(row(
                        ctx.quests[qi].name.clone(),
                        Some(ctx.quest_path(qi)),
                        None,
                        None,
                    ));
                }
                uses.insert("Quests".to_string(), rows);
            }
            if let Some(list) = ctx.skins_using.get(&item.id) {
                let mut rows = Vec::new();
                for &(si, amt) in list {
                    let bd = skin_base_data(&ctx.skins[si]);
                    let name = bd
                        .get("ItemName")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| humanize_asset(&ctx.skins[si].id));
                    rows.push(row(
                        name,
                        Some(ctx.skin_path(si)),
                        Some(format!("×{amt} cosmetic ingredient")),
                        None,
                    ));
                }
                uses.insert("Cosmetics".to_string(), rows);
            }
            if !uses.is_empty() {
                rec.tabs.insert("Uses".to_string(), uses);
            }
            rec
        })
        .collect()
}

fn price_of(ctx: &Ctx, item_id: &str) -> Option<Value> {
    ctx.item(item_id)
        .and_then(|i| i.value_copper)
        .filter(|v| *v > 0)
        .map(money_value)
}

fn build_npcs(ctx: &Ctx) -> Vec<Record> {
    ctx.npcs
        .iter()
        .map(|n| {
            let nslug = ctx.npc_slug.get(&n.tag).cloned().unwrap_or_else(|| n.slug.clone());
            let mut rec = base_record("npcs", nslug, n.name.clone());
            rec.kind = Some(
                n.function_title
                    .clone()
                    .unwrap_or_else(|| "NPC".to_string()),
            );
            rec.category = Some("/npcs".to_string());
            rec.image = n.portrait.as_deref().map(|t| ctx.image_for_texture(t));
            if let Some(f) = &n.function_title {
                rec.facts.insert("Function".to_string(), json!(f));
            }
            if let Some(v) = &n.vendor {
                rec.facts
                    .insert("Shop".to_string(), json!(format!("{} items", v.items.len())));
            }
            let given: Vec<&MineQuest> = ctx
                .quests
                .iter()
                .filter(|q| q.giver_tag.as_deref() == Some(n.tag.as_str()))
                .collect();
            if !given.is_empty() {
                let titles: Vec<Value> = given.iter().map(|q| json!(q.name)).collect();
                rec.facts.insert("Quests".to_string(), Value::Array(titles));
                rec.essentials.push(EssentialBlock {
                    heading: "Quests".to_string(),
                    links: given
                        .iter()
                        .filter_map(|q| {
                            ctx.quest_by_tag
                                .get(&q.tag)
                                .map(|&qi| row(q.name.clone(), Some(ctx.quest_path(qi)), None, None))
                        })
                        .collect(),
                    ..Default::default()
                });
            }
            if let Some(v) = &n.vendor {
                let total_w: f64 = v.items.iter().map(|i| i.weight.unwrap_or(0.0)).sum();
                let rows: Vec<EntryRow> = v
                    .items
                    .iter()
                    .map(|vi| {
                        let pct = if total_w > 0.0 {
                            vi.weight.unwrap_or(0.0) / total_w * 100.0
                        } else {
                            0.0
                        };
                        let sub = format!("{pct:.1} % of stock");
                        if let Some(item) = ctx.item(&vi.item_id) {
                            let mut r = row(
                                item.name.clone(),
                                ctx.item_path(&vi.item_id),
                                Some(sub),
                                item.rarity.as_deref().map(clean_rarity),
                            );
                            r.price = price_of(ctx, &vi.item_id);
                            r
                        } else if let Some(&ri) = ctx.recipe_by_id.get(&vi.item_id) {
                            let rcp = &ctx.recipes[ri];
                            let mut r = row(
                                rcp.name.clone(),
                                Some(ctx.recipe_path(ri)),
                                Some(sub),
                                rcp.rarity.as_deref().map(clean_rarity),
                            );
                            r.price = rcp.value_copper.filter(|v| *v > 0).map(money_value);
                            r
                        } else {
                            row(ctx.item_name(&vi.item_id), None, Some(sub), None)
                        }
                    })
                    .collect();
                if !rows.is_empty() {
                    rec.tabs.insert(
                        "Shop".to_string(),
                        BTreeMap::from([("Shop".to_string(), rows)]),
                    );
                }
            }
            rec
        })
        .collect()
}

fn build_characters(ctx: &Ctx, characters: &[MineCharacter]) -> Vec<Record> {
    characters
        .iter()
        .map(|c| {
            let cslug = {
                let s = legacy_slug(&c.name);
                if s.is_empty() { c.slug.clone() } else { s }
            };
            let mut rec = base_record("characters", cslug, c.name.clone());
            rec.kind = Some(match &c.tagline {
                Some(t) => format!("Playable character · {t}"),
                None => "Playable character".to_string(),
            });
            rec.lore = c.description.clone();
            rec.image = c
                .textures
                .portrait
                .as_deref()
                .or(c.textures.icon.as_deref())
                .or(c.textures.card.as_deref())
                .map(|t| ctx.image_for_texture(t));
            if let Some(g) = &c.gender {
                rec.facts.insert("Gender".to_string(), json!(g));
            }
            if c.disabled {
                rec.facts.insert("Status".to_string(), json!("Unreleased"));
            }
            // Signature abilities from level rewards
            // (Ability_Pass_*/Tac_*/Ult_* assets).
            if let Some(levels) = c.rewards.get("LevelRewards").and_then(Value::as_array) {
                let mut blocks = Vec::new();
                for lv in levels {
                    let level = lv.get("Key").and_then(Value::as_str).unwrap_or("");
                    let Some(assets) = lv
                        .get("Value")
                        .and_then(|v| v.get("Assets"))
                        .and_then(Value::as_array)
                    else {
                        continue;
                    };
                    for a in assets {
                        let Some(asset) = a.as_str() else { continue };
                        let (label, rest) = if let Some(r) = asset.strip_prefix("Ability_Pass_") {
                            ("Passive", r)
                        } else if let Some(r) = asset.strip_prefix("Ability_Tac_") {
                            ("Tactical", r)
                        } else if let Some(r) = asset.strip_prefix("Ability_Ult_") {
                            ("Ultimate", r)
                        } else {
                            continue;
                        };
                        blocks.push(EssentialBlock {
                            heading: format!("{label} · Level {level}"),
                            text: Some(humanize(rest)),
                            ..Default::default()
                        });
                    }
                }
                rec.essentials.extend(blocks);
            }
            // Cosmetics: default + unlockable skin records when found.
            let mut cos_ids: Vec<String> = Vec::new();
            if let Some(d) = &c.cosmetics.default {
                cos_ids.push(d.clone());
            }
            cos_ids.extend(c.cosmetics.unlockable.iter().cloned());
            let mut rows = Vec::new();
            for cid in cos_ids {
                let found = ctx
                    .skin_by_id
                    .get(&cid)
                    .or_else(|| ctx.skin_by_id.get(&format!("Skin_{cid}")))
                    .copied();
                if let Some(si) = found {
                    let bd = skin_base_data(&ctx.skins[si]);
                    let name = bd
                        .get("ItemName")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| humanize_asset(&ctx.skins[si].id));
                    rows.push(row(name, Some(ctx.skin_path(si)), None, None));
                }
            }
            if !rows.is_empty() {
                rec.tabs.insert(
                    "Cosmetics".to_string(),
                    BTreeMap::from([("Cosmetics".to_string(), rows)]),
                );
            }
            rec
        })
        .collect()
}

fn build_bestiary(bestiary: &[MineBestiary]) -> Vec<Record> {
    let mut used: HashSet<String> = HashSet::new();
    bestiary
        .iter()
        .map(|b| {
            // Unnamed variants: humanize the asset id ("Dreg
            // Grenadier 01a") so search results stay distinguishable
            // instead of many identical creature titles.
            let title = b
                .name
                .clone()
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| humanize_asset(&b.id));
            let id = unique_id(&slugify(&title), &mut used);
            let mut rec = base_record("bestiary", id, title);
            rec.kind = Some(b.creature.clone());
            if !b.creature.is_empty() {
                rec.facts.insert("Creature".to_string(), json!(b.creature));
            }
            if let Some(h) = b.health {
                rec.facts.insert("Health".to_string(), json!(h));
            }
            if let Some(d) = &b.damage_profile {
                rec.facts.insert("Damage profile".to_string(), json!(d));
            }
            if let Some(cs) = &b.config_set {
                rec.essentials.push(EssentialBlock {
                    heading: "Config set".to_string(),
                    text: Some(cs.clone()),
                    ..Default::default()
                });
            }
            rec
        })
        .collect()
}

fn build_effects(effects: &[MineEffect]) -> Vec<Record> {
    let mut used: HashSet<String> = HashSet::new();
    effects
        .iter()
        .map(|e| {
            let title = humanize_asset(&e.id);
            let id = unique_id(&slugify(&title), &mut used);
            let mut rec = base_record("effects", id, title);
            rec.kind = Some("Gameplay effect".to_string());
            if let Some(d) = &e.duration_policy {
                rec.facts.insert("Duration policy".to_string(), json!(d));
            }
            let mut attrs: Vec<String> = Vec::new();
            for m in &e.modifiers {
                if let Some(a) = m
                    .get("Attribute")
                    .and_then(|v| v.get("AttributeName"))
                    .and_then(Value::as_str)
                {
                    if !attrs.contains(&a.to_string()) {
                        attrs.push(a.to_string());
                    }
                }
            }
            if !attrs.is_empty() {
                rec.facts
                    .insert("Modifiers".to_string(), json!(attrs.join(", ")));
            }
            if !e.tags.is_null() {
                rec.facts.insert("Tags".to_string(), e.tags.clone());
            }
            rec
        })
        .collect()
}

fn build_traps(traps: &[MineTrap]) -> Vec<Record> {
    let mut used: HashSet<String> = HashSet::new();
    traps
        .iter()
        .map(|t| {
            let title = humanize_asset(&t.id);
            let id = unique_id(&slugify(&title), &mut used);
            let mut rec = base_record("traps", id, title);
            rec.kind = Some("Trap".to_string());
            for (k, v) in &t.properties {
                if v.is_number() || v.is_string() || v.is_boolean() {
                    rec.facts.insert(humanize(k), v.clone());
                }
            }
            rec
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_dir() -> std::path::PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ho-mine-{unique}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_fixture(dir: &Path) {
        fs::write(
            dir.join("items.json"),
            r#"[
                {"id":"ID_Common_Flour","slug":"flour","name":"Flour","category":"Generic/Common","rarity":"common","valueCopper":3,"maxStack":10,"icon":{"texture":"T_UI_Item_Flour"},"properties":{}},
                {"id":"ID_Common_Rye","slug":"rye","name":"Rye","category":"Generic/Common","rarity":"common","valueCopper":125,"icon":{"texture":"T_UI_Item_Rye"},"properties":{}},
                {"id":"ID_Uncommon_Tongs","slug":"blacksmiths-tongs","name":"Blacksmith's Tongs","category":"Tools","rarity":"rare","valueCopper":500,"properties":{}}
            ]"#,
        )
        .unwrap();
        fs::write(
            dir.join("quests.json"),
            r#"[
                {"tag":"Quest.Eloise.Q01","slug":"a-warm-welcome","name":"A Warm Welcome","kind":"story","giverTag":"Character.NPC.Eloise","giver":"Eloise","difficulty":"Medium","requires":[],"rewards":{"items":[],"money":{"copper":35,"silver":50,"gold":0,"totalCopper":5035}},"stages":[{"objectives":[
                    {"class":"BP_Talk01","kind":"Talk","id":"Quest.Eloise.Q01.Talk01","instruction":"Talk to Louis.","targetNpcTag":"Character.NPC.Louis"},
                    {"class":"BP_Fetch01","kind":"FetchGeneral","id":"Quest.Eloise.Q01.Fetch01","instruction":"Find 10x Flour.","handInNpcTag":"Character.NPC.Eloise","items":[{"itemId":"ID_Common_Flour","qty":10}]}
                ]}]},
                {"tag":"Quest.Louis.Q02","slug":"gardons-gambit","name":"Gardon's Gambit","kind":"story","giverTag":"Character.NPC.Louis","giver":"Louis","requires":["Quest.Eloise.Q01"],"rewards":{},"stages":[]}
            ]"#,
        )
        .unwrap();
        fs::write(
            dir.join("npcs.json"),
            r#"[
                {"id":"DA_Eloise","tag":"Character.NPC.Eloise","name":"Eloise","slug":"eloise"},
                {"id":"DA_Louis","tag":"Character.NPC.Louis","name":"Louis","slug":"louis"}
            ]"#,
        )
        .unwrap();
        fs::write(dir.join("icons.json"), "{}").unwrap();
    }

    #[test]
    fn money_value_decomposes_copper() {
        assert_eq!(money_value(3), json!({ "amount": 3, "coin": "copper" }));
        assert_eq!(
            money_value(125),
            json!({ "parts": [{ "amount": 1, "coin": "silver" }, { "amount": 25, "coin": "copper" }] })
        );
        assert_eq!(
            money_value(10_100),
            json!({ "parts": [{ "amount": 1, "coin": "gold" }, { "amount": 1, "coin": "silver" }] })
        );
    }

    #[test]
    fn slugify_and_humanize_asset_ids() {
        assert_eq!(slugify("MrSweet"), "mr-sweet");
        assert_eq!(slugify("BP_SoundTrap_Corpse_Bagged"), "bp-sound-trap-corpse-bagged");
        assert_eq!(humanize_asset("GE_AddArmor"), "Add Armor");
        assert_eq!(humanize_asset("BP_SoundTrap_Corpse_Bagged"), "Sound Trap Corpse Bagged");
    }

    #[test]
    fn synthesizes_records_with_compatible_keys_and_prices() {
        let dir = tmp_dir();
        write_fixture(&dir);
        let db = Database::load_from_dir(&dir).expect("mine db loads");
        assert!(db.section_names.contains(&"quests".to_string()));
        assert!(db.section_names.contains(&"items".to_string()));

        let quest = db.quests().next().expect("quest record");
        assert_eq!(quest.id, "a-warm-welcome");
        assert_eq!(quest.record_type.as_deref(), Some("Story Quest"));
        assert_eq!(quest.path(), "/quests/eloise/a-warm-welcome");
        assert_eq!(quest.objectives.len(), 2);
        let talk_key = quest.objectives[0].key.as_deref().unwrap();
        assert!(talk_key.contains("a-warm-welcome|Character.NPC.Louis"), "{talk_key}");
        assert_eq!(quest.objectives[0].kind.as_deref(), Some("Talk"));
        let fetch = &quest.objectives[1];
        assert_eq!(fetch.kind.as_deref(), Some("Collect"));
        assert!(
            fetch.key.as_deref().unwrap().contains("a-warm-welcome|ID_Common_Flour"),
            "{:?}",
            fetch.key
        );
        assert_eq!(fetch.items[0].href.as_deref(), Some("/items/flour"));

        let flour = db.record_by_path("/items/flour").expect("flour").1;
        assert_eq!(crate::db::price_text(flour).as_deref(), Some("3c"));
        let rye = db.record_by_path("/items/rye").expect("rye").1;
        assert_eq!(crate::db::price_text(rye).as_deref(), Some("1s 25c"));
        // Apostrophe names use legacy-style slugs (progress keys and
        // legacy map/icon paths depend on them), not HungerMine's.
        let tongs = db
            .record_by_path("/items/blacksmith-s-tongs")
            .expect("tongs legacy slug")
            .1;
        assert_eq!(tongs.title, "Blacksmith's Tongs");
        let gambit = db
            .quests()
            .find(|q| q.id == "gardon-s-gambit")
            .expect("quest legacy slug");
        assert_eq!(gambit.after.as_deref(), Some("a-warm-welcome"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_from_dir_prefers_mine_layout_over_legacy_db() {
        let dir = tmp_dir();
        write_fixture(&dir);
        fs::write(
            dir.join("db.json"),
            r#"{"sections":{"items":[{"section":"items","id":"legacy","url":"https://example.invalid/items/legacy","title":"Legacy Only"}]}}"#,
        )
        .unwrap();
        let db = Database::load_from_dir(&dir).expect("loads");
        assert!(db.record_by_path("/items/flour").is_some());
        assert!(db.record_by_path("/items/legacy").is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}

fn build_gathering(ctx: &Ctx, gathering: &MineGathering) -> Vec<Record> {
    let mut order: Vec<String> = Vec::new();
    let mut by_item: HashMap<String, Vec<MineYield>> = HashMap::new();
    for y in &gathering.yields {
        if !by_item.contains_key(&y.item_id) {
            order.push(y.item_id.clone());
        }
        by_item
            .entry(y.item_id.clone())
            .or_default()
            .push(MineYield {
                item_id: y.item_id.clone(),
                profession: y.profession.clone(),
                required_level: y.required_level,
                chance_pct: y.chance_pct,
                qty_min: y.qty_min,
                qty_max: y.qty_max,
            });
    }
    let mut out = Vec::new();
    for item_id in order {
        let yields = &by_item[&item_id];
        let Some(item) = ctx.item(&item_id) else {
            continue;
        };
        let mut rec = base_record("gathering", ctx.item_record_slug(&item.id), item.name.clone());
        rec.kind = Some("Gathering".to_string());
        rec.category = Some("/gathering".to_string());
        rec.rarity = item.rarity.as_deref().map(clean_rarity);
        rec.lore = item.flavour_text.clone().or_else(|| item.description.clone());
        rec.image = ctx.item_image(item);
        let mut seen = HashSet::new();
        for y in yields {
            let prof = y
                .profession
                .as_deref()
                .map(|p| ctx.profession_name(p))
                .unwrap_or_else(|| "Gathering".to_string());
            let mut hl = Vec::new();
            if let Some(lv) = y.required_level {
                hl.push(format!("{prof} level {lv}"));
            }
            if let (Some(lo), Some(hi)) = (y.qty_min, y.qty_max) {
                hl.push(format!("{lo}–{hi} per harvest"));
            }
            if let Some(c) = y.chance_pct {
                hl.push(format!("{c:.0} % spawn chance"));
            }
            for h in hl {
                if seen.insert(h.clone()) {
                    rec.highlights.push(h);
                }
            }
        }
        let links: Vec<EntryRow> = yields
            .iter()
            .enumerate()
            .map(|(k, y)| {
                let sub = match (y.qty_min, y.qty_max) {
                    (Some(lo), Some(hi)) => Some(format!("{lo}–{hi} per harvest")),
                    _ => None,
                };
                let _ = k;
                row(
                    item.name.clone(),
                    ctx.item_path(&item_id),
                    sub,
                    item.rarity.as_deref().map(clean_rarity),
                )
            })
            .collect();
        rec.essentials.push(EssentialBlock {
            heading: "Yields".to_string(),
            links,
            ..Default::default()
        });
        out.push(rec);
    }
    out
}

fn build_loot(ctx: &Ctx, loot: &MineLoot) -> Vec<Record> {
    let mut used: HashSet<String> = HashSet::new();
    loot.tables
        .iter()
        .map(|t| {
            let slug = unique_id(&loot_table_slug(t), &mut used);
            let mut rec = base_record("loot", slug, loot_table_title(t));
            rec.kind = Some("Loot table".to_string());
            rec.category = Some("/loot".to_string());
            rec.highlights = vec![format!("{} possible items", t.entries.len())];
            rec.facts
                .insert("Entries".to_string(), json!(t.entries.len()));
            if let Some(ws) = t.weight_sum {
                rec.facts.insert("Weight sum".to_string(), json!(ws));
            }
            let sum = t.weight_sum.unwrap_or(0.0);
            let mut rows: Vec<EntryRow> = t
                .entries
                .iter()
                .filter_map(|e| {
                    let item_id = e.item_id.as_deref()?;
                    let mut r = row(
                        ctx.item_name(item_id),
                        ctx.item_path(item_id),
                        None,
                        ctx.item_rarity(item_id),
                    );
                    let w = e.weight.unwrap_or(0.0);
                    if sum > 0.0 && w > 0.0 {
                        r.odds = Some(crate::db::Odds {
                            guaranteed: false,
                            pct: Some(w / sum * 100.0),
                            one_in: Some(sum / w),
                            per: Some("draws".to_string()),
                        });
                    }
                    r.price = price_of(ctx, item_id);
                    Some(r)
                })
                .collect();
            rows.sort_by(|a, b| {
                let pa = a.odds.as_ref().and_then(|o| o.pct).unwrap_or(0.0);
                let pb = b.odds.as_ref().and_then(|o| o.pct).unwrap_or(0.0);
                pb.partial_cmp(&pa).unwrap_or(std::cmp::Ordering::Equal)
            });
            if !rows.is_empty() {
                rec.tabs.insert(
                    "Contents".to_string(),
                    BTreeMap::from([("Contents".to_string(), rows)]),
                );
            }
            rec
        })
        .collect()
}

fn build_containers(containers: &MineContainers) -> Vec<Record> {
    let mut used: HashSet<String> = HashSet::new();
    containers
        .classes
        .iter()
        .map(|(class, def)| {
            let interact = def
                .properties
                .get("InteractionText")
                .and_then(Value::as_str)
                .unwrap_or("");
            let mut title_src = interact
                .strip_prefix("Examine the ")
                .or_else(|| interact.strip_prefix("Examine "))
                .or_else(|| interact.strip_prefix("Interact with the "))
                .unwrap_or(interact)
                .trim_end_matches('.')
                .to_string();
            if title_src.is_empty() {
                title_src = humanize_asset(class);
            }
            let id = unique_id(&slugify(&title_src), &mut used);
            let mut rec = base_record("containers", id, title_src);
            rec.kind = Some(humanize_asset(class));
            rec.facts.insert("Class".to_string(), json!(class));
            if !interact.is_empty() {
                rec.facts
                    .insert("Interaction".to_string(), json!(interact));
            }
            rec
        })
        .collect()
}

fn build_skins(ctx: &Ctx, skin_metas: &[SkinMeta]) -> Vec<Record> {
    ctx.skins
        .iter()
        .enumerate()
        .map(|(si, s)| {
            let bd = skin_base_data(s);
            let title = bd
                .get("ItemName")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| humanize_asset(&s.id));
            let mut rec = base_record("skins", slugify(&s.id), title);
            rec.kind = Some(
                s.category
                    .rsplit('/')
                    .next()
                    .unwrap_or(&s.category)
                    .to_string(),
            );
            rec.category = Some(s.category.clone());
            rec.lore = bd.get("Lore").and_then(Value::as_str).map(str::to_string);
            rec.rarity = bd
                .get("Rarity")
                .and_then(Value::as_str)
                .map(clean_rarity);
            rec.image = bd
                .get("Icon")
                .and_then(Value::as_str)
                .map(|t| ctx.image_for_texture(t));
            let rows: Vec<EntryRow> = skin_metas[si]
                .craft
                .iter()
                .map(|m| qty_row(ctx, &m.item_id, m.qty.unwrap_or(1)))
                .collect();
            if !rows.is_empty() {
                rec.tabs.insert(
                    "Materials".to_string(),
                    BTreeMap::from([("Materials".to_string(), rows)]),
                );
            }
            rec
        })
        .collect()
}

fn build_mastery(ctx: &Ctx, mastery: &MineMastery) -> Vec<Record> {
    // Node id → "Tree tier N" labels.
    let mut tier_of: HashMap<String, Vec<String>> = HashMap::new();
    for tree in &mastery.trees {
        for tier in &tree.tiers {
            let ti = tier.get("TierIndex").and_then(Value::as_i64).unwrap_or(0);
            if let Some(nodes) = tier.get("Nodes").and_then(Value::as_array) {
                for n in nodes {
                    if let Some(id) = n.as_str() {
                        tier_of
                            .entry(id.to_string())
                            .or_default()
                            .push(format!("{} tier {}", tree.name, ti + 1));
                    }
                }
            }
        }
    }
    let mut used: HashSet<String> = HashSet::new();
    mastery
        .nodes
        .iter()
        .map(|n| {
            let id = unique_id(&slugify(&n.id), &mut used);
            let mut rec = base_record("mastery", id, n.name.clone());
            rec.kind = Some("Mastery ability".to_string());
            rec.lore = n.description_format.clone();
            rec.image = n.icon.as_deref().map(|t| ctx.image_for_texture(t));
            if let Some(b) = &n.branch {
                rec.facts.insert("Branch".to_string(), json!(b));
            }
            if let Some(labels) = tier_of.get(&n.id) {
                rec.facts
                    .insert("Tree".to_string(), json!(labels.join(", ")));
            }
            rec
        })
        .collect()
}
