use chrono::{Datelike, Days, Months, NaiveDate as Date, NaiveTime as Time};
use senin_calendar::{Category, Entry};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Month,
    Week,
    Agenda,
}
pub const VIEWS: [View; 3] = [View::Month, View::Week, View::Agenda];

pub fn monday(d: Date) -> Date {
    d - Days::new(d.weekday().num_days_from_monday().into())
}
pub fn step(d: Date, view: View, forward: bool) -> Date {
    let next = match view {
        View::Month if forward => d.checked_add_months(Months::new(1)),
        View::Month => d.checked_sub_months(Months::new(1)),
        _ => {
            let delta = Days::new(if view == View::Week { 7 } else { 31 });
            if forward {
                d.checked_add_days(delta)
            } else {
                d.checked_sub_days(delta)
            }
        }
    };
    next.filter(|d| (1..=9999).contains(&d.year())).unwrap_or(d)
}
pub struct Draft {
    pub index: Option<usize>,
    pub fields: [String; 4],
    pub all_day: bool,
    pub category: Category,
    pub confirming: bool,
    pub error: &'static str,
}
impl Draft {
    pub fn new(date: Date, edit: Option<(usize, &Entry)>) -> Self {
        let entry = edit.map(|(_, e)| e);
        let (start, end) = entry
            .and_then(|e| e.hours)
            .map(|(a, b)| (a.format("%H:%M").to_string(), b.format("%H:%M").to_string()))
            .unwrap_or(("09:00".into(), "10:00".into()));
        Self {
            index: edit.map(|(i, _)| i),
            fields: [
                entry.map_or(String::new(), |e| e.title.clone()),
                entry.map_or(date, |e| e.date).to_string(),
                start,
                end,
            ],
            all_day: entry.is_some_and(|e| e.hours.is_none()),
            category: entry.map_or(Category::Personal, |e| e.category),
            confirming: false,
            error: "",
        }
    }
    pub fn entry(&self) -> Result<Entry, &'static str> {
        let [title, date, start, end] = &self.fields;
        let title = title.trim();
        if title.is_empty() {
            return Err("Enter an event title.");
        }
        let date = date
            .parse::<Date>()
            .ok()
            .filter(|d| (1..=9999).contains(&d.year()))
            .ok_or("Enter a valid date (YYYY-MM-DD).")?;
        let hours = if self.all_day {
            None
        } else {
            let parse =
                |s: &str| Time::parse_from_str(s, "%H:%M").map_err(|_| "Use 24-hour time (HH:MM).");
            let (a, b) = (parse(start)?, parse(end)?);
            if b <= a {
                return Err("End time must be after start time.");
            }
            Some((a, b))
        };
        Ok(Entry {
            title: title.into(),
            date,
            hours,
            category: self.category,
        })
    }
}
