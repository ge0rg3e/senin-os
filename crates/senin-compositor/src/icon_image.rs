use std::io;
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

pub fn from_png(png: &[u8], size: u32) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut icon = Pixmap::decode_png(png)?;
    while icon.width().max(icon.height()) > size * 2 {
        let width = icon.width().div_ceil(2);
        let height = icon.height().div_ceil(2);
        icon = scale(&icon, width, height, FilterQuality::Bilinear)?;
    }
    let mut bytes = scale(&icon, size, size, FilterQuality::Bicubic)?.take();
    for pixel in bytes.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Ok(bytes)
}

fn scale(source: &Pixmap, width: u32, height: u32, quality: FilterQuality) -> io::Result<Pixmap> {
    let mut image = Pixmap::new(width, height)
        .ok_or_else(|| io::Error::other("could not allocate the resized icon"))?;
    let factor = (width as f32 / source.width() as f32).min(height as f32 / source.height() as f32);
    let x = (width as f32 - source.width() as f32 * factor) * 0.5;
    let y = (height as f32 - source.height() as f32 * factor) * 0.5;
    image.draw_pixmap(
        0,
        0,
        source.as_ref(),
        &PixmapPaint {
            quality,
            ..PixmapPaint::default()
        },
        Transform::from_scale(factor, factor).post_translate(x, y),
        None,
    );
    Ok(image)
}
