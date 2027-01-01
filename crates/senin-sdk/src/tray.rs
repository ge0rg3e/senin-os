//! Window-independent status items for the session dock.
//! Keep the handle alive while receiving actions, including between windows.
use ksni::blocking::TrayMethods;
use std::sync::mpsc::{self, Receiver, Sender};

/// A compact status summary followed by commands. Actions run on the receiver's thread.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Popover {
    pub label: String,
    pub details: Vec<String>,
    pub buttons: Vec<(String, String)>,
}

impl Popover {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    pub fn detail(mut self, text: impl Into<String>) -> Self {
        self.details.push(text.into());
        self
    }

    pub fn button(mut self, id: impl Into<String>, text: impl Into<String>) -> Self {
        self.buttons.push((id.into(), text.into()));
        self
    }
}

/// Event sent on primary click for a full native panel.
pub const SHOW_PANEL: &str = "senin:show-panel";

struct Item {
    id: String,
    title: String,
    icon: ksni::Icon,
    view: Popover,
    events: Sender<String>,
}

fn icon(png: &[u8]) -> Result<ksni::Icon, Box<dyn std::error::Error>> {
    let image = senin_ui::Pixmap::decode_png(png)?;
    let (width, height) = (image.width() as i32, image.height() as i32);
    if width > 512 || height > 512 {
        return Err("tray icons must be at most 512×512".into());
    }
    let mut data = Vec::with_capacity(image.data().len());
    for pixel in image.pixels() {
        let c = pixel.demultiply();
        data.extend_from_slice(&[c.alpha(), c.red(), c.green(), c.blue()]);
    }
    Ok(ksni::Icon {
        width,
        height,
        data,
    })
}

impl ksni::Tray for Item {
    const MENU_ON_ACTIVATE: bool = true;
    fn id(&self) -> String {
        self.id.clone()
    }
    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        if self.id.starts_with("senin-panel:") {
            let _ = self.events.send(SHOW_PANEL.into());
        }
    }
    fn title(&self) -> String {
        self.title.clone()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.icon.clone()]
    }
    fn x_ayatana_label(&self) -> String {
        self.view.label.clone()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.title(),
            description: self.view.details.join("\n"),
            ..Default::default()
        }
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        let mut rows = Vec::new();
        for line in &self.view.details {
            rows.push(
                StandardItem {
                    label: line.replace('_', "__"),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        }
        if !rows.is_empty() && !self.view.buttons.is_empty() {
            rows.push(ksni::MenuItem::Separator);
        }
        for (id, label) in &self.view.buttons {
            let id = id.clone();
            rows.push(
                StandardItem {
                    label: label.replace('_', "__"),
                    activate: Box::new(move |item: &mut Self| {
                        let _ = item.events.send(id.clone());
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }
        rows
    }
}

/// A registered status item. Dropping it unregisters the icon.
pub struct Tray {
    handle: ksni::blocking::Handle<Item>,
    events: Receiver<String>,
}
impl Tray {
    /// Register on the user session bus. No window is created.
    pub fn new(
        id: &str,
        title: &str,
        png: &[u8],
        view: Popover,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        if id.is_empty() || title.is_empty() || id.contains('\0') || title.contains('\0') {
            return Err("invalid tray identity".into());
        }
        let (events, rx) = mpsc::channel();
        let handle = Item {
            id: id.into(),
            title: title.into(),
            icon: icon(png)?,
            view,
            events,
        }
        .assume_sni_available(true)
        .spawn()?;
        Ok(Self { handle, events: rx })
    }
    /// Primary click requests a native panel. Older hosts use the menu.
    pub fn with_panel(
        id: &str,
        title: &str,
        png: &[u8],
        fallback: Popover,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        if id.is_empty() {
            return Err("empty panel ID".into());
        }
        Self::new(&format!("senin-panel:{id}"), title, png, fallback)
    }

    /// Present the same interactive view as a normal app without creating a task.
    /// Returns on dismissal. The caller retains its state between activations.
    pub fn show_panel<S>(
        &self,
        size: (u16, u16),
        state: &mut S,
        view: impl Fn(&S, &mut crate::Ui<S>),
    ) -> crate::Result {
        let path =
            std::env::var_os(senin_display::DISPLAY_ENV).ok_or("SENIN_DISPLAY is missing")?;
        self.show_panel_on(path, size, state, view)
    }

    /// Explicit socket variant for user services started before the desktop.
    pub fn show_panel_on<S>(
        &self,
        path: impl AsRef<std::path::Path>,
        size: (u16, u16),
        state: &mut S,
        view: impl Fn(&S, &mut crate::Ui<S>),
    ) -> crate::Result {
        let title = self
            .handle
            .update(|item| item.title.clone())
            .ok_or("tray closed")?;
        crate::native::surface(
            std::os::unix::net::UnixStream::connect(path)?,
            &title,
            state,
            view,
            Some(size),
        )
    }
    pub fn events(&self) -> &Receiver<String> {
        &self.events
    }
    pub fn update(&self, view: Popover) -> crate::Result {
        self.handle
            .update(move |item| item.view = view)
            .ok_or_else(|| "tray service closed".into())
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        self.handle.shutdown().wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ksni::Tray as _;
    #[test]
    fn actions_keep_ids_and_status_is_read_only() {
        let (events, rx) = mpsc::channel();
        let mut item = Item {
            id: "demo".into(),
            title: "Demo".into(),
            icon: icon(include_bytes!("../../../icons/document.png")).unwrap(),
            events,
            view: Popover::new("10m").detail("A_B").button("open", "Show"),
        };
        let menu = item.menu();
        let ksni::MenuItem::Standard(first) = &menu[0] else {
            panic!()
        };
        assert!(!first.enabled);
        assert_eq!(first.label, "A__B");
        let ksni::MenuItem::Standard(last) = &menu[2] else {
            panic!()
        };
        (last.activate)(&mut item);
        assert_eq!(rx.try_recv().unwrap(), "open");
        assert!(icon(b"bad").is_err());
    }
}
