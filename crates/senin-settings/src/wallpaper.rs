pub use senin_files::wallpaper::clock::{Control, Options, Photo};
use senin_files::wallpaper::{self, clock::Placement, DEFAULT};
use std::{
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{self, Receiver},
    thread,
};
use tiny_skia::Pixmap;

pub const PRESETS: [&str; 4] = ["Fuji", "Lavaredo", "Monument", "Alpenglow"];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Browse,
    Position,
    Slider(Control),
    Advanced,
    Tab(usize),
    Color(u16),
    Center,
    Style(usize),
    Show(u16),
    Adjust(Control, bool),
    Pick(usize),
}

pub const TABS: [&str; 3] = ["Design", "Position", "Effects"];
pub const STYLES: [&str; 4] = ["Glass", "Bold", "Simple", "Off"];
pub fn preset(index: usize, current: Options) -> Options {
    let base = Options {
        show: current.show,
        format: current.format,
        ..Default::default()
    };
    match index {
        0 => Options {
            show: base.show,
            format: base.format,
            ..Options::glass()
        },
        1 => base,
        2 => Options {
            size: 61,
            font: 1,
            opacity: 90,
            ..base
        },
        _ => Options { mode: 2, ..current },
    }
}
pub fn selected_style(o: Options) -> Option<usize> {
    if o.mode == 2 {
        return Some(3);
    }
    (0..3).find(|&i| preset(i, o).font == o.font)
}
pub struct Item {
    pub name: &'static str,
    pub image: Option<Pixmap>,
}
impl Item {
    fn path(&self) -> PathBuf {
        Path::new(DEFAULT).with_file_name(format!("{}.jpg", self.name))
    }
}

enum Update {
    Photo(usize, Pixmap),
    Current((Pixmap, Photo)),
    Chosen(Option<PathBuf>),
    Applied(String, (Pixmap, Photo)),
    Error(String),
}

#[derive(Default)]
pub struct Gallery {
    pub advanced: bool,
    pub tab: usize,
    pub samples: Vec<Pixmap>,
    sample_key: Option<(u16, u16, u16)>,
    pub items: Vec<Item>,
    pub options: Options,
    pub preview: Option<Pixmap>,
    profile: Option<Photo>,
    grab: Option<(Placement, Options, f32, f32)>,
    pub current: Option<Pixmap>,
    pub status: String,
    saving: bool,
    worker: Option<Receiver<Update>>,
}

fn choose() -> Result<Option<PathBuf>, String> {
    let files = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name("senin-files");
    let mut chooser = Command::new(files);
    chooser.arg("--pick-image");
    if let Some(dir) = std::env::home_dir()
        .map(|h| h.join("Downloads"))
        .filter(|p| p.is_dir())
    {
        chooser.arg(dir);
    }
    let output = chooser
        .output()
        .map_err(|e| format!("Cannot open Files. {e}"))?;
    if !output.status.success() {
        return Err("Files could not open".into());
    }
    if output.stdout.is_empty() {
        return Ok(None);
    }
    let path = PathBuf::from(std::ffi::OsString::from_vec(output.stdout));
    path.is_absolute()
        .then_some(Some(path))
        .ok_or_else(|| "Invalid file selection".into())
}

fn preview(path: &Path) -> Result<(Pixmap, Photo), String> {
    let bytes = wallpaper::read(path).map_err(|e| e.to_string())?;
    let ((w, h), rgb) = wallpaper::decode(&bytes).map_err(|e| e.to_string())?;
    let mut image = Pixmap::new(480, 270).unwrap();
    let scale = (w as f32 / 480.).min(h as f32 / 270.);
    for (i, pixel) in image.data_mut().chunks_exact_mut(4).enumerate() {
        let x = (w as f32 * 0.5 + (i % 480) as f32 * scale - 239.5 * scale) as usize;
        let y = (h as f32 * 0.5 + (i / 480) as f32 * scale - 134.5 * scale) as usize;
        let index = (y.min(h as usize - 1) * w as usize + x.min(w as usize - 1)) * 3;
        pixel[..3].copy_from_slice(&rgb[index..index + 3]);
        pixel[3] = 255;
    }
    Ok((
        image,
        Photo::from_rgb(&bytes, (w, h), &rgb).ok_or("Invalid image")?,
    ))
}

