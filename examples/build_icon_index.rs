// Build-time tool: augment data/icon-index.json with icons exported from
// the game itself, for items whose site picture is a 3D render (weapons,
// armour, bags, ...) and which are therefore missing from the upstream
// index. Also writes data/gathering-nodes.json (resource-node level /
// spawn-chance / quantity sidecar for quest-marker pins).
//
// Input is a local FModel dump (see HungerDumped): properties exports of
// Data/Inventory/Definitions (+ the SmartBrushes/ResourceNode DataTables)
// and converted PNG exports of the item textures. Join chain:
// db item -> definition (render filename stem, else slugified
// DisplayName) -> BrushSetID -> SmartBrushes row -> texture PNG.
// Fingerprints are computed with the same code the recogniser uses
// (fingerprint_png over a centre-square crop for wide weapon textures,
// matching icon_box sampling and the Teach crops).
//
// Usage:
//   cargo run --release --example build_icon_index -- \
//     --props <fmodel-properties-export-dir> [--props <dir> ...] \
//     --textures <fmodel-converted-export-dir> [--textures <dir> ...] \
//     [--data <data-dir>] [--dry-run] [--verify] [--no-gathering]
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    env, fs,
    path::{Path, PathBuf},
};

use hunger_overlay_native::{
    db::Database,
    image_path::image_file,
    vision::{
        icon_index::{encode_icon, EncodedIconIndex},
        image::Frame,
        matching::{icon_box, match_cell, CellMatch, IconItemRef, PreparedIcon},
        recognise::accepted,
    },
};

fn walk_json(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk_json(&p, out);
        } else if p.extension().is_some_and(|x| x == "json") {
            out.push(p);
        }
    }
}

fn slugify(name: &str) -> String {
    let translit = |c: char| -> Option<&'static str> {
        Some(match c {
            'à' | 'á' | 'â' | 'ä' => "a",
            'è' | 'é' | 'ê' | 'ë' => "e",
            'ì' | 'í' | 'î' | 'ï' => "i",
            'ò' | 'ó' | 'ô' | 'ö' => "o",
            'ù' | 'ú' | 'û' | 'ü' => "u",
            'ý' | 'ÿ' => "y",
            'ñ' => "n",
            'ç' => "c",
            'ß' => "ss",
            'æ' => "ae",
            'œ' => "oe",
            _ => return None,
        })
    };
    let name = name.replace('&', " and ");
    let mut out = String::new();
    for c in name.chars() {
        for lc in c.to_lowercase() {
            if let Some(r) = translit(lc) {
                out.push_str(r);
            } else if lc.is_ascii_alphanumeric() {
                out.push(lc);
            } else if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
        }
    }
    out.trim_matches('-').to_string()
}

struct DefInfo {
    name: String,
    brush: Option<String>,
}

