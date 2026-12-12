mod bus;
use super::{rounded, Image, Key, LabelStyle, NamedKey, Panel, Point, Rectangle, Shell, Size};
use std::{
    collections::VecDeque,
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

enum Message {
    New(u32, String, String, String),
    Close(u32),
}

struct Notice {
    id: u32,
    title: String,
    body: String,
}

pub(super) struct Center {
    inbox: Receiver<Message>,
    history: VecDeque<Notice>,
    banner: Option<Instant>,
    open: bool,
    offset: usize,
    pub(super) image: Option<Image>,
}

const HEADER: i32 = 97;
const ROW: i32 = 66;

impl Center {
    pub(super) fn spoken_control(&self) -> Option<String> {
        self.open.then(|| {
            self.history.get(self.offset).map_or_else(
                || "Notification Center. No notifications".into(),
                |notice| format!("Notification Center. {}", notice.title),
            )
        })
    }

    pub(super) fn new(session: bool) -> Self {
        let (tx, inbox) = mpsc::sync_channel(32);
        if session || std::env::var_os("SENIN_TEST_NOTIFICATIONS").is_some() {
            std::thread::spawn(move || {
                if let Err(error) = bus::listen(tx) {
                    tracing::warn!(%error, "Application notifications unavailable");
                }
            });
        }
        Self {
            inbox,
            history: VecDeque::new(),
            banner: None,
            open: false,
            offset: 0,
            image: None,
        }
    }

    pub(super) fn close(&mut self) {
        self.open = false;
        self.offset = 0;
        self.image = None;
    }

    pub(super) fn poll(&mut self, quiet: bool) -> bool {
        let mut changed = self
            .banner
            .take_if(|until| *until <= Instant::now())
            .is_some();
        for message in self.inbox.try_iter().take(32) {
            changed = true;
            match message {
                Message::New(id, app, summary, body) => {
                    self.history.retain(|n| n.id != id);
                    let title = if app.is_empty() || app == summary {
                        summary
                    } else {
                        format!("{app}  ·  {summary}")
                    };
                    self.history.push_front(Notice { id, title, body });
                    self.history.truncate(50);
                    self.offset = 0;
                    self.banner =
                        (!quiet && !self.open).then(|| Instant::now() + Duration::from_secs(5));
                }
                Message::Close(id) => {
                    if self.history.front().is_some_and(|n| n.id == id) {
                        self.banner = None;
                    }
                    self.history.retain(|n| n.id != id);
                    self.offset = self.offset.min(self.history.len().saturating_sub(1));
                }
            }
        }
        if changed {
            self.image = None;
        }
        changed
    }

    pub(super) fn bounds(&self, size: Size) -> Option<Rectangle> {
        if (!self.open && self.banner.is_none()) || size.w < 320 || size.h < 240 {
            return None;
        }
        let width = (size.w - 32).min(362);
        let height = if self.open {
            let count = ((size.h - 100 - HEADER) / ROW)
                .clamp(1, 6)
                .min(self.history.len().max(1) as i32);
            HEADER + count * ROW
        } else {
            80
        };
        Some(Rectangle::new(
            (size.w - 16 - width, 16).into(),
            (width, height).into(),
        ))
    }

    pub(super) fn scroll(&mut self, direction: bool, size: Size) {
        let Some(bounds) = self.bounds(size).filter(|_| self.open) else {
            return;
        };
        let count = ((bounds.size.h - HEADER) / ROW) as usize;
        self.offset = if direction {
            (self.offset + 1).min(self.history.len().saturating_sub(count))
        } else {
            self.offset.saturating_sub(1)
        };
        self.image = None;
    }

    pub(super) fn panel(&self, size: Size) -> Option<Panel<'_>> {
        Some(Panel {
            bounds: self.bounds(size)?,
            image: self.image.as_ref()?,
            opacity: 255,
        })
    }
}

