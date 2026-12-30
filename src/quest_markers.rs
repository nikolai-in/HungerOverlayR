// Quest markers, container spots, and item spots from data/maps/raw
// plus the game database (legacy db.json or HungerMine split files).
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::Path,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    db::Database,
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
    /// Parent overworld slug for dungeon maps (sidecar only; the
    /// companion expedition maps have no parent).
    #[serde(default)]
    pub parent: Option<String>,
}

/// The site emits spawn chances as a list usually, but sometimes a
/// bare number (or numeric string) â€” accept all three.
fn de_flex_f64s<'de, D>(deserializer: D) -> Result<Vec<f64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = Value::deserialize(deserializer)?;
    let one = |v: &Value| match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    };
    Ok(match &v {
        Value::Array(items) => items.iter().filter_map(one).collect(),
        Value::Null => Vec::new(),
        other => one(other).into_iter().collect(),
    })
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RawPoi {
    #[serde(rename = "typeId", default)]
    type_id: String,
    #[serde(default)]
    title: String,
    #[serde(rename = "elevationCm", default)]
    elevation_cm: Option<f64>,
    #[serde(
        rename = "spawnChances",
        default,
        deserialize_with = "de_flex_f64s"
    )]
    spawn_chances: Vec<f64>,
    // lockKey is always null in snapshots and notes are auto
    // elevation text (covered by elevationCm) â€” not carried over.
    #[serde(default)]
    status: Option<String>,
    x: f64,
    y: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RawRouteStop {
    kind: String,
    #[serde(default)]
    cm: Vec<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RawRouteDef {
    #[serde(default)]
    stops: Vec<RawRouteStop>,
}

/// Sidecar dungeon routes (`data/maps/routes.json`), scraped by
/// examples/fetch_dungeon_maps.rs from the site's route guides.
type RawRoutes = BTreeMap<String, RawRouteDef>;

/// Sidecar dungeon map definition (`data/maps/dungeons.json`), written
/// by examples/fetch_dungeon_maps.rs from hunger-maps.com charts.
#[derive(Clone, Debug, Default, Deserialize)]
struct DungeonDef {
    slug: String,
    name: String,
    #[serde(default)]
    parent: Option<String>,
    w: f64,
    h: f64,
    image: Option<String>,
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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PointXY {
    pub x: i32,
    pub y: i32,
    /// Elevation (cm) for merged dungeon POIs; `None` for companion spots.
    #[serde(default)]
    pub elev_cm: Option<f64>,
    /// Site POI type id for merged dungeon spots (drives presets).
    #[serde(default)]
    pub poi_type: Option<String>,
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
    /// Elevation (cm) for merged dungeon POIs; `None` otherwise.
    #[serde(default)]
    pub elev_cm: Option<f64>,
    /// Site POI type id for merged dungeon spots (drives presets).
    #[serde(default)]
    pub poi_type: Option<String>,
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
pub struct RawQuestMarkerFiles<'a> {
    pub quests: RawQuestsFile,
    pub geo: BTreeMap<String, RawGeoFile>,
    pub str_files: BTreeMap<String, RawStrFile>,
    pub points: BTreeMap<i64, RawPointsFile>,
    pub db: Option<&'a Database>,
}

fn clean_image(img: Option<&str>) -> Option<String> {
    img.map(|s| s.split('?').next().unwrap_or(s).to_string())
}

pub fn load_quest_markers(
    raw_dir: &Path,
    data_dir: &Path,
    db: Option<&Database>,
) -> Option<QuestMarkersData> {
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
    let files = RawQuestMarkerFiles {
        quests,
        geo,
        str_files,
        points,
        db,
    };
    let mut data = build_quest_markers(&files);
    // Optional dungeon sidecar (data/maps/dungeons.json + pois/<slug>.json,
    // written by examples/fetch_dungeon_maps.rs): absent for
    // upstream-downloaded data, which is fine. POIs merge into the
    // container/item indexes below — one source of truth.
    if let Some(maps_dir) = raw_dir.parent() {
        load_dungeon_sidecars(maps_dir, &mut data, db);
    }
    // Optional gathering-node sidecar next to the game data (see
    // GatheringNodeInfo); upstream data has none, which is fine.
    if let Ok(s) = fs::read_to_string(data_dir.join("gathering-nodes.json")) {
        if let Ok(nodes) = serde_json::from_str(&s) {
            data.gathering_nodes = nodes;
        }
    }
    // HungerMine spawner-class container drops (mine DB only):
    // synthesize container spots + per-item drops that legacy tabs
    // carried, from containers.json loot joins + map points +
    // map-texture affines. Absent files are fine (legacy installs).
    if db.is_some_and(|d| d.source_is_mine) {
        load_hungermine_container_drops(data_dir, &mut data);
        load_hungermine_place_pins(data_dir, &mut data);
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
            parent: None,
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
    let items = build_item_spots(&files.points, &maps, files.db);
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

/// Append sidecar dungeon maps to marker data and merge their POIs
/// into the container/item spot indexes (keyed by dungeon slug), so
/// pins, quest markers and search see dungeon loot identically to
/// overworld loot. Tolerant by design: a missing or malformed
/// sidecar leaves the companion maps untouched.
fn load_dungeon_sidecars(
    maps_dir: &Path,
    data: &mut QuestMarkersData,
    db: Option<&Database>,
) {
    // Record-id membership for poi_target (built once, not per POI).
    let (container_ids, all_ids): (HashSet<String>, HashSet<String>) = match db {
        Some(db) => (
            db.records
                .iter()
                .filter(|r| r.section == "containers")
                .map(|r| r.id.clone())
                .collect(),
            db.records.iter().map(|r| r.id.clone()).collect(),
        ),
        None => (HashSet::new(), HashSet::new()),
    };
    let Ok(s) = fs::read_to_string(maps_dir.join("dungeons.json")) else {
        return;
    };
    let Ok(defs) = serde_json::from_str::<Vec<DungeonDef>>(&s) else {
        return;
    };
    let routes: RawRoutes = fs::read_to_string(maps_dir.join("routes.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    for d in defs {
        if d.slug.is_empty() || data.maps.iter().any(|m| m.slug == d.slug) {
            continue;
        }
        data.maps.push(MapInfo {
            key: d.slug.clone(),
            id: 0,
            slug: d.slug.clone(),
            name: d.name.clone(),
            w: d.w,
            h: d.h,
            image: clean_image(d.image.as_deref()),
            parent: d.parent.clone(),
        });
        let path = maps_dir.join("pois").join(format!("{}.json", d.slug));
        let Ok(s) = fs::read_to_string(&path) else {
            continue;
        };
        // Per-POI decode: one odd entry (new field shape) must not
        // sink the whole file.
        let Ok(root) = serde_json::from_str::<Value>(&s) else {
            continue;
        };
        let Some(items) = root.get("pois").and_then(Value::as_array) else {
            continue;
        };
        let pois: Vec<RawPoi> = items
            .iter()
            .filter_map(|v| serde_json::from_value::<RawPoi>(v.clone()).ok())
            .filter(|p| p.status.as_deref().is_none_or(|s| s == "approved"))
            .collect();
        let parent = d.parent.clone();
        merge_pois(data, &d.slug, pois, &container_ids, &all_ids);
        // Mirror underground quest geo spots onto the dungeon chart
        // (copy, not move: the parent overworld keeps its spots), via
        // the fitted transform.
        if let Some(parent) = parent {
            if let Some(sim) = fit_dungeon_transform(data, &parent, &d.slug) {
                relocate_dungeon_spots(data, &parent, &d.slug, &sim);
            }
        }
        if let Some(route) = routes.get(&d.slug) {
            add_route_doors(data, &d.slug, &d.name, route);
        }
    }
}

/// Convert route door stops (world cm) to chart spots and add them as
/// a "door" container entry, so the Doors preset can pin them like
/// any other spot. The cmâ†’chart similarity is anchored on the route
/// entrance/chest stops matched to the relocated place spot and the
/// dungeon-chest POI, and validated against the key stops.
fn add_route_doors(data: &mut QuestMarkersData, slug: &str, dungeon_name: &str, route: &RawRouteDef) {
    let stop_pt = |kind: &str| -> Option<Pt> {
        route
            .stops
            .iter()
            .find(|s| s.kind == kind && s.cm.len() >= 2)
            .map(|s| Pt {
                x: s.cm[0],
                y: s.cm[1],
            })
    };
    let (Some(entrance), Some(chest_stop)) = (stop_pt("entrance"), stop_pt("chest")) else {
        return;
    };
    let doors: Vec<&RawRouteStop> = route
        .stops
        .iter()
        .filter(|s| s.kind == "door" && s.cm.len() >= 2)
        .collect();
    if doors.is_empty() {
        return;
    }
    let place_pt = data.markers.get(slug).and_then(|by_quest| {
        by_quest
            .values()
            .flatten()
            .find(|s| s.how == "place")
            .map(|s| Pt { x: s.x, y: s.y })
    });
    let chest_pt = data.containers.values().find_map(|c| {
        c.spots
            .get(slug)
            .and_then(|v| v.iter().find(|p| p.poi_type.as_deref() == Some("dungeon-chest")))
            .map(|p| Pt {
                x: p.x as f64,
                y: p.y as f64,
            })
    });
    let mut key_pts: Vec<Pt> = Vec::new();
    let mut poi_keys: Vec<Pt> = Vec::new();
    for s in route.stops.iter().filter(|s| s.kind == "key" && s.cm.len() >= 2) {
        key_pts.push(Pt {
            x: s.cm[0],
            y: s.cm[1],
        });
    }
    for c in data.containers.values() {
        if let Some(v) = c.spots.get(slug) {
            poi_keys.extend(
                v.iter()
                    .filter(|p| p.poi_type.as_deref() == Some("loose-key"))
                    .map(|p| Pt {
                        x: p.x as f64,
                        y: p.y as f64,
                    }),
            );
        }
    }
    for e in data.items.values() {
        if let Some(v) = e.spots.get(slug) {
            poi_keys.extend(
                v.iter()
                    .filter(|p| p.poi_type.as_deref() == Some("loose-key"))
                    .map(|p| Pt {
                        x: p.x as f64,
                        y: p.y as f64,
                    }),
            );
        }
    }
    // Candidate correspondences: entrance/chest anchors when present,
    // plus every key stop × loose-key POI pairing. The route entrance
    // is inside the dungeon, so it need not match the surface place
    // spot — let the key hits arbitrate.
    let mut candidates: Vec<(Pt, Pt)> = Vec::new();
    if let Some(p) = place_pt {
        candidates.push((entrance, p));
    }
    if let Some(p) = chest_pt {
        candidates.push((chest_stop, p));
    }
    for k in &key_pts {
        for q in &poi_keys {
            candidates.push((*k, *q));
        }
    }
    let score = |sim: &Sim| -> (usize, usize) {
        let hits = key_pts
            .iter()
            .filter(|k| {
                let p = sim.apply(**k);
                poi_keys
                    .iter()
                    .map(|q| (q.x - p.x).hypot(q.y - p.y))
                    .fold(f64::MAX, f64::min)
                    <= 80.0
            })
            .count();
        let mut bonus = 0;
        if let Some(p) = place_pt {
            let q = sim.apply(entrance);
            if (q.x - p.x).hypot(q.y - p.y) <= 250.0 {
                bonus += 1;
            }
        }
        if let Some(p) = chest_pt {
            let q = sim.apply(chest_stop);
            if (q.x - p.x).hypot(q.y - p.y) <= 250.0 {
                bonus += 1;
            }
        }
        (hits, bonus)
    };
    let mut best: Option<((usize, usize), Sim)> = None;
    for reflect in [false, true] {
        for (a1, b1) in &candidates {
            for (a2, b2) in &candidates {
                if a1.x == a2.x && a1.y == a2.y {
                    continue;
                }
                let Some(sim) = fit_sim(*a1, *a2, *b1, *b2, reflect) else {
                    continue;
                };
                if !(0.02..=2.0).contains(&sim.scale()) {
                    continue;
                }
                let s = score(&sim);
                if best.as_ref().is_none_or(|(bs, _)| s > *bs) {
                    best = Some((s, sim));
                }
            }
        }
    }
    let Some((_, mut sim)) = best else {
        return;
    };
    if !key_pts.is_empty() {
        let need = key_pts.len().min(poi_keys.len()).max(1);
        let hits = score(&sim).0;
        if hits * 2 < need {
            return;
        }
        // Refit on the matched key pairs for placement accuracy.
        let mut pairs: Vec<(Pt, Pt)> = Vec::new();
        for k in &key_pts {
            let p = sim.apply(*k);
            if let Some(q) = poi_keys.iter().min_by(|x, y| {
                (x.x - p.x)
                    .hypot(x.y - p.y)
                    .partial_cmp(&(y.x - p.x).hypot(y.y - p.y))
                    .unwrap_or(std::cmp::Ordering::Equal)
            }) {
                if (q.x - p.x).hypot(q.y - p.y) <= 80.0 {
                    pairs.push((*k, *q));
                }
            }
        }
        if pairs.len() >= 2 {
            sim = refit_sim(&pairs, sim.reflect);
        }
    }
    let spots: Vec<PointXY> = doors
        .iter()
        .map(|s| {
            let p = sim.apply(Pt {
                x: s.cm[0],
                y: s.cm[1],
            });
            PointXY {
                x: p.x.round() as i32,
                y: p.y.round() as i32,
                elev_cm: Some(s.cm.get(2).copied().unwrap_or(0.0)),
                poi_type: Some("door".to_string()),
            }
        })
        .collect();
    let e = data.containers.entry("door".to_string()).or_insert_with(|| {
        ContainerEntry {
            label: format!("Requires {dungeon_name} Key"),
            img: None,
            spots: BTreeMap::new(),
        }
    });
    e.spots.entry(slug.to_string()).or_default().extend(spots);
}

/// Pin presets for a dungeon map: named groups of map pins covering
/// the merged POI spots on that slug. Empty groups are omitted.
pub fn dungeon_presets(data: &QuestMarkersData, slug: &str) -> Vec<(String, Vec<String>)> {
    const CHEST_TYPES: [&str; 10] = [
        "dungeon-chest",
        "strongbox",
        "large-strongbox",
        "armour-chest",
        "bullion-box",
        "imperial-arsenal",
        "chest",
        "large-chest",
        "small-chest",
        "small-strongbox",
    ];
    let mut keys: Vec<String> = Vec::new();
    let mut doors: Vec<String> = Vec::new();
    let mut chests: Vec<String> = Vec::new();
    let mut gathering: Vec<String> = Vec::new();
    let mut all: Vec<String> = Vec::new();
    for (ns, c) in &data.containers {
        let Some(spots) = c.spots.get(slug) else {
            continue;
        };
        let types: Vec<&str> = spots
            .iter()
            .filter_map(|p| p.poi_type.as_deref())
            .collect();
        if types.is_empty() {
            continue;
        }
        all.push(ns.clone());
        if types.contains(&"loose-key") {
            keys.push(ns.clone());
        }
        if types.contains(&"door") {
            doors.push(ns.clone());
        }
        if types.iter().any(|t| CHEST_TYPES.contains(t)) {
            chests.push(ns.clone());
        }
    }
    for (item_slug, e) in &data.items {
        let Some(spots) = e.spots.get(slug) else {
            continue;
        };
        if !spots.iter().any(|s| s.poi_type.is_some()) {
            continue;
        }
        all.push(item_pin(item_slug));
        if spots.iter().any(|s| s.how == "poi") {
            gathering.push(item_pin(item_slug));
        }
    }
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for (name, pins) in [
        ("Keys", keys),
        ("Doors", doors),
        ("Chests", chests),
        ("Gathering", gathering),
        ("All loot", all),
    ] {
        let mut pins: Vec<String> = pins;
        pins.sort();
        pins.dedup();
        if !pins.is_empty() {
            out.push((name.to_string(), pins));
        }
    }
    out
}

/// Built-in spawn-points preset for an overworld map: the
/// HungerMine raid-spawn pin as a toggleable group, when the map
/// has spawn points. Empty otherwise.
pub fn spawn_preset(data: &QuestMarkersData, slug: &str) -> Vec<(String, Vec<String>)> {
    let has_spots = data
        .containers
        .get(RAID_SPAWN_PIN)
        .and_then(|c| c.spots.get(slug))
        .is_some_and(|v| !v.is_empty());
    if has_spots {
        vec![("Spawn points".to_string(), vec![RAID_SPAWN_PIN.to_string()])]
    } else {
        Vec::new()
    }
}

/// Strip a trailing site count suffix ("Barrel Lathe (x3)") from a
/// POI title used as a created entry's label.
fn strip_count_suffix(title: &str) -> String {
    let t = title.trim();
    if let Some(open) = t.rfind(" (x") {
        if t.ends_with(')') && t[open + 3..t.len() - 1].chars().all(|c| c.is_ascii_digit()) {
            return t[..open].trim().to_string();
        }
    }
    t.to_string()
}

/// Lowercase alphanumeric words joined by single spaces, for
/// label/title comparison ("Large Amphora" == "large-amphora").
fn normalize_label(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_space = true;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_string()
}

#[derive(Clone, PartialEq, Eq)]
enum PoiTarget {
    Container(String),
    Item(String),
}

/// Where a site POI belongs in the companion indexes: exact slug,
/// then label/title match, then database record membership, then a
/// new container entry keyed by the site type id.
fn poi_target(
    data: &QuestMarkersData,
    poi: &RawPoi,
    container_ids: &HashSet<String>,
    all_ids: &HashSet<String>,
) -> PoiTarget {
    let t = poi.type_id.as_str();
    if data.containers.contains_key(t) {
        return PoiTarget::Container(t.to_string());
    }
    if data.items.contains_key(t) {
        return PoiTarget::Item(t.to_string());
    }
    let title = normalize_label(&poi.title);
    if !title.is_empty() {
        // Sorted maps: first key wins ties (e.g. two "Jewellery Box").
        if let Some((k, _)) = data
            .containers
            .iter()
            .find(|(_, c)| normalize_label(&c.label) == title)
        {
            return PoiTarget::Container(k.clone());
        }
        if let Some((k, _)) = data
            .items
            .iter()
            .find(|(_, i)| normalize_label(&i.label) == title)
        {
            return PoiTarget::Item(k.clone());
        }
    }
    if all_ids.contains(t) {
        return if container_ids.contains(t) {
            PoiTarget::Container(t.to_string())
        } else {
            // Any other section with this id is an item-ish record.
            PoiTarget::Item(t.to_string())
        };
    }
    PoiTarget::Container(t.to_string())
}

/// Merge one dungeon's POIs into the container/item spot indexes.
fn merge_pois(
    data: &mut QuestMarkersData,
    slug: &str,
    pois: Vec<RawPoi>,
    container_ids: &HashSet<String>,
    all_ids: &HashSet<String>,
) {
    for poi in pois {
        let x = poi.x.round() as i32;
        let y = poi.y.round() as i32;
        match poi_target(data, &poi, container_ids, all_ids) {
            PoiTarget::Container(ns) => {
                let label = strip_count_suffix(&poi.title);
                let e = data.containers.entry(ns).or_insert_with(|| ContainerEntry {
                    label,
                    img: None,
                    spots: BTreeMap::new(),
                });
                e.spots
                    .entry(slug.to_string())
                    .or_default()
                    .push(PointXY {
                        x,
                        y,
                        elev_cm: poi.elevation_cm,
                        poi_type: Some(poi.type_id.clone()),
                    });
            }
            PoiTarget::Item(item_slug) => {
                let label = data
                    .items
                    .get(&item_slug)
                    .map(|e| e.label.clone())
                    .unwrap_or_else(|| strip_count_suffix(&poi.title));
                let e = data
                    .items
                    .entry(item_slug)
                    .or_insert_with(|| ItemSpotEntry {
                        label,
                        img: None,
                        spots: BTreeMap::new(),
                        drops: Vec::new(),
                    });
                let source = if poi.title.is_empty() || poi.title == e.label {
                    None
                } else {
                    Some(poi.title.clone())
                };
                e.spots.entry(slug.to_string()).or_default().push(ItemFixedSpot {
                    x,
                    y,
                    how: "poi".to_string(),
                    chance: poi.spawn_chances.first().map(|c| c / 100.0),
                    source,
                    elev_cm: poi.elevation_cm,
                    poi_type: Some(poi.type_id.clone()),
                });
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Pt {
    x: f64,
    y: f64,
}

/// Similarity transform (uniform scale + rotation + translation,
/// optional reflection) mapping parent-overworld px to dungeon
/// chart logical px. Fitted at load from matched container spots.
#[derive(Clone, Copy, Debug)]
struct Sim {
    kr: f64,
    ki: f64,
    tx: f64,
    ty: f64,
    reflect: bool,
}

impl Sim {
    fn apply(&self, p: Pt) -> Pt {
        let (x, y) = if self.reflect { (p.x, -p.y) } else { (p.x, p.y) };
        Pt {
            x: self.kr * x - self.ki * y + self.tx,
            y: self.ki * x + self.kr * y + self.ty,
        }
    }
    fn invert(&self, p: Pt) -> Pt {
        let dx = p.x - self.tx;
        let dy = p.y - self.ty;
        let d = self.kr * self.kr + self.ki * self.ki;
        let x = (self.kr * dx + self.ki * dy) / d;
        let y = (-self.ki * dx + self.kr * dy) / d;
        if self.reflect {
            Pt { x, y: -y }
        } else {
            Pt { x, y }
        }
    }
    fn scale(&self) -> f64 {
        (self.kr * self.kr + self.ki * self.ki).sqrt()
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> Option<&'a T> {
        if v.is_empty() {
            None
        } else {
            Some(&v[self.below(v.len())])
        }
    }
}

fn fit_sim(a1: Pt, a2: Pt, b1: Pt, b2: Pt, reflect: bool) -> Option<Sim> {
    let ra1 = if reflect { Pt { x: a1.x, y: -a1.y } } else { a1 };
    let ra2 = if reflect { Pt { x: a2.x, y: -a2.y } } else { a2 };
    let da = Pt {
        x: ra2.x - ra1.x,
        y: ra2.y - ra1.y,
    };
    let db = Pt {
        x: b2.x - b1.x,
        y: b2.y - b1.y,
    };
    let denom = da.x * da.x + da.y * da.y;
    if denom < 200.0 * 200.0 {
        return None;
    }
    let kr = (db.x * da.x + db.y * da.y) / denom;
    let ki = (db.y * da.x - db.x * da.y) / denom;
    let mut sim = Sim {
        kr,
        ki,
        tx: 0.0,
        ty: 0.0,
        reflect,
    };
    let p = sim.apply(ra1);
    sim.tx = b1.x - p.x;
    sim.ty = b1.y - p.y;
    Some(sim)
}

fn refit_sim(pairs: &[(Pt, Pt)], reflect: bool) -> Sim {
    let n = pairs.len() as f64;
    let (mut ax, mut ay, mut bx, mut by) = (0.0, 0.0, 0.0, 0.0);
    for (a, b) in pairs {
        let ra = if reflect { Pt { x: a.x, y: -a.y } } else { *a };
        ax += ra.x;
        ay += ra.y;
        bx += b.x;
        by += b.y;
    }
    ax /= n;
    ay /= n;
    bx /= n;
    by /= n;
    let (mut num_r, mut num_i, mut den) = (0.0, 0.0, 0.0);
    for (a, b) in pairs {
        let ra = if reflect { Pt { x: a.x, y: -a.y } } else { *a };
        let (dx, dy) = (ra.x - ax, ra.y - ay);
        let (ex, ey) = (b.x - bx, b.y - by);
        num_r += ex * dx + ey * dy;
        num_i += ey * dx - ex * dy;
        den += dx * dx + dy * dy;
    }
    let kr = num_r / den;
    let ki = num_i / den;
    Sim {
        kr,
        ki,
        tx: bx - (kr * ax - ki * ay),
        ty: by - (ki * ax + kr * ay),
        reflect,
    }
}

/// Fit parent-overworld -> dungeon-chart similarity from container
/// spots present in both spaces (RANSAC, deterministic). Returns
/// None when the fit is weak (too few matched spots / high residual).
fn fit_dungeon_transform(data: &QuestMarkersData, parent: &str, slug: &str) -> Option<Sim> {
    let mut types: Vec<(Vec<Pt>, Vec<Pt>)> = Vec::new();
    for c in data.containers.values() {
        let a: Vec<Pt> = c
            .spots
            .get(parent)
            .map(|v| {
                v.iter()
                    .map(|p| Pt {
                        x: p.x as f64,
                        y: p.y as f64,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let b: Vec<Pt> = c
            .spots
            .get(slug)
            .map(|v| {
                v.iter()
                    .map(|p| Pt {
                        x: p.x as f64,
                        y: p.y as f64,
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !a.is_empty() && !b.is_empty() {
            types.push((a, b));
        }
    }
    if types.len() < 2 {
        return None;
    }
    let seed = slug
        .bytes()
        .fold(0x9e37_79b9_7f4a_7c15u64, |h, b| {
            h.wrapping_mul(0x100000001b3).wrapping_add(b as u64)
        });
    let mut rng = Rng(seed);
    let mut best: Option<(usize, Sim, bool)> = None;
    for _ in 0..8000 {
        let reflect = rng.below(2) == 0;
        let (Some(t1), Some(t2)) = (rng.pick(&types), rng.pick(&types)) else {
            continue;
        };
        let (Some(a1), Some(b1), Some(a2), Some(b2)) = (
            rng.pick(&t1.0),
            rng.pick(&t1.1),
            rng.pick(&t2.0),
            rng.pick(&t2.1),
        ) else {
            continue;
        };
        let Some(sim) = fit_sim(*a1, *a2, *b1, *b2, reflect) else {
            continue;
        };
        if !(0.8..=6.0).contains(&sim.scale()) {
            continue;
        }
        let mut inliers = 0usize;
        for (av, bv) in &types {
            for bp in bv {
                let ap = sim.invert(*bp);
                let d = av
                    .iter()
                    .map(|a| (a.x - ap.x).hypot(a.y - ap.y))
                    .fold(f64::MAX, f64::min);
                if d < 12.0 {
                    inliers += 1;
                }
            }
        }
        if best.as_ref().is_none_or(|(n, _, _)| inliers > *n) {
            best = Some((inliers, sim, reflect));
        }
    }
    let (inl, sim, reflect) = best?;
    if inl < 10 {
        return None;
    }
    let mut pairs: Vec<(Pt, Pt)> = Vec::new();
    for (av, bv) in &types {
        for bp in bv {
            let ap = sim.invert(*bp);
            if let Some(a) = av.iter().min_by(|x, y| {
                (x.x - ap.x)
                    .hypot(x.y - ap.y)
                    .partial_cmp(&(y.x - ap.x).hypot(y.y - ap.y))
                    .unwrap_or(std::cmp::Ordering::Equal)
            }) {
                if (a.x - ap.x).hypot(a.y - ap.y) < 12.0 {
                    pairs.push((*a, *bp));
                }
            }
        }
    }
    if pairs.len() < 10 {
        return None;
    }
    let sim = refit_sim(&pairs, reflect);
    let rms = pairs
        .iter()
        .map(|(a, b)| {
            let p = sim.apply(*a);
            (p.x - b.x).hypot(p.y - b.y)
        })
        .sum::<f64>()
        / pairs.len() as f64;
    if rms > 12.0 {
        return None;
    }
    Some(sim)
}

/// Mirror dungeon-internal quest geo spots onto the dungeon chart:
/// spots classified as underground (label-matched container/
/// gather spots within 60 px after transform; objective/place
/// spots within 150 px of any dungeon spot; all within chart
/// bounds) are COPIED to the dungeon slug. The parent overworld
/// keeps its spots untouched, so quest locations draw on both maps.
fn relocate_dungeon_spots(data: &mut QuestMarkersData, parent: &str, slug: &str, sim: &Sim) {
    // Quest geo spots (copy, never move): the parent overworld keeps
    // its spots untouched so the same locations draw on both maps.
    let mut dungeon_containers: Vec<(String, Pt)> = Vec::new();
    for c in data.containers.values() {
        if let Some(v) = c.spots.get(slug) {
            let label = normalize_label(&strip_count_suffix(&c.label));
            dungeon_containers.extend(v.iter().map(|p| {
                (
                    label.clone(),
                    Pt {
                        x: p.x as f64,
                        y: p.y as f64,
                    },
                )
            }));
        }
    }
    let mut dungeon_items: Vec<(String, Pt)> = Vec::new();
    for e in data.items.values() {
        if let Some(v) = e.spots.get(slug) {
            let label = normalize_label(&e.label);
            dungeon_items.extend(v.iter().map(|p| {
                (
                    label.clone(),
                    Pt {
                        x: p.x as f64,
                        y: p.y as f64,
                    },
                )
            }));
        }
    }
    let classify = |spot: &QuestSpot, p: Pt| -> bool {
        if p.x < -64.0 || p.x > 4160.0 || p.y < -64.0 || p.y > 4160.0 {
            return false;
        }
        let src = spot.source.as_deref().map(normalize_label);
        match spot.how.as_str() {
            "container" => src.is_some_and(|s| {
                dungeon_containers
                    .iter()
                    .filter(|(label, _)| *label == s)
                    .map(|(_, q)| (q.x - p.x).hypot(q.y - p.y))
                    .fold(f64::MAX, f64::min)
                    <= 60.0
            }),
            "gather" => src.is_some_and(|s| {
                dungeon_items
                    .iter()
                    .filter(|(label, _)| *label == s)
                    .map(|(_, q)| (q.x - p.x).hypot(q.y - p.y))
                    .fold(f64::MAX, f64::min)
                    <= 60.0
            }),
            "objective" | "place" | "placed" => {
                let near_c = dungeon_containers
                    .iter()
                    .map(|(_, q)| (q.x - p.x).hypot(q.y - p.y))
                    .fold(f64::MAX, f64::min);
                let near_i = dungeon_items
                    .iter()
                    .map(|(_, q)| (q.x - p.x).hypot(q.y - p.y))
                    .fold(f64::MAX, f64::min);
                near_c.min(near_i) <= 150.0
            }
            _ => false,
        }
    };
    let mut moved: Vec<(String, QuestSpot)> = Vec::new();
    if let Some(by_quest) = data.markers.get(parent) {
        for (qslug, spots) in by_quest.iter() {
            for spot in spots {
                let p = sim.apply(Pt {
                    x: spot.x,
                    y: spot.y,
                });
                if classify(spot, p) {
                    moved.push((
                        qslug.clone(),
                        QuestSpot {
                            x: p.x,
                            y: p.y,
                            ..spot.clone()
                        },
                    ));
                }
            }
        }
    }
    for (qslug, spot) in moved {
        data.markers
            .entry(slug.to_string())
            .or_default()
            .entry(qslug)
            .or_default()
            .push(spot);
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
                elev_cm: None,
                poi_type: None,
            });
        }
    }
    out
}

pub fn build_item_spots(
    points: &BTreeMap<i64, RawPointsFile>,
    maps: &[MapInfo],
    db: Option<&Database>,
) -> BTreeMap<String, ItemSpotEntry> {
    let mut out: BTreeMap<String, ItemSpotEntry> = BTreeMap::new();
    if let Some(db) = db {
        // Gathering records share the item slug in both layouts;
        // seeding both keeps labels/images when only one exists.
        // Recipes seed too: recipe scrolls are physical items (in
        // the legacy layout they lived in the items section; in
        // HungerMine they are their own section) and should be
        // pin-able like any other item.
        for r in db.records.iter().filter(|r| {
            r.section == "gathering" || r.section == "items" || r.section == "recipes"
        }) {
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
            if r.section == "items" {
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
                        elev_cm: None,
                        poi_type: None,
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

    // Keep every seeded catalog item even without spots/drops:
    // HungerMine records carry no container-drop odds (their Obtain
    // tabs list loot tables, and the export has no spawner->source
    // join), so filtering here made most items (175 of 617+)
    // un-pinnable — including Arsenic and Flour, which only exist
    // inside containers. Spotless pins simply show no markers yet.
    out
}

#[derive(Clone, Debug, Default, Deserialize)]
struct MineContainerClass {
    #[serde(default)]
    loot: Vec<MineClassLoot>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct MineClassLoot {
    #[serde(default)]
    drops: Vec<MineClassDrop>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct MineClassDrop {
    #[serde(rename = "itemId", default)]
    item_id: String,
    #[serde(rename = "pctPerOpening", default)]
    pct_per_opening: f64,
    #[serde(default)]
    guaranteed: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct MineContainersFile {
    #[serde(default)]
    classes: BTreeMap<String, MineContainerClass>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct MineItemIdRef {
    #[serde(default)]
    id: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct MineMapTextures {
    #[serde(default)]
    affine: MineAffine,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct MineAffine {
    #[serde(default)]
    px: [f64; 3],
    #[serde(default)]
    py: [f64; 3],
}

#[derive(Clone, Debug, Default, Deserialize)]
struct MineMapFile {
    #[serde(rename = "pointsList", default)]
    points_list: Vec<MineMapPoint>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct MineMapPoint {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    class: String,
    #[serde(default)]
    location: MinePointLoc,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct MinePointLoc {
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
}

fn spawner_class_slug(class: &str) -> String {
    class
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn spawner_class_label(class: &str) -> String {
    let mut s = class;
    for p in ["Loot_", "C_", "BP_"] {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest;
            break;
        }
    }
    if let Some(rest) = s.strip_suffix("_Spawner") {
        s = rest;
    }
    s.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(f) => f.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Pin id for the HungerMine raid-spawn (player spawn point) spots:
/// a pseudo-container entry (see `load_hungermine_place_pins`), so
/// it flows through the ordinary container-pin paths (sidebar pin
/// list/search, presets, in-game gold pins).
pub const RAID_SPAWN_PIN: &str = "raid-spawn-points";
/// Pin id for the HungerMine extraction spots (pseudo-container,
/// like `RAID_SPAWN_PIN`).
pub const EXTRACTION_PIN: &str = "extraction-points";
/// Pin id for one dungeon's entry spot on its parent overworld map
/// (pseudo-container, like `RAID_SPAWN_PIN`).
pub fn dungeon_entry_pin(slug: &str) -> String {
    format!("dungeon-entry-{slug}")
}

/// Whether a pin id is one of the place pins above.
pub fn is_place_pin(pin: &str) -> bool {
    pin == RAID_SPAWN_PIN || pin == EXTRACTION_PIN || pin.starts_with("dungeon-entry-")
}

/// Merge HungerMine spawner-class loot into the marker indexes:
/// container entries keyed by spawner-class slug with spots
/// projected from world cm through the map-texture affines onto the
/// companion map slugs, plus per-item drops (chance per opening,
/// precomputed upstream). Tolerant: missing files leave `data`
/// untouched. Class-derived container labels are functional, not
/// pretty — the companion container index keeps its friendly names.
fn load_hungermine_container_drops(data_dir: &Path, data: &mut QuestMarkersData) {
    let read = |rel: &str| -> Option<String> {
        fs::read_to_string(data_dir.join(rel)).ok()
    };
    let Some(containers_json) = read("containers.json") else {
        return;
    };
    let Ok(containers): Result<MineContainersFile, _> = serde_json::from_str(&containers_json)
    else {
        return;
    };
    let Some(items_json) = read("items.json") else {
        return;
    };
    let Ok(items): Result<Vec<MineItemIdRef>, _> = serde_json::from_str(&items_json) else {
        return;
    };
    let Some(textures_json) = read("map-textures.json") else {
        return;
    };
    let Ok(textures): Result<BTreeMap<String, MineMapTextures>, _> =
        serde_json::from_str(&textures_json)
    else {
        return;
    };
    // Asset id -> record slug (legacy style, matching mine_db ids).
    let mut slug_of_asset: HashMap<String, String> = HashMap::new();
    for it in &items {
        if it.id.is_empty() {
            continue;
        }
        let slug = {
            let legacy = crate::mine_db::legacy_slug(&it.name);
            if legacy.is_empty() {
                it.slug.clone()
            } else {
                legacy
            }
        };
        slug_of_asset.insert(it.id.clone(), slug);
    }
    // Spawner-class spots per class, projected per map.
    let mut classes_with_spots: HashSet<String> = HashSet::new();
    for (map_name, tex) in &textures {
        let Some(map_slug) = data
            .maps
            .iter()
            .find(|m| m.key == *map_name)
            .map(|m| m.slug.clone())
        else {
            continue;
        };
        let Some(map_json) = read(&format!("maps/{map_name}.json")) else {
            continue;
        };
        let Ok(map_file): Result<MineMapFile, _> = serde_json::from_str(&map_json) else {
            continue;
        };
        let [a, b, c] = tex.affine.px;
        let [d, e, f] = tex.affine.py;
        for p in &map_file.points_list {
            if p.kind != "loot-spawner" || p.class.is_empty() {
                continue;
            }
            let ns = spawner_class_slug(&p.class);
            let px = (a * p.location.x + b * p.location.y + c).round() as i32;
            let py = (d * p.location.x + e * p.location.y + f).round() as i32;
            classes_with_spots.insert(ns.clone());
            let entry = data.containers.entry(ns).or_insert_with(|| ContainerEntry {
                label: spawner_class_label(&p.class),
                img: None,
                spots: BTreeMap::new(),
            });
            entry
                .spots
                .entry(map_slug.clone())
                .or_default()
                .push(PointXY {
                    x: px,
                    y: py,
                    elev_cm: None,
                    poi_type: None,
                });
        }
    }
    if classes_with_spots.is_empty() {
        return;
    }
    // Per-item drops, merged per (item, class) keeping the best
    // chance when a class has several compartments/sources.
    let mut best: BTreeMap<(String, String), f64> = BTreeMap::new();
    for (class, def) in &containers.classes {
        let ns = spawner_class_slug(class);
        if !classes_with_spots.contains(&ns) {
            continue;
        }
        for loot in &def.loot {
            for drop in &loot.drops {
                let Some(slug) = slug_of_asset.get(&drop.item_id) else {
                    continue;
                };
                let chance = if drop.guaranteed {
                    1.0
                } else {
                    (drop.pct_per_opening / 100.0).clamp(0.0, 1.0)
                };
                let key = (slug.clone(), ns.clone());
                let cur = best.entry(key).or_insert(0.0);
                if chance > *cur {
                    *cur = chance;
                }
            }
        }
    }
    for ((slug, ns), chance) in best {
        let entry = data.items.entry(slug.clone()).or_insert_with(|| ItemSpotEntry {
            label: slug.clone(),
            img: None,
            spots: BTreeMap::new(),
            drops: Vec::new(),
        });
        entry.drops.push(ItemDrop { ns, chance });
    }
}

/// Merge HungerMine place points into the marker indexes as
/// pseudo-container entries, pinnable like any container:
///
/// - `raid-spawn` points (player spawn points) → `RAID_SPAWN_PIN`
/// - `extraction` points → `EXTRACTION_PIN`
/// - each dungeon route's `entrance` stop (world cm from the
///   route sidecar, projected through the parent overworld map's
///   texture affine) → one `dungeon_entry_pin` per dungeon, with
///   its spot on the parent map
///
/// Spots are projected from world cm through the same map-texture
/// affines as the container drops. Tolerant: missing files leave
/// `data` untouched.
fn load_hungermine_place_pins(data_dir: &Path, data: &mut QuestMarkersData) {
    let read = |rel: &str| -> Option<String> { fs::read_to_string(data_dir.join(rel)).ok() };
    let Some(textures_json) = read("map-textures.json") else {
        return;
    };
    let Ok(textures): Result<BTreeMap<String, MineMapTextures>, _> =
        serde_json::from_str(&textures_json)
    else {
        return;
    };
    let project = |tex: &MineMapTextures, x: f64, y: f64| {
        let [a, b, c] = tex.affine.px;
        let [d, e, f] = tex.affine.py;
        (
            (a * x + b * y + c).round() as i32,
            (d * x + e * y + f).round() as i32,
        )
    };
    let add_spot =
        |data: &mut QuestMarkersData, ns: &str, label: &str, slug: &str, pt: (i32, i32)| {
            let entry = data.containers.entry(ns.to_string()).or_insert_with(|| {
                ContainerEntry {
                    label: label.to_string(),
                    img: None,
                    spots: BTreeMap::new(),
                }
            });
            entry
                .spots
                .entry(slug.to_string())
                .or_default()
                .push(PointXY {
                    x: pt.0,
                    y: pt.1,
                    elev_cm: None,
                    poi_type: None,
                });
        };
    // Spawn points + extractions, per HungerMine map file.
    for (map_name, tex) in &textures {
        let Some(map_slug) = data
            .maps
            .iter()
            .find(|m| m.key == *map_name)
            .map(|m| m.slug.clone())
        else {
            continue;
        };
        let Some(map_json) = read(&format!("maps/{map_name}.json")) else {
            continue;
        };
        let Ok(map_file): Result<MineMapFile, _> = serde_json::from_str(&map_json) else {
            continue;
        };
        for p in &map_file.points_list {
            let (ns, label) = match p.kind.as_str() {
                "raid-spawn" => (RAID_SPAWN_PIN, "Spawn points"),
                "extraction" => (EXTRACTION_PIN, "Extractions"),
                _ => continue,
            };
            let pt = project(tex, p.location.x, p.location.y);
            add_spot(data, ns, label, &map_slug, pt);
        }
    }
    // Dungeon entries: route entrance stops on the parent overworld.
    let routes: RawRoutes = read("maps/routes.json")
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if routes.is_empty() {
        return;
    }
    let dungeons: Vec<(String, String, String)> = data
        .maps
        .iter()
        .filter_map(|m| {
            m.parent
                .as_ref()
                .map(|parent| (m.slug.clone(), m.name.clone(), parent.clone()))
        })
        .collect();
    for (slug, name, parent) in dungeons {
        let Some(route) = routes.get(&slug) else {
            continue;
        };
        let Some(entrance) = route
            .stops
            .iter()
            .find(|s| s.kind == "entrance" && s.cm.len() >= 2)
        else {
            continue;
        };
        let Some((parent_key, parent_slug)) = data
            .maps
            .iter()
            .find(|m| m.slug == parent)
            .map(|m| (m.key.clone(), m.slug.clone()))
        else {
            continue;
        };
        let Some(tex) = textures.get(&parent_key) else {
            continue;
        };
        let pt = project(tex, entrance.cm[0], entrance.cm[1]);
        let ns = dungeon_entry_pin(&slug);
        let label = format!("Dungeon entry — {name}");
        add_spot(data, &ns, &label, &parent_slug, pt);
    }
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

/// Colour for a pin by its position in the pin list (golden-angle
/// hues, so successive pins stay well separated however many are
/// pinned — unlike the 10-colour quest palette, which wraps).
/// Used for the plain pin dots drawn when item icons are off or a
/// pin has no resolvable icon.
pub fn pin_color(idx: usize) -> [f32; 4] {
    let h = (idx as f32 * 137.508) % 360.0 / 60.0;
    let (s, l) = (0.7_f32, 0.55_f32);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h.floor() as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + m, g + m, b + m, 1.0]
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
                        elev_cm: s.elev_cm,
                        poi_type: s.poi_type.clone(),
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
                                elev_cm: s.elev_cm,
                                poi_type: s.poi_type.clone(),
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
                    (Some(a), Some(b)) if a != b => Some(format!("yields {a}â€“{b}")),
                    (Some(a), _) => Some(format!("yields {a}")),
                    (_, Some(b)) => Some(format!("yields {b}")),
                    (None, None) => None,
                };
                if let Some(q) = qty {
                    seg.push(q);
                }
                let line = seg.join(" Â· ");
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
/// any non-Collect step (Discover/Inspect/Talk/Deposit/â€¦) have a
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
    // Whole-phrase hit position (bounded by non-alphanumerics), so
    // "Ham" can't match inside "Hammer". Objective text pluralises
    // ("Fresh Eggs" for Fresh Egg), so a trailing plural suffix
    // after the phrase — or its absence in the label — still counts.
    let phrase_pos = |label: &str| -> Option<usize> {
        let needle = label.to_lowercase();
        if needle.is_empty() {
            return None;
        }
        let singular = if let Some(s) = needle.strip_suffix("ies").filter(|s| s.len() > 2) {
            format!("{s}y")
        } else if (needle.ends_with("ches") || needle.ends_with("shes")) && needle.len() > 4 {
            needle[..needle.len() - 2].to_string()
        } else if needle.ends_with("es")
            && needle.len() > 3
            && matches!(needle.as_bytes()[needle.len() - 3], b's' | b'x' | b'z')
        {
            needle[..needle.len() - 2].to_string()
        } else if needle.ends_with('s') && !needle.ends_with("ss") && needle.len() > 2 {
            needle[..needle.len() - 1].to_string()
        } else {
            needle.clone()
        };
        let mut best: Option<usize> = None;
        for cand in [needle.as_str(), singular.as_str()] {
            let mut from = 0;
            while let Some(rel) = text[from..].find(cand) {
                let start = from + rel;
                let end = start + cand.len();
                let before_ok = text[..start]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_alphanumeric());
                let rest = &text[end..];
                let after_ok = {
                    let after = rest.strip_prefix("es").or_else(|| rest.strip_prefix('s'));
                    match rest.chars().next() {
                        None => true,
                        Some(c) if !c.is_alphanumeric() => true,
                        _ => after
                            .is_some_and(|a| a.chars().next().is_none_or(|c| !c.is_alphanumeric())),
                    }
                };
                if before_ok && after_ok {
                    best = Some(best.map_or(start, |b| b.min(start)));
                    break;
                }
                from = start + 1;
            }
        }
        best
    };
    let named_in_text = |e: &ItemSpotEntry| phrase_pos(&e.label).is_some();
    // (1) Item named in the objective text. The first named item is
    // the objective's object ("Find 5x Grey Ham for Louis" is about
    // the ham, not the lore note "For Louis" a longest-match picks);
    // at the same position the longest label wins ("Heavy
    // Ammunition" over "Ammunition"), then canonical/active entries
    // over spotless twins ("heavy-ammunition" over its "-2" copy).
    if let Some((slug, entry)) = data
        .items
        .iter()
        .filter(|(_, e)| e.img.is_some())
        .filter_map(|(slug, e)| {
            phrase_pos(&e.label).map(|pos| {
                let active = !e.drops.is_empty() || e.spots.values().any(|v| !v.is_empty());
                (
                    (
                        pos,
                        std::cmp::Reverse(e.label.chars().count()),
                        std::cmp::Reverse(active),
                        slug.clone(),
                    ),
                    slug,
                    e,
                )
            })
        })
        .min_by_key(|(rank, _, _)| rank.clone())
        .map(|(_, slug, e)| (slug, e))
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

    fn sample_files() -> RawQuestMarkerFiles<'static> {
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
    fn hungermine_container_drops_project_spots_and_merge_chances() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ho-mine-drops-{unique}"));
        fs::create_dir_all(dir.join("maps")).unwrap();
        fs::write(
            dir.join("containers.json"),
            r#"{"classes":{
                "Loot_Box_01a_Spawner":{"loot":[{"source":"SrcA","drops":[
                    {"itemId":"ID_Epic_Poison","pctPerDraw":5.0,"guaranteed":false,"pctPerOpening":12.5},
                    {"itemId":"ID_Common_Flour","pctPerDraw":50.0,"guaranteed":true,"pctPerOpening":50.0}
                ]}]},
                "Loot_Nowhere_Spawner":{"loot":[{"source":"SrcB","drops":[
                    {"itemId":"ID_Epic_Poison","pctPerDraw":99.0,"guaranteed":false,"pctPerOpening":99.0}
                ]}]}
            }}"#,
        )
        .unwrap();
        fs::write(
            dir.join("items.json"),
            r#"[
                {"id":"ID_Epic_Poison","slug":"arsenic","name":"Arsenic"},
                {"id":"ID_Common_Flour","slug":"flour","name":"Flour"}
            ]"#,
        )
        .unwrap();
        // Affine swaps axes: px = y, py = x.
        fs::write(
            dir.join("map-textures.json"),
            r#"{"Map01":{"affine":{"px":[0,1,0],"py":[1,0,0]}}}"#,
        )
        .unwrap();
        fs::write(
            dir.join("maps").join("Map01.json"),
            r#"{"pointsList":[
                {"type":"loot-spawner","class":"Loot_Box_01a_Spawner","location":{"x":10,"y":20,"z":0}},
                {"type":"harvest","class":"Node_X","location":{"x":1,"y":2,"z":0}}
            ]}"#,
        )
        .unwrap();

        let mut data = QuestMarkersData {
            maps: vec![MapInfo {
                key: "Map01".to_string(),
                slug: "sarlat-farm".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        load_hungermine_container_drops(&dir, &mut data);

        let ns = "loot-box-01a-spawner";
        let container = data.containers.get(ns).expect("container entry");
        assert_eq!(container.label, "Box 01a");
        let spots = &container.spots["sarlat-farm"];
        assert_eq!(spots.len(), 1);
        assert_eq!((spots[0].x, spots[0].y), (20, 10));
        // Class with no points on any map contributes no drops.
        assert!(!data.containers.contains_key("loot-nowhere-spawner"));

        let arsenic = data.items.get("arsenic").expect("arsenic entry");
        assert_eq!(arsenic.drops.len(), 1);
        assert_eq!(arsenic.drops[0].ns, ns);
        assert!((arsenic.drops[0].chance - 0.125).abs() < 1e-9);
        let flour = data.items.get("flour").expect("flour entry");
        assert_eq!(flour.drops[0].chance, 1.0);
        let sources = drop_sources(&data, "sarlat-farm", "arsenic", 0.0);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].spots, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn spawn_preset_only_when_map_has_spawn_points() {
        let mut data = QuestMarkersData::default();
        assert!(spawn_preset(&data, "sarlat-farm").is_empty());
        data.containers.insert(
            RAID_SPAWN_PIN.to_string(),
            ContainerEntry {
                label: "Spawn points".to_string(),
                img: None,
                spots: BTreeMap::from([(
                    "sarlat-farm".to_string(),
                    vec![PointXY {
                        x: 10,
                        y: 20,
                        elev_cm: None,
                        poi_type: None,
                    }],
                )]),
            },
        );
        let presets = spawn_preset(&data, "sarlat-farm");
        assert_eq!(
            presets,
            vec![("Spawn points".to_string(), vec![RAID_SPAWN_PIN.to_string()])]
        );
        assert!(spawn_preset(&data, "jacques-bridge").is_empty());
    }

    #[test]
    fn hungermine_place_pins_project_spawns_extractions_and_dungeon_entries() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ho-mine-place-pins-{unique}"));
        fs::create_dir_all(dir.join("maps")).unwrap();
        // Affine swaps axes: px = y, py = x.
        fs::write(
            dir.join("map-textures.json"),
            r#"{"Map01":{"affine":{"px":[0,1,0],"py":[1,0,0]}}}"#,
        )
        .unwrap();
        fs::write(
            dir.join("maps").join("Map01.json"),
            r#"{"pointsList":[
                {"type":"raid-spawn","class":"BP_RaidSpawn","location":{"x":10,"y":20,"z":0}},
                {"type":"extraction","class":"BP_Extraction","location":{"x":30,"y":40,"z":0}},
                {"type":"loot-spawner","class":"Loot_Box_01a_Spawner","location":{"x":1,"y":2,"z":0}}
            ]}"#,
        )
        .unwrap();
        fs::write(
            dir.join("maps").join("routes.json"),
            r#"{"the-undercroft":{"stops":[
                {"kind":"entrance","cm":[50,60,0]},
                {"kind":"chest","cm":[70,80,0]}
            ]}}"#,
        )
        .unwrap();

        let mut data = QuestMarkersData {
            maps: vec![
                MapInfo {
                    key: "Map01".to_string(),
                    slug: "sarlat-farm".to_string(),
                    ..Default::default()
                },
                MapInfo {
                    key: "the-undercroft".to_string(),
                    slug: "the-undercroft".to_string(),
                    name: "The Undercroft".to_string(),
                    parent: Some("sarlat-farm".to_string()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        load_hungermine_place_pins(&dir, &mut data);

        let spawns = data
            .containers
            .get(RAID_SPAWN_PIN)
            .expect("spawn points entry");
        assert_eq!(spawns.label, "Spawn points");
        let spots = &spawns.spots["sarlat-farm"];
        assert_eq!(spots.len(), 1);
        assert_eq!((spots[0].x, spots[0].y), (20, 10));

        let extractions = data
            .containers
            .get(EXTRACTION_PIN)
            .expect("extractions entry");
        assert_eq!(extractions.label, "Extractions");
        let spots = &extractions.spots["sarlat-farm"];
        assert_eq!(spots.len(), 1);
        assert_eq!((spots[0].x, spots[0].y), (40, 30));

        // Loot spawners are the container-drops loader's business.
        assert!(!data.containers.contains_key("loot-box-01a-spawner"));

        let entry_pin = dungeon_entry_pin("the-undercroft");
        let entry = data.containers.get(&entry_pin).expect("dungeon entry");
        assert_eq!(entry.label, "Dungeon entry — The Undercroft");
        let spots = &entry.spots["sarlat-farm"];
        assert_eq!(spots.len(), 1);
        assert_eq!((spots[0].x, spots[0].y), (60, 50));

        // The new pins flow through pin_info/pinned_for like any
        // container pin (sidebar list, presets, in-game gold pins).
        let pins = vec![
            RAID_SPAWN_PIN.to_string(),
            EXTRACTION_PIN.to_string(),
            entry_pin,
        ];
        for pin in &pins {
            assert!(is_place_pin(pin), "{pin}");
            assert!(pin_info(&data, pin).is_some(), "{pin}");
        }
        assert_eq!(pinned_for(&data, "sarlat-farm", &pins, 0.0, 60.0).len(), 3);
        // Not on the dungeon chart itself.
        assert!(pinned_for(&data, "the-undercroft", &pins, 0.0, 60.0).is_empty());
        let _ = fs::remove_dir_all(&dir);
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
            parent: None,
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
        let db = Database::from_json_str(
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
        // Seeded catalog items stay pin-able even with no spots or
        // drops (HungerMine records carry no container odds).
        assert!(items.contains_key("nowhere"));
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
                "Conservator node Â· Lv 76+ Â· 70% spawn Â· yields 1â€“7"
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
                        elev_cm: None,
                        poi_type: None,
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
                    vec![
                        PointXY {
                            x: 10,
                            y: 20,
                            elev_cm: None,
                            poi_type: None,
                        },
                        PointXY {
                            x: 500,
                            y: 500,
                            elev_cm: None,
                            poi_type: None,
                        },
                    ],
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

    #[test]
    fn dungeon_sidecar_appends_maps_and_approved_pois() {
        let dir = std::env::temp_dir().join(format!(
            "hunger-dungeon-sidecar-test-{}",
            std::process::id()
        ));
        let pois_dir = dir.join("pois");
        fs::create_dir_all(&pois_dir).unwrap();
        fs::write(
            dir.join("dungeons.json"),
            r#"[{ "slug": "the-undercroft", "name": "The Undercroft", "parent": "sarlat-farm", "w": 4096, "h": 4096, "image": "/media/maps/the-undercroft.webp" }]"#,
        )
        .unwrap();
        fs::write(
            pois_dir.join("the-undercroft.json"),
            r#"{ "pois": [
                { "typeId": "amphora", "title": "Large Amphora", "elevationCm": -3262.9, "spawnChances": [25], "lockKey": null, "notes": null, "x": 3685.6, "y": 2368.2, "status": "approved" },
                { "typeId": "dungeon-chest", "title": "Pending", "x": 1, "y": 2, "status": "pending" },
                { "typeId": "tooling-bin", "title": "Tooling Bin", "x": 3, "y": 4 },
                { "typeId": "cinnamon-bark", "title": "Cinnamon Bark", "elevationCm": -3000, "spawnChances": 50, "scene": {"x": 1}, "x": 5, "y": 6, "status": "approved" }
            ] }"#,
        )
        .unwrap();
        let mut data = build_quest_markers(&sample_files());
        // Pre-existing companion entries the POIs should merge into.
        data.containers.insert(
            "large-amphora".to_string(),
            ContainerEntry {
                label: "Large Amphora".to_string(),
                img: None,
                spots: BTreeMap::new(),
            },
        );
        data.containers.insert(
            "tooling-bin".to_string(),
            ContainerEntry {
                label: "Tooling Bin".to_string(),
                img: None,
                spots: BTreeMap::new(),
            },
        );
        data.items.insert(
            "cinnamon-bark".to_string(),
            ItemSpotEntry {
                label: "Cinnamon Bark".to_string(),
                img: None,
                spots: BTreeMap::new(),
                drops: Vec::new(),
            },
        );
        load_dungeon_sidecars(&dir, &mut data, None);
        let _ = fs::remove_dir_all(&dir);
        let m = data
            .maps
            .iter()
            .find(|m| m.slug == "the-undercroft")
            .expect("dungeon map appended");
        assert_eq!(m.parent.as_deref(), Some("sarlat-farm"));
        assert_eq!(m.id, 0);
        assert_eq!(m.image.as_deref(), Some("/media/maps/the-undercroft.webp"));
        // Label fuzzy match: amphora -> large-amphora container, elev kept.
        let amphora = &data.containers["large-amphora"].spots["the-undercroft"];
        assert_eq!(amphora.len(), 1);
        assert_eq!((amphora[0].x, amphora[0].y), (3686, 2368));
        assert_eq!(amphora[0].elev_cm, Some(-3262.9));
        // Exact container slug match; missing status kept.
        assert_eq!(data.containers["tooling-bin"].spots["the-undercroft"].len(), 1);
        // Exact item slug match: spot shape carries chance + elevation.
        let bark = &data.items["cinnamon-bark"].spots["the-undercroft"];
        assert_eq!(bark.len(), 1);
        assert_eq!(bark[0].how, "poi");
        assert_eq!(bark[0].chance, Some(0.5)); // scalar spawnChances accepted
        assert_eq!(bark[0].elev_cm, Some(-3000.0));
        // Pending POI went nowhere.
        assert!(!data.containers.contains_key("dungeon-chest"));
        // Search/pin machinery sees dungeon spots through the same paths.
        assert_eq!(
            pin_spots(&data, "the-undercroft", "item:cinnamon-bark", 0.1).len(),
            1
        );
        assert_eq!(
            pin_spots(&data, "the-undercroft", "large-amphora", 0.1).len(),
            1
        );
    }

    #[test]
    fn dungeon_transform_relocates_underground_spots() {
        // Synthetic: chart = 2 * overworld + 100 on both axes.
        let t = |x: i32, y: i32| (2 * x + 100, 2 * y + 100);
        let mut containers: BTreeMap<String, ContainerEntry> = BTreeMap::new();
        for i in 0..12 {
            let (ax, ay) = (800 + i * 137, 900 + i * 211);
            let (bx, by) = t(ax + 40, ay + 25);
            let (cx, cy) = t(ax + 90, ay + 70);
            containers.insert(
                format!("box-{i}"),
                ContainerEntry {
                    label: format!("Box {i}"),
                    img: None,
                    spots: BTreeMap::from([
                        (
                            "map02".to_string(),
                            vec![
                                PointXY {
                                    x: ax,
                                    y: ay,
                                    elev_cm: None,
                                    poi_type: None,
                                },
                                PointXY {
                                    x: ax + 40,
                                    y: ay + 25,
                                    elev_cm: None,
                                    poi_type: None,
                                },
                                PointXY {
                                    x: ax + 90,
                                    y: ay + 70,
                                    elev_cm: None,
                                    poi_type: None,
                                },
                            ],
                        ),
                        (
                            "folly".to_string(),
                            vec![
                                PointXY {
                                    x: bx,
                                    y: by,
                                    elev_cm: Some(-1000.0),
                                    poi_type: None,
                                },
                                PointXY {
                                    x: cx,
                                    y: cy,
                                    elev_cm: Some(-1000.0),
                                    poi_type: None,
                                },
                            ],
                        ),
                    ]),
                },
            );
        }
        // Tooling Bin: one underground twin, one surface-only spot.
        containers.insert(
            "tooling-bin".to_string(),
            ContainerEntry {
                label: "Tooling Bin".to_string(),
                img: None,
                spots: BTreeMap::from([
                    (
                        "map02".to_string(),
                        vec![
                            PointXY {
                                x: 1000,
                                y: 1000,
                                elev_cm: None,
                                poi_type: None,
                            },
                            PointXY {
                                x: 500,
                                y: 500,
                                elev_cm: None,
                                poi_type: None,
                            },
                        ],
                    ),
                    (
                        "folly".to_string(),
                        vec![PointXY {
                            x: 2100,
                            y: 2100,
                            elev_cm: Some(-2000.0),
                            poi_type: None,
                        }],
                    ),
                ]),
            },
        );
        let mut markers: BTreeMap<String, BTreeMap<String, Vec<QuestSpot>>> = BTreeMap::new();
        markers.insert(
            "map02".to_string(),
            BTreeMap::from([(
                "q1".to_string(),
                vec![
                    QuestSpot {
                        okey: None,
                        x: 1000.0,
                        y: 1000.0,
                        how: "container".to_string(),
                        chance: None,
                        source: Some("Tooling Bin".to_string()),
                    },
                    QuestSpot {
                        okey: None,
                        x: 1010.0,
                        y: 990.0,
                        how: "objective".to_string(),
                        chance: None,
                        source: None,
                    },
                    QuestSpot {
                        okey: None,
                        x: 500.0,
                        y: 500.0,
                        how: "container".to_string(),
                        chance: None,
                        source: Some("Tooling Bin".to_string()),
                    },
                ],
            )]),
        );
        let mut data = QuestMarkersData {
            containers,
            markers,
            ..Default::default()
        };
        let sim = fit_dungeon_transform(&data, "map02", "folly").expect("fit");
        assert!((sim.scale() - 2.0).abs() < 0.05, "scale {}", sim.scale());
        relocate_dungeon_spots(&mut data, "map02", "folly", &sim);
        // Copy-not-move: every overworld spot stays put.
        let bins = &data.containers["tooling-bin"].spots["map02"];
        assert_eq!(bins.len(), 2);
        let over = &data.markers["map02"]["q1"];
        assert_eq!(over.len(), 3);
        assert!(over.iter().any(|s| (s.x, s.y) == (500.0, 500.0)));
        // Geo: container + nearby objective mirrored to the dungeon.
        let under = &data.markers["folly"]["q1"];
        assert_eq!(under.len(), 2);
        assert!(under.iter().any(|s| (s.x - 2100.0).abs() < 6.0 && (s.y - 2100.0).abs() < 6.0));
    }

    #[test]
    fn dungeon_presets_split_keys_and_doors() {
        let spot = |poi_type: &str| PointXY {
            x: 10,
            y: 20,
            elev_cm: None,
            poi_type: Some(poi_type.to_string()),
        };
        let mut data = QuestMarkersData::default();
        for (ns, t) in [
            ("loose-key", "loose-key"),
            ("door", "door"),
            ("tooling-bin", "tooling-bin"),
            ("strongbox", "strongbox"),
        ] {
            data.containers.insert(
                ns.to_string(),
                ContainerEntry {
                    label: ns.to_string(),
                    img: None,
                    spots: BTreeMap::from([("folly".to_string(), vec![spot(t)])]),
                },
            );
        }
        data.items.insert(
            "cinnamon-bark".to_string(),
            ItemSpotEntry {
                label: "Cinnamon Bark".to_string(),
                img: None,
                spots: BTreeMap::from([(
                    "folly".to_string(),
                    vec![ItemFixedSpot {
                        x: 30,
                        y: 40,
                        how: "poi".to_string(),
                        chance: Some(0.5),
                        source: None,
                        elev_cm: None,
                        poi_type: Some("cinnamon-bark".to_string()),
                    }],
                )]),
                drops: Vec::new(),
            },
        );
        let presets = dungeon_presets(&data, "folly");
        let names: Vec<&str> = presets.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["Keys", "Doors", "Chests", "Gathering", "All loot"]);
        let by_name = |n: &str| presets.iter().find(|(name, _)| name == n).unwrap().1.clone();
        assert_eq!(by_name("Keys"), vec!["loose-key"]);
        assert_eq!(by_name("Doors"), vec!["door"]);
        assert_eq!(by_name("Chests"), vec!["strongbox"]);
        assert_eq!(by_name("Gathering"), vec!["item:cinnamon-bark"]);
        assert_eq!(by_name("All loot").len(), 5);
        // Other maps see no dungeon presets for these entries.
        assert!(dungeon_presets(&data, "jacques-bridge").is_empty());
    }

    #[test]
    fn missing_dungeon_sidecar_is_a_noop() {
        let mut data = build_quest_markers(&sample_files());
        let (maps, containers) = (data.maps.len(), data.containers.len());
        load_dungeon_sidecars(Path::new("definitely-not-a-real-dir-xyz"), &mut data, None);
        assert_eq!(data.maps.len(), maps);
        assert_eq!(data.containers.len(), containers);
    }
}
