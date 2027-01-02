//! Storage shared by Calendar and the taskbar event preview.
pub use chrono::NaiveDate as Date;
use chrono::{NaiveTime as Time, TimeDelta};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Category {
    Personal,
    Work,
    Family,
    Fitness,
}
pub const CATEGORIES: [Category; 4] = [
    Category::Personal,
    Category::Work,
    Category::Family,
    Category::Fitness,
];

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Entry {
    pub title: String,
    pub date: Date,
    pub hours: Option<(Time, Time)>,
    pub category: Category,
}
impl Entry {
    // Match a preview against a freshly loaded file without relying on row order.
    pub fn preview_id(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        self.hash(&mut h);
        h.finish()
    }

    pub fn duration(&self, clock24: bool) -> String {
        let fmt = if clock24 { "%H:%M" } else { "%-I:%M %p" };
        match self.hours {
            None => "All day".into(),
            Some((a, b)) => format!("{} – {}", a.format(fmt), b.format(fmt)),
        }
    }
}
pub fn path() -> io::Result<PathBuf> {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
        .map(|p| p.join("senin/calendar/events.json"))
        .ok_or_else(|| io::Error::other("No data directory"))
}
pub fn load(path: &Path) -> io::Result<Vec<Entry>> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e),
    }
}
pub fn save(path: &Path, original: &[Entry], entries: &[Entry]) -> io::Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(path.with_extension("lock"))?;
    lock.try_lock()?;
    if load(path)? != original {
        return Err(io::Error::other("Calendar changed in another window"));
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = (|| {
        file.write_all(&serde_json::to_vec_pretty(entries)?)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
impl Category {
    pub fn color(self, light: bool) -> u32 {
        let index = match self {
            Self::Personal => 1,
            Self::Work => 2,
            Self::Family => 4,
            Self::Fitness => 3,
        };
        senin_ui::accents(light)[index]
    }
}

#[derive(Default, PartialEq, Eq)]
pub struct Schedule(std::collections::BTreeMap<Date, Vec<Entry>>);
impl Schedule {
    pub fn read(path: &Path) -> io::Result<Self> {
        let mut schedule = Self::default();
        for entry in load(path)? {
            schedule.0.entry(entry.date).or_default().push(entry);
        }
        Ok(schedule)
    }
    pub fn entries(&self, date: Date) -> &[Entry] {
        self.0.get(&date).map_or(&[], Vec::as_slice)
    }
}

/// Day zero and negative days belong to the preceding month in a calendar grid.
pub fn grid_date(year: i32, month: i32, day: i32) -> Option<Date> {
    Date::from_ymd_opt(year, month as u32, 1)?
        .checked_add_signed(TimeDelta::days(i64::from(day) - 1))
}
