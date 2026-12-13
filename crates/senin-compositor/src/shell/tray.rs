//! StatusNotifierItem host for the session dock.
mod bus;

use super::{
    assets, Action, Control, Rectangle, Shell, Size, BUTTON_HEIGHT, HEIGHT, INSET, QUICK_WIDTH,
};
use std::sync::mpsc::{self, Receiver, SyncSender};

const SLOT: i32 = 30;
const LIMIT: usize = 24;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Item {
    pub id: u64,
    pub title: String,
    pub pixels: Option<Vec<u8>>,
    pub attention: bool,
    pub menu_only: bool,
    pub menu_version: Option<u64>,
}

#[derive(PartialEq, Eq)]
pub(super) struct Row {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub submenu: bool,
    pub starts_group: bool,
}

pub(super) struct Layout {
    pub version: u64,
    pub rows: Vec<Row>,
}

enum Request {
    Click {
        id: u64,
        menu: bool,
        x: i32,
        y: i32,
    },
    Layout {
        id: u64,
        parent: i32,
        opening: bool,
        reply: SyncSender<Layout>,
    },
    Invoke {
        id: u64,
        version: u64,
        action: i32,
    },
}

pub(super) struct Tray {
    pub items: Vec<Item>,
    updates: Receiver<Vec<Item>>,
    requests: SyncSender<Request>,
}

impl Tray {
    pub fn new(session: bool) -> Self {
        let (sender, updates) = mpsc::sync_channel(2);
        let (requests, receiver) = mpsc::sync_channel(8);
        if session || std::env::var_os("SENIN_TEST_TRAY").is_some() {
            std::thread::spawn(move || {
                if let Err(error) = bus::watch(sender, receiver) {
                    tracing::warn!(%error, "Application status icons unavailable");
                }
            });
        }
        Self {
            items: Vec::new(),
            updates,
            requests,
        }
    }

    pub fn poll(&mut self) -> bool {
        if let Some(items) = self.updates.try_iter().last() {
            self.items = items;
            return true;
        }
        false
    }

    pub fn width(&self, size: Size) -> i32 {
        let space = (size.w - 300).max(0) / SLOT;
        (self.items.len() as i32).min(space).min(6) * SLOT
    }

    pub fn click(&self, id: u64, menu: bool, x: i32, y: i32) {
        let _ = self.requests.try_send(Request::Click { id, menu, x, y });
    }

    pub fn layout(&self, id: u64, parent: i32, opening: bool) -> Receiver<Layout> {
        let (reply, rows) = mpsc::sync_channel(1);
        let _ = self.requests.try_send(Request::Layout {
            id,
            parent,
            opening,
            reply,
        });
        rows
    }

    pub fn invoke(&self, id: u64, version: u64, action: i32) {
        let _ = self.requests.try_send(Request::Invoke {
            id,
            version,
            action,
        });
    }
}

impl Shell {
    pub(super) fn tray_controls(&self, size: Size, controls: &mut Vec<Control>) {
        let Some(dock) = self.dock_home(size) else {
            return;
        };
        let width = self.tray.width(size);
        let left = dock.size.w - INSET - QUICK_WIDTH - width;
        for (i, item) in self
            .tray
            .items
            .iter()
            .take((width / SLOT) as usize)
            .enumerate()
        {
            controls.push(Control {
                action: Action::Tray(item.id),
                bounds: Rectangle::new(
                    (left + i as i32 * SLOT, (HEIGHT - BUTTON_HEIGHT) / 2).into(),
                    (SLOT, BUTTON_HEIGHT).into(),
                ),
                label: item.title.clone(),
                active: false,
            });
        }
    }
}

// SNI pixmaps carry network-order ARGB. Dock artwork uses premultiplied BGRA.
fn icon(width: i32, height: i32, data: &[u8]) -> Option<Vec<u8>> {
    if !(1..=512).contains(&width)
        || !(1..=512).contains(&height)
        || data.len() != (width * height * 4) as usize
    {
        return None;
    }
    let size = assets::STATUS_SIZE;
    let mut pixels = vec![0; (size * size * 4) as usize];
    let extent = width.max(height);
    for y in 0..size {
        for x in 0..size {
            let sx = (2 * x + 1) * extent / (2 * size) - (extent - width) / 2;
            let sy = (2 * y + 1) * extent / (2 * size) - (extent - height) / 2;
            if !(0..width).contains(&sx) || !(0..height).contains(&sy) {
                continue;
            }
            let src = ((sy * width + sx) * 4) as usize;
            let dst = ((y * size + x) * 4) as usize;
            let alpha = data[src];
            pixels[dst + 3] = alpha;
            for c in 0..3 {
                pixels[dst + c] = (u16::from(data[src + 3 - c]) * u16::from(alpha) / 255) as u8;
            }
        }
    }
    Some(pixels)
}

#[cfg(test)]
mod tests {
    #[test]
    fn validates_and_converts_argb() {
        assert!(super::icon(2, 2, &[0; 4]).is_none());
        assert!(super::icon(i32::MAX, 1, &[]).is_none());
        let icon = super::icon(1, 1, &[128, 255, 0, 50]).unwrap();
        assert_eq!(icon.len(), 20 * 20 * 4);
        assert_eq!(icon[..4], [25, 0, 128, 128]);
    }
}
