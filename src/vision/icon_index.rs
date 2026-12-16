// Icon index loading/encoding and teaching store (inbox / learned / ignored).
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::{Deserialize, Serialize};

use super::{
    image::{sample_box, Frame},
    matching::{icon_weights, score, IconItemRef, PreparedIcon, N},
};

pub const INDEX_VERSION: u32 = 1;
pub const SAME: f64 = 0.93;
const INBOX_MAX: usize = 400;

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
    item_path.strip_prefix("/items/").unwrap_or(item_path)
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
    counter: u64,
}

impl LearnStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dirs: icon_dirs(data_dir),
            prints: None,
            counter: 0,
        }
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

    pub fn learned(&self) -> Vec<String> {
        list_pngs(&self.dirs.learned)
    }

    pub fn add_unknown(&mut self, png: &[u8]) -> Option<String> {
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
        Ok(dst_name)
    }

    pub fn label(&mut self, file: &str, item_path: &str) -> io::Result<String> {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let dst = learned_file(item_path, now_ms);
        self.move_file(file, "learned", dst)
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
}
