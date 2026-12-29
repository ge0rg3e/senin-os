//! Files owns one operation at a time. Sample its latest state instead of
//! queuing UI messages for every file in a large directory.
use super::{properties::short_size, Action, View};
use senin_files::{Operation, Progress, TrashDeletion};
use senin_ui::{Area, LINE, MUTED, TEAL, TEXT};
use std::{
    io,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Default, Clone)]
pub(super) struct Tracker(Arc<Mutex<Snapshot>>);

#[derive(Default, Clone)]
struct Snapshot {
    item: usize,
    total: usize,
    name: String,
    bytes: Option<(u64, u64)>,
    cut: Option<bool>,
    failed: Option<String>,
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

impl Tracker {
    pub fn record(&self, event: Progress<'_>) {
        let mut s = self.0.lock().unwrap();
        match event {
            Progress::Transfer { cut } => s.cut = Some(cut),
            Progress::Item { path, index, total } => {
                s.item = index;
                s.total = total;
                s.name = name(path);
                s.bytes = None;
            }
            Progress::Copy { path, bytes, total } => {
                if bytes == 0 {
                    s.name = name(path);
                }
                // Files copied in one call only report a start. Keep the
                // batch meter active until actual byte progress arrives.
                s.bytes = (bytes > 0 && total > 0).then_some((bytes, total));
            }
            Progress::Failed(path) => s.failed = Some(name(path)),
        }
    }
}

enum State {
    Running,
    Success(String, Instant),
    Failure(String),
}

pub(super) struct Activity {
    tracker: Tracker,
    label: &'static str,
    state: State,
    started: Instant,
    next_tick: Instant,
}

impl Activity {
    pub fn start(op: &Operation) -> Option<Self> {
        let label = match op {
            Operation::Transfer { cut: true, .. } => "Moving",
            Operation::Transfer { cut: false, .. } => "Copying",
            Operation::Paste(_) => "Pasting",
            Operation::Trash(_) => "Moving to Trash",
            Operation::Delete(TrashDeletion::All) => "Emptying Trash",
            Operation::Delete(_) => "Deleting permanently",
            Operation::Restore(_) => "Restoring",
            _ => return None,
        };
        let now = Instant::now();
        Some(Self {
            tracker: Tracker::default(),
            label,
            state: State::Running,
            started: now,
            next_tick: now,
        })
    }

    pub fn tracker(&self) -> Tracker {
        self.tracker.clone()
    }

    pub fn running(&self) -> bool {
        matches!(self.state, State::Running)
    }

    pub fn finish(&mut self, result: &io::Result<&str>) {
        let s = self.tracker.0.lock().unwrap();
        self.state = match result {
            Ok(message) => {
                let text = if self.label == "Emptying Trash" {
                    "Trash emptied"
                } else {
                    message
                };
                let label = if s.total > 0 {
                    format!(
                        "{text} · {} item{}",
                        s.total,
                        if s.total == 1 { "" } else { "s" }
                    )
                } else {
                    text.to_string()
                };
                State::Success(label, Instant::now() + Duration::from_secs(4))
            }
            Err(error) => State::Failure(match error.kind() {
                io::ErrorKind::AlreadyExists => {
                    "An item with that name already exists in the destination.".into()
                }
                io::ErrorKind::StorageFull => {
                    "There isn’t enough free space on the destination drive.".into()
                }
                _ => error.to_string(),
            }),
        }
    }

    pub fn tick(slot: &mut Option<Self>, now: Instant) -> bool {
        let Some(activity) = slot else {
            return false;
        };
        match activity.state {
            State::Running if now >= activity.next_tick => {
                activity.next_tick = now + Duration::from_millis(120);
                true
            }
            State::Success(_, until) if now >= until => {
                *slot = None;
                true
            }
            _ => false,
        }
    }

    pub fn height(&self) -> f32 {
        if matches!(self.state, State::Success(..)) {
            32.
        } else {
            60.
        }
    }