struct Group {
    texture_base: String,
    texture_file: PathBuf,
    items: Vec<IconItemRef>,
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut props_dirs: Vec<PathBuf> = Vec::new();
    let mut tex_dirs: Vec<PathBuf> = Vec::new();
    let mut data_dir: Option<PathBuf> = None;
    let (mut dry_run, mut verify, mut no_gathering) = (false, false, false);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--props" => props_dirs.push(PathBuf::from(&args[i + 1])),
            "--textures" => tex_dirs.push(PathBuf::from(&args[i + 1])),
            "--data" => data_dir = Some(PathBuf::from(&args[i + 1])),
            "--out-index" => data_dir = data_dir.or_else(|| {
                Path::new(&args[i + 1])
                    .parent()
                    .map(|p| p.to_path_buf())
            }),
            "--dry-run" => dry_run = true,
            "--verify" => verify = true,
            "--no-gathering" => no_gathering = true,
            other => {
                if i == 0 && !other.starts_with("--") {
                    props_dirs.push(PathBuf::from(other));
                } else {
                    eprintln!("unknown arg {other}");
                    std::process::exit(2);
                }
            }
        }
        i += if matches!(args[i].as_str(), "--props" | "--textures" | "--data" | "--out-index") {
            2
        } else {
            1
        };
    }
    if props_dirs.is_empty() || tex_dirs.is_empty() {
        eprintln!("need at least one --props and one --textures dir");
        std::process::exit(2);
    }
    let data_dir = data_dir.unwrap_or_else(hunger_overlay_native::data_dir::resolve_data_dir);
    println!("data dir: {}", data_dir.display());

    // ---- parse FModel properties exports ----
    let mut defs: HashMap<String, DefInfo> = HashMap::new();
    let mut brush_tex: HashMap<String, String> = HashMap::new();
    let mut node_rows: Option<serde_json::Value> = None;
    let mut json_files = Vec::new();
    for d in &props_dirs {
        walk_json(d, &mut json_files);
    }
    let mut skipped = 0usize;
    for f in &json_files {
        let stem = f.file_stem().unwrap().to_string_lossy().to_string();
        let Ok(text) = fs::read_to_string(f) else {
            skipped += 1;
            continue;
        };
        let Ok(data) = serde_json::from_str::<serde_json::Value>(&text) else {
            skipped += 1;
            continue;
        };
        let Some(obj) = data.as_array().and_then(|a| a.first()) else {
            continue;
        };
        let obj_name = obj["Name"].as_str().unwrap_or("");
        if obj_name.starts_with("DT_SmartBrushes_") {
            if let Some(rows) = obj["Rows"].as_object() {
                for (key, row) in rows {
                    if let Some(p) = row["Default"]["Default"]["Image"]["AssetPathName"].as_str() {
                        let base = p.rsplit('/').next().unwrap_or(p);
                        brush_tex.insert(key.clone(), base.split('.').next().unwrap_or(base).to_string());
                    }
                }
            }
            continue;
        }
        if obj_name == "DT_ResourceNodeAssets" {
            node_rows = Some(obj["Rows"].clone());
            continue;
        }
        let props = &obj["Properties"];
        let name = props["DisplayName"]["SourceString"]
            .as_str()
            .or_else(|| props["DisplayName"]["LocalizedString"].as_str())
            .unwrap_or("")
            .to_string();
        let brush = props["BrushSetID"]["ItemName"].as_str().map(str::to_string);
        defs.insert(stem, DefInfo { name, brush });
    }
    println!(
        "definitions: {}, brush rows: {}, skipped files: {}",
        defs.len(),
        brush_tex.len(),
        skipped
    );

    // ---- texture files by basename ----
    let mut tex_files: HashMap<String, PathBuf> = HashMap::new();
    let mut pngs = Vec::new();
    fn walk_png(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk_png(&p, out);
            } else if p.extension().is_some_and(|x| x == "png") {
                out.push(p);
            }
        }
    }
    for d in &tex_dirs {
        walk_png(d, &mut pngs);
    }
    for p in pngs {
        let stem = p.file_stem().unwrap().to_string_lossy().to_string();
        tex_files.entry(stem).or_insert(p);
    }
    println!("texture pngs: {}", tex_files.len());

    // ---- db + existing index ----
    let db_path = data_dir.join("db.json");
    let Some(db) = Database::load_from_file(&db_path) else {
        eprintln!("no db.json at {}", db_path.display());
        std::process::exit(1);
    };
    let index_path = data_dir.join("icon-index.json");
    let index_text = fs::read_to_string(&index_path).unwrap_or_else(|e| {
        eprintln!("no icon-index.json at {}: {e}", index_path.display());
        std::process::exit(1);
    });
    let mut encoded: EncodedIconIndex = serde_json::from_str(&index_text).expect("parse icon-index");
    let in_index: BTreeSet<String> = encoded
        .icons
        .iter()
        .flat_map(|ic| ic.items.iter().map(|it| it.path.clone()))
        .collect();

    let mut by_slug: HashMap<String, Vec<String>> = HashMap::new();
    for (stem, d) in &defs {
        if !d.name.is_empty() {
            by_slug.entry(slugify(&d.name)).or_default().push(stem.clone());
        }
    }
    let item_ids: BTreeSet<String> = db
        .records
        .iter()
        .filter(|r| r.section == "items")
        .map(|r| r.id.clone())
        .collect();

    // ---- resolve missing items ----
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    let mut unresolved: Vec<String> = Vec::new();
    let mut missing = 0usize;
    for r in db.records.iter().filter(|r| r.section == "items") {
        let path = format!("/items/{}", r.id);
        if in_index.contains(&path) {
            continue;
        }
        missing += 1;
        // Join 1: render filename stem (/media/renders/ID_X.webp).
        let mut stem: Option<String> = None;
        if let Some(img) = &r.image {
            if let Some(rest) = img.split("/renders/").nth(1) {
                let s = rest.split(['?', '.', '/']).next().unwrap_or("");
                if defs.contains_key(s) {
                    stem = Some(s.to_string());
                }
            }
        }
        // Join 2: slugified display name (unique only).
        if stem.is_none() {
            if let Some(stems) = by_slug.get(&r.id) {
                if stems.len() == 1 {
                    stem = Some(stems[0].clone());
                }
            }
        }
        let Some(stem) = stem else {
            unresolved.push(format!("{}: no definition", r.id));
            continue;
        };
        let Some(brush) = defs[&stem].brush.clone() else {
            unresolved.push(format!("{}: {} has no BrushSetID", r.id, stem));
            continue;
        };
        let Some(tex) = brush_tex.get(&brush) else {
            unresolved.push(format!("{}: brush {brush} not found", r.id));
            continue;
        };
        let Some(file) = tex_files.get(tex) else {
            unresolved.push(format!("{}: texture {tex} not exported", r.id));
            continue;
        };
        groups
            .entry(tex.clone())
            .or_insert_with(|| Group {
                texture_base: tex.clone(),
                texture_file: file.clone(),
                items: Vec::new(),
            })
            .items
            .push(IconItemRef { path, title: r.title.clone() });
    }
    let resolved_items: usize = groups.values().map(|g| g.items.len()).sum();
    println!(
        "missing items: {missing}, resolved: {resolved_items} in {} icons",
        groups.len()
    );
    for u in &unresolved {
        println!("  UNRESOLVED {u}");
    }

    // ---- fingerprints + (unless dry-run) image copies and index append ----
    let images_dir = data_dir.join("images");
    let mut prepared: Vec<PreparedIcon> = Vec::new();
    let mut verify_jobs: Vec<(Group, Vec<f32>, Vec<f32>)> = Vec::new();
    for g in groups.values_mut() {
        g.items.sort_by(|a, b| a.path.cmp(&b.path));
        let Ok(img) = image::open(&g.texture_file) else {
            println!("  UNRESOLVED {}: cannot open {}", g.texture_base, g.texture_file.display());
            continue;
        };
        let (w, h) = (img.width(), img.height());
        let cropped = if w > h {
            img.crop_imm((w - h) / 2, 0, h, h)
        } else if h > w {
            img.crop_imm(0, (h - w) / 2, w, w)
        } else {
            img.clone()
        };
        // FModel exports carry (255,255,255,0) in transparent texels;
        // fingerprinting that white against dark in-game slots destroys
        // the correlation. Composite onto black (constant backgrounds
        // are centred out by the Pearson score, and the ring-median
        // weights then correctly ignore the background).
        let mut rgba = cropped.to_rgba8();
        for px in rgba.pixels_mut() {
            let a = px[3] as f32 / 255.0;
            px[0] = (px[0] as f32 * a).round() as u8;
            px[1] = (px[1] as f32 * a).round() as u8;
            px[2] = (px[2] as f32 * a).round() as u8;
            px[3] = 255;
        }
        let fp = hunger_overlay_native::vision::icon_index::fingerprint(&Frame::new(
            rgba.as_raw(),
            rgba.width() as usize,
            rgba.height() as usize,
        ));
        let site_path = format!("/media/items/{}.png", g.texture_base);
        if !dry_run {
            let dst = image_file(&images_dir, &site_path);
            if !dst.exists() {
                if let Some(parent) = dst.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                if fs::copy(&g.texture_file, &dst).is_err() {
                    println!("  WARN could not copy {} -> {}", g.texture_file.display(), dst.display());
                }
            }
        }
        prepared.push(PreparedIcon::new(
            site_path.clone(),
            g.items.clone(),
            fp.vec.clone(),
            fp.w.clone(),
        ));
        verify_jobs.push((Group { texture_base: g.texture_base.clone(), texture_file: g.texture_file.clone(), items: g.items.clone() }, fp.vec.clone(), fp.w.clone()));
        encoded.icons.push(encode_icon(site_path, g.items.clone(), &fp));
    }
    println!("new icons prepared: {}", prepared.len());

    if verify && run_verify(&verify_jobs, &prepared) != 0 {
        eprintln!("verify failed; index not written");
        std::process::exit(1);
    }

    if dry_run {
        println!("dry-run: index not written ({} icons total would be {})", encoded.icons.len() - prepared.len(), encoded.icons.len());
    } else {
        let bak = index_path.with_extension("json.pre-dump-bak");
        if !bak.exists() {
            let _ = fs::copy(&index_path, &bak);
            println!("backup: {}", bak.display());
        }
        let out = serde_json::to_string_pretty(&encoded).expect("serialise index");
        fs::write(&index_path, out).expect("write icon-index.json");
        println!("wrote {} ({} icons)", index_path.display(), encoded.icons.len());
    }

    // ---- gathering-nodes sidecar ----
    if !no_gathering {
        if let Some(rows) = &node_rows {
            let mut sidecar: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
            if let Some(rows) = rows.as_object() {
                for (rowkey, row) in rows {
                    let item_obj = row["Item"]["ObjectPath"].as_str().unwrap_or("");
                    let stem = item_obj.rsplit('/').next().unwrap_or("").split('.').next().unwrap_or("");
                    let Some(def) = defs.get(stem) else { continue };
                    let slug = slugify(&def.name);
                    if !item_ids.contains(&slug) {
                        continue;
                    }
                    let prof = match rowkey.split('.').nth(1) {
                        Some("Con") => "Conservator",
                        Some("Nat") => "Naturalist",
                        Some("Scav") => "Scavenger",
                        Some("Herb") => "Naturalist",
                        Some(other) => other,
                        None => "?",
                    };
                    let q = &row["Quantities"];
                    sidecar.entry(slug).or_default().push(serde_json::json!({
                        "node": rowkey,
                        "profession": prof,
                        "required_level": row["RequiredLevel"],
                        "chance_pct": row["ChanceToSpawn"],
                        "qty_min": q["X"],
                        "qty_max": q["Y"],
                    }));
                }
            }
            for v in sidecar.values_mut() {
                v.sort_by_key(|e| e["required_level"].as_i64().unwrap_or(i64::MAX));
            }
            println!("gathering sidecar: {} item slugs", sidecar.len());
            if !dry_run {
                let p = data_dir.join("gathering-nodes.json");
                fs::write(&p, serde_json::to_string_pretty(&sidecar).expect("serialise sidecar"))
                    .expect("write gathering-nodes.json");
                println!("wrote {}", p.display());
            }
        } else {
            println!("no DT_ResourceNodeAssets in props exports; skipping gathering sidecar");
        }
    }
}

