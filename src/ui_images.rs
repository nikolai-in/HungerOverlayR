// Lazy egui texture cache for images shipped in the original app's data/images directory.
// Thumbnail decode/resize runs on a small background pool: decoding a
// gallery of icons synchronously on the UI thread froze the overlay for
// seconds on first visit to a tab (measured ~9s for 88 icons in debug).
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::SystemTime,
};

use egui::{
    Color32, Rect, TextureFilter, TextureHandle, TextureId, TextureOptions, TextureWrapMode,
};

use crate::image_path::resolve_image_file;

type ThumbnailJob = (String, PathBuf, u32, bool);
type ThumbnailResult = (String, Option<(Vec<u8>, u32, u32, (f32, f32))>);

const LOADER_THREADS: usize = 4;

/// Uploaded thumbnails keep mipmaps (the 4096px map is minified hard at
/// small window sizes; plain bilinear without mips turns it to mush).
fn texture_options() -> TextureOptions {
    TextureOptions {
        magnification: TextureFilter::Linear,
        minification: TextureFilter::Linear,
        wrap_mode: TextureWrapMode::ClampToEdge,
        mipmap_mode: Some(TextureFilter::Linear),
    }
}

fn color_image(rgba: &[u8], width: u32, height: u32) -> egui::ColorImage {
    let pixels: Vec<Color32> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| Color32::from_rgba_unmultiplied(px[0], px[1], px[2], px[3]))
        .collect();
    egui::ColorImage::new([width as usize, height as usize], pixels)
}

/// Largest rect with `tex_size`'s aspect that fits `within`,
/// centred inside it. For painting aspect-preserved thumbnails
/// into square slots without stretching/offsetting the art.
pub fn fitted_rect(tex_size: egui::Vec2, within: Rect) -> Rect {
    if tex_size.x <= 0.0 || tex_size.y <= 0.0 {
        return within;
    }
    let s = (within.width() / tex_size.x).min(within.height() / tex_size.y);
    Rect::from_center_size(within.center(), tex_size * s)
}

/// Like `fitted_rect`, but shifts the texture so the art's
/// centroid (`centroid` in texture pixels) moves toward
/// `within`'s centre instead of the texture's geometric
/// centre — game icons often draw the item off-centre in
/// their canvas (a flour pile in the lower left, say).
///
/// The shift is capped at an eighth of `within` per axis:
/// full centroid alignment would crop edge-to-edge art at
/// the slot border, while clamping the texture fully inside
/// `within` (the previous behaviour) made the shift exactly
/// zero whenever the texture filled the slot — the common
/// case for square icons in square slots — leaving the art
/// as off-centre as painted geometrically. With the cap the
/// texture may overflow `within` by at most that eighth on
/// one side, so callers must clip when painting.
pub fn fitted_rect_centroid(tex_size: egui::Vec2, centroid: egui::Vec2, within: Rect) -> Rect {
    if tex_size.x <= 0.0 || tex_size.y <= 0.0 {
        return within;
    }
    let s = (within.width() / tex_size.x).min(within.height() / tex_size.y);
    let size = tex_size * s;
    let centred = within.min + (within.size() - size) / 2.0;
    let desired = within.center() - centroid * s;
    let max_shift = within.size() / 8.0;
    let origin = egui::Pos2::new(
        desired.x.clamp(centred.x - max_shift.x, centred.x + max_shift.x),
        desired.y.clamp(centred.y - max_shift.y, centred.y + max_shift.y),
    );
    Rect::from_min_size(origin, size)
}

