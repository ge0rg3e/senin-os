use super::{rect, Canvas, Clock, Image, Rectangle, Size};
pub(crate) use senin_files::wallpaper::clock::{Options, Photo};
use std::time::Instant;

pub fn draw_lock(photo: &Photo, scene: &mut Canvas, clock: Clock, options: Options) {
    let size = scene.size;
    if let Some((height, pixels)) = photo.layer(
        (size.w, size.h),
        options,
        &clock.time_24h(),
        &clock.login_date(),
        true,
    ) {
        let image = Image::new((size.w, height).into(), pixels);
        scene.overlay(Rectangle::from_size(image.size), &image, 255);
    } else {
        super::dim(scene, size)
    }
}

#[derive(Default)]
pub(crate) struct DesktopClock {
    layer: Option<(Photo, Options, Size, Clock, Image)>,
    animation: Option<Instant>,
    progress: f32,
}
impl DesktopClock {
    pub fn moving(&self) -> bool {
        self.animation.is_some()
    }
    pub fn advance(&mut self, now: Instant, immediate: bool) {
        if let (Some(start), Some((_, o, ..))) = (self.animation, &self.layer) {
            let t = now.saturating_duration_since(start).as_secs_f32() * 1000. / o.speed as f32;
            if immediate || t >= 1. {
                self.animation = None;
                self.progress = 1.;
            } else {
                self.progress = 1. - (1. - t).powi(3);
            }
        }
    }
    pub fn layer(
        &mut self,
        photo: Option<Photo>,
        size: Size,
        clock: Option<Clock>,
        options: Options,
        reduced: bool,
    ) -> Option<(&Image, Rectangle, u8)> {
        let Some((photo, clock)) = photo
            .filter(|p| p.fits((size.w, size.h)) && options.show != 2 && options.mode != 2)
            .zip(clock)
        else {
            *self = Self::default();
            return None;
        };
        let same_style = self
            .layer
            .as_ref()
            .is_some_and(|(p, o, s, ..)| p == &photo && *o == options && *s == size);
        if !same_style || self.layer.as_ref().map(|layer| layer.3) != Some(clock) {
            let (height, pixels) = photo.layer(
                (size.w, size.h),
                options,
                &clock.time_24h(),
                &clock.login_date(),
                false,
            )?;
            self.layer = Some((
                photo,
                options,
                size,
                clock,
                Image::new((size.w, height).into(), pixels),
            ));
            // Time and date refresh the pixels without restarting the entrance.
            if !same_style {
                self.animation = (!reduced && options.motion != 0).then(Instant::now);
                self.progress = if self.moving() { 0. } else { 1. };
            }
        }
        let image = &self.layer.as_ref()?.4;
        let (w, h) = (image.size.w, image.size.h);
        let remaining = 1. - self.progress;
        let bounds = match options.motion {
            2 => rect(0, (remaining * 12.) as i32, w, h),
            3 => {
                let dx = (w as f32 * remaining * 0.02) as i32;
                let dy = (h as f32 * remaining * 0.02) as i32;
                rect(dx, dy, w - 2 * dx, h - 2 * dy)
            }
            _ => Rectangle::from_size(image.size),
        };
        Some((image, bounds, (255. * self.progress) as u8))
    }
}

