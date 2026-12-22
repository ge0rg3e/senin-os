use super::{rgb, Canvas, Rectangle, Size};

#[derive(Clone, Copy)]
pub(crate) struct Glass {
    pub light: bool,
}

pub(super) struct Backdrop {
    bounds: Rectangle,
    pixels: Vec<u32>,
    style: Glass,
}

impl Backdrop {
    pub fn capture(scene: &Canvas, bounds: Rectangle, style: Glass) -> Option<Self> {
        let bounds = bounds.intersection(Rectangle::from_size(scene.size))?;
        // Average complete blocks before filtering so that fine patterns and
        // text behind a window cannot alias into sharp lines while it moves.
        let Size { w, h } = bounds.size;
        let (cols, rows) = ((w + 15) / 16, (h + 15) / 16);
        let mut blocks = Vec::with_capacity((cols * rows) as usize);
        for j in 0..rows {
            let y0 = bounds.loc.y + j * h / rows;
            let y1 = bounds.loc.y + (j + 1) * h / rows;
            for i in 0..cols {
                let x0 = bounds.loc.x + i * w / cols;
                let x1 = bounds.loc.x + (i + 1) * w / cols;
                let mut sum = [0u32; 3];
                for y in y0..y1 {
                    let start = (y * scene.size.w + x0) as usize;
                    for p in &scene.pixels[start..start + (x1 - x0) as usize] {
                        sum[0] += (p >> 16) & 255;
                        sum[1] += (p >> 8) & 255;
                        sum[2] += p & 255;
                    }
                }
                let n = ((x1 - x0) * (y1 - y0)) as u32;
                blocks.push(sum.map(|v| v / n));
            }
        }
        // A 1:2:1 tent at reduced resolution, then bilinear reconstruction.
        let mut filtered = Vec::with_capacity(blocks.len());
        for j in 0..rows {
            for i in 0..cols {
                let mut sum = [0; 3];
                for y in -1..=1 {
                    for x in -1..=1 {
                        let index = (j + y).clamp(0, rows - 1) * cols + (i + x).clamp(0, cols - 1);
                        let weight = (1 + u32::from(y == 0)) * (1 + u32::from(x == 0));
                        for (out, channel) in sum.iter_mut().zip(blocks[index as usize]) {
                            *out += channel * weight;
                        }
                    }
                }
                let [r, g, b] = sum.map(|v| (v / 16) as u8);
                filtered.push(rgb(r, g, b));
            }
        }
        let mut blurred = Canvas::new(bounds.size);
        let area = Rectangle::from_size(bounds.size);
        blurred.resample(area, area, (cols, rows).into(), &filtered, 255);
        Some(Self {
            bounds,
            pixels: blurred.pixels,
            style,
        })
    }

    pub fn mix(&self, color: u32, x: i32, y: i32) -> u32 {
        // Match the native shader. Keep saturated icons and contrasting ink crisp.
        let [_, r, g, b] = color.to_be_bytes();
        let hi = r.max(g).max(b);
        let lo = r.min(g).min(b);
        let distance = if self.style.light { 255 - lo } else { hi };
        let weight = (106 - i32::from(distance.saturating_sub(40)) * 2)
            .min(106 - i32::from((hi - lo).saturating_sub(8)) * 4)
            .max(0) as u32;
        if weight == 0 {
            return color;
        }
        let offset = (y - self.bounds.loc.y) * self.bounds.size.w + x - self.bounds.loc.x;
        let behind = self.pixels[offset as usize];
        let mix = |mask| (((color & mask) * (256 - weight) + (behind & mask) * weight) >> 8) & mask;
        mix(0xff00ff) | mix(0xff00)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{Image, Scene, Surface};

    #[test]
    fn native_window_blurs_checkerboard_but_preserves_text_and_icons() {
        let size = (96, 64).into();
        let bounds = Rectangle::from_size(size);
        let mut scene = Canvas::new(size);
        for (i, p) in scene.pixels.iter_mut().enumerate() {
            *p = if (i % 96 / 4 + i / 96 / 4) % 2 == 0 {
                0xffffff
            } else {
                0
            };
        }
        let mut surface = Surface {
            size,
            pixels: vec![senin_ui::BG; scene.pixels.len()],
            revision: 1,
        };
        surface.pixels[0] = senin_ui::TEXT;
        surface.pixels[1] = senin_ui::TEAL;
        scene.begin_glass(bounds, Glass { light: false });
        // A window draws its solid frame and rounded clip strips separately.
        scene.fill(bounds, 0);
        scene.surface(0, bounds, &surface, bounds, 255);
        scene.end_glass();
        assert_eq!(&scene.pixels[..2], &surface.pixels[..2]);
        let mixed = scene.pixels[2];
        assert!((60..80).contains(&(mixed & 255)));
        assert!(scene.pixels[2..].iter().all(|&p| p == mixed));
        scene.surface(0, bounds, &surface, bounds, 255);
        assert_eq!(scene.pixels, surface.pixels);
    }

    #[test]
    fn light_panel_clips_to_output_and_keeps_transparent_corners() {
        let mut scene = Canvas::new((8, 8).into());
        scene.pixels.fill(0x102030);
        let bounds = Rectangle::new((-4, -5).into(), (10, 10).into());
        let mut pixels = vec![255; 400];
        pixels[54 * 4..55 * 4].fill(0);
        scene.begin_glass(bounds, Glass { light: true });
        scene.overlay(bounds, &Image::new(bounds.size, pixels), 255);
        scene.end_glass();
        assert_eq!(scene.pixels[0], 0x102030);
        assert!((140..190).contains(&(scene.pixels[1] & 255)));
        assert_eq!(scene.pixels[6], 0x102030);
    }
}
