use std::{collections::HashMap, ffi::CStr};

mod egl;
#[cfg(feature = "gbm-backend")]
pub(crate) mod import;
#[cfg(feature = "gbm-backend")]
mod output;
#[cfg(feature = "gbm-backend")]
mod window_capture;
#[cfg(feature = "gbm-backend")]
pub(crate) use output::{GbmOutput, Registration};
mod plan;
use fontdue::Font;
use glow::{HasContext, NativeTexture, NativeUniformLocation};
use plan::{Command, Plan};

use crate::{
    geometry::{Rectangle, Size},
    render::{label_pixels, Image, Scene, Surface},
    state::Desktop,
    Error,
};
use egl::WindowContext;

const VERTEX: &str = "
    attribute vec2 corner;
    uniform vec4 destination;
    uniform vec4 source;
    varying highp vec2 uv;
    void main() {
        gl_Position = vec4(destination.xy + corner * destination.zw, 0.0, 1.0);
        uv = source.xy + corner * source.zw;
    }";

const FRAGMENT: &str = "
    precision mediump float;
    uniform sampler2D pixels;
    uniform vec4 modulation;
    uniform float opaque;
    uniform highp vec4 clipRect;
    uniform highp vec4 radii;
    uniform bool screenCopy;
    uniform sampler2D client;
    uniform vec4 headerBase;

    vec3 toolbarColor() {
        vec4 a = texture2D(client, vec2(0.25, 0.0125));
        vec4 b = texture2D(client, vec2(0.50, 0.0125));
        vec4 c = texture2D(client, vec2(0.75, 0.0125));
        float spread = max(b.r, max(b.g, b.b)) - min(b.r, min(b.g, b.b));
        vec3 delta = vec3(12.5 / 255.0);
        bool matchLeft = a.a >= 0.98 && all(lessThan(abs(a.rgb - b.rgb), delta));
        bool matchRight = c.a >= 0.98 && all(lessThan(abs(c.rgb - b.rgb), delta));
        if (b.a < 0.98 || spread > 48.5 / 255.0 || !(matchLeft || matchRight))
            return headerBase.rgb;
        return b.rgb;
    }
    uniform sampler2D backdrop;
    uniform highp vec4 glassRect;
    uniform vec3 glass;
    uniform vec3 sideColor;
    uniform float blurLevel;

    vec3 frost(highp vec2 pos) {
        highp vec2 d = exp2(blurLevel) * glassRect.zw;
        vec3 sum = vec3(0.0);
        for (int j = -1; j <= 1; ++j) {
            for (int i = -1; i <= 1; ++i) {
                float weight = (i == 0 ? 2.0 : 1.0) * (j == 0 ? 2.0 : 1.0);
                sum += texture2D(backdrop, pos + vec2(float(i),float(j))*d, blurLevel).rgb * weight;
            }
        }
        return sum / 16.0;
    }
    varying highp vec2 uv;
    void main() {
        vec4 color;
        if (headerBase.a > 0.0) {
            vec3 bg = toolbarColor();
            float light = step(140.0 / 255.0, dot(bg, vec3(0.3, 0.6, 0.1)));
            vec4 mask = texture2D(pixels, vec2(uv.x, (uv.y + light) * 0.5)).bgra;
            color = vec4(mask.rgb + (1.0 - mask.a) * bg, 1.0);
        } else {
            color = texture2D(pixels, uv);
            if (!screenCopy) color = color.bgra;
            color.a = max(color.a, opaque);
        }
        if (glass.x != 0.0) {
            float hi = max(max(color.r, color.g), color.b);
            float lo = min(min(color.r, color.g), color.b);
            float tone = glass.x > 0.0 ? 1.0 - lo : hi;
            float fade = max(tone * 255.0 - 40.0, 2.0 * ((hi-lo) * 255.0 - 8.0));
            bool side = all(lessThan(abs(color.rgb - sideColor), vec3(0.5/255.0)));
            float strength = side ? glass.z : glass.y;
            float weight = abs(glass.x) * clamp(strength - fade, 0.0, strength) / 256.0;
            highp vec2 pos = (gl_FragCoord.xy - glassRect.xy) * glassRect.zw;
            // Use implicit texture derivatives only in uniform control flow.
            vec3 blurred = frost(pos);
            float gray = dot(blurred, vec3(0.25, 0.5, 0.25));
            blurred = mix(vec3(gray), blurred, 0.25);
            if (color.a > 0.999) color.rgb = mix(color.rgb, blurred, weight);
        }
        if (clipRect.z > 0.0) {
            highp vec2 p = gl_FragCoord.xy - clipRect.xy;
            highp vec2 size = clipRect.zw;
            highp vec2 pair = p.y > size.y * 0.5 ? radii.xy : radii.zw;
            highp float r = p.x < size.x * 0.5 ? pair.x : pair.y;
            highp vec2 delta = max(vec2(r) - min(p, size - p), vec2(0.0));
            if (r > 0.0) color *= clamp(r + 0.5 - length(delta), 0.0, 1.0);
        }
        gl_FragColor = color * modulation;
    }";