#[derive(Default)]
pub struct UiImages {
    ids: HashMap<String, TextureHandle>,
    // TextureId -> (pixel size, art centroid in texture pixels).
    sizes: HashMap<TextureId, (egui::Vec2, egui::Vec2)>,
    // Re-uploadable textures (e.g. the live video replay preview), keyed by
    // name, with the generation of the last upload for change detection.
    dynamic: HashMap<String, (TextureHandle, u64)>,
    // Background thumbnail loading state.
    loading: HashSet<String>,
    failed: HashSet<String>,
    load_tx: Option<mpsc::Sender<ThumbnailJob>>,
    loaded_rx: Option<mpsc::Receiver<ThumbnailResult>>,
    /// Finished decode results not yet uploaded (drained from
    /// `loaded_rx` by `poll_results`, uploaded by `drain_loaded`).
    ready: VecDeque<ThumbnailResult>,
    /// HungerMine item slug -> icon relative path, parsed lazily
    /// from `<data>/items.json` (+ `icons.json`), keyed by data dir
    /// with the items.json (len, mtime) it was built from.
    mine_icons: HashMap<PathBuf, (Option<(u64, SystemTime)>, Arc<HashMap<String, String>>)>,
}

/// Parse HungerMine `items.json` (+ `icons.json` texture->path map)
/// into slug -> icon relative path. Keys are inserted under both the
/// HungerMine slug and the legacy-style slug (apostrophe names
/// differ: `muriels-box` vs `muriel-s-box`), so lookups by either
/// DB format's record id hit.
fn parse_mine_item_icons(items_json: &str, icons_json: &str) -> HashMap<String, String> {
    let icons: HashMap<String, String> = serde_json::from_str(icons_json).unwrap_or_default();
    let items: Vec<serde_json::Value> = serde_json::from_str(items_json).unwrap_or_default();
    let mut out = HashMap::new();
    // Duplicate names share both slug styles; keep the canonical
    // variant's icon (same ranking mine_db uses for record slugs)
    // instead of whichever twin comes first/last in the file.
    let mut ranks: HashMap<String, (usize, usize, usize)> = HashMap::new();
    let mut consider = |key: String, rel: String, rank: (usize, usize, usize)| {
        if ranks.get(&key).is_none_or(|&best| rank > best) {
            ranks.insert(key.clone(), rank);
            out.insert(key, rel);
        }
    };
    for it in &items {
        let Some(slug) = it.get("slug").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(tex) = it
            .get("icon")
            .and_then(|i| i.get("texture"))
            .and_then(|v| v.as_str())
        else {
            continue;
        };
        let rel = icons
            .get(tex)
            .cloned()
            .unwrap_or_else(|| format!("icons/{tex}.png"));
        let name = it.get("name").and_then(|v| v.as_str()).unwrap_or_default();
        let id = it.get("id").and_then(|v| v.as_str()).unwrap_or_default();
        let rank = crate::mine_db::item_icon_rank(name, Some(tex), id);
        consider(slug.to_string(), rel.clone(), rank);
        let legacy = crate::mine_db::legacy_slug(name);
        if !legacy.is_empty() {
            consider(legacy, rel, rank);
        }
    }
    out
}

impl UiImages {
    /// Texture for an image, decoded asynchronously: returns `None` until
    /// the background loaders finish (callers should reserve layout space),
    /// then the uploaded texture on a later call.
    pub fn get(
        &mut self,
        ctx: &egui::Context,
        data_dir: &Path,
        site_path: &str,
        max_size: u32,
    ) -> Option<TextureId> {
        let file = resolve_image_file(data_dir, site_path);
        // The data dir is part of the key: after a game-data
        // download switches folders, same-path images must not
        // keep serving the previous folder's textures.
        self.get_file(
            ctx,
            &file,
            max_size,
            &format!("{}|{site_path}#{max_size}", data_dir.display()),
            false,
        )
    }

    fn mine_icon_path(&mut self, data_dir: &Path, slug: &str) -> Option<String> {
        let items_path = data_dir.join("items.json");
        let stamp = std::fs::metadata(&items_path).ok().and_then(|m| {
            m.modified()
                .ok()
                .map(|t| (m.len(), t))
        });
        let fresh = self
            .mine_icons
            .get(data_dir)
            .is_some_and(|(stamp_cached, _)| *stamp_cached == stamp);
        if !fresh {
            let map = match (&stamp, std::fs::read_to_string(&items_path)) {
                (Some(_), Ok(items_json)) => {
                    let icons_json =
                        std::fs::read_to_string(data_dir.join("icons.json")).unwrap_or_default();
                    Arc::new(parse_mine_item_icons(&items_json, &icons_json))
                }
                _ => Arc::new(HashMap::new()),
            };
            self.mine_icons.insert(data_dir.to_path_buf(), (stamp, map));
        }
        self.mine_icons
            .get(data_dir)
            .and_then(|(_, m)| m.get(slug).cloned())
    }

