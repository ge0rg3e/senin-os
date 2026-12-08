use std::{io, os::unix::net::UnixStream, time::Duration};

use senin_ui::{
    Area, Canvas, BAR, BG, HEADER_HEIGHT, HOVER, LINE, MUTED, SELECT, TEAL, TEXT, WELL,
    WINDOW_GUTTER,
};
use tiny_skia::Pixmap;

use super::{Action, Media};

pub(super) const STAGE: u32 = 0x0d1214;
const HEADER: f32 = HEADER_HEIGHT;
const FOOTER: f32 = 63.0;

pub(super) struct Layout {
    w: f32,
    h: f32,
    stage: Area,
    open: Area,
    toggle: Area,
    pub timeline: Area,
    dialog: Area,
    submit: Area,
    cancel: Area,
}

impl Layout {
    pub fn viewport(&self) -> Area {
        self.stage.inset(8.0)
    }
}

fn paint_frame(canvas: &mut Canvas<'_>, area: Area, frame: &Pixmap) {
    if area.w <= 0.0 || area.h <= 0.0 {
        return;
    }
    if frame.width() as f32 > area.w || frame.height() as f32 > area.h {
        canvas.photo(area, frame);
        return;
    }
    let width = frame.width() as usize;
    let height = frame.height() as usize;
    let stride = canvas.pixels.width() as usize * 4;
    let left = (area.x + (area.w - width as f32) * 0.5).floor() as usize;
    let top = (area.y + (area.h - height as f32) * 0.5).floor() as usize;
    let pixels = canvas.pixels.data_mut();
    for (row, source) in frame.data().chunks_exact(width * 4).enumerate() {
        let start = (top + row) * stride + left * 4;
        pixels[start..start + source.len()].copy_from_slice(source);
    }
}

impl Media {
    pub(super) fn layout(&self) -> Option<Layout> {
        let config = self.config?;
        let (w, h) = (config.width as f32, config.height as f32);
        let footer = h - FOOTER;
        let dialog_w = (w - 24.0).clamp(180.0, 460.0);
        let dialog = Area::new((w - dialog_w) * 0.5, (h - 160.0) * 0.5, dialog_w, 160.0);
        Some(Layout {
            w,
            h,
            stage: Area::new(0.0, HEADER, w, (footer - HEADER).max(0.0)),
            open: Area::new(w - WINDOW_GUTTER - 106.0, 7.0, 90.0, 30.0),
            toggle: Area::new(16.0, footer + 11.0, 84.0, 41.0),
            timeline: Area::new(110.0, footer + 9.0, (w - 210.0).max(1.0), 45.0),
            dialog,
            submit: Area::new(dialog.x + dialog.w - 99.0, dialog.y + 110.0, 81.0, 34.0),
            cancel: Area::new(dialog.x + 18.0, dialog.y + 110.0, 81.0, 34.0),
        })
    }

    pub(super) fn hit(&self) -> Option<Action> {
        let layout = self.layout()?;
        let point = self.pointer;
        if self.dialog.is_some() {
            if layout.submit.contains(point) {
                return Some(Action::Submit);
            }
            if layout.cancel.contains(point) {
                return Some(Action::Cancel);
            }
            return None;
        }
        if layout.open.contains(point) {
            Some(Action::Open)
        } else if self.video() && layout.toggle.contains(point) {
            Some(Action::Toggle)
        } else if self.duration().is_some() && self.video() && layout.timeline.contains(point) {
            Some(Action::Seek)
        } else {
            None
        }
    }

    fn button(
        &self,
        canvas: &mut Canvas<'_>,
        area: Area,
        action: Action,
        label: &str,
        primary: bool,
    ) {
        let hovered = self.hit() == Some(action);
        let color = match (self.pressed == Some(action) && hovered, hovered, primary) {
            (true, _, _) => 0x376053,
            (_, true, _) => HOVER,
            (_, _, true) => SELECT,
            _ => WELL,
        };
        canvas.fill(area, 8.0, color);
        canvas.text(
            area.inset(6.0),
            label,
            13.0,
            if primary { TEAL } else { TEXT },
            true,
            true,
        );
    }

    pub(super) fn present(&mut self, stream: &mut UnixStream, repaint: bool) -> io::Result<()> {
        let Some(config) = self.config else {
            return Ok(());
        };
        let layout = self.layout().expect("configured media window");
        let cached = self
            .frame
            .take()
            .filter(|frame| frame.width() == config.width && frame.height() == config.height);
        let repaint = repaint || cached.is_none();
        let pixmap = cached
            .or_else(|| Pixmap::new(config.width, config.height))
            .ok_or_else(|| io::Error::other("could not allocate media window"))?;
        let mut canvas = Canvas::new(pixmap, 1.0, &self.fonts);
        if repaint {
            self.chrome(&mut canvas, &layout);
        }
        if let Some(frame) = &self.decoded {
            paint_frame(&mut canvas, layout.viewport(), frame);
        }
        canvas.fill(
            Area::new(0.0, layout.h - FOOTER, layout.w, FOOTER),
            0.0,
            BAR,
        );
        canvas.fill(Area::new(0.0, layout.h - FOOTER, layout.w, 1.0), 0.0, LINE);
        self.controls(&mut canvas, &layout);
        if let Some(path) = &self.dialog {
            self.path_dialog(&mut canvas, &layout, path);
        }
        if repaint {
            self.chrome
                .paint(canvas.pixels.data_mut(), config.width, config.height);
        }
        senin_display::present(stream, config, canvas.pixels.data())?;
        self.frame = Some(canvas.pixels);
        Ok(())
    }

