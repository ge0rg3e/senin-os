use std::{borrow::Cow, ffi::CString, sync::Arc};

use senin_display::{Key, NamedKey};
use senin_ui::{Area, ContextMenu, MenuInput, MenuItem, Pixmap};

use super::{
    assets, desktop_actions, desktop_files::context_panel, tray, Action, App, Panel, Shell, TaskId,
};
use crate::{
    geometry::{Point, Rectangle, Size},
    render::Image,
};

#[derive(Clone, Copy)]
pub(crate) enum FrameAction {
    Minimize,
    Maximize(bool),
    Move,
    Resize,
    Above(bool),
    Below(bool),
    Shade(bool),
    Decorations(bool),
    Close,
}

pub(crate) enum DockCommand {
    Frame(u32, FrameAction),
    Activate(Action),
    SelectTab(crate::windows::WindowId, u64),
    CloseWindow(TaskId),
    CloseApp(App),
    CloseWindows(Vec<TaskId>),
    PinStart(String, bool),
    Uninstall(std::path::PathBuf),
    Pin(App, bool),
    PinExternal(String, bool),
    Custom(App, CString),
    CustomExternal(std::path::PathBuf, CString),
}

pub(super) struct DockMenu {
    view: ContextMenu<usize>,
    commands: Vec<DockCommand>,
    tray: Option<TrayMenu>,
    child: Option<Box<DockMenu>>,
    image: Option<(Rectangle, Image)>,
}

mod tray_menu;
use tray_menu::TrayMenu;

impl DockMenu {
    pub(super) fn panels<'a>(
        &'a mut self,
        viewport: Area,
        fonts: &senin_ui::Fonts,
        settings: senin_display::Settings,
        children: &mut Vec<Panel<'a>>,
    ) -> Option<Panel<'a>> {
        let root = context_panel(&self.view, &mut self.image, viewport, fonts, settings)?;
        let mut view = &self.view;
        let mut next = &mut self.child;
        let mut left = false;
        while let Some(child) = next.as_deref_mut() {
            left = view.position_submenu(&mut child.view, viewport, left);
            if let Some(panel) =
                context_panel(&child.view, &mut child.image, viewport, fonts, settings)
            {
                children.push(panel);
            }
            view = &child.view;
            next = &mut child.child;
        }
        Some(root)
    }

    fn hit(&self, viewport: Area, point: (f32, f32)) -> Option<usize> {
        self.child
            .as_ref()
            .and_then(|c| c.hit(viewport, point))
            .map(|d| d + 1)
            .or_else(|| self.view.bounds(viewport).contains(point).then_some(0))
    }

    fn depth(&self) -> usize {
        self.child.as_ref().map_or(0, |child| 1 + child.depth())
    }

    fn level(&mut self, depth: usize) -> Option<&mut Self> {
        if depth == 0 {
            Some(self)
        } else {
            self.child.as_deref_mut()?.level(depth - 1)
        }
    }
}

fn add_row(
    items: &mut Vec<MenuItem<usize>>,
    commands: &mut Vec<DockCommand>,
    label: Cow<'static, str>,
    command: DockCommand,
    starts_group: bool,
    image: Option<Arc<Pixmap>>,
) {
    items.push(MenuItem {
        action: commands.len(),
        label: if label.contains('\u{2014}') {
            label.replace('\u{2014}', "-").into()
        } else {
            label
        },
        icon: match &command {
            DockCommand::Activate(Action::SoundSettings) => "vol",
            DockCommand::Activate(Action::NetworkSettings) => "globe",
            DockCommand::Pin(..) | DockCommand::PinExternal(..) | DockCommand::PinStart(..) => {
                "pin"
            }
            DockCommand::Uninstall(_) => "trash",
            DockCommand::CloseWindow(..)
            | DockCommand::CloseApp(..)
            | DockCommand::CloseWindows(..) => "close",
            DockCommand::Custom(_, id) | DockCommand::CustomExternal(_, id) => {
                match id.as_bytes() {
                    b"new-window" | b"new-tab" | b"new-document" => "plus",
                    b"new-private-window"
                    | b"new-incognito-window"
                    | b"incognito"
                    | b"private-window" => "eye-off",
                    _ => "arrow-right",
                }
            }
            _ => "apps",
        },
        image: match &command {
            DockCommand::SelectTab(..)
            | DockCommand::Activate(Action::App(_) | Action::External(_) | Action::Window(_)) => {
                image
            }
            _ => None,
        },
        shortcut: "",
        enabled: true,
        starts_group,
    });
    commands.push(command);
}