    /// Texture for an item by slug, preferring the HungerMine icon
    /// (`icons/<Texture>.png` via the data dir's `items.json`) over
    /// the record's own image path (which, under the legacy DB, is
    /// the old site picture — a 3D render for weapons/armour). Falls
    /// back to `fallback` (usually `record.image`) while the new
    /// icon is missing on disk.
    pub fn get_item(
        &mut self,
        ctx: &egui::Context,
        data_dir: &Path,
        slug: &str,
        fallback: Option<&str>,
        max_size: u32,
    ) -> Option<TextureId> {
        if let Some(rel) = self.mine_icon_path(data_dir, slug) {
            let file = resolve_image_file(data_dir, &rel);
            if file.exists() {
                return self.get(ctx, data_dir, &rel, max_size);
            }
        }
        fallback.and_then(|f| self.get(ctx, data_dir, f, max_size))
    }

    /// Dungeon-chart cutout variant: same image with the overworld
    /// background made transparent (warm flat dungeon fills kept).
    /// Generated on the background loaders from the chart itself.
    pub fn get_cutout(
        &mut self,
        ctx: &egui::Context,
        data_dir: &Path,
        site_path: &str,
        max_size: u32,
    ) -> Option<TextureId> {
        let file = resolve_image_file(data_dir, site_path);
        self.get_file(
            ctx,
            &file,
            max_size,
            &format!("{}|cutout|{site_path}#{max_size}", data_dir.display()),
            true,
        )
    }

    /// Texture for an arbitrary local image file (e.g. Teach inbox/learned
    /// crops under data/icons), decoded on the same background pool.
    /// `cache_key` should be unique per file+size (the file path works,
    /// but note a replaced file keeps serving the cached texture).
    pub fn get_file(
        &mut self,
        ctx: &egui::Context,
        file: &Path,
        max_size: u32,
        cache_key: &str,
        cutout: bool,
    ) -> Option<TextureId> {
        self.drain_loaded(ctx);
        if let Some(handle) = self.ids.get(cache_key) {
            return Some(handle.id());
        }
        if self.failed.contains(cache_key) || self.loading.contains(cache_key) {
            return None;
        }
        self.spawn_loaders();
        if let Some(tx) = &self.load_tx {
            if tx
                .send((
                    cache_key.to_string(),
                    file.to_path_buf(),
                    max_size.max(1),
                    cutout,
                ))
                .is_ok()
            {
                self.loading.insert(cache_key.to_string());
            }
        }
        None
    }

    /// Whether a thumbnail for this image is still being decoded in the
    /// background (vs. failed/missing), for loading placeholders.
    /// The key must match the one `get` builds (data-dir prefixed).
    pub fn is_pending(&self, data_dir: &Path, site_path: &str, max_size: u32) -> bool {
        self.loading
            .contains(&format!("{}|{site_path}#{max_size}", data_dir.display()))
    }

    pub fn is_pending_cutout(&self, data_dir: &Path, site_path: &str, max_size: u32) -> bool {
        self.loading.contains(&format!(
            "{}|cutout|{site_path}#{max_size}",
            data_dir.display()
        ))
    }

    /// Drain finished decode results into the ready queue; returns how
    /// many arrived. Called from the main loop between frames so a
    /// completed load wakes a repaint (damage tracking would
    /// otherwise sit idle until the next input).
    pub fn poll_results(&mut self) -> usize {
        let Some(rx) = &self.loaded_rx else {
            return 0;
        };
        let mut n = 0;
        while let Ok(result) = rx.try_recv() {
            self.ready.push_back(result);
            n += 1;
        }
        n
    }

    /// Whether any thumbnail load is in flight or awaiting upload.
    /// Keeps the canvas repainting (spinner/placeholders) until the
    /// results are consumed by a draw.
    pub fn has_inflight(&self) -> bool {
        !self.loading.is_empty() || !self.ready.is_empty()
    }

