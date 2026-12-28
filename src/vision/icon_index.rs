// Icon index loading/encoding and teaching store (inbox / learned / ignored).
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::{Deserialize, Serialize};

use super::{
    image::{sample_box, Frame},
    matching::{icon_weights, score, IconItemRef, PreparedIcon, N},
};

pub const INDEX_VERSION: u32 = 1;
pub const SAME: f64 = 0.93;
/// Loose similarity for recognising variants of the same icon
/// (highlighted/shifted/cursor crops score below SAME against the
/// resting crop). Only used to dedupe entries already claimed to be
/// the same item, never to merge different items.
const LEARNED_DEDUP: f64 = 0.80;
const INBOX_MAX: usize = 400;
/// Inbox crops older than this are auto-discarded if still untaught
/// (keeps the inbox to what you just hovered/saw; discarding also frees
/// their dedupe fingerprints so the item can be collected again later).
pub const INBOX_MAX_AGE: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EncodedIcon {
    pub image: String,
    pub items: Vec<IconItemRef>,
    pub vec: String,
    pub w: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EncodedIconIndex {
    pub version: u32,
    pub n: usize,
    #[serde(rename = "builtAt")]
    pub built_at: Option<String>,
    pub icons: Vec<EncodedIcon>,
}

#[derive(Clone, Debug, Default)]
pub struct IconIndex {
    pub built_at: Option<String>,
    pub icons: Vec<PreparedIcon>,
}

#[derive(Clone, Debug)]
pub struct Fingerprint {
    pub vec: Vec<f32>,
    pub w: Vec<f32>,
}

pub fn fingerprint(frame: &Frame<'_>) -> Fingerprint {
    let vec = sample_box(frame, 0.0, 0.0, frame.width as f64, frame.height as f64, N);
    let w = icon_weights(&vec);
    Fingerprint { vec, w }
}

pub fn fingerprint_png(buf: &[u8]) -> Option<Fingerprint> {
    let img = image::load_from_memory(buf).ok()?.to_rgba8();
    let frame = Frame::new(img.as_raw(), img.width() as usize, img.height() as usize);
    Some(fingerprint(&frame))
}

pub fn encode_icon(image: String, items: Vec<IconItemRef>, fp: &Fingerprint) -> EncodedIcon {
    let vec_u8: Vec<u8> = fp
        .vec
        .iter()
        .map(|&v| v.round().clamp(0.0, 255.0) as u8)
        .collect();
    let w_u8: Vec<u8> =
        fp.w.iter()
            .map(|&v| (v * 255.0).round().clamp(0.0, 255.0) as u8)
            .collect();
    EncodedIcon {
        image,
        items,
        vec: BASE64.encode(vec_u8),
        w: BASE64.encode(w_u8),
    }
}

pub fn decode_index(json: &EncodedIconIndex) -> Option<IconIndex> {
    if json.version != INDEX_VERSION || json.n != N {
        return None;
    }
    let mut icons = Vec::with_capacity(json.icons.len());
    for ic in &json.icons {
        let vec_bytes = BASE64.decode(&ic.vec).ok()?;
        let w_bytes = BASE64.decode(&ic.w).ok()?;
        if vec_bytes.len() != N * N * 3 || w_bytes.len() != N * N {
            return None;
        }
        let vec: Vec<f32> = vec_bytes.into_iter().map(|b| b as f32).collect();
        let w: Vec<f32> = w_bytes.into_iter().map(|b| b as f32 / 255.0).collect();
        icons.push(PreparedIcon::new(
            ic.image.clone(),
            ic.items.clone(),
            vec,
            w,
        ));
    }
    Some(IconIndex {
        built_at: json.built_at.clone(),
        icons,
    })
}

pub fn load_icon_index(data_dir: &Path) -> Option<IconIndex> {
    let s = fs::read_to_string(data_dir.join("icon-index.json")).ok()?;
    let encoded: EncodedIconIndex = serde_json::from_str(&s).ok()?;
    decode_index(&encoded)
}

/// Append icons taught by the user (data/icons/learned/*.png, fingerprinted
/// from in-game crops) to a loaded index. This is how items whose site
/// picture is a 3D render (most weapons and armour, excluded from
/// icon-index.json upstream) become recognisable: the crop comes from the
/// game itself, so it matches the recogniser's sampling by construction.
pub fn augment_learned(index: &mut IconIndex, data_dir: &Path) {
    let dirs = icon_dirs(data_dir);
    for file in list_pngs(&dirs.learned) {
        let Some(path) = learned_item_path(&file) else {
            continue;
        };
        let Ok(bytes) = fs::read(dirs.learned.join(&file)) else {
            continue;
        };
        let Some(fp) = fingerprint_png(&bytes) else {
            continue;
        };
        // Title is only for display; slug-derived is fine (the UI looks
        // the real title up by path when listing taught icons).
        let mut title = slug_of(&path).replace('-', " ");
        if let Some(first) = title.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        index.icons.push(PreparedIcon::new(
            format!("learned/{file}"),
            vec![IconItemRef { path, title }],
            fp.vec,
            fp.w,
        ));
    }
}

pub fn slug_of(item_path: &str) -> &str {
    item_path
        .strip_prefix("/items/")
        .or_else(|| item_path.strip_prefix("/gathering/"))
        .unwrap_or(item_path)
}

pub fn learned_file(item_path: &str, now_ms: u128) -> String {
    format!("{}--{now_ms}.png", slug_of(item_path))
}

pub fn learned_item_path(file: &str) -> Option<String> {
    let stem = file.strip_suffix(".png")?;
    let (slug, ts) = stem.split_once("--")?;
    if slug.is_empty()
        || ts.is_empty()
        || !slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        || !ts.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    Some(format!("/items/{slug}"))
}

fn is_safe_png_name(file: &str) -> bool {
    let Some(stem) = file.strip_suffix(".png") else {
        return false;
    };
    !stem.is_empty()
        && stem
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[derive(Clone, Debug)]
pub struct IconDirs {
    pub root: PathBuf,
    pub inbox: PathBuf,
    pub learned: PathBuf,
    pub ignored: PathBuf,
}

pub fn icon_dirs(data_dir: &Path) -> IconDirs {
    let root = data_dir.join("icons");
    IconDirs {
        inbox: root.join("inbox"),
        learned: root.join("learned"),
        ignored: root.join("ignored"),
        root,
    }
}

fn list_pngs(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".png"))
        .collect();
    out.sort();
    out
}

