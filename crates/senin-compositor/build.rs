use std::{env, fs, path::PathBuf};

#[path = "src/icon_image.rs"]
mod icon_image;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let workspace = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join("../..");
    let output = PathBuf::from(env::var("OUT_DIR")?);
    for (name, destination, size) in [
        ("logo", "logo", 20),
        ("senin-files", "files", 40),
        ("senin-terminal", "terminal", 40),
        ("senin-editor", "editor", 40),
        ("senin-media", "media", 40),
        ("senin-settings", "settings", 40),
        ("senin-software", "software", 40),
        ("senin-task-manager", "task-manager", 40),
        ("senin-calendar", "calendar", 40),
        ("senin-calculator", "calculator", 40),
    ] {
        let path = workspace.join("icons").join(format!("{name}.png"));
        println!("cargo:rerun-if-changed={}", path.display());
        let bytes = icon_image::from_png(&fs::read(path)?, size)?;
        fs::write(output.join(format!("{destination}.bgra")), bytes)?;
    }
    Ok(())
}
