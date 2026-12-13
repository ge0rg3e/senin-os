use std::{borrow::Cow, ffi::CString};

use senin_display::{Key, NamedKey};
use senin_ui::{Area, ContextMenu, MenuInput, MenuItem};

use super::{desktop_actions, desktop_files::context_panel, tray, Action, App, Panel, Shell};
use crate::{
    geometry::{Point, Rectangle, Size},
    render::Image,
    windows::WindowId,
};

pub(crate) enum DockCommand {
    Activate(Action),
    ShowBrowser,
    CloseWindow(WindowId),
    CloseApp(App),
    Pin(App, bool),
    Custom(App, CString),
}

pub(super) struct DockMenu {
    view: ContextMenu<usize>,
    commands: Vec<DockCommand>,
    tray: Option<TrayMenu>,
    image: Option<(Rectangle, Image)>,
}

mod tray_menu;
use tray_menu::TrayMenu;

impl DockMenu {
    pub(super) fn panel(&mut self, viewport: Area, fonts: &senin_ui::Fonts) -> Option<Panel<'_>> {
        context_panel(&self.view, &mut self.image, viewport, fonts)
    }
}

fn add_row(
    items: &mut Vec<MenuItem<usize>>,
    commands: &mut Vec<DockCommand>,
    label: impl Into<Cow<'static, str>>,
    command: DockCommand,
    starts_group: bool,
) {
    items.push(MenuItem {
        action: commands.len(),
        label: label.into(),
        shortcut: "",
        enabled: true,
        starts_group,
    });
    commands.push(command);
}

impl Shell {
    pub(crate) fn open_dock_menu(&mut self, size: Size, point: Point) -> bool {
        let mut items = Vec::new();
        let mut commands = Vec::new();
        let mut row = |label: Cow<'static, str>, command, starts_group| {
            add_row(&mut items, &mut commands, label, command, starts_group);
        };
        match self.action_at(size, point.to_f64()) {
            Some(Action::Tray(id)) => {
                self.tray_click(id, true, point);
                return true;
            }
            Some(Action::DockApp(app) | Action::App(app)) => {
                row(
                    format!("Open {}", app.name()).into(),
                    DockCommand::Activate(Action::App(app)),
                    false,
                );
                for (index, action) in desktop_actions::actions(app).into_iter().enumerate() {
                    row(
                        action.name.into(),
                        DockCommand::Custom(app, action.id),
                        index == 0,
                    );
                }
                let mut count = 0;
                for task in self.tasks.iter().rev().filter(|task| task.app == Some(app)) {
                    let name = if task.title.trim().is_empty() {
                        app.name().to_owned()
                    } else {
                        task.title.clone()
                    };
                    row(
                        name.into(),
                        DockCommand::Activate(Action::Window(task.window)),
                        count == 0,
                    );
                    count += 1;
                }
                let browser_window = app == App::BraveOrigin && self.brave_running;
                if browser_window {
                    row("Show browser window".into(), DockCommand::ShowBrowser, true);
                }
                let pinned = self.preferences.current.pinned(app);
                let pin_label = if pinned {
                    "Unpin from taskbar"
                } else {
                    "Pin to taskbar"
                };
                row(pin_label.into(), DockCommand::Pin(app, !pinned), true);
                if browser_window || count > 0 {
                    let close = if count > 1 {
                        "Close all windows"
                    } else {
                        "Close window"
                    };
                    row(close.into(), DockCommand::CloseApp(app), false);
                }
            }
            Some(Action::ToggleWindow(id)) => {
                row(
                    "Show window".into(),
                    DockCommand::Activate(Action::Window(id)),
                    false,
                );
                row("Close window".into(), DockCommand::CloseWindow(id), true);
            }
            _ => return false,
        }
        self.close_app_panels();
        self.desktop_files.close_menu();
        let view = ContextMenu::new((point.x as f32, point.y as f32), items);
        self.dock_menu = Some(DockMenu {
            view,
            commands,
            tray: None,
            image: None,
        });
        true
    }

    pub(super) fn dock_menu_viewport(&self, size: Size) -> Area {
        let top = 6;
        let bottom = self
            .dock_bounds(size)
            .map_or(size.h, |bounds| bounds.loc.y - 7);
        Area::new(
            6.0,
            top as f32,
            (size.w - 12).max(0) as f32,
            (bottom - top).max(0) as f32,
        )
    }

    pub(crate) fn dock_menu_motion(&mut self, size: Size, point: Point) -> bool {
        let viewport = self.dock_menu_viewport(size);
        let Some(menu) = &mut self.dock_menu else {
            return false;
        };
        let changed = menu
            .view
            .hover(menu.view.bounds(viewport), (point.x as f32, point.y as f32));
        if changed {
            menu.image = None;
        }
        changed
    }

    pub(crate) fn dock_menu_scroll(&mut self, size: Size, lines: i32) -> bool {
        let viewport = self.dock_menu_viewport(size);
        let Some(menu) = &mut self.dock_menu else {
            return false;
        };
        let changed = menu
            .view
            .scroll(menu.view.bounds(viewport), lines.saturating_neg());
        if changed {
            menu.image = None;
        }
        changed
    }

    pub(crate) fn dock_menu_click(&mut self, size: Size, point: Point) -> Option<DockCommand> {
        let menu = self.dock_menu.as_ref()?;
        let input = menu.view.click(
            menu.view.bounds(self.dock_menu_viewport(size)),
            (point.x as f32, point.y as f32),
        );
        self.dock_menu_input(input)
    }

    pub(crate) fn dock_menu_key(&mut self, size: Size, key: Key) -> Option<DockCommand> {
        let viewport = self.dock_menu_viewport(size);
        let menu = self.dock_menu.as_mut()?;
        if let Some(tray) = &menu.tray {
            match key {
                Key::Named(NamedKey::Left) if !tray.parents.is_empty() => {
                    return self.dock_menu_input(MenuInput::Activate(0));
                }
                Key::Named(NamedKey::Right) => {
                    let input = menu.view.key(Key::Named(NamedKey::Enter));
                    if matches!(input, MenuInput::Activate(i) if tray.is_submenu(i)) {
                        return self.dock_menu_input(input);
                    }
                    return None;
                }
                _ => {}
            }
        }
        let input = menu.view.key(key);
        if matches!(input, MenuInput::Updated) {
            menu.view.reveal_selected(menu.view.bounds(viewport));
        }
        self.dock_menu_input(input)
    }

    fn dock_menu_input(&mut self, input: MenuInput<usize>) -> Option<DockCommand> {
        match input {
            MenuInput::Activate(index) => {
                let menu = self.dock_menu.take()?;
                if let Some(tray) = menu.tray {
                    self.select_tray_row(tray, index);
                    None
                } else {
                    menu.commands.into_iter().nth(index)
                }
            }
            MenuInput::Dismiss => {
                self.dock_menu = None;
                None
            }
            MenuInput::Updated => {
                self.dock_menu.as_mut()?.image = None;
                None
            }
            MenuInput::Ignored => None,
        }
    }

    pub(crate) fn dock_menu_open(&self) -> bool {
        self.dock_menu.is_some()
    }

    pub(crate) fn close_dock_menu(&mut self) {
        self.dock_menu = None;
    }

    pub(crate) fn set_dock_pin(&mut self, app: App, pinned: bool) {
        self.preferences.set_pinned(app, pinned);
        self.invalidate();
    }
}
