// Lazy OpenGL texture cache for images shipped in the original app's data/images directory.
// Thumbnail decode/resize runs on a small background pool: decoding a
// gallery of icons synchronously on the UI thread froze the overlay for
// seconds on first visit to a tab (measured ~9s for 88 icons in debug).
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread,
};

use glow::HasContext;
use imgui::TextureId;

use crate::image_path::image_file;

type ThumbnailJob = (String, PathBuf, u32, bool);
type ThumbnailResult = (String, Option<(Vec<u8>, u32, u32)>);

const LOADER_THREADS: usize = 4;

#[derive(Default)]
pub struct UiImages {
    ids: HashMap<String, TextureId>,
    // Keep texture handles alive for as long as ImGui can refer to their IDs.
    textures: Vec<glow::Texture>,
    // Re-uploadable textures (e.g. the live video replay preview), keyed by
    // name, with the generation of the last upload for change detection.
    dynamic: HashMap<String, (glow::Texture, u64)>,
    // Background thumbnail loading state.
    loading: HashSet<String>,
    failed: HashSet<String>,
    load_tx: Option<mpsc::Sender<ThumbnailJob>>,
    loaded_rx: Option<mpsc::Receiver<ThumbnailResult>>,
    /// Finished decode results not yet uploaded (drained from
    /// `loaded_rx` by `poll_results`, uploaded by `drain_loaded`).
    ready: VecDeque<ThumbnailResult>,
}

impl UiImages {
    /// Texture for an image, decoded asynchronously: returns `None` until
    /// the background loaders finish (callers should reserve layout space),
    /// then the uploaded texture on a later call.
    pub fn get(
        &mut self,
        gl: &glow::Context,
        data_dir: &Path,
        site_path: &str,
        max_size: u32,
    ) -> Option<TextureId> {
        let file = image_file(&data_dir.join("images"), site_path);
        // The data dir is part of the key: after a game-data
        // download switches folders, same-path images must not
        // keep serving the previous folder's textures.
        self.get_file(
            gl,
            &file,
            max_size,
            &format!("{}|{site_path}#{max_size}", data_dir.display()),
            false,
        )
    }

    /// Dungeon-chart cutout variant: same image with the overworld
    /// background made transparent (warm flat dungeon fills kept).
    /// Generated on the background loaders from the chart itself.
    pub fn get_cutout(
        &mut self,
        gl: &glow::Context,
        data_dir: &Path,
        site_path: &str,
        max_size: u32,
    ) -> Option<TextureId> {
        let file = image_file(&data_dir.join("images"), site_path);
        self.get_file(
            gl,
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
        gl: &glow::Context,
        file: &Path,
        max_size: u32,
        cache_key: &str,
        cutout: bool,
    ) -> Option<TextureId> {
        self.drain_loaded(gl);
        if let Some(id) = self.ids.get(cache_key) {
            return Some(*id);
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
        self.loading
            .contains(&format!("{}|cutout|{site_path}#{max_size}", data_dir.display()))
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
                            let (width, height) = thumb.dimensions();
                            if cutout {
                                dungeon_cutout(&mut thumb);
                            }
                            (thumb.into_raw(), width, height)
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
    fn drain_loaded(&mut self, gl: &glow::Context) {
        self.poll_results();
        while let Some((key, result)) = self.ready.pop_front() {
            match result {
                Some((rgba, width, height)) => {
                    self.loading.remove(&key);
                    let texture = unsafe { gl.create_texture().ok() };
                    if let Some(texture) = texture {
                        unsafe {
                            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                            gl.tex_parameter_i32(
                                glow::TEXTURE_2D,
                                glow::TEXTURE_MIN_FILTER,
                                glow::LINEAR_MIPMAP_LINEAR as i32,
                            );
                            gl.tex_parameter_i32(
                                glow::TEXTURE_2D,
                                glow::TEXTURE_MAG_FILTER,
                                glow::LINEAR as i32,
                            );
                            gl.tex_parameter_i32(
                                glow::TEXTURE_2D,
                                glow::TEXTURE_WRAP_S,
                                glow::CLAMP_TO_EDGE as i32,
                            );
                            gl.tex_parameter_i32(
                                glow::TEXTURE_2D,
                                glow::TEXTURE_WRAP_T,
                                glow::CLAMP_TO_EDGE as i32,
                            );
                            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
                            gl.tex_image_2d(
                                glow::TEXTURE_2D,
                                0,
                                glow::RGBA8 as i32,
                                width as i32,
                                height as i32,
                                0,
                                glow::RGBA,
                                glow::UNSIGNED_BYTE,
                                glow::PixelUnpackData::Slice(Some(&rgba)),
                            );
                            // Mipmaps + anisotropy: maps/items are minified
                            // hard at small window sizes, and plain bilinear
                            // without mips turns the 4096px map to mush.
                            gl.generate_mipmap(glow::TEXTURE_2D);
                            let max_aniso = gl.get_parameter_i32(glow::MAX_TEXTURE_MAX_ANISOTROPY_EXT);
                            if max_aniso > 0 {
                                gl.tex_parameter_f32(
                                    glow::TEXTURE_2D,
                                    glow::MAX_TEXTURE_MAX_ANISOTROPY_EXT,
                                    (max_aniso as f32).min(16.0),
                                );
                            }
                            gl.bind_texture(glow::TEXTURE_2D, None);
                        }
                        // SimpleTextureMap uses the GL texture name as TextureId.
                        let id = TextureId::new(texture.0.get() as usize);
                        self.ids.insert(key, id);
                        self.textures.push(texture);
                    }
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
        gl: &glow::Context,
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
        if let Some((texture, uploaded_generation)) = self.dynamic.get(key) {
            if *uploaded_generation == generation {
                return Some(TextureId::new(texture.0.get() as usize));
            }
        }
        let texture = match self.dynamic.get(key) {
            Some((texture, _)) => *texture,
            None => {
                let texture = unsafe { gl.create_texture().ok()? };
                self.dynamic.insert(key.to_string(), (texture, generation));
                texture
            }
        };
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_S,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_T,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                width as i32,
                height as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(rgba)),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
        if let Some((_, uploaded_generation)) = self.dynamic.get_mut(key) {
            *uploaded_generation = generation;
        }
        Some(TextureId::new(texture.0.get() as usize))
    }

    pub fn cached_count(&self) -> usize {
        self.textures.len()
    }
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
                integral[(y + 1) * (wu + 1) + x + 1] =
                    integral[y * (wu + 1) + x + 1] + row;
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
