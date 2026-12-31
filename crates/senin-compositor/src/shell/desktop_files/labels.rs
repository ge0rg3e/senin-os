use unicode_segmentation::UnicodeSegmentation;

pub(super) const FONT_SIZE: f32 = 13.;
pub(super) const LINE: i32 = 17;
pub(super) const WIDTH: i32 = 120;

fn split(text: &str, width: f32, measure: &impl Fn(&str) -> f32) -> usize {
    let mut used = 0.;
    let mut boundary = None;
    for (i, cluster) in text.grapheme_indices(true) {
        used += measure(cluster);
        if used > width && i > 0 {
            // Keep a timestamp or word intact when the remainder fits on line two.
            if let Some(space) = text[..i].rfind(' ') {
                if measure(&text[space + 1..]) <= width {
                    return space + 1;
                }
            }
            return boundary.unwrap_or(i);
        }
        if matches!(cluster, " " | "-" | "_") {
            boundary = Some(i + cluster.len());
        }
    }
    text.len()
}

pub(super) fn lines(
    name: &str,
    width: f32,
    compact: bool,
    measure: impl Fn(&str) -> f32,
) -> (Vec<String>, bool) {
    let mut lines = Vec::new();
    let mut rest = name;
    while !rest.is_empty() {
        let end = split(rest, width, &measure);
        if compact && lines.len() == 1 && end < rest.len() {
            let suffix = name
                .rfind('.')
                .map(|i| &name[i..])
                .filter(|ext| ext.len() > 1 && measure(ext) + measure("…") < width)
                .unwrap_or("");
            // Keep a trailing identifier when it distinguishes similarly named files.
            let stem = rest.strip_suffix(suffix).unwrap_or(rest);
            let suffix = stem
                .rsplit_once(['-', '_', ' '])
                .filter(|(prefix, _)| measure(prefix) + measure("…") + measure(suffix) > width)
                .map(|(_, tail)| tail)
                .filter(|tail| {
                    !tail.is_empty()
                        && tail.chars().all(|c| c.is_ascii_digit())
                        && measure(tail) + measure(suffix) + measure("…") < width * 0.75
                })
                .map_or_else(|| suffix.to_owned(), |tail| format!("{tail}{suffix}"));
            let mut last = String::new();
            let mut used = measure("…") + measure(&suffix);
            for cluster in rest.graphemes(true) {
                used += measure(cluster);
                if used > width {
                    break;
                }
                last.push_str(cluster);
            }
            lines.push(format!(
                "{}…{suffix}",
                last.trim_end_matches([' ', '-', '_', '.'])
            ));
            return (lines, true);
        }
        lines.push(rest[..end].trim_end().to_owned());
        rest = &rest[end..];
    }
    (lines, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn measure(s: &str) -> f32 {
        s.graphemes(true).count() as f32
    }

    #[test]
    fn timestamp_and_extension() {
        assert_eq!(
            lines("2000-01-01 00-00-00.mp4", 17., true, measure).0,
            ["2000-01-01", "00-00-00.mp4"]
        );
        let name = "abcdefgh-abcdefg-abcd-abcdefg-123456.mp3";
        let (short, clipped) = lines(name, 17., true, measure);
        assert!(clipped);
        assert_eq!(short, ["abcdefgh-abcdefg-", "abcd-abcdefg….mp3"]);
        assert_eq!(lines(name, 17., false, measure).0.concat(), name);
        let (short, clipped) = lines(
            "abcdefgh-abcd-abcdefghi-jklm-no-12345.jpg",
            16.,
            true,
            measure,
        );
        assert!(clipped);
        assert_eq!(short, ["abcdefgh-abcd-", "abcdef…12345.jpg"]);
    }

    #[test]
    fn hard_wrap_keeps_graphemes_and_short_names() {
        assert_eq!(lines("a👩‍💻éxyz", 3., true, measure).0, ["a👩‍💻é", "xyz"]);
        assert_eq!(lines("notes.txt", 12., true, measure).0, ["notes.txt"]);
    }
}

// A soft halo with slightly more weight below the baseline keeps the
// letter counters open. Composite once so adjacent strokes never stack.
pub(super) fn outlined(dst: &mut [u8], stride: i32, origin: super::Point, glyphs: &[u8]) {
    const W: usize = WIDTH as usize;
    const H: usize = LINE as usize;
    let mut outline = [0u8; W * H];
    for (i, pixel) in glyphs.chunks_exact(4).enumerate() {
        if pixel[3] == 0 {
            continue;
        }
        let (x, y) = (i % W, i / W);
        const HALO: [[u16; 5]; 5] = [
            [0, 6, 12, 6, 0],
            [8, 42, 76, 42, 8],
            [20, 94, 144, 94, 20],
            [24, 98, 152, 98, 24],
            [10, 38, 56, 38, 10],
        ];
        for j in y.saturating_sub(2)..=(y + 2).min(H - 1) {
            for k in x.saturating_sub(2)..=(x + 2).min(W - 1) {
                let weight = HALO[j + 2 - y][k + 2 - x];
                let alpha = (u16::from(pixel[3]) * weight / 255) as u8;
                outline[j * W + k] = outline[j * W + k].max(alpha);
            }
        }
    }
    for (i, fg) in glyphs.chunks_exact(4).enumerate() {
        if outline[i] == 0 && fg[3] == 0 {
            continue;
        }
        let offset =
            ((origin.y as usize + i / W) * stride as usize + origin.x as usize + i % W) * 4;
        let dst = &mut dst[offset..offset + 4];
        let ink = u16::from(fg[3]);
        let border = u16::from(outline[i]) * (255 - ink) / 255;
        let rest = 255 - ink - border;
        for c in 0..4 {
            dst[c] = (u16::from(fg[c])
                + u16::from(dst[c]) * rest / 255
                + if c == 3 { border } else { 0 }) as u8;
        }
    }
}

#[test]
fn desktop_halo_fades_without_darkening_the_glyph_or_distant_pixels() {
    let mut glyphs = vec![0; (WIDTH * LINE * 4) as usize];
    let center = (WIDTH as usize * 6 + 30) * 4;
    glyphs[center..center + 4].fill(255);
    let mut pixels = vec![0; glyphs.len()];
    outlined(&mut pixels, WIDTH, (0, 0).into(), &glyphs);
    assert_eq!(&pixels[center..center + 4], &[255; 4]);
    let a = |i: usize| pixels[i + 3];
    for step in [4, WIDTH as usize * 4] {
        assert!(a(center + step) < 180 && a(center + step) > a(center + 2 * step));
        assert!(a(center + 2 * step) > 0);
        assert_eq!(a(center + 3 * step), 0);
    }
    assert!(a(center + WIDTH as usize * 4) > a(center - WIDTH as usize * 4));
}
