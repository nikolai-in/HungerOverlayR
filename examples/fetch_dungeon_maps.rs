// Packaging-time tool: snapshot the hunger-maps.com dungeon charts
// and their community POIs into a data dir, for bundling in the
// hunger-overlay-data.zip seed (see README "Releasing").
//
// The site's dungeon charts are composites (dungeon geometry rendered
// over the overworld map) that the game itself does not ship, and its
// POIs are community-placed loot spots. Both are public, unauthenticated
// reads today:
//   chart: https://www.hunger-maps.com/maps/<slug>.v<N>.webp (3072px,
//          logical 4096 space — same as every other map's markers)
//   pois:  https://www.hunger-maps.com/api/pois?mapId=<slug>
// The chart version suffix is scraped from the map page's preload
// script, falling back to the versions below.
//
// Writes, under the data dir:
//   images/<sha1("/media/maps/<slug>.webp")>.webp   (hashed image store)
//   maps/dungeons.json                              (sidecar map list)
//   maps/pois/<slug>.json                           (POI snapshot)
// The overlay loads these if present and ignores them otherwise.
//
// Attribution: charts and POIs are Warhogy's community work
// (hunger-maps.com); keep the source field in dungeons.json.
//
// Usage:
//   cargo run --release --example fetch_dungeon_maps -- [--data <data-dir>]
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use hunger_overlay_native::{image_path::image_file, platform};

const SITE: &str = "https://www.hunger-maps.com";

/// slug, display name, parent overworld slug, fallback chart version.
const DUNGEONS: [(&str, &str, &str, &str); 3] = [
    ("the-undercroft", "The Undercroft", "sarlat-farm", "v1"),
    ("jacques-folly", "Jacques Folly", "jacques-bridge", "v1"),
    ("the-pit", "The Pit", "sombre-forest", "v2"),
];

fn curl_get(url: &str) -> Result<Vec<u8>, String> {
    let out = platform::curl_output(&["-sL", "--fail", url])
        .map_err(|e| format!("couldn't run curl: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(format!("GET {url} failed ({})", out.status))
    }
}

fn curl_download(url: &str, dest: &Path) -> Result<(), String> {
    let status = platform::curl_command(&["-sL", "--fail", "-o"])
        .arg(dest)
        .arg(url)
        .status()
        .map_err(|e| format!("couldn't run curl: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("download {url} failed ({status})"))
    }
}

/// Current versioned chart filename for a slug, scraped from the map
/// page's chart preload table (`["<slug>","/maps/<slug>.v<N>.webp",…]`),
/// falling back to the known version.
fn chart_file(slug: &str, fallback_version: &str) -> String {
    let fallback = format!("{slug}.{fallback_version}.webp");
    let Ok(bytes) = curl_get(&format!("{SITE}/?map={slug}")) else {
        return fallback;
    };
    let html = String::from_utf8_lossy(&bytes);
    let needle = format!("\"{slug}\",\"/maps/");
    let Some(start) = html.find(&needle) else {
        return fallback;
    };
    let rest = &html[start + needle.len()..];
    let Some(end) = rest.find('"') else {
        return fallback;
    };
    let file = &rest[..end];
    if file.starts_with(slug) && file.ends_with(".webp") {
        file.to_string()
    } else {
        fallback
    }
}

/// Scrape the route-stop JSON embedded in the map page chunk
/// (`JSON.parse('{"J":[ … ]}')`) into a slug -> route map.
fn fetch_routes() -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let home = String::from_utf8_lossy(&curl_get(&format!("{SITE}/"))?).into_owned();
    let marker = "chunks/app/page-";
    let start = home
        .find(marker)
        .ok_or("page chunk not found on homepage")?;
    let rest = &home[start + marker.len()..];
    let end = rest.find(".js").ok_or("page chunk name unterminated")?;
    let chunk = format!("{SITE}/_next/static/chunks/app/page-{}.js", &rest[..end]);
    let js = String::from_utf8_lossy(&curl_get(&chunk)?).into_owned();
    let arr_marker = "\"J\":[";
    let arr_start = js
        .find(arr_marker)
        .ok_or("routes blob not found in page chunk")?
        + arr_marker.len();
    let bytes = js.as_bytes();
    let mut depth = 1i32;
    let mut in_str = false;
    let mut esc = false;
    let mut i = arr_start;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if esc {
            esc = false;
        } else if c == '\\' && in_str {
            esc = true;
        } else if c == '"' {
            in_str = !in_str;
        } else if !in_str {
            match c {
                '[' | '{' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                '}' => depth -= 1,
                _ => {}
            }
        }
        i += 1;
    }
    if i >= bytes.len() {
        return Err("routes blob unterminated".to_string());
    }
    let arr: serde_json::Value =
        serde_json::from_slice(&bytes[arr_start - 1..=i]).map_err(|e| e.to_string())?;
    let mut out = serde_json::Map::new();
    if let Some(routes) = arr.as_array() {
        for r in routes {
            if let Some(id) = r.get("id").and_then(|v| v.as_str()) {
                out.insert(
                    id.to_string(),
                    serde_json::json!({
                        "metres": r.get("metres"),
                        "stops": r.get("stops"),
                    }),
                );
            }
        }
    }
    if out.is_empty() {
        return Err("routes blob had no routes".to_string());
    }
    Ok(out)
}