#[derive(Clone, Copy, Hash, Eq, PartialEq)]
enum Key {
    Image(u64),
    Window(u64),
    Label(usize),
}

struct Texture {
    name: NativeTexture,
    size: Size,
    revision: u64,
    touched: u64,
}

pub(super) struct Renderer {
    pub description: String,
    gl: std::rc::Rc<glow::Context>,
    // Dropping the EGL context releases every GL allocation still owned by it.
    egl: WindowContext,
    unpack_row_length: bool,
    destination: NativeUniformLocation,
    source: NativeUniformLocation,
    modulation: NativeUniformLocation,
    opaque: NativeUniformLocation,
    clip_rect: NativeUniformLocation,
    radii: NativeUniformLocation,
    screen_copy: NativeUniformLocation,
    header_base: NativeUniformLocation,
    lens: NativeTexture,
    backdrop: NativeTexture,
    snapshots: Vec<NativeTexture>,
    commands: Vec<Command>,
    updates: HashMap<NativeTexture, Option<Rectangle>>,
    plan: Plan,
    history: plan::DamageHistory,
    glass: NativeUniformLocation,
    side_color: NativeUniformLocation,
    glass_rect: NativeUniformLocation,
    blur_level: NativeUniformLocation,
    viewport: Size,
    white: NativeTexture,
    textures: HashMap<Key, Texture>,
    frame: u64,
    output: Size,
    allocation_failed: bool,
    uploaded: u64,
    upload_bytes: u64,
    #[cfg(feature = "gbm-backend")]
    imported: HashMap<NativeTexture, u64>,
    #[cfg(all(test, feature = "gbm-backend"))]
    probe: Option<[u8; 4]>,
    #[cfg(feature = "gbm-backend")]
    capture: Option<crate::render::Canvas>,
    #[cfg(feature = "gbm-backend")]
    capture_before_cursor: bool,
    #[cfg(feature = "gbm-backend")]
    window_request: Option<crate::portal::stream::Target>,
    presented: u64,
}

