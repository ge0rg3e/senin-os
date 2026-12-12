use super::{run, Action, Result, Row};
const TOOL: &str = "/usr/bin/bluetoothctl";

pub(super) fn list() -> Result<Vec<Row>> {
    if !std::fs::read_dir("/sys/class/bluetooth").is_ok_and(|mut adapters| {
        adapters
            .any(|entry| entry.is_ok_and(|e| e.file_name().as_encoded_bytes().starts_with(b"hci")))
    }) {
        return Ok(Vec::new());
    }
    let info = run(TOOL, &["show"])?;
    let Some(controller) = info.lines().find(|line| line.starts_with("Controller ")) else {
        return Ok(Vec::new());
    };
    let powered = info.lines().any(|line| line.trim() == "Powered: yes");
    let row = |title: &str, button, op| Row {
        title: title.into(),
        detail: if op == "scan" {
            "Search for devices in pairing mode.".into()
        } else {
            controller
                .split_whitespace()
                .skip(2)
                .collect::<Vec<_>>()
                .join(" ")
        },
        button,
        action: Action::Bluetooth(op, controller.to_owned()),
    };
    if !powered {
        return Ok(vec![row("Bluetooth is off", "Turn On", "on")]);
    }
    let mut rows = vec![
        row("Bluetooth is on", "Turn Off", "off"),
        row("Nearby Devices", "Scan", "scan"),
    ];
    let devices = run(TOOL, &["devices"])?;
    let paired = run(TOOL, &["devices", "Paired"])?;
    let connected = run(TOOL, &["devices", "Connected"])?;
    rows.extend(device_rows(&devices, &paired, &connected));
    Ok(rows)
}

fn device_rows(devices: &str, paired: &str, connected: &str) -> Vec<Row> {
    devices
        .lines()
        .filter_map(|line| {
            let (addr, name) = line.strip_prefix("Device ")?.split_once(' ')?;
            if addr.len() != 17
                || !addr
                    .split(':')
                    .all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return None;
            }
            let contains = |s: &str| {
                s.lines()
                    .any(|line| line.split_ascii_whitespace().nth(1) == Some(addr))
            };
            let (op, button) = if contains(connected) {
                ("disconnect", "Disconnect")
            } else if contains(paired) {
                ("connect", "Connect")
            } else {
                ("pair", "Pair")
            };
            Some(Row {
                title: name.into(),
                detail: addr.into(),
                button,
                action: Action::Bluetooth(op, addr.into()),
            })
        })
        .collect()
}

pub(super) fn apply(operation: &str, id: &str) -> Result<String> {
    let out = match operation {
        "on" | "off" => run(TOOL, &["power", operation]),
        "scan" => run(TOOL, &["--timeout", "8", "scan", "on"]),
        "pair" => run(
            TOOL,
            &["--agent", "NoInputNoOutput", "--timeout", "20", "pair", id],
        ),
        _ => run(TOOL, &["--timeout", "15", operation, id]),
    }?;
    if out.contains("Failed") || out.contains("not available") {
        return Err("Bluetooth request failed. Refresh and retry.".into());
    }
    Ok(if operation == "scan" {
        "Scan complete"
    } else {
        "Bluetooth request sent"
    }
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_valid_devices_have_actions() {
        let a = "Device AA:BB:CC:00:11:22 My Headphones";
        let b = "Device AB:BB:CC:00:11:22 My Mouse";
        let c = "Device AC:BB:CC:00:11:22 My Speaker";
        let rows = device_rows(&format!("{a}\n{b}\n{c}\nDevice --help Other"), b, c);
        assert_eq!(
            rows.iter().map(|r| r.button).collect::<Vec<_>>(),
            ["Pair", "Connect", "Disconnect"]
        );
        assert_eq!(rows[0].title, "My Headphones");
    }
}