impl Shell {
    pub(crate) fn open_window_menu(&mut self, point: Point, id: u32, rows: Vec<FrameAction>) {
        use FrameAction::*;
        let mut items = Vec::new();
        let mut commands = Vec::new();
        let mut previous = None;
        for action in rows {
            let (label, icon, group) = match action {
                Minimize => ("Minimize", "minus", 0),
                Maximize(false) => ("Maximize", "max", 0),
                Maximize(true) => ("Restore", "copy", 0),
                Move => ("Move", "move", 0),
                Resize => ("Resize", "expand", 0),
                Above(on) => ("Always on top", if on { "tick" } else { "pin" }, 1),
                Below(on) => ("Always below", if on { "tick" } else { "down" }, 1),
                Shade(false) => ("Roll up", "chevup", 1),
                Shade(true) => ("Roll down", "chevdown", 1),
                Decorations(false) => ("Hide title bar", "eye-off", 1),
                Decorations(true) => ("Show title bar", "eye", 1),
                Close => ("Close window", "close", 2),
            };
            items.push(MenuItem {
                action: commands.len(),
                label: label.into(),
                icon,
                image: None,
                shortcut: if matches!(action, Close) {
                    "Alt+F4"
                } else {
                    ""
                },
                enabled: true,
                starts_group: previous.is_some_and(|p| p != group),
            });
            commands.push(DockCommand::Frame(id, action));
            previous = Some(group);
        }
        self.close_app_panels();
        self.show_menu(point, items, commands);
    }

