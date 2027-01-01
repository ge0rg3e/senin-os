//! StatusNotifierItem host for the session dock.
mod bus;

use super::{
    assets, palette, rounded, Action, Control, Image, Rectangle, Shell, Size, AMBER, BUTTON_HEIGHT,
    HEIGHT, STATUS_WIDTH,
};
use std::sync::mpsc::{self, Receiver, SyncSender};

const SLOT: i32 = 30;
const LIMIT: usize = 24;
pub(super) const ORDER_LIMIT: usize = 64;

pub(super) fn persistent_key(key: &str) -> bool {
    key.len() <= 384 + 4
        && !key.chars().any(char::is_control)
        && key.split_once(':').is_some_and(|(index, id)| {
            !id.is_empty() && index.parse::<usize>().is_ok_and(|n| n < LIMIT)
        })
}

// SNI registration numbers change on reconnect. Use the application's Id,
// disambiguating duplicate instances by registration order. Never save a
// changing window title or an anonymous item's session-local number.
fn item_key(items: &[Item], item: &Item) -> String {
    if item.app_id.is_empty() {
        return format!("session:{}", item.id);
    }
    let instance = items
        .iter()
        .filter(|other| other.app_id == item.app_id && other.id < item.id)
        .count();
    format!("{instance}:{}", item.app_id)
}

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

    pub fn poll(&mut self, order: &[String]) -> bool {
        if let Some(items) = self.updates.try_iter().last() {
            self.replace(items, order);
            return true;
        }
        false
    }

    fn replace(&mut self, mut items: Vec<Item>, order: &[String]) {
        if !order.is_empty() {
            let ranks: std::collections::HashMap<_, _> = items
                .iter()
                .map(|item| {
                    let key = item_key(&items, item);
                    (
                        item.id,
                        order.iter().position(|k| *k == key).unwrap_or(order.len()),
                    )
                })
                .collect();
            items.sort_by_key(|item| ranks[&item.id]);
        }
        self.items = items;
    }

    fn reorder(&mut self, from: u64, to: u64, order: &mut Vec<String>) -> bool {
        let index = |id| self.items.iter().position(|item| item.id == id);
        let (Some(from), Some(to)) = (index(from), index(to)) else {
            return false;
        };
        if from == to {
            return false;
        }
        let source = self.items.remove(from);
        self.items.insert(to, source);
        let active: Vec<_> = self
            .items
            .iter()
            .map(|item| item_key(&self.items, item))
            .collect();
        // Keep the slots of offline apps so a later registration restores them.
        let mut next = active.iter();
        for key in order.iter_mut() {
            if active.contains(key) {
                key.clone_from(next.next().unwrap());
            }
        }
        order.extend(next.cloned());
        while order.len() > ORDER_LIMIT {
            let Some(old) = order.iter().position(|k| !active.contains(k)) else {
                break;
            };
            order.remove(old);
        }
        true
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

    pub(super) fn move_tray_item(&mut self, from: u64, to: u64) {
        if self
            .tray
            .reorder(from, to, &mut self.preferences.current.tray_order)
        {
            self.preferences.enqueue_save();
        }
    }

    // Shift only the painted neighbors. Keep hit testing in the original
    // slots so a wide label cannot make the target oscillate under the mouse.
    pub(super) fn preview_tray_move(&self, controls: &mut [Control]) {
        let Some(drag) = &self.dock_drag else {
            return;
        };
        let (Action::Tray(from), Some(to)) = (&drag.action, drag.tray_target) else {
            return;
        };
        let find = |id| {
            controls
                .iter()
                .find(|c| c.action == Action::Tray(id))
                .map(|c| c.bounds)
        };
        let (Some(src), Some(dst)) = (find(*from), find(to)) else {
            return;
        };
        for control in controls
            .iter_mut()
            .filter(|c| matches!(c.action, Action::Tray(_)))
        {
            let x = &mut control.bounds.loc.x;
            if src.loc.x < *x && *x <= dst.loc.x {
                *x -= src.size.w;
            } else if dst.loc.x <= *x && *x < src.loc.x {
                *x += src.size.w;
            }
        }
    }

    pub(super) fn tray_drag_image(&self, id: u64, size: Size) -> Image {
        let mut pixels = vec![0; (size.w * size.h * 4) as usize];
        self.draw_tray_item(&mut pixels, size.w, Rectangle::from_size(size), id);
        Image::new(size, pixels)
    }

    pub(super) fn draw_tray_item(&self, pixels: &mut [u8], width: i32, bounds: Rectangle, id: u64) {
        let (x, y) = (bounds.loc.x, bounds.loc.y);
        let (w, h) = (bounds.size.w, bounds.size.h);
        if let Some(entry) = self.tray.items.iter().find(|entry| entry.id == id) {
            let d = assets::STATUS_SIZE;
            let slot = w.min(SLOT);
            if w > slot {
                self.draw_label(
                    pixels,
                    width,
                    Rectangle::new((x + slot, y).into(), (w - slot, h).into()),
                    &entry.label,
                    true,
                );
            }
            if let Some(icon) = &entry.pixels {
                assets::draw(pixels, width, x + (slot - d) / 2, y + (h - d) / 2, d, icon);
            } else {
                let letter = entry
                    .title
                    .chars()
                    .next()
                    .unwrap_or('?')
                    .to_ascii_uppercase();
                rounded(
                    pixels,
                    width,
                    Rectangle::new((x + (slot - d) / 2, y + (h - d) / 2).into(), (d, d).into()),
                    7,
                    self.dock_material(palette::FALLBACK_TILE),
                );
                self.draw_label(
                    pixels,
                    width,
                    Rectangle::new((x, y).into(), (slot, h).into()),
                    &letter.to_string(),
                    true,
                );
            }
            if entry.attention {
                rounded(
                    pixels,
                    width,
                    Rectangle::new((x + w - 8, y + 5).into(), (6, 6).into()),
                    3,
                    AMBER,
                );
            }
        }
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
    use super::*;

    fn item(id: u64, app: &str) -> Item {
        Item {
            id,
            app_id: app.into(),
            title: app.into(),
            label: String::new(),
            owner_pid: None,
            artwork: None,
            pixels: None,
            attention: false,
            menu_only: false,
            menu_version: None,
        }
    }

    #[test]
    fn tray_preserves_offline_slots_and_restores_by_app_id() {
        let mut tray = Tray::new(false);
        let mut order = vec![];
        tray.items = vec![item(1, "a"), item(2, "b"), item(3, "c")];
        assert!(tray.reorder(3, 1, &mut order));
        assert_eq!(order, ["0:c", "0:a", "0:b"]);
        tray.replace(vec![item(31, "b"), item(33, "c")], &order);
        assert!(tray.reorder(31, 33, &mut order));
        assert_eq!(order, ["0:b", "0:a", "0:c"]);
        tray.replace(
            vec![item(12, "c"), item(10, "x"), item(11, "a"), item(22, "b")],
            &order,
        );
        assert_eq!(
            tray.items
                .iter()
                .map(|i| i.app_id.as_str())
                .collect::<Vec<_>>(),
            ["b", "a", "c", "x"]
        );
        assert!(!tray.reorder(99, 22, &mut order));
        assert!(!tray.reorder(22, 22, &mut order));
    }

    #[test]
    fn tray_distinguishes_instances_and_anonymous_items() {
        let mut tray = Tray::new(false);
        let mut order = vec![];
        let items = vec![item(1, "app"), item(2, ""), item(3, "app")];
        tray.replace(items.clone(), &order);
        assert!(tray.reorder(3, 1, &mut order));
        assert_eq!(order, ["1:app", "0:app", "session:2"]);
        tray.replace(items, &order);
        assert_eq!(
            tray.items.iter().map(|i| i.id).collect::<Vec<_>>(),
            [3, 1, 2]
        );
    }

    #[test]
    fn tray_preview_handles_labels_and_escape_cancels_the_drag() {
        use senin_display::{Key, NamedKey};
        let mut shell = Shell::new(
            std::path::Path::new("../../distro/common/background.png"),
            false,
        )
        .unwrap();
        let size = (1280, 720).into();
        shell.size = size;
        let mut wide = item(1, "wide");
        wide.label = "123".into();
        shell.tray.items = vec![wide, item(2, "small")];
        let mut controls = shell.dock_controls(size);
        let bounds = |controls: &[Control], id| {
            controls
                .iter()
                .find(|c| c.action == Action::Tray(id))
                .unwrap()
                .bounds
        };
        let (left, right) = (bounds(&controls, 1), bounds(&controls, 2));
        let pt = |b: Rectangle| (f64::from(b.loc.x + 12), f64::from(size.h - HEIGHT / 2)).into();
        assert!(shell.click(size, pt(left), true, true).0);
        shell.motion(size, pt(right));
        shell.preview_tray_move(&mut controls);
        assert_eq!(bounds(&controls, 2).loc.x, left.loc.x);
        assert!(shell.action_at(size, pt(right)) == Some(Action::Tray(2)));
        assert_eq!(
            shell
                .dock_drag
                .as_ref()
                .unwrap()
                .image
                .as_ref()
                .unwrap()
                .size
                .w,
            88
        );
        shell.key(Key::Named(NamedKey::Escape), Default::default(), true);
        assert!(shell.dock_drag.is_none());
        shell.click(size, pt(right), false, true);
        assert_eq!(shell.tray.items[0].id, 1);
    }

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
        self.tray.poll(&self.preferences.current.tray_order);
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
