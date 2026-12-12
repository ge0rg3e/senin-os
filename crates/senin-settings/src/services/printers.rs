use super::{run, Action, Result, Row};

pub(super) fn list() -> Result<Vec<Row>> {
    let output = match run("/usr/bin/lpstat", &["-p"]) {
        Err(error) if error.contains("No destinations added") => return Ok(Vec::new()),
        result => result?,
    };
    let default = run("/usr/bin/lpstat", &["-d"]).unwrap_or_default();
    Ok(parse(&output, &default))
}

fn parse(output: &str, default: &str) -> Vec<Row> {
    let active = default.strip_prefix("system default destination: ");
    output
        .lines()
        .filter_map(|line| {
            let (name, status) = line.strip_prefix("printer ")?.split_once(' ')?;
            if name.starts_with('-') || name.is_empty() || name.contains('/') {
                return None;
            }
            let current = active == Some(name);
            Some(Row {
                title: name.into(),
                detail: status.strip_prefix("is ").unwrap_or(status).into(),
                button: if current { "Default" } else { "Set Default" },
                action: Action::DefaultPrinter(name.into()),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_printer_lines_set_destinations() {
        let rows = super::parse(
            "printer Office is idle\n    toner is low\nprinter Color disabled\nprinter -x invalid",
            "system default destination: Office",
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].button, "Default");
        assert_eq!(rows[1].title, "Color");
    }
}
