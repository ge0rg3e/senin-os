use senin_ui::Pixmap;

pub fn png_size(bytes: &[u8], max: u32) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        && bytes.get(16..24).is_some_and(|size| {
            size.chunks_exact(4)
                .all(|n| (1..=max).contains(&u32::from_be_bytes(n.try_into().unwrap())))
        })
}

/// Keep smaller levels while the details page is open. Sampling the original
/// directly loses small strokes and makes thumbnails shimmer during resize.
pub struct Photo(Vec<Pixmap>);

impl Photo {
    pub fn decode(bytes: &[u8]) -> Self {
        Self::levels(Pixmap::decode_png(bytes).expect("bundled screenshot"))
    }
    pub fn remote(bytes: &[u8]) -> Option<Self> {
        if png_size(bytes, 3072) {
            return Pixmap::decode_png(bytes).ok().map(Self::levels);
        }
        if !bytes.starts_with(&[0xff, 0xd8]) {
            return None;
        }
        let mut decoder = jpeg_decoder::Decoder::new(bytes);
        decoder.set_max_decoding_buffer_size(24 * 1024 * 1024);
        decoder.read_info().ok()?;
        let info = decoder.info()?;
        if info.width > 3072
            || info.height > 3072
            || info.pixel_format != jpeg_decoder::PixelFormat::RGB24
        {
            return None;
        }
        let rgb = decoder.decode().ok()?;
        let mut img = Pixmap::new(info.width.into(), info.height.into())?;
        for (src, dst) in rgb.chunks_exact(3).zip(img.data_mut().chunks_exact_mut(4)) {
            dst[..3].copy_from_slice(src);
            dst[3] = 255;
        }
        Some(Self::levels(img))
    }
    fn levels(image: Pixmap) -> Self {
        let mut levels = vec![image];
        while let Some(src) = levels
            .last()
            .filter(|image| image.width() >= 160 && image.height() >= 2)
        {
            let (w, h) = (src.width() / 2, src.height() / 2);
            let mut half = Pixmap::new(w, h).unwrap();
            let stride = src.width() as usize * 4;
            for (row, out) in src
                .data()
                .chunks_exact(stride * 2)
                .zip(half.data_mut().chunks_exact_mut(w as usize * 4))
            {
                for (pair, pixel) in row[..stride]
                    .chunks_exact(8)
                    .zip(row[stride..].chunks_exact(8))
                    .zip(out.chunks_exact_mut(4))
                {
                    let (a, b) = pair;
                    for k in 0..4 {
                        pixel[k] =
                            ((a[k] as u16 + a[k + 4] as u16 + b[k] as u16 + b[k + 4] as u16 + 2)
                                / 4) as u8;
                    }
                }
            }
            levels.push(half);
        }
        Self(levels)
    }

    pub fn at(&self, width: f32) -> &Pixmap {
        self.0
            .iter()
            .rev()
            .find(|p| p.width() as f32 >= width * 0.8)
            .unwrap_or(&self.0[0])
    }
}
