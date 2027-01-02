use crate::shell::history::Clip;
use std::{
    ffi::OsString,
    io,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        net::UnixListener,
    },
    path::PathBuf,
    time::{Duration, Instant},
};

use fontdue::{Font, FontSettings};
use rustix::event::PollFd;
use senin_display::{Event, Key, Modifiers, NamedKey, WindowAction};
use senin_files::{Command as FileCommand, Operation};

use crate::{
    geometry::{Point, Rectangle, Size},
    login::{self, Greeter, Reveal},
    peer::{Action as PeerAction, Peer},
    render::{Canvas, Image, Scene},
    shell::{
        launch_desktop_action, launch_external_desktop_action, Action, App, DockCommand, Panel,
        Shell, Task, TaskId, FONT,
    },
    windows::{Corners, Edges, Hit, Mode, MoveDrag, ResizeCursor, Row, Window, WindowId},
};

// Wheel values are signed fractions of a detent in units of 1/120.
// For smooth motion, None means absent and Some(0.) ends that axis.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Scroll {
    Wheel {
        horizontal: i32,
        vertical: i32,
    },
    #[cfg(any(feature = "drm-backend", all(test, feature = "wayland-backend")))]
    Finger {
        horizontal: Option<f64>,
        vertical: Option<f64>,
    },
    #[cfg(any(feature = "drm-backend", all(test, feature = "wayland-backend")))]
    Continuous {
        horizontal: Option<f64>,
        vertical: Option<f64>,
    },
}

pub(crate) mod capture;
mod lifecycle;

// One native socket represents one application window. Wayland processes
// routinely create multiple toplevels, including temporary dialogs.
const MAX_NATIVE_PEERS: usize = 12;
const MAX_WAYLAND_TOPLEVELS: usize = 64;

#[cfg(any(feature = "drm-backend", test))]
fn text_window_cursor(client_y: i32) -> &'static str {
    if client_y < senin_ui::HEADER_HEIGHT as i32 {
        "default"
    } else {
        "text"
    }
}

#[test]
fn native_tabs_and_toolbar_use_the_arrow_above_the_text_area() {
    let edge = senin_ui::HEADER_HEIGHT as i32;
    assert_eq!(text_window_cursor(0), "default");
    assert_eq!(text_window_cursor(edge - 1), "default");
    assert_eq!(text_window_cursor(edge), "text");
}

pub(crate) enum ExternalCommand {
    Frame(u32, crate::shell::FrameAction),
    Focus(u32),
    Minimize(u32),
    Close(u32),
    RefreshPreviews,
    DropFiles(Point, Vec<Vec<u8>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PasteTarget {
    Client(WindowId),
    DesktopName,
    Launcher,
}

impl From<WindowId> for PasteTarget {
    fn from(id: WindowId) -> Self {
        Self::Client(id)
    }
}

pub(crate) enum ClipboardRequest {
    Copy(String),
    Image(Vec<u8>),
    Paste(PasteTarget),
}

enum Grab {
    Move(WindowId, MoveDrag),
    Resize(WindowId, Point, Rectangle, Edges),
    Control(WindowId, WindowAction),
    Client(WindowId, Point),
    Files(WindowId, Vec<Vec<u8>>, Option<(Point, Image)>),
    DesktopEntry(PathBuf, Point),
    DesktopSelection(Point),
}

impl Grab {
    fn owner(&self) -> Option<WindowId> {
        match self {
            Self::Move(id, ..)
            | Self::Resize(id, ..)
            | Self::Control(id, ..)
            | Self::Client(id, ..)
            | Self::Files(id, ..) => Some(*id),
            Self::DesktopEntry(..) | Self::DesktopSelection(..) => None,
        }
    }
}

pub(crate) struct Desktop {
    pub output: Size,
    pub redraw: bool,
    pub traffic: crate::frame_trace::Traffic,
    pub drag_moved: bool,
    #[cfg(feature = "drm-backend")]
    pub cursor_moved: bool,
    pub running: bool,
    pub greeter: Option<Greeter>,
    pub reveal: Option<Reveal>,
    #[cfg(any(feature = "wayland-backend", feature = "drm-backend"))]
    pub cursor_name: Option<&'static str>,
    #[cfg(feature = "wayland-backend")]
    pub cursor_bitmap: Option<(Image, Point)>,
    pub refresh_hz: u16,
    pub physical_size: Option<(u16, u16)>,
    pub display_status: senin_display::DisplayStatus,
    pub input_status: senin_display::InputSettings,
    pub input_request: Option<(senin_display::Setting, u8)>,
    pub display_request: Option<senin_display::DisplayAction>,
    client_damage: Option<Rectangle>,
    panel_shadow: Option<Image>,
    pub(crate) socket: PathBuf,
    font: Font,
    shell: Option<Shell>,
    login_uid: Option<u32>,
    lock_wallpaper: Option<Image>,
    depth_time: Option<crate::shell::Clock>,
    wallpaper: Option<Vec<u32>>,
    windows: Vec<Window>,
    lifecycle: Option<lifecycle::Transition>,
    pub has_external_frames: bool,
    magnifier: bool,
    capture: capture::Capture,
    pub(crate) share: crate::portal::stream::Renderer,
    next_id: WindowId,
    focused: Option<WindowId>,
    launches: Option<std::sync::mpsc::Receiver<crate::portal::Launch>>,
    launch_input: Option<Instant>,
    pending_raise: Option<(WindowId, Instant)>,
    pointer: Point,
    pub(crate) modifiers: Modifiers,
    hover: Option<WindowId>,
    grab: Option<Grab>,
    #[cfg(feature = "wayland-backend")]
    navigation: [Option<crate::wayland::NavigationPress>; 2],
    #[cfg(feature = "wayland-backend")]
    pub(crate) released_over_files: Option<(WindowId, Point)>,
    #[cfg(feature = "wayland-backend")]
    pub(crate) wayland_drop: Option<(crate::wayland::View, Point, Vec<Vec<u8>>)>,
    last_title_click: Option<(WindowId, Point, Instant)>,
    external_tasks: Vec<Task>,
    external_windows: Vec<Rectangle>,
    external_frames: Vec<(u32, Rectangle, i32)>,
    // Bottom to top. Openbox sees only one window for all native clients.
    stack: Vec<TaskId>,
    external_fullscreen: bool,
    activate_desktop: bool,
    show_desktop_windows: Option<Vec<TaskId>>,
    picker_parent: Option<(WindowId, u32)>,
    external_commands: Vec<ExternalCommand>,
    clipboard_pick: Option<Clip>,
    clipboard_requests: Vec<ClipboardRequest>,
}

impl Desktop {
    pub(crate) fn play_sound(&self, sound: crate::shell::Sound) {
        if let Some(shell) = &self.shell {
            shell.play_sound(sound);
        }
    }

    pub fn new(socket: PathBuf, shell: Option<Shell>, output: Size) -> Result<Self, crate::Error> {
        Ok(Self {
            output,
            redraw: true,
            traffic: Default::default(),
            drag_moved: false,
            #[cfg(feature = "drm-backend")]
            cursor_moved: false,
            running: true,
            greeter: None,
            reveal: None,
            #[cfg(any(feature = "wayland-backend", feature = "drm-backend"))]
            cursor_name: Some("default"),
            #[cfg(feature = "wayland-backend")]
            cursor_bitmap: None,
            refresh_hz: 0,
            physical_size: None,
            display_status: Default::default(),
            input_status: Default::default(),
            input_request: None,
            display_request: None,
            client_damage: None,
            panel_shadow: None,
            socket,
            font: Font::from_bytes(std::fs::read(FONT)?, FontSettings::default())?,
            shell,
            login_uid: None,
            lock_wallpaper: None,
            depth_time: None,
            wallpaper: None,
            windows: Vec::new(),
            lifecycle: None,
            has_external_frames: false,
            magnifier: false,
            capture: Default::default(),
            share: Default::default(),
            next_id: 1,
            focused: None,
            launches: None,
            launch_input: None,
            pending_raise: None,
            pointer: (-1, -1).into(),
            modifiers: Modifiers::default(),
            hover: None,
            grab: None,
            #[cfg(feature = "wayland-backend")]
            navigation: [None, None],
            #[cfg(feature = "wayland-backend")]
            released_over_files: None,
            #[cfg(feature = "wayland-backend")]
            wayland_drop: None,
            last_title_click: None,
            external_tasks: Vec::new(),
            external_windows: Vec::new(),
            external_frames: Vec::new(),
            stack: Vec::new(),
            external_fullscreen: false,
            activate_desktop: false,
            show_desktop_windows: None,
            picker_parent: None,
            external_commands: Vec::new(),
            clipboard_pick: None,
            clipboard_requests: Vec::new(),
        })
    }

    pub fn input_shell(&mut self) -> Option<&mut Shell> {
        if self.greeter.is_some() {
            None
        } else {
            self.shell.as_mut()
        }
    }

    pub fn focused_bounds(&self) -> Option<Rectangle> {
        let id = self.focused?;
        self.windows
            .iter()
            .find(|w| w.id == id && w.visible())
            .map(|w| w.bounds)
    }

    #[cfg(feature = "wayland-backend")]
    pub fn focused_wayland_bounds(&self) -> Option<Rectangle> {
        let id = self.focused?;
        self.windows
            .iter()
            .find(|w| w.id == id && w.visible() && w.peer.is_wayland())
            .map(|w| w.bounds)
    }

    pub fn focused_client(&self) -> Option<WindowId> {
        self.focused
    }

    pub fn record_clip(&mut self, clip: Clip) {
        // A newer text or image selection supersedes the session's file list.
        senin_files::discard_file_selection(&self.socket);
        if let Some(shell) = self.input_shell() {
            shell.history.record(clip);
            self.redraw |= shell.history.open;
        }
    }

    pub fn history_open(&self) -> bool {
        self.greeter.is_none() && self.shell.as_ref().is_some_and(|s| s.history.open)
    }

    pub fn shell_needs_keyboard_grab(&self) -> bool {
        self.history_open()
            || (self.greeter.is_none()
                && self.external_active()
                && self.shell_visible()
                && self.shell.as_ref().is_some_and(Shell::panel_needs_keys))
    }

    fn history_visible(&self) -> bool {
        self.greeter.is_none()
            && self
                .shell
                .as_ref()
                .is_some_and(|s| s.history.open || s.history.moving())
    }

    pub fn toggle_clipboard(&mut self) {
        if self.grab.is_some() || self.switching() {
            return;
        }
        let pointer = self.pointer;
        if let Some(shell) = self.input_shell() {
            if !shell.history.open {
                shell.close_app_panels();
                shell.close_dock_menu();
                shell.desktop_files.close_menu();
            }
            shell.history.toggle(pointer);
            self.redraw = true;
        }
    }

    pub fn publish_image_file(&self, png: &[u8]) -> io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let path = self.socket.with_extension("png");
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(&path)?;
        file.write_all(png)?;
        Operation::Mark {
            paths: vec![path],
            cut: false,
        }
        .run(&self.socket)?;
        Ok(())
    }

    fn window_mut(&mut self, id: WindowId) -> Option<&mut Window> {
        self.windows.iter_mut().find(|window| window.id == id)
    }

    pub(crate) fn add_peer(&mut self, peer: Peer) -> bool {
        let wayland = peer.is_wayland();
        let limit = if wayland {
            MAX_WAYLAND_TOPLEVELS
        } else {
            MAX_NATIVE_PEERS
        };
        if self
            .windows
            .iter()
            .filter(|w| w.peer.is_wayland() == wayland)
            .count()
            >= limit
        {
            return false;
        }
        self.windows
            .push(Window::new(self.next_id, peer, self.usable()));
        self.next_id += 1;
        true
    }

    pub fn client_fds(&self) -> impl Iterator<Item = PollFd<'_>> {
        self.windows
            .iter()
            .filter_map(|window| window.peer.poll_fd())
    }

    fn held_window(&self) -> Option<WindowId> {
        match self.grab {
            Some(Grab::Move(id, MoveDrag { active: true, .. }) | Grab::Resize(id, ..)) => Some(id),
            _ => None,
        }
    }

    pub fn needs_frame(&self) -> bool {
        #[cfg(feature = "drm-backend")]
        if self.cursor_moved {
            return true;
        }
        self.redraw
            || self.drag_moved
            || self.client_damage.is_some()
            || self
                .windows
                .iter()
                .any(|w| w.transitioning() || w.lifting(self.held_window() == Some(w.id)))
            || self.lifecycle.is_some()
            || self.reveal.is_some()
            || self
                .shell
                .as_ref()
                .is_some_and(|shell| shell.motion_active() || shell.desktop_files.landing_active())
    }

    pub fn reduced_motion(&self) -> bool {
        self.shell.as_ref().is_some_and(Shell::reduce_motion)
    }
    pub fn resizing(&self) -> bool {
        matches!(self.grab, Some(Grab::Resize(..)))
    }

    pub fn menu_pointer(&self) -> Option<bool> {
        if self.greeter.is_some() || self.switching() || self.history_open() || self.grab.is_some()
        {
            return None;
        }
        if let Some(shell) = &self.shell {
            if let Some(clickable) = shell
                .dock_menu_pointer(self.output, self.pointer)
                .or_else(|| shell.desktop_files.menu_pointer(self.output, self.pointer))
            {
                return Some(clickable);
            }
            if self.shell_visible() && shell.pointer_over(self.output, self.pointer.to_f64()) {
                return None;
            }
        }
        let window = self.hit(self.pointer)?;
        if matches!(window.hit(self.pointer), Hit::Contents) {
            return window.peer.menu_cursor;
        }
        None
    }

