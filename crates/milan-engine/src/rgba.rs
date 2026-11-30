//! R50: the engine's pixels, without egui. `Rgba8` is one premultiplied, gamma-space RGBA pixel and `Rgba8Image` a
//! picture of them, row by row: the layout and the maths of egui's `Color32` and `ColorImage` (0.31), which the engine
//! used until the workspace split, so every picture is bit for bit what it was. The UI converts them where it shows
//! them (`src/pixels.rs`: a frame's pixel buffer moves into egui's type without a copy).
use std::path::Path;

/// One premultiplied gamma-space RGBA pixel (egui's `Color32`).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Rgba8(pub [u8; 4]);

impl Rgba8 {
    pub const TRANSPARENT: Rgba8 = Rgba8::from_rgba_premultiplied(0, 0, 0, 0);
    pub const BLACK: Rgba8 = Rgba8::from_rgb(0, 0, 0);
    pub const WHITE: Rgba8 = Rgba8::from_rgb(255, 255, 255);
    pub const RED: Rgba8 = Rgba8::from_rgb(255, 0, 0);
    pub const GREEN: Rgba8 = Rgba8::from_rgb(0, 255, 0);
    pub const BLUE: Rgba8 = Rgba8::from_rgb(0, 0, 255);

    #[inline]
    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Rgba8 {
        Rgba8([r, g, b, 255])
    }

    #[inline]
    pub const fn from_gray(l: u8) -> Rgba8 {
        Rgba8([l, l, l, 255])
    }

    #[inline]
    pub const fn from_rgba_premultiplied(r: u8, g: u8, b: u8, a: u8) -> Rgba8 {
        Rgba8([r, g, b, a])
    }

    #[inline]
    pub const fn r(&self) -> u8 {
        self.0[0]
    }

    #[inline]
    pub const fn g(&self) -> u8 {
        self.0[1]
    }

    #[inline]
    pub const fn b(&self) -> u8 {
        self.0[2]
    }

    #[inline]
    pub const fn a(&self) -> u8 {
        self.0[3]
    }

    #[inline]
    pub const fn to_array(&self) -> [u8; 4] {
        self.0
    }

    /// Unpremultiplied sRGBA, unmultiplied in linear light as egui's `Color32::to_srgba_unmultiplied` does.
    pub fn to_srgba_unmultiplied(&self) -> [u8; 4] {
        let lin = |s: u8| if s <= 10 { s as f32 / 3294.6 } else { ((s as f32 + 14.025) / 269.025).powf(2.4) };
        let round = |r: f32| (r + 0.5) as u8;
        let gamma = |l: f32| {
            if l <= 0.0 {
                0
            } else if l <= 0.0031308 {
                round(3294.6 * l)
            } else if l <= 1.0 {
                round(269.025 * l.powf(1.0 / 2.4) - 14.025)
            } else {
                255
            }
        };
        let [r, g, b, a] = [lin(self.0[0]), lin(self.0[1]), lin(self.0[2]), self.0[3] as f32 / 255.0];
        let [r, g, b, a] = if a == 0.0 { [r, g, b, a] } else { [r / a, g / a, b / a, a] };
        [gamma(r), gamma(g), gamma(b), round(a.abs() * 255.0)]
    }
}

impl std::ops::Index<usize> for Rgba8 {
    type Output = u8;

    #[inline]
    fn index(&self, i: usize) -> &u8 {
        &self.0[i]
    }
}

impl std::ops::IndexMut<usize> for Rgba8 {
    #[inline]
    fn index_mut(&mut self, i: usize) -> &mut u8 {
        &mut self.0[i]
    }
}

impl std::fmt::Debug for Rgba8 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [r, g, b, a] = self.0;
        write!(f, "#{r:02X}_{g:02X}_{b:02X}_{a:02X}")
    }
}

/// A picture of `Rgba8` pixels, row by row from the top (egui's `ColorImage`).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Rgba8Image {
    /// Width and height.
    pub size: [usize; 2],
    pub pixels: Vec<Rgba8>,
}

impl Rgba8Image {
    /// `size` filled with `color`.
    pub fn new(size: [usize; 2], color: Rgba8) -> Rgba8Image {
        Rgba8Image { size, pixels: vec![color; size[0] * size[1]] }
    }

    pub fn width(&self) -> usize {
        self.size[0]
    }

    pub fn height(&self) -> usize {
        self.size[1]
    }

    /// The pixels as bytes, RGBA.
    pub fn as_raw(&self) -> &[u8] {
        bytemuck::cast_slice(&self.pixels)
    }
}

impl std::fmt::Debug for Rgba8Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rgba8Image").field("size", &self.size).finish_non_exhaustive()
    }
}

/// `image` as an 8-bit RGBA PNG (the screenshot harness, the review sheets of the tests).
pub fn save_png(path: &Path, image: &Rgba8Image) -> anyhow::Result<()> {
    save_png_rgba(path, image.size, image.as_raw())
}

/// RGBA bytes `rgba` of a `size` picture as an 8-bit RGBA PNG; the folder is made when missing.
pub fn save_png_rgba(path: &Path, size: [usize; 2], rgba: &[u8]) -> anyhow::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let [w, h] = size;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path)?), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgba)?;
    Ok(())
}
