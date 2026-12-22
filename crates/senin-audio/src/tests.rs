use super::*;
use serde_json::json;

fn stream(id: u32, name: &str, linear: f64, muted: bool) -> Value {
    json!({"id":id, "type":"PipeWire:Interface:Node",
          "info":{"props":{"application.name":name,"media.class":"Stream/Output/Audio"},
            "params":{"Props":[{"channelVolumes":[0.,linear],"mute":muted}]}}})
}

#[test]
fn only_playback_is_grouped_with_cubic_volume() {
    let mut capture = stream(9, "Microphone", 1., false);
    capture["info"]["props"]["media.class"] = json!("Stream/Input/Audio");
    let graph = [
        capture,
        stream(12, "Brave Browser", 0.125, true),
        stream(13, "Brave", 0.027, false),
        stream(14, "discord", 0.512, true),
    ];
    let apps = parse(&serde_json::to_vec(&graph).unwrap()).unwrap().apps;
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[0].name, "Brave");
    assert_eq!(apps[0].nodes, [12, 13]);
    assert_eq!(apps[0].volume, 50);
    assert!(!apps[0].muted);
    assert_eq!(apps[1].volume, 80);
    assert!(apps[1].muted);
}

#[test]
fn queued_drag_updates_keep_the_other_apps_and_mute_state() {
    let graph = [stream(1, "Music", 1., false), stream(2, "Media", 1., false)];
    let mut mixer = Mixer {
        apps: parse(&serde_json::to_vec(&graph).unwrap()).unwrap().apps,
        ..Default::default()
    };
    mixer.change("Music", Setting::Volume(10));
    mixer.change("Media", Setting::Volume(83));
    mixer.change("Music", Setting::Muted(true));
    mixer.change("Music", Setting::Volume(45));
    mixer.change("Closed", Setting::Volume(11));
    assert_eq!(mixer.pending.len(), 3);
    assert!(mixer.find("Music").unwrap().muted);
    assert_eq!(mixer.find("Music").unwrap().volume, 45);
    assert_eq!(mixer.find("Media").unwrap().volume, 83);
}

#[test]
fn selects_each_direction_independently_and_rejects_recycled_nodes() {
    fn device(id: u32, serial: u32, class: &str, name: &str) -> Value {
        json!({"id":id, "type":"PipeWire:Interface:Node",
          "info":{"props":{"node.name":name,"node.description":name,"object.serial":serial,"media.class":class},
            "params":{"Props":[{"channelVolumes":[0.125,0.125],"mute":false}],"Format":[{"rate":48000}]}}})
    }
    let graph = [
        device(1, 21, "Audio/Sink", "usb-headphones"),
        device(2, 22, "Audio/Sink", "hdmi-tv"),
        device(3, 23, "Audio/Source", "usb-mic"),
        json!({"type":"PipeWire:Interface:Metadata","metadata":[
            {"subject":0,"key":"default.audio.source","value":{"name":"usb-mic"}},
            {"subject":0,"key":"default.audio.sink","value":{"name":"usb-headphones"}},
            {"subject":0,"key":"default.configured.audio.sink","value":{"name":"hdmi-tv"}}
        ]}),
    ];
    let mut mixer = Mixer::with_devices();
    mixer.devices = parse(&serde_json::to_vec(&graph).unwrap()).unwrap().devices;
    let output = mixer.current(Direction::Output).unwrap();
    assert_eq!(output.detail, "USB · Stereo · 48 kHz");
    assert_eq!(output.id, Id::Node(21));
    mixer.set(Id::Node(22), Setting::Default);
    assert_eq!(mixer.current(Direction::Output).unwrap().name, "hdmi-tv");
    assert_eq!(mixer.current(Direction::Input).unwrap().name, "usb-mic");
    let new_graph = [device(2, 39, "Audio/Sink", "new-speakers")];
    mixer.devices = parse(&serde_json::to_vec(&new_graph).unwrap())
        .unwrap()
        .devices;
    assert!(mixer.channel(mixer.pending[0].0).is_none());
    mixer.set(Id::Node(22), Setting::Volume(77));
    assert_eq!(mixer.pending.len(), 1);
    assert_eq!(mixer.devices[0].volume, 50);
}

#[test]
fn alsa_fallback_keeps_the_capture_switch_and_level() {
    let mic = alsa(Direction::Input, "Front Left: Capture 16 [53%] [0dB] [off]").unwrap();
    assert!(mic.muted);
    assert_eq!(mic.volume, 53);
    let output = alsa(Direction::Output, "Mono: Playback 64 [100%] [on]").unwrap();
    assert!(!output.muted);
    assert_eq!(output.volume, 100);
    assert!(alsa(Direction::Input, "device unavailable").is_none());
}
