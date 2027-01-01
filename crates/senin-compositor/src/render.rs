use std::sync::atomic::{AtomicU64, Ordering};

use fontdue::Font;

mod glass;
pub(crate) use glass::Glass;

use crate::geometry::{Rectangle, Size};
use crate::windows::Corners;

#[derive(Clone)]
pub(crate) struct Image {
    pub size: Size,
    pub bgra: std::sync::Arc<Vec<u8>>,
    pub id: u64,
    pub depth: Option<crate::login::depth::Photo>,
    // Cards can outlive a client during a fade. Keep layout only, never
    // retain a DMA-BUF after the compositor releases it to the client.
    #[cfg(feature = "gbm-backend")]
    pub previews: Option<std::sync::Arc<[(crate::windows::WindowId, Rectangle)]>>,
}

impl Image {
    pub fn new(size: Size, bgra: Vec<u8>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            size,
            bgra: std::sync::Arc::new(bgra),
            depth: None,
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            #[cfg(feature = "gbm-backend")]
            previews: None,
        }
    }
}

#[derive(Default)]
pub(crate) struct Surface {
    // Wayland ARGB buffers carry premultiplied color, including toplevels.
    pub premultiplied: bool,
    #[cfg(feature = "gbm-backend")]
    pub imported: Option<std::rc::Rc<crate::gpu::import::Texture>>,
    pub size: Size,
    pub pixels: Vec<u32>,
    pub revision: u64,
    // Valid only for the transition from the immediately preceding revision.
    pub patch: Option<Rectangle>,
}

pub(crate) trait Scene {
    // Draw within bounds, softening only the curved edges.
    fn rounded(&mut self, bounds: Rectangle, corners: Corners, draw: impl FnOnce(&mut Self));
    // Capture once per layer, before drawing its frame or any rounded clip strips.
    fn begin_glass(&mut self, bounds: Rectangle, style: Glass);
    fn end_glass(&mut self);
    fn magnify(&mut self, source: Rectangle, target: Rectangle);
    fn fill(&mut self, bounds: Rectangle, color: u32);
    fn fill_translucent(&mut self, bounds: Rectangle, color: u32, alpha: u8);
    fn overlay(&mut self, bounds: Rectangle, image: &Image, opacity: u8);
    fn titlebar(&mut self, bounds: Rectangle, image: &Image, _surface: &Surface, _fallback: u32) {
        self.overlay(bounds, image, 255);
    }
    fn opaque_image(&mut self, bounds: Rectangle, image: &Image) {
        self.overlay(bounds, image, 255);
    }
    fn surface(
        &mut self,
        window: u64,
        bounds: Rectangle,
        surface: &Surface,
        clip: Rectangle,
        opacity: u8,
    );
    fn surface_native(
        &mut self,
        window: u64,
        bounds: Rectangle,
        surface: &Surface,
        clip: Rectangle,
        opacity: u8,
    );
    fn label(&mut self, font: &Font, bounds: Rectangle, text: &str, color: u32, size: f32);
}

pub(crate) struct Canvas {
    pub size: Size,
    pub pixels: Vec<u32>,
    pub clip_region: Option<Rectangle>,
    backdrop: Option<glass::Backdrop>,
}

impl Scene for Canvas {
    fn rounded(&mut self, bounds: Rectangle, corners: Corners, draw: impl FnOnce(&mut Self)) {
        // Keep the fast rectangular blit. Only pixels outside or straddling
        // the arc need their original background after the layer is drawn.
        let mut edge = Vec::new();
        let (left, top, right, bottom) = self.clip(bounds);
        for (i, radius) in corners.radii(bounds.size).into_iter().enumerate() {
            for dy in 0..radius {
                let y = bounds.loc.y + if i < 2 { dy } else { bounds.size.h - 1 - dy };
                if y < top || y >= bottom {
                    continue;
                }
                for dx in 0..radius {
                    let distance = ((radius - dx) as f32 - 0.5).hypot((radius - dy) as f32 - 0.5);
                    let coverage = (radius as f32 + 0.5 - distance).max(0.0);
                    if coverage >= 1.0 {
                        break;
                    }
                    let x = bounds.loc.x
                        + if i % 2 == 0 {
                            dx
                        } else {
                            bounds.size.w - 1 - dx
                        };
                    if x < left || x >= right {
                        continue;
                    }
                    let index = (y * self.size.w + x) as usize;
                    edge.push((index, self.pixels[index], (coverage * 255.).round() as u32));
                }
            }
        }
        draw(self);
        for (index, under, alpha) in edge {
            let over = self.pixels[index];
            let mix = |shift: u32| {
                (((over >> shift) & 255) * alpha + ((under >> shift) & 255) * (255 - alpha) + 127)
                    / 255
            };
            self.pixels[index] = if alpha == 0 {
                under
            } else {
                mix(16) << 16 | mix(8) << 8 | mix(0)
            };
        }
    }

