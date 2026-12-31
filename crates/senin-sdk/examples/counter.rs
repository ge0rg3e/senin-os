fn main() -> senin_sdk::Result {
    senin_sdk::run("org.example.Counter", "Counter", 0_u64, |count, ui| {
        ui.heading(format!("Count: {count}"));
        ui.label("Use the mouse or press Tab and Enter.");
        ui.button("Add one", |n| *n += 1);
        ui.button("Reset", |n| *n = 0);
    })
}
