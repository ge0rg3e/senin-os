use crate::{disk::Entry, properties::date_parts};
use senin_display::Settings;
use senin_ui::{Area, Canvas, LINE, MUTED, TEXT};
use std::{
    path::PathBuf,
    sync::{
        mpsc::{self, Sender},
        Arc, Weak,
    },
};

pub(super) const HEADER: f32 = 30.;
const ICON: f32 = 50.;
const SIZE: f32 = 88.;
const EXT: f32 = 72.;

pub(super) enum Layout {
    Narrow,
    Stacked,
    Wide,
}

impl Layout {
    pub fn new(width: f32) -> Self {
        if width >= 820. {
            Self::Wide
        } else if width >= 540. {
            Self::Stacked
        } else {
            Self::Narrow
        }
    }

    pub fn row_height(&self, compact: bool) -> f32 {
        let height = match self {
            Self::Narrow => 72.,
            Self::Stacked => 46.,
            Self::Wide => 40.,
        };
        height - if compact { 4. } else { 0. }
    }

    // Use identical column edges for the fixed header and the scrolling rows.
    fn cells(&self, row: Area) -> [Area; 5] {
        let date = match self {
            Self::Wide => 190.,
            Self::Stacked => 112.,
            Self::Narrow => 0.,
        };
        let right = row.x + row.w;
        let size = right - date * 2. - SIZE;
        let ext = size - if row.w < 330. { 0. } else { EXT };
        let cell = |x, w: f32| Area::new(x, row.y, (w - 10.).max(0.), row.h);
        [
            cell(row.x + ICON, ext - row.x - ICON),
            cell(ext, size - ext),
            cell(size, SIZE),
            cell(right - date * 2., date),
            cell(right - date, date),
        ]
    }

    pub fn header(&self, canvas: &mut Canvas, x: f32, y: f32, width: f32) {
        let row = Area::new(x, y, width, HEADER - 4.);
        for (cell, title) in self
            .cells(row)
            .into_iter()
            .zip(["Name", "Ext.", "Size", "Modified", "Created"])
        {
            canvas.text(cell, title, 12., MUTED, true, false);
        }
        canvas.fill(Area::new(x, y + HEADER - 4., width, 1.), 0., LINE);
    }

    pub fn row(&self, canvas: &mut Canvas, row: Area, entry: &Entry, settings: Settings) {
        let mut line = row;
        if matches!(self, Self::Narrow) {
            line.h = 22.;
        }
        let [name, ext, size, modified, created] = self.cells(line);

        let (label, suffix) = if ext.w > 0. {
            split_name(&entry.name, entry.folder)
        } else {
            (entry.name.as_str(), "")
        };
        canvas.text(ext, suffix, 12., MUTED, false, false);
        for (area, timestamp, title, offset) in [
            (modified, entry.modified, "Modified", 22.),
            (created, entry.created, "Created", 40.),
        ] {
            let parts = timestamp.and_then(|t| date_parts(t, settings));
            if let (Self::Stacked, Some((day, time))) = (self, &parts) {
                let top = Area::new(area.x, area.y + area.h * 0.5 - 17., area.w, 17.);
                canvas.text(top, day, 12., TEXT, false, false);
                canvas.text(
                    Area::new(top.x, top.y + 17., top.w, 17.),
                    time,
                    11.,
                    MUTED,
                    false,
                    false,
                );
                continue;
            }
            let value = parts.map_or_else(|| "—".into(), |(day, time)| format!("{day}, {time}"));
            if matches!(self, Self::Narrow) {
                let area = Area::new(name.x, row.y + offset, row.w - ICON - 6., 18.);
                canvas.text(
                    area,
                    &format!("{title}  {value}"),
                    11.5,
                    MUTED,
                    false,
                    false,
                );
            } else {
                canvas.text(area, &value, 12., MUTED, false, false);
            }
        }
        canvas.text(name, label, 13., TEXT, false, false);
        canvas.text(
            size,
            entry
                .size
                .as_deref()
                .unwrap_or(if entry.folder { "…" } else { "—" }),
            12.,
            MUTED,
            false,
            false,
        );
    }
}

fn split_name(name: &str, folder: bool) -> (&str, &str) {
    if !folder {
        if let Some((stem, ext)) = name.rsplit_once('.') {
            if !stem.is_empty() && !ext.is_empty() {
                return (stem, ext);
            }
        }
    }
    (name, "—")
}

struct Batch {
    token: Weak<()>,
    folders: Vec<(usize, PathBuf)>,
}

// The worker owns no strong reference to the current viewport. Replacing it
// cancels the recursive walk and invalidates results still in the event queue.
pub(super) struct FolderSizes {
    requests: Sender<Batch>,
    visible: Option<(usize, usize, Arc<()>)>,
}

impl FolderSizes {
    pub fn new(updates: Sender<super::Message>) -> Self {
        let (requests, receiver) = mpsc::channel::<Batch>();
        std::thread::spawn(move || {
            while let Ok(batch) = receiver.recv() {
                let batch = receiver.try_iter().last().unwrap_or(batch);
                for (index, path) in batch.folders {
                    let Some(size) = super::properties::list_size(path, &batch.token) else {
                        break;
                    };
                    if updates
                        .send(super::Message::ListSize(batch.token.clone(), index, size))
                        .is_err()
                    {
                        return;
                    }
                }
            }
        });
        Self {
            requests,
            visible: None,
        }
    }

    pub fn cancel(&mut self) {
        self.visible = None;
    }

    pub fn request(&mut self, entries: &[Entry], start: usize, count: usize) {
        if self
            .visible
            .as_ref()
            .is_some_and(|(first, len, _)| (*first, *len) == (start, count))
        {
            return;
        }
        let token = Arc::new(());
        let folders = entries
            .iter()
            .enumerate()
            .skip(start)
            .take(count)
            .filter(|(_, entry)| entry.folder && entry.size.is_none())
            .map(|(i, entry)| (i, entry.path.clone()))
            .collect::<Vec<_>>();
        if !folders.is_empty() {
            let _ = self.requests.send(Batch {
                token: Arc::downgrade(&token),
                folders,
            });
        }
        self.visible = Some((start, count, token));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn columns_fit_the_available_width() {
        for width in [260., 350., 539., 540., 626., 819., 820., 1200.] {
            let layout = Layout::new(width);
            let row = Area::new(12., 0., width, layout.row_height(false));
            let cells = layout.cells(row);
            assert!(cells[0].w >= 90.);
            assert_eq!(cells[1].w > 0., width >= 330.);
            for pair in cells.windows(2) {
                assert!(pair[0].x + pair[0].w <= pair[1].x);
            }
            assert!(cells[4].x + cells[4].w <= row.x + width);
        }
    }

    #[test]
    fn only_files_with_a_suffix_split() {
        assert_eq!(split_name("archive.tar.gz", false), ("archive.tar", "gz"));
        assert_eq!(split_name(".env", false), (".env", "—"));
        assert_eq!(split_name(".config.json", false), (".config", "json"));
        assert_eq!(split_name("folder.v1", true), ("folder.v1", "—"));
        assert_eq!(split_name("README", false), ("README", "—"));
    }
}