    fn begin_glass(&mut self, bounds: Rectangle, style: Glass) {
        self.backdrop = glass::Backdrop::capture(self, bounds, style);
    }
    fn end_glass(&mut self) {
        self.backdrop = None;
    }
    fn magnify(&mut self, source: Rectangle, target: Rectangle) {
        let mut patch = Canvas::new(Size::default());
        patch.copy_region_from(self, source);
        self.resample(target, target, source.size, &patch.pixels, 255);
    }

    fn fill(&mut self, bounds: Rectangle, color: u32) {
        self.fill(bounds, color);
    }

    fn fill_translucent(&mut self, bounds: Rectangle, color: u32, alpha: u8) {
        let (left, top, right, bottom) = self.clip(bounds);
        if left >= right {
            return;
        }
        let alpha = u32::from(alpha);
        let [_, r, g, b] = color.to_be_bytes().map(u32::from);
        let (r, g, b) = (r * alpha, g * alpha, b * alpha);
        let behind = 255 - alpha;
        for y in top..bottom {
            let row = y as usize * self.size.w as usize;
            for pixel in &mut self.pixels[row + left as usize..row + right as usize] {
                let [_, under_r, under_g, under_b] = pixel.to_be_bytes().map(u32::from);
                let mix = |tint, under| (tint + under * behind) / 255;
                *pixel = (mix(r, under_r) << 16) | (mix(g, under_g) << 8) | mix(b, under_b);
            }
        }
    }

    fn overlay(&mut self, bounds: Rectangle, image: &Image, opacity: u8) {
        self.overlay(bounds, image, opacity);
    }

    fn opaque_image(&mut self, bounds: Rectangle, image: &Image) {
        if cfg!(target_endian = "little") {
            if let Ok(pixels) = bytemuck::try_cast_slice(&image.bgra) {
                self.surface_clipped(bounds, image.size, pixels, Rectangle::from_size(self.size));
                return;
            }
        }
        self.overlay(bounds, image, 255);
    }

    fn surface(
        &mut self,
        _: u64,
        bounds: Rectangle,
        surface: &Surface,
        clip: Rectangle,
        opacity: u8,
    ) {
        if surface.pixels.is_empty() {
            return;
        }
        if surface.premultiplied
            && opacity == 255
            && self.backdrop.is_none()
            && cfg!(target_endian = "little")
        {
            self.draw_argb(bounds, clip, surface.size, &surface.pixels);
        } else if surface.premultiplied {
            self.blend_bgra(
                bounds,
                clip,
                surface.size,
                bytemuck::cast_slice(&surface.pixels),
                opacity,
            );
        } else if opacity == 255 && bounds.size == surface.size {
            self.surface_clipped(bounds, surface.size, &surface.pixels, clip);
        } else {
            self.resample(bounds, clip, surface.size, &surface.pixels, opacity);
        }
    }

    fn surface_native(
        &mut self,
        _: u64,
        bounds: Rectangle,
        surface: &Surface,
        clip: Rectangle,
        opacity: u8,
    ) {
        if surface.pixels.is_empty() {
            return;
        }
        if opacity == 255 && !surface.premultiplied {
            self.surface_clipped(bounds, surface.size, &surface.pixels, clip);
        } else {
            self.surface(0, bounds, surface, clip, opacity);
        }
    }

    fn label(&mut self, font: &Font, bounds: Rectangle, text: &str, color: u32, size: f32) {
        self.label(font, bounds, text, color, size);
    }
}

// Pixel-center coordinates in 8-bit fixed point. Use a wide intermediate
// even for clipped surfaces with large offscreen bounds.
fn sample_axis(i: i32, src: i32, dst: i32) -> (usize, usize, u32) {
    let p = ((2 * i64::from(i) + 1) * i64::from(src) * 128 / i64::from(dst) - 128)
        .clamp(0, i64::from(src - 1) * 256) as usize;
    (
        p / 256,
        (p / 256 + 1).min(src as usize - 1),
        (p % 256) as u32,
    )
}