impl Renderer {
    pub fn new(window: u32, visual: u32, allow_software: bool) -> Result<Self, Error> {
        if cfg!(target_endian = "big") {
            return Err("the EGL renderer requires little-endian client buffers".into());
        }
        let egl = WindowContext::new(window, visual)?;
        Self::from_context(egl, allow_software)
    }
    fn from_context(egl: WindowContext, allow_software: bool) -> Result<Self, Error> {
        // The GL symbols are valid while the EGL context is current on this thread.
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name: &CStr| egl.proc_address(name))
        };
        let renderer = unsafe { gl.get_parameter_string(glow::RENDERER) };
        let renderer_lower = renderer.to_ascii_lowercase();
        let software = [
            "llvmpipe",
            "softpipe",
            "swrast",
            "swiftshader",
            "lavapipe",
            "software rasterizer",
        ]
        .iter()
        .any(|name| renderer_lower.contains(name));
        if software && !allow_software {
            return Err(format!("EGL selected the software renderer {renderer}").into());
        }

        // All GL state belongs to this context. The quad and shader stay bound between frames.
        unsafe {
            let program = gl.create_program()?;
            for (kind, source) in [
                (glow::VERTEX_SHADER, VERTEX),
                (glow::FRAGMENT_SHADER, FRAGMENT),
            ] {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(shader, source);
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    return Err(gl.get_shader_info_log(shader).into());
                }
                gl.attach_shader(program, shader);
                gl.delete_shader(shader);
            }
            gl.bind_attrib_location(program, 0, "corner");
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program).into());
            }
            gl.use_program(Some(program));
            let uniform = |name| {
                gl.get_uniform_location(program, name)
                    .ok_or("missing compositor shader uniform")
            };
            let (destination, source, modulation, opaque) = (
                uniform("destination")?,
                uniform("source")?,
                uniform("modulation")?,
                uniform("opaque")?,
            );
            gl.uniform_1_i32(Some(&uniform("pixels")?), 0);
            let clip_rect = uniform("clipRect")?;
            let radii = uniform("radii")?;
            let unit: [f32; 8] = [0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0];
            let quad = gl.create_buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(quad));
            gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                bytemuck::cast_slice(&unit),
                glow::STATIC_DRAW,
            );
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 0, 0);
            gl.enable_vertex_attrib_array(0);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            let screen_copy = uniform("screenCopy")?;
            let header_base = uniform("headerBase")?;
            gl.uniform_1_i32(Some(&uniform("client")?), 2);
            let glass = uniform("glass")?;
            let side_color = uniform("sideColor")?;
            let glass_rect = uniform("glassRect")?;
            let blur_level = uniform("blurLevel")?;
            gl.uniform_1_i32(Some(&uniform("backdrop")?), 1);
            gl.active_texture(glow::TEXTURE1);
            let backdrop = create_texture(&gl, true)?;
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR_MIPMAP_LINEAR as i32,
            );
            gl.active_texture(glow::TEXTURE0);
            let lens = create_texture(&gl, true)?;
            let white = create_texture(&gl, false)?;
            upload(&gl, (1, 1).into(), &[255; 4], false);
            if gl.get_error() != glow::NO_ERROR {
                return Err("could not initialize OpenGL ES compositor state".into());
            }
            tracing::info!(%renderer, software, "EGL/OpenGL ES desktop renderer selected");
            Ok(Self {
                description: format!(
                    "EGL/OpenGL ES ({}) — {renderer}",
                    if software { "software" } else { "accelerated" }
                ),
                unpack_row_length: gl.version().major >= 3
                    || gl.supported_extensions().contains("GL_EXT_unpack_subimage"),
                gl: std::rc::Rc::new(gl),
                egl,
                destination,
                source,
                modulation,
                opaque,
                clip_rect,
                radii,
                screen_copy,
                header_base,
                lens,
                backdrop,
                snapshots: Vec::new(),
                commands: Vec::new(),
                updates: HashMap::new(),
                plan: Plan::default(),
                history: plan::DamageHistory::default(),
                glass,
                side_color,
                glass_rect,
                blur_level,
                viewport: Size::default(),
                white,
                textures: HashMap::new(),
                frame: 0,
                output: Size::default(),
                allocation_failed: false,
                uploaded: 0,
                upload_bytes: 0,
                #[cfg(feature = "gbm-backend")]
                imported: HashMap::new(),
                #[cfg(all(test, feature = "gbm-backend"))]
                probe: None,
                #[cfg(feature = "gbm-backend")]
                capture: None,
                #[cfg(feature = "gbm-backend")]
                capture_before_cursor: false,
                #[cfg(feature = "gbm-backend")]
                window_request: None,
                presented: 0,
            })
        }
    }

    #[cfg(feature = "gbm-backend")]
    pub fn request_capture(&mut self) {
        self.capture = Some(crate::render::Canvas::new(self.viewport));
    }

    #[cfg(feature = "gbm-backend")]
    pub fn capture_without_cursor(&mut self) {
        self.request_capture();
        self.capture_before_cursor = true;
    }

    #[cfg(feature = "gbm-backend")]
    pub fn take_capture(&mut self) -> Option<crate::render::Canvas> {
        self.capture.take()
    }

    #[cfg(feature = "gbm-backend")]
    pub fn enable_dma(&self, server: &mut crate::wayland::Server) -> Result<(), Error> {
        server.enable_dma(import::Importer::new(self)?, self.egl.render_node()?)
    }

    pub fn present(
        &mut self,
        desktop: &mut Desktop,
        omit: Option<crate::windows::WindowId>,
    ) -> Result<(), Error> {
        self.draw_scene(desktop, omit, None, |_| {})
    }

    fn draw_scene(
        &mut self,
        desktop: &mut Desktop,
        omit: Option<crate::windows::WindowId>,
        _scanout: Option<&mut crate::render::Canvas>,
        overlay: impl FnOnce(&mut Self),
    ) -> Result<(), Error> {
        let reset = self.output != desktop.output;
        self.output = desktop.output;
        self.updates.clear();
        #[cfg(feature = "gbm-backend")]
        self.imported.clear();
        self.upload_bytes = 0;
        self.frame += 1;
        let surface = self.egl.size()?;
        let reset = reset || self.viewport != surface;
        self.viewport = surface;
        if surface.w == 0 || surface.h == 0 {
            return Ok(());
        }
        let age = self.egl.buffer_age();
        let full = Rectangle::from_size(surface);
        let force = reset || self.output != surface || desktop.redraw;
        let cover = desktop.fullscreen_cover(omit);
        if let Some(image) = desktop.wallpaper().filter(|_| cover.is_none()) {
            self.wallpaper(image);
        }
        desktop.render_layers(self, omit, cover);
        let covered = plan::discard_covered(&mut self.commands, self.output);
        #[cfg(feature = "gbm-backend")]
        let before_overlay = self.commands.len();
        overlay(self);
        #[cfg(feature = "gbm-backend")]
        let hidden = std::mem::take(&mut self.capture_before_cursor);
        // Repair the whole back buffer when capturing before the cursor.
        // An unchanged cursor may still be present outside the damage bounds.
        #[cfg(feature = "gbm-backend")]
        let force = force || hidden;
        crate::latency::mark("layout-upload");
        let mut commands = std::mem::take(&mut self.commands);
        let damage = self
            .plan
            .prepare(&commands, &self.updates, self.output, reset);
        let damage = if force { full } else { damage.unwrap_or(full) };
        let repair = self.history.repair(age, damage, full);
        let scissor = (repair != full).then(|| {
            Rectangle::new(
                (repair.loc.x, surface.h - repair.loc.y - repair.size.h).into(),
                repair.size,
            )
        });
        tracing::trace!(age, ?scissor, "EGL repair");
        unsafe {
            self.gl.viewport(0, 0, surface.w, surface.h);
            if let Some(area) = scissor {
                self.gl.enable(glow::SCISSOR_TEST);
                self.gl
                    .scissor(area.loc.x, area.loc.y, area.size.w, area.size.h);
            }
            if !covered {
                self.gl
                    .clear_color(23.0 / 255.0, 28.0 / 255.0, 37.0 / 255.0, 1.0);
                self.gl.clear(glow::COLOR_BUFFER_BIT);
            }
        }
        desktop.traffic.upload_bytes += self.upload_bytes;
        #[cfg(feature = "gbm-backend")]
        let (base, cursor) = if hidden {
            commands.split_at(before_overlay)
        } else {
            commands.split_at(commands.len())
        };
        #[cfg(not(feature = "gbm-backend"))]
        let base = &commands;
        self.execute(base, (repair != full).then_some(repair))?;
        #[cfg(feature = "gbm-backend")]
        {
            if let Some(frame) = &mut self.capture {
                if let Err(error) = Self::read_pixels(&self.gl, surface, frame) {
                    tracing::warn!(%error, "GPU screenshot unavailable");
                    self.capture = None;
                }
            }
            if !cursor.is_empty() {
                self.execute(cursor, None)?;
            }
            // Local output always includes the cursor, even when a remote
            // stream excludes it. Never present stale data on read failure.
            if let Some(frame) = _scanout {
                Self::read_pixels(&self.gl, surface, frame)?;
            }
        }
        if scissor.is_some() {
            unsafe {
                self.gl.disable(glow::SCISSOR_TEST);
            }
        }
        #[cfg(feature = "gbm-backend")]
        if let Some(target) = self.window_request.take() {
            self.capture = self.read_window(desktop, target);
        }
        std::mem::swap(&mut self.plan.previous, &mut commands);
        commands.clear();
        self.commands = commands;
        self.textures.retain(|_, texture| {
            let keep = texture.touched == self.frame;
            if !keep {
                unsafe { self.gl.delete_texture(texture.name) };
            }
            keep
        });
        let error = unsafe { self.gl.get_error() };
        if self.allocation_failed || error != glow::NO_ERROR {
            return Err(format!("OpenGL ES composition failed (GL error 0x{error:04x})").into());
        }
        #[cfg(all(test, feature = "gbm-backend"))]
        if let Some(pixel) = &mut self.probe {
            unsafe {
                self.gl.read_pixels(
                    surface.w / 2,
                    surface.h / 2,
                    1,
                    1,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelPackData::Slice(Some(pixel)),
                );
            }
        }
        crate::latency::mark("gpu-draw");
        self.egl.swap(scissor)?;
        crate::latency::mark("egl-swap");
        self.presented += 1;
        tracing::trace!(
            frame = self.presented,
            uploads = self.uploaded,
            "presented EGL scene"
        );
        Ok(())
    }

    #[cfg(feature = "gbm-backend")]
    fn read_pixels(
        gl: &glow::Context,
        surface: Size,
        frame: &mut crate::render::Canvas,
    ) -> Result<(), Error> {
        if frame.size != surface {
            return Err("readback output changed".into());
        }
        // Read the completed scene before EGL swaps. GLES rows run bottom up.
        unsafe {
            gl.read_pixels(
                0,
                0,
                surface.w,
                surface.h,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(bytemuck::cast_slice_mut(&mut frame.pixels))),
            );
        }
        if unsafe { gl.get_error() } != glow::NO_ERROR {
            return Err("GPU readback failed".into());
        }
        let w = surface.w as usize;
        for y in 0..surface.h as usize / 2 {
            let (upper, lower) = frame.pixels.split_at_mut((surface.h as usize - y - 1) * w);
            upper[y * w..(y + 1) * w].swap_with_slice(&mut lower[..w]);
        }
        for pixel in &mut frame.pixels {
            let [r, g, b, _] = pixel.to_ne_bytes();
            *pixel = u32::from_be_bytes([0, r, g, b]);
        }
        Ok(())
    }

    fn wallpaper(&mut self, image: &Image) {
        let bounds = Rectangle::from_size(self.output);
        let output = (self.output.w as f32, self.output.h as f32);
        let size = (image.size.w as f32, image.size.h as f32);
        let factor = (output.0 / size.0).max(output.1 / size.1);
        let (w, h) = (output.0 / (size.0 * factor), output.1 / (size.1 * factor));
        if let Some(texture) =
            self.texture(Key::Image(image.id), image.size, 0, &image.bgra, true, None)
        {
            self.quad(
                texture,
                bounds,
                [(1.0 - w) * 0.5, (1.0 - h) * 0.5, w, h],
                [1.0; 4],
                true,
            );
        }
    }

    fn texture(
        &mut self,
        key: Key,
        size: Size,
        revision: u64,
        bytes: &[u8],
        linear: bool,
        patch: Option<(Rectangle, Rectangle)>,
    ) -> Option<NativeTexture> {
        let entry = self.textures.get_mut(&key);
        if let Some(texture) = entry {
            texture.touched = self.frame;
            if texture.revision != revision || texture.size != size {
                let mut changed = None;
                unsafe {
                    self.gl.bind_texture(glow::TEXTURE_2D, Some(texture.name));
                    if let Some((area, destination)) = patch.filter(|_| {
                        texture.size == size && texture.revision.wrapping_add(1) == revision
                    }) {
                        if destination.size == size && self.output == self.viewport {
                            // Include a texel on either side for linear sampling.
                            changed = Some(Rectangle::new(
                                destination.loc + area.loc - (1, 1).into(),
                                (area.size.w + 2, area.size.h + 2).into(),
                            ));
                        }
                        // Preserve the source stride for narrow patches. Plain GLES 2
                        // without EXT_unpack_subimage still needs contiguous rows.
                        let strided = self.unpack_row_length && area.size.w < size.w;
                        let (x, width) = if strided {
                            (area.loc.x, area.size.w)
                        } else {
                            (0, size.w)
                        };
                        let stride = size.w as usize * 4;
                        let start = area.loc.y as usize * stride + x as usize * 4;
                        let end = start + (area.size.h as usize - 1) * stride + width as usize * 4;
                        let rows = &bytes[start..end];
                        self.upload_bytes += width as u64 * area.size.h as u64 * 4;
                        if strided {
                            self.gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, size.w);
                        }
                        self.gl.tex_sub_image_2d(
                            glow::TEXTURE_2D,
                            0,
                            x,
                            area.loc.y,
                            width,
                            area.size.h,
                            glow::RGBA,
                            glow::UNSIGNED_BYTE,
                            glow::PixelUnpackData::Slice(Some(rows)),
                        );
                        if strided {
                            self.gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
                        }
                    } else {
                        self.upload_bytes += bytes.len() as u64;
                        upload(&self.gl, size, bytes, texture.size == size);
                    }
                }
                self.updates.insert(texture.name, changed);
                texture.revision = revision;
                texture.size = size;
                self.uploaded += 1;
            }
            return Some(texture.name);
        }
        let Ok(name) = (unsafe { create_texture(&self.gl, linear) }) else {
            self.allocation_failed = true;
            return None;
        };
        self.upload_bytes += bytes.len() as u64;
        unsafe { upload(&self.gl, size, bytes, false) };
        self.textures.insert(
            key,
            Texture {
                name,
                size,
                revision,
                touched: self.frame,
            },
        );
        self.uploaded += 1;
        Some(name)
    }

    fn window_texture(
        &mut self,
        window: u64,
        surface: &Surface,
        bounds: Rectangle,
    ) -> Option<NativeTexture> {
        #[cfg(feature = "gbm-backend")]
        if let Some(texture) = &surface.imported {
            self.imported.insert(texture.name, surface.revision);
            return Some(texture.name);
        }
        self.texture(
            Key::Window(window),
            surface.size,
            surface.revision,
            bytemuck::cast_slice(&surface.pixels),
            true,
            surface.patch.map(|area| (area, bounds)),
        )
    }

    fn quad(
        &mut self,
        texture: NativeTexture,
        bounds: Rectangle,
        uv: [f32; 4],
        color: [f32; 4],
        opaque: bool,
    ) {
        self.commands.push(Command::Draw {
            #[cfg(feature = "gbm-backend")]
            imported_revision: self.imported.get(&texture).copied(),
            #[cfg(not(feature = "gbm-backend"))]
            imported_revision: None,
            texture,
            bounds,
            uv,
            color,
            opaque,
            rounded: None,
            header_source: None,
        });
    }

    fn execute(&mut self, commands: &[Command], repair: Option<Rectangle>) -> Result<(), Error> {
        unsafe {
            let gl = &self.gl;
            for name in self
                .snapshots
                .drain(self.plan.cached.min(self.snapshots.len())..)
            {
                gl.delete_texture(name);
            }
            while self.snapshots.len() < self.plan.cached {
                let name = create_texture(gl, true)?;
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_MIN_FILTER,
                    glow::LINEAR_MIPMAP_LINEAR as i32,
                );
                self.snapshots.push(name);
            }
        }
        let mut slot = 0;
        for &command in commands {
            match command {
                Command::Draw {
                    texture,
                    bounds,
                    uv,
                    color,
                    opaque,
                    rounded,
                    imported_revision,
                    header_source,
                } => {
                    if repair.is_some_and(|area| bounds.intersection(area).is_none()) {
                        continue;
                    }
                    unsafe {
                        if let Some((rect, radii)) = rounded {
                            // Fragment coordinates start at the framebuffer's bottom left.
                            let sx = self.viewport.w as f32 / self.output.w as f32;
                            let sy = self.viewport.h as f32 / self.output.h as f32;
                            self.gl.uniform_4_f32(
                                Some(&self.clip_rect),
                                rect.loc.x as f32 * sx,
                                (self.output.h - rect.loc.y - rect.size.h) as f32 * sy,
                                rect.size.w as f32 * sx,
                                rect.size.h as f32 * sy,
                            );
                            self.gl.uniform_4_f32_slice(
                                Some(&self.radii),
                                &radii.map(|r| r as f32 * sx),
                            );
                        }
                        // EGL samples RGB directly. CPU-backed textures use the BGRA swizzle.
                        if imported_revision.is_some() {
                            self.gl.uniform_1_i32(Some(&self.screen_copy), 1);
                        }
                        if let Some((source, _, fallback)) = header_source {
                            let [_, r, g, b] = fallback.to_be_bytes().map(|c| f32::from(c) / 255.);
                            self.gl.active_texture(glow::TEXTURE2);
                            self.gl.bind_texture(glow::TEXTURE_2D, Some(source));
                            self.gl.active_texture(glow::TEXTURE0);
                            self.gl.uniform_4_f32(Some(&self.header_base), r, g, b, 1.);
                        }
                        let replace = opaque && color[3] == 1.0 && rounded.is_none();
                        if replace {
                            self.gl.disable(glow::BLEND);
                        }
                        self.draw(texture, bounds, uv, color, opaque);
                        if replace {
                            self.gl.enable(glow::BLEND);
                        }
                        if header_source.is_some() {
                            self.gl
                                .uniform_4_f32(Some(&self.header_base), 0., 0., 0., 0.);
                            self.gl.active_texture(glow::TEXTURE2);
                            self.gl.bind_texture(glow::TEXTURE_2D, None);
                            self.gl.active_texture(glow::TEXTURE0);
                        }
                        if imported_revision.is_some() {
                            self.gl.uniform_1_i32(Some(&self.screen_copy), 0);
                        }
                        if rounded.is_some() {
                            self.gl.uniform_4_f32(Some(&self.clip_rect), 0., 0., 0., 0.);
                        }
                    }
                }
                Command::Begin(bounds, style) => {
                    if bounds
                        .intersection(Rectangle::from_size(self.output))
                        .is_some()
                    {
                        self.bind_glass(bounds, style, slot);
                        slot += 1;
                    }
                }
                Command::End => unsafe {
                    self.gl.uniform_3_f32(Some(&self.glass), 0., 0., 0.);
                },
                Command::Lens(source, target) => self.draw_lens(source, target),
            }
        }
        tracing::trace!(
            captures = self.plan.refresh.iter().filter(|v| **v).count(),
            layers = slot,
            "backdrop captures"
        );
        Ok(())
    }

    fn draw(
        &self,
        texture: NativeTexture,
        bounds: Rectangle,
        uv: [f32; 4],
        color: [f32; 4],
        opaque: bool,
    ) {
        if bounds.size.w <= 0 || bounds.size.h <= 0 {
            return;
        }
        let sx = 2.0 / self.output.w as f32;
        let sy = 2.0 / self.output.h as f32;
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            self.gl.uniform_4_f32(
                Some(&self.destination),
                bounds.loc.x as f32 * sx - 1.0,
                1.0 - bounds.loc.y as f32 * sy,
                bounds.size.w as f32 * sx,
                -bounds.size.h as f32 * sy,
            );
            self.gl.uniform_4_f32_slice(Some(&self.source), &uv);
            self.gl.uniform_4_f32_slice(Some(&self.modulation), &color);
            self.gl
                .uniform_1_f32(Some(&self.opaque), if opaque { 1.0 } else { 0.0 });
            self.gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
    }
    fn bind_glass(&self, bounds: Rectangle, style: crate::render::Glass, slot: usize) {
        // Copy only the visible area. The source is in physical framebuffer
        // coordinates (bottom left), while Senin clips in logical coordinates.
        let Some(area) = bounds
            .map_output(self.output, self.viewport)
            .intersection(Rectangle::from_size(self.viewport))
        else {
            return;
        };
        let Size { w, h } = area.size;
        let x = area.loc.x;
        let y = self.viewport.h - area.loc.y - h;
        let level = (16. * self.viewport.w as f32 / self.output.w as f32).log2();
        unsafe {
            let gl = &self.gl;
            gl.active_texture(glow::TEXTURE1);
            let name = self.snapshots.get(slot).copied().unwrap_or(self.backdrop);
            gl.bind_texture(glow::TEXTURE_2D, Some(name));
            if self.plan.refresh[slot] {
                gl.copy_tex_image_2d(glow::TEXTURE_2D, 0, glow::RGB, x, y, w, h, 0);
                gl.generate_mipmap(glow::TEXTURE_2D);
            }
            gl.active_texture(glow::TEXTURE0);
            gl.uniform_4_f32(
                Some(&self.glass_rect),
                x as f32,
                y as f32,
                1. / w as f32,
                1. / h as f32,
            );
            gl.uniform_1_f32(Some(&self.blur_level), level);
            let [_, r, g, b] = style
                .side_color()
                .to_be_bytes()
                .map(|c| f32::from(c) / 255.);
            gl.uniform_3_f32(Some(&self.side_color), r, g, b);
            // The sign selects the theme and the magnitude fades the backdrop.
            let amount = f32::from(style.amount) / 255.;
            gl.uniform_3_f32(
                Some(&self.glass),
                if style.light { amount } else { -amount },
                crate::render::Glass::STRENGTH as f32,
                crate::render::Glass::SIDE_STRENGTH as f32,
            );
        }
    }

    fn draw_lens(&self, source: Rectangle, target: Rectangle) {
        // EGL uses physical pixels and a bottom-left origin. The copied
        // framebuffer already has RGB channel order, unlike client buffers.
        let x = |n: i32| n * self.viewport.w / self.output.w;
        let y = |n: i32| n * self.viewport.h / self.output.h;
        let left = x(source.loc.x);
        let bottom = y(self.output.h - source.loc.y - source.size.h);
        let w = x(source.loc.x + source.size.w) - left;
        let h = y(self.output.h - source.loc.y) - bottom;
        if w < 1 || h < 1 {
            return;
        }
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.lens));
            self.gl
                .copy_tex_image_2d(glow::TEXTURE_2D, 0, glow::RGB, left, bottom, w, h, 0);
            self.gl.uniform_1_i32(Some(&self.screen_copy), 1);
            self.draw(self.lens, target, [0., 1., 1., -1.], [1.; 4], true);
            self.gl.uniform_1_i32(Some(&self.screen_copy), 0);
        }
    }
}