fn run_verify(jobs: &[(Group, Vec<f32>, Vec<f32>)], prepared: &[PreparedIcon]) -> u32 {
    let mut failed = 0u32;
    let mut min_margin = f64::MAX;
    let mut min_score = f64::MAX;
    let mut margins: Vec<(f64, f64, String)> = Vec::new();
    for (g, _, _) in jobs {
        let Ok(img) = image::open(&g.texture_file) else { continue };
        let wide = img.width() > img.height();
        let (fw, fh) = (480usize, 480usize);
        let mut frame_data = vec![0u8; fw * fh * 4];
        for px in frame_data.as_chunks_mut::<4>().0 {
            px[0] = 24;
            px[1] = 21;
            px[2] = 17;
            px[3] = 255;
        }
        let cell = if wide {
            hunger_overlay_native::vision::grid::Cell { x: 120, y: 180, w: 240, h: 120, wide: true }
        } else {
            hunger_overlay_native::vision::grid::Cell { x: 180, y: 180, w: 120, h: 120, wide: false }
        };
        let resized = if wide {
            img.resize_exact(240, 120, image::imageops::FilterType::Triangle).to_rgba8()
        } else {
            let b = icon_box(cell, 0.0, 0.0, 1.0);
            let s = b.s.round() as u32;
            img.resize_exact(s, s, image::imageops::FilterType::Triangle).to_rgba8()
        };
        let (dx, dy) = if wide {
            (cell.x as u32, cell.y as u32)
        } else {
            let b = icon_box(cell, 0.0, 0.0, 1.0);
            (b.x.round() as u32, b.y.round() as u32)
        };
        for (ry, row) in resized.rows().enumerate() {
            for (rx, px) in row.enumerate() {
                let x = dx as usize + rx;
                let y = dy as usize + ry;
                if x >= fw || y >= fh {
                    continue;
                }
                let a = px[3] as f32 / 255.0;
                let o = (y * fw + x) * 4;
                for c in 0..3 {
                    frame_data[o + c] = (px[c] as f32 * a + frame_data[o + c] as f32 * (1.0 - a)).round() as u8;
                }
                frame_data[o + 3] = 255;
            }
        }
        let frame = Frame::new(&frame_data, fw, fh);
        match match_cell(&frame, cell, prepared, 12) {
            CellMatch::Matched { best, score, margin, .. } => {
                let ok = accepted(score, margin)
                    && prepared[best].items.iter().any(|it| g.items.iter().any(|w| w.path == it.path));
                min_margin = min_margin.min(margin);
                min_score = min_score.min(score);
                margins.push((margin, score, g.texture_base.clone()));
                if !ok {
                    failed += 1;
                    println!(
                        "VERIFY FAIL {} ({:?}) -> {} score={score:.3} margin={margin:.3}",
                        g.texture_base,
                        g.items.iter().map(|i| &i.path).collect::<Vec<_>>(),
                        prepared[best].image
                    );
                }
            }
            CellMatch::Empty => {
                failed += 1;
                println!("VERIFY EMPTY {} ({:?})", g.texture_base, g.items.iter().map(|i| &i.path).collect::<Vec<_>>());
            }
        }
    }
    println!(
        "verify: {} checked, {failed} failed, min score {min_score:.3}, min margin {min_margin:.3}",
        jobs.len()
    );
    margins.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal));
    for (m, s, t) in margins.iter().take(8) {
        println!("  margin {m:.3} score {s:.3} {t}");
    }
    if failed > 0 { 1 } else { 0 }
}