    #[cfg(feature = "drm-backend")]
    pub fn shell_cursor(&mut self) -> Option<&'static str> {
        if let Some(clickable) = self.menu_pointer() {
            return Some(if clickable { "pointer" } else { "default" });
        }
        // Keyboard overlays can take pointer input without a Wayland leave.
        // Preserve the client's requested shape for when the overlay closes.
        if self.greeter.is_some() || self.switching() || self.history_open() {
            Some("default")
        } else if matches!(
            self.grab,
            Some(Grab::Move(..) | Grab::Files(..) | Grab::DesktopEntry(..))
        ) {
            Some("grabbing")
        } else {
            if self.shell_visible() {
                if let Some(shell) = &mut self.shell {
                    let point = self.pointer.to_f64();
                    if shell.pointer_over(self.output, point) {
                        return Some(shell.panel_cursor(self.output, point));
                    }
                }
            }
            let window = self.hit(self.pointer)?;
            match window.hit(self.pointer) {
                Hit::Chrome(_) => Some("pointer"),
                Hit::Contents if matches!(window.peer.app, Some(App::Editor | App::Terminal)) => {
                    Some(text_window_cursor(window.client_point(self.pointer).y))
                }
                _ => None,
            }
        }
    }

    pub fn resize_cursor(&self) -> Option<ResizeCursor> {
        match self.grab {
            Some(Grab::Resize(_, _, _, edges)) => return Some(edges.cursor()),
            Some(_) => return None,
            None => {}
        }
        let Hit::Resize(edges) = self.hit(self.pointer)?.hit(self.pointer) else {
            return None;
        };
        if self.greeter.is_some()
            || self.switching()
            || self.history_open()
            || self.shell.as_ref().is_some_and(|shell| {
                shell.dock_menu_open()
                    || shell.desktop_files.has_menu()
                    || (self.shell_visible()
                        && shell.pointer_over(self.output, self.pointer.to_f64()))
            })
        {
            return None;
        }
        Some(edges.cursor())
    }

    pub fn advance_shell(&mut self, now: Instant) -> Option<Rectangle> {
        #[cfg(feature = "drm-backend")]
        {
            self.cursor_moved = false;
        }
        self.redraw |= self.magnifier;
        let immediate = self.reduced_motion();
        self.advance_lifecycle(now, immediate);
        if let Some(shell) = &mut self.shell {
            self.redraw |= shell.desktop_files.advance_landing(now, immediate);
        }
        let held = self.held_window();
        let cached = self.drag_window().map(|(id, _, _)| id);
        for window in &mut self.windows {
            self.redraw |= window.advance(now, immediate);
            if window.advance_lift(now, held == Some(window.id), immediate) {
                if cached == Some(window.id) {
                    self.drag_moved = true;
                } else {
                    self.redraw = true;
                }
            }
        }
        if let Some(reveal) = &mut self.reveal {
            if !reveal.advance(now, self.shell.as_ref().is_some_and(Shell::reduce_motion)) {
                self.reveal = None;
            }
            self.redraw = true;
        }
        let client_damage = self.client_damage.take();
        let window_dragging = self.drag_window().is_some();
        self.redraw |= window_dragging && client_damage.is_some();
        let immediate = window_dragging || (!self.shell_visible() && !self.history_visible());
        let shell_damage = self
            .shell
            .as_mut()
            .filter(|shell| shell.motion_active())
            .map(|shell| {
                let preview = shell.advance_group_preview(now, &self.windows);
                let damage = shell.advance_panel(now, immediate);
                if preview && shell.preview_needs_external_frames() {
                    self.external_commands
                        .push(ExternalCommand::RefreshPreviews);
                }
                self.redraw |= preview;
                damage
            })
            .flatten();
        self.redraw |= immediate && shell_damage.is_some();
        // X11 presents these panels in separate windows. Preserve actual
        // client damage, but don't repaint the underlying desktop for a slide.
        if self.has_external_frames && !immediate {
            return client_damage;
        }
        match (client_damage, shell_damage) {
            (Some(client), Some(shell)) => Some(client.union(shell)),
            _ => client_damage.or(shell_damage),
        }
    }

    pub fn snap_bounds(&self) -> Option<Rectangle> {
        let Some(Grab::Move(_, drag)) = self.grab else {
            return None;
        };
        Some(drag.snap?.placement(self.output, self.usable()))
    }

    pub fn paint_snap(scene: &mut impl Scene, bounds: Rectangle) {
        let (x, y) = (bounds.loc.x + 5, bounds.loc.y + 5);
        let (w, h) = (bounds.size.w - 10, bounds.size.h - 10);
        if w > 4 && h > 4 {
            scene.fill_translucent(Rectangle::new((x, y).into(), (w, h).into()), 0x559dff, 72);
            for (left, top, width, height) in [
                (x, y, w, 2),
                (x, y + h - 2, w, 2),
                (x, y, 2, h),
                (x + w - 2, y, 2, h),
            ] {
                scene.fill(
                    Rectangle::new((left, top).into(), (width, height).into()),
                    0xa9d2ff,
                );
            }
        }
    }

    pub fn drag_window(&self) -> Option<(WindowId, Rectangle, crate::windows::Corners)> {
        if self.magnifier {
            return None;
        }
        let Some(Grab::Move(
            id,
            MoveDrag {
                active: true, snap, ..
            },
        )) = self.grab
        else {
            return None;
        };
        // X11 gives the preview its own layer below the moving window.
        if snap.is_some() && !self.has_external_frames {
            return None;
        }
        self.top()
            .filter(|window| window.id == id)
            .map(|window| (id, window.bounds, self.window_corners(window)))
    }

    pub fn drag_lift(&self) -> u8 {
        if self.shell.as_ref().is_some_and(|s| !s.shadows()) {
            return 0;
        }
        self.top().map_or(0, |window| window.shadow_strength(true))
    }

    pub fn dragging_files(&self) -> bool {
        matches!(self.grab, Some(Grab::Files(..)))
            || self
                .shell
                .as_ref()
                .is_some_and(|shell| shell.desktop_files.dragging())
    }

    #[cfg(feature = "wayland-backend")]
    pub(crate) fn files_target(&self) -> Option<(WindowId, Point)> {
        if self.greeter.is_some()
            || self.switching()
            || self.history_open()
            || self
                .shell
                .as_ref()
                .is_some_and(|s| s.pointer_over(self.output, self.pointer.to_f64()))
        {
            return None;
        }
        let w = self.hit(self.pointer)?;
        (w.peer.app == Some(App::Files)
            && w.peer.copy_drop
            && !w.peer.picker
            && w.content().contains(self.pointer))
        .then(|| (w.id, w.client_point(self.pointer)))
    }

    #[cfg(feature = "wayland-backend")]
    pub(crate) fn receive_files(
        &mut self,
        (id, point): (WindowId, Point),
        paths: Vec<Vec<u8>>,
    ) -> bool {
        let Some(w) = self.window_mut(id).filter(|w| {
            w.visible() && w.peer.copy_drop && w.peer.app == Some(App::Files) && !w.peer.picker
        }) else {
            return false;
        };
        w.peer.send(Event::FileDrop {
            x: point.x,
            y: point.y,
            paths,
            copy_only: true,
        });
        true
    }

    #[cfg(feature = "wayland-backend")]
    pub(crate) fn file_drag_target(&self) -> Option<(crate::wayland::View, Point)> {
        if !self.dragging_files()
            || self.greeter.is_some()
            || self.switching()
            || self.history_open()
            || (self.shell_visible()
                && self
                    .shell
                    .as_ref()
                    .is_some_and(|s| s.pointer_over(self.output, self.pointer.to_f64())))
        {
            return None;
        }
        let w = self.hit(self.pointer)?;
        if !w.content().contains(self.pointer) {
            return None;
        }
        Some((w.peer.wayland_view()?.clone(), w.client_point(self.pointer)))
    }

    pub fn file_drag_panel(&self) -> Option<Panel<'_>> {
        match &self.grab {
            Some(Grab::Files(_, _, Some((anchor, image)))) => Some(Panel {
                bounds: Rectangle::new(self.pointer - *anchor, image.size),
                image,
                slide_y: 0,
                opacity: 230,
            }),
            Some(Grab::DesktopEntry(_, start)) => self
                .shell
                .as_ref()?
                .desktop_files
                .drag_panel(*start, self.pointer),
            _ => None,
        }
    }

    pub fn drag_over_external(&self) -> bool {
        self.dragging_files()
            && self.has_external_frames
            && self.hit(self.pointer).is_none()
            && self
                .external_frames
                .iter()
                .any(|(_, bounds, _)| bounds.contains(self.pointer))
    }

    pub fn drag_revision(&self) -> Option<u64> {
        self.top()?.peer.frame.as_ref().map(|frame| frame.revision)
    }

    pub fn drag_layer(&self, id: WindowId) -> Option<Canvas> {
        let window = self.top().filter(|window| window.id == id)?;
        let mut layer = Canvas::new(window.bounds.size);
        window.draw_layer(
            &mut layer,
            self.shell.as_ref(),
            self.focused == Some(id),
            self.window_corners(window),
        );
        Some(layer)
    }

    pub fn taskbar(&self) -> Option<Panel<'_>> {
        if self.greeter.is_some() || self.reveal.is_some() || !self.shell_visible() {
            return None;
        }
        self.shell.as_ref()?.taskbar(self.output)
    }

    pub fn panels(&mut self, area: Option<Rectangle>) -> Vec<Panel<'_>> {
        self.panel_layers(area).0
    }

    fn panel_layers(&mut self, area: Option<Rectangle>) -> (Vec<Panel<'_>>, &[Window]) {
        if self.history_visible() && !self.shell_visible() {
            let shell = self.shell.as_mut().unwrap();
            shell.prepare_history(self.output);
            return (
                shell.history.panel(self.output).into_iter().collect(),
                &self.windows,
            );
        }
        let visible = self.shell_visible();
        let panels = self
            .shell
            .as_mut()
            .filter(|shell| {
                visible && area.is_none_or(|area| shell.panels_intersect(self.output, area))
            })
            .map_or_else(Vec::new, |shell| {
                // Animation and task updates can move a card under a stationary pointer.
                shell.highlight_preview(self.output, self.pointer.to_f64());
                shell.panels(self.output)
            });
        (panels, &self.windows)
    }

    pub(crate) fn usable(&self) -> Rectangle {
        self.shell
            .as_ref()
            .map_or(Rectangle::from_size(self.output), |_| {
                Shell::work_area(self.output)
            })
    }

    fn top(&self) -> Option<&Window> {
        self.windows.iter().rev().find(|window| window.visible())
    }

    pub fn picker_visible(&self) -> bool {
        self.top().is_some_and(|w| w.peer.picker)
    }

    #[cfg(feature = "wayland-backend")]
    pub fn popup_area(&self) -> Rectangle {
        if self.shell_visible() {
            self.usable()
        } else {
            Rectangle::from_size(self.output)
        }
    }

    fn shell_visible(&self) -> bool {
        self.shell.as_ref().is_some_and(Shell::showing_hud)
            || (!self.external_fullscreen
                && (self.external_active()
                    || self
                        .top()
                        .is_none_or(|window| window.mode != Mode::Fullscreen)))
    }

    pub fn set_external_windows(
        &mut self,
        windows: Vec<Rectangle>,
        frames: Vec<(u32, Rectangle, i32)>,
        fullscreen: bool,
    ) {
        self.external_fullscreen = fullscreen;
        self.external_windows = windows;
        self.stack.retain(|task| match task {
            TaskId::X11(id) => frames.iter().any(|(window, ..)| window == id),
            TaskId::Native(_) => true,
        });
        for &(id, ..) in &frames {
            let task = TaskId::X11(id);
            if !self.stack.contains(&task) {
                self.raise(task);
            }
        }
        self.external_frames = frames;
        self.redraw = true;
    }

    pub fn pointer_grab_active(&self) -> bool {
        self.grab.is_some()
    }

    pub fn stack(&self) -> impl DoubleEndedIterator<Item = TaskId> + '_ {
        self.stack.iter().copied()
    }

    fn raise(&mut self, task: TaskId) {
        self.stack.retain(|id| *id != task);
        self.stack.push(task);
        // Keep paint order, input hit testing and the X11 shape in sync.
        if self.windows.iter().any(|w| w.peer.picker) {
            self.windows.sort_by_key(|w| w.peer.picker);
            self.stack.sort_by_key(|task| {
                self.windows
                    .iter()
                    .any(|w| w.peer.picker && *task == TaskId::Native(w.id))
            });
        }
    }

    fn window_corners(&self, window: &Window) -> Corners {
        let corners = window.corners();
        if corners == Corners::default() {
            return corners;
        }
        let neighbors = self
            .windows
            .iter()
            .filter(|w| w.id != window.id && w.visible())
            .map(|w| self.visual_bounds(w))
            .chain(self.external_frames.iter().map(|(_, bounds, _)| *bounds));
        corners.adjoining(window.bounds, neighbors)
    }

    pub fn native_regions(&self, id: WindowId) -> Vec<Rectangle> {
        if let Some(window) = self.windows.iter().find(|w| w.id == id && w.visible()) {
            return self
                .window_corners(window)
                .regions(self.visual_bounds(window));
        }
        self.lifecycle
            .as_ref()
            .filter(|t| t.id == id && t.closing())
            .map_or_else(Vec::new, lifecycle::Transition::regions)
    }

    pub fn external_dock_blocked(&self) -> bool {
        self.shell
            .as_ref()
            .and_then(|shell| shell.dock_bounds(self.output))
            .is_some_and(|zone| {
                let physical = self
                    .physical_size
                    .map_or(self.output, |(w, h)| (i32::from(w), i32::from(h)).into());
                let zone = zone.map_output(self.output, physical);
                self.external_windows
                    .iter()
                    .any(|bounds| bounds.intersection(zone).is_some())
            })
    }

    fn hit(&self, point: Point) -> Option<&Window> {
        for task in self.stack().rev() {
            match task {
                TaskId::Native(id) => {
                    if let Some(w) = self.windows.iter().find(|w| {
                        w.id == id
                            && w.visible()
                            && w.accepts_input(point)
                            && self.window_corners(w).contains(w.bounds, point)
                    }) {
                        return Some(w);
                    }
                }
                TaskId::X11(id) => {
                    if self
                        .external_frames
                        .iter()
                        .any(|&(window, bounds, radius)| {
                            window == id
                                && crate::windows::Corners::uniform(radius).contains(bounds, point)
                        })
                    {
                        return None;
                    }
                }
            }
        }
        None
    }

    pub fn poll(&mut self, listener: &UnixListener) -> io::Result<Vec<ClipboardRequest>> {
        if let Some(greeter) = &mut self.greeter {
            if let Some(shell) = &mut self.shell {
                self.redraw |= greeter.update_network(shell.poll_network());
            }
            let (changed, signed_in) = greeter.poll();
            self.redraw |= changed;
            self.running &= !signed_in;
            return Ok(Vec::new());
        }
        self.redraw |= self.share.poll();
        self.poll_launches();
        if self.shell.as_mut().is_some_and(Shell::poll_wallpaper) {
            self.wallpaper = None;
            self.redraw = true;
        }
        let hover = self.grab.is_none()
            && self.hit(self.pointer).is_none()
            && !self.history_open()
            && !self.switching();
        if let Some(shell) = &mut self.shell {
            let point = (hover && !shell.pointer_over(self.output, self.pointer.to_f64()))
                .then_some(self.pointer);
            self.redraw |= shell.desktop_files.hover_label(point, Instant::now());
        }
        let image = self.poll_capture();
        if let Some(shell) = self.shell.as_mut() {
            if shell.poll_apps() {
                shell.refresh_task_previews(self.output, &self.windows);
                self.redraw = true;
            }
        }
        self.redraw |= self.shell.as_mut().is_some_and(Shell::poll_preferences);
        let mut mapped = None;
        let mut actions = Vec::new();
        let animate = !self.reduced_motion() && self.shell.is_some();
        let top = self.top().map(|w| w.id);
        #[cfg(feature = "wayland-backend")]
        let work = self.usable();
        self.windows.retain_mut(|window| {
            #[cfg(feature = "wayland-backend")]
            if let Some(request) = window
                .peer
                .wayland_view()
                .and_then(|view| view.take_mode_request())
            {
                window.apply_mode_request(request, self.output, work, !animate);
                self.redraw = true;
            }
            #[cfg(feature = "wayland-backend")]
            if let Some(view) = window.peer.wayland_view() {
                let active = matches!(self.grab, Some(Grab::Resize(id, ..)) if id == window.id);
                self.redraw |= view.interactive_resize(active, window.content().size);
            }
            #[cfg(feature = "wayland-backend")]
            let previous_content = window.content().size;
            let had_frame = window.peer.frame.is_some();
            match window.peer.poll(window.content().size, window.bounds.size) {
                Ok((changed, action)) => {
                    self.traffic.native_bytes += std::mem::take(&mut window.peer.native_bytes);
                    window.commit_resize();
                    #[cfg(feature = "wayland-backend")]
                    if changed {
                        window.constrain_client_size(!had_frame);
                        if window.peer.is_wayland() && window.content().size != previous_content {
                            window.peer.configure(window.content().size);
                        }
                    }
                    self.redraw |= changed;
                    if let Some(mut damage) = window.peer.damage.take().filter(|_| window.visible())
                    {
                        damage.loc = damage.loc + window.content().loc;
                        self.client_damage = Some(
                            self.client_damage
                                .map_or(damage, |previous| previous.union(damage)),
                        );
                    }
                    if let Some(action) = action {
                        actions.push((window.id, action));
                    }
                    if !had_frame && window.peer.frame.is_some() {
                        self.stack.push(TaskId::Native(window.id));
                        if window.visible() {
                            mapped = Some(window.id);
                        }
                    }
                    true
                }
                Err(error) => {
                    tracing::debug!(window = window.id, %error, "native client disconnected");
                    if animate
                        && had_frame
                        && (top == Some(window.id) || window.peer.tray_anchor.is_some())
                        && window.peer.decorated
                    {
                        self.lifecycle =
                            lifecycle::Transition::close(window, self.lifecycle.as_ref());
                    }
                    self.redraw |= had_frame;
                    false
                }
            }
        });
        self.stack.retain(|task| match task {
            TaskId::Native(id) => {
                self.windows.iter().any(|w| w.id == *id)
                    || self.lifecycle.as_ref().is_some_and(|t| t.id == *id)
            }
            TaskId::X11(_) => true,
        });
        // An app can disconnect before the physical button is released.
        // A closing animation in the stack cannot own a pointer grab.
        if self
            .grab
            .as_ref()
            .and_then(Grab::owner)
            .is_some_and(|id| !self.windows.iter().any(|w| w.id == id))
        {
            self.grab = None;
            self.redraw = true;
        }
        // Reclaim disconnected clients before applying the limit to new connections.
        for _ in 0..MAX_NATIVE_PEERS {
            match listener.accept() {
                Ok((stream, _)) => {
                    let peer = Peer::new(stream)?;
                    self.add_peer(peer);
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        if let Some((picker, parent)) = self.picker_parent {
            if !self.windows.iter().any(|w| w.id == picker) {
                self.picker_parent = None;
                if self.focused == Some(picker) && !self.external_active() && mapped.is_none() {
                    self.external_commands.push(ExternalCommand::Focus(parent));
                }
            }
        }
        if let Some(id) = mapped {
            if self.windows.iter().any(|w| w.id == id && w.peer.picker) {
                self.activate_desktop = true;
            }
            if self
                .windows
                .iter()
                .any(|w| w.id == id && w.peer.portal_picker)
            {
                self.picker_parent =
                    self.external_tasks
                        .iter()
                        .find_map(|task| match task.window {
                            TaskId::X11(parent) if task.active => Some((id, parent)),
                            _ => None,
                        });
            }
            self.focus(Some(id));
            self.lifecycle = self
                .top()
                .filter(|w| w.id == id && animate && w.peer.decorated)
                .map(lifecycle::Transition::open);
        } else if self
            .focused
            .is_some_and(|id| !self.windows.iter().any(|w| w.id == id))
        {
            self.focus_next();
        }
        let mut clipboard = std::mem::take(&mut self.clipboard_requests);
        clipboard.extend(image.into_iter().map(ClipboardRequest::Image));
        for (id, action) in actions {
            match action {
                #[cfg(feature = "wayland-backend")]
                PeerAction::Resize(edges) => {
                    let Some(Grab::Client(owner, anchor)) = self.grab else {
                        continue;
                    };
                    if owner != id || self.focused != Some(id) {
                        continue;
                    }
                    let Some(window) = self
                        .windows
                        .iter()
                        .find(|w| w.id == id && w.visible() && w.mode == Mode::Floating)
                    else {
                        continue;
                    };
                    let bounds = window.bounds;
                    self.release_drag_source(id);
                    self.grab = Some(Grab::Resize(id, anchor, bounds, edges));
                    // A client request may arrive after several pointer events.
                    self.drag_resize(id, bounds, edges, self.pointer - anchor);
                }
                PeerAction::TrayPanel(pid, size) => {
                    let anchor = self.shell.as_mut().and_then(|s| s.take_panel_anchor(pid));
                    if let Some(w) = self.window_mut(id) {
                        if let Some(x) = anchor {
                            w.place_panel(x, size)
                        } else {
                            w.peer.dismiss_panel()
                        }
                    }
                }
                PeerAction::Window(action) => self.window_action(id, action),
                PeerAction::CopyText(text) if self.focused == Some(id) => {
                    clipboard.push(ClipboardRequest::Copy(text));
                }
                PeerAction::FileDrag(paths, preview)
                    if self.focused == Some(id)
                        && matches!(
                            self.grab,
                            Some(Grab::Client(owner, _) | Grab::Files(owner, ..)) if owner == id
                        ) =>
                {
                    let paths = match (&self.grab, preview.is_some()) {
                        (Some(Grab::Files(_, existing, _)), true) if !existing.is_empty() => {
                            existing.clone()
                        }
                        _ => paths,
                    };
                    let preview = preview.or_else(|| self.shell.as_ref()?.legacy_drag_icon(&paths));
                    self.grab = Some(Grab::Files(id, paths, preview));
                    self.redraw = true;
                }
                PeerAction::PasteText if self.focused == Some(id) => {
                    clipboard.push(ClipboardRequest::Paste(id.into()));
                }
                PeerAction::Display(action) if self.focused == Some(id) && self.shell.is_some() => {
                    self.display_request = Some(action);
                }
                PeerAction::ChangeSetting(setting, value) if self.focused == Some(id) => {
                    if let Some(shell) = &mut self.shell {
                        if setting.input_index().is_some() {
                            if self.input_status.supports(setting) {
                                self.input_request = Some((setting, value));
                            }
                        } else {
                            shell.change_setting(setting, value);
                        }
                        self.redraw = true;
                    }
                }
                _ => {}
            }
        }
        let mut settings = self.shell.as_ref().map(Shell::settings).unwrap_or_default();
        settings.width = self.output.w as u16;
        settings.height = self.output.h as u16;
        if let Some(size) = self.physical_size {
            (settings.width, settings.height) = size;
        }
        settings.refresh_hz = self.refresh_hz;
        settings.display = self.display_status;
        settings.input = Some(self.input_status);
        for window in &mut self.windows {
            window.peer.update_settings(settings);
        }
        if let Some(shell) = &mut self.shell {
            let window = self.windows.iter().find(|w| Some(w.id) == self.focused);
            shell.read_focus(window.map(|w| (&*w.peer.title, &*w.peer.focus_label)));
        }
        Ok(clipboard)
    }

    pub fn speech_active(&mut self, active: bool) {
        if let Some(shell) = &mut self.shell {
            shell.speech_active(active);
        }
    }

    pub fn paste_text(&mut self, target: impl Into<PasteTarget>, text: String) {
        let target = target.into();
        let PasteTarget::Client(id) = target else {
            if self.greeter.is_none() && self.shell_visible() {
                if let Some(shell) = &mut self.shell {
                    shell.paste_field(target, &text);
                    self.redraw = true;
                }
            }
            return;
        };
        if self.focused == Some(id) {
            if let Some(window) = self.window_mut(id) {
                window.peer.send(Event::ClipboardText(text));
            }
        }
    }

    fn window_action(&mut self, id: WindowId, action: WindowAction) {
        if self
            .windows
            .iter()
            .any(|w| w.id == id && w.peer.tray_anchor.is_some())
        {
            return;
        }
        if self.focused != Some(id) {
            return;
        }
        match action {
            WindowAction::Move => {
                let Some(Grab::Client(owner, anchor)) = self.grab else {
                    return;
                };
                if owner == id {
                    if self
                        .windows
                        .iter()
                        .any(|w| w.id == id && w.peer.is_wayland())
                    {
                        self.release_drag_source(id);
                    }
                    self.begin_move(id, anchor);
                }
            }
            WindowAction::Minimize => self.minimize(id),
            WindowAction::Maximize => self.toggle_mode(id, Mode::Maximized),
            WindowAction::Close => self.close(id),
        }
    }

    #[cfg(feature = "wayland-backend")]
    pub fn begin_test_move(&mut self, anchor: Point) {
        if let Some(id) = self.focused {
            self.begin_move(id, anchor);
        }
    }

    fn begin_move(&mut self, id: WindowId, anchor: Point) {
        let Some(window) = self
            .windows
            .iter()
            .find(|w| w.id == id && w.visible() && w.mode != Mode::Fullscreen)
        else {
            return;
        };
        let drag = MoveDrag::begin(window, anchor, self.usable());
        self.move_window(id, drag, self.pointer);
    }

    fn move_window(&mut self, id: WindowId, mut drag: MoveDrag, point: Point) {
        let (output, work) = (self.output, self.usable());
        let immediate = self.reduced_motion();
        let previous_snap = drag.snap;
        let active = drag.active;
        if let Some(bounds) = drag.update(point, output, work) {
            if let Some(window) = self.window_mut(id) {
                let old = window.bounds;
                if !active {
                    window.interrupt();
                }
                window.mode = Mode::Floating;
                window.floating = bounds;
                window.arrange(output, work);
                if active {
                    window.follow_drag(old);
                } else if drag.mode != Mode::Floating {
                    window.transition(drag.translated(old, point), Default::default(), immediate);
                }
                self.drag_moved |= old != window.bounds;
                self.redraw |= !active
                    || previous_snap != drag.snap
                    || (drag.snap.is_some() && !self.has_external_frames);
            }
        }
        self.grab = Some(Grab::Move(id, drag));
    }

    fn finish_move(&mut self, id: WindowId, drag: MoveDrag, cancel: bool) {
        if !drag.active {
            return;
        }
        let immediate = self.reduced_motion();
        let (output, work) = (self.output, self.usable());
        if let Some(window) = self.window_mut(id) {
            if let Some(mode) = if cancel { Some(drag.mode) } else { drag.snap } {
                let from = window.bounds;
                window.mode = mode;
                window.floating = drag.original;
                window.fit_output(output, work);
                window.transition(from, drag.velocity, immediate);
            }
        }
        self.redraw = true;
    }

    fn cancel_move(&mut self) {
        if let Some(Grab::Move(id, drag)) = self.grab {
            self.grab = None;
            self.finish_move(id, drag, true);
        }
    }

    pub fn resize(&mut self, size: Size) {
        if self.output != size {
            self.share.stop(size);
            self.stop_recording();
        }
        if self.output == size {
            return;
        }
        self.cancel_move();
        self.output = size;
        self.wallpaper = None;
        if matches!(self.grab, Some(Grab::DesktopEntry(..))) {
            self.grab = None;
            if let Some(shell) = &mut self.shell {
                shell.desktop_files.end_drag();
            }
        }
        let usable = self.usable();
        for window in &mut self.windows {
            window.end_transition();
            window.fit_output(size, usable);
        }
        self.redraw = true;
    }

    #[cfg(feature = "wayland-backend")]
    pub(crate) fn activate_wayland(&mut self, matches: impl Fn(&crate::wayland::View) -> bool) {
        if let Some(id) = self
            .windows
            .iter()
            .rev()
            .find(|w| w.peer.frame.is_some() && w.peer.wayland_view().is_some_and(&matches))
            .map(|w| w.id)
        {
            self.raise_launched(id);
        }
    }

    pub fn listen_to_launches(&mut self) -> std::sync::mpsc::SyncSender<crate::portal::Launch> {
        let (sender, receiver) = std::sync::mpsc::sync_channel(8);
        self.launches = Some(receiver);
        sender
    }

    fn poll_launches(&mut self) {
        if !matches!(self.grab, Some(Grab::Client(..))) {
            if let Some((id, at)) = self.pending_raise.take() {
                if at.elapsed() < Duration::from_secs(2) {
                    self.raise_launched(id);
                }
            }
        }
        let Some(launches) = &self.launches else {
            return;
        };
        let Some(launch) = launches.try_iter().take(8).last() else {
            return;
        };
        let Some(input) = self.launch_input else {
            return;
        };
        if launch.at < input || input.elapsed() > Duration::from_secs(3) {
            return;
        }
        let path = &launch.desktop_file;
        let Some(class) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|_| path.extension().is_some_and(|s| s == "desktop"))
        else {
            return;
        };
        // Resolve only existing windows. The signal never authorizes
        // executing a path, opening a URL or toggling the active window.
        let installed = self.shell.as_ref().and_then(|s| s.external_window(path));
        let target = self
            .windows
            .iter()
            .rev()
            .find(|w| {
                w.peer.is_wayland()
                    && w.peer.frame.is_some()
                    && (installed == Some(TaskId::Native(w.id))
                        || w.peer
                            .class
                            .as_deref()
                            .is_some_and(|id| id.eq_ignore_ascii_case(class)))
            })
            .map(|w| w.id);
        if let Some(id) = target {
            self.launch_input = None;
            self.raise_launched(id);
        }
    }

    fn raise_launched(&mut self, id: WindowId) {
        if self.greeter.is_some()
            || self.switching()
            || self.shell.as_ref().is_some_and(|s| s.lock_requested)
            || self.windows.iter().any(|w| w.visible() && w.peer.picker)
        {
            return;
        }
        // Preserve the original client's button release before moving focus.
        match self.grab {
            Some(Grab::Client(..)) => self.pending_raise = Some((id, Instant::now())),
            None => self.focus(Some(id)),
            _ => {}
        }
    }

    fn focus(&mut self, id: Option<WindowId>) {
        if let Some(id) = id {
            let Some(index) = self
                .windows
                .iter()
                .position(|window| window.id == id && window.peer.frame.is_some())
            else {
                return;
            };
            let mut active = self.windows.remove(index);
            active.set_minimized(false);
            self.windows.push(active);
            self.raise(TaskId::Native(id));
        }
        self.set_native_focus(id);
    }

    fn set_native_focus(&mut self, id: Option<WindowId>) {
        if id != self.focused {
            if let Some(index) = self.windows.iter().position(|w| Some(w.id) == self.focused) {
                if self.windows[index].peer.tray_anchor.is_some() {
                    self.retire_panel(index);
                } else {
                    self.windows[index].peer.send(Event::Focus(false));
                }
            }
            if let Some(window) = id.and_then(|id| self.window_mut(id)) {
                window.peer.send(Event::Focus(true));
            }
            self.focused = id;
        }
        self.redraw = true;
    }

    fn focus_next(&mut self) {
        // Keep a keyboard target for when Openbox returns focus to Senin,
        // without raising the next native window past an intervening X11 app.
        let native = self.top().map(|w| w.id);
        self.set_native_focus(native);
        if self.external_active() || !self.external_commands.is_empty() {
            return;
        }
        let external = self
            .stack()
            .rev()
            .take_while(|task| Some(*task) != native.map(TaskId::Native))
            .find_map(|task| match task {
                TaskId::X11(id)
                    if self
                        .external_tasks
                        .iter()
                        .any(|t| t.window == task && !t.minimized) =>
                {
                    Some(id)
                }
                _ => None,
            });
        if let Some(id) = external {
            self.external_commands.push(ExternalCommand::Focus(id));
        }
    }

    pub(crate) fn minimize(&mut self, id: WindowId) {
        if self.windows.iter().any(|w| w.id == id && w.peer.picker) {
            return;
        }
        if let Some(window) = self.window_mut(id) {
            window.end_transition();
            window.set_minimized(true);
        }
        if self.focused == Some(id) {
            self.focus_next();
        }
        self.redraw = true;
    }

    fn toggle_mode(&mut self, id: WindowId, target: Mode) {
        let (output, usable) = (self.output, self.usable());
        let immediate = self.reduced_motion();
        if let Some(window) = self.window_mut(id) {
            let from = window.bounds;
            window.mode = match (window.mode, target) {
                (Mode::Fullscreen, Mode::Fullscreen) => window.fullscreen_from,
                (previous, Mode::Fullscreen) => {
                    window.fullscreen_from = previous;
                    Mode::Fullscreen
                }
                (Mode::Maximized, Mode::Maximized) => Mode::Floating,
                (_, mode) => mode,
            };
            window.fit_output(output, usable);
            window.transition(from, Default::default(), immediate);
            self.redraw = true;
        }
    }

    fn close(&mut self, id: WindowId) {
        if let Some(window) = self.window_mut(id) {
            window.peer.send(Event::Close);
        }
    }

    // Draw only the granted client tree. Desktop crops would also expose
    // unrelated windows, notifications and the desktop through transparent pixels.
    #[cfg(feature = "drm-backend")]
    pub(crate) fn draw_shared_window(
        &self,
        scene: &mut impl Scene,
        target: crate::portal::stream::Target,
    ) -> bool {
        let Some(window) = self
            .windows
            .iter()
            .find(|w| w.id == target.id && !w.peer.picker && w.peer.tray_anchor.is_none())
        else {
            return false;
        };
        let Some(surface) = window.peer.frame.as_ref() else {
            return false;
        };
        let content = Rectangle::from_size(target.size);
        let frame = window.surface_bounds(content);
        scene.surface(window.id, frame, surface, content, 255);
        #[cfg(feature = "wayland-backend")]
        if let Some(view) = window.peer.wayland_view() {
            view.draw_children(scene, frame, surface.size, content);
        }
        true
    }

    #[cfg(feature = "drm-backend")]
    pub(crate) fn shared_cursor(
        &self,
        target: crate::portal::stream::Target,
        point: Point,
    ) -> Option<Point> {
        let window = self.hit(point).filter(|w| w.id == target.id)?;
        let area = window.content();
        if !area.contains(point)
            || self
                .shell
                .as_ref()
                .is_some_and(|s| s.pointer_over(self.output, point.to_f64()))
        {
            return None;
        }
        let local = point - area.loc;
        Some(
            (
                local.x * target.size.w / area.size.w,
                local.y * target.size.h / area.size.h,
            )
                .into(),
        )
    }

    fn sync_tasks(&mut self) {
        #[cfg(feature = "drm-backend")]
        self.share.output.update_windows(
            self.windows
                .iter()
                .rev()
                .filter(|w| {
                    w.peer.frame.is_some() && !w.peer.picker && w.peer.tray_anchor.is_none()
                })
                .filter_map(|w| {
                    let size = w.content().size;
                    ((1..=8192).contains(&size.w) && (1..=8192).contains(&size.h)).then_some((
                        crate::portal::stream::Target { id: w.id, size },
                        w.peer.title.as_str(),
                    ))
                }),
        );
        if let Some(shell) = &mut self.shell {
            shell.update_tasks(
                self.windows
                    .iter()
                    .filter(|w| {
                        w.peer.frame.is_some() && !w.peer.picker && w.peer.tray_anchor.is_none()
                    })
                    .map(|window| Task {
                        tabs: window.peer.tabs.clone(),
                        window: TaskId::Native(window.id),
                        preview: None,
                        icon: None,
                        class: window.peer.class.clone(),
                        app: window.peer.app,
                        title: window.peer.title.clone(),
                        active: self.focused == Some(window.id)
                            && !self.external_tasks.iter().any(|task| task.active),
                        minimized: window.minimized,
                    })
                    .chain(self.external_tasks.iter().cloned())
                    .collect(),
                &self.windows,
                self.output,
            );
        }
    }

    pub fn set_external_tasks(&mut self, tasks: Vec<Task>) {
        let previous_active = self
            .external_tasks
            .iter()
            .find(|task| task.active)
            .map(|task| task.window);
        let was_external_active = self.external_active();
        let is_external_active = tasks.iter().any(|task| task.active);
        let active = tasks
            .iter()
            .find(|task| task.active)
            .map(|task| task.window);
        if let Some(active) = tasks.iter().find(|t| t.active) {
            if !self
                .external_tasks
                .iter()
                .any(|t| t.active && t.window == active.window)
            {
                self.raise(active.window);
            }
        }
        self.external_tasks = tasks;
        if is_external_active
            && (!was_external_active || active.is_some() && active != previous_active)
        {
            if let Some(shell) = &mut self.shell {
                shell.close_app_panels();
                shell.close_dock_menu();
                shell.desktop_files.close_menu();
            }
        }
        self.redraw = true;
    }

    /// Dismiss compositor panels when a click is delivered directly to an
    /// external client rather than through the compositor window.
    pub fn external_pointer_press(&mut self, point: Point) {
        if !self.external_active() {
            return;
        }
        let Some(shell) = &mut self.shell else {
            return;
        };
        if shell.pointer_over(self.output, point.to_f64()) {
            return;
        }
        shell.close_app_panels();
        shell.close_dock_menu();
        shell.desktop_files.close_menu();
        self.redraw = true;
    }

    pub fn external_active(&self) -> bool {
        self.external_tasks.iter().any(|task| task.active)
    }

    pub fn tracking_preview(&self) -> bool {
        self.shell.as_ref().is_some_and(Shell::tracking_preview)
    }
    pub fn crossing_preview_gap(&self) -> bool {
        self.shell
            .as_ref()
            .is_some_and(|s| s.preview_bridge(self.output, self.pointer.to_f64()))
    }
    pub fn switching(&self) -> bool {
        self.shell.as_ref().and_then(Shell::selection).is_some()
    }

    pub fn external_commands(&mut self) -> impl Iterator<Item = ExternalCommand> + '_ {
        self.external_commands.drain(..)
    }

    pub fn take_clipboard_pick(&mut self) -> Option<Clip> {
        self.clipboard_pick.take()
    }

    pub fn take_desktop_activation(&mut self) -> bool {
        std::mem::take(&mut self.activate_desktop)
    }

    fn dock_command(&mut self, command: DockCommand) {
        match command {
            DockCommand::Frame(id, action) => self.external_commands.push(match action {
                crate::shell::FrameAction::Minimize => ExternalCommand::Minimize(id),
                crate::shell::FrameAction::Close => ExternalCommand::Close(id),
                _ => ExternalCommand::Frame(id, action),
            }),
            DockCommand::Activate(action) => self.apply(action),
            DockCommand::SelectTab(id, tab) => {
                let Some(window) = self.window_mut(id) else {
                    return;
                };
                if window
                    .peer
                    .tabs
                    .iter()
                    .any(|(existing, _)| *existing == tab)
                {
                    window.peer.send(Event::SelectTab(tab));
                    self.apply(Action::Window(TaskId::Native(id)));
                }
            }
            DockCommand::CloseWindow(TaskId::Native(id)) => self.close(id),
            DockCommand::CloseWindow(TaskId::X11(id)) => {
                self.external_commands.push(ExternalCommand::Close(id))
            }
            DockCommand::CloseApp(app) => {
                for task in self
                    .external_tasks
                    .iter()
                    .filter(|task| task.app == Some(app))
                {
                    if let TaskId::X11(id) = task.window {
                        self.external_commands.push(ExternalCommand::Close(id));
                    }
                }
                for window in self
                    .windows
                    .iter_mut()
                    .filter(|window| !window.peer.picker && window.peer.app == Some(app))
                {
                    window.peer.send(Event::Close);
                }
            }
            DockCommand::CloseWindows(windows) => {
                for window in windows {
                    self.dock_command(DockCommand::CloseWindow(window));
                }
            }
            DockCommand::Uninstall(path) => {
                App::Software.launch_with(
                    self.socket.as_os_str(),
                    [std::ffi::OsStr::new("--uninstall"), path.as_os_str()],
                );
            }
            DockCommand::PinStart(key, pinned) => {
                if let Some(shell) = &mut self.shell {
                    shell.set_start_pin(key, pinned);
                }
            }
            DockCommand::PinExternal(id, pinned) => {
                if let Some(shell) = &mut self.shell {
                    shell.set_external_pin(id, pinned);
                }
            }
            DockCommand::Pin(app, pinned) => {
                if let Some(shell) = &mut self.shell {
                    shell.set_dock_pin(app, pinned);
                }
            }
            DockCommand::Custom(app, id) => {
                launch_desktop_action(app, &id, self.socket.as_os_str())
            }
            DockCommand::CustomExternal(path, id) => launch_external_desktop_action(&path, &id),
        }
        self.redraw = true;
    }

    fn dock_app(&mut self, app: App) {
        if let Some(task) = self
            .external_tasks
            .iter()
            .rev()
            .filter(|task| task.app == Some(app))
            .max_by_key(|task| (task.active, !task.minimized))
        {
            self.apply(Action::ToggleWindow(task.window));
            return;
        }
        let target = self
            .windows
            .iter()
            .rev()
            .find(|w| !w.peer.picker && w.peer.frame.is_some() && w.peer.app == Some(app));
        match target.map(|window| window.id) {
            Some(id) => self.apply(Action::ToggleWindow(TaskId::Native(id))),
            None => self.apply(Action::App(app)),
        }
    }

    fn show_desktop(&mut self) {
        if let Some(saved) = self.show_desktop_windows.take() {
            let mut native_focus = None;
            let mut external_focus = None;
            for task in saved {
                match task {
                    TaskId::Native(id) => {
                        if let Some(window) = self.window_mut(id) {
                            window.set_minimized(false);
                            native_focus = Some(id);
                        }
                    }
                    TaskId::X11(id) => {
                        if self
                            .external_tasks
                            .iter()
                            .any(|task| task.window == TaskId::X11(id))
                        {
                            self.external_commands.push(ExternalCommand::Focus(id));
                            external_focus = Some(id);
                        }
                    }
                }
            }
            if external_focus.is_some() {
                self.set_native_focus(None);
            } else if let Some(id) = native_focus {
                self.focus(Some(id));
            }
            self.redraw = true;
            return;
        }

        let windows: Vec<_> = self
            .windows
            .iter()
            .filter(|window| window.visible() && !window.peer.picker)
            .map(|window| TaskId::Native(window.id))
            .chain(
                self.external_tasks
                    .iter()
                    .filter(|task| !task.minimized)
                    .map(|task| task.window),
            )
            .collect();
        if windows.is_empty() {
            return;
        }
        self.show_desktop_windows = Some(windows.clone());
        for task in windows {
            match task {
                TaskId::Native(id) => {
                    if let Some(window) = self.window_mut(id) {
                        window.end_transition();
                        window.set_minimized(true);
                    }
                }
                TaskId::X11(id) => self.external_commands.push(ExternalCommand::Minimize(id)),
            }
        }
        self.set_native_focus(None);
        self.redraw = true;
    }

    fn apply(&mut self, action: Action) {
        let native_entry = matches!(&action, Action::External(path)
            if self.shell.as_ref().is_some_and(|shell| shell.is_native_entry(path)));
        if (self.external_dock_blocked() || self.external_active())
            && match &action {
                Action::CalendarDate(..)
                | Action::DesktopUpdates
                | Action::SoundSettings
                | Action::NetworkSettings => true,
                Action::App(app) | Action::DockApp(app) | Action::OpenPath(app, _) => {
                    *app != App::Browser
                }
                Action::External(_) => native_entry,
                Action::Window(TaskId::Native(_)) | Action::ToggleWindow(TaskId::Native(_)) => true,
                _ => false,
            }
        {
            self.activate_desktop = true;
        }
        if let Some(shell) = &mut self.shell {
            shell.mark_starting(&action);
        }
        match action {
            Action::App(
                app @ (App::Settings
                | App::TaskManager
                | App::Software
                | App::Calendar
                | App::Calculator),
            ) => {
                if let Some(window) = self
                    .windows
                    .iter()
                    .rev()
                    .find(|window| window.peer.app == Some(app) && window.peer.frame.is_some())
                {
                    self.focus(Some(window.id));
                } else {
                    app.launch(self.socket.as_os_str(), None);
                }
            }
            Action::CalendarDate(date, event) => {
                if let Some(window) = self.windows.iter_mut().rev().find(|w| {
                    w.peer.app == Some(App::Calendar)
                        && w.peer.calendar_dates
                        && w.peer.frame.is_some()
                }) {
                    let id = window.id;
                    window.peer.send(Event::CalendarDate {
                        date: date.to_string(),
                        event,
                    });
                    self.focus(Some(id));
                } else {
                    let mut args = vec!["--date".to_string(), date.to_string()];
                    if let Some(id) = event {
                        args.push(id.to_string())
                    }
                    App::Calendar.launch_with(self.socket.as_os_str(), args);
                }
            }
            Action::NetworkSettings => {
                App::Settings.launch_with(self.socket.as_os_str(), ["--network"])
            }
            Action::SoundSettings => {
                App::Settings.launch_with(self.socket.as_os_str(), ["--sound"])
            }
            Action::DesktopUpdates => {
                App::Settings.launch_with(self.socket.as_os_str(), ["--updates"])
            }
            Action::App(app) => app.launch(self.socket.as_os_str(), None),
            Action::OpenPath(app, path) => app.launch(self.socket.as_os_str(), Some(&path)),
            Action::StartPage(_) | Action::AllApps | Action::PowerMenu => {}
            Action::External(path) => {
                if let Some(id) = self
                    .shell
                    .as_ref()
                    .and_then(|shell| shell.external_window(&path))
                {
                    // Start and desktop launches always show the application.
                    // Taskbar clicks already carry an explicit ToggleWindow.
                    self.apply(Action::Window(id));
                    return;
                }
                let socket = native_entry.then(|| self.socket.clone());
                std::thread::spawn(move || {
                    crate::shell::launch_entry(&path, socket.as_deref());
                });
            }
            Action::DockApp(app) => self.dock_app(app),
            Action::ShowDesktop => self.show_desktop(),
            // activate_desktop requests an X11 host raise. Direct sessions
            // never consume it, so it cannot tell us which app has focus.
            Action::ToggleWindow(TaskId::Native(id))
                if self.focused == Some(id)
                    && !self.external_active()
                    && !self.external_dock_blocked() =>
            {
                self.minimize(id)
            }
            Action::CloseWindow(id) => self.dock_command(DockCommand::CloseWindow(id)),
            Action::Window(TaskId::Native(id)) | Action::ToggleWindow(TaskId::Native(id)) => {
                self.focus(Some(id))
            }
            Action::ToggleWindow(TaskId::X11(id)) | Action::Window(TaskId::X11(id)) => {
                if let Some(task) = self
                    .external_tasks
                    .iter()
                    .find(|task| task.window == TaskId::X11(id))
                {
                    let command = if task.active && matches!(action, Action::ToggleWindow(_)) {
                        ExternalCommand::Minimize(id)
                    } else {
                        ExternalCommand::Focus(id)
                    };
                    self.external_commands.push(command);
                }
            }
            Action::CycleWindows { backwards } => {
                // A window can map in the same event batch as Alt+Tab,
                // before the next taskbar paint.
                self.sync_tasks();
                if let Some(shell) = &mut self.shell {
                    let active = self
                        .external_tasks
                        .iter()
                        .find(|task| task.active)
                        .map(|task| task.window)
                        .or_else(|| self.focused.map(TaskId::Native));
                    shell.cycle(active, backwards, self.output, &self.windows);
                }
            }
            Action::CloseFocused => {
                if let Some(id) = self.focused {
                    self.close(id);
                }
            }
            Action::Power(crate::shell::Power::Logout) => {
                if let Some(shell) = &mut self.shell {
                    shell.lock();
                }
            }
            Action::Power(action) => {
                if let Some(shell) = &mut self.shell {
                    shell.request_power(action);
                }
            }
            Action::Magnify => self.magnifier = !self.magnifier,
            Action::Type(key, shift) => self.key(
                key,
                Modifiers {
                    shift,
                    ..Default::default()
                },
            ),
            Action::Keyboard(_)
            | Action::ToggleApps
            | Action::Clock
            | Action::ToggleQuick
            | Action::Tray(_)
            | Action::Quick(_) => {}
        }
        self.redraw = true;
    }

    fn tile_shortcut(&mut self, id: WindowId, key: Key, modifiers: Modifiers) -> bool {
        if !modifiers.logo || modifiers.shift || modifiers.alt || self.grab.is_some() {
            return false;
        }
        let Some(window) = self
            .windows
            .iter()
            .find(|w| w.id == id && w.visible() && w.mode != Mode::Fullscreen)
        else {
            return false;
        };
        let Key::Named(arrow) = key else {
            return false;
        };
        let target = match (arrow, modifiers.ctrl) {
            (NamedKey::Left | NamedKey::Right, false) => Mode::Tiled {
                right: arrow == NamedKey::Right,
                row: Row::Full,
            },
            (NamedKey::Up, false) => Mode::Maximized,
            (NamedKey::Down, false) if window.mode == Mode::Floating => {
                self.minimize(id);
                return true;
            }
            (NamedKey::Down, false) => Mode::Floating,
            (NamedKey::Up | NamedKey::Down, true) => {
                let Mode::Tiled { right, .. } = window.mode else {
                    return false;
                };
                if !Mode::quarters_fit(self.usable()) {
                    return false;
                }
                Mode::Tiled {
                    right,
                    row: if arrow == NamedKey::Up {
                        Row::Top
                    } else {
                        Row::Bottom
                    },
                }
            }
            _ => return false,
        };
        if target != window.mode {
            self.toggle_mode(id, target);
        }
        true
    }

    pub fn finish_switch(&mut self, accept: bool) {
        if let Some(id) = self.shell.as_mut().and_then(Shell::take_selection) {
            if accept {
                self.apply(Action::Window(id));
            }
            self.redraw = true;
        }
    }

    pub fn toggle_start(&mut self) {
        if self.greeter.is_some()
            || self.grab.is_some()
            || self.switching()
            || !self.shell_visible()
        {
            return;
        }
        if let Some(shell) = &mut self.shell {
            shell.toggle_start();
            self.redraw = true;
        }
    }

    #[cfg(feature = "wayland-backend")]
    pub fn raw_key(&mut self, code: u8, pressed: bool) {
        if self.launches.is_some() && pressed {
            self.launch_input = Some(Instant::now());
        }
        // Text selection grabs the pointer, not the keyboard. Ctrl can go
        // down during the drag before C arrives after the mouse release.
        let blocks_keyboard = match self.grab {
            None => false,
            Some(Grab::Client(owner, _)) => self.focused != Some(owner),
            Some(_) => true,
        };
        if pressed
            && (blocks_keyboard
                || self.switching()
                || self.history_open()
                || self.shell.as_ref().is_some_and(|s| {
                    s.panel_needs_keys() || s.dock_menu_open() || s.desktop_files.editing_name()
                }))
        {
            return;
        }
        if let Some(window) = self.focused.and_then(|id| self.window_mut(id)) {
            window.peer.raw_key(code, pressed);
        }
    }
    pub fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.key_with_code(key, modifiers, None);
    }

    pub fn key_with_code(&mut self, key: Key, modifiers: Modifiers, _code: Option<u8>) {
        if key == Key::Named(NamedKey::Escape) && self.dismiss_tray_panel(false) {
            return;
        }
        if self.launches.is_some() {
            self.launch_input = Some(Instant::now());
        }
        self.modifiers = modifiers;
        if modifiers.logo && modifiers.shift && matches!(key, Key::Text('6' | '^')) {
            self.share.stop(self.output);
            self.redraw = true;
            return;
        }
        if modifiers.logo && !modifiers.ctrl && !modifiers.alt && key == Key::Named(NamedKey::Tab) {
            return;
        }
        if modifiers.logo
            && !modifiers.ctrl
            && !modifiers.alt
            && !modifiers.shift
            && matches!(key, Key::Text('v' | 'V'))
            && self.greeter.is_none()
        {
            self.toggle_clipboard();
            return;
        }
        if self.history_open() {
            self.clipboard_pick = self.shell.as_mut().unwrap().history.key(self.output, key);
            self.redraw = true;
            return;
        }

        if matches!(self.grab, Some(Grab::Move(..))) {
            if key == Key::Named(NamedKey::Escape) {
                self.cancel_move();
            }
            return;
        }
        if let Some(greeter) = &mut self.greeter {
            greeter.key(key, modifiers);
            self.redraw = true;
            return;
        }
        if key == Key::Named(NamedKey::Escape)
            && modifiers.ctrl
            && modifiers.shift
            && !modifiers.alt
            && !modifiers.logo
            && self.shell.is_some()
        {
            if let Some(shell) = &mut self.shell {
                shell.close_app_panels();
            }
            self.apply(Action::App(App::TaskManager));
            self.redraw = true;
            return;
        }
        if let Some(shell) = self.shell.as_mut().filter(|shell| shell.dock_menu_open()) {
            if let Some(command) = shell.dock_menu_key(self.output, key) {
                self.dock_command(command);
            }
            self.redraw = true;
            return;
        }
        if let Some(Grab::Files(id, ..)) = self.grab {
            if key == Key::Named(NamedKey::Escape) {
                self.grab = None;
                self.release_drag_source(id);
            }
            return;
        }
        if matches!(self.grab, Some(Grab::DesktopEntry(..))) {
            if key == Key::Named(NamedKey::Escape) {
                self.grab = None;
                if let Some(shell) = &mut self.shell {
                    self.redraw |= shell.desktop_files.end_drag();
                }
            }
            return;
        }
        if let Some(shell) = self
            .shell
            .as_mut()
            .filter(|shell| shell.desktop_files.editing_name())
        {
            if shell.field_clipboard(key, modifiers, &mut self.clipboard_requests) {
                self.redraw = true;
                return;
            }
            shell.desktop_files.name_key(key, modifiers, &self.socket);
            self.redraw = true;
            return;
        }
        if matches!(self.grab, Some(Grab::DesktopSelection(_))) {
            if key == Key::Named(NamedKey::Escape) {
                self.grab = None;
                if let Some(shell) = &mut self.shell {
                    shell.desktop_files.clear_selection_box();
                    shell.desktop_files.select(None);
                }
                self.redraw = true;
            }
            return;
        }
        if self.switching() {
            match key {
                Key::Named(NamedKey::Enter) => self.finish_switch(true),
                Key::Named(NamedKey::Tab | NamedKey::Right | NamedKey::Left) => {
                    self.apply(Action::CycleWindows {
                        backwards: modifiers.shift || key == Key::Named(NamedKey::Left),
                    });
                }
                _ => self.finish_switch(false),
            }
            return;
        }
        if self.shell.is_some()
            && self.grab.is_none()
            && modifiers.logo
            && modifiers.shift
            && !modifiers.ctrl
            && !modifiers.alt
        {
            match key {
                Key::Text('3' | '#') => {
                    self.screenshot(false);
                    return;
                }
                Key::Text('5' | '%') => {
                    self.toggle_recording();
                    return;
                }
                Key::Text('4' | '$') => {
                    self.screenshot(true);
                    return;
                }
                _ => {}
            }
        }
        let visible = self.shell_visible();
        if visible
            && self
                .shell
                .as_ref()
                .is_some_and(|shell| shell.desktop_files.has_menu())
        {
            let action = self
                .shell
                .as_mut()
                .and_then(|shell| shell.desktop_files.menu_key(key));
            if let Some((command, path)) = action {
                self.desktop_command(command, path);
            }
            self.redraw = true;
            return;
        }
        if visible
            && self.shell.as_mut().is_some_and(|shell| {
                shell.field_clipboard(key, modifiers, &mut self.clipboard_requests)
            })
        {
            self.redraw = true;
            return;
        }
        if let Some(action) = self
            .shell
            .as_mut()
            .and_then(|shell| shell.key(key, modifiers, visible))
        {
            if let Some(action) = action {
                self.apply(action);
            }
            self.redraw = true;
            return;
        }
        if let Some(id) = self.focused {
            if self.tile_shortcut(id, key, modifiers) {
                return;
            }
            // A Wayland client handles F11 itself and requests fullscreen
            // through xdg-shell, including when a video player owns the key.
            #[cfg(feature = "wayland-backend")]
            if _code.is_some_and(|code| {
                self.window_mut(id)
                    .is_some_and(|w| w.peer.raw_key(code, true))
            }) {
                return;
            }
            if key == Key::Named(NamedKey::F11)
                && !modifiers.ctrl
                && !modifiers.alt
                && !modifiers.logo
            {
                self.toggle_mode(id, Mode::Fullscreen);
            } else if let Some(window) = self.window_mut(id) {
                if key != Key::Named(NamedKey::F2) || window.peer.context_input {
                    window.peer.send(Event::Key { key, modifiers });
                }
            }
        } else if visible {
            if let Some(command) = senin_files::shortcut(key, modifiers) {
                let path = self
                    .shell
                    .as_ref()
                    .and_then(|shell| shell.desktop_files.selected())
                    .map(|path| path.to_path_buf());
                self.desktop_command(command, path.filter(|_| command != FileCommand::Paste));
            } else if !modifiers.ctrl && !modifiers.alt && !modifiers.logo {
                let Some(shell) = &mut self.shell else {
                    return;
                };
                if key == Key::Named(NamedKey::Enter) {
                    if let Some(path) = shell.desktop_files.selected() {
                        App::Files.launch(self.socket.as_os_str(), Some(path));
                    }
                } else if key == Key::Named(NamedKey::Escape) {
                    shell.desktop_files.select(None);
                    self.redraw = true;
                }
            }
        }
    }

    fn auxiliary_target(&self) -> Option<&Window> {
        let point = self.pointer;
        if self.greeter.is_some()
            || self.grab.is_some()
            || self.switching()
            || self.history_open()
            || self.shell_visible()
                && self.shell.as_ref().is_some_and(|s| {
                    s.dock_menu_open()
                        || s.desktop_files.has_menu()
                        || s.pointer_over(self.output, point.to_f64())
                })
        {
            return None;
        }
        self.hit(point).filter(|w| w.content().contains(point))
    }

    pub fn navigation_button(&mut self, forward: bool, pressed: bool) {
        if !pressed {
            #[cfg(feature = "wayland-backend")]
            if let Some(press) = self.navigation[forward as usize].take() {
                press.release();
            }
            return;
        }
        #[cfg(feature = "wayland-backend")]
        {
            if self.navigation[forward as usize].is_some() {
                return;
            }
            // Route the motion first so an out-of-window popup can receive
            // the click even when the pointer has been stationary.
            if self.popup_pointer(crate::wayland::PointerAction::Motion) {
                if let Some(window) = self.windows.iter().find(|w| Some(w.id) == self.focused) {
                    self.navigation[forward as usize] = window
                        .peer
                        .wayland_view()
                        .map(|view| view.navigation_press(forward));
                }
                return;
            }
        }
        let Some(window) = self.auxiliary_target() else {
            return;
        };
        #[cfg(feature = "wayland-backend")]
        if let Some(view) = window.peer.wayland_view() {
            let Point { x, y } = window.client_point(self.pointer);
            view.send(Event::Motion { x, y });
            self.navigation[forward as usize] = Some(view.navigation_press(forward));
            return;
        }
        // Native clients already understand Alt+Left/Right. Deliver directly
        // without changing keyboard focus or the physical modifier state.
        let id = window.id;
        if let Some(window) = self.window_mut(id) {
            window.peer.send(Event::Key {
                key: Key::Named(if forward {
                    NamedKey::Right
                } else {
                    NamedKey::Left
                }),
                modifiers: Modifiers {
                    alt: true,
                    ..Default::default()
                },
            });
        }
    }

    pub fn middle_click(&mut self) {
        if self.dismiss_tray_panel(true) {
            return;
        }
        if self.launches.is_some() {
            self.launch_input = Some(Instant::now());
        }
        #[cfg(feature = "wayland-backend")]
        if self.popup_pointer(crate::wayland::PointerAction::Middle) {
            return;
        }
        let point = self.pointer;
        let Some(window) = self.auxiliary_target().filter(|w| w.peer.middle_click) else {
            return;
        };
        let local = window.client_point(point);
        let id = window.id;
        if let Some(window) = self.window_mut(id) {
            window.peer.send(Event::MiddleClick {
                x: local.x,
                y: local.y,
            });
        }
    }

    #[cfg(feature = "wayland-backend")]
    fn popup_pointer(&mut self, action: crate::wayland::PointerAction) -> bool {
        if self.grab.is_some() || self.greeter.is_some() || self.switching() || self.history_open()
        {
            return false;
        }
        let Some(view) = self
            .windows
            .iter()
            .find(|w| Some(w.id) == self.focused && w.visible())
            .and_then(|w| w.peer.wayland_view())
        else {
            return false;
        };
        let handled = view.popup_pointer(self.pointer, action);
        self.redraw |= handled;
        handled
    }

    pub fn context_menu(&mut self) {
        if self.dismiss_tray_panel(true) {
            return;
        }
        #[cfg(feature = "wayland-backend")]
        if self.popup_pointer(crate::wayland::PointerAction::Context) {
            return;
        }
        if self.switching() {
            self.finish_switch(false);
            return;
        }
        if self.history_open() {
            self.toggle_clipboard();
            return;
        }

        if self.greeter.is_some() {
            return;
        }
        if self.finish_desktop_name() {
            return;
        }
        if self.grab.is_some() {
            return;
        }
        let point = self.pointer;
        let visible = self.shell_visible();
        if let Some(shell) = &mut self.shell {
            if visible && shell.open_dock_menu(self.output, point) {
                self.redraw = true;
                return;
            }
            if shell.dock_menu_open() {
                shell.close_dock_menu();
                self.redraw = true;
            }
        }
        if visible
            && self
                .shell
                .as_ref()
                .is_some_and(|shell| shell.pointer_over(self.output, point.to_f64()))
        {
            return;
        }
        if let Some(id) = self.hit(point).map(|window| window.id) {
            if let Some(shell) = &mut self.shell {
                shell.desktop_files.close_menu();
            }
            // Openbox leaves right-click activation to us on the shared desktop.
            self.activate_desktop |= self.external_active();
            self.focus(Some(id));
            if let Some(window) = self
                .window_mut(id)
                .filter(|window| window.peer.context_input && window.content().contains(point))
            {
                let local = window.client_point(point);
                window.peer.send(Event::ContextMenu {
                    x: local.x,
                    y: local.y,
                });
            }
        } else if visible {
            self.focus(None);
            if let Some(shell) = &mut self.shell {
                shell.close_app_panels();
                if shell.desktop_files.visible() {
                    shell
                        .desktop_files
                        .open_menu(self.output, point, &self.socket);
                }
            }
        }
        self.redraw = true;
    }

    fn desktop_command(&mut self, command: FileCommand, target: Option<PathBuf>) {
        let external = self.external_active();
        let Some(shell) = &mut self.shell else {
            return;
        };
        let Some(directory) = shell
            .desktop_files
            .directory()
            .map(|directory| directory.to_path_buf())
        else {
            return;
        };
        let socket = self.socket.as_os_str();
        // These actions launch a native client or start editing on the desktop.
        self.activate_desktop |= external
            && matches!(
                command,
                FileCommand::Open
                    | FileCommand::Properties
                    | FileCommand::ChangeWallpaper
                    | FileCommand::DisplaySettings
                    | FileCommand::Terminal
                    | FileCommand::Rename
                    | FileCommand::NewFile
                    | FileCommand::NewFolder
            );
        match (command, target) {
            (FileCommand::ChangeWallpaper, _) => App::Settings.launch_with(socket, ["--wallpaper"]),
            (FileCommand::DisplaySettings, _) => App::Settings.launch_with(socket, ["--displays"]),
            (FileCommand::Wallpaper, Some(path)) => shell
                .desktop_files
                .perform(self.socket.clone(), Operation::Wallpaper(path)),
            (FileCommand::Open, Some(path)) => App::Files.launch(socket, Some(&path)),
            (FileCommand::Properties, path) => App::Files.launch_with(
                socket,
                [
                    OsString::from("--properties"),
                    path.unwrap_or(directory).into_os_string(),
                ],
            ),
            (FileCommand::Rename, Some(path)) => {
                shell.desktop_files.begin_rename(path);
            }
            (FileCommand::NewFile | FileCommand::NewFolder, _) => {
                shell
                    .desktop_files
                    .create(self.socket.clone(), command == FileCommand::NewFolder);
            }
            (FileCommand::Cut | FileCommand::Copy, _)
                if !shell.desktop_files.selection().is_empty() =>
            {
                let paths = shell.desktop_files.selection().to_vec();
                shell.desktop_files.perform(
                    self.socket.clone(),
                    Operation::Mark {
                        paths,
                        cut: command == FileCommand::Cut,
                    },
                );
            }
            (FileCommand::Paste, target) => shell.desktop_files.perform(
                self.socket.clone(),
                Operation::Paste(target.filter(|path| path.is_dir()).unwrap_or(directory)),
            ),
            (FileCommand::Trash, _) if !shell.desktop_files.selection().is_empty() => {
                let paths = shell.desktop_files.selection().to_vec();
                shell
                    .desktop_files
                    .perform(self.socket.clone(), Operation::Trash(paths));
            }
            (FileCommand::Refresh, _) => shell.desktop_files.refresh(),
            (FileCommand::Terminal, path) => App::Terminal.launch(
                socket,
                Some(
                    path.as_deref()
                        .filter(|path| path.is_dir())
                        .unwrap_or(&directory),
                ),
            ),
            _ => {}
        }
        self.redraw = true;
    }

    fn finish_desktop_name(&mut self) -> bool {
        let Some(shell) = self
            .shell
            .as_mut()
            .filter(|shell| shell.desktop_files.editing_name())
        else {
            return false;
        };
        shell.desktop_files.name_key(
            Key::Named(NamedKey::Enter),
            Modifiers::default(),
            &self.socket,
        );
        self.redraw = true;
        true
    }

    fn release_drag_source(&mut self, id: WindowId) {
        self.redraw = true;
        if let Some(window) = self.window_mut(id) {
            window.peer.send(Event::Button {
                x: -1,
                y: -1,
                pressed: false,
                modifiers: Modifiers::default(),
            });
        }
    }

    fn drop_paths_into_files(
        &mut self,
        point: Point,
        paths: Vec<Vec<u8>>,
        preview: Option<(Point, Image)>,
    ) -> bool {
        if let Some((id, local)) = self
            .hit(point)
            .filter(|window| {
                window.peer.app == Some(App::Files)
                    && window.peer.file_drop
                    && window.content().contains(point)
            })
            .map(|window| (window.id, point - window.content().loc))
        {
            self.focus(Some(id));
            if let Some(window) = self.window_mut(id) {
                window.peer.send(Event::FileDrop {
                    copy_only: false,
                    x: local.x,
                    y: local.y,
                    paths,
                });
            }
            return true;
        }
        if self.hit(point).is_none() {
            if self
                .external_frames
                .iter()
                .any(|(_, bounds, _)| bounds.contains(point))
            {
                self.external_commands
                    .push(ExternalCommand::DropFiles(point, paths));
                return true;
            }
            if let Some(shell) = &mut self.shell {
                let sources = paths
                    .into_iter()
                    .map(|path| PathBuf::from(std::ffi::OsString::from_vec(path)))
                    .collect::<Vec<_>>();
                if sources.iter().all(|path| path.is_absolute()) {
                    shell.desktop_files.receive_files(
                        self.socket.clone(),
                        sources,
                        self.output,
                        point,
                        preview,
                    );
                    self.redraw = true;
                    return true;
                }
            }
        }
        false
    }

    fn drop_into_files(&mut self, point: Point) -> bool {
        let Some((id, local)) = self
            .hit(point)
            .filter(|window| {
                window.peer.app == Some(App::Files)
                    && window.peer.file_drop
                    && window.content().contains(point)
            })
            .map(|window| (window.id, point - window.content().loc))
        else {
            return false;
        };
        let Some(shell) = &mut self.shell else {
            return false;
        };
        let paths: Vec<_> = shell
            .desktop_files
            .selection()
            .iter()
            .map(|path| path.as_os_str().as_bytes().to_vec())
            .collect();
        if paths.is_empty() {
            return false;
        }
        if paths.iter().map(|path| path.len() + 1).sum::<usize>() + 7
            > senin_display::MAX_DROP_BYTES
        {
            shell
                .desktop_files
                .notify("Too many items to move at once".into());
            self.redraw = true;
            return true;
        }
        shell.desktop_files.sent_to_files();
        self.redraw = true;
        self.focus(Some(id));
        if let Some(window) = self.window_mut(id) {
            window.peer.send(Event::FileDrop {
                copy_only: false,
                x: local.x,
                y: local.y,
                paths,
            });
        }
        true
    }

    fn drop_desktop_to_external(&mut self, point: Point) -> bool {
        if self.hit(point).is_some()
            || !self
                .external_frames
                .iter()
                .any(|(_, bounds, _)| bounds.contains(point))
        {
            return false;
        }
        let Some(shell) = &mut self.shell else {
            return false;
        };
        let paths: Vec<_> = shell
            .desktop_files
            .selection()
            .iter()
            .map(|path| path.as_os_str().as_bytes().to_vec())
            .collect();
        if paths.is_empty() {
            return false;
        }
        if paths.iter().map(|path| path.len() + 1).sum::<usize>() + 7
            > senin_display::MAX_DROP_BYTES
        {
            shell
                .desktop_files
                .notify("Too many items to drag at once".into());
            self.redraw = true;
            return true;
        }
        self.external_commands
            .push(ExternalCommand::DropFiles(point, paths));
        true
    }

    #[cfg(any(feature = "drm-backend", all(test, feature = "wayland-backend")))]
    pub fn pause_seat(&mut self) {
        // A pointer leaving a nested window does not imply a seat change.
        // Only discard held input when the physical devices are going away.
        for forward in [false, true] {
            self.navigation_button(forward, false);
        }
        self.modifiers = Default::default();
        self.leave();
    }

    pub fn leave(&mut self) {
        self.finish_switch(false);
        self.cancel_move();
        if let Some(greeter) = &mut self.greeter {
            greeter.leave();
        }
        if let Some(Grab::Client(id, _) | Grab::Files(id, ..)) = self.grab.take() {
            self.release_drag_source(id);
        }
        if let Some(window) = self.hover.take().and_then(|id| self.window_mut(id)) {
            window.peer.send(Event::Motion { x: -1, y: -1 });
        }
        if let Some(shell) = &mut self.shell {
            shell.desktop_files.clear_selection_box();
            shell.desktop_files.end_drag();
            shell.reset_pointer();
        }
        self.pointer = (-1, -1).into();
        self.redraw = true;
    }

    fn drag_resize(&mut self, id: WindowId, start: Rectangle, edges: Edges, delta: Point) {
        let usable = self.usable();
        if let Some(window) = self.window_mut(id) {
            window.interrupt();
            let old = window.bounds;

            #[cfg(feature = "wayland-backend")]
            let target = if let Some(view) = window.peer.wayland_view() {
                let (min, max) = window.outer_limits(view);
                edges.resize_with_limits(start, delta, usable, min, max)
            } else {
                edges.resize(start, delta, usable)
            };
            #[cfg(not(feature = "wayland-backend"))]
            let target = edges.resize(start, delta, usable);
            window.resize_floating(target);
            self.redraw |= old != window.bounds;
        }
    }

    #[cfg(feature = "wayland-backend")]
    pub(crate) fn allows_pointer_capture(&self) -> bool {
        self.greeter.is_none()
            && !self.switching()
            && !self.history_open()
            && !self.external_active()
            && !self.dragging_files()
            && !self.shell.as_ref().is_some_and(Shell::panel_needs_keys)
    }

    #[cfg(feature = "wayland-backend")]
    pub(crate) fn relative_motion(
        &self,
        delta: (f64, f64),
        raw: (f64, f64),
        utime: u64,
        next: Point,
    ) -> bool {
        if !self.allows_pointer_capture() {
            return false;
        }
        let Some(w) = self
            .windows
            .iter()
            .find(|w| Some(w.id) == self.focused && w.visible())
        else {
            return false;
        };
        let Some(view) = w.peer.wayland_view() else {
            return false;
        };
        // A locked pointer belongs to the focused surface even if its geometry
        // changes under the stationary cursor. Never retarget raw deltas by hit test.
        if view.pointer_locked() {
            view.queue_relative(delta, raw, utime);
            return true;
        }
        if !w.content().contains(self.pointer)
            || self.hit(self.pointer).is_none_or(|hit| hit.id != w.id)
        {
            return false;
        }
        view.relative_motion(
            delta,
            raw,
            utime,
            w.client_point(next),
            w.content().contains(next),
        )
    }

    pub fn motion(&mut self, point: Point) {
        if point == self.pointer {
            return;
        }
        self.redraw |= self.magnifier;
        let old = self.pointer;
        self.pointer = point;
        #[cfg(feature = "wayland-backend")]
        if self.popup_pointer(crate::wayland::PointerAction::Motion) {
            return;
        }
        if let Some(shell) = self.shell.as_mut().filter(|s| s.selection().is_some()) {
            self.redraw |= shell.highlight_preview(self.output, point.to_f64());
            if let Some(Action::Window(id)) = shell.hud_hit(self.output, point.to_f64()) {
                if shell.selection() != Some(id) {
                    shell.show_switcher(id, self.output, &self.windows);
                    self.redraw = true;
                }
            }
            return;
        }
        if self.history_open() {
            self.redraw |= self
                .shell
                .as_mut()
                .unwrap()
                .history
                .motion(self.output, point);
            return;
        }
        if let Some(greeter) = &mut self.greeter {
            self.redraw |= greeter.hover_changed(&self.font, self.output, old, point);
            return;
        }
        if self
            .shell
            .as_mut()
            .is_some_and(|shell| shell.desktop_files.drag_name(self.output, point))
        {
            self.redraw = true;
            return;
        }
        let output = self.output;
        if let Some(shell) = self.shell.as_mut().filter(|shell| shell.dock_menu_open()) {
            self.redraw |= shell.dock_menu_motion(output, point);
            return;
        }
        if let Some(shell) = self
            .shell
            .as_mut()
            .filter(|shell| shell.desktop_files.has_menu())
        {
            self.redraw |= shell.desktop_files.menu_motion(output, point);
            return;
        }
        match self.grab {
            Some(Grab::Move(id, drag)) => {
                self.move_window(id, drag, point);
                return;
            }
            Some(Grab::Resize(id, anchor, start, edges)) => {
                self.drag_resize(id, start, edges, point - anchor);
                return;
            }
            Some(Grab::Client(id, _)) => {
                let modifiers = self.modifiers;
                if let Some(window) = self.window_mut(id) {
                    window.point_event(point, None, modifiers);
                }
                return;
            }
            Some(Grab::Files(..)) => {
                self.redraw = true;
                return;
            }
            Some(Grab::DesktopSelection(start)) => {
                if let Some(shell) = &mut self.shell {
                    shell.desktop_files.drag_selection(output, start, point);
                    self.redraw = true;
                }
                return;
            }
            Some(Grab::DesktopEntry(_, start)) => {
                if let Some(shell) = &mut self.shell {
                    let delta = point - start;
                    if shell.desktop_files.dragging()
                        || (delta.x.abs().max(delta.y.abs()) >= 8
                            && shell.begin_desktop_drag(output))
                    {
                        self.redraw = true;
                    }
                }
                return;
            }
            _ => {}
        }
        let covered = self.shell_visible()
            && self.shell.as_mut().is_some_and(|shell| {
                self.redraw |= shell.motion(output, point.to_f64());
                shell.pointer_over(output, point.to_f64())
            });
        let hit = (!covered).then(|| self.hit(point)).flatten();
        let content = hit
            .filter(|window| window.content().contains(point))
            .map(|window| window.id);
        self.redraw |= hit.is_some_and(|window| !window.content().contains(point))
            || self
                .hit(old)
                .is_some_and(|window| !window.content().contains(old));
        if self.hover != content {
            if let Some(window) = self.hover.and_then(|id| self.window_mut(id)) {
                window.peer.send(Event::Motion { x: -1, y: -1 });
            }
            self.hover = content;
        }
        let modifiers = self.modifiers;
        if let Some(window) = content.and_then(|id| self.window_mut(id)) {
            window.point_event(point, None, modifiers);
        }
    }

    fn retire_panel(&mut self, index: usize) {
        let animate = !self.reduced_motion();
        let w = &mut self.windows[index];
        // Retain the frame before removing the input target. Waiting for the
        // next socket poll can expose the whole desktop for a single frame.
        if animate && w.visible() {
            self.lifecycle = lifecycle::Transition::close(w, self.lifecycle.as_ref());
        }
        w.peer.dismiss_panel();
        w.set_minimized(true);
        self.redraw = true;
    }

    fn dismiss_tray_panel(&mut self, outside: bool) -> bool {
        let Some(index) = self
            .windows
            .iter()
            .rposition(|w| w.peer.tray_anchor.is_some() && !w.minimized)
        else {
            return false;
        };
        if outside && self.windows[index].bounds.contains(self.pointer) {
            return false;
        }
        self.retire_panel(index);
        true
    }

    pub fn button(&mut self, pressed: bool) {
        if pressed && self.dismiss_tray_panel(true) {
            return;
        }
        if self.launches.is_some() && pressed {
            self.launch_input = Some(Instant::now());
        }
        #[cfg(feature = "wayland-backend")]
        if self.popup_pointer(crate::wayland::PointerAction::Button(pressed)) {
            return;
        }
        if self.history_open() {
            let history = &mut self.shell.as_mut().unwrap().history;
            if pressed {
                history.press(self.output, self.pointer);
            } else {
                self.clipboard_pick = history.click(self.output, self.pointer);
            }
            self.redraw = true;
            return;
        }

        if pressed && self.lifecycle.take().is_some() {
            self.redraw = true;
        }
        if let Some(shell) = self.shell.as_mut().filter(|s| s.selection().is_some()) {
            if let Some(action) = shell.switcher_click(self.output, self.pointer.to_f64(), pressed)
            {
                self.apply(action);
            }
            self.redraw = true;
            return;
        }
        if let Some(greeter) = &mut self.greeter {
            greeter.button(&self.font, self.output, self.pointer, pressed);
            self.redraw = true;
            return;
        }
        if let Some(shell) = &mut self.shell {
            if if pressed {
                shell.desktop_files.name_press(self.output, self.pointer)
            } else {
                shell.desktop_files.release_name()
            } {
                self.redraw = true;
                return;
            }
        }
        if pressed && self.finish_desktop_name() {
            return;
        }
        let point = self.pointer;
        if let Some(shell) = self.shell.as_mut().filter(|shell| shell.dock_menu_open()) {
            if pressed {
                if let Some(command) = shell.dock_menu_click(self.output, point) {
                    self.dock_command(command);
                }
                self.redraw = true;
            }
            return;
        }
        if let Some(shell) = self
            .shell
            .as_mut()
            .filter(|shell| shell.desktop_files.has_menu())
        {
            if pressed {
                if let Some((command, path)) = shell.desktop_files.menu_click(self.output, point) {
                    self.desktop_command(command, path);
                }
                self.redraw = true;
            }
            return;
        }
        if !pressed {
            #[cfg(feature = "wayland-backend")]
            if let Some((view, local)) = self.file_drag_target() {
                let paths = match self.grab.take() {
                    Some(Grab::Files(id, paths, _)) => {
                        self.release_drag_source(id);
                        paths
                    }
                    Some(Grab::DesktopEntry(..)) => {
                        let items = &mut self.shell.as_mut().unwrap().desktop_files;
                        items.end_drag();
                        items
                            .selection()
                            .iter()
                            .map(|p| p.as_os_str().as_bytes().to_vec())
                            .collect()
                    }
                    other => {
                        self.grab = other;
                        return;
                    }
                };
                self.wayland_drop = Some((view, local, paths));
                self.redraw = true;
                return;
            }
            match self.grab.take() {
                Some(Grab::Files(id, paths, preview)) => {
                    self.drop_paths_into_files(point, paths, preview);
                    self.release_drag_source(id);
                    return;
                }
                Some(Grab::Client(id, _)) => {
                    #[cfg(feature = "wayland-backend")]
                    {
                        self.released_over_files = self.files_target();
                    }
                    let modifiers = self.modifiers;
                    if let Some(window) = self.window_mut(id) {
                        window.point_event(point, Some(false), modifiers);
                    }
                    return;
                }
                Some(Grab::Control(id, control)) => {
                    if self.hit(point).is_some_and(|window| {
                        window.id == id
                            && matches!(window.hit(point), Hit::Chrome(hit) if hit == control)
                    }) {
                        self.window_action(id, control);
                    }
                    return;
                }
                Some(Grab::Move(id, drag)) => {
                    self.finish_move(id, drag, false);
                    return;
                }
                Some(Grab::Resize(..)) => return,
                Some(Grab::DesktopSelection(_)) => {
                    if let Some(shell) = &mut self.shell {
                        shell.desktop_files.clear_selection_box();
                        self.redraw = true;
                    }
                    return;
                }
                Some(Grab::DesktopEntry(path, start)) => {
                    let delta = point - start;
                    let lifted = self
                        .shell
                        .as_mut()
                        .is_some_and(|shell| shell.desktop_files.end_drag());
                    self.redraw |= lifted;
                    let moved = lifted || delta.x.abs().max(delta.y.abs()) >= 8;
                    if moved && self.drop_into_files(point) {
                        return;
                    }
                    if moved && self.drop_desktop_to_external(point) {
                        return;
                    }
                    if self.hit(point).is_none() {
                        if let Some(shell) = &mut self.shell {
                            let target = shell
                                .desktop_files
                                .path_at(self.output, point)
                                .map(|path| path.to_path_buf());
                            if moved {
                                let selection = shell.desktop_files.selection();
                                if let Some(directory) = target
                                    .filter(|target| !selection.contains(target) && target.is_dir())
                                {
                                    let sources = selection.to_vec();
                                    shell.desktop_files.perform(
                                        self.socket.clone(),
                                        Operation::Transfer {
                                            sources,
                                            directory,
                                            cut: true,
                                        },
                                    );
                                } else {
                                    shell.desktop_files.reposition(self.output, &path, point);
                                    self.redraw = true;
                                }
                            } else if target.as_deref() == Some(path.as_path()) {
                                shell.desktop_files.select(Some(path.clone()));
                                if let Some(path) = shell.desktop_files.double_click(path) {
                                    App::Files.launch(self.socket.as_os_str(), Some(&path));
                                }
                            }
                        }
                    }
                    return;
                }
                None => {}
            }
        }
        if self.shell_visible() {
            if let Some(shell) = &mut self.shell {
                let (consumed, action) = shell.click(self.output, point.to_f64(), pressed, true);
                self.redraw = true;
                if let Some(action) = action {
                    self.apply(action);
                }
                if consumed {
                    return;
                }
            }
        }
        if !pressed {
            return;
        }
        // Openbox leaves client clicks on the shared surface to us. Activate
        // only after shell controls have had a chance to consume the click.
        self.activate_desktop |= self.external_active();
        let Some(window) = self.hit(point) else {
            self.focus(None);
            if let Some(shell) = &mut self.shell {
                let path = shell
                    .desktop_files
                    .path_at(self.output, point)
                    .map(|path| path.to_path_buf());
                if let Some(path) = path {
                    if !shell.desktop_files.selection().contains(&path) {
                        shell.desktop_files.select(Some(path.clone()));
                    }
                    self.grab = Some(Grab::DesktopEntry(path, point));
                } else if shell.desktop_files.visible() {
                    shell.desktop_files.select(None);
                    self.grab = Some(Grab::DesktopSelection(point));
                }
                self.redraw = true;
            }
            return;
        };
        let (id, bounds, hit) = (window.id, window.bounds, window.hit(point));
        self.focus(Some(id));
        match hit {
            Hit::Resize(edges) => self.grab = Some(Grab::Resize(id, point, bounds, edges)),
            Hit::Chrome(control) => self.grab = Some(Grab::Control(id, control)),
            Hit::Title => {
                let double =
                    self.last_title_click
                        .take()
                        .is_some_and(|(previous, location, time)| {
                            previous == id
                                && time.elapsed() < Duration::from_millis(380)
                                && (point.x - location.x).abs() <= 5
                                && (point.y - location.y).abs() <= 5
                        });
                if double {
                    self.toggle_mode(id, Mode::Maximized);
                } else {
                    self.last_title_click = Some((id, point, Instant::now()));
                    self.begin_move(id, point);
                }
            }
            Hit::Contents => {
                let modifiers = self.modifiers;
                if let Some(window) = self.window_mut(id) {
                    window.point_event(point, Some(true), modifiers);
                }
                self.grab = Some(Grab::Client(id, point));
            }
        }
    }

    pub fn scroll(&mut self, lines: i32) {
        // Senin uses positive lines for up. Wayland uses positive values for down.
        self.scroll_input(
            lines,
            Scroll::Wheel {
                horizontal: 0,
                vertical: lines.saturating_mul(-120),
            },
        );
    }

    pub fn scroll_input(&mut self, lines: i32, scroll: Scroll) {
        if self.switching() || self.greeter.is_some() {
            return;
        }
        let empty = match scroll {
            Scroll::Wheel {
                horizontal,
                vertical,
            } => horizontal == 0 && vertical == 0,
            #[cfg(any(feature = "drm-backend", all(test, feature = "wayland-backend")))]
            Scroll::Finger {
                horizontal,
                vertical,
            }
            | Scroll::Continuous {
                horizontal,
                vertical,
            } => horizontal.is_none() && vertical.is_none(),
        };
        if empty {
            return;
        }
        #[cfg(feature = "wayland-backend")]
        if self.popup_pointer(crate::wayland::PointerAction::Scroll(scroll)) {
            return;
        }
        // Native clients and shell controls only accept whole steps.
        let point = self.pointer;
        if self.history_open() {
            if lines != 0 {
                self.shell
                    .as_mut()
                    .unwrap()
                    .history
                    .scroll(self.output, lines);
                self.redraw = true;
            }
            return;
        }
        if let Some(shell) = self.shell.as_mut().filter(|shell| shell.dock_menu_open()) {
            if lines != 0 {
                self.redraw |= shell.dock_menu_scroll(self.output, point, lines);
            }
            return;
        }
        if self.shell_visible() {
            if let Some(shell) = self.shell.as_mut() {
                if lines != 0 && shell.scroll(self.output, point.to_f64(), f64::from(-lines)) {
                    self.redraw = true;
                    return;
                }
                if shell.pointer_over(self.output, point.to_f64()) {
                    return;
                }
            }
        }
        // Recheck the window under a stationary mouse after mapping or raising.
        let target = match self.grab {
            Some(Grab::Client(id, _)) => Some(id),
            None => self
                .hit(point)
                .filter(|w| w.content().contains(point))
                .map(|w| w.id),
            _ => return,
        };
        if let Some(window) = target.and_then(|id| self.window_mut(id)) {
            #[cfg(feature = "wayland-backend")]
            if let Some(view) = window.peer.wayland_view() {
                view.scroll(window.client_point(point), scroll);
                return;
            }
            if lines != 0 {
                window.peer.send(Event::Scroll { lines });
            }
        } else if lines != 0 && self.hit(point).is_none() {
            self.redraw |= self
                .shell
                .as_mut()
                .is_some_and(|shell| shell.desktop_files.scroll(self.output, point, lines));
        }
    }

    pub fn login_background(&self) -> Option<Canvas> {
        Some(
            self.greeter
                .as_ref()?
                .handoff(self.wallpaper()?, &self.font, self.output),
        )
    }

    pub(crate) fn refresh_login_appearance(&mut self) {
        let Some(greeter) = self.greeter.as_mut() else {
            return;
        };
        let Some(uid) = greeter.login_uid() else {
            return;
        };
        if self.login_uid == Some(uid) || std::env::var_os("SENIN_SAFE_MODE").is_some() {
            return;
        }
        self.login_uid = Some(uid);
        self.wallpaper = None;
        self.lock_wallpaper = None;
        if let Some(snapshot) = senin_files::wallpaper::login::load(uid) {
            let mut image = crate::shell::wallpaper_pixels(snapshot.size, &snapshot.rgb);
            image.depth = Some(snapshot.photo);
            greeter.depth = image.depth.clone();
            greeter.clock_options = snapshot.options;
            self.lock_wallpaper = Some(image);
        } else if let Some(shell) = self.shell.as_ref() {
            greeter.set_login_background(shell.login_wallpaper());
        }
    }

    pub fn render(&mut self, scene: &mut Canvas, omit: Option<WindowId>) {
        if let Some(start) = self.fullscreen_cover(omit) {
            self.render_layers(scene, omit, Some(start));
            return;
        }
        self.refresh_login_appearance();
        let depth = self
            .greeter
            .as_ref()
            .and_then(|g| g.depth_clock(self.output));
        let time = depth.as_ref().map(|(_, clock)| *clock);
        if self.depth_time != time {
            self.wallpaper = None;
            self.depth_time = time;
        }
        if let Some(image) = self.wallpaper() {
            if self.wallpaper.is_none() {
                scene.wallpaper(image);
                if let Some((photo, clock)) = depth {
                    login::depth::draw_lock(
                        &photo,
                        scene,
                        clock,
                        self.greeter.as_ref().unwrap().clock_options,
                    );
                } else if self.greeter.is_some() {
                    login::dim(scene, self.output);
                }
                self.wallpaper = Some(scene.pixels.clone());
            } else if let Some(pixels) = &self.wallpaper {
                scene.pixels.copy_from_slice(pixels);
            }
        } else {
            scene.pixels.fill(0x171c25);
        }
        if let Some(greeter) = &self.greeter {
            greeter.draw(scene, &self.font, self.output, self.pointer);
            self.redraw = false;
            return;
        }
        self.render_layers(scene, omit, None);
    }

    pub fn render_region(&mut self, scene: &mut Canvas, area: Rectangle) {
        if self.greeter.is_some() || (self.shell.is_some() && self.wallpaper.is_none()) {
            self.render(scene, None);
            return;
        }
        scene.clip_region = Some(area);
        if let Some(wallpaper) = &self.wallpaper {
            for y in area.loc.y..area.loc.y + area.size.h {
                let start = (y * scene.size.w + area.loc.x) as usize;
                let row = start..start + area.size.w as usize;
                scene.pixels[row.clone()].copy_from_slice(&wallpaper[row]);
            }
        } else {
            scene.fill(area, 0x171c25);
        }
        self.render_layers(scene, None, self.fullscreen_cover(None));
        scene.clip_region = None;
    }

    pub fn glass(&self) -> Option<crate::render::Glass> {
        if self.greeter.is_some() || self.reveal.is_some() {
            return None;
        }
        self.shell.as_ref()?.glass_style()
    }

    #[cfg(feature = "drm-backend")]
    pub(crate) fn lock_prompt(&self, size: Size) -> Result<Self, crate::Error> {
        // Share only the immutable wallpaper, never a desktop frame or live shell.
        let mut prompt = Self::new(self.socket.clone(), None, size)?;
        prompt.lock_wallpaper = self.wallpaper().cloned();
        let mut greeter = login::unlock::session_prompt()?;
        if let Some(shell) = self.shell.as_ref() {
            greeter.clock_options = shell.clock_options;
        }
        greeter.depth = prompt
            .lock_wallpaper
            .as_ref()
            .and_then(|image| image.depth.clone());
        prompt.greeter = Some(greeter);
        Ok(prompt)
    }

    pub fn wallpaper(&self) -> Option<&Image> {
        self.lock_wallpaper
            .as_ref()
            .or_else(|| self.shell.as_ref().map(Shell::wallpaper))
    }

    // Cull before preparing desktop images, decorations and texture uploads.
    // Glass applies to native clients only. Wayland ARGB can reveal the layers
    // below it even when the client has requested fullscreen.
    pub(crate) fn fullscreen_cover(&self, omit: Option<WindowId>) -> Option<usize> {
        if self.greeter.is_some() {
            return None;
        }
        let full = Rectangle::from_size(self.output);
        self.windows.iter().rposition(|w| {
            w.mode == Mode::Fullscreen
                && Some(w.id) != omit
                && w.visible()
                && w.bounds == full
                && !w.transitioning()
                && !self.lifecycle.as_ref().is_some_and(|t| t.id == w.id)
                && (!w.peer.is_wayland() && self.glass().is_none()
                    || w.peer.is_wayland()
                        && w.peer.frame.as_ref().is_some_and(|f| !f.premultiplied)
                        && w.surface_bounds(full).intersection(full) == Some(full))
        })
    }

    pub(crate) fn render_windows(
        &mut self,
        scene: &mut impl Scene,
        omit: Option<WindowId>,
        glass: Option<crate::render::Glass>,
        start: usize,
    ) {
        for window in self.windows[start..]
            .iter()
            .filter(|window| window.visible() && Some(window.id) != omit)
        {
            // Wayland clients supply their own alpha. Never tint their opaque
            // pixels or capture a blurred backdrop for their surfaces.
            let glass = glass.filter(|_| !window.peer.is_wayland());
            if let Some(style) = glass {
                let area = self
                    .lifecycle
                    .as_ref()
                    .filter(|t| t.id == window.id)
                    .map_or(window.bounds, |t| t.glass_bounds(self.output.h));
                scene.begin_glass(area, style);
            }
            if let Some(t) = self.lifecycle.as_ref().filter(|t| t.id == window.id) {
                t.draw(
                    scene,
                    window.peer.frame.as_ref().unwrap(),
                    self.has_external_frames,
                    self.shell.as_ref().is_none_or(Shell::shadows),
                );
            } else {
                window.draw(
                    scene,
                    self.window_corners(window),
                    self.shell.as_ref().is_none_or(Shell::shadows),
                    self.shell.as_ref(),
                    self.focused == Some(window.id),
                    if omit.is_some() {
                        (-1, -1).into()
                    } else {
                        self.pointer
                    },
                    matches!(self.grab, Some(Grab::Resize(id, ..)) if id == window.id),
                );
            }
            if glass.is_some() {
                scene.end_glass();
            }
        }
        if let Some(t) = &self.lifecycle {
            if let Some(frame) = &t.last_frame {
                let glass = glass.filter(|_| t.native);
                if let Some(style) = glass {
                    scene.begin_glass(t.glass_bounds(self.output.h), style);
                }
                t.draw(
                    scene,
                    frame,
                    self.has_external_frames,
                    self.shell.as_ref().is_none_or(Shell::shadows),
                );
                if glass.is_some() {
                    scene.end_glass();
                }
            }
        }
    }

    pub fn render_layers(
        &mut self,
        scene: &mut impl Scene,
        omit: Option<WindowId>,
        cover: Option<usize>,
    ) {
        if let Some(greeter) = &self.greeter {
            login::dim(scene, self.output);
            greeter.draw(scene, &self.font, self.output, self.pointer);
            self.redraw = false;
            return;
        }
        self.sync_tasks();
        if let Some(shell) = self.shell.as_mut().filter(|_| cover.is_none()) {
            if let Some((clock, bounds, opacity)) = shell.desktop_clock(self.output) {
                scene.overlay(bounds, clock, opacity);
            }
            if let Some(items) = shell.desktop_items(self.output) {
                scene.overlay(items.bounds, items.image, items.opacity);
            }
            if let Some(panel) = shell.expanded_label(self.output) {
                scene.overlay(panel.bounds, panel.image, panel.opacity);
            }
            if let Some(panel) = shell.desktop_files.landing() {
                scene.overlay(panel.bounds, panel.image, panel.opacity);
            }
            if let Some(bounds) = shell.desktop_files.selection_box() {
                let Point { x, y } = bounds.loc;
                let Size { w, h } = bounds.size;
                scene.fill_translucent(bounds, 0x579eff, 50);
                for (left, top, width, height) in [
                    (x, y, w, 1),
                    (x, y + h - 1, w, 1),
                    (x, y, 1, h),
                    (x + w - 1, y, 1, h),
                ] {
                    scene.fill(
                        Rectangle::new((left, top).into(), (width, height).into()),
                        0x8ec5ff,
                    );
                }
            }
        }
        let glass = self.glass();
        self.render_windows(scene, omit, glass, cover.unwrap_or(0));
        if let Some(bounds) = self.snap_bounds().filter(|_| omit.is_none()) {
            Self::paint_snap(scene, bounds);
        }
        let shadows = self.shell.as_ref().is_some_and(Shell::shadows);
        let mut shadow = self.panel_shadow.take();
        // The X11 host owns the shell overlays while external frames exist.
        // Drawing a second copy here would expose it as the overlay moves.
        if !self.has_external_frames {
            let output_height = self.output.h;
            let (panels, _windows) = self.panel_layers(None);
            for panel in panels {
                if shadows && panel.bounds.size.h >= 300 && panel.bounds.size.w < 600 {
                    let area = crate::windows::panel_shadow_area(panel.bounds);
                    let image = shadow
                        .take()
                        .filter(|s| s.size == area.size)
                        .unwrap_or_else(|| crate::windows::panel_shadow(area.size));
                    scene.overlay(area, &image, panel.opacity);
                    shadow = Some(image);
                }
                if let Some(style) = glass {
                    // Keep the sampled area stable as edge panels slide across
                    // native windows, so the GPU can reuse an unchanged backdrop.
                    let mut area = panel.resting_bounds();
                    if panel.slide_y < 0 {
                        area.size.h += area.loc.y;
                        area.loc.y = 0;
                    } else if panel.slide_y > 0 {
                        area.size.h = output_height - area.loc.y;
                    }
                    scene.begin_glass(area, style);
                }
                scene.overlay(panel.bounds, panel.image, panel.opacity);
                if glass.is_some() {
                    scene.end_glass();
                }
                #[cfg(feature = "gbm-backend")]
                crate::shell::Preview::draw_windows(scene, &panel, _windows);
            }
        }
        self.panel_shadow = shadow;
        if let (Some(shell), Some(Grab::DesktopEntry(_, start))) = (&self.shell, &self.grab) {
            shell.draw_desktop_drag(scene, self.pointer - *start);
        }
        if matches!(self.grab, Some(Grab::Files(..))) && !self.drag_over_external() {
            if let Some(panel) = self.file_drag_panel() {
                scene.overlay(panel.bounds, panel.image, panel.opacity);
            }
        }
        if let (Some(reveal), Some(shell)) = (&mut self.reveal, &self.shell) {
            reveal.draw(
                scene,
                shell.wallpaper(),
                &self.font,
                self.output,
                shell.reduce_motion(),
            );
        }
        if self.magnifier
            && self.output.w >= 400
            && self.output.h >= 240
            && Rectangle::from_size(self.output).contains(self.pointer)
        {
            let x = (self.pointer.x - 80).clamp(0, self.output.w - 160);
            let y = (self.pointer.y - 40).clamp(0, self.output.h - 80);
            let left = if self.pointer.x < self.output.w / 2 {
                self.output.w - 340
            } else {
                20
            };
            let top = if self.pointer.y < self.output.h / 2 {
                self.output.h - 180
            } else {
                20
            };
            let source = Rectangle::new((x, y).into(), (160, 80).into());
            let target = Rectangle::new((left, top).into(), (320, 160).into());
            scene.magnify(source, target);
            for (dx, dy, w, h) in [
                (-2, -2, 324, 2),
                (-2, 160, 324, 2),
                (-2, 0, 2, 160),
                (320, 0, 2, 160),
            ] {
                scene.fill(
                    Rectangle::new((left + dx, top + dy).into(), (w, h).into()),
                    0xdce9fe,
                );
            }
        }
        if self.share.active() {
            let x = (self.output.w - 248) / 2;
            scene.fill(Rectangle::new((x, 0).into(), (248, 24).into()), 0x931c37);
            scene.label(
                &self.font,
                Rectangle::new((x + 8, 0).into(), (232, 24).into()),
                "Sharing screen   ·   Super+Shift+6 to stop",
                0xffffff,
                11.,
            );
        }
        if self.recording() {
            scene.fill(Rectangle::new((12, 12).into(), (16, 16).into()), 0xffffff);
            scene.fill(Rectangle::new((14, 14).into(), (12, 12).into()), 0xf03546);
        }
        self.redraw = false;
        self.drag_moved = false;
    }
}

