// Build-time tool: augment data/icon-index.json with icons from the
// HungerMine game-data export (../HungerMine/data), for items the
// existing index does not cover yet. HungerMine's items.json already
// carries the join (item slug/name + icon texture) and icons.json
// maps texture -> PNG under icons/, so no FModel props dump is
// needed (unlike build_icon_index, which remains for raw dumps).
//
// Fingerprints use the same recipe as build_icon_index: centre-square
// crop for wide textures, alpha-composited onto black, then the
// recogniser's own fingerprint(). Texture PNGs are also copied into
// the data dir's icons/ folder so marker thumbnails resolve.
//
// Usage:
//   cargo run --release --example build_mine_icon_index -- \
//     [--mine-dir ../HungerMine/data] [--data <data-dir>] [--dry-run] \
//     [--all]   (also add textures for items already covered;
//                duplicates are harmless to margin but slow matching)
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
};

use hunger_overlay_native::vision::{
    icon_index::{encode_icon, EncodedIconIndex},
    image::Frame,
};
use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineItem {
    slug: String,
    name: String,
    icon: Option<MineIcon>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct MineIcon {
    texture: Option<String>,
}

fn fingerprint_texture(file: &Path) -> Option<hunger_overlay_native::vision::icon_index::Fingerprint> {
    let img = image::open(file).ok()?;
    let (w, h) = (img.width(), img.height());
    let cropped = if w > h {
        img.crop_imm((w - h) / 2, 0, h, h)
    } else if h > w {
        img.crop_imm(0, (h - w) / 2, w, w)
    } else {
        img
    };
    // FModel exports carry (255,255,255,0) in transparent texels;
    // composite onto black like build_icon_index does.
    let mut rgba = cropped.to_rgba8();
    for px in rgba.pixels_mut() {
        let a = px[3] as f32 / 255.0;
        px[0] = (px[0] as f32 * a).round() as u8;
        px[1] = (px[1] as f32 * a).round() as u8;
        px[2] = (px[2] as f32 * a).round() as u8;
        px[3] = 255;
    }
    Some(hunger_overlay_native::vision::icon_index::fingerprint(&Frame::new(
        rgba.as_raw(),
        rgba.width() as usize,
        rgba.height() as usize,
    )))
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut mine_dir = PathBuf::from("../HungerMine/data");
    let mut data_dir: Option<PathBuf> = None;
    let (mut dry_run, mut all) = (false, false);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--mine-dir" => mine_dir = PathBuf::from(&args[i + 1]),
            "--data" => data_dir = Some(PathBuf::from(&args[i + 1])),
            "--dry-run" => dry_run = true,
            "--all" => all = true,
            other => {
                eprintln!("unknown arg {other}");
                std::process::exit(2);
            }
        }
        i += if matches!(args[i].as_str(), "--mine-dir" | "--data") { 2 } else { 1 };
    }
    let data_dir = data_dir.unwrap_or_else(hunger_overlay_native::data_dir::resolve_data_dir);
    println!("mine dir: {}", mine_dir.display());
    println!("data dir: {}", data_dir.display());

    let items: Vec<MineItem> =
        serde_json::from_str(&fs::read_to_string(mine_dir.join("items.json")).expect("read items.json"))
            .expect("parse items.json");
    let icons_map: HashMap<String, String> =
        serde_json::from_str(&fs::read_to_string(mine_dir.join("icons.json")).unwrap_or_else(|_| "{}".into()))
            .unwrap_or_default();

    let index_path = data_dir.join("icon-index.json");
    let mut encoded: EncodedIconIndex =
        serde_json::from_str(&fs::read_to_string(&index_path).expect("read icon-index.json"))
            .expect("parse icon-index.json");
    let covered: HashSet<String> = encoded
        .icons
        .iter()
        .flat_map(|ic| ic.items.iter().map(|it| it.path.clone()))
        .collect();
    // Coverage by display name too: HungerMine slugs differ from
    // legacy slugs for apostrophe items ("muriels-box" vs
    // "muriel-s-box"), and adding a second fingerprint for the same
    // item creates margin-0 ties that reject every match.
    let covered_names: HashSet<String> = encoded
        .icons
        .iter()
        .flat_map(|ic| ic.items.iter().map(|it| it.title.to_lowercase()))
        .collect();
    println!("existing icons: {}, covered items: {}", encoded.icons.len(), covered.len());

    // Group uncovered items by texture.
    let mut by_texture: BTreeMap<String, Vec<hunger_overlay_native::vision::matching::IconItemRef>> =
        BTreeMap::new();
    let (mut considered, mut no_texture) = (0usize, 0usize);
    for it in &items {
        let path = format!("/items/{}", hunger_overlay_native::mine_db::legacy_slug(&it.name));
        if !all
            && (covered.contains(&path)
                || covered.contains(&format!("/items/{}", it.slug))
                || covered_names.contains(&it.name.to_lowercase()))
        {
            continue;
        }
        considered += 1;
        let Some(tex) = it.icon.as_ref().and_then(|ic| ic.texture.as_deref()) else {
            no_texture += 1;
            continue;
        };
        by_texture
            .entry(tex.to_string())
            .or_default()
            .push(hunger_overlay_native::vision::matching::IconItemRef {
                path,
                title: it.name.clone(),
            });
    }
    println!("candidate items: {considered} ({no_texture} without texture) in {} textures", by_texture.len());

    let icons_dir = data_dir.join("icons");
    // Fingerprints already in the index (identical vec+w): adding
    // them again only creates margin-0 ties.
    let mut known_fps: HashSet<(String, String)> = encoded
        .icons
        .iter()
        .map(|ic| (ic.vec.clone(), ic.w.clone()))
        .collect();
    let mut added = 0usize;
    let mut added_items = 0usize;
    for (tex, mut refs) in by_texture {
        refs.sort_by(|a, b| a.path.cmp(&b.path));
        refs.dedup_by(|a, b| a.path == b.path);
        let rel = icons_map
            .get(&tex)
            .cloned()
            .unwrap_or_else(|| format!("icons/{tex}.png"));
        let file = mine_dir.join(&rel);
        if !file.exists() {
            println!("  UNRESOLVED {tex}: missing {}", file.display());
            continue;
        }
        let Some(fp) = fingerprint_texture(&file) else {
            println!("  UNRESOLVED {tex}: cannot fingerprint {}", file.display());
            continue;
        };
        let probe = encode_icon(rel.clone(), refs.clone(), &fp);
        if !known_fps.insert((probe.vec.clone(), probe.w.clone())) {
            continue;
        }
        if !dry_run {
            let dst = data_dir.join(&rel);
            if !dst.exists() {
                if let Some(parent) = dst.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                if fs::copy(&file, &dst).is_err() {
                    println!("  WARN could not copy {} -> {}", file.display(), dst.display());
                }
            }
            let _ = &icons_dir;
        }
        added_items += refs.len();
        added += 1;
        encoded.icons.push(encode_icon(rel, refs, &fp));
    }
    println!("new icons: {added} covering {added_items} items");

    if dry_run {
        println!("dry-run: index not written ({} icons total would be {})", encoded.icons.len() - added, encoded.icons.len());
        return;
    }
    let bak = index_path.with_extension("json.pre-mine-bak");
    if !bak.exists() {
        let _ = fs::copy(&index_path, &bak);
        println!("backup: {}", bak.display());
    }
    let out = serde_json::to_string_pretty(&encoded).expect("serialise index");
    fs::write(&index_path, out).expect("write icon-index.json");
    println!("wrote {} ({} icons)", index_path.display(), encoded.icons.len());
}