    pub(crate) fn open_dock_menu(&mut self, size: Size, point: Point) -> bool {
        let mut items = Vec::new();
        let mut commands = Vec::new();
        let from_start = self.launcher.open
            && self
                .panel_bounds(size)
                .is_some_and(|panel| panel.contains(point));
        let action = self.action_at(size, point.to_f64());
        let image = action
            .as_ref()
            .and_then(|a| self.artwork(a))
            .and_then(assets::tile_pixmap)
            .map(Arc::new);
        macro_rules! row {
            ($label:expr, $command:expr, $starts_group:expr $(,)?) => {
                add_row(
                    &mut items,
                    &mut commands,
                    $label,
                    $command,
                    $starts_group,
                    image.clone(),
                )
            };
        }
        let start_pin = |key: String| {
            let pinned = self.preferences.current.start_pins.contains(&key);
            let label = if pinned {
                "Unpin from Start"
            } else {
                "Pin to Start"
            };
            (label, DockCommand::PinStart(key, !pinned))
        };
        let external_pin = |app: &super::desktop_actions::Installed| {
            let pinned = self.preferences.current.external_pins.contains(&app.id);
            let label = if pinned {
                "Unpin from taskbar"
            } else {
                "Pin to taskbar"
            };
            (label, DockCommand::PinExternal(app.id.clone(), !pinned))
        };
        match action {
            Some(Action::External(path)) => {
                let Some(app) = self.installed.iter().find(|app| app.path == path) else {
                    return false;
                };
                row!(
                    app.name.clone().into(),
                    DockCommand::Activate(Action::External(path.clone())),
                    false
                );
                for (index, action) in desktop_actions::actions_for_path(&path)
                    .into_iter()
                    .enumerate()
                {
                    row!(
                        action.name.into(),
                        DockCommand::CustomExternal(path.clone(), action.id),
                        index == 0,
                    );
                }
                let (label, command) = start_pin(format!("desktop:{}", app.id));
                row!(label.into(), command, true);
                let (label, command) = external_pin(app);
                row!(label.into(), command, false);
                if app.removable && from_start {
                    row!(
                        "Uninstall".into(),
                        DockCommand::Uninstall(path.clone()),
                        true
                    );
                }
                // Use the same group as the taskbar previews, including
                // minimized Wayland windows represented by native task IDs.
                let windows: Vec<_> = self
                    .grouped_tasks(&Action::External(path))
                    .into_iter()
                    .map(|task| task.window)
                    .collect();
                if !windows.is_empty() {
                    let label = if windows.len() > 1 {
                        "Close all windows"
                    } else {
                        "Close window"
                    };
                    row!(label.into(), DockCommand::CloseWindows(windows), false);
                }
            }
            Some(Action::ToggleQuick) => {
                row!(
                    "Sound settings".into(),
                    DockCommand::Activate(Action::SoundSettings),
                    false,
                );
                row!(
                    "Network settings".into(),
                    DockCommand::Activate(Action::NetworkSettings),
                    false,
                );
            }
            Some(Action::Tray(id)) => {
                let _ = self.tray_click(id, true, point);
                return true;
            }
            Some(Action::DockApp(app) | Action::App(app)) => {
                row!(
                    format!("Open {}", app.name()).into(),
                    DockCommand::Activate(Action::App(app)),
                    false,
                );
                for (index, action) in desktop_actions::actions(app).into_iter().enumerate() {
                    row!(
                        action.name.into(),
                        DockCommand::Custom(app, action.id),
                        index == 0,
                    );
                }
                let mut count = 0;
                for task in self.tasks.iter().rev().filter(|task| task.app == Some(app)) {
                    if let TaskId::Native(window) = task.window {
                        if !task.tabs.is_empty() {
                            for (i, (tab, title)) in task.tabs.iter().enumerate() {
                                row!(
                                    format!("{}. {}", i + 1, title).into(),
                                    DockCommand::SelectTab(window, *tab),
                                    i == 0
                                );
                            }
                            count += 1;
                            continue;
                        }
                    }
                    let name = if task.title.trim().is_empty() {
                        app.name().to_owned()
                    } else {
                        task.title.clone()
                    };
                    row!(
                        name.into(),
                        DockCommand::Activate(Action::Window(task.window)),
                        count == 0,
                    );
                    count += 1;
                }
                let pinned = self.preferences.current.pinned(app);
                let pin_label = if pinned {
                    "Unpin from taskbar"
                } else {
                    "Pin to taskbar"
                };
                let (label, command) = start_pin(format!("app:{}", app.executable()));
                row!(label.into(), command, true);
                row!(pin_label.into(), DockCommand::Pin(app, !pinned), false);
                if count > 0 {
                    let close = if count > 1 {
                        "Close all windows"
                    } else {
                        "Close window"
                    };
                    row!(close.into(), DockCommand::CloseApp(app), false);
                }
            }
            Some(Action::ToggleWindow(id)) => {
                row!(
                    self.tasks
                        .iter()
                        .find(|task| task.window == id && !task.title.is_empty())
                        .map_or_else(|| "Show window".into(), |task| task.title.clone().into()),
                    DockCommand::Activate(Action::Window(id)),
                    false,
                );
                if let Some(app) = self
                    .tasks
                    .iter()
                    .find(|task| task.window == id)
                    .and_then(|task| self.installed_for(task))
                {
                    let (label, command) = start_pin(format!("desktop:{}", app.id));
                    row!(label.into(), command, true);
                    let (label, command) = external_pin(app);
                    row!(label.into(), command, false);
                }
                row!("Close window".into(), DockCommand::CloseWindow(id), true);
            }
            None if self
                .dock_bounds(size)
                .is_some_and(|bar| bar.contains(point)) =>
            {
                for (app, icon, shortcut) in [
                    (App::TaskManager, "activity", "Ctrl+Shift+Esc"),
                    (App::Settings, "sliders", ""),
                ] {
                    items.push(MenuItem {
                        action: commands.len(),
                        label: app.name().into(),
                        icon,
                        image: None,
                        shortcut,
                        enabled: true,
                        starts_group: false,
                    });
                    commands.push(DockCommand::Activate(Action::App(app)));
                }
            }
            _ => return false,
        }
        if !from_start {
            self.close_app_panels();
        }
        self.show_menu(point, items, commands);
        true
    }

