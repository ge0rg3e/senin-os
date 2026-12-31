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
    Pick(usize),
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
    Current(Pixmap),
    Chosen(Option<PathBuf>),
    Applied(String, Pixmap),
    Error(String),
}

#[derive(Default)]
pub struct Gallery {
    pub items: Vec<Item>,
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

fn preview(path: &Path) -> Result<Pixmap, String> {
    let ((w, h), rgb) = wallpaper::read(path)
        .and_then(|b| wallpaper::decode(&b))
        .map_err(|e| e.to_string())?;
    let mut image = Pixmap::new(480, 270).unwrap();
    let scale = (w as f32 / 480.).min(h as f32 / 270.);
    for (i, pixel) in image.data_mut().chunks_exact_mut(4).enumerate() {
        let x = (w as f32 * 0.5 + (i % 480) as f32 * scale - 239.5 * scale) as usize;
        let y = (h as f32 * 0.5 + (i / 480) as f32 * scale - 134.5 * scale) as usize;
        let index = (y.min(h as usize - 1) * w as usize + x.min(w as usize - 1)) * 3;
        pixel[..3].copy_from_slice(&rgb[index..index + 3]);
        pixel[3] = 255;
    }
    Ok(image)
}

impl Gallery {
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }
    pub fn refresh(&mut self) {
        if self.saving {
            return;
        }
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
                    if tx.send(Update::Photo(i, img)).is_err() {
                        return;
                    }
                }
            }
        });
    }

    pub fn label(&self, action: Action) -> String {
        match action {
            Action::Browse => "Choose a picture".into(),
            Action::Pick(i) => self
                .items
                .get(i)
                .map_or_else(String::new, |i| i.name.into()),
        }
    }

    pub fn activate(&mut self, action: Action) {
        if self.saving {
            return;
        }
        match action {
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
                Ok(Update::Current(img)) => self.current = Some(img),
                Ok(Update::Chosen(Some(path))) => {
                    let name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    self.apply(Some(path), name);
                }
                Ok(Update::Chosen(None)) => self.status.clear(),
                Ok(Update::Applied(name, img)) => {
                    self.current = Some(img);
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