impl Scene for Renderer {
    fn rounded(
        &mut self,
        bounds: Rectangle,
        corners: crate::windows::Corners,
        draw: impl FnOnce(&mut Self),
    ) {
        let start = self.commands.len();
        draw(self);
        let radii = corners.radii(bounds.size);
        if radii != [0; 4] {
            for command in &mut self.commands[start..] {
                if let Command::Draw { rounded, .. } = command {
                    *rounded = Some((bounds, radii));
                }
            }
        }
    }

    fn begin_glass(&mut self, bounds: Rectangle, style: crate::render::Glass) {
        self.commands.push(Command::Begin(bounds, style));
    }
    fn end_glass(&mut self) {
        self.commands.push(Command::End);
    }
    fn magnify(&mut self, source: Rectangle, target: Rectangle) {
        self.commands.push(Command::Lens(source, target));
    }
    fn fill(&mut self, bounds: Rectangle, color: u32) {
        let [_, r, g, b] = color.to_be_bytes();
        self.quad(
            self.white,
            bounds,
            [0.0, 0.0, 1.0, 1.0],
            [r, g, b, 255].map(|c| f32::from(c) / 255.0),
            true,
        );
    }

    #[cfg(feature = "gbm-backend")]
    fn titlebar(&mut self, bounds: Rectangle, image: &Image, surface: &Surface, fallback: u32) {
        let start = self.commands.len();
        self.overlay(bounds, image, 255);
        if let (Some(texture), Some(Command::Draw { header_source, .. })) =
            (&surface.imported, self.commands.get_mut(start))
        {
            *header_source = Some((texture.name, surface.revision, fallback));
        }
    }

