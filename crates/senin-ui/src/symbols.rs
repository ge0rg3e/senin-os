use crate::{Area, Canvas, HOVER, MUTED, TEAL, TEXT};
use tiny_skia::{LineCap, LineJoin, PathBuilder, Stroke, Transform};
impl Canvas<'_> {
    pub fn symbol(&mut self, area: Area, name: &str, color: u32) {
        let size = area.w.min(area.h).min(21.);
        self.icon(
            area.x + area.w / 2.,
            area.y + area.h / 2.,
            size,
            name,
            color,
        );
    }

    pub fn avatar(&mut self, area: Area, color: u32) {
        let tint = crate::paint_alpha(self.ink(color), 38);
        self.draw_avatar(area, color, &tint, 0.58);
    }

    /// The compositor mixes this dark base with the blurred wallpaper.
    pub fn frosted_avatar(&mut self, area: Area, color: u32) {
        use tiny_skia::{Color, GradientStop, LinearGradient, Paint, Point, SpreadMode};
        let Some(shader) = LinearGradient::new(
            Point::from_xy(area.x, area.y),
            Point::from_xy(area.x, area.y + area.h),
            vec![
                GradientStop::new(0., Color::from_rgba8(50, 52, 62, 255)),
                GradientStop::new(1., Color::from_rgba8(25, 26, 34, 255)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) else {
            return;
        };
        self.draw_avatar(
            area,
            color,
            &Paint {
                shader,
                ..Paint::default()
            },
            0.5,
        );
    }

    fn draw_avatar(
        &mut self,
        area: Area,
        color: u32,
        background: &tiny_skia::Paint<'_>,
        proportion: f32,
    ) {
        let side = area.w.min(area.h);
        let x = area.x + area.w * 0.5;
        let y = area.y + area.h * 0.5;
        let Some(circle) = PathBuilder::from_circle(x, y, (side - 1.) * 0.5) else {
            return;
        };
        let transform = Transform::from_scale(self.scale, self.scale);
        let ink = self.ink(color);
        self.pixels.fill_path(
            &circle,
            background,
            tiny_skia::FillRule::Winding,
            transform,
            None,
        );
        self.pixels.stroke_path(
            &circle,
            &crate::paint_alpha(ink, 45),
            &Stroke::default(),
            transform,
            None,
        );

        // Center the 256-unit silhouette within the circle.
        let mut path = PathBuilder::new();
        path.push_circle(128., 57.25, 57.25);
        path.move_to(27., 229.);
        path.cubic_to(27., 173.2, 72.2, 128., 128., 128.);
        path.cubic_to(183.8, 128., 229., 173.2, 229., 229.);
        path.cubic_to(229., 243.9, 216.9, 256., 202., 256.);
        path.line_to(54., 256.);
        path.cubic_to(39.1, 256., 27., 243.9, 27., 229.);
        path.close();

        let glyph = side * proportion;
        let scale = self.scale * glyph / 256.;
        self.pixels.fill_path(
            &path.finish().unwrap(),
            &crate::paint(ink),
            tiny_skia::FillRule::Winding,
            Transform::from_scale(scale, scale)
                .post_translate(self.scale * (x - glyph / 2.), self.scale * (y - glyph / 2.)),
            None,
        );
    }

    pub fn audio_icon(&mut self, x: f32, y: f32, size: f32, mic: bool, muted: bool, color: u32) {
        let name = match (mic, muted) {
            (true, true) => "mic-off",
            (true, false) => "mic",
            (false, true) => "vol-off",
            (false, false) => "vol",
        };
        self.icon(x, y, size, name, color);
    }
    pub fn icon(&mut self, x: f32, y: f32, size: f32, name: &str, color: u32) {
        let mut p = PathBuilder::new();
        match name {
            "eye" | "eye-off" => {
                p.move_to(2., 12.);
                p.cubic_to(8., 2., 16., 2., 22., 12.);
                p.cubic_to(16., 22., 8., 22., 2., 12.);
                p.close();
                p.push_circle(12., 12., 3.);
                if name == "eye-off" {
                    p.move_to(4., 3.);
                    p.line_to(20., 21.);
                }
            }
            "arrow-right" => {
                p.move_to(3., 12.);
                p.line_to(21., 12.);
                p.move_to(13., 4.);
                p.line_to(21., 12.);
                p.line_to(13., 20.);
            }
            "chevdown" => {
                p.move_to(6., 9.);
                p.line_to(12., 15.);
                p.line_to(18., 9.);
            }
            "chevup" => {
                p.move_to(6., 15.);
                p.line_to(12., 9.);
                p.line_to(18., 15.);
            }
            "cut" => {
                p.push_circle(6., 6., 3.);
                p.push_circle(6., 18., 3.);
                p.move_to(8., 8.);
                p.line_to(20., 20.);
                p.move_to(8., 16.);
                p.line_to(20., 4.);
            }
            "rename" => {
                p.move_to(4., 16.);
                p.line_to(16., 4.);
                p.line_to(20., 8.);
                p.line_to(8., 20.);
                p.line_to(4., 20.);
                p.close();
                p.move_to(13., 20.);
                p.line_to(21., 20.);
            }
            "pin" => {
                p.move_to(9., 3.);
                p.line_to(15., 3.);
                p.line_to(15., 10.);
                p.line_to(19., 14.);
                p.line_to(5., 14.);
                p.line_to(9., 10.);
                p.close();
                p.move_to(12., 14.);
                p.line_to(12., 21.);
            }
            "print" => {
                p.move_to(6., 8.);
                p.line_to(6., 3.);
                p.line_to(18., 3.);
                p.line_to(18., 8.);
                p.move_to(6., 17.);
                p.line_to(3., 17.);
                p.line_to(3., 8.);
                p.line_to(21., 8.);
                p.line_to(21., 17.);
                p.line_to(18., 17.);
                p.move_to(6., 13.);
                p.line_to(18., 13.);
                p.line_to(18., 21.);
                p.line_to(6., 21.);
                p.close();
            }
            "paste" => {
                p.move_to(8., 5.);
                p.line_to(5., 5.);
                p.line_to(5., 21.);
                p.line_to(19., 21.);
                p.line_to(19., 5.);
                p.line_to(16., 5.);
                p.move_to(8., 3.);
                p.line_to(16., 3.);
                p.line_to(16., 8.);
                p.line_to(8., 8.);
                p.close();
            }
            "mic" | "mic-off" => {
                p.move_to(9., 6.);
                p.cubic_to(9., 2., 15., 2., 15., 6.);
                p.line_to(15., 11.);
                p.cubic_to(15., 15., 9., 15., 9., 11.);
                p.close();
                p.move_to(5., 11.);
                p.cubic_to(5., 20., 19., 20., 19., 11.);
                p.move_to(12., 18.);
                p.line_to(12., 22.);
                if name == "mic-off" {
                    p.move_to(3., 3.);
                    p.line_to(21., 21.);
                }
            }
            "wifi" => {
                for (inset, y) in [(2., 9.), (5., 13.), (8., 17.)] {
                    p.move_to(inset, y);
                    p.quad_to(12., y - (12. - inset), 24. - inset, y);
                }
                p.push_circle(12., 20., 0.6);
            }
            "lock" => {
                p.move_to(5., 10.);
                p.line_to(19., 10.);
                p.line_to(19., 21.);
                p.line_to(5., 21.);
                p.close();
                p.move_to(8., 10.);
                p.line_to(8., 7.);
                p.cubic_to(8., 1., 16., 1., 16., 7.);
                p.line_to(16., 10.);
            }
            "home" => {
                p.move_to(3.0, 10.0);
                p.line_to(12.0, 3.0);
                p.line_to(21.0, 10.0);
                p.line_to(21.0, 21.0);
                p.line_to(15.0, 21.0);
                p.line_to(15.0, 14.0);
                p.line_to(9.0, 14.0);
                p.line_to(9.0, 21.0);
                p.line_to(3.0, 21.0);
                p.line_to(3.0, 10.0);
                p.close();
            }
            "desk" => {
                p.move_to(2.0, 4.0);
                p.line_to(22.0, 4.0);
                p.line_to(22.0, 18.0);
                p.line_to(2.0, 18.0);
                p.line_to(2.0, 4.0);
                p.close();
                p.move_to(8.0, 21.0);
                p.line_to(16.0, 21.0);
                p.move_to(12.0, 18.0);
                p.line_to(12.0, 21.0);
            }
            "doc" => {
                p.move_to(5.0, 2.0);
                p.line_to(14.0, 2.0);
                p.line_to(19.0, 7.0);
                p.line_to(19.0, 22.0);
                p.line_to(5.0, 22.0);
                p.line_to(5.0, 2.0);
                p.close();
                p.move_to(14.0, 2.0);
                p.line_to(14.0, 7.0);
                p.line_to(19.0, 7.0);
                p.move_to(9.0, 12.0);
                p.line_to(15.0, 12.0);
                p.move_to(9.0, 16.0);
                p.line_to(15.0, 16.0);
            }
            "down" => {
                p.move_to(12.0, 3.0);
                p.line_to(12.0, 16.0);
                p.move_to(7.0, 11.0);
                p.line_to(12.0, 16.0);
                p.line_to(17.0, 11.0);
                p.move_to(4.0, 17.0);
                p.line_to(4.0, 21.0);
                p.line_to(20.0, 21.0);
                p.line_to(20.0, 17.0);
            }
            "photo" => {
                p.move_to(3.0, 4.0);
                p.line_to(21.0, 4.0);
                p.line_to(21.0, 20.0);
                p.line_to(3.0, 20.0);
                p.line_to(3.0, 4.0);
                p.close();
                p.move_to(3.0, 17.0);
                p.line_to(9.0, 11.0);
                p.line_to(14.0, 16.0);
                p.line_to(17.0, 13.0);
                p.line_to(21.0, 17.0);
                p.move_to(15.0, 8.0);
                p.line_to(16.0, 8.0);
                p.line_to(16.0, 9.0);
                p.line_to(15.0, 9.0);
                p.line_to(15.0, 8.0);
                p.close();
            }
            "music" => {
                p.move_to(9.0, 17.0);
                p.line_to(9.0, 6.0);
                p.line_to(20.0, 3.0);
                p.line_to(20.0, 14.0);
                p.move_to(9.0, 17.0);
                p.cubic_to(9.0, 18.657, 7.657, 20.0, 6.0, 20.0);
                p.cubic_to(4.343, 20.0, 3.0, 18.657, 3.0, 17.0);
                p.cubic_to(3.0, 15.343, 4.343, 14.0, 6.0, 14.0);
                p.line_to(9.0, 14.0);
                p.move_to(20.0, 14.0);
                p.cubic_to(20.0, 15.657, 18.657, 17.0, 17.0, 17.0);
                p.cubic_to(15.343, 17.0, 14.0, 15.657, 14.0, 14.0);
                p.cubic_to(14.0, 12.343, 15.343, 11.0, 17.0, 11.0);
                p.line_to(20.0, 11.0);
            }
            "film" => {
                p.move_to(3.0, 5.0);
                p.line_to(21.0, 5.0);
                p.line_to(21.0, 19.0);
                p.line_to(3.0, 19.0);
                p.line_to(3.0, 5.0);
                p.close();
                p.move_to(10.0, 9.0);
                p.line_to(15.0, 12.0);
                p.line_to(10.0, 15.0);
                p.line_to(10.0, 9.0);
                p.close();
            }
            "disk" => {
                p.move_to(3.0, 14.0);
                p.line_to(6.0, 5.0);
                p.line_to(18.0, 5.0);
                p.line_to(21.0, 14.0);
                p.line_to(21.0, 19.0);
                p.line_to(3.0, 19.0);
                p.line_to(3.0, 14.0);
                p.close();
                p.move_to(3.0, 14.0);
                p.line_to(21.0, 14.0);
                p.move_to(16.0, 16.5);
                p.line_to(18.0, 16.5);
            }
            "trash" => {
                p.move_to(3.0, 6.0);
                p.line_to(21.0, 6.0);
                p.move_to(9.0, 6.0);
                p.line_to(9.0, 3.0);
                p.line_to(15.0, 3.0);
                p.line_to(15.0, 6.0);
                p.move_to(6.0, 6.0);
                p.line_to(7.0, 21.0);
                p.line_to(17.0, 21.0);
                p.line_to(18.0, 6.0);
                p.move_to(10.0, 10.0);
                p.line_to(10.0, 17.0);
                p.move_to(14.0, 10.0);
                p.line_to(14.0, 17.0);
            }
            "folder" => {
                p.move_to(2.0, 5.0);
                p.line_to(10.0, 5.0);
                p.line_to(12.0, 7.0);
                p.line_to(22.0, 7.0);
                p.line_to(22.0, 20.0);
                p.line_to(2.0, 20.0);
                p.line_to(2.0, 5.0);
                p.close();
                p.move_to(2.0, 10.0);
                p.line_to(22.0, 10.0);
            }
            "activity" => {
                p.move_to(2., 12.);
                p.line_to(6., 12.);
                p.line_to(9., 4.);
                p.line_to(14., 20.);
                p.line_to(17., 12.);
                p.line_to(22., 12.);
            }
            "sliders" => {
                p.move_to(3.0, 7.0);
                p.line_to(7.0, 7.0);
                p.move_to(11.0, 7.0);
                p.line_to(21.0, 7.0);
                p.move_to(3.0, 17.0);
                p.line_to(14.0, 17.0);
                p.move_to(18.0, 17.0);
                p.line_to(21.0, 17.0);
                p.move_to(7.0, 5.0);
                p.line_to(11.0, 5.0);
                p.line_to(11.0, 9.0);
                p.line_to(7.0, 9.0);
                p.line_to(7.0, 5.0);
                p.close();
                p.move_to(14.0, 15.0);
                p.line_to(18.0, 15.0);
                p.line_to(18.0, 19.0);
                p.line_to(14.0, 19.0);
                p.line_to(14.0, 15.0);
                p.close();
            }
            "sun" => {
                p.move_to(17.0, 12.0);
                p.cubic_to(17.0, 14.761, 14.761, 17.0, 12.0, 17.0);
                p.cubic_to(9.239, 17.0, 7.0, 14.761, 7.0, 12.0);
                p.cubic_to(7.0, 9.239, 9.239, 7.0, 12.0, 7.0);
                p.cubic_to(14.761, 7.0, 17.0, 9.239, 17.0, 12.0);
                p.move_to(12.0, 2.0);
                p.line_to(12.0, 4.0);
                p.move_to(12.0, 20.0);
                p.line_to(12.0, 22.0);
                p.move_to(2.0, 12.0);
                p.line_to(4.0, 12.0);
                p.move_to(20.0, 12.0);
                p.line_to(22.0, 12.0);
                p.move_to(5.0, 5.0);
                p.line_to(6.0, 6.0);
                p.move_to(18.0, 18.0);
                p.line_to(19.0, 19.0);
                p.move_to(5.0, 19.0);
                p.line_to(6.0, 18.0);
                p.move_to(18.0, 6.0);
                p.line_to(19.0, 5.0);
            }
            "moon" => {
                p.move_to(20.0, 15.0);
                p.cubic_to(18.418, 18.87, 14.379, 21.142, 10.25, 20.483);
                p.cubic_to(6.121, 19.824, 2.99, 16.408, 2.692, 12.237);
                p.cubic_to(2.394, 8.067, 5.007, 4.24, 9.0, 3.0);
                p.cubic_to(7.682, 6.224, 8.343, 9.919, 10.697, 12.486);
                p.cubic_to(13.05, 15.054, 16.674, 16.033, 20.0, 15.0);
                p.close();
            }
            "look" => {
                p.move_to(21.0, 12.0);
                p.cubic_to(21.0, 16.971, 16.971, 21.0, 12.0, 21.0);
                p.cubic_to(7.029, 21.0, 3.0, 16.971, 3.0, 12.0);
                p.cubic_to(3.0, 7.029, 7.029, 3.0, 12.0, 3.0);
                p.cubic_to(16.971, 3.0, 21.0, 7.029, 21.0, 12.0);
                p.move_to(12.0, 3.0);
                p.line_to(12.0, 21.0);
                p.cubic_to(16.971, 21.0, 21.0, 16.971, 21.0, 12.0);
                p.cubic_to(21.0, 7.029, 16.971, 3.0, 12.0, 3.0);
            }
            "keys" => {
                p.move_to(2.0, 5.0);
                p.line_to(22.0, 5.0);
                p.line_to(22.0, 19.0);
                p.line_to(2.0, 19.0);
                p.line_to(2.0, 5.0);
                p.close();
                p.move_to(6.0, 9.0);
                p.line_to(7.0, 9.0);
                p.move_to(11.0, 9.0);
                p.line_to(12.0, 9.0);
                p.move_to(16.0, 9.0);
                p.line_to(17.0, 9.0);
                p.move_to(6.0, 12.0);
                p.line_to(7.0, 12.0);
                p.move_to(11.0, 12.0);
                p.line_to(12.0, 12.0);
                p.move_to(16.0, 12.0);
                p.line_to(17.0, 12.0);
                p.move_to(8.0, 15.0);
                p.line_to(16.0, 15.0);
            }
            "blue" => {
                p.move_to(5.0, 6.0);
                p.line_to(17.0, 17.0);
                p.line_to(11.0, 22.0);
                p.line_to(11.0, 2.0);
                p.line_to(17.0, 7.0);
                p.line_to(5.0, 18.0);
            }
            "time" => {
                p.move_to(21.0, 12.0);
                p.cubic_to(21.0, 16.971, 16.971, 21.0, 12.0, 21.0);
                p.cubic_to(7.029, 21.0, 3.0, 16.971, 3.0, 12.0);
                p.cubic_to(3.0, 7.029, 7.029, 3.0, 12.0, 3.0);
                p.cubic_to(16.971, 3.0, 21.0, 7.029, 21.0, 12.0);
                p.move_to(12.0, 6.0);
                p.line_to(12.0, 12.0);
                p.line_to(16.0, 14.0);
            }
            "user" => {
                p.move_to(16.0, 8.0);
                p.cubic_to(16.0, 10.209, 14.209, 12.0, 12.0, 12.0);
                p.cubic_to(9.791, 12.0, 8.0, 10.209, 8.0, 8.0);
                p.cubic_to(8.0, 5.791, 9.791, 4.0, 12.0, 4.0);
                p.cubic_to(14.209, 4.0, 16.0, 5.791, 16.0, 8.0);
                p.move_to(4.0, 21.0);
                p.quad_to(4.0, 14.0, 12.0, 14.0);
                p.quad_to(20.0, 14.0, 20.0, 21.0);
            }
            "updates" => {
                p.move_to(20., 9.);
                p.cubic_to(17., -1., 3., 3., 4., 13.);
                p.cubic_to(5., 21., 16., 23., 20., 16.);
                p.move_to(20., 4.);
                p.line_to(20., 9.);
                p.line_to(15., 9.);
            }
            "notebook" => {
                p.move_to(4., 3.);
                p.line_to(20., 3.);
                p.line_to(20., 21.);
                p.line_to(4., 21.);
                p.close();
                for (y, end) in [(8., 16.), (12., 16.), (16., 12.)] {
                    p.move_to(8., y);
                    p.line_to(end, y);
                }
            }
            "package" => {
                p.move_to(3., 7.);
                for (x, y) in [(12., 2.), (21., 7.), (21., 17.), (12., 22.), (3., 17.)] {
                    p.line_to(x, y);
                }
                p.close();
                p.move_to(3., 7.);
                p.line_to(12., 12.);
                p.line_to(21., 7.);
                p.move_to(12., 12.);
                p.line_to(12., 22.);
            }
            "globe" => {
                p.push_circle(12., 12., 10.);
                p.move_to(2., 12.);
                p.line_to(22., 12.);
                p.move_to(12., 2.);
                p.quad_to(3., 12., 12., 22.);
                p.quad_to(21., 12., 12., 2.);
            }
            "code" => {
                p.move_to(7., 6.);
                p.line_to(1., 12.);
                p.line_to(7., 18.);
                p.move_to(17., 6.);
                p.line_to(23., 12.);
                p.line_to(17., 18.);
                p.move_to(14., 3.);
                p.line_to(10., 21.);
            }
            "case" => {
                p.move_to(3., 8.);
                p.line_to(21., 8.);
                p.line_to(21., 21.);
                p.line_to(3., 21.);
                p.close();
                p.move_to(8., 8.);
                p.line_to(8., 4.);
                p.line_to(16., 4.);
                p.line_to(16., 8.);
                p.move_to(3., 13.);
                p.line_to(21., 13.);
                p.move_to(12., 12.);
                p.line_to(12., 15.);
            }
            "apps" => {
                p.move_to(3.0, 3.0);
                p.line_to(10.0, 3.0);
                p.line_to(10.0, 10.0);
                p.line_to(3.0, 10.0);
                p.line_to(3.0, 3.0);
                p.close();
                p.move_to(14.0, 3.0);
                p.line_to(21.0, 3.0);
                p.line_to(21.0, 10.0);
                p.line_to(14.0, 10.0);
                p.line_to(14.0, 3.0);
                p.close();
                p.move_to(3.0, 14.0);
                p.line_to(10.0, 14.0);
                p.line_to(10.0, 21.0);
                p.line_to(3.0, 21.0);
                p.line_to(3.0, 14.0);
                p.close();
                p.move_to(14.0, 14.0);
                p.line_to(21.0, 14.0);
                p.line_to(21.0, 21.0);
                p.line_to(14.0, 21.0);
                p.line_to(14.0, 14.0);
                p.close();
            }
            "left" => {
                p.move_to(15.0, 5.0);
                p.line_to(8.0, 12.0);
                p.line_to(15.0, 19.0);
            }
            "right" => {
                p.move_to(9.0, 5.0);
                p.line_to(16.0, 12.0);
                p.line_to(9.0, 19.0);
            }
            "up" => {
                p.move_to(12.0, 20.0);
                p.line_to(12.0, 4.0);
                p.move_to(5.0, 11.0);
                p.line_to(12.0, 4.0);
                p.line_to(19.0, 11.0);
            }
            "search" => {
                p.move_to(17.0, 10.0);
                p.cubic_to(17.0, 13.866, 13.866, 17.0, 10.0, 17.0);
                p.cubic_to(6.134, 17.0, 3.0, 13.866, 3.0, 10.0);
                p.cubic_to(3.0, 6.134, 6.134, 3.0, 10.0, 3.0);
                p.cubic_to(13.866, 3.0, 17.0, 6.134, 17.0, 10.0);
                p.move_to(15.0, 15.0);
                p.line_to(21.0, 21.0);
            }
            "minus" => {
                p.move_to(5.0, 12.0);
                p.line_to(19.0, 12.0);
            }
            "max" => {
                p.move_to(5.0, 5.0);
                p.line_to(19.0, 5.0);
                p.line_to(19.0, 19.0);
                p.line_to(5.0, 19.0);
                p.line_to(5.0, 5.0);
                p.close();
            }
            "close" => {
                p.move_to(5.0, 5.0);
                p.line_to(19.0, 19.0);
                p.move_to(5.0, 19.0);
                p.line_to(19.0, 5.0);
            }
            "vol" | "vol-off" => {
                p.move_to(3.0, 9.0);
                p.line_to(7.0, 9.0);
                p.line_to(12.0, 5.0);
                p.line_to(12.0, 19.0);
                p.line_to(7.0, 15.0);
                p.line_to(3.0, 15.0);
                p.line_to(3.0, 9.0);
                p.close();
                if name == "vol-off" {
                    p.move_to(16., 9.5);
                    p.line_to(21., 14.5);
                    p.move_to(21., 9.5);
                    p.line_to(16., 14.5);
                } else {
                    p.move_to(16.0, 9.0);
                    p.quad_to(19.0, 12.0, 16.0, 15.0);
                    p.move_to(19.0, 6.0);
                    p.quad_to(24.0, 12.0, 19.0, 18.0);
                }
            }
            "list" => {
                p.move_to(3.0, 6.0);
                p.line_to(21.0, 6.0);
                p.move_to(3.0, 12.0);
                p.line_to(21.0, 12.0);
                p.move_to(3.0, 18.0);
                p.line_to(21.0, 18.0);
            }
            "term" => {
                p.move_to(4.0, 5.0);
                p.line_to(11.0, 12.0);
                p.line_to(4.0, 19.0);
                p.move_to(13.0, 19.0);
                p.line_to(21.0, 19.0);
            }
            "save" => {
                p.move_to(4.0, 3.0);
                p.line_to(17.0, 3.0);
                p.line_to(21.0, 7.0);
                p.line_to(21.0, 21.0);
                p.line_to(3.0, 21.0);
                p.line_to(3.0, 3.0);
                p.line_to(4.0, 3.0);
                p.close();
                p.move_to(8.0, 3.0);
                p.line_to(8.0, 10.0);
                p.line_to(16.0, 10.0);
                p.line_to(16.0, 3.0);
                p.move_to(7.0, 21.0);
                p.line_to(7.0, 14.0);
                p.line_to(17.0, 14.0);
                p.line_to(17.0, 21.0);
            }
            "copy" => {
                p.move_to(9.0, 8.0);
                p.line_to(21.0, 8.0);
                p.line_to(21.0, 21.0);
                p.line_to(9.0, 21.0);
                p.line_to(9.0, 8.0);
                p.close();
                p.move_to(15.0, 5.0);
                p.line_to(15.0, 3.0);
                p.line_to(3.0, 3.0);
                p.line_to(3.0, 15.0);
                p.line_to(6.0, 15.0);
            }
            "expand" => {
                p.move_to(3.0, 9.0);
                p.line_to(3.0, 3.0);
                p.line_to(9.0, 3.0);
                p.move_to(15.0, 3.0);
                p.line_to(21.0, 3.0);
                p.line_to(21.0, 9.0);
                p.move_to(21.0, 15.0);
                p.line_to(21.0, 21.0);
                p.line_to(15.0, 21.0);
                p.move_to(9.0, 21.0);
                p.line_to(3.0, 21.0);
                p.line_to(3.0, 15.0);
            }
            "zoom" => {
                p.move_to(17.0, 10.0);
                p.cubic_to(17.0, 13.866, 13.866, 17.0, 10.0, 17.0);
                p.cubic_to(6.134, 17.0, 3.0, 13.866, 3.0, 10.0);
                p.cubic_to(3.0, 6.134, 6.134, 3.0, 10.0, 3.0);
                p.cubic_to(13.866, 3.0, 17.0, 6.134, 17.0, 10.0);
                p.move_to(15.0, 15.0);
                p.line_to(21.0, 21.0);
                p.move_to(7.0, 10.0);
                p.line_to(13.0, 10.0);
                p.move_to(10.0, 7.0);
                p.line_to(10.0, 13.0);
            }
            "fit" => {
                p.move_to(3.0, 5.0);
                p.line_to(21.0, 5.0);
                p.line_to(21.0, 19.0);
                p.line_to(3.0, 19.0);
                p.line_to(3.0, 5.0);
                p.close();
                p.move_to(7.0, 9.0);
                p.line_to(10.0, 12.0);
                p.line_to(7.0, 15.0);
                p.move_to(17.0, 9.0);
                p.line_to(14.0, 12.0);
                p.line_to(17.0, 15.0);
            }
            "rotate" => {
                p.move_to(4.0, 10.0);
                p.cubic_to(5.05, 6.563, 8.264, 4.247, 11.857, 4.34);
                p.cubic_to(15.45, 4.432, 18.54, 6.91, 19.412, 10.397);
                p.cubic_to(20.284, 13.884, 18.723, 17.524, 15.596, 19.297);
                p.cubic_to(12.469, 21.069, 8.544, 20.539, 6.0, 18.0);
                p.move_to(4.0, 4.0);
                p.line_to(4.0, 10.0);
                p.line_to(10.0, 10.0);
            }
            "split" => {
                p.move_to(3.0, 4.0);
                p.line_to(21.0, 4.0);
                p.line_to(21.0, 20.0);
                p.line_to(3.0, 20.0);
                p.line_to(3.0, 4.0);
                p.close();
                p.move_to(12.0, 4.0);
                p.line_to(12.0, 20.0);
            }
            "open" => {
                p.move_to(3.0, 17.0);
                p.line_to(3.0, 5.0);
                p.line_to(10.0, 5.0);
                p.line_to(12.0, 8.0);
                p.line_to(20.0, 8.0);
                p.line_to(20.0, 10.0);
                p.move_to(3.0, 20.0);
                p.line_to(6.0, 11.0);
                p.line_to(22.0, 11.0);
                p.line_to(19.0, 20.0);
                p.line_to(3.0, 20.0);
                p.close();
            }
            "plus" => {
                p.move_to(5.0, 12.0);
                p.line_to(19.0, 12.0);
                p.move_to(12.0, 5.0);
                p.line_to(12.0, 19.0);
            }
            "info" => {
                p.move_to(21.0, 12.0);
                p.cubic_to(21.0, 16.971, 16.971, 21.0, 12.0, 21.0);
                p.cubic_to(7.029, 21.0, 3.0, 16.971, 3.0, 12.0);
                p.cubic_to(3.0, 7.029, 7.029, 3.0, 12.0, 3.0);
                p.cubic_to(16.971, 3.0, 21.0, 7.029, 21.0, 12.0);
                p.move_to(12.0, 11.0);
                p.line_to(12.0, 17.0);
                p.move_to(12.0, 7.0);
                p.line_to(12.0, 8.0);
            }
            "power" => {
                p.move_to(12.0, 2.0);
                p.line_to(12.0, 12.0);
                p.move_to(7.0, 5.0);
                p.cubic_to(3.704, 7.202, 2.237, 11.302, 3.388, 15.096);
                p.cubic_to(4.538, 18.889, 8.036, 21.483, 12.0, 21.483);
                p.cubic_to(15.964, 21.483, 19.462, 18.889, 20.612, 15.096);
                p.cubic_to(21.763, 11.302, 20.296, 7.202, 17.0, 5.0);
            }
            "restart" => {
                p.move_to(3.0, 4.0);
                p.line_to(3.0, 10.0);
                p.line_to(9.0, 10.0);
                p.move_to(3.0, 10.0);
                p.cubic_to(3.93, 6.088, 7.342, 3.268, 11.358, 3.09);
                p.cubic_to(15.375, 2.912, 19.023, 5.421, 20.294, 9.235);
                p.cubic_to(21.566, 13.05, 20.153, 17.245, 16.833, 19.513);
                p.cubic_to(13.513, 21.781, 9.091, 21.572, 6.0, 19.0);
            }
            "signout" => {
                p.move_to(11.0, 3.0);
                p.line_to(4.0, 3.0);
                p.line_to(4.0, 21.0);
                p.line_to(11.0, 21.0);
                p.move_to(10.0, 12.0);
                p.line_to(21.0, 12.0);
                p.move_to(16.0, 7.0);
                p.line_to(21.0, 12.0);
                p.line_to(16.0, 17.0);
            }
            "quiet" => {
                p.move_to(3.0, 3.0);
                p.line_to(21.0, 21.0);
                p.move_to(6.0, 7.0);
                p.quad_to(5.0, 9.0, 5.0, 13.0);
                p.line_to(3.0, 17.0);
                p.line_to(16.0, 17.0);
                p.move_to(10.0, 20.0);
                p.quad_to(12.0, 23.0, 14.0, 20.0);
                p.move_to(9.0, 4.0);
                p.quad_to(12.0, 2.0, 15.0, 4.0);
                p.quad_to(19.0, 6.0, 19.0, 13.0);
            }
            "bell" => {
                p.move_to(5.0, 13.0);
                p.quad_to(5.0, 4.0, 12.0, 4.0);
                p.quad_to(19.0, 4.0, 19.0, 13.0);
                p.line_to(21.0, 17.0);
                p.line_to(3.0, 17.0);
                p.line_to(5.0, 13.0);
                p.close();
                p.move_to(10.0, 20.0);
                p.quad_to(12.0, 23.0, 14.0, 20.0);
                p.move_to(12.0, 2.0);
                p.line_to(12.0, 4.0);
            }
            "cal" => {
                p.move_to(3.0, 5.0);
                p.line_to(21.0, 5.0);
                p.line_to(21.0, 21.0);
                p.line_to(3.0, 21.0);
                p.line_to(3.0, 5.0);
                p.close();
                p.move_to(3.0, 10.0);
                p.line_to(21.0, 10.0);
                p.move_to(8.0, 3.0);
                p.line_to(8.0, 7.0);
                p.move_to(16.0, 3.0);
                p.line_to(16.0, 7.0);
            }
            "tick" => {
                p.move_to(5.0, 12.0);
                p.line_to(10.0, 17.0);
                p.line_to(20.0, 6.0);
            }
            _ => return,
        }
        let scale = self.scale;
        self.pixels.stroke_path(
            &p.finish().unwrap(),
            &crate::paint(self.ink(color)),
            &Stroke {
                width: 1.55,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            },
            Transform::from_scale(scale * size / 24., scale * size / 24.)
                .post_translate(scale * (x - size / 2.), scale * (y - size / 2.)),
            None,
        );
    }
    pub fn tab(&mut self, area: Area, icon: &str, label: &str, active: bool, hover: bool) {
        if active || hover {
            self.fill(area, 10., HOVER);
            self.outline_alpha(area, 10., 0xffffff, 20);
        }
        let cy = area.y + area.h / 2.;
        if area.w >= 86. {
            self.icon(
                area.x + 18.,
                cy,
                16.,
                icon,
                if active { TEAL } else { MUTED },
            );
        }
        let pad = if area.w >= 86. { 35. } else { 7. };
        self.text(
            Area::new(area.x + pad, area.y, area.w - pad - 26., area.h),
            label,
            12.5,
            TEXT,
            active,
            false,
        );
        self.icon(area.x + area.w - 16., cy, 13., "close", MUTED);
    }
}

#[test]
fn avatar_keeps_a_circular_translucent_background_at_each_size() {
    let fonts = crate::Fonts::load().unwrap();
    for size in [29, 34, 44, 96] {
        let mut canvas = Canvas::new(crate::Pixmap::new(size, size).unwrap(), 1., &fonts);
        let side = size as f32;
        canvas.avatar(Area::new(0., 0., side, side), TEAL);
        let alpha = |x, y| canvas.pixels.pixel(x, y).unwrap().alpha();
        assert_eq!(alpha(size / 2, size / 3), 255);
        assert!(matches!(alpha(size / 8, size / 2), 1..=254));
        // Pixels outside the circle must remain clear even along the diagonals.
        for y in 0..size {
            for x in 0..size {
                let d = |v: u32| ((v as f32 + 0.5 - side / 2.).abs() - 0.5).max(0.);
                if d(x).hypot(d(y)) > side / 2. + 0.25 {
                    assert_eq!(alpha(x, y), 0);
                }
            }
        }
    }
}
