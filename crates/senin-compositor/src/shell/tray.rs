//! StatusNotifierItem host for the session dock.
mod bus;

use super::{assets, Action, Control, Rectangle, Shell, Size, BUTTON_HEIGHT, HEIGHT, STATUS_WIDTH};
use std::sync::mpsc::{self, Receiver, SyncSender};

const SLOT: i32 = 30;
const LIMIT: usize = 24;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Item {
    pub id: u64,
    pub app_id: String,
    pub owner_pid: Option<u32>,
    pub title: String,
    pub label: String,
    pub artwork: Option<Vec<u8>>,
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
    pub(super) activation: Option<(u64, std::time::Instant)>,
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
            activation: None,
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

    // Keep room for every visible icon before allocating optional text.
    fn slots(&self, size: Size) -> impl Iterator<Item = (&Item, i32)> {
        let available = (size.w - 300).max(0);
        let count = self.items.len().min(6).min((available / SLOT) as usize);
        let mut extra = available - count as i32 * SLOT;
        self.items.iter().take(count).map(move |item| {
            let label = if !item.label.is_empty() && extra >= 58 {
                58
            } else {
                0
            };
            extra -= label;
            (item, SLOT + label)
        })
    }

    pub fn width(&self, size: Size) -> i32 {
        self.slots(size).map(|(_, width)| width).sum()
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

impl Item {
    pub(super) fn opens_window(&self, label: &str) -> bool {
        let label = label.trim();
        let (verb, name) = label.split_once(' ').unwrap_or((label, ""));
        ["open", "show", "restore"]
            .iter()
            .any(|v| verb.eq_ignore_ascii_case(v))
            && (name.is_empty()
                || name.trim().eq_ignore_ascii_case(&self.app_id)
                || name.trim().eq_ignore_ascii_case(&self.title))
    }
}

impl Shell {
    // Match a one-shot dock click to the process owning both the bus name and socket.
    pub(crate) fn take_panel_anchor(&mut self, pid: u32) -> Option<i32> {
        let (id, when) = self.tray.activation?;
        if when.elapsed() > std::time::Duration::from_secs(3) {
            self.tray.activation = None;
            return None;
        }
        self.tray.items.iter().find(|i| {
            i.id == id && i.owner_pid == Some(pid) && i.app_id.starts_with("senin-panel:")
        })?;
        self.tray.activation = None;
        let dock = self.dock_bounds(self.size)?;
        let button = self
            .dock_controls(self.size)
            .into_iter()
            .find(|b| b.action == Action::Tray(id))?;
        Some(dock.loc.x + button.bounds.loc.x + button.bounds.size.w / 2)
    }

    pub(super) fn tray_window(&self, id: u64) -> Option<Action> {
        let item = self.tray.items.iter().find(|item| item.id == id)?;
        // A DBusMenu click goes to the application, but the compositor owns
        // minimization and stacking. Only match the registered desktop identity.
        self.recent_task(|task| {
            let Some(class) = task.class.as_deref() else {
                return false;
            };
            [&item.app_id, &item.title].iter().any(|key| {
                !key.is_empty()
                    && (class.eq_ignore_ascii_case(key)
                        || self.installed_for(task).is_some_and(|app| {
                            app.id.eq_ignore_ascii_case(key) || app.name.eq_ignore_ascii_case(key)
                        }))
            })
        })
        .map(Action::Window)
    }

    pub(super) fn tray_controls(&self, size: Size, controls: &mut Vec<Control>) {
        let Some(dock) = self.dock_bounds(size) else {
            return;
        };
        let width = self.tray.width(size);
        let mut left = dock.size.w - STATUS_WIDTH - width;
        for (item, slot) in self.tray.slots(size) {
            controls.push(Control {
                action: Action::Tray(item.id),
                bounds: Rectangle::new(
                    (left, (HEIGHT - BUTTON_HEIGHT) / 2).into(),
                    (slot, BUTTON_HEIGHT).into(),
                ),
                label: item.title.clone(),
                active: false,
            });
            left += slot;
        }
    }
}

// SNI pixmaps carry network-order ARGB. Dock artwork uses premultiplied BGRA.
#[cfg(test)]
fn icon(width: i32, height: i32, data: &[u8]) -> Option<Vec<u8>> {
    super::assets::argb_icon(width, height, data, assets::STATUS_SIZE)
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

#[cfg(test)]
impl Shell {
    pub(crate) fn test_activate_panel(&mut self, size: Size) -> bool {
        self.size = size;
        self.tray.poll();
        let Some(id) = self
            .tray
            .items
            .iter()
            .find(|i| i.app_id.starts_with("senin-panel:"))
            .map(|i| i.id)
        else {
            return false;
        };
        self.activate(Action::Tray(id));
        true
    }
}
