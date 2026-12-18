use std::{io, os::unix::net::UnixStream, time::Duration};

use senin_ui::{
    Area, Canvas, BAR, BG, HEADER_HEIGHT, HOVER, LINE, MUTED, SELECT, TEAL, TEXT, WELL,
    WINDOW_GUTTER,
};
use tiny_skia::Pixmap;

use super::{Action, Media};

pub(super) const STAGE: u32 = BG;
const HEADER: f32 = HEADER_HEIGHT;
const FOOTER: f32 = 78.0;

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
        self.stage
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
    pub(super) fn toolbar_left(&self, width: f32) -> f32 {
        let count = if self.source.as_ref().is_some_and(|s| s.still) {
            4
        } else {
            2
        };
        width - WINDOW_GUTTER - 18. - 34. * count as f32
    }

    pub(super) fn layout(&self) -> Option<Layout> {
        let config = self.config?;
        let (w, h) = (config.width as f32, config.height as f32);
        let footer = h - FOOTER;
        let dialog_w = (w - 24.0).clamp(180.0, 460.0);
        let dialog = Area::new((w - dialog_w) * 0.5, (h - 160.0) * 0.5, dialog_w, 160.0);
        Some(Layout {
            w,
            h,
            stage: Area::new(
                12.,
                HEADER + 1.,
                (w - 24.).max(1.),
                (footer - HEADER - 1.).max(0.0),
            ),
            open: Area::new(self.toolbar_left(w), 6., 32., 32.),
            toggle: Area::new(16.0, footer + 11.0, 84.0, 41.0),
            timeline: Area::new(110.0, footer + 9.0, (w - 210.0).max(1.0), 45.0),
            dialog,
            submit: Area::new(dialog.x + dialog.w - 99.0, dialog.y + 110.0, 81.0, 34.0),
            cancel: Area::new(dialog.x + 18.0, dialog.y + 110.0, 81.0, 34.0),
        })
    }

    fn tools(&self, l: &Layout) -> Vec<(Area, Action, &'static str)> {
        let mut items = Vec::new();
        for (action, name) in [
            (Action::Open, "open"),
            (Action::Rotate, "rotate"),
            (Action::Zoom, if self.zoom { "fit" } else { "zoom" }),
            (Action::Expand, "expand"),
        ] {
            if matches!(action, Action::Rotate | Action::Zoom)
                && self.source.as_ref().is_none_or(|s| !s.still)
            {
                continue;
            }
            items.push((
                Area::new(l.open.x + 34. * items.len() as f32, 6., 32., 32.),
                action,
                name,
            ));
        }
        if !self.video() && !self.gallery.is_empty() && !self.loading {
            for (x, action, icon) in [
                (l.w - 122., Action::Previous, "left"),
                (l.w - 50., Action::Next, "right"),
            ] {
                items.push((Area::new(x, l.h - 56., 32., 32.), action, icon));
            }
            let count = self
                .gallery
                .len()
                .min(((l.w - 260.) / 66.).clamp(0., 5.) as usize);
            let start = self
                .index
                .saturating_sub(count / 2)
                .min(self.gallery.len() - count);
            for i in 0..count {
                items.push((
                    Area::new(
                        (l.w - count as f32 * 66.) / 2. + 4. + i as f32 * 66.,
                        l.h - 57.,
                        58.,
                        35.,
                    ),
                    Action::At(start + i),
                    "",
                ));
            }
        }
        items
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
        if let Some((_, action, _)) = self
            .tools(&layout)
            .into_iter()
            .find(|(a, _, _)| a.contains(point))
        {
            Some(action)
        } else if !self.video() && self.decoded.is_some() && layout.stage.contains(point) {
            Some(Action::Zoom)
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
        canvas.appearance(self.settings);
        if repaint {
            self.chrome(&mut canvas, &layout);
        }
        if let Some(frame) = &self.decoded {
            if self.video() {
                paint_frame(&mut canvas, layout.viewport(), frame);
            } else {
                let mut rotated = None;
                if self.rotation != 0 {
                    let (w, h) = (frame.width(), frame.height());
                    let mut out = if self.rotation % 2 == 1 {
                        Pixmap::new(h, w)
                    } else {
                        Pixmap::new(w, h)
                    }
                    .unwrap();
                    let (dx, dy) = match self.rotation {
                        1 => (h, 0),
                        2 => (w, h),
                        _ => (0, w),
                    };
                    out.draw_pixmap(
                        0,
                        0,
                        frame.as_ref(),
                        &Default::default(),
                        tiny_skia::Transform::from_rotate(self.rotation as f32 * 90.)
                            .post_translate(dx as f32, dy as f32),
                        None,
                    );
                    rotated = Some(out);
                }
                let image = rotated.as_ref().unwrap_or(frame);
                let a = layout.viewport();
                let w = image.width() as f32;
                let h = image.height() as f32;
                let ratio = if self.zoom {
                    1.
                } else {
                    (a.w / w).min(a.h / h)
                };
                let width = (ratio * w).min(a.w);
                let height = (ratio * h).min(a.h);
                canvas.photo_cropped(
                    Area::new(
                        a.x + (a.w - width) / 2.,
                        a.y + (a.h - height) / 2.,
                        width,
                        height,
                    ),
                    ratio,
                    image,
                    11.,
                );
            }
        }
        canvas.fill(
            Area::new(0.0, layout.h - FOOTER, layout.w, FOOTER),
            0.0,
            BAR,
        );
        for (a, action, icon) in self.tools(&layout) {
            if a.contains(self.pointer) {
                canvas.fill(a, 9., HOVER);
            }
            if let Action::At(i) = action {
                if let Some(pic) = &self.thumbs[i] {
                    canvas.photo_rounded(a, pic, 6.);
                } else {
                    canvas.fill(a, 6., WELL);
                }
                if i == self.index {
                    canvas.outline_alpha(a.inset(-3.), 9., TEAL, 255);
                    canvas.outline_alpha(a.inset(-4.), 10., TEAL, 255);
                }
            } else {
                canvas.icon(a.x + 16., a.y + 16., 17., icon, MUTED);
            }
        }
        self.controls(&mut canvas, &layout);
        if let Some(path) = &self.dialog {
            self.path_dialog(&mut canvas, &layout, path);
        }
        if repaint {
            self.chrome.paint(
                canvas.pixels.data_mut(),
                config.width,
                config.height,
                senin_ui::Mark::Media,
                self.settings.get(senin_display::Setting::LightTheme) != 0,
            );
        }
        senin_display::present(stream, config, canvas.pixels.data())?;
        self.frame = Some(canvas.pixels);
        Ok(())
    }

    fn chrome(&self, canvas: &mut Canvas<'_>, layout: &Layout) {
        canvas.fill(Area::new(0.0, 0.0, layout.w, layout.h), 0.0, BAR);
        canvas.fill(
            layout.stage,
            0.0,
            if self.source.is_none() { BG } else { STAGE },
        );
        canvas.text(
            Area::new(45., 0., 60., HEADER),
            "Media",
            13.5,
            TEXT,
            true,
            false,
        );
        canvas.fill(Area::new(layout.w - 126., 14., 1., 17.), 0., 0x404143);
        if let Some(source) = &self.source {
            canvas.fill(Area::new(108., 14., 1., 17.), 0., 0x404143);
            canvas.text(
                Area::new(121., 0., layout.open.x - 126., HEADER),
                &source.name(),
                12.5,
                TEXT,
                false,
                false,
            );
        }
        if self.decoded.is_none() {
            let y = layout.stage.y + layout.stage.h * 0.5 + 6.;
            if layout.stage.h > 154. {
                let x = layout.w / 2.;
                canvas.fill(Area::new(x - 32., y - 76., 64., 64.), 20., 0x302b49);
                senin_ui::Mark::Media.draw(&mut canvas.pixels.as_mut(), x - 16., y - 60., 32.);
                if self.source.is_none() && !self.loading {
                    canvas.text(
                        Area::new(12., y + 34., layout.w - 24., 22.),
                        "Choose a file with Ctrl + O",
                        13.,
                        MUTED,
                        false,
                        true,
                    );
                }
            }
            let title = if self.loading || self.playback.is_some() {
                "Opening media…"
            } else {
                "Open a photo or clip"
            };
            canvas.text(
                Area::new(15.0, y, layout.w - 30.0, 33.0),
                title,
                19.0,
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
                let dimensions = format!("{} × {} px", source.original.0, source.original.1);
                canvas.text(
                    Area::new(19., footer.y, 125., FOOTER),
                    &dimensions,
                    11.5,
                    MUTED,
                    false,
                    false,
                );
                if !self.gallery.is_empty() {
                    canvas.text(
                        Area::new(layout.w - 90., footer.y, 40., FOOTER),
                        &format!("{} / {}", self.index + 1, self.gallery.len()),
                        11.,
                        TEXT,
                        false,
                        true,
                    );
                }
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
            14.0,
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
