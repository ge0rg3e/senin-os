pub use senin_files::wallpaper::clock::{Control, Options, Photo};
use senin_files::wallpaper::{self, DEFAULT};
use std::{
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{self, Receiver},
    thread,
};
use tiny_skia::Pixmap;

pub const PRESETS: [&str; 6] = ["Senin", "Lagoon", "Sunset", "Fuji", "Lavaredo", "Monument"];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Browse,
    Position,
    Slider(Control),
    Advanced,
    Style(usize),
    Show(u16),
    Adjust(Control, bool),
    Pick(usize),
}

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
            mode: 1,
            size: 55,
            font: 1,
            y: 1,
            ..base
        },
        _ => Options { mode: 2, ..current },
    }
}
pub struct Item {
    pub name: &'static str,
    pub image: Option<Pixmap>,
}
impl Item {
    fn path(&self) -> PathBuf {
        if self.name == "Senin" {
            DEFAULT.into()
        } else {
            Path::new(DEFAULT)
                .with_file_name("wallpapers")
                .join(format!("{}.jpg", self.name))
        }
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
    pub items: Vec<Item>,
    pub options: Options,
    pub preview: Option<Pixmap>,
    profile: Option<Photo>,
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
            Action::Advanced => if self.advanced { "Less" } else { "Advanced" }.into(),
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

    fn update_preview(&mut self) {
        let (Some(mut image), Some(profile)) = (self.current.clone(), &self.profile) else {
            return;
        };
        if let Some((_, bytes)) = profile.layer(
            (480, 270),
            self.options,
            "09:41",
            "Monday, June 8",
            self.options.show == 2,
        ) {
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
        self.preview = Some(image);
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
    pub fn drag(&mut self, action: Action, x: f32, y: f32, save: bool) {
        if self.saving {
            return;
        }
        let mut o = self.options;
        if let Action::Slider(c) = action {
            let (lo, hi) = c.range();
            c.set(
                &mut o,
                lo + ((hi - lo) as f32 * x.clamp(0., 1.)).round() as u16,
            );
            if matches!(c, Control::Red | Control::Green | Control::Blue) {
                o.color = 6;
            }
        } else if o.mode != 2 {
            o.x = (100. * x.clamp(0., 1.)).round() as u16;
            o.y = (1. + 99. * y).round().clamp(1., 100.) as u16;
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
                self.apply((i != 0).then(|| self.items[i].path()), self.label(action))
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
        assert_eq!(preset(i, o), o);
    }
    assert_eq!(preset(3, current).mode, 2);
}
