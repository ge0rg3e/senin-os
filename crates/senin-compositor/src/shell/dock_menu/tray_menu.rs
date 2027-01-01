use super::{tray, ContextMenu, DockMenu, MenuItem, Point, Shell};
use std::sync::mpsc::{Receiver, TryRecvError};

const MAX_DEPTH: usize = 16;

pub(super) struct TrayMenu {
    id: u64,
    header: Option<(String, std::sync::Arc<senin_ui::Pixmap>)>,
    point: Point,
    version: u64,
    parents: Vec<i32>,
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
        let mut items = Vec::new();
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
                starts_group: row.starts_group,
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
        let view = ContextMenu::new((self.point.x as f32, self.point.y as f32), items);
        if self.parents.is_empty() {
            if let Some((title, icon)) = &self.header {
                return view.with_popover(title.clone(), icon.clone());
            }
            view
        } else {
            view.with_row_limit(8)
        }
    }

    fn request(&mut self, tray: &tray::Tray, opening: bool) {
        let parent = self.parents.last().copied().unwrap_or(0);
        self.pending = Some(tray.layout(self.id, parent, opening));
    }
}

impl Shell {
    pub(in crate::shell) fn tray_click(
        &mut self,
        id: u64,
        secondary: bool,
        point: Point,
    ) -> Option<super::Action> {
        self.close_dock_menu();
        self.close_app_panels();
        self.desktop_files.close_menu();
        let item = self.tray.items.iter().find(|item| item.id == id)?;
        self.tray.activation = None;
        if !secondary && item.owner_pid.is_some() && item.app_id.starts_with("senin-panel:") {
            self.tray.activation = Some((id, std::time::Instant::now()));
            self.tray.click(id, false, point.x, point.y);
            return None;
        }
        if let Some(version) = item.menu_version.filter(|_| secondary || item.menu_only) {
            self.dock_menu = Some(DockMenu::tray_page(
                &self.tray,
                TrayMenu {
                    header: if secondary {
                        None
                    } else {
                        item.artwork.clone().and_then(|mut data| {
                            for p in data.chunks_exact_mut(4) {
                                p.swap(0, 2);
                            }
                            let mut img = senin_ui::Pixmap::new(64, 64)?;
                            img.data_mut().copy_from_slice(&data);
                            Some((item.title.clone(), std::sync::Arc::new(img)))
                        })
                    },
                    id,
                    point,
                    version,
                    parents: Vec::new(),
                    rows: Vec::new(),
                    pending: None,
                },
            ));
        } else {
            self.tray.click(id, secondary, point.x, point.y);
            if !secondary && !item.menu_only {
                return self.tray_window(id);
            }
        }
        None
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
        match menu.poll_page(&self.tray, version) {
            Ok(changed) => changed,
            Err(()) => {
                self.close_dock_menu();
                true
            }
        }
    }
}

impl DockMenu {
    fn tray_page(tray: &tray::Tray, mut page: TrayMenu) -> Self {
        page.request(tray, true);
        Self {
            view: page.view(),
            commands: Vec::new(),
            tray: Some(page),
            image: None,
            child: None,
        }
    }

    pub(super) fn open_child(&mut self, tray: &tray::Tray, index: usize) {
        let Some(page) = &self.tray else { return };
        let Some(row) = index.checked_sub(1).and_then(|i| page.rows.get(i)) else {
            return;
        };
        if !row.enabled
            || !row.submenu
            || page.parents.len() >= MAX_DEPTH
            || page.parents.contains(&row.id)
        {
            return;
        }
        if self.child.is_some() && self.view.selected_action() == Some(index) {
            return;
        }
        self.view.select_index(index - 1);
        self.image = None;
        let mut parents = page.parents.clone();
        parents.push(row.id);
        self.child = Some(Box::new(Self::tray_page(
            tray,
            TrayMenu {
                header: None,
                id: page.id,
                point: page.point,
                version: page.version,
                parents,
                rows: Vec::new(),
                pending: None,
            },
        )));
    }