impl Gallery {
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }
    pub fn refresh(&mut self) {
        if self.saving {
            return;
        }
        self.options = Options::load();
        self.status.clear();
        if self.items.is_empty() {
            self.items = PRESETS
                .into_iter()
                .map(|name| Item { name, image: None })
                .collect();
        }
        let paths: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.image.is_none())
            .map(|(i, item)| (i, item.path()))
            .collect();
        let (tx, rx) = mpsc::channel();
        self.worker = Some(rx);
        thread::spawn(move || {
            let current = wallpaper::location()
                .filter(|p| p.is_file())
                .unwrap_or_else(|| DEFAULT.into());
            if let Ok(photo) = preview(&current) {
                if tx.send(Update::Current(photo)).is_err() {
                    return;
                }
            }
            for (i, path) in paths {
                if let Ok(img) = preview(&path) {
                    if tx.send(Update::Photo(i, img.0)).is_err() {
                        return;
                    }
                }
            }
        });
    }

    pub fn label(&self, action: Action) -> String {
        match action {
            Action::Slider(c) => format!("{} {}", c.name(), c.label(self.options)),
            Action::Position => "Position clock".into(),
            Action::Advanced => "Advanced".into(),
            Action::Tab(i) => TABS[i].into(),
            Action::Color(i) => Control::Color.choices()[i as usize].into(),
            Action::Center => "Auto position".into(),
            Action::Style(i) => STYLES[i].into(),
            Action::Show(i) => Control::Show.choices()[i as usize].into(),
            Action::Adjust(c, up) => format!(
                "{} {} ({})",
                if up { "Increase" } else { "Decrease" },
                c.name(),
                c.label(self.options)
            ),
            Action::Browse => "Choose a picture".into(),
            Action::Pick(i) => self
                .items
                .get(i)
                .map_or_else(String::new, |i| i.name.into()),
        }
    }

    fn render_preview(&self, o: Options) -> Option<Pixmap> {
        let (Some(mut image), Some(profile)) = (self.current.clone(), &self.profile) else {
            return None;
        };
        if let Some((_, bytes)) =
            profile.layer((480, 270), o, "09:41", "Monday, June 8", o.show == 2)
        {
            for (dst, src) in image
                .data_mut()
                .chunks_exact_mut(4)
                .zip(bytes.chunks_exact(4))
            {
                for c in 0..3 {
                    dst[c] = (u16::from(src[2 - c])
                        + u16::from(dst[c]) * (255 - u16::from(src[3])) / 255)
                        as u8;
                }
            }
        }
        Some(image)
    }
    fn update_preview(&mut self) {
        self.preview = self.render_preview(self.options);
        let key = (self.options.mode, self.options.show, self.options.format);
        if self.sample_key != Some(key) && self.current.is_some() {
            self.samples = (0..4)
                .filter_map(|i| self.render_preview(preset(i, self.options)))
                .collect();
            self.sample_key = Some(key);
        }
    }
    fn change(&mut self, options: Options, save: bool) {
        self.options = options;
        if save {
            self.status.clear();
            if let Err(e) = options.save() {
                self.status = e.to_string();
                self.options = Options::load();
            }
        }
        self.update_preview();
    }
    pub fn grab(&mut self, x: f32, y: f32) {
        self.grab = self
            .profile
            .as_ref()
            .and_then(|p| {
                p.preview_layer(
                    (480, 270),
                    self.options,
                    "09:41",
                    "Monday, June 8",
                    self.options.show == 2,
                )
            })
            .map(|(_, _, placement)| (placement, self.options, x, y));
    }
    pub fn drag(&mut self, action: Action, x: f32, y: f32, save: bool) {
        if self.saving {
            return;
        }
        let mut o = self.options;
        if let Action::Slider(c) = action {
            let (lo, hi) = c.range();
            let step = if c == Control::Speed { 50 } else { 1 };
            c.set(
                &mut o,
                lo + step * (((hi - lo) / step) as f32 * x.clamp(0., 1.)).round() as u16,
            );
            if matches!(c, Control::Red | Control::Green | Control::Blue) {
                o.color = 6;
            }
        } else if let Some((placement, initial, start_x, start_y)) = self.grab {
            o = placement.moved(initial, x - start_x, y - start_y);
            if save {
                self.grab = None;
            }
        }
        if save || self.options != o {
            self.change(o, save);
        }
    }
    pub fn activate(&mut self, action: Action) {
        if self.saving {
            return;
        }
        match action {
            Action::Position | Action::Slider(_) => {}
            Action::Advanced => self.advanced = !self.advanced,
            Action::Tab(i) => self.tab = i,
            Action::Center => self.change(
                Options {
                    x: 50,
                    y: 0,
                    ..self.options
                },
                true,
            ),
            Action::Color(color) => self.change(
                Options {
                    color,
                    ..self.options
                },
                true,
            ),
            Action::Style(i) => self.change(preset(i, self.options), true),
            Action::Show(show) => self.change(
                Options {
                    show,
                    ..self.options
                },
                true,
            ),
            Action::Adjust(c, up) => {
                let mut o = self.options;
                let n = c.value(o);
                let (lo, hi) = c.range();
                let step = match c {
                    Control::Speed => 50,
                    Control::Red | Control::Green | Control::Blue => {
                        o.color = 6;
                        1
                    }
                    _ if c.choices().is_empty() => 5,
                    _ => 1,
                };
                let next = match (up, c.choices().is_empty()) {
                    (true, false) if n == hi => lo,
                    (false, false) if n == lo => hi,
                    (true, _) => n + step,
                    _ => n.saturating_sub(step),
                };
                c.set(&mut o, next);
                self.change(o, true);
            }
            Action::Browse => {
                self.saving = true;
                self.status = "Choose a picture in Files".into();
                let (tx, rx) = mpsc::channel();
                self.worker = Some(rx);
                thread::spawn(move || {
                    let _ = tx.send(choose().map_or_else(Update::Error, Update::Chosen));
                });
            }
            Action::Pick(i) => {
                let path = self.items[i].path();
                self.apply(
                    (path != Path::new(DEFAULT)).then_some(path),
                    self.label(action),
                )
            }
        }
    }

    fn apply(&mut self, path: Option<PathBuf>, name: String) {
        self.saving = true;
        self.status = "Applying...".into();
        let (tx, rx) = mpsc::channel();
        self.worker = Some(rx);
        thread::spawn(move || {
            let result = wallpaper::set(path)
                .map_err(|e| {
                    if e.kind() == std::io::ErrorKind::InvalidData {
                        "Invalid JPEG or PNG".to_owned()
                    } else {
                        e.to_string()
                    }
                })
                .and_then(|_| {
                    let file = wallpaper::location()
                        .filter(|p| p.is_file())
                        .unwrap_or_else(|| DEFAULT.into());
                    preview(&file)
                });
            let _ = tx.send(match result {
                Ok(img) => Update::Applied(name, img),
                Err(e) => Update::Error(e),
            });
        });
    }

    pub fn poll(&mut self) -> bool {
        let mut dirty = false;
        while let Some(rx) = &self.worker {
            match rx.try_recv() {
                Ok(Update::Photo(i, img)) => self.items[i].image = Some(img),
                Ok(Update::Current((img, profile))) => {
                    self.sample_key = None;
                    self.current = Some(img);
                    self.profile = Some(profile);
                    self.update_preview();
                }
                Ok(Update::Chosen(Some(path))) => {
                    let name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    self.apply(Some(path), name);
                }
                Ok(Update::Chosen(None)) => self.status.clear(),
                Ok(Update::Applied(name, (img, profile))) => {
                    self.sample_key = None;
                    self.current = Some(img);
                    self.profile = Some(profile);
                    self.update_preview();
                    self.status = name;
                }
                Ok(Update::Error(e)) => self.status = e,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    if std::mem::take(&mut self.saving)
                        && self.items.iter().any(|i| i.image.is_none())
                    {
                        let status = std::mem::take(&mut self.status);
                        self.refresh();
                        self.status = status;
                        break;
                    }
                    if self.items.iter().any(|i| i.image.is_none())
                        && self.status.is_empty()
                        && self.current.is_none()
                    {
                        self.status = "No preview available".into();
                    }
                }
            }
            dirty = true;
        }
        dirty
    }
}

