// Marker thumbnail caches and map-data loading for the supervisor.
// Split out of live_capture.rs.

use super::*;

/// Shared marker-image caches (Arc so they can be cloned out of the
/// supervisor before the tracker/data borrows in `process_map_frame`).
pub(crate) type MarkerImageCache = Arc<Mutex<std::collections::HashMap<String, Option<(Vec<u8>, u32, u32)>>>>;
pub(crate) type QuestImageCache = Arc<Mutex<std::collections::HashMap<String, Option<String>>>>;
pub(crate) type QuestSlugCache = Arc<Mutex<std::collections::HashMap<String, Option<String>>>>;


/// Area-average (box) downscale of an RGBA frame to `target_h` rows (for
/// map tracking; the transform is scaled back by the caller). See
/// `vision::image::downscale_box`.
pub(crate) fn downscale_rgba(
    data: &[u8],
    width: usize,
    height: usize,
    target_h: usize,
) -> (Vec<u8>, usize, usize) {
    crate::vision::image::downscale_box(data, width, height, target_h)
}

/// Cached marker thumbnail by site path (failures cached too). The pixels
/// are cloned out of the cache — a decoded 96px thumbnail clone is far
/// cheaper than re-opening and decoding the source image per frame.
pub(crate) fn cached_marker_image(
    cache: &MarkerImageCache,
    data_dir: &Path,
    site_path: &str,
) -> Option<(Vec<u8>, u32, u32)> {
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cached) = guard.get(site_path) {
        return cached.clone();
    }
    let decoded = decode_marker_image(data_dir, site_path);
    guard.insert(site_path.to_string(), decoded.clone());
    decoded
}

/// Cached quest-marker image: `quest_group_image` scans the whole item
/// table, so resolve each distinct (quest, label, spot sources) group
/// once, then serve the decoded thumbnail from the marker cache.
/// Shared cache key for per-group quest resolutions (image path or slug).
pub(crate) fn quest_cache_key(group: &crate::quest_markers::QuestMarkerGroup, label: &str) -> String {
    let mut key = String::with_capacity(group.quest.len() + label.len() + 16);
    key.push_str(&group.quest);
    key.push('\0');
    key.push_str(label);
    for spot in &group.spots {
        key.push('\0');
        if let Some(source) = &spot.source {
            key.push_str(source);
        }
    }
    key
}

/// Cached resolved item slug for a quest marker group (for hidden-item
/// filtering; resolution scans the item table, so it runs once per group).
pub(crate) fn cached_quest_slug(
    cache: &QuestSlugCache,
    data: &crate::quest_markers::QuestMarkersData,
    group: &crate::quest_markers::QuestMarkerGroup,
    label: &str,
) -> Option<String> {
    let key = quest_cache_key(group, label);
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cached) = guard.get(&key) {
        return cached.clone();
    }
    let resolved = crate::quest_markers::quest_group_item_slug(data, group, label);
    guard.insert(key, resolved.clone());
    resolved
}

pub(crate) fn cached_quest_marker_image(
    quest_cache: &QuestImageCache,
    marker_cache: &MarkerImageCache,
    data_dir: &Path,
    data: &crate::quest_markers::QuestMarkersData,
    group: &crate::quest_markers::QuestMarkerGroup,
    label: &str,
) -> Option<(Vec<u8>, u32, u32)> {
    let key = quest_cache_key(group, label);
    let path = {
        let mut guard = quest_cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = guard.get(&key) {
            cached.clone()
        } else {
            let resolved = crate::quest_markers::quest_group_image(data, group, label);
            guard.insert(key, resolved.clone());
            resolved
        }
    };
    path.as_deref()
        .and_then(|p| cached_marker_image(marker_cache, data_dir, p))
}

/// Decode a marker thumbnail (legacy hashed `data/images` file or a
/// HungerMine `icons/` path), resized to at most 96px. `None` on any
/// failure (wrong path, decode error).
pub(crate) fn decode_marker_image(data_dir: &Path, site_path: &str) -> Option<(Vec<u8>, u32, u32)> {
    let file = crate::image_path::resolve_image_file(data_dir, site_path);
    let img = image::open(&file).ok()?.thumbnail(96, 96).to_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

/// Load quest-marker data and prepare grey map pictures (2048px) for the
/// tracker, decoding the map WebPs in parallel. Runs on the loader thread.
pub(crate) fn load_maps(
    data_dir: &Path,
) -> (
    crate::quest_markers::QuestMarkersData,
    BTreeMap<String, PreparedMap>,
) {
    let raw_dir = data_dir.join("maps").join("raw");
    let db = crate::db::Database::load_from_dir(data_dir);
    let Some(data) = crate::quest_markers::load_quest_markers(&raw_dir, data_dir, db.as_ref())
    else {
        return (
            crate::quest_markers::QuestMarkersData::default(),
            BTreeMap::new(),
        );
    };
    let images_dir = data_dir.join("images");
    let prepared: BTreeMap<String, PreparedMap> = thread::scope(|scope| {
        let mut handles = Vec::new();
        for m in &data.maps {
            let Some(image_path) = &m.image else {
                continue;
            };
            let file = crate::image_path::image_file(&images_dir, image_path);
            let slug = m.slug.clone();
            let site_side = m.w.max(1.0);
            handles.push(scope.spawn(move || {
                let img = image::open(&file).ok()?;
                let grey = img
                    .resize_exact(2048, 2048, image::imageops::FilterType::Triangle)
                    .to_luma8();
                Some((slug, prepare_map(grey.as_raw(), 2048, site_side)))
            }));
        }
        handles
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect()
    });
    (data, prepared)
}
