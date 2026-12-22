use super::{tray, ContextMenu, DockMenu, MenuItem, Point, Shell};
use std::sync::mpsc::{Receiver, TryRecvError};

const MAX_DEPTH: usize = 16;

pub(super) struct TrayMenu {
    id: u64,
    point: Point,
    version: u64,
    pub(super) parents: Vec<i32>,
    rows: Vec<tray::Row>,
    pending: Option<Receiver<tray::Layout>>,
}

impl TrayMenu {
    pub(super) fn is_submenu(&self, index: usize) -> bool {
        index
            .checked_sub(1)
            .and_then(|i| self.rows.get(i))
            .is_some_and(|row| row.submenu)
    }

    fn view(&self) -> ContextMenu<usize> {
        // Action zero navigates back, all other actions index the current page.
        let mut items = Vec::new();
        if !self.parents.is_empty() {
            items.push(MenuItem {
                action: 0,
                label: "‹  Back".into(),
                icon: "",
                image: None,
                shortcut: "",
                enabled: true,
                starts_group: false,
            });
        }
        for (i, row) in self.rows.iter().enumerate() {
            items.push(MenuItem {
                action: i + 1,
                label: row.label.clone().into(),
                icon: "",
                image: None,
                shortcut: if row.submenu { "▶" } else { "" },
                enabled: row.enabled
                    && (!row.submenu
                        || (self.parents.len() < MAX_DEPTH && !self.parents.contains(&row.id))),
                starts_group: row.starts_group || (i == 0 && !self.parents.is_empty()),
            });
        }
        if self.rows.is_empty() {
            items.push(MenuItem {
                action: 0,
                label: if self.pending.is_some() {
                    "Loading…"
                } else {
                    "No actions"
                }
                .into(),
                icon: "",
                image: None,
                shortcut: "",
                enabled: false,
                starts_group: false,
            });
        }
        ContextMenu::new((self.point.x as f32, self.point.y as f32), items)
    }

    fn request(&mut self, tray: &tray::Tray, opening: bool) {
        let parent = self.parents.last().copied().unwrap_or(0);
        self.pending = Some(tray.layout(self.id, parent, opening));
    }
}

impl Shell {
    pub(in crate::shell) fn tray_click(&mut self, id: u64, secondary: bool, point: Point) {
        self.close_dock_menu();
        self.close_app_panels();
        self.desktop_files.close_menu();
        let Some(item) = self.tray.items.iter().find(|item| item.id == id) else {
            return;
        };
        if let Some(version) = item.menu_version.filter(|_| secondary || item.menu_only) {
            self.show_tray_page(TrayMenu {
                id,
                point,
                version,
                parents: Vec::new(),
                rows: Vec::new(),
                pending: None,
            });
        } else {
            self.tray.click(id, secondary, point.x, point.y);
        }
    }

    fn show_tray_page(&mut self, mut page: TrayMenu) {
        page.rows.clear();
        page.request(&self.tray, true);
        self.dock_menu = Some(DockMenu {
            view: page.view(),
            commands: Vec::new(),
            tray: Some(page),
            image: None,
        });
    }

    pub(super) fn select_tray_row(&mut self, mut page: TrayMenu, index: usize) {
        if index == 0 {
            page.parents.pop();
        } else {
            let Some(row) = page.rows.get(index - 1).filter(|r| r.enabled) else {
                return;
            };
            if !row.submenu {
                self.tray.invoke(page.id, page.version, row.id);
                return;
            }
            page.parents.push(row.id);
        }
        self.show_tray_page(page);
    }

    pub(in crate::shell) fn poll_tray_menu(&mut self) -> bool {
        let Some(menu) = &mut self.dock_menu else {
            return false;
        };
        let Some(page) = &mut menu.tray else {
            return false;
        };
        let Some(version) = self
            .tray
            .items
            .iter()
            .find(|item| item.id == page.id)
            .and_then(|item| item.menu_version)
        else {
            self.close_dock_menu();
            return true;
        };
        // One in-flight request per page. Dropping the receiver on dismissal
        // prevents a late reply from opening a menu over a different app.
        if page.pending.is_none() && version != page.version {
            page.request(&self.tray, false);
        }
        let Some(reply) = &page.pending else {
            return false;
        };
        match reply.try_recv() {
            Ok(tray::Layout { version, rows }) => {
                page.pending = None;
                // Keep the version of the rows we actually received. A newer
                // signal may have arrived while GetLayout was in flight.
                page.version = version;
                if !rows.is_empty() && page.rows == rows {
                    return false;
                }
                page.rows = rows;
                menu.view = page.view();
                menu.image = None;
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                if page.parents.is_empty() && page.rows.is_empty() {
                    self.tray.click(page.id, true, page.point.x, page.point.y);
                }
                self.close_dock_menu();
                true
            }
        }
    }
}