#[test]
fn styles_restore_automatic_contrast_and_keep_screen_preference() {
    let current = Options {
        color: 4,
        x: 60,
        y: 45,
        show: 1,
        format: 1,
        ..Default::default()
    };
    for i in 0..3 {
        let o = preset(i, current);
        assert_eq!((o.color, o.show, o.format, o.x), (0, 1, 1, 50));
        assert_eq!((o.motion, o.speed), (2, 800));
        assert_eq!(preset(i, o), o);
    }
    assert_eq!(preset(3, current).mode, 2);
}

#[cfg(test)]
impl Gallery {
    pub fn sample_fuji(&mut self) {
        let (img, profile) = preview(Path::new("../../distro/common/depth/Fuji.jpg")).unwrap();
        self.current = Some(img);
        self.profile = Some(profile);
        self.options = Options::glass();
        self.update_preview();
    }
}

#[test]
fn simple_keeps_depth_and_selection_when_moved() {
    let mut g = Gallery::default();
    g.sample_fuji();
    let simple = preset(2, g.options);
    assert_eq!(simple.mode, 0);
    g.change(simple, false);
    g.grab(0.5, 0.22);
    g.drag(Action::Position, 0.54, 0.27, false);
    assert!(g.options.x > 50);
    assert_eq!(selected_style(g.options), Some(2));
    assert_ne!(
        g.preview.as_ref().unwrap().data(),
        g.current.as_ref().unwrap().data()
    );
    assert_eq!(g.samples.len(), 4);
    for i in 0..3 {
        assert_eq!(preset(i, Options { mode: 2, ..simple }).mode, 0);
    }
}

#[test]
#[ignore = "set SENIN_TEST_PHOTO and SENIN_CLOCK_PREVIEW to inspect a local photo"]
fn preview_external_picture() {
    let path = PathBuf::from(std::env::var_os("SENIN_TEST_PHOTO").unwrap());
    let dir = PathBuf::from(std::env::var_os("SENIN_CLOCK_PREVIEW").unwrap());
    let (image, profile) = preview(&path).unwrap();
    let mut gallery = Gallery::default();
    gallery.current = Some(image);
    gallery.profile = Some(profile);
    gallery.options = Options::load();
    gallery.update_preview();
    gallery
        .preview
        .as_ref()
        .unwrap()
        .save_png(dir.join("external-preview.png"))
        .unwrap();
}
