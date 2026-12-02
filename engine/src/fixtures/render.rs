//! Seeded synthetic "photos": smooth colour fields (what dHash sees), hard-edged shapes and fine blocks
//! (what blur destroys). Integer RNG and fixed arithmetic keep the pixels identical between runs.

use image::{Rgb, RgbImage};

pub(super) const WIDTH: u32 = 960;
pub(super) const HEIGHT: u32 = 720;

/// SplitMix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in `low..high`.
    fn range(&mut self, low: i32, high: i32) -> i32 {
        low + (self.next() % u64::from(high.abs_diff(low))) as i32
    }

    /// A grey level between `low` and `high` with a mild tint.
    fn colour(&mut self, low: i32, high: i32) -> [i32; 3] {
        let level = self.range(low, high);
        [
            level + self.range(-18, 19),
            level + self.range(-18, 19),
            level + self.range(-18, 19),
        ]
    }
}

const COLUMNS: usize = 7;
const ROWS: usize = 6;
const BLOCK: u32 = 6;

pub(super) fn scene(seed: u64) -> RgbImage {
    let mut rng = Rng(seed);

    let field: Vec<[i32; 3]> = (0..COLUMNS * ROWS).map(|_| rng.colour(35, 200)).collect();
    let mut canvas = RgbImage::from_fn(WIDTH, HEIGHT, |x, y| {
        let fx = x as f32 / WIDTH as f32 * (COLUMNS - 1) as f32;
        let fy = y as f32 / HEIGHT as f32 * (ROWS - 1) as f32;
        let (column, row) = (fx as usize, fy as usize);
        let (tx, ty) = (fx - column as f32, fy - row as f32);
        let at = |dx: usize, dy: usize, c: usize| field[(row + dy) * COLUMNS + column + dx][c] as f32;
        Rgb(std::array::from_fn(|c| {
            let top = at(0, 0, c) * (1.0 - tx) + at(1, 0, c) * tx;
            let bottom = at(0, 1, c) * (1.0 - tx) + at(1, 1, c) * tx;
            (top * (1.0 - ty) + bottom * ty) as u8
        }))
    });

    for shape in 0..16 {
        let colour = rng.colour(30, 215).map(|c| c.clamp(0, 255) as u8);
        let (cx, cy) = (rng.range(0, WIDTH as i32), rng.range(0, HEIGHT as i32));
        let (rx, ry) = (rng.range(18, 75), rng.range(18, 75));
        for y in (cy - ry).max(0)..(cy + ry).min(HEIGHT as i32) {
            for x in (cx - rx).max(0)..(cx + rx).min(WIDTH as i32) {
                let (dx, dy) = (i64::from(x - cx), i64::from(y - cy));
                let (rx, ry) = (i64::from(rx), i64::from(ry));
                let ellipse = shape % 2 == 0;
                if !ellipse || dx * dx * ry * ry + dy * dy * rx * rx <= rx * rx * ry * ry {
                    canvas.put_pixel(x as u32, y as u32, Rgb(colour));
                }
            }
        }
    }

    let across = WIDTH.div_ceil(BLOCK);
    let grain: Vec<i32> = (0..across * HEIGHT.div_ceil(BLOCK))
        .map(|_| rng.range(-16, 17))
        .collect();
    for (x, y, pixel) in canvas.enumerate_pixels_mut() {
        let delta = grain[((y / BLOCK) * across + x / BLOCK) as usize];
        // Headroom at both ends: a normally exposed scene has no clipped pixels.
        pixel.0 = pixel.0.map(|c| (i32::from(c) + delta).clamp(12, 243) as u8);
    }
    canvas
}

/// Brightens until highlights clip. An additive shift never creates new edges, so it cannot look sharper.
pub(super) fn over_expose(image: &RgbImage) -> RgbImage {
    let mut bright = image.clone();
    for pixel in bright.pixels_mut() {
        pixel.0 = pixel.0.map(|c| c.saturating_add(115));
    }
    bright
}
