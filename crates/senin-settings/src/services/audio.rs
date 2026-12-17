use super::{run, Action, Result, Row};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Device {
    PipeWire(&'static str),
    Alsa(&'static str),
}

fn parse_alsa(info: &str) -> Option<(u16, bool)> {
    let percent = info
        .split('[')
        .find_map(|s| s.split_once("%]")?.0.parse().ok())?;
    Some((percent, info.contains("[off]")))
}

fn read(target: &'static str, mixer: &'static str) -> Option<(Device, u16, bool)> {
    if let Ok(info) = run("/usr/bin/wpctl", &["get-volume", target]) {
        let volume = info.split_whitespace().nth(1)?.parse::<f32>().ok()?;
        return Some((
            Device::PipeWire(target),
            (volume * 100.).round() as u16,
            info.contains("[MUTED]"),
        ));
    }
    let (percent, muted) = parse_alsa(&run("/usr/bin/amixer", &["sget", mixer]).ok()?)?;
    Some((Device::Alsa(mixer), percent, muted))
}

pub(super) fn list() -> Vec<Row> {
    let mut rows = Vec::new();
    for (name, target, mixer) in [
        ("Speakers", "@DEFAULT_AUDIO_SINK@", "Master"),
        ("Microphone", "@DEFAULT_AUDIO_SOURCE@", "Capture"),
    ] {
        let Some((device, percent, muted)) = read(target, mixer) else {
            continue;
        };
        let toggle = match device {
            Device::Alsa("Capture") if muted => "cap",
            Device::Alsa("Capture") => "nocap",
            _ => "toggle",
        };
        rows.push(Row {
            title: name.into(),
            detail: if muted { "Muted" } else { "Active" }.into(),
            button: if muted { "Unmute" } else { "Mute" },
            action: Action::Audio(device, toggle, percent),
        });
    }
    rows
}

pub(super) fn apply(device: Device, op: &str) -> Result<String> {
    match device {
        Device::Alsa(mixer) => run("/usr/bin/amixer", &["sset", mixer, op]),
        Device::PipeWire(target) if op == "toggle" => {
            run("/usr/bin/wpctl", &["set-mute", target, op])
        }
        Device::PipeWire(target) => run(
            "/usr/bin/wpctl",
            &["set-volume", "--limit", "1.0", target, op],
        ),
    }?;
    Ok("Volume updated".into())
}

#[test]
fn reads_volume_and_capture_switch() {
    assert_eq!(
        parse_alsa("Front Left: Capture 16 [53%] [0dB] [off]"),
        Some((53, true))
    );
    assert_eq!(
        parse_alsa("Mono: Playback 64 [100%] [on]"),
        Some((100, false))
    );
    assert_eq!(parse_alsa("device unavailable"), None);
}