fn default_data_dir() -> PathBuf {
    if let Ok(dir) = env::var("HUNGER_OVERLAY_DATA") {
        return PathBuf::from(dir);
    }
    let appdata = env::var_os("APPDATA")
        .map(PathBuf::from)
        .expect("APPDATA not set (pass --data)");
    appdata.join("hunger-overlay-r").join("data")
}

fn main() -> ExitCode {
    let mut data_dir: Option<PathBuf> = None;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data" => data_dir = args.next().map(PathBuf::from),
            "-h" | "--help" => {
                println!("usage: fetch_dungeon_maps [--data <data-dir>]");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown argument: {other}");
                return ExitCode::FAILURE;
            }
        }
    }
    let data_dir = data_dir.unwrap_or_else(default_data_dir);
    let images_dir = data_dir.join("images");
    let maps_dir = data_dir.join("maps");
    let pois_dir = maps_dir.join("pois");
    for d in [&images_dir, &pois_dir] {
        if let Err(e) = fs::create_dir_all(d) {
            eprintln!("couldn't create {}: {e}", d.display());
            return ExitCode::FAILURE;
        }
    }

    let mut defs = Vec::new();
    let mut failed = false;
    for (slug, name, parent, version) in DUNGEONS {
        let file = chart_file(slug, version);
        let chart_url = format!("{SITE}/maps/{file}");
        let site_path = format!("/media/maps/{slug}.webp");
        let dest = image_file(&images_dir, &site_path);
        match curl_download(&chart_url, &dest) {
            Ok(()) => {
                let size = fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                println!("{slug}: chart {file} -> {} ({size} bytes)", dest.display());
            }
            Err(e) => {
                eprintln!("{slug}: chart download failed: {e}");
                failed = true;
                continue;
            }
        }
        match curl_get(&format!("{SITE}/api/pois?mapId={slug}")) {
            Ok(bytes) => {
                let parsed: Result<serde_json::Value, _> = serde_json::from_slice(&bytes);
                let count = parsed
                    .as_ref()
                    .ok()
                    .and_then(|v| v.get("pois"))
                    .and_then(|p| p.as_array())
                    .map(|a| a.len());
                match count {
                    Some(n) if n > 0 => {
                        let dest = pois_dir.join(format!("{slug}.json"));
                        match fs::write(&dest, &bytes) {
                            Ok(()) => println!("{slug}: {n} POIs -> {}", dest.display()),
                            Err(e) => {
                                eprintln!("{slug}: couldn't write POIs: {e}");
                                failed = true;
                                continue;
                            }
                        }
                    }
                    _ => {
                        eprintln!("{slug}: POI response had no pois array");
                        failed = true;
                        continue;
                    }
                }
            }
            Err(e) => {
                eprintln!("{slug}: POI download failed: {e}");
                failed = true;
                continue;
            }
        }
        defs.push(serde_json::json!({
            "slug": slug,
            "name": name,
            "parent": parent,
            "w": 4096,
            "h": 4096,
            "image": site_path,
            "source": format!("{SITE}/?map={slug}"),
        }));
    }

    // Routes (door/key stops) are embedded as a JSON blob in the map
    // page chunk; scrape and snapshot them next to the sidecar.
    match fetch_routes() {
        Ok(routes) => {
            let out = maps_dir.join("routes.json");
            let body = serde_json::to_string_pretty(&routes).expect("serialisable");
            match fs::write(&out, body) {
                Ok(()) => println!("routes -> {} ({} routes)", out.display(), routes.len()),
                Err(e) => eprintln!("couldn't write {}: {e}", out.display()),
            }
        }
        Err(e) => eprintln!("routes scrape skipped: {e}"),
    }

    if defs.is_empty() {
        eprintln!("no dungeon maps fetched; leaving data dir untouched");
        return ExitCode::FAILURE;
    }
    let out = maps_dir.join("dungeons.json");
    let body = serde_json::to_string_pretty(&defs).expect("serialisable");
    if let Err(e) = fs::write(&out, body) {
        eprintln!("couldn't write {}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    println!("wrote {} ({} dungeons)", out.display(), defs.len());
    println!("attribution: charts/POIs by hunger-maps.com (Warhogy) — keep the source field.");
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