pub struct LearnStore {
    pub dirs: IconDirs,
    prints: Option<BTreeMap<String, Fingerprint>>,
    /// Hover-OCR suggestions: inbox file name -> item path, persisted in
    /// data/icons/suggestions.json so the Teach tab can offer one-click
    /// confirmation.
    suggestions: Option<BTreeMap<String, String>>,
    counter: u64,
}

/// Loose same-icon similarity (either direction's weighting).
fn fp_similar(a: &Fingerprint, b: &Fingerprint) -> bool {
    score(&a.vec, &b.vec, &b.w) >= LEARNED_DEDUP || score(&b.vec, &a.vec, &a.w) >= LEARNED_DEDUP
}

impl LearnStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dirs: icon_dirs(data_dir),
            prints: None,
            suggestions: None,
            counter: 0,
        }
    }

    fn ensure_suggestions(&mut self) -> &mut BTreeMap<String, String> {
        if self.suggestions.is_none() {
            let path = self.dirs.root.join("suggestions.json");
            let loaded = fs::read_to_string(&path)
                .ok()
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default();
            self.suggestions = Some(loaded);
        }
        self.suggestions.as_mut().unwrap()
    }

    fn persist_suggestions(&self) {
        if let Some(suggestions) = &self.suggestions {
            let _ = fs::create_dir_all(&self.dirs.root);
            if let Ok(raw) = serde_json::to_string_pretty(suggestions) {
                let _ = fs::write(self.dirs.root.join("suggestions.json"), raw);
            }
        }
    }

    /// Suggested item path for an inbox file (from hover OCR), if any.
    pub fn suggestion(&mut self, file: &str) -> Option<String> {
        self.ensure_suggestions().get(file).cloned()
    }

    pub fn set_suggestion(&mut self, file: &str, item_path: &str) {
        self.ensure_suggestions()
            .insert(file.to_string(), item_path.to_string());
        self.persist_suggestions();
    }

    fn clear_suggestion(&mut self, file: &str) {
        if self.ensure_suggestions().remove(file).is_some() {
            self.persist_suggestions();
        }
    }

    /// Dismiss a hover-OCR suggestion without labelling the crop
    /// (Teach tab "pending suggestions" Dismiss).
    pub fn deny_suggestion(&mut self, file: &str) {
        self.clear_suggestion(file);
    }

    /// (inbox file, suggested item path) pairs awaiting a decision in
    /// the Teach tab, sorted by file name. Reloads suggestions.json
    /// every call: the live supervisor writes new suggestions while
    /// the app runs, and its store is a different instance.
    pub fn pending_suggestions(&mut self) -> Vec<(String, String)> {
        self.suggestions = None;
        let inbox = self.inbox();
        let suggestions = self.ensure_suggestions().clone();
        let mut out: Vec<(String, String)> = suggestions
            .into_iter()
            .filter(|(file, _)| inbox.iter().any(|f| f == file))
            .collect();
        out.sort();
        out
    }

    /// Existing inbox file whose fingerprint matches `png` (the dedupe
    /// check add_unknown performs), for attaching hover suggestions to
    /// crops that were already collected.
    pub fn known_file_for(&mut self, png: &[u8]) -> Option<String> {
        self.known_file_for_threshold(png, SAME)
    }

    /// Like `known_file_for` with a caller threshold. Hover-OCR uses a
    /// loose threshold: the crop it holds is the highlighted variant,
    /// which scores below SAME against the resting crop of the same
    /// icon, so the canonical (unhighlighted) inbox file is found
    /// without admitting a second, highlighted duplicate.
    pub fn known_file_for_threshold(&mut self, png: &[u8], threshold: f64) -> Option<String> {
        let fp = fingerprint_png(png)?;
        let all = self.ensure_loaded();
        for (key, known) in all.iter() {
            if score(&fp.vec, &known.vec, &known.w) >= threshold
                || score(&known.vec, &fp.vec, &fp.w) >= threshold
            {
                if let Some(file) = key.strip_prefix("inbox/") {
                    return Some(file.to_string());
                }
            }
        }
        None
    }

    fn ensure_loaded(&mut self) -> &mut BTreeMap<String, Fingerprint> {
        if self.prints.is_none() {
            let mut map = BTreeMap::new();
            for (name, dir) in [
                ("inbox", &self.dirs.inbox),
                ("learned", &self.dirs.learned),
                ("ignored", &self.dirs.ignored),
            ] {
                for f in list_pngs(dir) {
                    if let Ok(bytes) = fs::read(dir.join(&f)) {
                        if let Some(fp) = fingerprint_png(&bytes) {
                            map.insert(format!("{name}/{f}"), fp);
                        }
                    }
                }
            }
            self.prints = Some(map);
        }
        self.prints.as_mut().unwrap()
    }

    pub fn inbox(&self) -> Vec<String> {
        list_pngs(&self.dirs.inbox)
    }

    /// Discard inbox crops older than `max_age` (by the timestamp prefix
    /// of their file name: `<now_ms>-<seq>.png`). Files whose names don't
    /// parse are left alone. Returns how many were discarded. Also drops
    /// their fingerprints/suggestions so discarded icons can be
    /// collected afresh.
    pub fn prune_inbox(&mut self, max_age: Duration) -> usize {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let cutoff = now_ms.saturating_sub(max_age.as_millis());
        let mut discarded = 0usize;
        let mut stale: Vec<String> = Vec::new();
        for file in list_pngs(&self.dirs.inbox) {
            let Some(ts) = file
                .split('-')
                .next()
                .and_then(|head| head.parse::<u128>().ok())
            else {
                continue;
            };
            if ts < cutoff {
                stale.push(file);
            }
        }
        if stale.is_empty() {
            return 0;
        }
        let inbox_dir = self.dirs.inbox.clone();
        let prints = self.ensure_loaded();
        for file in &stale {
            let _ = fs::remove_file(inbox_dir.join(file));
            prints.remove(&format!("inbox/{file}"));
            discarded += 1;
        }
        let suggestions = self.ensure_suggestions();
        for file in &stale {
            suggestions.remove(file);
        }
        self.persist_suggestions();
        discarded
    }

    pub fn learned(&self) -> Vec<String> {
        list_pngs(&self.dirs.learned)
    }

    pub fn add_unknown(&mut self, png: &[u8]) -> Option<String> {
        // Aging out stale crops also frees their fingerprints (below).
        self.prune_inbox(INBOX_MAX_AGE);
        let fp = fingerprint_png(png)?;
        self.counter += 1;
        let seq = self.counter;
        let inbox_dir = self.dirs.inbox.clone();
        let all = self.ensure_loaded();
        let inbox_count = all.keys().filter(|k| k.starts_with("inbox/")).count();
        if inbox_count >= INBOX_MAX {
            return None;
        }
        let is_known = all
            .values()
            .any(|k| score(&fp.vec, &k.vec, &k.w) >= SAME || score(&k.vec, &fp.vec, &fp.w) >= SAME);
        if is_known {
            return None;
        }
        fs::create_dir_all(&inbox_dir).ok()?;
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let file = format!("{now_ms}-{seq:04x}.png");
        fs::write(inbox_dir.join(&file), png).ok()?;
        all.insert(format!("inbox/{file}"), fp);
        Some(file)
    }

    fn move_file(&mut self, file: &str, folder: &str, dst_name: String) -> io::Result<String> {
        if !is_safe_png_name(file) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "bad file name"));
        }
        let target_dir = match folder {
            "learned" => self.dirs.learned.clone(),
            "ignored" => self.dirs.ignored.clone(),
            _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, "bad folder")),
        };
        let inbox_dir = self.dirs.inbox.clone();
        let all = self.ensure_loaded();
        fs::create_dir_all(&target_dir)?;
        fs::rename(inbox_dir.join(file), target_dir.join(&dst_name))?;
        if let Some(fp) = all.remove(&format!("inbox/{file}")) {
            all.insert(format!("{folder}/{dst_name}"), fp);
        }
        self.clear_suggestion(file);
        Ok(dst_name)
    }

    pub fn label(&mut self, file: &str, item_path: &str) -> io::Result<String> {
        // Dedup against existing learned entries for the same item:
        // a highlighted/shifted/cursor variant of an icon already
        // taught scores below SAME (so it entered the inbox), but
        // labelling it again would only accumulate another learned
        // file. Keep the existing entry, drop this variant.
        let duplicate_of = {
            let all = self.ensure_loaded();
            let want_slug = slug_of(item_path);
            all.get(&format!("inbox/{file}")).and_then(|fp| {
                all.iter().find_map(|(key, known)| {
                    let name = key.strip_prefix("learned/")?;
                    let path = learned_item_path(name)?;
                    if slug_of(&path) == want_slug && fp_similar(fp, known) {
                        Some(name.to_string())
                    } else {
                        None
                    }
                })
            })
        };
        if let Some(existing) = duplicate_of {
            let inbox_dir = self.dirs.inbox.clone();
            let _ = fs::remove_file(inbox_dir.join(file));
            self.ensure_loaded().remove(&format!("inbox/{file}"));
            self.clear_suggestion(file);
            return Ok(existing);
        }
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let dst = learned_file(item_path, now_ms);
        self.move_file(file, "learned", dst)
    }

    /// Clusters (2+ files) of learned variants of the same item:
    /// same item path, fingerprints loosely similar. Files are the
    /// learned directory names.
    fn learned_variant_groups(&mut self) -> Vec<Vec<String>> {
        let all = self.ensure_loaded();
        let mut by_path: BTreeMap<String, Vec<(&str, &Fingerprint)>> = BTreeMap::new();
        for (key, fp) in all.iter() {
            let Some(name) = key.strip_prefix("learned/") else {
                continue;
            };
            let Some(path) = learned_item_path(name) else {
                continue;
            };
            by_path.entry(path).or_default().push((name, fp));
        }
        let mut groups = Vec::new();
        for entries in by_path.values() {
            if entries.len() < 2 {
                continue;
            }
            let n = entries.len();
            let mut done = vec![false; n];
            for i in 0..n {
                if done[i] {
                    continue;
                }
                done[i] = true;
                let mut cluster = vec![i];
                let mut queue = vec![i];
                while let Some(c) = queue.pop() {
                    for j in 0..n {
                        if !done[j] && fp_similar(entries[c].1, entries[j].1) {
                            done[j] = true;
                            cluster.push(j);
                            queue.push(j);
                        }
                    }
                }
                if cluster.len() > 1 {
                    groups.push(cluster.iter().map(|&i| entries[i].0.to_string()).collect());
                }
            }
        }
        groups
    }

    /// Redundant learned files (variants beyond the first per cluster).
    pub fn learned_duplicate_count(&mut self) -> usize {
        self.learned_variant_groups()
            .iter()
            .map(|g| g.len() - 1)
            .sum()
    }

    /// Collapse learned variants: per cluster keep the medoid (the
    /// crop most similar to the others — typically the clean resting
    /// one, not a highlighted/cursor/shifted outlier) and delete the
    /// rest. Returns how many files were removed.
    pub fn dedup_learned(&mut self) -> usize {
        let groups = self.learned_variant_groups();
        if groups.is_empty() {
            return 0;
        }
        let learned_dir = self.dirs.learned.clone();
        let mut removed = 0;
        let all = self.ensure_loaded();
        for group in &groups {
            let fps: Vec<(&String, &Fingerprint)> = group
                .iter()
                .filter_map(|name| all.get(&format!("learned/{name}")).map(|fp| (name, fp)))
                .collect();
            if fps.len() < 2 {
                continue;
            }
            let pair_score = |a: &Fingerprint, b: &Fingerprint| {
                score(&a.vec, &b.vec, &b.w).max(score(&b.vec, &a.vec, &a.w))
            };
            let mut keep = fps[0].0.clone();
            let mut best_sum = f64::MIN;
            for (i, (name, fp)) in fps.iter().enumerate() {
                let sum: f64 = fps
                    .iter()
                    .enumerate()
                    .filter(|&(j, _)| j != i)
                    .map(|(_, other)| pair_score(fp, other.1))
                    .sum();
                if sum > best_sum {
                    best_sum = sum;
                    keep = (*name).clone();
                }
            }
            for name in group {
                if *name != keep {
                    let _ = fs::remove_file(learned_dir.join(name));
                    all.remove(&format!("learned/{name}"));
                    removed += 1;
                }
            }
        }
        removed
    }

    pub fn ignore(&mut self, file: &str) -> io::Result<String> {
        self.move_file(file, "ignored", file.to_string())
    }

    pub fn unlearn(&mut self, file: &str) -> io::Result<String> {
        if learned_item_path(file).is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "bad file name"));
        }
        self.counter += 1;
        let seq = self.counter;
        let inbox_dir = self.dirs.inbox.clone();
        let learned_dir = self.dirs.learned.clone();
        let all = self.ensure_loaded();
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let back = format!("{now_ms}-{seq:04x}-back.png");
        fs::create_dir_all(&inbox_dir)?;
        fs::rename(learned_dir.join(file), inbox_dir.join(&back))?;
        if let Some(fp) = all.remove(&format!("learned/{file}")) {
            all.insert(format!("inbox/{back}"), fp);
        }
        self.clear_suggestion(file);
        Ok(back)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use std::io::Cursor;

    fn make_icon_png(kind: &str, shade: u8) -> Vec<u8> {
        let mut img = ImageBuffer::from_pixel(100, 100, Rgba([20u8, 20, 20, 255]));
        for y in 0..100i32 {
            for x in 0..100i32 {
                let on = if kind == "bar" {
                    x > 30 && x < 70
                } else {
                    (x - 50).pow(2) + (y - 50).pow(2) < 600 && y > 40
                };
                if on {
                    let v = 200u8.saturating_add(shade);
                    img.put_pixel(x as u32, y as u32, Rgba([v, v, v, 255]));
                }
            }
        }
        let mut bytes = Vec::new();
        let dyn_img = image::DynamicImage::ImageRgba8(img);
        dyn_img
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[test]
    fn learned_file_names_round_trip_to_item_paths() {
        assert_eq!(
            learned_file("/items/rusty-bucket", 123),
            "rusty-bucket--123.png"
        );
        assert_eq!(
            learned_item_path("rusty-bucket--123.png").as_deref(),
            Some("/items/rusty-bucket")
        );
        assert_eq!(learned_item_path("../evil--1.png"), None);
        // Gathering paths strip to the bare slug (all gathering slugs
        // also exist as /items/ records) and round-trip via /items/.
        assert_eq!(slug_of("/gathering/copper-twine"), "copper-twine");
        assert_eq!(
            learned_file("/gathering/copper-twine", 123),
            "copper-twine--123.png"
        );
        assert_eq!(
            learned_item_path("copper-twine--123.png").as_deref(),
            Some("/items/copper-twine")
        );
    }

    #[test]
    fn inbox_keeps_each_unknown_icon_once_and_moves_on_label_ignore_unlearn() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ho-learn-{unique}"));
        let mut store = LearnStore::new(&dir);
        let a = store.add_unknown(&make_icon_png("bar", 0)).unwrap();
        assert!(store.add_unknown(&make_icon_png("bar", 20)).is_none());
        let b = store.add_unknown(&make_icon_png("blob", 0)).unwrap();
        let mut expected = vec![a.clone(), b.clone()];
        expected.sort();
        assert_eq!(store.inbox(), expected);

        let learned = store.label(&a, "/items/rusty-bucket").unwrap();
        assert_eq!(
            learned_item_path(&learned).as_deref(),
            Some("/items/rusty-bucket")
        );
        store.ignore(&b).unwrap();
        assert!(store.inbox().is_empty());
        assert!(store.add_unknown(&make_icon_png("blob", 0)).is_none());
        assert!(store.add_unknown(&make_icon_png("bar", 0)).is_none());

        store.unlearn(&learned).unwrap();
        assert!(store.learned().is_empty());
        assert_eq!(store.inbox().len(), 1);
        assert!(store.label("../x.png", "/items/a").is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn augment_learned_adds_taught_icons_to_the_index() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ho-augment-{unique}"));
        let mut store = LearnStore::new(&dir);
        let file = store.add_unknown(&make_icon_png("bar", 0)).unwrap();
        let learned = store.label(&file, "/items/auster").unwrap();
        assert!(learned.starts_with("auster--"));

        let mut index = IconIndex::default();
        augment_learned(&mut index, &dir);
        assert_eq!(index.icons.len(), 1);
        let icon = &index.icons[0];
        assert_eq!(icon.image, format!("learned/{learned}"));
        assert_eq!(icon.items[0].path, "/items/auster");
        // A fresh store instance (as after an app restart) sees it too.
        let mut index2 = IconIndex::default();
        augment_learned(&mut index2, &dir);
        assert_eq!(index2.icons.len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn suggestions_persist_and_clear_on_label() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ho-suggest-{unique}"));
        let mut store = LearnStore::new(&dir);
        let file = store.add_unknown(&make_icon_png("bar", 0)).unwrap();
        store.set_suggestion(&file, "/items/auster");
        // Fresh instance (restart) reloads it; dedupe finds the same file.
        let mut store2 = LearnStore::new(&dir);
        assert_eq!(store2.suggestion(&file).as_deref(), Some("/items/auster"));
        assert_eq!(
            store2.known_file_for(&make_icon_png("bar", 0)).as_deref(),
            Some(file.as_str())
        );
        store2.label(&file, "/items/auster").unwrap();
        assert_eq!(store2.suggestion(&file), None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pending_suggestions_accept_and_deny() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ho-pending-sugg-{unique}"));
        let mut store = LearnStore::new(&dir);
        let a = store.add_unknown(&make_icon_png("bar", 0)).unwrap();
        let b = store.add_unknown(&make_icon_png("blob", 0)).unwrap();
        store.set_suggestion(&a, "/items/auster");
        store.set_suggestion(&b, "/items/bolero");

        // Fresh instance (Teach tab): both pendings listed.
        let mut store2 = LearnStore::new(&dir);
        let mut expected = vec![
            (a.clone(), "/items/auster".to_string()),
            (b.clone(), "/items/bolero".to_string()),
        ];
        expected.sort();
        assert_eq!(store2.pending_suggestions(), expected);

        // Dismiss: suggestion cleared, crop stays in the inbox.
        store2.deny_suggestion(&a);
        assert_eq!(store2.suggestion(&a), None);
        assert_eq!(
            store2.pending_suggestions(),
            vec![(b.clone(), "/items/bolero".to_string())]
        );
        assert!(store2.inbox().contains(&a));

        // One-click accept (Teach tab Confirm): label with the
        // suggested path moves the crop to learned and clears it.
        let learned = store2.label(&b, "/items/bolero").unwrap();
        assert_eq!(
            learned_item_path(&learned).as_deref(),
            Some("/items/bolero")
        );
        assert!(store2.pending_suggestions().is_empty());
        assert!(store2.learned().contains(&learned));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_inbox_discards_stale_crops_and_frees_fingerprints() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ho-prune-{unique}"));
        let mut store = LearnStore::new(&dir);
        let fresh = store.add_unknown(&make_icon_png("bar", 0)).unwrap();
        // A stale crop (timestamp prefix near epoch) with a different icon.
        let stale_png = make_icon_png("blob", 0);
        fs::create_dir_all(&store.dirs.inbox).unwrap();
        fs::write(store.dirs.inbox.join("1000-00ff.png"), &stale_png).unwrap();

        // Fresh store instance (as at app start) prunes the stale file.
        let mut store2 = LearnStore::new(&dir);
        assert_eq!(store2.prune_inbox(INBOX_MAX_AGE), 1);
        assert_eq!(store2.inbox(), vec![fresh.clone()]);
        // Its fingerprint is freed: the same icon can be collected again.
        assert!(store2.add_unknown(&stale_png).is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn label_dedupes_against_existing_learned_and_cleanup_collapses_variants() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ho-dedup-{unique}"));
        let mut store = LearnStore::new(&dir);
        let bar = make_icon_png("bar", 0);
        let blob = make_icon_png("blob", 0);
        // Pre-existing learned entries: two identical bar variants and
        // one dissimilar blob, all taught as bronze-key.
        fs::create_dir_all(&store.dirs.learned).unwrap();
        fs::create_dir_all(&store.dirs.inbox).unwrap();
        fs::write(store.dirs.learned.join("bronze-key--100.png"), &bar).unwrap();
        fs::write(store.dirs.learned.join("bronze-key--200.png"), &bar).unwrap();
        fs::write(store.dirs.learned.join("bronze-key--300.png"), &blob).unwrap();

        assert_eq!(store.learned_duplicate_count(), 1);
        assert_eq!(store.dedup_learned(), 1);
        let kept = store.learned();
        assert_eq!(kept.len(), 2);
        assert!(kept.contains(&"bronze-key--300.png".to_string()));

        // Labelling another identical variant returns the existing
        // learned file instead of accumulating a new one.
        fs::write(store.dirs.inbox.join("1750000000000-0007.png"), &bar).unwrap();
        let mut store2 = LearnStore::new(&dir);
        let result = store2
            .label("1750000000000-0007.png", "/items/bronze-key")
            .unwrap();
        assert!(kept.contains(&result));
        assert_eq!(store2.learned().len(), 2);
        assert!(store2.inbox().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
