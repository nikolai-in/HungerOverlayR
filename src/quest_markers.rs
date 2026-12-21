// Quest markers, container spots, and item spots from data/maps/raw and data/db.json.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::Path,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    db::RawDatabase,
    journal::{similarity, OcrLine},
};

const HOW: [&str; 4] = ["objective", "container", "gather", "placed"];

pub const PALETTE: [[f32; 4]; 10] = [
    [0.914, 0.455, 0.369, 1.0], // #e9745e
    [0.369, 0.773, 0.914, 1.0], // #5ec5e9
    [0.494, 0.851, 0.341, 1.0], // #7ed957
    [0.780, 0.490, 1.000, 1.0], // #c77dff
    [1.000, 0.624, 0.263, 1.0], // #ff9f43
    [0.306, 0.800, 0.639, 1.0], // #4ecca3
    [0.957, 0.773, 0.259, 1.0], // #f4c542
    [0.941, 0.384, 0.573, 1.0], // #f06292
    [0.631, 0.533, 0.498, 1.0], // #a1887f
    [0.149, 0.776, 0.855, 1.0], // #26c6da
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MapInfo {
    pub key: String,
    pub id: i64,
    pub slug: String,
    pub name: String,
    pub w: f64,
    pub h: f64,
    pub image: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MapQuestObjective {
    pub okey: Option<String>,
    pub label: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub count: Option<i32>,
    #[serde(default)]
    pub optional: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MapQuestInfo {
    pub id: String,
    pub title: String,
    pub giver: Option<String>,
    pub kind: Option<String>,
    pub maps: Vec<String>,
    pub objectives: Vec<MapQuestObjective>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct QuestSpot {
    pub okey: Option<String>,
    pub x: f64,
    pub y: f64,
    pub how: String,
    pub chance: Option<f64>,
    pub source: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointXY {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ContainerEntry {
    pub label: String,
    pub img: Option<String>,
    pub spots: BTreeMap<String, Vec<PointXY>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemFixedSpot {
    pub x: i32,
    pub y: i32,
    pub how: String,
    pub chance: Option<f64>,
    pub source: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemDrop {
    pub ns: String,
    pub chance: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemSpotEntry {
    pub label: String,
    pub img: Option<String>,
    pub spots: BTreeMap<String, Vec<ItemFixedSpot>>,
    pub drops: Vec<ItemDrop>,
}

/// Optional sidecar (data/gathering-nodes.json, built from the game's
/// DT_ResourceNodeAssets by examples/build_icon_index.rs): per-item
/// gathering-node requirements. Absent for upstream-downloaded data.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GatheringNodeInfo {
    #[serde(default)]
    pub profession: String,
    #[serde(default)]
    pub required_level: Option<i64>,
    #[serde(default)]
    pub chance_pct: Option<f64>,
    #[serde(default)]
    pub qty_min: Option<i64>,
    #[serde(default)]
    pub qty_max: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuestMarkersData {
    pub build: Option<String>,
    pub maps: Vec<MapInfo>,
    pub quests: BTreeMap<String, MapQuestInfo>,
    pub markers: BTreeMap<String, BTreeMap<String, Vec<QuestSpot>>>,
    pub containers: BTreeMap<String, ContainerEntry>,
    pub items: BTreeMap<String, ItemSpotEntry>,
    /// Item slug -> gathering-node requirements (sidecar; may be empty).
    pub gathering_nodes: BTreeMap<String, Vec<GatheringNodeInfo>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RawQuestsFile {
    pub pack_version: Option<String>,
    #[serde(default)]
    pub maps: Vec<RawMapDef>,
    #[serde(default)]
    pub quests: BTreeMap<String, RawQuestDef>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RawMapDef {
    pub key: String,
    pub id: i64,
    pub slug: String,
    pub name: String,
    pub w: f64,
    pub h: f64,
    pub image: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RawQuestDef {
    pub slug: String,
    pub title: String,
    pub giver: Option<String>,
    pub kind: Option<String>,
    #[serde(default)]
    pub maps: Vec<String>,
    #[serde(default)]
    pub objectives: Vec<MapQuestObjective>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RawGeoFile {
    #[serde(default)]
    pub obj: BTreeMap<String, Vec<Vec<Value>>>,
    #[serde(default)]
    pub pl: BTreeMap<String, Vec<Vec<Value>>>,
    #[serde(default)]
    pub s: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RawStrFile {
    #[serde(default)]
    pub s: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RawContainerDef {
    pub label: String,
    pub ns: Option<String>,
    pub img: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RawLooseItem {
    pub slug: Option<String>,
    pub prob: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RawPoint {
    pub x: f64,
    pub y: f64,
    pub point_type: Option<String>,
    pub container_type: Option<String>,
    pub item_slug: Option<String>,
    pub loot_table: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RawPointsFile {
    #[serde(default)]
    pub containers: BTreeMap<String, RawContainerDef>,
    #[serde(rename = "loosePool", default)]
    pub loose_pool: BTreeMap<String, Vec<RawLooseItem>>,
    #[serde(default)]
    pub points: Vec<RawPoint>,
}

#[derive(Clone, Debug, Default)]
pub struct RawQuestMarkerFiles {
    pub quests: RawQuestsFile,
    pub geo: BTreeMap<String, RawGeoFile>,
    pub str_files: BTreeMap<String, RawStrFile>,
    pub points: BTreeMap<i64, RawPointsFile>,
    pub db: Option<RawDatabase>,
}

fn clean_image(img: Option<&str>) -> Option<String> {
    img.map(|s| s.split('?').next().unwrap_or(s).to_string())
}

pub fn load_quest_markers(raw_dir: &Path, db_file: &Path) -> Option<QuestMarkersData> {
    let exp_dir = raw_dir.join("expedition");
    let quests_str = fs::read_to_string(exp_dir.join("quests.en.json")).ok()?;
    let quests: RawQuestsFile = serde_json::from_str(&quests_str).ok()?;
    if quests.maps.is_empty() {
        return None;
    }
    let mut geo = BTreeMap::new();
    let mut str_files = BTreeMap::new();
    let mut points = BTreeMap::new();
    for m in &quests.maps {
        if let Ok(s) = fs::read_to_string(exp_dir.join(format!("geo.{}.json", m.key))) {
            if let Ok(g) = serde_json::from_str::<RawGeoFile>(&s) {
                geo.insert(m.key.clone(), g);
            }
        }
        if let Ok(s) = fs::read_to_string(exp_dir.join(format!("str.{}.en.json", m.key))) {
            if let Ok(st) = serde_json::from_str::<RawStrFile>(&s) {
                str_files.insert(m.key.clone(), st);
            }
        }
        if let Ok(s) = fs::read_to_string(raw_dir.join("points").join(format!("{}.json", m.id))) {
            if let Ok(pt) = serde_json::from_str::<RawPointsFile>(&s) {
                points.insert(m.id, pt);
            }
        }
    }
    let db = fs::read_to_string(db_file)
        .ok()
        .and_then(|s| serde_json::from_str::<RawDatabase>(&s).ok());
    let mut data = build_quest_markers(&RawQuestMarkerFiles {
        quests,
        geo,
        str_files,
        points,
        db,
    });
    // Optional gathering-node sidecar next to db.json (see
    // GatheringNodeInfo); upstream data has none, which is fine.
    if let Some(dir) = db_file.parent() {
        if let Ok(s) = fs::read_to_string(dir.join("gathering-nodes.json")) {
            if let Ok(nodes) = serde_json::from_str(&s) {
                data.gathering_nodes = nodes;
            }
        }
    }
    Some(data)
}

pub fn build_quest_markers(files: &RawQuestMarkerFiles) -> QuestMarkersData {
    let q = &files.quests;
    let maps: Vec<MapInfo> = q
        .maps
        .iter()
        .map(|m| MapInfo {
            key: m.key.clone(),
            id: m.id,
            slug: m.slug.clone(),
            name: m.name.clone(),
            w: m.w,
            h: m.h,
            image: clean_image(m.image.as_deref()),
        })
        .collect();
    let mut quests = BTreeMap::new();
    let mut slug_by_id = HashMap::new();
    for (id, x) in &q.quests {
        slug_by_id.insert(id.clone(), x.slug.clone());
        let quest_maps = x
            .maps
            .iter()
            .filter_map(|k| maps.iter().find(|m| &m.key == k).map(|m| m.slug.clone()))
            .collect();
        quests.insert(
            x.slug.clone(),
            MapQuestInfo {
                id: id.clone(),
                title: x.title.clone(),
                giver: x.giver.clone(),
                kind: x.kind.clone(),
                maps: quest_maps,
                objectives: x.objectives.clone(),
            },
        );
    }

    let mut markers: BTreeMap<String, BTreeMap<String, Vec<QuestSpot>>> = BTreeMap::new();
    for m in &maps {
        let Some(geo) = files.geo.get(&m.key) else {
            continue;
        };
        let names: &[String] = files
            .str_files
            .get(&m.key)
            .map(|st| st.s.as_slice())
            .filter(|s| !s.is_empty())
            .unwrap_or(&geo.s);
        let by_quest = markers.entry(m.slug.clone()).or_default();
        let mut seen = HashSet::new();

        for (okey, spots) in &geo.obj {
            let quest_slug = okey.split('|').next().unwrap_or("").to_string();
            for t in spots {
                let x = t.first().and_then(Value::as_f64).unwrap_or(0.0);
                let y = t.get(1).and_then(Value::as_f64).unwrap_or(0.0);
                let how_idx = t.get(2).and_then(Value::as_u64).unwrap_or(0) as usize;
                let how = HOW.get(how_idx).copied().unwrap_or("objective").to_string();
                let chance = t
                    .get(3)
                    .and_then(Value::as_f64)
                    .filter(|_| how_idx != 0)
                    .map(|c| c / 1000.0);
                let source = t
                    .get(4)
                    .and_then(Value::as_u64)
                    .and_then(|idx| names.get(idx as usize).cloned());
                let key = format!("{quest_slug}|{okey}|{x}|{y}");
                if seen.insert(key) {
                    by_quest
                        .entry(quest_slug.clone())
                        .or_default()
                        .push(QuestSpot {
                            okey: Some(okey.clone()),
                            x,
                            y,
                            how,
                            chance,
                            source,
                        });
                }
            }
        }
        for (quest_id, spots) in &geo.pl {
            let Some(quest_slug) = slug_by_id.get(quest_id) else {
                continue;
            };
            for t in spots {
                let x = t.first().and_then(Value::as_f64).unwrap_or(0.0);
                let y = t.get(1).and_then(Value::as_f64).unwrap_or(0.0);
                let source = t
                    .get(2)
                    .and_then(Value::as_u64)
                    .and_then(|idx| names.get(idx as usize).cloned());
                let key = format!("{quest_slug}|null|{x}|{y}");
                if seen.insert(key) {
                    by_quest
                        .entry(quest_slug.clone())
                        .or_default()
                        .push(QuestSpot {
                            okey: None,
                            x,
                            y,
                            how: "place".to_string(),
                            chance: None,
                            source,
                        });
                }
            }
        }
    }

    let containers = build_container_spots(&files.points, &maps);
    let items = build_item_spots(&files.points, &maps, files.db.as_ref());
    QuestMarkersData {
        build: q.pack_version.clone(),
        maps,
        quests,
        markers,
        containers,
        items,
        gathering_nodes: BTreeMap::new(),
    }
}

pub fn build_container_spots(
    points: &BTreeMap<i64, RawPointsFile>,
    maps: &[MapInfo],
) -> BTreeMap<String, ContainerEntry> {
    let mut out: BTreeMap<String, ContainerEntry> = BTreeMap::new();
    for m in maps {
        let Some(p) = points.get(&m.id) else {
            continue;
        };
        if p.points.is_empty() || p.containers.is_empty() {
            continue;
        }
        for pt in &p.points {
            let Some(ct) = &pt.container_type else {
                continue;
            };
            let Some(c) = p.containers.get(ct) else {
                continue;
            };
            let Some(ns) = &c.ns else {
                continue;
            };
            if ns.is_empty() {
                continue;
            }
            let e = out.entry(ns.clone()).or_insert_with(|| ContainerEntry {
                label: c.label.clone(),
                img: clean_image(c.img.as_deref()),
                spots: BTreeMap::new(),
            });
            e.spots.entry(m.slug.clone()).or_default().push(PointXY {
                x: pt.x.round() as i32,
                y: pt.y.round() as i32,
            });
        }
    }
    out
}

pub fn build_item_spots(
    points: &BTreeMap<i64, RawPointsFile>,
    maps: &[MapInfo],
    db: Option<&RawDatabase>,
) -> BTreeMap<String, ItemSpotEntry> {
    let mut out: BTreeMap<String, ItemSpotEntry> = BTreeMap::new();
    if let Some(db) = db {
        for sec in ["gathering", "items"] {
            if let Some(records) = db.sections.get(sec) {
                for r in records {
                    let e = out.entry(r.id.clone()).or_insert_with(|| ItemSpotEntry {
                        label: r.id.clone(),
                        img: None,
                        spots: BTreeMap::new(),
                        drops: Vec::new(),
                    });
                    e.label = r.title.clone();
                    if let Some(im) = clean_image(r.image.as_deref()) {
                        e.img = Some(im);
                    }
                    if r.section != "items" && sec != "items" {
                        continue;
                    }
                    if let Some(obtain) = r.tabs.get("Obtain") {
                        for (k, list) in obtain {
                            if !k.contains("Containers") {
                                continue;
                            }
                            for c in list {
                                let ns = c.href.as_deref().and_then(extract_container_slug);
                                let pct = c.odds.as_ref().and_then(|o| o.pct);
                                if let (Some(ns), Some(pct)) = (ns, pct) {
                                    let chance = (pct * 100.0).round() / 10000.0;
                                    e.drops.push(ItemDrop { ns, chance });
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    for m in maps {
        let Some(p) = points.get(&m.id) else {
            continue;
        };
        for pt in &p.points {
            let mut add = |slug: Option<&str>, how: &str, chance: Option<f64>| {
                let Some(slug) = slug.filter(|s| !s.is_empty()) else {
                    return;
                };
                let e = out
                    .entry(slug.to_string())
                    .or_insert_with(|| ItemSpotEntry {
                        label: slug.to_string(),
                        img: None,
                        spots: BTreeMap::new(),
                        drops: Vec::new(),
                    });
                e.spots
                    .entry(m.slug.clone())
                    .or_default()
                    .push(ItemFixedSpot {
                        x: pt.x.round() as i32,
                        y: pt.y.round() as i32,
                        how: how.to_string(),
                        chance,
                        source: None,
                    });
            };
            match pt.point_type.as_deref() {
                Some("harvest") => add(pt.item_slug.as_deref(), "gather", None),
                Some("key") => add(pt.item_slug.as_deref(), "key", None),
                Some("loose") => {
                    let pool = pt
                        .loot_table
                        .as_deref()
                        .and_then(|lt| p.loose_pool.get(lt))
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    for it in pool {
                        add(it.slug.as_deref(), "loose", it.prob);
                    }
                    if let Some(item_slug) = pt.item_slug.as_deref() {
                        if !pool.iter().any(|it| it.slug.as_deref() == Some(item_slug)) {
                            add(Some(item_slug), "loose", None);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    out.retain(|_, e| !e.drops.is_empty() || !e.spots.is_empty());
    out
}

fn extract_container_slug(href: &str) -> Option<String> {
    let rest = href.strip_prefix("/containers/")?;
    let slug = rest.split(['/', '?', '#']).next()?;
    if slug.is_empty() {
        None
    } else {
        Some(slug.to_string())
    }
}

pub fn item_pin(slug: &str) -> String {
    format!("item:{slug}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinInfo {
    pub kind: String, // "item" | "box"
    pub label: String,
    pub img: Option<String>,
}

pub fn pin_info(data: &QuestMarkersData, pin: &str) -> Option<PinInfo> {
    if let Some(slug) = pin.strip_prefix("item:") {
        let e = data.items.get(slug)?;
        Some(PinInfo {
            kind: "item".to_string(),
            label: e.label.clone(),
            img: e.img.clone(),
        })
    } else {
        let c = data.containers.get(pin)?;
        Some(PinInfo {
            kind: "box".to_string(),
            label: c.label.clone(),
            img: c.img.clone(),
        })
    }
}

pub fn pin_spots(
    data: &QuestMarkersData,
    map_slug: &str,
    pin: &str,
    min_chance: f64,
) -> Vec<ItemFixedSpot> {
    if let Some(slug) = pin.strip_prefix("item:") {
        data.items
            .get(slug)
            .and_then(|e| e.spots.get(map_slug))
            .map(|list| {
                list.iter()
                    .filter(|s| s.chance.is_none_or(|c| c >= min_chance))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    } else {
        data.containers
            .get(pin)
            .and_then(|c| c.spots.get(map_slug))
            .map(|list| {
                list.iter()
                    .map(|s| ItemFixedSpot {
                        x: s.x,
                        y: s.y,
                        how: "box".to_string(),
                        chance: None,
                        source: None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DropSource {
    pub ns: String,
    pub label: String,
    pub img: Option<String>,
    pub chance: f64,
    pub spots: usize,
}

pub fn drop_sources(
    data: &QuestMarkersData,
    map_slug: &str,
    slug: &str,
    min_chance: f64,
) -> Vec<DropSource> {
    let Some(item) = data.items.get(slug) else {
        return Vec::new();
    };
    let mut out: Vec<DropSource> = item
        .drops
        .iter()
        .filter_map(|d| {
            if d.chance < min_chance {
                return None;
            }
            let c = data.containers.get(&d.ns)?;
            let count = c.spots.get(map_slug)?.len();
            if count == 0 {
                return None;
            }
            Some(DropSource {
                ns: d.ns.clone(),
                label: c.label.clone(),
                img: c.img.clone(),
                chance: d.chance,
                spots: count,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.chance
            .partial_cmp(&a.chance)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixedLootHere {
    pub slug: String,
    pub label: String,
    pub img: Option<String>,
    pub spots: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorthContainerBox {
    pub ns: String,
    pub label: String,
    pub img: Option<String>,
    pub items: Vec<String>,
    pub spots: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorthLooting {
    pub here: Vec<FixedLootHere>,
    pub boxes: Vec<WorthContainerBox>,
}

pub fn worth_looting(
    data: &QuestMarkersData,
    map_slug: &str,
    slugs: &[String],
    min_chance: f64,
) -> WorthLooting {
    let ok = |c: Option<f64>| c.is_none_or(|v| v >= min_chance);
    let mut here = Vec::new();
    let mut boxes: Vec<WorthContainerBox> = Vec::new();
    for slug in slugs {
        let Some(e) = data.items.get(slug) else {
            continue;
        };
        let fixed_count = e
            .spots
            .get(map_slug)
            .map(|s| s.iter().filter(|x| ok(x.chance)).count())
            .unwrap_or(0);
        if fixed_count > 0 {
            here.push(FixedLootHere {
                slug: slug.clone(),
                label: e.label.clone(),
                img: e.img.clone(),
                spots: fixed_count,
            });
        }
        for d in &e.drops {
            if !ok(Some(d.chance)) {
                continue;
            }
            let Some(c) = data.containers.get(&d.ns) else {
                continue;
            };
            let n = c.spots.get(map_slug).map(Vec::len).unwrap_or(0);
            if n == 0 {
                continue;
            }
            if let Some(existing) = boxes.iter_mut().find(|b| b.ns == d.ns) {
                if !existing.items.contains(&e.label) {
                    existing.items.push(e.label.clone());
                }
            } else {
                boxes.push(WorthContainerBox {
                    ns: d.ns.clone(),
                    label: c.label.clone(),
                    img: c.img.clone(),
                    items: vec![e.label.clone()],
                    spots: n,
                });
            }
        }
    }
    boxes.sort_by(|a, b| {
        b.items
            .len()
            .cmp(&a.items.len())
            .then_with(|| b.spots.cmp(&a.spots))
    });
    WorthLooting { here, boxes }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PinnedGroup {
    pub pin: String,
    pub kind: String,
    pub label: String,
    pub img: Option<String>,
    pub x: f64,
    pub y: f64,
    pub spots: Vec<ItemFixedSpot>,
}

pub fn pinned_for(
    data: &QuestMarkersData,
    map_slug: &str,
    pins: &[String],
    min_chance: f64,
    radius: f64,
) -> Vec<PinnedGroup> {
    let mut out = Vec::new();
    for pin in pins {
        let Some(info) = pin_info(data, pin) else {
            continue;
        };
        let mut spots = pin_spots(data, map_slug, pin, min_chance);
        if info.kind == "item" && spots.is_empty() && min_chance > 0.0 {
            // Explicitly pinned items show their spots even below the
            // drop-chance filter (the filter is for quest markers;
            // otherwise low-chance loose spots never draw at all).
            spots = pin_spots(data, map_slug, pin, 0.0);
        }
        if info.kind == "item" && spots.is_empty() {
            // Drop-only item (no fixed gather/loose/key spots anywhere on
            // this map, e.g. Arsenic): upstream shows nothing for such a
            // pin, which reads as broken. Fall back to the best container
            // drop sources on this map (top 3 by chance) so the pin still
            // marks where the item can actually be found.
            if let Some(slug) = pin.strip_prefix("item:") {
                let mut drops = drop_sources(data, map_slug, slug, min_chance);
                if drops.is_empty() {
                    drops = drop_sources(data, map_slug, slug, 0.0);
                }
                for drop in drops.into_iter().take(3) {
                    if drop.chance <= 0.0 {
                        continue;
                    }
                    if let Some(container_spots) = data
                        .containers
                        .get(&drop.ns)
                        .and_then(|c| c.spots.get(map_slug))
                    {
                        for s in container_spots {
                            spots.push(ItemFixedSpot {
                                x: s.x,
                                y: s.y,
                                how: "box".to_string(),
                                chance: Some(drop.chance),
                                source: Some(drop.label.clone()),
                            });
                        }
                    }
                }
            }
        }
        if info.kind == "box" {
            for s in spots {
                out.push(PinnedGroup {
                    pin: pin.clone(),
                    kind: info.kind.clone(),
                    label: info.label.clone(),
                    img: info.img.clone(),
                    x: s.x as f64,
                    y: s.y as f64,
                    spots: vec![s],
                });
            }
            continue;
        }
        let mut groups: Vec<PinnedGroup> = Vec::new();
        for s in spots {
            let sx = s.x as f64;
            let sy = s.y as f64;
            if let Some(g) = groups
                .iter_mut()
                .find(|c| (c.x - sx).hypot(c.y - sy) <= radius)
            {
                g.spots.push(s);
                let len = g.spots.len() as f64;
                g.x = g.spots.iter().map(|p| p.x as f64).sum::<f64>() / len;
                g.y = g.spots.iter().map(|p| p.y as f64).sum::<f64>() / len;
            } else {
                groups.push(PinnedGroup {
                    pin: pin.clone(),
                    kind: info.kind.clone(),
                    label: info.label.clone(),
                    img: info.img.clone(),
                    x: sx,
                    y: sy,
                    spots: vec![s],
                });
            }
        }
        out.extend(groups);
    }
    out
}

pub fn format_pct(c: f64) -> String {
    if c < 0.1 {
        format!("{:.1} %", c * 100.0)
    } else {
        format!("{:.0} %", c * 100.0)
    }
}

pub fn pin_lines(
    g: &PinnedGroup,
    nodes: &BTreeMap<String, Vec<GatheringNodeInfo>>,
) -> Vec<String> {
    let mut out = Vec::new();
    for s in &g.spots {
        let base = s.source.as_deref().unwrap_or(match s.how.as_str() {
            "gather" => "gathering node",
            "loose" => "loose pickup",
            "key" => "key spot",
            _ => "",
        });
        let text = match s.chance {
            Some(c) => format!("{base} ({})", format_pct(c)),
            None => base.to_string(),
        };
        if !text.is_empty() && !out.contains(&text) {
            out.push(text);
        }
    }
    // Gathering-node requirements from the sidecar (lowest-level node
    // for the item; the builder sorts by required level). Only for
    // item pins that actually have gather spots.
    if let Some(slug) = g.pin.strip_prefix("item:") {
        if g.spots.iter().any(|s| s.how == "gather") {
            if let Some(node) = nodes.get(slug).and_then(|v| v.first()) {
                let mut seg: Vec<String> = Vec::new();
                if !node.profession.is_empty() {
                    seg.push(format!("{} node", node.profession));
                }
                if let Some(l) = node.required_level.filter(|l| *l > 0) {
                    seg.push(format!("Lv {l}+"));
                }
                if let Some(c) = node.chance_pct {
                    let ctext = if c.fract() == 0.0 {
                        format!("{}", c as i64)
                    } else {
                        format!("{c:.1}")
                    };
                    seg.push(format!("{ctext}% spawn"));
                }
                let qty = match (node.qty_min, node.qty_max) {
                    (Some(a), Some(b)) if a != b => Some(format!("yields {a}–{b}")),
                    (Some(a), _) => Some(format!("yields {a}")),
                    (_, Some(b)) => Some(format!("yields {b}")),
                    (None, None) => None,
                };
                if let Some(q) = qty {
                    seg.push(q);
                }
                let line = seg.join(" · ");
                if !line.is_empty() && !out.contains(&line) {
                    out.push(line);
                }
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NumberedQuest {
    pub slug: String,
    pub n: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuestMarkerGroup {
    pub quest: String,
    pub n: usize,
    pub how: String,
    pub x: f64,
    pub y: f64,
    pub spots: Vec<QuestSpot>,
    /// Upcoming stage of a staged quest (non-Collect objective after
    /// the current story stage): drawn grayed out / translucent.
    pub dimmed: bool,
}

fn kind_is_collect(kind: Option<&str>) -> bool {
    kind.is_some_and(|k| k.eq_ignore_ascii_case("collect"))
}

/// Whether a quest has staged story steps (vs purely parallel collect
/// objectives). Heuristic from the data: multi-objective quests with
/// any non-Collect step (Discover/Inspect/Talk/Deposit/…) have a
/// sequential story chain; all-Collect quests are parallel gathering.
/// Collect objectives themselves always stay active (you can gather
/// any of them at any time); only the non-Collect chain is gated.
/// (Kinds in raw marker data are lowercase; db.json capitalises them.)
pub fn quest_is_staged(q: &MapQuestInfo) -> bool {
    q.objectives.len() > 1
        && q.objectives
            .iter()
            .any(|o| !kind_is_collect(o.kind.as_deref()))
}

/// Index of the first not-done non-Collect objective (the current
/// story stage), if any. Collect objectives never gate.
pub fn current_objective_index(q: &MapQuestInfo, obj_done: &[String]) -> Option<usize> {
    q.objectives.iter().position(|o| {
        !kind_is_collect(o.kind.as_deref())
            && !o
                .okey
                .as_ref()
                .is_some_and(|k| obj_done.iter().any(|d| d == k))
    })
}

pub fn markers_for(
    data: &QuestMarkersData,
    map_slug: &str,
    quests: &[NumberedQuest],
    min_chance: f64,
    radius: f64,
    obj_done: &[String],
) -> Vec<QuestMarkerGroup> {
    // Normalise: older local writes stored combined db keys
    // ("quest|#2 quest|BP03") as single entries.
    let done_set: std::collections::HashSet<&str> =
        obj_done.iter().flat_map(|e| e.split_whitespace()).collect();
    let mut out = Vec::new();
    for q in quests {
        let Some(by_quest) = data.markers.get(map_slug) else {
            continue;
        };
        let Some(spots) = by_quest.get(&q.slug) else {
            continue;
        };
        // Hide spots of completed objectives. NOTE: no stage gating -
        // staged quests can still branch (e.g. Testing the Waters:
        // collect+inspect per spring, any order), so hiding
        // future-stage spots on a list-order guess made live markers
        // disappear. Upcoming stages still draw, but grayed out
        // (see dimmed_okeys below).
        // Pairing: when a quest has equal numbers of collect and
        // non-collect objectives (collect+inspect pairs per location),
        // completing one side completes the pair - e.g. ticking the
        // Jacques collect hides the Jacques inspect spot too.
        let mut hidden_okeys: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let mut dimmed_okeys: std::collections::HashSet<&str> = std::collections::HashSet::new();
        if let Some(info) = data.quests.get(&q.slug) {
            let collects: Vec<&MapQuestObjective> = info
                .objectives
                .iter()
                .filter(|o| kind_is_collect(o.kind.as_deref()))
                .collect();
            let others: Vec<&MapQuestObjective> = info
                .objectives
                .iter()
                .filter(|o| !kind_is_collect(o.kind.as_deref()))
                .collect();
            for o in &info.objectives {
                if o.okey
                    .as_ref()
                    .is_some_and(|k| done_set.contains(k.as_str()))
                {
                    if let Some(ok) = o.okey.as_deref() {
                        hidden_okeys.insert(ok);
                    }
                }
            }
            if !collects.is_empty() && collects.len() == others.len() {
                for (c, o) in collects.iter().zip(&others) {
                    let c_done = c
                        .okey
                        .as_ref()
                        .is_some_and(|k| done_set.contains(k.as_str()));
                    let o_done = o
                        .okey
                        .as_ref()
                        .is_some_and(|k| done_set.contains(k.as_str()));
                    if c_done {
                        if let Some(ok) = o.okey.as_deref() {
                            hidden_okeys.insert(ok);
                        }
                    }
                    if o_done {
                        if let Some(ok) = c.okey.as_deref() {
                            hidden_okeys.insert(ok);
                        }
                    }
                }
            }
            // Upcoming stages of a staged quest draw grayed out:
            // non-Collect objectives after the current story stage
            // (first not-done non-Collect step, as in the detail view).
            // Collect objectives are always active, never dimmed.
            if quest_is_staged(info) {
                let current = info.objectives.iter().position(|o| {
                    !kind_is_collect(o.kind.as_deref())
                        && !o
                            .okey
                            .as_ref()
                            .is_some_and(|k| done_set.contains(k.as_str()))
                });
                if let Some(cur) = current {
                    for o in info.objectives.iter().skip(cur + 1) {
                        if !kind_is_collect(o.kind.as_deref()) {
                            if let Some(ok) = o.okey.as_deref() {
                                dimmed_okeys.insert(ok);
                            }
                        }
                    }
                }
            }
        }
        let mut groups: Vec<QuestMarkerGroup> = Vec::new();
        for s in spots.iter().filter(|m| {
            m.chance.is_none_or(|c| c >= min_chance)
                && !m
                    .okey
                    .as_ref()
                    .is_some_and(|ok| hidden_okeys.contains(ok.as_str()))
        }) {
            let dimmed = s
                .okey
                .as_ref()
                .is_some_and(|ok| dimmed_okeys.contains(ok.as_str()));
            if let Some(g) = groups.iter_mut().find(|c| {
                c.how == s.how && c.dimmed == dimmed && (c.x - s.x).hypot(c.y - s.y) <= radius
            }) {
                g.spots.push(s.clone());
                let len = g.spots.len() as f64;
                g.x = g.spots.iter().map(|p| p.x).sum::<f64>() / len;
                g.y = g.spots.iter().map(|p| p.y).sum::<f64>() / len;
            } else {
                groups.push(QuestMarkerGroup {
                    quest: q.slug.clone(),
                    n: q.n,
                    how: s.how.clone(),
                    x: s.x,
                    y: s.y,
                    spots: vec![s.clone()],
                    dimmed,
                });
            }
        }
        out.extend(groups);
    }
    out
}

/// Match OCR lines (from a captured in-game map screen) against known map
/// names, returning the best slug at similarity >= 0.7. This is the simple
/// counterpart to upstream's template-matching map tracker: the in-game map
/// shows its location name as text, and OCR only has to get close.
pub fn match_map_name(lines: &[OcrLine], maps: &[MapInfo]) -> Option<String> {
    let mut best: Option<(&MapInfo, f64)> = None;
    for line in lines {
        for map in maps {
            let score = similarity(&line.text, &map.name);
            if score >= 0.7 && best.is_none_or(|(_, best_score)| score > best_score) {
                best = Some((map, score));
            }
        }
    }
    best.map(|(map, _)| map.slug.clone())
}

/// Display label for a quest marker group: the objective text matching
/// the first spot's objective key, else the quest title.
pub fn quest_group_label(data: &QuestMarkersData, group: &QuestMarkerGroup) -> String {
    let quest = data.quests.get(&group.quest);
    quest
        .and_then(|q| {
            q.objectives
                .iter()
                .find(|o| o.okey.as_deref() == group.spots.first().and_then(|s| s.okey.as_deref()))
                .and_then(|o| o.label.clone())
        })
        .or_else(|| quest.map(|q| q.title.clone()))
        .unwrap_or_default()
}

/// Resolve the item (not container!) for a quest marker group.
/// Preference: (1) an item named in the objective text, (2) an item whose
/// label equals a spot's source, (3) an item dropped by the spot's source
/// container (named in the objective if several, else highest chance).
/// Returns `(slug, image)`; never a container image.
fn resolve_quest_group_item(
    data: &QuestMarkersData,
    group: &QuestMarkerGroup,
    objective_label: &str,
) -> Option<(String, String)> {
    let text = objective_label.to_lowercase();
    let named_in_text =
        |e: &ItemSpotEntry| !e.label.is_empty() && text.contains(&e.label.to_lowercase());
    // (1) Item named in the objective text (longest label wins).
    if let Some((slug, entry)) = data
        .items
        .iter()
        .filter(|(_, e)| e.img.is_some() && named_in_text(e))
        .max_by_key(|(_, e)| e.label.chars().count())
    {
        return entry.img.as_ref().map(|img| (slug.clone(), img.clone()));
    }
    // (2) Spot source naming the item directly.
    for spot in &group.spots {
        let Some(source) = &spot.source else { continue };
        if let Some((slug, entry)) = data
            .items
            .iter()
            .find(|(_, e)| e.label.eq_ignore_ascii_case(source))
        {
            if let Some(img) = &entry.img {
                return Some((slug.clone(), img.clone()));
            }
        }
    }
    // (3) Reverse drop lookup: source is a container; find items dropped by
    // it (prefer one named in the objective, else the likeliest drop).
    for spot in &group.spots {
        let Some(source) = &spot.source else { continue };
        let Some(ns) = data
            .containers
            .iter()
            .find(|(_, c)| c.label.eq_ignore_ascii_case(source))
            .map(|(ns, _)| ns.clone())
        else {
            continue;
        };
        let mut best: Option<(&String, &ItemSpotEntry, f64)> = None;
        for (slug, entry) in &data.items {
            let Some(drop) = entry.drops.iter().find(|d| d.ns == ns) else {
                continue;
            };
            let named = named_in_text(entry);
            let better = match &best {
                None => true,
                Some((_, best_entry, best_chance)) => {
                    (named && !named_in_text(best_entry))
                        || (named == named_in_text(best_entry) && drop.chance > *best_chance)
                }
            };
            if better {
                best = Some((slug, entry, drop.chance));
            }
        }
        if let Some((slug, entry, _)) = best {
            if let Some(img) = &entry.img {
                return Some((slug.clone(), img.clone()));
            }
        }
    }
    None
}

/// Item image for a quest marker group (see `resolve_quest_group_item`).
/// `None` rather than a container image when nothing resolves.
pub fn quest_group_image(
    data: &QuestMarkersData,
    group: &QuestMarkerGroup,
    objective_label: &str,
) -> Option<String> {
    resolve_quest_group_item(data, group, objective_label).map(|(_, img)| img)
}

/// Item slug a quest marker group refers to (for per-item hide lists).
pub fn quest_group_item_slug(
    data: &QuestMarkersData,
    group: &QuestMarkerGroup,
    objective_label: &str,
) -> Option<String> {
    resolve_quest_group_item(data, group, objective_label).map(|(slug, _)| slug)
}

pub fn active_quests(
    data: Option<&QuestMarkersData>,
    pinned: &[String],
    tracked: &[String],
    done: &[String],
) -> Vec<NumberedQuest> {
    let Some(data) = data else {
        return Vec::new();
    };
    let done_set: HashSet<&str> = done.iter().map(String::as_str).collect();
    let mut ordered = Vec::new();
    for slug in pinned.iter().chain(tracked.iter()) {
        if !ordered.contains(slug)
            && data.quests.contains_key(slug)
            && !done_set.contains(slug.as_str())
        {
            ordered.push(slug.clone());
        }
    }
    ordered
        .into_iter()
        .enumerate()
        .map(|(i, slug)| NumberedQuest { slug, n: i + 1 })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_files() -> RawQuestMarkerFiles {
        let quests: RawQuestsFile = serde_json::from_str(
            r#"{
                "pack_version": "b1",
                "maps": [{ "key": "Map02", "id": 2, "slug": "jacques-bridge", "name": "Jacques Bridge", "w": 4096, "h": 4096, "image": "/media/maps/jacques-bridge.webp?v=1" }],
                "quests": {
                    "Quest.Reynauld.Q02": { "slug": "bearing-arms", "title": "Bearing Arms", "giver": "reynauld", "kind": "story", "maps": ["Map02"], "objectives": [{ "okey": "bearing-arms|ID_Ammo", "label": "Find Heavy Ammunition", "type": "collect", "count": 10 }] },
                    "Quest.Piro.Q01": { "slug": "remains", "title": "Remains", "giver": "piro", "kind": "story", "maps": ["Map02"], "objectives": [] }
                }
            }"#,
        )
        .unwrap();
        let geo_m2: RawGeoFile = serde_json::from_str(
            r#"{
                "obj": {
                    "bearing-arms|ID_Ammo": [
                        [100, 100, 1, 99, 1, 1, "h", 0, null],
                        [2000, 2000, 3, 161, 2, 2, "h", 0, null],
                        [2050, 2050, 3, 161, 2, 3, "h", 0, null],
                        [2050, 2050, 3, 161, 2, 3, "h", 0, null]
                    ]
                },
                "pl": {
                    "Quest.Piro.Q01": [[500, 600, 0, null, "h"]],
                    "Quest.Unknown": [[1, 1, 0, null, "h"]]
                }
            }"#,
        )
        .unwrap();
        let str_m2: RawStrFile =
            serde_json::from_str(r#"{ "s": ["Convoy", "Munitions Crate", "Heavy Ammunition"] }"#)
                .unwrap();
        let mut geo = BTreeMap::new();
        geo.insert("Map02".to_string(), geo_m2);
        let mut str_files = BTreeMap::new();
        str_files.insert("Map02".to_string(), str_m2);
        RawQuestMarkerFiles {
            quests,
            geo,
            str_files,
            points: BTreeMap::new(),
            db: None,
        }
    }

    #[test]
    fn builds_maps_quests_and_markers_and_merges_nearby_spots() {
        let d = build_quest_markers(&sample_files());
        assert_eq!(d.build.as_deref(), Some("b1"));
        assert_eq!(
            d.maps[0].image.as_deref(),
            Some("/media/maps/jacques-bridge.webp")
        );
        assert_eq!(d.quests["bearing-arms"].maps, vec!["jacques-bridge"]);
        let ba = &d.markers["jacques-bridge"]["bearing-arms"];
        assert_eq!(ba.len(), 3);
        assert_eq!(
            ba[0],
            QuestSpot {
                okey: Some("bearing-arms|ID_Ammo".to_string()),
                x: 100.0,
                y: 100.0,
                how: "container".to_string(),
                chance: Some(0.099),
                source: Some("Munitions Crate".to_string()),
            }
        );

        let m = markers_for(
            &d,
            "jacques-bridge",
            &[
                NumberedQuest {
                    slug: "bearing-arms".to_string(),
                    n: 3,
                },
                NumberedQuest {
                    slug: "remains".to_string(),
                    n: 1,
                },
            ],
            0.1,
            120.0,
            &[],
        );
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].spots.len(), 2);
        assert_eq!(m[0].x, 2025.0);
        assert_eq!(m[0].n, 3);
        assert_eq!(m[1].how, "place");
    }

    #[test]
    fn staged_quest_helpers_identify_current_step_markers_ungated() {
        // Discover (stage 1) -> Inspect (stage 2): only the current
        // stage's spots draw; all-Collect quests stay parallel.
        let mut quests = BTreeMap::new();
        quests.insert(
            "messenger".to_string(),
            MapQuestInfo {
                id: "messenger".to_string(),
                title: "Messenger".to_string(),
                objectives: vec![
                    MapQuestObjective {
                        okey: Some("messenger|discover-a".to_string()),
                        kind: Some("discover".to_string()),
                        ..Default::default()
                    },
                    MapQuestObjective {
                        okey: Some("messenger|inspect-b".to_string()),
                        kind: Some("inspect".to_string()),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );
        quests.insert(
            "gatherer".to_string(),
            MapQuestInfo {
                id: "gatherer".to_string(),
                title: "Gatherer".to_string(),
                objectives: vec![
                    MapQuestObjective {
                        okey: Some("gatherer|rag".to_string()),
                        kind: Some("collect".to_string()),
                        ..Default::default()
                    },
                    MapQuestObjective {
                        okey: Some("gatherer|balm".to_string()),
                        kind: Some("collect".to_string()),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );
        let spot = |okey: &str, x: f64| QuestSpot {
            okey: Some(okey.to_string()),
            x,
            y: 0.0,
            how: "place".to_string(),
            chance: None,
            source: None,
        };
        quests.insert(
            "mixed".to_string(),
            MapQuestInfo {
                id: "mixed".to_string(),
                title: "Mixed".to_string(),
                objectives: vec![
                    MapQuestObjective {
                        okey: Some("mixed|discover".to_string()),
                        kind: Some("discover".to_string()),
                        ..Default::default()
                    },
                    MapQuestObjective {
                        okey: Some("mixed|spring".to_string()),
                        kind: Some("collect".to_string()),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );
        let mut markers = BTreeMap::new();
        markers.insert(
            "messenger".to_string(),
            vec![
                spot("messenger|discover-a", 0.0),
                spot("messenger|inspect-b", 1000.0),
            ],
        );
        markers.insert(
            "gatherer".to_string(),
            vec![spot("gatherer|rag", 0.0), spot("gatherer|balm", 1000.0)],
        );
        markers.insert(
            "mixed".to_string(),
            vec![spot("mixed|discover", 2000.0), spot("mixed|spring", 3000.0)],
        );
        let data = QuestMarkersData {
            quests,
            markers: BTreeMap::from([("map1".to_string(), markers)]),
            ..Default::default()
        };
        let numbered = vec![
            NumberedQuest {
                slug: "messenger".to_string(),
                n: 1,
            },
            NumberedQuest {
                slug: "gatherer".to_string(),
                n: 2,
            },
            NumberedQuest {
                slug: "mixed".to_string(),
                n: 3,
            },
        ];
        assert!(quest_is_staged(&data.quests["messenger"]));
        assert!(!quest_is_staged(&data.quests["gatherer"]));
        assert!(quest_is_staged(&data.quests["mixed"]));

        // Markers are NOT stage-gated (branches like Testing-the-Waters'
        // per-spring collect+inspect pairs can be done in any order),
        // but spots of DONE objectives hide. Upcoming stages of staged
        // quests draw dimmed; collect objectives never dim.
        let m = markers_for(&data, "map1", &numbered, 0.0, 60.0, &[]);
        let dimmed_for = |groups: &[QuestMarkerGroup], okey: &str| {
            groups
                .iter()
                .find(|g| g.spots[0].okey.as_deref() == Some(okey))
                .map(|g| g.dimmed)
        };
        assert_eq!(dimmed_for(&m, "messenger|discover-a"), Some(false));
        assert_eq!(dimmed_for(&m, "messenger|inspect-b"), Some(true));
        assert_eq!(dimmed_for(&m, "gatherer|balm"), Some(false));
        assert_eq!(dimmed_for(&m, "mixed|spring"), Some(false));
        assert_eq!(m.len(), 6);
        for okey in [
            "messenger|discover-a",
            "messenger|inspect-b",
            "mixed|spring",
        ] {
            assert!(
                m.iter().any(|g| g.spots[0].okey.as_deref() == Some(okey)),
                "missing spots for {okey}"
            );
        }
        // Done objective hides only its own spots (no stage gating).
        let m = markers_for(
            &data,
            "map1",
            &numbered,
            0.0,
            60.0,
            &["messenger|discover-a".to_string()],
        );
        assert_eq!(m.len(), 5);
        assert!(!m
            .iter()
            .any(|g| g.spots[0].okey.as_deref() == Some("messenger|discover-a")));
        assert!(m
            .iter()
            .any(|g| g.spots[0].okey.as_deref() == Some("messenger|inspect-b")));
        // With stage 1 done, the inspect spot is the current stage.
        assert_eq!(dimmed_for(&m, "messenger|inspect-b"), Some(false));
        // Collect+inspect pairing (equal counts): completing the mixed
        // collect hides its paired discover spot too (and vice versa).
        let m = markers_for(
            &data,
            "map1",
            &numbered,
            0.0,
            60.0,
            &["mixed|spring".to_string()],
        );
        assert_eq!(m.len(), 4);
        assert!(!m.iter().any(|g| g.quest == "mixed"));
        // Legacy combined db keys ("q|#2 q|BP03") normalise per token.
        let m = markers_for(
            &data,
            "map1",
            &numbered,
            0.0,
            60.0,
            &["mixed|spring mixed|discover".to_string()],
        );
        assert!(!m.iter().any(|g| g.quest == "mixed"));
        // Stage helpers still identify the current story step for display.
        assert_eq!(
            current_objective_index(&data.quests["messenger"], &[]),
            Some(0)
        );
        assert_eq!(
            current_objective_index(
                &data.quests["messenger"],
                &["messenger|discover-a".to_string()]
            ),
            Some(1)
        );
        assert_eq!(
            current_objective_index(
                &data.quests["messenger"],
                &[
                    "messenger|discover-a".to_string(),
                    "messenger|inspect-b".to_string()
                ]
            ),
            None
        );
    }

    #[test]
    fn item_spots_drop_sources_and_worth_looting() {
        let maps = vec![MapInfo {
            key: "Map02".to_string(),
            id: 2,
            slug: "jacques-bridge".to_string(),
            name: "Jacques Bridge".to_string(),
            w: 4096.0,
            h: 4096.0,
            image: None,
        }];
        let pt_file: RawPointsFile = serde_json::from_str(
            r#"{
                "containers": { "Blacksmith Chest": { "label": "Tooling Bin", "ns": "tooling-bin", "img": "/media/containers/tooling-bin.webp" } },
                "loosePool": { "LIT_Loose_Ammo": [{ "slug": "copper-coin", "prob": 0.8 }, { "slug": "heavy-ammunition", "prob": 0.05 }] },
                "points": [
                    { "x": 100, "y": 100, "point_type": "harvest", "item_slug": "copper-twine" },
                    { "x": 120, "y": 100, "point_type": "harvest", "item_slug": "copper-twine" },
                    { "x": 500, "y": 500, "point_type": "loose", "loot_table": "LIT_Loose_Ammo" },
                    { "x": 600, "y": 600, "point_type": "loose", "loot_table": "LIT_Nope", "item_slug": "bavarian-standard" },
                    { "x": 700, "y": 700, "point_type": "key", "item_slug": "bloodrooms-key" },
                    { "x": 110, "y": 110, "point_type": "container", "container_type": "Blacksmith Chest" },
                    { "x": 900, "y": 900, "point_type": "container", "container_type": "Blacksmith Chest" }
                ]
            }"#,
        )
        .unwrap();
        let mut points = BTreeMap::new();
        points.insert(2, pt_file);
        let db: RawDatabase = serde_json::from_str(
            r#"{
                "sections": {
                    "items": [
                        { "section": "items", "id": "saltpetre", "title": "Saltpetre", "image": "/media/items/S.png?v=1", "tabs": { "Obtain": { "By chance · Containers": [{ "name": "Tooling Bin", "href": "/containers/tooling-bin", "odds": { "pct": 18.71 } }, { "name": "Rare", "href": "/containers/rare", "odds": { "pct": 2.0 } }] } } },
                        { "section": "items", "id": "copper-twine", "title": "Copper Twine", "image": "/media/items/C.png", "tabs": {} },
                        { "section": "items", "id": "nowhere", "title": "Nowhere", "tabs": {} }
                    ],
                    "gathering": [{ "section": "gathering", "id": "copper-twine", "title": "Copper Twine", "image": "/media/items/C.png" }]
                }
            }"#,
        )
        .unwrap();

        let containers = build_container_spots(&points, &maps);
        let items = build_item_spots(&points, &maps, Some(&db));
        assert!(!items.contains_key("nowhere"));
        let data = QuestMarkersData {
            build: None,
            maps,
            quests: BTreeMap::new(),
            markers: BTreeMap::new(),
            containers,
            items,
            gathering_nodes: BTreeMap::new(),
        };
        assert!(pin_spots(&data, "jacques-bridge", "item:saltpetre", 0.1).is_empty());
        let drops = drop_sources(&data, "jacques-bridge", "saltpetre", 0.1);
        assert_eq!(drops.len(), 1);
        assert_eq!(drops[0].ns, "tooling-bin");
        assert_eq!(drops[0].spots, 2);

        let twine = pinned_for(
            &data,
            "jacques-bridge",
            &["item:copper-twine".to_string()],
            0.1,
            60.0,
        );
        assert_eq!(twine.len(), 1);
        assert_eq!(twine[0].spots.len(), 2);
        assert_eq!(twine[0].x, 110.0);
        assert_eq!(pin_lines(&twine[0], &BTreeMap::new()), vec!["gathering node"]);
        // Gathering sidecar appends the lowest-level node's requirements.
        let mut nodes = BTreeMap::new();
        nodes.insert(
            "copper-twine".to_string(),
            vec![GatheringNodeInfo {
                profession: "Conservator".to_string(),
                required_level: Some(76),
                chance_pct: Some(70.0),
                qty_min: Some(1),
                qty_max: Some(7),
            }],
        );
        assert_eq!(
            pin_lines(&twine[0], &nodes),
            vec![
                "gathering node",
                "Conservator node · Lv 76+ · 70% spawn · yields 1–7"
            ]
        );

        let loot = worth_looting(
            &data,
            "jacques-bridge",
            &[
                "saltpetre".to_string(),
                "copper-twine".to_string(),
                "heavy-ammunition".to_string(),
                "nowhere".to_string(),
            ],
            0.1,
        );
        assert_eq!(loot.here.len(), 1);
        assert_eq!(loot.here[0].slug, "copper-twine");
        assert_eq!(loot.boxes.len(), 1);
        assert_eq!(loot.boxes[0].ns, "tooling-bin");
    }

    #[test]
    fn match_map_name_picks_best_ocr_match() {
        let maps = vec![
            MapInfo {
                slug: "sarlat-farm".to_string(),
                name: "Sarlat Farm".to_string(),
                ..Default::default()
            },
            MapInfo {
                slug: "jacques-bridge".to_string(),
                name: "Jacques Bridge".to_string(),
                ..Default::default()
            },
        ];
        let lines = |texts: &[&str]| {
            texts
                .iter()
                .map(|t| OcrLine {
                    text: (*t).to_string(),
                    x: 0,
                    y: 0,
                    w: 0,
                    h: 0,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            match_map_name(&lines(&["Sarlat Farm"]), &maps).as_deref(),
            Some("sarlat-farm")
        );
        // OCR noise still matches the right map.
        assert_eq!(
            match_map_name(
                &lines(&["INVENTORY", "Sariet Farm", "Jacques Bridge"]),
                &maps
            )
            .as_deref(),
            Some("jacques-bridge")
        );
        assert_eq!(match_map_name(&lines(&["ITEM STASH"]), &maps), None);
        assert_eq!(match_map_name(&[], &maps), None);
        assert_eq!(match_map_name(&lines(&["Sarlat Farm"]), &[]), None);
    }

    #[test]
    fn active_quests_orders_pinned_then_tracked_without_duplicates_or_done() {
        let mut quests = BTreeMap::new();
        for k in ["a", "b", "c", "d"] {
            quests.insert(k.to_string(), MapQuestInfo::default());
        }
        let data = QuestMarkersData {
            quests,
            ..Default::default()
        };
        let res = active_quests(
            Some(&data),
            &["c".to_string(), "a".to_string()],
            &[
                "a".to_string(),
                "b".to_string(),
                "zz".to_string(),
                "d".to_string(),
            ],
            &["d".to_string()],
        );
        assert_eq!(
            res,
            vec![
                NumberedQuest {
                    slug: "c".to_string(),
                    n: 1
                },
                NumberedQuest {
                    slug: "a".to_string(),
                    n: 2
                },
                NumberedQuest {
                    slug: "b".to_string(),
                    n: 3
                },
            ]
        );
    }

    #[test]
    fn quest_group_image_prefers_item_named_in_objective_over_container() {
        let mut containers = BTreeMap::new();
        containers.insert(
            "tooling-bin".to_string(),
            ContainerEntry {
                label: "Tooling Bin".to_string(),
                img: Some("/media/containers/tooling-bin.webp".to_string()),
                ..Default::default()
            },
        );
        let mut items = BTreeMap::new();
        items.insert(
            "saltpetre".to_string(),
            ItemSpotEntry {
                label: "Saltpetre".to_string(),
                img: Some("/media/items/saltpetre.webp".to_string()),
                drops: vec![ItemDrop {
                    ns: "tooling-bin".to_string(),
                    chance: 0.05,
                }],
                ..Default::default()
            },
        );
        items.insert(
            "copper-twine".to_string(),
            ItemSpotEntry {
                label: "Copper Twine".to_string(),
                img: Some("/media/items/copper-twine.webp".to_string()),
                drops: vec![ItemDrop {
                    ns: "tooling-bin".to_string(),
                    chance: 0.9,
                }],
                ..Default::default()
            },
        );
        let data = QuestMarkersData {
            containers,
            items,
            ..Default::default()
        };
        let group = QuestMarkerGroup {
            quest: "q".to_string(),
            n: 1,
            how: String::new(),
            x: 0.0,
            y: 0.0,
            spots: vec![QuestSpot {
                source: Some("Tooling Bin".to_string()),
                ..Default::default()
            }],
            dimmed: false,
        };
        // Named in the objective text wins over the likelier drop; the
        // container image is never returned.
        assert_eq!(
            quest_group_image(&data, &group, "Find 3 Saltpetre").as_deref(),
            Some("/media/items/saltpetre.webp")
        );
        // Unnamed: the likeliest drop from the source container.
        assert_eq!(
            quest_group_image(&data, &group, "Search the area").as_deref(),
            Some("/media/items/copper-twine.webp")
        );
        // Unknown source: no image rather than a wrong one.
        let stray = QuestMarkerGroup {
            spots: vec![QuestSpot {
                source: Some("Nowhere".to_string()),
                ..Default::default()
            }],
            ..group.clone()
        };
        assert_eq!(quest_group_image(&data, &stray, "Search the area"), None);
        // Slug resolution (for per-item hide lists) follows the same rules.
        assert_eq!(
            quest_group_item_slug(&data, &group, "Find 3 Saltpetre").as_deref(),
            Some("saltpetre")
        );
        assert_eq!(
            quest_group_item_slug(&data, &group, "Search the area").as_deref(),
            Some("copper-twine")
        );
        assert_eq!(
            quest_group_item_slug(&data, &stray, "Search the area"),
            None
        );
    }

    #[test]
    fn pinned_for_shows_low_chance_spots_for_explicitly_pinned_items() {
        // An item whose only fixed spots are loose-pool shares below the
        // 10% filter: pinning it explicitly must still draw something.
        let mut items = BTreeMap::new();
        items.insert(
            "rare-herb".to_string(),
            ItemSpotEntry {
                label: "Rare Herb".to_string(),
                img: Some("/media/items/rare-herb.webp".to_string()),
                spots: BTreeMap::from([(
                    "sarlat-farm".to_string(),
                    vec![ItemFixedSpot {
                        x: 10,
                        y: 20,
                        how: "loose".to_string(),
                        chance: Some(0.01),
                        source: None,
                    }],
                )]),
                ..Default::default()
            },
        );
        let data = QuestMarkersData {
            items,
            ..Default::default()
        };
        assert!(
            pin_spots(&data, "sarlat-farm", "item:rare-herb", 0.1).is_empty(),
            "raw filtering drops the 1% spot (the reported bug)"
        );
        let groups = pinned_for(
            &data,
            "sarlat-farm",
            &["item:rare-herb".to_string()],
            0.1,
            60.0,
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].label, "Rare Herb");
    }

    #[test]
    fn pinned_for_falls_back_to_drop_containers_for_spotless_items() {
        // Arsenic-like item: no fixed spots, only a container drop. The pin
        // must still mark that container's spots on maps where it occurs.
        let mut containers = BTreeMap::new();
        containers.insert(
            "physician-s-cabinet".to_string(),
            ContainerEntry {
                label: "Physician's Cabinet".to_string(),
                spots: BTreeMap::from([(
                    "sarlat-farm".to_string(),
                    vec![PointXY { x: 10, y: 20 }, PointXY { x: 500, y: 500 }],
                )]),
                ..Default::default()
            },
        );
        let mut items = BTreeMap::new();
        items.insert(
            "arsenic".to_string(),
            ItemSpotEntry {
                label: "Arsenic".to_string(),
                img: Some("/media/items/arsenic.webp".to_string()),
                drops: vec![ItemDrop {
                    ns: "physician-s-cabinet".to_string(),
                    chance: 0.1051,
                }],
                ..Default::default()
            },
        );
        let data = QuestMarkersData {
            containers,
            items,
            ..Default::default()
        };
        let groups = pinned_for(
            &data,
            "sarlat-farm",
            &["item:arsenic".to_string()],
            0.1,
            60.0,
        );
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].label, "Arsenic");
        assert_eq!(
            groups[0].spots[0].source.as_deref(),
            Some("Physician's Cabinet")
        );
        assert_eq!(
            pin_lines(&groups[0], &BTreeMap::new()),
            vec!["Physician's Cabinet (11 %)"]
        );
        // No such containers on other maps: still nothing.
        assert!(pinned_for(
            &data,
            "jacques-bridge",
            &["item:arsenic".to_string()],
            0.1,
            60.0,
        )
        .is_empty());
        // Explicitly pinned items bypass the chance filter: even at a
        // 50% filter the 10.5% drop source still draws (otherwise
        // low-chance items would never appear when pinned).
        assert_eq!(
            pinned_for(
                &data,
                "sarlat-farm",
                &["item:arsenic".to_string()],
                0.5,
                60.0,
            )
            .len(),
            2
        );
    }
}