    fn chrome(&self, canvas: &mut Canvas<'_>, layout: &Layout) {
        canvas.fill(Area::new(0.0, 0.0, layout.w, layout.h), 0.0, BAR);
        canvas.fill(layout.stage, 0.0, STAGE);
        canvas.fill(Area::new(0.0, HEADER - 1.0, layout.w, 1.0), 0.0, LINE);
        let name = self
            .source
            .as_ref()
            .map_or_else(|| "Media".to_owned(), |media| media.name());
        canvas.text(
            Area::new(16.0, 0.0, layout.w - WINDOW_GUTTER - 132.0, HEADER),
            &name,
            17.0,
            TEXT,
            true,
            false,
        );
        self.button(canvas, layout.open, Action::Open, "Open…", false);
        if self.decoded.is_none() {
            let y = layout.stage.y + (layout.stage.h - 42.0) * 0.5;
            let title = if self.loading || self.playback.is_some() {
                "Opening media…"
            } else {
                "Open a photo or clip"
            };
            canvas.text(
                Area::new(15.0, y, layout.w - 30.0, 33.0),
                title,
                21.0,
                TEXT,
                true,
                true,
            );
        }
    }

    fn controls(&self, canvas: &mut Canvas<'_>, layout: &Layout) {
        let message = self
            .error
            .as_deref()
            .or(self.loading.then_some("Reading media…"));
        let footer = Area::new(16.0, layout.h - FOOTER, layout.w - 32.0, FOOTER);
        if let Some(message) = message {
            canvas.text(
                footer,
                message,
                13.0,
                if self.error.is_some() {
                    0xf2aca0
                } else {
                    MUTED
                },
                false,
                false,
            );
            return;
        }
        if !self.video() {
            if let Some(source) = self.source.as_ref().filter(|_| self.decoded.is_some()) {
                let dimensions = format!("{} × {}", source.original.0, source.original.1);
                canvas.text(footer, &dimensions, 12.0, MUTED, false, false);
            }
            return;
        }
        self.button(
            canvas,
            layout.toggle,
            Action::Toggle,
            if self.playing() { "Pause" } else { "Play" },
            true,
        );
        let position = self.scrub.unwrap_or(self.position);
        if let Some(duration) = self.duration() {
            let area = layout.timeline;
            let track = Area::new(area.x, area.y + area.h * 0.5 - 2.0, area.w, 4.0);
            let fraction = (position.as_secs_f64() / duration.as_secs_f64()).clamp(0.0, 1.0) as f32;
            let progress = track.w * fraction;
            let active = self.hit() == Some(Action::Seek) || self.scrub.is_some();
            canvas.fill(track, 2.0, if active { HOVER } else { WELL });
            canvas.fill(Area::new(track.x, track.y, progress, track.h), 2.0, TEAL);
            canvas.fill(
                Area::new(track.x + progress - 5.0, track.y - 3.0, 10.0, 10.0),
                5.0,
                TEAL,
            );
        }
        let time = self.duration().map_or_else(
            || timestamp(position),
            |end| format!("{} / {}", timestamp(position), timestamp(end)),
        );
        canvas.text(
            Area::new(layout.w - 91.0, footer.y, 82.0, FOOTER),
            &time,
            11.0,
            MUTED,
            false,
            true,
        );
    }

    fn path_dialog(&self, canvas: &mut Canvas<'_>, layout: &Layout, path: &str) {
        canvas.dim(130);
        let panel = layout.dialog;
        canvas.fill(panel, 13.0, LINE);
        canvas.fill(panel.inset(1.0), 12.0, BG);
        canvas.text(
            Area::new(panel.x + 18.0, panel.y + 13.0, panel.w - 36.0, 27.0),
            "Open media",
            17.0,
            TEXT,
            true,
            false,
        );
        let input = Area::new(panel.x + 18.0, panel.y + 53.0, panel.w - 36.0, 37.0);
        canvas.fill(input, 7.0, SELECT);
        canvas.fill(input.inset(1.0), 6.0, STAGE);
        let tail = path
            .char_indices()
            .rev()
            .nth(((input.w - 18.0) / 8.0).max(1.0) as usize);
        let path = tail.map_or(path, |(start, _)| &path[start..]);
        let (value, color) = if path.is_empty() {
            ("Path to a photo or clip", MUTED)
        } else {
            (path, TEXT)
        };
        canvas.text(input.inset(8.0), value, 14.0, color, false, false);
        self.button(canvas, layout.cancel, Action::Cancel, "Cancel", false);
        self.button(canvas, layout.submit, Action::Submit, "Open", true);
    }
}

fn timestamp(time: Duration) -> String {
    let seconds = time.as_secs();
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