    pub(super) fn invoke(&self, tray: &tray::Tray, index: usize) -> Option<u64> {
        let page = self.tray.as_ref()?;
        let row = page.rows.get(index.checked_sub(1)?)?;
        let item = tray
            .items
            .iter()
            .find(|item| item.id == page.id && item.menu_version == Some(page.version))?;
        if !row.enabled || row.submenu {
            return None;
        }
        tray.invoke(page.id, page.version, row.id);
        (page.parents.is_empty() && item.opens_window(&row.label)).then_some(page.id)
    }

    fn poll_page(&mut self, tray: &tray::Tray, version: u64) -> Result<bool, ()> {
        let page = self.tray.as_mut().ok_or(())?;
        if page.pending.is_none() && version != page.version {
            page.request(tray, false);
        }
        // Each visible level owns its receiver. Dropping a branch cancels late replies.
        match page.pending.as_ref().map(|reply| reply.try_recv()) {
            Some(Ok(layout)) => {
                page.pending = None;
                page.version = layout.version;
                if page.rows != layout.rows || layout.rows.is_empty() {
                    page.rows = layout.rows;
                    self.view = page.view();
                    self.image = None;
                    self.child = None;
                    return Ok(true);
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                if page.parents.is_empty() && page.rows.is_empty() {
                    tray.click(page.id, true, page.point.x, page.point.y);
                }
                return Err(());
            }
            _ => {}
        }
        if let Some(child) = &mut self.child {
            match child.poll_page(tray, version) {
                Ok(changed) => return Ok(changed),
                Err(()) => {
                    self.child = None;
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use senin_display::{Key, NamedKey};
    use std::{path::Path, sync::mpsc, time::Instant};

    fn row(id: i32, submenu: bool) -> tray::Row {
        tray::Row {
            id,
            label: if submenu { "More" } else { "Open" }.into(),
            enabled: true,
            submenu,
            starts_group: false,
        }
    }

    #[test]
    fn tray_open_restores_only_the_matching_window() {
        use crate::shell::{Action, DockCommand, Task, TaskId};
        let mut shell = Shell::new(Path::new("../../distro/common/background.png"), false).unwrap();
        let size = (1280, 720).into();
        shell.size = size;
        shell.tray.items.push(tray::Item {
            id: 1,
            app_id: "discord".into(),
            owner_pid: None,
            title: "Discord".into(),
            label: String::new(),
            artwork: None,
            pixels: None,
            attention: false,
            menu_only: false,
            menu_version: Some(3),
        });
        shell.update_tasks(
            vec![Task {
                tabs: Default::default(),
                window: TaskId::Native(42),
                class: Some("Discord".into()),
                app: None,
                title: "Chat".into(),
                active: false,
                minimized: true,
                icon: None,
                preview: None,
            }],
            &[],
            size,
        );
        assert!(matches!(
            shell.activate(Action::Tray(1)),
            Some(Action::Window(TaskId::Native(42)))
        ));
        for (label, version, enabled, show) in [
            ("Open Discord", 3, true, true),
            ("Show", 3, true, true),
            ("Open Discord", 2, true, false),
            ("Open Discord", 3, false, false),
            ("Open settings", 3, true, false),
            ("Quit Discord", 3, true, false),
            ("Check For Updates...", 3, true, false),
        ] {
            let mut action = row(7, false);
            action.label = label.into();
            action.enabled = enabled;
            let page = TrayMenu {
                header: None,
                id: 1,
                version,
                point: (1170, 680).into(),
                parents: vec![],
                rows: vec![action],
                pending: None,
            };
            shell.dock_menu = Some(DockMenu {
                view: page.view(),
                tray: Some(page),
                commands: vec![],
                child: None,
                image: None,
            });
            let command = shell.dock_menu_input(0, senin_ui::MenuInput::Activate(1));
            assert_eq!(
                matches!(
                    command,
                    Some(DockCommand::Activate(Action::Window(TaskId::Native(42))))
                ),
                show,
                "{label}"
            );
        }
    }

    #[test]
    fn long_submenu_scrolls_without_limiting_its_parent() {
        let mut page = TrayMenu {
            header: None,
            id: 1,
            version: 1,
            point: (10, 10).into(),
            parents: vec![],
            rows: (1..=35).map(|id| row(id, false)).collect(),
            pending: None,
        };
        let viewport = senin_ui::Area::new(0., 0., 1920., 1024.);
        assert!(page.view().bounds(viewport).h > 900.);
        page.parents.push(99);
        let mut view = page.view();
        let bounds = view.bounds(viewport);
        assert_eq!(bounds.h, 284.);
        assert!(view.scroll(bounds, 100));
        assert!(matches!(
            view.click(bounds, (40., 275.)),
            senin_ui::MenuInput::Activate(35)
        ));
        view.key(Key::Named(NamedKey::Down));
        view.reveal_selected(bounds);
        assert!(matches!(
            view.click(bounds, (40., 30.)),
            senin_ui::MenuInput::Activate(1)
        ));
    }

    #[test]
    #[ignore = "requires installed desktop fonts and wallpaper"]
    fn tray_cascade_preserves_parent_and_routes_input() {
        let mut shell = Shell::new(Path::new("../../distro/common/background.png"), false).unwrap();
        let size = (1280, 720).into();
        shell.size = size;
        let page = TrayMenu {
            header: None,
            id: 1,
            version: 1,
            point: (1260, 700).into(),
            parents: vec![],
            rows: vec![row(2, false), row(3, true), row(4, false)],
            pending: None,
        };
        shell.dock_menu = Some(DockMenu {
            view: page.view(),
            tray: Some(page),
            commands: vec![],
            child: None,
            image: None,
        });
        shell.advance_panel(Instant::now(), true);
        let viewport = shell.dock_menu_viewport(size);
        let parent = shell.dock_menu.as_ref().unwrap().view.bounds(viewport);
        let more = (parent.x as i32 + 22, parent.y as i32 + 50).into();
        assert!(shell.dock_menu_motion(size, more));
        let root = shell.dock_menu.as_mut().unwrap();
        let child = root.child.as_mut().unwrap();
        let (tx, rx) = mpsc::channel();
        child.tray.as_mut().unwrap().pending = Some(rx);
        tx.send(tray::Layout {
            version: 1,
            rows: vec![row(5, true), row(6, false)],
        })
        .unwrap();
        assert_eq!(root.poll_page(&shell.tray, 1), Ok(true));
        let start = Instant::now();
        shell.advance_panel(start, false);
        shell.advance_panel(start + std::time::Duration::from_millis(90), false);
        let panels = shell.panels(size);
        assert_eq!(panels[0].opacity, 255);
        assert_eq!(panels[1].opacity, 255);
        assert_eq!(panels[0].slide_y, 0);
        assert!(panels[1].slide_y > 0);
        shell.advance_panel(start + std::time::Duration::from_secs(1), true);
        let panels = shell.panels(size);
        let parent_bounds = panels[0].bounds;
        let child = panels[1].bounds;
        assert_eq!(panels[2].bounds.loc.y, size.h - super::super::super::HEIGHT);
        assert_eq!(parent_bounds.loc.x, parent.x as i32);
        assert!(child.loc.x + child.size.w < parent_bounds.loc.x);
        assert_eq!(child.loc.y, parent_bounds.loc.y + 34);
        assert!(!shell.dock_menu_motion(size, (parent_bounds.loc.x - 1, more.y).into()));
        let nested = (child.loc.x + 20, child.loc.y + 20).into();
        shell.dock_menu_click(size, nested);
        assert_eq!(shell.dock_menu.as_ref().unwrap().depth(), 2);
        for (key, depth) in [
            (NamedKey::Left, 1),
            (NamedKey::Escape, 0),
            (NamedKey::Right, 1),
        ] {
            shell.dock_menu_key(size, Key::Named(key));
            assert_eq!(shell.dock_menu.as_ref().unwrap().depth(), depth);
        }
        shell.dock_menu_motion(size, (more.x, more.y - 34).into());
        assert_eq!(shell.dock_menu.as_ref().unwrap().depth(), 0);
        shell.dock_menu_click(size, more);
        assert_eq!(shell.dock_menu.as_ref().unwrap().depth(), 1);
        shell.dock_menu_click(size, (0, 0).into());
        assert!(!shell.dock_menu_open());
    }
}