    fn overlay(&mut self, bounds: Rectangle, image: &Image, opacity: u8) {
        if opacity == 0 {
            return;
        }
        if let Some(texture) = self.texture(
            Key::Image(image.id),
            image.size,
            0,
            &image.bgra,
            false,
            None,
        ) {
            self.quad(
                texture,
                bounds,
                [0.0, 0.0, 1.0, 1.0],
                [f32::from(opacity) / 255.0; 4],
                false,
            );
        }
    }

    fn fill_translucent(&mut self, bounds: Rectangle, color: u32, alpha: u8) {
        let [_, r, g, b] = color.to_be_bytes();
        let alpha = f32::from(alpha) / 255.0;
        self.quad(
            self.white,
            bounds,
            [0.0, 0.0, 1.0, 1.0],
            [r, g, b, 255].map(|channel| f32::from(channel) * alpha / 255.0),
            false,
        );
    }

    fn surface(
        &mut self,
        window: u64,
        bounds: Rectangle,
        surface: &Surface,
        clip: Rectangle,
        opacity: u8,
    ) {
        let Some(region) = bounds.intersection(clip) else {
            return;
        };
        let offset = region.loc - bounds.loc;
        let (w, h) = (bounds.size.w as f32, bounds.size.h as f32);
        if let Some(texture) = self.window_texture(window, surface, bounds) {
            self.quad(
                texture,
                region,
                [
                    offset.x as f32 / w,
                    offset.y as f32 / h,
                    region.size.w as f32 / w,
                    region.size.h as f32 / h,
                ],
                [f32::from(opacity) / 255.0; 4],
                !surface.premultiplied,
            );
        }
    }