#[cfg(all(test, feature = "wayland-backend"))]
#[test]
fn taskbar_toggle_after_picker_restores_the_same_window() {
    crate::wayland::tests::with_floating_client("brave-browser", 282, |desktop, server, bounds| {
        let id = desktop.focused.unwrap();
        desktop.activate_desktop = true;
        for action in [
            Action::DockApp(App::Browser),
            Action::ToggleWindow(TaskId::Native(id)),
        ] {
            desktop.apply(action.clone());
            assert!(desktop.focused_wayland_bounds().is_none());
            desktop.apply(action);
            assert_eq!(desktop.focused_wayland_bounds(), Some(bounds));
            desktop.apply(Action::Window(TaskId::Native(id)));
            assert_eq!(desktop.focused_wayland_bounds(), Some(bounds));
        }
        // Restoring schedules the next sample after minimization suppressed callbacks.
        server.dispatch(desktop, true).unwrap();
    });
}

#[cfg(all(test, feature = "wayland-backend"))]
#[test]
fn external_menu_delivers_one_wayland_close_and_routes_x11_separately() {
    let count = crate::wayland::tests::with_floating_client("chat", 282, |desktop, _, _| {
        let id = desktop.focused.unwrap();
        desktop.dock_command(DockCommand::CloseWindows(vec![
            TaskId::Native(id),
            TaskId::X11(3),
        ]));
        assert!(matches!(
            desktop.external_commands.as_slice(),
            [ExternalCommand::Close(3)]
        ));
    });
    assert_eq!(count, 1);
}