#[test]
fn desktop_layer_tracks_preferences_and_motion() {
    let mut cache = DesktopClock::default();
    let clock = Clock::now();
    let mut options = Options::default();
    let size = (960, 540).into();
    let (img, _, opacity) = cache
        .layer(Some(Photo::Fuji), size, clock, options, false)
        .unwrap();
    let id = img.id;
    assert_eq!(opacity, 0);
    assert!(cache.moving());
    let start = cache.animation.unwrap();
    cache.advance(start + std::time::Duration::from_millis(799), false);
    assert!(cache.moving());
    cache.advance(start + std::time::Duration::from_millis(800), false);
    assert!(!cache.moving());
    let (img, _, opacity) = cache
        .layer(Some(Photo::Fuji), size, clock, options, false)
        .unwrap();
    assert_eq!(img.id, id);
    assert_eq!(opacity, 255);
    options.font = 6;
    assert_ne!(
        cache
            .layer(Some(Photo::Fuji), size, clock, options, true)
            .unwrap()
            .0
            .id,
        id
    );
    assert!(!cache.moving());
    options.show = 2;
    assert!(cache
        .layer(Some(Photo::Fuji), size, clock, options, true)
        .is_none());
}
#[test]
fn minute_changes_preserve_the_clock_entrance() {
    let mut cache = DesktopClock::default();
    let clock = Clock::now().unwrap();
    let render = |cache: &mut DesktopClock, minute| {
        let (image, bounds, opacity) = cache
            .layer(
                Some(Photo::Fuji),
                (960, 540).into(),
                Some(clock.with_minute(minute)),
                Options::default(),
                false,
            )
            .unwrap();
        (image.id, bounds, opacity)
    };
    render(&mut cache, 8);
    let start = cache.animation.unwrap();
    cache.advance(start + std::time::Duration::from_millis(200), false);
    let (id, bounds, alpha) = render(&mut cache, 8);
    let (next, moved, opacity) = render(&mut cache, 9);
    assert_ne!(id, next);
    assert_eq!((moved, opacity), (bounds, alpha));
    assert_eq!(cache.animation, Some(start));

    cache.advance(start + std::time::Duration::from_secs(1), false);
    let (_, settled, _) = render(&mut cache, 9);
    let (last, bounds, opacity) = render(&mut cache, 10);
    assert_ne!(last, next);
    assert_eq!((bounds, opacity), (settled, 255));
    assert!(!cache.moving());
}

#[test]
fn profiles_match_the_distributed_jpegs() {
    for (name, photo) in [
        ("Fuji", Photo::Fuji),
        ("Lavaredo", Photo::Lavaredo),
        ("Monument", Photo::Monument),
    ] {
        let path = format!("../../distro/common/depth/{name}.jpg");
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(Photo::identify(&bytes), Some(photo.clone()));

        assert!(photo.fits((1920, 1080).into()));
        assert!(!photo.fits((640, 480).into()));
        if let Some(dir) = std::env::var_os("SENIN_DEPTH_PREVIEW") {
            export_preview(
                std::path::Path::new(&path),
                std::path::Path::new(&dir),
                name,
                Options::glass(),
                "09:41",
                "Monday, June 8",
            );
        }
    }
}

#[cfg(test)]
fn export_preview(
    path: &std::path::Path,
    dir: &std::path::Path,
    name: &str,
    options: Options,
    time: &str,
    date: &str,
) {
    let image = crate::shell::load_wallpaper(path).unwrap();
    let mut canvas = Canvas::new((1920, 1080).into());
    canvas.wallpaper(&image);
    let (h, pix) = image
        .depth
        .as_ref()
        .unwrap()
        .layer((1920, 1080), options, time, date, false)
        .unwrap();
    canvas.overlay(rect(0, 0, 1920, h), &Image::new((1920, h).into(), pix), 255);
    let mut pixmap = tiny_skia::Pixmap::new(1920, 1080).unwrap();
    for (dst, pixel) in pixmap.data_mut().chunks_exact_mut(4).zip(canvas.pixels) {
        let [_, r, g, b] = pixel.to_be_bytes();
        dst.copy_from_slice(&[r, g, b, 255]);
    }
    pixmap
        .save_png(dir.join(format!("{name}-clock.png")))
        .unwrap();
}

#[test]
#[ignore = "set SENIN_TEST_PHOTO and SENIN_DEPTH_PREVIEW to inspect a local wallpaper"]
fn custom_wallpaper_at_desktop_resolution() {
    let path = std::env::var_os("SENIN_TEST_PHOTO").unwrap();
    let dir = std::env::var_os("SENIN_DEPTH_PREVIEW").unwrap();
    let options = Options {
        mode: 0,
        show: 0,
        ..Options::load()
    };
    export_preview(
        std::path::Path::new(&path),
        std::path::Path::new(&dir),
        "custom",
        options,
        "21:07",
        "Thursday, December 31",
    );
}
