//! Icons the window shows: instance icons, the icons inside mod zips and those from the web.

use image::RgbaImage;
use melon_base::gfx::{Renderer2d, TextureId};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

/// The biggest icon side that is uploaded as it is; larger ones are scaled down.
const MAX_SIDE: u32 = 128;
/// An icon not drawn for this long is freed (search results scrolled past).
const UNUSED_FOR: Duration = Duration::from_secs(60);

/// A key's texture and when it was last asked for.
struct Loaded {
    /// `None` while waiting for the upload or when there is no image.
    texture: Option<TextureId>,
    used: Instant,
}

#[derive(Default)]
pub struct Textures {
    loaded: HashMap<String, Loaded>,
    waiting: Vec<(String, RgbaImage)>,
    /// Textures forgotten since the last frame, freed by the next.
    dropped: Vec<TextureId>,
}

impl Textures {
    /// The texture for `key`; `load` runs once, the first time the key is asked for.
    pub fn get(
        &mut self,
        key: &str,
        load: impl FnOnce() -> Option<RgbaImage>,
    ) -> Option<TextureId> {
        let now = Instant::now();
        if let Some(known) = self.loaded.get_mut(key) {
            known.used = now;
            return known.texture;
        }
        if let Some(image) = load() {
            self.waiting.push((key.to_owned(), image));
        }
        self.loaded.insert(
            key.to_owned(),
            Loaded {
                texture: None,
                used: now,
            },
        );
        None
    }

    /// The program's icon as a texture.
    pub fn logo(&mut self) -> Option<TextureId> {
        self.get("logo", logo)
    }

    /// Forgets `key`, so a changed file is read again.
    pub fn forget(&mut self, key: &str) {
        self.waiting.retain(|(waiting, _)| waiting != key);
        if let Some(texture) = self.loaded.remove(key).and_then(|known| known.texture) {
            self.dropped.push(texture);
        }
    }

    /// Uploads the images read since the last frame and frees those forgotten or long unused.
    pub fn update(&mut self, renderer: &mut Renderer2d) {
        let now = Instant::now();
        self.loaded.retain(|_, known| {
            let keep = now.duration_since(known.used) < UNUSED_FOR;
            if !keep && let Some(texture) = known.texture {
                renderer.free_texture(texture);
            }
            keep
        });
        for texture in self.dropped.drain(..) {
            renderer.free_texture(texture);
        }
        for (key, image) in self.waiting.drain(..) {
            let texture = renderer.load_texture(&image).ok();
            if let Some(known) = self.loaded.get_mut(&key) {
                known.texture = texture;
            } else if let Some(texture) = texture {
                renderer.free_texture(texture);
            }
        }
    }
}

/// The program's icon, 48 pixels wide: its bytes are part of the binary.
pub fn logo() -> Option<RgbaImage> {
    image::load_from_memory(include_bytes!("../../packaging/melon-48.png"))
        .ok()
        .map(bounded)
}

fn bounded(image: image::DynamicImage) -> RgbaImage {
    if image.width() > MAX_SIDE || image.height() > MAX_SIDE {
        image
            .resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle)
            .to_rgba8()
    } else {
        image.to_rgba8()
    }
}

/// A picture file as an icon, its format told by its bytes.
pub fn png_file(path: &Path) -> Option<RgbaImage> {
    image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()
        .map(bounded)
}

/// A file in any format the `image` crate knows, told by its bytes, as an icon.
pub fn image_file(path: &Path) -> Option<RgbaImage> {
    let bytes = std::fs::read(path).ok()?;
    image::load_from_memory(&bytes).ok().map(bounded)
}

/// `name` inside a zip as an icon.
pub fn png_in_zip(zip: &Path, name: &str) -> Option<RgbaImage> {
    let file = std::fs::File::open(zip).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut entry = archive.by_name(name).ok()?;
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).ok()?;
    image::load_from_memory(&bytes).ok().map(bounded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logo_is_a_square_picture_with_clear_corners() {
        let logo = logo().expect("the embedded icon is a PNG");
        assert_eq!(logo.dimensions(), (48, 48));
        assert_eq!(logo.get_pixel(0, 0).0[3], 0, "clear around the block");
        assert_eq!(logo.get_pixel(24, 24).0[3], 255);
    }
}