// Vertical-only scaling uses one weight across the row. The 32-bit pairs
// are faster here than expanding each pixel to four lanes.
fn lerp_argb(a: u32, b: u32, t: u32) -> u32 {
    let pair = |x: u32, y: u32| {
        (((x & 0xff00ff) * (256 - t) + (y & 0xff00ff) * t + 0x800080) >> 8) & 0xff00ff
    };
    pair(a, b) | (pair(a >> 8, b >> 8) << 8)
}

// Keep four 8-bit channels in separate 16-bit lanes across both passes.
// The largest rounded numerator is 255 * 256 + 128, so lanes never carry.
const LANES: u64 = 0x00ff_00ff_00ff_00ff;
fn expand_argb(pixel: u32) -> u64 {
    let v = u64::from(pixel);
    ((v << 24) | v) & LANES
}

fn pack_argb(lanes: u64) -> u32 {
    (lanes | (lanes >> 24)) as u32
}

fn interpolate_lanes(x: u64, y: u64, t: u32) -> u64 {
    let t = u64::from(t);
    ((x * (256 - t) + y * t + 0x0080_0080_0080_0080) >> 8) & LANES
}

fn sample_row(row: &[u32], l: usize, r: usize, u: u32) -> u64 {
    interpolate_lanes(expand_argb(row[l]), expand_argb(row[r]), u)
}

// Browser surfaces often use alpha only around their edges. Check short
// runs so opaque interiors can be written without reading the background.
fn composite_argb_row(dst: &mut [u32], src: &[u32]) {
    debug_assert_eq!(dst.len(), src.len());
    const RUN: usize = 32;
    for (out, input) in dst.chunks_mut(RUN).zip(src.chunks(RUN)) {
        if input.len() == RUN
            && input.iter().fold(u32::MAX, |mask, pixel| mask & pixel) >> 24 == 255
        {
            for (dst, src) in out.iter_mut().zip(input) {
                *dst = src & 0xffffff;
            }
        } else {
            for (dst, &src) in out.iter_mut().zip(input) {
                *dst = over_argb(src, *dst);
            }
        }
    }
}

fn over_argb(src: u32, dst: u32) -> u32 {
    match src >> 24 {
        255 => src & 0xffffff,
        0 => dst,
        alpha => {
            let channel = |shift: u32| {
                (((src >> shift) & 255) + ((dst >> shift) & 255) * (255 - alpha) / 255).min(255)
            };
            (channel(16) << 16) | (channel(8) << 8) | channel(0)
        }
    }
}

impl Canvas {
    pub fn new(size: Size) -> Self {
        Self {
            size,
            pixels: vec![0; (size.w * size.h) as usize],
            clip_region: None,
            backdrop: None,
        }
    }

    /// Resample opaque XRGB pixels at pixel centers for software output.
    pub fn scale_from(&mut self, source: &Self) {
        let bounds = Rectangle::from_size(self.size);
        self.resample(bounds, bounds, source.size, &source.pixels, 255);
    }

    // Composite directly into the scene instead of allocating a scaled
    // pixmap. Horizontal drags need only one source row per output row.
    fn draw_argb(&mut self, bounds: Rectangle, clip: Rectangle, size: Size, pixels: &[u32]) {
        let Some(region) = bounds.intersection(clip) else {
            return;
        };
        let (left, top, right, bottom) = self.clip(region);
        if left >= right || top >= bottom || size.w < 1 || size.h < 1 {
            return;
        }
        let sw = size.w as usize;
        let xs: Vec<_> = if size.w == bounds.size.w {
            Vec::new()
        } else {
            (left..right)
                .map(|x| sample_axis(x - bounds.loc.x, size.w, bounds.size.w))
                .collect()
        };
        for y in top..bottom {
            let (y0, y1, v) = sample_axis(y - bounds.loc.y, size.h, bounds.size.h);
            let a = &pixels[y0 * sw..][..sw];
            let start = (y * self.size.w + left) as usize;
            let row = &mut self.pixels[start..start + (right - left) as usize];
            if xs.is_empty() {
                let x = (left - bounds.loc.x) as usize;
                if v == 0 {
                    composite_argb_row(row, &a[x..x + row.len()]);
                } else {
                    let b = &pixels[y1 * sw..][..sw];
                    for (i, dst) in row.iter_mut().enumerate() {
                        *dst = over_argb(lerp_argb(a[x + i], b[x + i], v), *dst);
                    }
                }
            } else if v == 0 {
                for (dst, &(l, r, u)) in row.iter_mut().zip(&xs) {
                    *dst = over_argb(pack_argb(sample_row(a, l, r, u)), *dst);
                }
            } else {
                let b = &pixels[y1 * sw..][..sw];
                for (dst, &(l, r, u)) in row.iter_mut().zip(&xs) {
                    let src = pack_argb(interpolate_lanes(
                        sample_row(a, l, r, u),
                        sample_row(b, l, r, u),
                        v,
                    ));
                    *dst = over_argb(src, *dst);
                }
            }
        }
    }