    fn spawn_loaders(&mut self) {
        if self.load_tx.is_some() {
            return;
        }
        let (job_tx, job_rx) = mpsc::channel::<ThumbnailJob>();
        let job_rx = Arc::new(Mutex::new(job_rx));
        let (result_tx, result_rx) = mpsc::channel::<ThumbnailResult>();
        for _ in 0..LOADER_THREADS {
            let job_rx = Arc::clone(&job_rx);
            let result_tx = result_tx.clone();
            let _ = thread::Builder::new()
                .name("hunger-overlay-thumbnail".to_string())
                .spawn(move || {
                    crate::platform::register_thread_name("thumbnails");
                    loop {
                        let job = {
                            let queue = job_rx.lock().unwrap_or_else(|e| e.into_inner());
                            queue.recv()
                        };
                        let Ok((key, file, max_size, cutout)) = job else {
                            break;
                        };
                        let result = image::open(&file).ok().map(|img| {
                            let mut thumb = img.thumbnail(max_size, max_size).to_rgba8();
                            if cutout {
                                dungeon_cutout(&mut thumb);
                            }
                            let (thumb, cx, cy) = trim_to_content(thumb);
                            let (width, height) = thumb.dimensions();
                            (thumb.into_raw(), width, height, (cx, cy))
                        });
                        if result_tx.send((key, result)).is_err() {
                            break;
                        }
                    }
                });
        }
        self.load_tx = Some(job_tx);
        self.loaded_rx = Some(result_rx);
    }

    /// Upload any finished thumbnails and retire their loading markers.
    fn drain_loaded(&mut self, ctx: &egui::Context) {
        self.poll_results();
        while let Some((key, result)) = self.ready.pop_front() {
            match result {
                Some((rgba, width, height, (cx, cy))) => {
                    self.loading.remove(&key);
                    let handle = ctx.load_texture(
                        format!("thumb:{key}"),
                        color_image(&rgba, width, height),
                        texture_options(),
                    );
                    self.sizes.insert(
                        handle.id(),
                        (egui::Vec2::new(width as f32, height as f32), egui::Vec2::new(cx, cy)),
                    );
                    self.ids.insert(key, handle);
                }
                None => {
                    self.loading.remove(&key);
                    self.failed.insert(key);
                }
            }
        }
    }

