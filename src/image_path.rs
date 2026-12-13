// Where a site image path is stored locally: data/images/<sha1 of path><ext>.
// Shared by the downloader and the overlay's image texture loader.
use std::path::{Path, PathBuf};

use sha1::{Digest, Sha1};

pub fn image_file(images_dir: &Path, site_path: &str) -> PathBuf {
    let clean = site_path.split(['?', '#']).next().unwrap_or("");
    let ext = Path::new(clean)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty())
        .map(|e| format!(".{}", e.to_ascii_lowercase()))
        .unwrap_or_else(|| ".img".to_string());
    let mut hasher = Sha1::new();
    hasher.update(clean.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(40 + ext.len());
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex.push_str(&ext);
    images_dir.join(hex)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_clean_site_path_and_preserves_extension() {
        let p = image_file(
            Path::new("data/images"),
            "/media/maps/jacques-bridge.webp?v=1",
        );
        let name = p.file_name().unwrap().to_str().unwrap();
        assert!(name.ends_with(".webp"));
        assert_eq!(name.len(), 40 + ".webp".len());
    }
}