    fn show_menu(&mut self, point: Point, items: Vec<MenuItem<usize>>, commands: Vec<DockCommand>) {
        self.desktop_files.close_menu();
        let view = ContextMenu::new((point.x as f32, point.y as f32), items);
        self.dock_menu = Some(DockMenu {
            view,
            commands,
            tray: None,
            child: None,
            image: None,
        });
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

    pub(crate) fn dock_menu_pointer(&self, size: Size, point: Point) -> Option<bool> {
        let viewport = self.dock_menu_viewport(size);
        let point = (point.x as f32, point.y as f32);
        let mut menu = self.dock_menu.as_ref()?;
        let Some(depth) = menu.hit(viewport, point) else {
            return Some(false);
        };
        for _ in 0..depth {
            menu = menu.child.as_deref()?;
        }
        Some(menu.view.clickable(menu.view.bounds(viewport), point))
    }

    pub(crate) fn dock_menu_motion(&mut self, size: Size, point: Point) -> bool {
        let viewport = self.dock_menu_viewport(size);
        let Some(menu) = &mut self.dock_menu else {
            return false;
        };
        let point = (point.x as f32, point.y as f32);
        let depth = menu.hit(viewport, point).unwrap_or(0);
        let Some(menu) = menu.level(depth) else {
            return false;
        };
        let bounds = menu.view.bounds(viewport);
        // Keep the branch alive while crossing padding or the gap between panels.
        if menu.child.is_some() && !matches!(menu.view.click(bounds, point), MenuInput::Activate(_))
        {
            return false;
        }
        if !menu.view.hover(bounds, point) {
            return false;
        }
        menu.image = None;
        menu.child = None;
        if let Some(index) = menu.view.selected_action() {
            menu.open_child(&self.tray, index);
        }
        true
    }

    pub(crate) fn dock_menu_scroll(&mut self, size: Size, point: Point, lines: i32) -> bool {
        let viewport = self.dock_menu_viewport(size);
        let Some(menu) = &mut self.dock_menu else {
            return false;
        };
        let depth = menu
            .hit(viewport, (point.x as f32, point.y as f32))
            .unwrap_or_else(|| menu.depth());
        let Some(menu) = menu.level(depth) else {
            return false;
        };
        let changed = menu
            .view
            .scroll(menu.view.bounds(viewport), lines.saturating_neg());
        if changed {
            menu.image = None;
            menu.child = None;
        }
        changed
    }

    pub(crate) fn dock_menu_click(&mut self, size: Size, point: Point) -> Option<DockCommand> {
        let viewport = self.dock_menu_viewport(size);
        let point = (point.x as f32, point.y as f32);
        let root = self.dock_menu.as_mut()?;
        let Some(depth) = root.hit(viewport, point) else {
            self.close_dock_menu();
            return None;
        };
        let menu = root.level(depth)?;
        let input = menu.view.click(menu.view.bounds(viewport), point);
        self.dock_menu_input(depth, input)
    }

    pub(crate) fn dock_menu_key(&mut self, size: Size, key: Key) -> Option<DockCommand> {
        let viewport = self.dock_menu_viewport(size);
        let root = self.dock_menu.as_mut()?;
        let depth = root.depth();
        if depth > 0 && matches!(key, Key::Named(NamedKey::Left | NamedKey::Escape)) {
            root.level(depth - 1)?.child = None;
            return None;
        }
        let menu = root.level(depth)?;
        if key == Key::Named(NamedKey::Right) && menu.tray.is_some() {
            menu.open_child(&self.tray, menu.view.selected_action()?);
            return None;
        }
        let input = menu.view.key(key);
        if matches!(input, MenuInput::Updated) {
            menu.view.reveal_selected(menu.view.bounds(viewport));
            menu.image = None;
        }
        self.dock_menu_input(depth, input)
    }

    fn dock_menu_input(&mut self, depth: usize, input: MenuInput<usize>) -> Option<DockCommand> {
        match input {
            MenuInput::Activate(index) => {
                let menu = self.dock_menu.as_mut()?.level(depth)?;
                if let Some(tray) = &menu.tray {
                    if tray.is_submenu(index) {
                        menu.open_child(&self.tray, index);
                    } else {
                        let show = menu.invoke(&self.tray, index);
                        self.close_dock_menu();
                        return show
                            .and_then(|id| self.tray_window(id))
                            .map(DockCommand::Activate);
                    }
                    None
                } else {
                    let command = self.dock_menu.take()?.commands.into_iter().nth(index)?;
                    if self.launcher.open
                        && matches!(
                            command,
                            DockCommand::Uninstall(_)
                                | DockCommand::Activate(_)
                                | DockCommand::Custom(..)
                                | DockCommand::CustomExternal(..)
                                | DockCommand::SelectTab(..)
                        )
                    {
                        self.close_app_panels();
                    }
                    Some(command)
                }
            }
            MenuInput::Dismiss => {
                self.close_dock_menu();
                None
            }
            MenuInput::Updated | MenuInput::Ignored => None,
        }
    }

    pub(super) fn tray_levels(&self) -> usize {
        self.dock_menu
            .as_ref()
            .filter(|m| m.tray.is_some())
            .map_or(0, |m| 1 + m.depth())
    }

    pub(super) fn pointer_menu_open(&self) -> bool {
        (self.launcher.open && self.dock_menu.is_some())
            || matches!(
                self.dock_menu
                    .as_ref()
                    .and_then(|menu| menu.commands.first()),
                Some(DockCommand::Frame(..))
            )
    }

    pub(crate) fn dock_menu_open(&self) -> bool {
        self.dock_menu.is_some()
    }

    pub(crate) fn close_dock_menu(&mut self) {
        self.dock_menu = None;
    }

    pub(crate) fn set_external_pin(&mut self, id: String, pinned: bool) {
        if pinned {
            if !self.preferences.current.pin_external(&id) {
                self.desktop_files
                    .notify_error("Could not pin application".into());
                return;
            }
        } else {
            self.preferences
                .current
                .external_pins
                .retain(|entry| *entry != id);
        }
        self.update_task_buttons();
        self.preferences.current.set_dock_order(&self.dock_order);
        self.preferences.enqueue_save();
        self.invalidate();
    }

    pub(crate) fn set_dock_pin(&mut self, app: App, pinned: bool) {
        self.preferences.set_pinned(app, pinned);
        self.update_task_buttons();
        self.invalidate();
    }
}

#[test]
fn external_menu_closes_only_the_windows_in_its_group() {
    use super::{desktop_actions::Installed, Task};
    let size = (1280, 720).into();
    let mut shell = Shell::new(
        std::path::Path::new("../../distro/common/background.png"),
        false,
    )
    .unwrap();
    shell.size = size;
    let path = std::path::PathBuf::from("/test/chat.desktop");
    shell.installed.push(Installed {
        removable: false,
        aliases: Vec::new(),
        id: "chat".into(),
        native: false,
        class: Some("Chat".into()),
        path: path.clone(),
        name: "Chat".into(),
        search: "chat".into(),
        icon: None,
    });
    shell.preferences.current.external_pins.push("chat".into());
    let task = |window, class: &str| Task {
        tabs: Default::default(),
        window,
        class: Some(class.into()),
        title: "Chat".into(),
        app: None,
        minimized: true,
        active: false,
        icon: None,
        preview: None,
    };
    let mut tasks = vec![task(TaskId::Native(99), "other")];
    let mut expected = Vec::new();
    for window in [
        None,
        Some(TaskId::Native(1)),
        Some(TaskId::Native(2)),
        Some(TaskId::X11(3)),
    ] {
        if let Some(window) = window {
            tasks.push(task(window, "chat"));
            expected.push(window);
        }
        shell.update_tasks(tasks.clone(), &[], size);
        let button = shell
            .dock_controls(size)
            .into_iter()
            .find(|c| c.action == Action::External(path.clone()))
            .unwrap();
        let point = shell.dock_bounds(size).unwrap().loc + button.bounds.loc + (15, 15).into();
        assert!(shell.open_dock_menu(size, point));
        let menu = shell.dock_menu.take().unwrap();
        let close = menu.commands.iter().find_map(|command| match command {
            DockCommand::CloseWindows(ids) => Some(ids),
            _ => None,
        });
        assert!(close == (!expected.is_empty()).then_some(&expected));
    }
}

#[test]
fn dock_rows_use_the_app_image_and_action_symbols() {
    let image = Arc::new(Pixmap::new(16, 16).unwrap());
    let mut items = Vec::new();
    let mut commands = Vec::new();
    for command in [
        DockCommand::Activate(Action::App(App::Browser)),
        DockCommand::Activate(Action::Window(TaskId::Native(7))),
        DockCommand::Custom(App::Browser, CString::new("new-window").unwrap()),
        DockCommand::Custom(App::Browser, CString::new("new-private-window").unwrap()),
        DockCommand::Pin(App::Browser, false),
        DockCommand::CloseApp(App::Browser),
    ] {
        add_row(
            &mut items,
            &mut commands,
            "Test".into(),
            command,
            false,
            Some(image.clone()),
        );
    }
    assert!(items[..2]
        .iter()
        .all(|i| Arc::ptr_eq(i.image.as_ref().unwrap(), &image)));
    assert!(items[2..].iter().all(|i| i.image.is_none()));
    assert_eq!(
        items.iter().map(|i| i.icon).collect::<Vec<_>>(),
        ["apps", "apps", "plus", "eye-off", "pin", "close"]
    );
}

#[test]
fn terminal_menu_targets_tabs_in_the_right_window() {
    let size = (1280, 720).into();
    let mut shell = Shell::new(
        std::path::Path::new("../../distro/common/background.png"),
        false,
    )
    .unwrap();
    shell.size = size;
    let task = |id| super::Task {
        window: TaskId::Native(id),
        tabs: vec![(3, "Build".into()), (9, "Docs".into())].into(),
        class: None,
        title: "Build".into(),
        app: Some(App::Terminal),
        preview: None,
        icon: None,
        active: false,
        minimized: true,
    };
    shell.update_tasks(vec![task(1), task(2)], &[], size);
    let button = shell
        .dock_controls(size)
        .into_iter()
        .find(|c| c.action == Action::DockApp(App::Terminal))
        .unwrap();
    let point = shell.dock_bounds(size).unwrap().loc + button.bounds.loc + (15, 15).into();
    assert!(shell.open_dock_menu(size, point));
    let viewport = shell.dock_menu_viewport(size);
    let menu = shell.dock_menu.as_mut().unwrap();
    let bounds = menu.view.bounds(viewport);
    let mut targets = Vec::new();
    for (index, command) in menu.commands.iter().enumerate() {
        if let DockCommand::SelectTab(window, tab) = command {
            targets.push((*window, *tab));
            menu.view.select_index(index);
            assert_eq!(
                menu.view.selected_label(),
                Some(if *tab == 3 { "1. Build" } else { "2. Docs" })
            );
        }
    }
    targets.sort();
    assert_eq!(targets, [(1, 3), (1, 9), (2, 3), (2, 9)]);
    let x = bounds.x as i32 + 15;
    let y = bounds.y as i32;
    assert_eq!(
        shell.dock_menu_pointer(size, (x, y + 16).into()),
        Some(true)
    );
    assert_eq!(shell.dock_menu_pointer(size, (x, y).into()), Some(false));
}

#[test]
fn start_context_preserves_search_until_launch() {
    let size = (1280, 720).into();
    let mut shell = Shell::new(
        std::path::Path::new("../../distro/common/background.png"),
        false,
    )
    .unwrap();
    shell.size = size;
    shell.toggle_start();
    shell.advance_panel(std::time::Instant::now(), true);
    shell.launcher.query = "terminal".into();
    let panel = shell.panel_bounds(size).unwrap();
    let point = panel.loc + shell.menu_controls(size, panel.size)[0].bounds.loc + (15, 15).into();
    assert!(shell.open_dock_menu(size, point));
    assert!(shell.launcher.open && shell.pointer_menu_open());
    assert!(!shell
        .dock_menu
        .as_ref()
        .unwrap()
        .commands
        .iter()
        .any(|cmd| matches!(cmd, DockCommand::Uninstall(_))));
    shell.dock_menu_key(size, Key::Named(NamedKey::Escape));
    assert!(shell.launcher.open && !shell.dock_menu_open());
    assert_eq!(shell.launcher.query, "terminal");
    assert!(shell.open_dock_menu(size, point));
    assert!(matches!(
        shell.dock_menu_input(0, MenuInput::Activate(0)),
        Some(DockCommand::Activate(Action::App(App::Terminal)))
    ));
    assert!(!shell.launcher.open);
}

#[test]
fn start_pins_page_external_apps_without_replacing_defaults() {
    let size = (1280, 720).into();
    let mut shell = Shell::new(
        std::path::Path::new("../../distro/common/background.png"),
        false,
    )
    .unwrap();
    shell.size = size;
    shell.preferences.current = Default::default();
    shell.toggle_start();
    shell.advance_panel(std::time::Instant::now(), true);
    let path = std::path::PathBuf::from("/test/chat.desktop");
    shell.installed.push(super::desktop_actions::Installed {
        removable: false,
        aliases: Vec::new(),
        id: "chat".into(),
        native: false,
        class: None,
        path: path.clone(),
        name: "Chat".into(),
        search: "chat".into(),
        icon: None,
    });
    assert!(shell.preferences.current.pin_start("desktop:chat"));
    assert_eq!(shell.pin_pages(), 2);
    shell.activate(Action::StartPage(1));
    let panel = shell.panel_bounds(size).unwrap();
    let first = &shell.menu_controls(size, panel.size)[0];
    assert!(first.action == Action::External(path));
    let point = panel.loc + first.bounds.loc + (15, 15).into();
    assert!(shell.open_dock_menu(size, point));
    let menu = shell.dock_menu.as_ref().unwrap();
    assert!(menu
        .commands
        .iter()
        .any(|cmd| matches!(cmd,DockCommand::PinStart(id,false) if id=="desktop:chat")));
    assert!(menu
        .commands
        .iter()
        .any(|cmd| matches!(cmd,DockCommand::PinExternal(id,true) if id=="chat")));
    assert!(!menu
        .commands
        .iter()
        .any(|cmd| matches!(cmd, DockCommand::Uninstall(_))));
    shell.installed.last_mut().unwrap().removable = true;
    assert!(shell.open_dock_menu(size, point));
    assert!(shell.dock_menu.as_ref().unwrap().commands.iter().any(|cmd|matches!(cmd,DockCommand::Uninstall(path) if path == std::path::Path::new("/test/chat.desktop"))));
    shell.preferences.current.start_pins.pop();
    assert_eq!(shell.pin_page(), 0);
    assert!(shell.home_results()[0].0 == Action::App(App::Files));
}