impl Shell {
    pub(super) fn toggle_center(&mut self) {
        self.keyboard = Default::default();
        let open = !self.center.open;
        self.close_panels();
        self.center.open = open;
        self.center.banner = None;
    }

    fn quiet(&mut self) {
        let current = &mut self.preferences.current;
        current.quiet = !current.quiet;
        self.preferences.enqueue_save();
        self.center.image = None;
    }

    pub(super) fn center_key(&mut self, key: Key) -> bool {
        if !self.center.open {
            return false;
        }
        match key {
            Key::Named(NamedKey::Escape) => self.center.close(),
            Key::Named(NamedKey::Down | NamedKey::Up) => self
                .center
                .scroll(key == Key::Named(NamedKey::Down), self.size),
            Key::Text('d' | 'D') => self.quiet(),
            Key::Named(NamedKey::Delete) => self.clear_history(),
            _ => {}
        }
        true
    }

    fn clear_history(&mut self) {
        self.center.history.clear();
        self.center.offset = 0;
        self.center.image = None;
    }

    pub(super) fn center_press(&mut self, size: Size, point: Point<f64>) -> bool {
        let Some(bounds) = self
            .center
            .bounds(size)
            .filter(|b| b.to_f64().contains(point))
        else {
            self.center.close();
            return false;
        };
        let local = point - bounds.loc.to_f64();
        if !self.center.open {
            self.toggle_center();
        } else if local.y < 48. && local.x > f64::from(bounds.size.w - 88) {
            self.clear_history();
        } else if (48.0..86.0).contains(&local.y) {
            self.quiet();
        }
        true
    }

    pub(super) fn draw_center(&mut self, output: Size) {
        let Some(bounds) = self.center.bounds(output) else {
            return;
        };
        let size = bounds.size;
        if self
            .center
            .image
            .as_ref()
            .is_some_and(|img| img.size == size)
        {
            return;
        }
        let w = size.w;
        let mut pixels = self.glass(size);
        let label = |pixels: &mut [u8], x, y, width, text: &str, pt, color| {
            self.draw_text(
                pixels,
                w,
                Rectangle::new((x, y).into(), (width, 23).into()),
                text,
                LabelStyle {
                    size: pt,
                    color: self.dock_ink(color),
                    centered: false,
                },
            );
        };
        let main = [246, 248, 255, 255];
        let sub = [190, 201, 218, 255];
        let mut y = 10;
        if self.center.open {
            label(&mut pixels, 19, 14, w - 110, "Notifications", 18., main);
            label(&mut pixels, w - 79, 15, 73, "Clear All", 13., sub);
            label(&mut pixels, 19, 54, w - 89, "Do Not Disturb", 14., main);
            let on = self.preferences.current.quiet;
            rounded(
                &mut pixels,
                w,
                Rectangle::new((w - 61, 54).into(), (42, 24).into()),
                12,
                if on {
                    self.accent()
                } else {
                    [124, 129, 140, 255]
                },
            );
            rounded(
                &mut pixels,
                w,
                Rectangle::new((w - if on { 41 } else { 59 }, 56).into(), (20, 20).into()),
                10,
                [255; 4],
            );
            y = HEADER - 9;
            if self.center.history.is_empty() {
                label(
                    &mut pixels,
                    22,
                    y + 17,
                    w - 40,
                    "No notifications",
                    14.,
                    sub,
                );
            }
        }
        for item in self.center.history.iter().skip(self.center.offset) {
            if y + 60 > size.h {
                break;
            }
            rounded(
                &mut pixels,
                w,
                Rectangle::new((10, y).into(), (w - 20, 59).into()),
                13,
                self.dock_material([50, 55, 66, 235]),
            );
            label(&mut pixels, 22, y + 6, w - 40, &item.title, 14., main);
            label(&mut pixels, 22, y + 29, w - 40, &item.body, 13., sub);
            y += ROW;
        }
        self.center.image = Some(Image::new(size, pixels));
    }
}