#[cfg(feature = "drm-backend")]
#[test]
#[ignore = "requires installed desktop fonts and a local login account"]
fn isolated_prompt_renders_dimmed_wallpaper_across_resize() {
    let dir = tempfile::tempdir().unwrap();
    let shell = crate::shell::Shell::new(
        std::path::Path::new("../../distro/common/background.png"),
        false,
    )
    .unwrap();
    let size = (1280, 720).into();
    let desktop = Desktop::new(dir.path().join("test"), Some(shell), size).unwrap();
    let mut prompt = desktop.lock_prompt(size).unwrap();
    assert!(prompt.shell.is_none());
    let image = desktop.wallpaper().unwrap();
    assert_eq!(prompt.wallpaper().unwrap().id, image.id);
    for size in [size, (1024, 768).into()] {
        prompt.resize(size);
        let mut expected = Canvas::new(size);
        expected.wallpaper(image);
        crate::login::dim(&mut expected, size);
        let mut frame = Canvas::new(size);
        for _ in 0..2 {
            prompt.render(&mut frame, None);
            assert_eq!(frame.pixels[0], expected.pixels[0]);
            assert_ne!(frame.pixels[0], 0x171c25);
        }
    }
}

#[test]
#[ignore = "requires dbus-run-session with SENIN_TEST_TRAY=1 and SENIN_TEST_PANEL pointing to a tray app"]
fn tray_application_reopens_after_click_outside_and_escape() {
    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("test");
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let shell = Shell::new(
        std::path::Path::new("../../distro/common/background.png"),
        false,
    )
    .unwrap();
    let size: Size = (1280, 920).into();
    let mut desk = Desktop::new(socket.clone(), Some(shell), size).unwrap();
    let _child = Child(
        std::process::Command::new(std::env::var_os("SENIN_TEST_PANEL").unwrap())
            .arg("--tray")
            .env("SENIN_DISPLAY", &socket)
            .spawn()
            .unwrap(),
    );
    for round in 0..2 {
        let until = Instant::now() + Duration::from_secs(8);
        while !desk.shell.as_mut().unwrap().test_activate_panel(size) {
            assert!(Instant::now() < until, "tray registration");
            std::thread::sleep(Duration::from_millis(40));
        }
        while desk.top().is_none() {
            desk.poll(&listener).unwrap();
            assert!(Instant::now() < until, "panel open");
            std::thread::sleep(Duration::from_millis(10));
        }
        let w = desk.top().unwrap();
        assert!(w.peer.tray_anchor.is_some());
        let start = Instant::now();
        for frame in 0..40 {
            desk.advance_shell(start + Duration::from_millis(frame * 16));
        }
        if round == 0 {
            desk.motion((5, 5).into());
            desk.button(true);
            desk.button(false);
        } else {
            desk.key(Key::Named(NamedKey::Escape), Modifiers::default());
        }
        if !desk.reduced_motion() {
            assert!(desk
                .lifecycle
                .as_ref()
                .is_some_and(lifecycle::Transition::closing));
        }
        while !desk.windows.is_empty() {
            desk.poll(&listener).unwrap();
            assert!(Instant::now() < until, "panel dismissal");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(all(test, feature = "gbm-backend"))]
#[test]
fn window_cast_cannot_follow_focus_or_fall_back_to_the_desktop() {
    crate::wayland::tests::with_floating_client("org.example.Test", 282, |desktop, _, _| {
        desktop.share.output.reset(desktop.output);
        desktop.sync_tasks();
        let windows = desktop.share.output.windows();
        assert_eq!(windows.len(), 1);
        let target = windows[0].0;
        assert_eq!(Some(target.id), desktop.focused);
        assert_eq!(target.size, desktop.windows[0].content().size);
        let mut frame = Canvas::new(target.size);
        assert!(desktop.draw_shared_window(&mut frame, target));
        let original = frame.pixels;
        desktop.focused = None;
        let mut second = Canvas::new(target.size);
        assert!(desktop.draw_shared_window(&mut second, target));
        assert_eq!(original, second.pixels);
        desktop.windows[0].peer.picker = true;
        desktop.sync_tasks();
        assert!(desktop.share.output.windows().is_empty());
        assert!(!desktop.draw_shared_window(&mut second, target));
        desktop.share.stop(Size::default());
        assert!(desktop.share.output.windows().is_empty());
    });
}

#[cfg(all(test, feature = "wayland-backend"))]
#[test]
fn fullscreen_culling_requires_a_visible_opaque_cover() {
    crate::wayland::tests::with_floating_client("game", 282, |desktop, _, _| {
        let w = &mut desktop.windows[0];
        let id = w.id;
        w.mode = Mode::Fullscreen;
        w.bounds = Rectangle::from_size(desktop.output);
        w.peer.frame.as_mut().unwrap().premultiplied = false;
        assert_eq!(desktop.fullscreen_cover(None), Some(0));
        assert_eq!(desktop.fullscreen_cover(Some(id)), None);
        desktop.windows[0].minimized = true;
        assert_eq!(desktop.fullscreen_cover(None), None);
        desktop.windows[0].minimized = false;
        desktop.windows[0]
            .peer
            .frame
            .as_mut()
            .unwrap()
            .premultiplied = true;
        assert_eq!(desktop.fullscreen_cover(None), None);
        desktop.windows[0]
            .peer
            .frame
            .as_mut()
            .unwrap()
            .premultiplied = false;
        desktop.windows[0].bounds.size.w -= 1;
        assert_eq!(desktop.fullscreen_cover(None), None);
    });
}