    pub(crate) fn resample(
        &mut self,
        bounds: Rectangle,
        clip: Rectangle,
        size: Size,
        pixels: &[u32],
        opacity: u8,
    ) {
        let Some(region) = bounds.intersection(clip) else {
            return;
        };
        let (left, top, right, bottom) = self.clip(region);
        if left >= right || top >= bottom || size.w < 1 || size.h < 1 {
            return;
        }
        let blend = |a: u32, b: u32, t: u32| {
            let channel = |mask| (((a & mask) * (256 - t) + (b & mask) * t) >> 8) & mask;
            channel(0xff00ff) | channel(0xff00)
        };
        let sw = size.w as usize;
        let xs: Vec<_> = (left..right)
            .map(|x| sample_axis(x - bounds.loc.x, size.w, bounds.size.w))
            .collect();
        for y in top..bottom {
            let (y0, y1, v) = sample_axis(y - bounds.loc.y, size.h, bounds.size.h);
            let a = &pixels[y0 * sw..][..sw];
            let b = &pixels[y1 * sw..][..sw];
            let start = (y * self.size.w + left) as usize;
            let row = &mut self.pixels[start..start + xs.len()];
            for (i, (dst, &(l, r, u))) in row.iter_mut().zip(&xs).enumerate() {
                let rgb = blend(blend(a[l], a[r], u), blend(b[l], b[r], u), v);
                let rgb = self
                    .backdrop
                    .as_ref()
                    .map_or(rgb, |glass| glass.mix(rgb, left + i as i32, y));
                *dst = if opacity == 255 {
                    rgb
                } else {
                    blend(*dst, rgb, u32::from(opacity))
                };
            }
        }
    }

    pub fn fill(&mut self, bounds: Rectangle, color: u32) {
        let (left, top, right, bottom) = self.clip(bounds);
        for y in top..bottom {
            let row = y as usize * self.size.w as usize;
            if left < right {
                self.pixels[row + left as usize..row + right as usize].fill(color);
            }
        }
    }

    pub fn wallpaper(&mut self, image: &Image) {
        let scale = (f64::from(self.size.w) / f64::from(image.size.w))
            .max(f64::from(self.size.h) / f64::from(image.size.h));
        let left = (f64::from(image.size.w) - f64::from(self.size.w) / scale) / 2.0;
        let top = (f64::from(image.size.h) - f64::from(self.size.h) / scale) / 2.0;
        if let Some(source) =
            tiny_skia::PixmapRef::from_bytes(&image.bgra, image.size.w as u32, image.size.h as u32)
        {
            let transform = tiny_skia::Transform::from_translate(-left as f32, -top as f32)
                .post_scale(scale as f32, scale as f32);
            let mut target = tiny_skia::PixmapMut::from_bytes(
                bytemuck::cast_slice_mut(&mut self.pixels),
                self.size.w as u32,
                self.size.h as u32,
            )
            .unwrap();
            target.draw_pixmap(
                0,
                0,
                source,
                &tiny_skia::PixmapPaint {
                    quality: tiny_skia::FilterQuality::Bilinear,
                    blend_mode: tiny_skia::BlendMode::Source,
                    ..Default::default()
                },
                transform,
                None,
            );
            for p in &mut self.pixels {
                *p &= 0xffffff;
            }
        }
    }
    pub fn copy_region_from(&mut self, source: &Self, region: Rectangle) {
        self.size = region.size;
        let width = region.size.w as usize;
        let stride = source.size.w as usize;
        self.pixels.resize(width * region.size.h as usize, 0);
        for (y, row) in self.pixels.chunks_exact_mut(width).enumerate() {
            let start = (region.loc.y as usize + y) * stride + region.loc.x as usize;
            row.copy_from_slice(&source.pixels[start..start + width]);
        }
    }

