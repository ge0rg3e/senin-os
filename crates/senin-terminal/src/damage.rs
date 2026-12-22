use senin_display::{Configure, Region};
use std::io::{self, Write};

#[derive(Default)]
pub(super) struct PreviousFrame {
    config: Option<Configure>,
    pixels: Vec<u8>,
}

impl PreviousFrame {
    pub fn present(
        &mut self,
        stream: &mut impl Write,
        config: Configure,
        pixels: &[u8],
    ) -> io::Result<()> {
        // Every configure serial needs its own complete initial buffer.
        if self.config != Some(config) || self.pixels.len() != pixels.len() {
            senin_display::present(stream, config, pixels)?;
            self.pixels.clear();
            self.pixels.extend_from_slice(pixels);
            self.config = Some(config);
            return Ok(());
        }
        // Whole scanlines keep the patch contiguous, even for a scrolling terminal.
        let stride = config.width as usize * 4;
        let mut rows = pixels
            .chunks_exact(stride)
            .zip(self.pixels.chunks_exact(stride));
        let Some(first) = rows.position(|(a, b)| a != b) else {
            return Ok(());
        };
        let end = rows
            .rposition(|(a, b)| a != b)
            .map_or(first + 1, |last| first + last + 2);
        let range = first * stride..end * stride;
        let region = Region {
            x: 0,
            y: first as u16,
            width: config.width as u16,
            height: (end - first) as u16,
        };
        senin_display::present_region(stream, config, region, &pixels[range.clone()])?;
        self.pixels[range.clone()].copy_from_slice(&pixels[range]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sends_only_changed_rows_and_resets_on_configure() {
        let mut previous = PreviousFrame::default();
        let mut stream = Vec::new();
        let mut config = Configure {
            serial: 1,
            width: 3,
            height: 5,
        };
        let mut pixels = [0; 60];
        previous.present(&mut stream, config, &pixels).unwrap();
        assert_eq!(stream[0], 3);
        stream.clear();
        previous.present(&mut stream, config, &pixels).unwrap();
        assert!(stream.is_empty());
        for (start, end) in [(1, 2), (0, 5), (4, 5)] {
            pixels[start * 12] ^= 1;
            pixels[end * 12 - 1] ^= 2;
            previous.present(&mut stream, config, &pixels).unwrap();
            let mut expected = Vec::new();
            senin_display::present_region(
                &mut expected,
                config,
                Region {
                    x: 0,
                    y: start as u16,
                    width: 3,
                    height: (end - start) as u16,
                },
                &pixels[start * 12..end * 12],
            )
            .unwrap();
            assert_eq!(stream, expected);
            stream.clear();
        }
        config.serial += 1;
        previous.present(&mut stream, config, &pixels).unwrap();
        assert_eq!(stream[0], 3);
    }
}
