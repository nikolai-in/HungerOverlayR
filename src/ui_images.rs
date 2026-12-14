// Lazy OpenGL texture cache for images shipped in the original app's data/images directory.
use std::{collections::HashMap, path::Path};

use glow::HasContext;
use imgui::TextureId;

use crate::image_path::image_file;

#[derive(Default)]
pub struct UiImages {
    ids: HashMap<String, TextureId>,
    // Keep texture handles alive for as long as ImGui can refer to their IDs.
    textures: Vec<glow::Texture>,
    // Re-uploadable textures (e.g. the live video replay preview), keyed by
    // name, with the generation of the last upload for change detection.
    dynamic: HashMap<String, (glow::Texture, u64)>,
}

impl UiImages {
    pub fn get(
        &mut self,
        gl: &glow::Context,
        data_dir: &Path,
        site_path: &str,
        max_size: u32,
    ) -> Option<TextureId> {
        let cache_key = format!("{site_path}#{max_size}");
        if let Some(id) = self.ids.get(&cache_key) {
            return Some(*id);
        }
        let file = image_file(&data_dir.join("images"), site_path);
        let image = image::open(file)
            .ok()?
            .thumbnail(max_size.max(1), max_size.max(1))
            .to_rgba8();
        let (width, height) = image.dimensions();
        let texture = unsafe { gl.create_texture().ok()? };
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
                Some(image.as_raw()),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
        // imgui-glow-renderer::SimpleTextureMap uses the OpenGL texture name as TextureId.
        let id = TextureId::new(texture.0.get() as usize);
        self.ids.insert(cache_key, id);
        self.textures.push(texture);
        Some(id)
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
                Some(rgba),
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