    pub fn paint(&self, view: &mut View<'_, '_>, area: Area, reduced: bool) {
        let s = self.tracker.0.lock().unwrap().clone();
        let label = match s.cut {
            Some(true) => "Moving",
            Some(false) => "Copying",
            None => self.label,
        };
        let (x, y, w) = (area.x + 12., area.y, (area.w - 24.).max(0.));
        let c = &mut view.canvas;
        c.fill(Area::new(area.x, y - 1., area.w, 1.), 0., LINE);
        match &self.state {
            State::Running => {
                let title = if s.total > 0 {
                    format!("{label} · {} of {}", s.item, s.total)
                } else {
                    format!("{label}…")
                };
                let bytes = s.bytes;
                let meter = if bytes.is_some() && w > 360. {
                    174.
                } else {
                    0.
                };
                c.text(
                    Area::new(x, y + 3., w - meter, 21.),
                    &title,
                    13.,
                    TEXT,
                    true,
                    false,
                );
                if let Some((done, total)) = bytes {
                    c.text(
                        Area::new(x + w - meter, y + 3., meter, 21.),
                        &format!("{} / {}", short_size(done), short_size(total)),
                        12.,
                        MUTED,
                        false,
                        true,
                    );
                }
                c.text(
                    Area::new(x, y + 24., w, 18.),
                    if s.name.is_empty() {
                        "Preparing…"
                    } else {
                        &s.name
                    },
                    12.,
                    MUTED,
                    false,
                    false,
                );
                c.fill(Area::new(x, y + 48., w, 4.), 2., LINE);
                // Bytes describe one file, never the entire directory. For
                // atomic renames and recursive removal only item counts exist.
                let (offset, length) = if let Some((done, total)) = bytes {
                    (0., w * (done as f32 / total as f32).min(1.))
                } else if s.total > 1 {
                    (0., w * (s.item - 1) as f32 / s.total as f32)
                } else {
                    let phase = if reduced {
                        0.
                    } else {
                        1. - (self.started.elapsed().as_secs_f32() % 2. - 1.).abs()
                    };
                    (w * 0.75 * phase, w * 0.25)
                };
                c.fill(Area::new(x + offset, y + 48., length.max(3.), 4.), 2., TEAL);
            }
            State::Success(message, _) => {
                c.stroke(&[(x, y + 16.), (x + 4., y + 20.), (x + 12., y + 11.)], TEAL);
                c.text(
                    Area::new(x + 22., y, w - 22., 32.),
                    message,
                    13.,
                    TEXT,
                    true,
                    false,
                );
            }
            State::Failure(error) => {
                let file = s.failed.as_deref().unwrap_or(&s.name);
                let title = if file.is_empty() {
                    format!("{label} failed")
                } else {
                    format!("{label} failed · {file}")
                };
                c.text(
                    Area::new(x, y + 5., w - 36., 24.),
                    &title,
                    13.,
                    0xf47777,
                    true,
                    false,
                );
                c.text(
                    Area::new(x, y + 29., w - 36., 22.),
                    error,
                    12.,
                    TEXT,
                    false,
                    false,
                );
                view.button(
                    Area::new(x + w - 28., y + 16., 28., 28.),
                    "×",
                    Action::DismissActivity,
                    false,
                    true,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_files_keep_item_progress_and_large_files_report_bytes() {
        let tracker = Tracker::default();
        let path = Path::new("example");
        tracker.record(Progress::Item {
            path,
            index: 2,
            total: 5,
        });
        tracker.record(Progress::Copy {
            path,
            bytes: 0,
            total: 32,
        });
        let snapshot = tracker.0.lock().unwrap().clone();
        assert_eq!(
            (snapshot.item, snapshot.total, snapshot.bytes),
            (2, 5, None)
        );
        tracker.record(Progress::Copy {
            path,
            bytes: 16,
            total: 32,
        });
        assert_eq!(tracker.0.lock().unwrap().bytes, Some((16, 32)));
    }

    #[test]
    fn success_expires_but_failure_waits_for_dismissal() {
        let op = Operation::Delete(TrashDeletion::All);
        let mut slot = Activity::start(&op);
        let activity = slot.as_mut().unwrap();
        activity.finish(&Ok("Deleted permanently"));
        assert!(matches!(&activity.state, State::Success(message,_) if message == "Trash emptied"));
        let later = Instant::now() + Duration::from_secs(5);
        assert!(Activity::tick(&mut slot, later));
        assert!(slot.is_none());
        let mut slot = Activity::start(&op);
        slot.as_mut()
            .unwrap()
            .finish(&Err(io::Error::other("Permission denied")));
        assert!(!Activity::tick(&mut slot, later));
        assert!(matches!(slot.unwrap().state, State::Failure(_)));
    }
}
