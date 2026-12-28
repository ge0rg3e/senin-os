use unicode_segmentation::UnicodeSegmentation;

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
            let mut last = String::new();
            let mut used = measure("…") + measure(suffix);
            for cluster in rest.graphemes(true) {
                used += measure(cluster);
                if used > width {
                    break;
                }
                last.push_str(cluster);
            }
            lines.push(format!("{}…{suffix}", last.trim_end()));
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
            lines("2026-12-28 17-11-40.mp4", 17., true, measure).0,
            ["2026-12-28", "17-11-40.mp4"]
        );
        let name = "yurasoop-minimal-tech-ambient-519878.mp3";
        let (short, clipped) = lines(name, 17., true, measure);
        assert!(clipped);
        assert_eq!(short, ["yurasoop-minimal-", "tech-ambient….mp3"]);
        assert_eq!(lines(name, 17., false, measure).0.concat(), name);
    }

    #[test]
    fn hard_wrap_keeps_graphemes_and_short_names() {
        assert_eq!(lines("a👩‍💻éxyz", 3., true, measure).0, ["a👩‍💻é", "xyz"]);
        assert_eq!(lines("notes.txt", 12., true, measure).0, ["notes.txt"]);
    }
}