    /// Blend a premultiplied BGRA shell image over the opaque scene.
    pub fn overlay(&mut self, bounds: Rectangle, image: &Image, opacity: u8) {
        self.blend_bgra(bounds, bounds, image.size, &image.bgra, opacity);
    }

    fn blend_bgra(
        &mut self,
        bounds: Rectangle,
        clip: Rectangle,
        size: Size,
        bgra: &[u8],
        opacity: u8,
    ) {
        let Some(region) = bounds.intersection(clip) else {
            return;
        };
        if opacity == 0 {
            return;
        }
        let (left, top, right, bottom) = self.clip(region);
        if left >= right || top >= bottom {
            return;
        }
        // Rounded windows draw in strips. Scale only the visible strip so
        // resizing an ARGB window never resamples the whole client per strip.
        let scaled;
        let pixels = if bounds.size != size {
            use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, PixmapRef, Transform};
            let Some(source) = PixmapRef::from_bytes(bgra, size.w as u32, size.h as u32) else {
                return;
            };
            let Size { w, h } = bounds.size;
            if w <= 0 || h <= 0 {
                return;
            }
            let Some(mut target) = Pixmap::new((right - left) as u32, (bottom - top) as u32) else {
                return;
            };
            target.draw_pixmap(
                0,
                0,
                source,
                &PixmapPaint {
                    quality: FilterQuality::Bilinear,
                    ..Default::default()
                },
                Transform::from_scale(w as f32 / size.w as f32, h as f32 / size.h as f32)
                    .post_translate((bounds.loc.x - left) as f32, (bounds.loc.y - top) as f32),
                None,
            );
            scaled = target;
            scaled.data()
        } else {
            bgra
        };
        let bounds = if bounds.size != size {
            Rectangle::new((left, top).into(), (right - left, bottom - top).into())
        } else {
            bounds
        };
        let opacity = u32::from(opacity);
        for y in top..bottom {
            for x in left..right {
                let source = (((y - bounds.loc.y) * bounds.size.w + x - bounds.loc.x) * 4) as usize;
                let dest = (y * self.size.w + x) as usize;
                let [b, g, r, a] = pixels[source..source + 4].try_into().unwrap();
                if a == 0 {
                    continue;
                }
                let [_, r, g, b] = if let Some(glass) = self.backdrop.as_ref().filter(|_| a == 255)
                {
                    glass.mix(rgb(r, g, b), x, y).to_be_bytes()
                } else {
                    [0, r, g, b]
                };
                let under = self.pixels[dest];
                let a = u32::from(a) * opacity / 255;
                let blend = |over: u8, shift: u32| {
                    ((u32::from(over) * opacity + ((under >> shift) & 255) * (255 - a)) / 255)
                        .min(255)
                };
                self.pixels[dest] = (blend(r, 16) << 16) | (blend(g, 8) << 8) | blend(b, 0);
            }
        }
    }

    pub fn surface_clipped(
        &mut self,
        bounds: Rectangle,
        size: Size,
        pixels: &[u32],
        clip: Rectangle,
    ) {
        let region = Rectangle::new(
            bounds.loc,
            (size.w.min(bounds.size.w), size.h.min(bounds.size.h)).into(),
        );
        let Some(region) = region.intersection(clip) else {
            return;
        };
        let (left, top, right, bottom) = self.clip(region);
        if left >= right {
            return;
        }
        let width = (right - left) as usize;
        for y in top..bottom {
            let from = ((y - bounds.loc.y) * size.w + left - bounds.loc.x) as usize;
            let to = (y * self.size.w + left) as usize;
            let src = &pixels[from..from + width];
            let dst = &mut self.pixels[to..to + width];
            if let Some(glass) = &self.backdrop {
                for (i, (out, pixel)) in dst.iter_mut().zip(src).enumerate() {
                    *out = glass.mix(*pixel, left + i as i32, y);
                }
            } else {
                dst.copy_from_slice(src);
            }
        }
    }

    pub fn label(&mut self, font: &Font, bounds: Rectangle, text: &str, color: u32, size: f32) {
        let (left, top, right, bottom) = self.clip(bounds);
        if left >= right || top >= bottom {
            return;
        }
        let clip = Rectangle::new((left, top).into(), (right - left, bottom - top).into());
        label_pixels(
            font,
            bounds,
            clip,
            text,
            size,
            color,
            |x, y, [r, g, b, a]| {
                let color = rgb(r, g, b);
                let pixel = &mut self.pixels[(y * self.size.w + x) as usize];
                let a = u32::from(a);
                let mix = |shift: u32| {
                    (((color >> shift) & 255) * a + ((*pixel >> shift) & 255) * (255 - a)) / 255
                };
                *pixel = (mix(16) << 16) | (mix(8) << 8) | mix(0);
            },
        );
    }

    fn clip(&self, bounds: Rectangle) -> (i32, i32, i32, i32) {
        let region = self
            .clip_region
            .unwrap_or_else(|| Rectangle::from_size(self.size));
        let Some(bounds) = bounds.intersection(region) else {
            return (0, 0, 0, 0);
        };
        (
            bounds.loc.x,
            bounds.loc.y,
            bounds.loc.x + bounds.size.w,
            bounds.loc.y + bounds.size.h,
        )
    }
}