    fn surface_native(
        &mut self,
        window: u64,
        bounds: Rectangle,
        surface: &Surface,
        clip: Rectangle,
        opacity: u8,
    ) {
        let native = Rectangle::new(bounds.loc, surface.size);
        let Some(region) = native.intersection(clip) else {
            return;
        };
        let offset = region.loc - bounds.loc;
        if let Some(texture) = self.window_texture(window, surface, native) {
            self.quad(
                texture,
                region,
                [
                    offset.x as f32 / surface.size.w as f32,
                    offset.y as f32 / surface.size.h as f32,
                    region.size.w as f32 / surface.size.w as f32,
                    region.size.h as f32 / surface.size.h as f32,
                ],
                [f32::from(opacity) / 255.0; 4],
                !surface.premultiplied,
            );
        }
    }

    fn label(&mut self, font: &Font, bounds: Rectangle, text: &str, color: u32, size: f32) {
        // Legacy server decorations have small text masks. Native decorated windows
        // already include their glyphs in the retained client texture.
        let Some(clip) = bounds.intersection(Rectangle::from_size(self.output)) else {
            return;
        };
        // A translated label has the same mask until its clipping changes.
        // Include layout and style, since command positions can be reused.
        use std::hash::{DefaultHasher, Hash, Hasher};
        let key = Key::Label(self.commands.len());
        let mut hash = DefaultHasher::new();
        let delta = clip.loc - bounds.loc;
        (
            font.file_hash(),
            text,
            color,
            size.to_bits(),
            bounds.size.w,
            bounds.size.h,
            delta.x,
            delta.y,
        )
            .hash(&mut hash);
        let revision = hash.finish();
        if let Some(texture) = self
            .textures
            .get_mut(&key)
            .filter(|t| t.size == clip.size && t.revision == revision)
        {
            texture.touched = self.frame;
            let name = texture.name;
            self.quad(name, clip, [0., 0., 1., 1.], [1.; 4], false);
            return;
        }
        let mut mask = vec![0; (clip.size.w * clip.size.h * 4) as usize];
        label_pixels(
            font,
            bounds,
            clip,
            text,
            size,
            color,
            |x, y, [r, g, b, a]| {
                let start = (((y - clip.loc.y) * clip.size.w + x - clip.loc.x) * 4) as usize;
                let premultiply = |value| (u16::from(value) * u16::from(a) / 255) as u8;
                mask[start..start + 4].copy_from_slice(&[
                    premultiply(b),
                    premultiply(g),
                    premultiply(r),
                    a,
                ]);
            },
        );
        if let Some(texture) = self.texture(key, clip.size, revision, &mask, false, None) {
            self.quad(texture, clip, [0.0, 0.0, 1.0, 1.0], [1.0; 4], false);
        }
    }
}

unsafe fn create_texture(gl: &glow::Context, linear: bool) -> Result<NativeTexture, String> {
    let texture = gl.create_texture()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(texture));
    let filter = if linear { glow::LINEAR } else { glow::NEAREST } as i32;
    for (parameter, value) in [
        (glow::TEXTURE_MIN_FILTER, filter),
        (glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32),
        (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32),
        (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32),
    ] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, value);
    }
    Ok(texture)
}

unsafe fn upload(gl: &glow::Context, size: Size, bytes: &[u8], reuse: bool) {
    let pixels = glow::PixelUnpackData::Slice(Some(bytes));
    if reuse {
        gl.tex_sub_image_2d(
            glow::TEXTURE_2D,
            0,
            0,
            0,
            size.w,
            size.h,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            pixels,
        );
    } else {
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA as i32,
            size.w,
            size.h,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            pixels,
        );
    }
}