    /// Upload (or re-upload) an RGBA frame into a named texture, returning
    /// its `TextureId`. `generation` identifies the frame contents: calling
    /// again with the same generation is a no-op returning the cached ID.
    pub fn upsert_dynamic(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        generation: u64,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Option<TextureId> {
        if width == 0
            || height == 0
            || rgba.len()
                < (width as usize)
                    .saturating_mul(height as usize)
                    .saturating_mul(4)
        {
            return None;
        }
        if let Some((handle, uploaded_generation)) = self.dynamic.get(key) {
            if *uploaded_generation == generation {
                return Some(handle.id());
            }
        }
        let needed = (width as usize) * (height as usize) * 4;
        let image = color_image(&rgba[..needed], width, height);
        match self.dynamic.get_mut(key) {
            Some((handle, uploaded_generation)) => {
                handle.set(image, texture_options());
                *uploaded_generation = generation;
                let id = handle.id();
                self.sizes.insert(
                    id,
                    (
                        egui::Vec2::new(width as f32, height as f32),
                        egui::Vec2::new(width as f32 / 2.0, height as f32 / 2.0),
                    ),
                );
                Some(id)
            }
            None => {
                let handle = ctx.load_texture(key, image, texture_options());
                let id = handle.id();
                self.sizes.insert(
                    id,
                    (
                        egui::Vec2::new(width as f32, height as f32),
                        egui::Vec2::new(width as f32 / 2.0, height as f32 / 2.0),
                    ),
                );
                self.dynamic.insert(key.to_string(), (handle, generation));
                Some(id)
            }
        }
    }

    pub fn cached_count(&self) -> usize {
        self.ids.len()
    }

    /// Pixel size of an uploaded texture (for aspect-preserving
    /// fit-and-centre painting into fixed slots).
    pub fn size_of(&self, id: TextureId) -> Option<egui::Vec2> {
        self.sizes.get(&id).map(|(size, _)| *size)
    }

    /// Art centroid of an uploaded texture in texture pixels
    /// (luminance-weighted centre of the visible art).
    pub fn centroid_of(&self, id: TextureId) -> Option<egui::Vec2> {
        self.sizes.get(&id).map(|(_, centroid)| *centroid)
    }
}

/// Crop a thumbnail to the bounding box of its visible art
/// (alpha > 10 and luminance > 16, plus a small pad). Game
/// icons are 128×128 canvases with the item often sitting
/// off-centre (e.g. a diagonal trophy), so centring the raw
/// texture in a slot leaves the art visibly off-centre;
/// trimming first makes fit-and-centre painting align the art.
fn trim_to_content(img: image::RgbaImage) -> (image::RgbaImage, f32, f32) {
    let (w, h) = img.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
    for y in 0..h {
        for x in 0..w {
            let p = img.get_pixel(x, y);
            let lum = (p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8;
            if p[3] > 10 && lum > 16 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    let cropped = if x1 < x0 || y1 < y0 {
        img
    } else {
        let pad = 3;
        let x0 = x0.saturating_sub(pad);
        let y0 = y0.saturating_sub(pad);
        let x1 = (x1 + pad).min(w - 1);
        let y1 = (y1 + pad).min(h - 1);
        if x0 == 0 && y0 == 0 && x1 == w - 1 && y1 == h - 1 {
            img
        } else {
            image::DynamicImage::ImageRgba8(img)
                .crop_imm(x0, y0, x1 - x0 + 1, y1 - y0 + 1)
                .to_rgba8()
        }
    };
    // Luminance-weighted centroid of the visible art (what the
    // eye reads as the picture's centre), in cropped pixels.
    let (mut sx, mut sy, mut sw) = (0f64, 0f64, 0f64);
    for y in 0..cropped.height() {
        for x in 0..cropped.width() {
            let p = cropped.get_pixel(x, y);
            if p[3] <= 10 {
                continue;
            }
            let lum = (p[0] as i32 * 77 + p[1] as i32 * 150 + p[2] as i32 * 29) >> 8;
            // Square the excess so the bright art core (not the
            // faint background glow included in the bbox)
            // drives the centroid.
            let e = (lum - 16).max(0) as f64;
            let wt = e * e;
            sx += x as f64 * wt;
            sy += y as f64 * wt;
            sw += wt;
        }
    }
    let (cx, cy) = if sw > 0.0 {
        ((sx / sw) as f32, (sy / sw) as f32)
    } else {
        (cropped.width() as f32 / 2.0, cropped.height() as f32 / 2.0)
    };
    (cropped, cx, cy)
}

/// Make the overworld background of a dungeon chart transparent,
/// keeping the warm, flat-coloured dungeon fills. Classification:
/// warmth (R−B > 24) and luminance (>105), followed by three 3×3
/// majority passes (≥5 of 9) via an integral image to close the
/// dark wall outlines inside the fills.
fn dungeon_cutout(rgba: &mut image::RgbaImage) {
    let (w, h) = rgba.dimensions();
    let (wu, hu) = (w as usize, h as usize);
    let px: &mut [u8] = rgba.as_mut();
    let mut mask: Vec<u8> = vec![0; wu * hu];
    for y in 0..hu {
        for x in 0..wu {
            let i = (y * wu + x) * 4;
            let (r, g, b) = (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32);
            let lum = 0.299 * r as f64 + 0.587 * g as f64 + 0.114 * b as f64;
            if r - b > 24 && lum > 105.0 {
                mask[y * wu + x] = 1;
            }
        }
    }
    for _ in 0..3 {
        // Integral image of the current mask.
        let mut integral = vec![0u32; (wu + 1) * (hu + 1)];
        for y in 0..hu {
            let mut row = 0u32;
            for x in 0..wu {
                row += mask[y * wu + x] as u32;
                integral[(y + 1) * (wu + 1) + x + 1] = integral[y * (wu + 1) + x + 1] + row;
            }
        }
        let mut next = vec![0u8; wu * hu];
        for y in 0..hu {
            for x in 0..wu {
                let (x0, x1) = (x.saturating_sub(1), (x + 2).min(wu));
                let (y0, y1) = (y.saturating_sub(1), (y + 2).min(hu));
                let sum = (integral[y1 * (wu + 1) + x1] + integral[y0 * (wu + 1) + x0])
                    - (integral[y0 * (wu + 1) + x1] + integral[y1 * (wu + 1) + x0]);
                next[y * wu + x] = if sum >= 5 { 1 } else { 0 };
            }
        }
        mask = next;
    }
    for (i, m) in mask.iter().enumerate() {
        px[i * 4 + 3] = if *m == 1 { 255 } else { 0 };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Vec2};

    #[test]
    fn parse_mine_item_icons_maps_both_slug_styles() {
        let items = r#"[
            {"slug":"muriels-box","name":"Muriel's Box","icon":{"texture":"T_UI_Item_MurielsBox"}},
            {"slug":"flour","name":"Flour","icon":{"texture":"T_UI_Item_CoarseFlour"}},
            {"slug":"no-icon","name":"No Icon","icon":null}
        ]"#;
        let icons = r#"{"T_UI_Item_MurielsBox":"icons/T_UI_Item_MurielsBox.png"}"#;
        let map = parse_mine_item_icons(items, icons);
        // HungerMine slug and legacy slug both resolve.
        assert_eq!(
            map.get("muriels-box").map(String::as_str),
            Some("icons/T_UI_Item_MurielsBox.png")
        );
        assert_eq!(
            map.get("muriel-s-box").map(String::as_str),
            Some("icons/T_UI_Item_MurielsBox.png")
        );
        // Texture absent from icons.json falls back to icons/<tex>.png.
        assert_eq!(
            map.get("flour").map(String::as_str),
            Some("icons/T_UI_Item_CoarseFlour.png")
        );
        assert!(!map.contains_key("no-icon"));
    }

    #[test]
    fn fitted_rect_centroid_shifts_off_centre_art_toward_centre() {
        // Square texture in a square slot: fit == within, so the
        // old clamp-inside behaviour could not shift at all. Art
        // centred at (44%, 70%) (a pile low in the canvas) must
        // move up toward the centre, capped at an eighth.
        let within = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::splat(80.0));
        let dest = fitted_rect_centroid(Vec2::splat(128.0), Vec2::new(56.0, 90.0), within);
        assert_eq!(dest.size(), Vec2::splat(80.0));
        // Desired shift from the centred origin: x +5 (under the
        // 10px cap), y -16.25 (capped to -10).
        assert_eq!(dest.min, Pos2::new(15.0, 10.0));
        // The rendered centroid sits 6.25px below the slot centre
        // instead of the 16.25px it would without any shift.
        let rendered_centroid_y = dest.min.y + 90.0 * (80.0 / 128.0);
        assert!((within.center().y - rendered_centroid_y).abs() < 7.0);
    }

    #[test]
    fn fitted_rect_centroid_centred_art_stays_centred() {
        let within = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 50.0));
        // Wide texture fitted by width, centred centroid: no shift.
        let dest = fitted_rect_centroid(Vec2::new(200.0, 100.0), Vec2::new(100.0, 50.0), within);
        assert_eq!(dest, within);
    }

    #[test]
    fn dungeon_cutout_keeps_warm_fills_drops_grey_background() {
        // 8x3: left half warm tan fill, right half grey parchment.
        let mut img = image::RgbaImage::new(8, 3);
        for y in 0..3 {
            for x in 0..8 {
                let c = if x < 4 {
                    image::Rgba([205, 190, 150, 255])
                } else {
                    image::Rgba([150, 145, 135, 255])
                };
                img.put_pixel(x, y, c);
            }
        }
        dungeon_cutout(&mut img);
        assert_eq!(img.get_pixel(1, 1)[3], 255, "warm fill kept");
        assert_eq!(img.get_pixel(6, 1)[3], 0, "grey background dropped");
    }
}
