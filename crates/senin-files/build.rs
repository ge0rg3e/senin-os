use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg,
};
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

fn main() {
    let source = Path::new("../../icons/conflux");
    println!("cargo:rerun-if-changed={}", source.display());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut options = usvg::Options::default();
    // The upstream PNG badge contains live text. Use the desktop's build font.
    let font = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";
    println!("cargo:rerun-if-changed={font}");
    options
        .fontdb_mut()
        .load_font_data(fs::read(font).expect("install fonts-dejavu-core"));
    options.fontdb_mut().set_sans_serif_family("DejaVu Sans");
    options.font_family = "DejaVu Sans".into();
    let mut names = BTreeMap::new();
    for category in ["mimes", "places"] {
        let dir = source.join(category).canonicalize().unwrap();
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_stem().unwrap().to_str().unwrap();
            // Skip alternate folder palettes and non-icon files.
            if path.extension().is_none_or(|ext| ext != "svg") {
                continue;
            }
            if category == "places"
                && name != "folder"
                && !name.starts_with("folder-")
                && !name.starts_with("user-")
            {
                continue;
            }
            let target = path.canonicalize().unwrap();
            assert!(target.starts_with(&dir));
            names.insert(format!("{category}/{name}"), target);
        }
    }
    // Resolve symlinks before rendering so aliases share one set of rasters.
    let mut ids = BTreeMap::new();
    let mut table = String::from("static NAMES: &[(&str, usize)] = &[\n");
    let mut images = String::new();
    for (name, path) in names {
        let next = ids.len();
        let id = *ids.entry(path.clone()).or_insert_with(|| {
            let mut svg = fs::read_to_string(&path).unwrap();
            // Keep the original SVGs intact. Tone down the cyan folder gradient
            // and its white paper strip, especially visible in dense lists.
            if name.starts_with("places/") && svg.contains("#88ccf2") {
                svg = svg
                    .replace("#88ccf2", "#68aff0")
                    .replace("#67b1de", "#4588ce")
                    .replace("#7cc1ea", "#5193d5")
                    .replace("#56a1d3", "#326eaf")
                    .replace("fill=\"#fff\"", "fill=\"#b8d7f4\"");
            }
            if svg.contains("<text ") {
                svg = svg.replace("'Droid Sans'", "DejaVu Sans");
            }
            let tree = usvg::Tree::from_str(&svg, &options)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let size = tree.size();
            images.push_str("[");
            for side in [24, 32, 40, 48, 64] {
                let scale = side as f32 / size.width().max(size.height());
                let x = (side as f32 - size.width() * scale) / 2.;
                let y = (side as f32 - size.height() * scale) / 2.;
                let mut pixmap = Pixmap::new(side, side).unwrap();
                resvg::render(
                    &tree,
                    Transform::from_scale(scale, scale).post_translate(x, y),
                    &mut pixmap.as_mut(),
                );
                assert!(
                    pixmap.pixels().iter().any(|p| p.alpha() > 0),
                    "empty icon {}",
                    path.display()
                );
                // Compress near-white paper highlights without dimming saturated badges.
                if name.starts_with("mimes/") {
                    for pixel in pixmap.data_mut().chunks_exact_mut(4) {
                        let neutral = pixel[0].min(pixel[1]).min(pixel[2]);
                        let reduction = neutral.saturating_sub(pixel[3] / 2) / 4;
                        for channel in &mut pixel[..3] {
                            *channel -= reduction;
                        }
                    }
                }
                let file = format!("{next}-{side}.png");
                pixmap.save_png(out.join(&file)).unwrap();
                images.push_str(&format!("include_bytes!({file:?}),"));
            }
            images.push_str("],\n");
            next
        });
        table.push_str(&format!("({name:?}, {id}),\n"));
    }
    table.push_str(&format!(
        "];\nstatic IMAGES: [[&[u8];5];{}] = [\n{images}];\n",
        ids.len()
    ));
    fs::write(out.join("conflux.rs"), table).unwrap();
}