pub(crate) fn label_pixels(
    font: &Font,
    bounds: Rectangle,
    clip: Rectangle,
    text: &str,
    size: f32,
    color: u32,
    mut paint: impl FnMut(i32, i32, [u8; 4]),
) {
    let baseline = bounds.loc.y + (bounds.size.h as f32 * 0.5 + size * 0.33) as i32;
    let mut pen = bounds.loc.x as f32;
    let [_, r, g, b] = color.to_be_bytes();
    for symbol in senin_ui::emoji::symbols(text) {
        let advance = symbol.advance(font, size, 1.0);
        if pen + advance > (bounds.loc.x + bounds.size.w) as f32 {
            break;
        }
        symbol.paint(font, size, [r, g, b], |dx, dy, pixel| {
            let x = pen.round() as i32 + dx;
            let y = baseline + dy;
            if clip.contains((x, y)) {
                paint(x, y, pixel);
            }
        });
        pen += advance;
    }
}

pub(crate) fn rgb(r: u8, g: u8, b: u8) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_scaling_matches_two_pass_channel_rounding() {
        let pixels = [
            0, 0xffffffff, 0x01010000, 0x807f4040, 0xff00ff00, 0xffff00ff,
        ];
        for u in 0..256 {
            for i in 0..pixels.len() {
                let j = (i + 1) % pixels.len();
                let top = sample_row(&pixels, i, j, u);
                let bottom = sample_row(&pixels, j, i, u);
                let a = lerp_argb(pixels[i], pixels[j], u);
                let b = lerp_argb(pixels[j], pixels[i], u);
                assert_eq!(pack_argb(top), a);
                for v in 0..256 {
                    assert_eq!(
                        pack_argb(interpolate_lanes(top, bottom, v)),
                        lerp_argb(a, b, v)
                    );
                }
            }
        }
    }

    #[test]
    fn opaque_runs_and_mixed_alpha_match_scalar_compositing() {
        for width in [1, 31, 32, 33, 64, 97] {
            let background: Vec<u32> = (0..width as u32).map(|i| i * 0x010203).collect();
            for position in 0..=width {
                let mut src: Vec<u32> = (0..width as u32)
                    .map(|i| 0xff000000 | i * 0x020103)
                    .collect();
                if position < width {
                    src[position] = if position % 2 == 0 { 0 } else { 0x80402010 };
                }
                let mut actual = background.clone();
                composite_argb_row(&mut actual, &src);
                for i in 0..width {
                    assert_eq!(
                        actual[i],
                        over_argb(src[i], background[i]),
                        "width {width}, position {position}, pixel {i}"
                    );
                }
            }
        }
    }

    #[test]
    fn argb_scales_premultiplied_color_and_alpha_before_compositing() {
        let surface = Surface {
            premultiplied: true,
            size: (2, 2).into(),
            pixels: vec![0, 0x80800000, 0xff0000ff, 0xffffffff],
            ..Default::default()
        };
        // Pixel centers on a 3x3 grid are the four corners, four edge
        // midpoints and the average of all four premultiplied pixels.
        let expected = [
            [0x00ff00, 0x40bf00, 0x807f00],
            [0x007f80, 0x609f80, 0xc0bf80],
            [0x0000ff, 0x8080ff, 0xffffff],
        ];
        for (w, h) in [(2, 2), (3, 2), (2, 3), (3, 3)] {
            let mut canvas = Canvas::new((w, h).into());
            let bounds = Rectangle::from_size(canvas.size);
            canvas.fill(bounds, 0x00ff00);
            canvas.surface(1, bounds, &surface, bounds, 255);
            for y in 0..h {
                for x in 0..w {
                    let col = (x * 2 / (w - 1)) as usize;
                    let row = (y * 2 / (h - 1)) as usize;
                    assert_eq!(
                        canvas.pixels[(y * w + x) as usize],
                        expected[row][col],
                        "{w}x{h} at {x},{y}"
                    );
                }
            }
        }
    }

    #[test]
    fn argb_clipping_preserves_the_sampling_origin() {
        let surface = Surface {
            premultiplied: true,
            size: (4, 3).into(),
            pixels: (0..12).map(|i| 0xff000000 | i * 0x111111).collect(),
            ..Default::default()
        };
        for (w, h) in [(4, 3), (7, 3), (4, 5), (7, 5), (3, 2)] {
            let mut full = Canvas::new((w, h).into());
            let bounds = Rectangle::from_size(full.size);
            full.surface(1, bounds, &surface, bounds, 255);
            let mut clipped = Canvas::new(full.size);
            let clip = Rectangle::new((1, 0).into(), (w - 2, h - 1).into());
            clipped.surface(
                1,
                Rectangle::new((-1, -1).into(), full.size),
                &surface,
                clip,
                255,
            );
            for y in 0..h {
                for x in 0..w {
                    let expected = if clip.contains((x, y)) {
                        full.pixels[((y + 1) * w + x + 1) as usize]
                    } else {
                        0
                    };
                    assert_eq!(clipped.pixels[(y * w + x) as usize], expected);
                }
            }
        }
        assert_eq!(sample_axis(8191, 8192, 8192), (8191, 8191, 0));
    }

    #[test]
    fn rounded_clip_preserves_the_background_and_blends_all_four_edges() {
        let mut canvas = Canvas::new((40, 40).into());
        let bounds = Rectangle::from_size(canvas.size);
        canvas.fill(bounds, 0x0000ff);
        canvas.rounded(bounds, Corners::uniform(18), |canvas| {
            canvas.fill(bounds, 0xff0000);
        });
        for y in [0, 39] {
            let row = &canvas.pixels[y * 40..(y + 1) * 40];
            assert_eq!(row[0], 0x0000ff);
            assert_eq!(row[18], 0xff0000);
            assert_eq!(row[13], row[26]);
            let red = row[13] >> 16;
            assert!((100..120).contains(&red));
            assert_eq!(row[13] & 255, 255 - red);
        }
    }

    #[test]
    fn window_title_preserves_color_and_clip() {
        if senin_ui::emoji::lookup("❤️").is_none() {
            assert!(std::env::var_os("SENIN_TEST_EMOJI").is_none());
            return;
        }
        let font = Font::from_bytes(
            std::fs::read(crate::shell::FONT).unwrap(),
            Default::default(),
        )
        .unwrap();
        let bounds = Rectangle::new((0, 0).into(), (40, 28).into());
        let clip = Rectangle::new((4, 4).into(), (12, 18).into());
        let mut red = false;
        label_pixels(
            &font,
            bounds,
            clip,
            "❤️",
            20.,
            0xffffff,
            |x, y, [r, _, b, a]| {
                assert!(clip.contains((x, y)));
                red |= r > 150 && b < 90 && a > 150;
            },
        );
        assert!(red);
    }

    #[test]
    fn native_surface_keeps_pixels_at_one_to_one_scale() {
        let surface = Surface {
            premultiplied: false,
            size: (2, 2).into(),
            pixels: vec![0x112233, 0x445566, 0x778899, 0xaabbcc],
            revision: 1,
            patch: None,
            #[cfg(feature = "gbm-backend")]
            imported: None,
        };
        let mut canvas = Canvas::new((4, 4).into());
        canvas.surface_native(
            1,
            Rectangle::from_size(canvas.size),
            &surface,
            Rectangle::from_size(canvas.size),
            255,
        );
        assert_eq!(&canvas.pixels[..2], &[0x112233, 0x445566]);
        assert_eq!(canvas.pixels[2], 0);
        assert_eq!(canvas.pixels[4], 0x778899);
        assert_eq!(canvas.pixels[8], 0);
    }
}
