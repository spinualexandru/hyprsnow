//! Draws with OpenGL ES and says exactly what changed, which wgpu has no way to do.
//!
//! The pictures are the same as in `paint`, but every frame is drawn from scratch. A few hundred small
//! squares are next to nothing for any GPU, and the compositor can use the result as it is. Shared memory
//! it has to copy first, rectangle by rectangle.

use crate::paint::{Item, Painter};
use crate::raster::{Placement, Rect};
use crate::sim::PileKey;
use glow::HasContext;
use khronos_egl as egl;
use libloading::{Library, Symbol};
use std::ffi::c_void;
use std::rc::Rc;
use wayland_client::{Connection, Proxy, protocol::wl_surface::WlSurface};

type Egl = egl::DynamicInstance<egl::EGL1_5>;
type SwapWithDamage = unsafe extern "system" fn(*mut c_void, *mut c_void, *const i32, i32) -> u32;
type CreateWindow = unsafe extern "C" fn(*mut c_void, i32, i32) -> *mut c_void;
type DestroyWindow = unsafe extern "C" fn(*mut c_void);

/// One flake, as the vertex shader reads it.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Instance {
    /// Middle and half the width, in pixels.
    place: [f32; 4],
    matrix: [f32; 4],
    /// Corner and size of its picture in the atlas, in texels.
    source: [f32; 4],
    tint: [f32; 4],
}

const FLAKE_VERTEX: &str = r#"#version 300 es
layout(location = 0) in vec4 place;
layout(location = 1) in vec4 rows;
layout(location = 2) in vec4 source;
layout(location = 3) in vec4 tint;
uniform vec2 screen;
out highp vec2 at;
flat out highp vec3 box;
flat out highp vec2 tap;
flat out highp int taps;
flat out mediump vec4 color;
void main() {
    mat2 plane = mat2(rows.x, rows.z, rows.y, rows.w);
    float scale = source.z / (2.0 * place.z);
    // From pixels to texels.
    mat2 back = inverse(plane) * scale;

    // One read blends two texels each way. Tipped far over, a pixel covers more than that. Average a few
    // reads along the way they are squeezed, or the edges break up into steps.
    float wide = length(back[0]), tall = length(back[1]);
    taps = int(clamp(ceil(max(wide, tall) * 0.5), 1.0, 6.0));
    tap = (wide > tall ? back[0] : back[1]) / float(taps);

    // A pixel more on every side. In a plane that is tipped over, that is further.
    vec2 corner = vec2(gl_VertexID & 1, gl_VertexID >> 1) * 2.0 - 1.0;
    vec2 local = corner * (place.z + 1.0 / abs(determinant(plane)));
    at = local * scale + source.z * 0.5;
    box = source.xyz;
    color = tint;
    vec2 pixel = place.xy + plane * local;
    gl_Position = vec4(pixel / screen * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
}"#;
const FLAKE_FRAGMENT: &str = r#"#version 300 es
precision mediump float;
uniform sampler2D atlas;
in highp vec2 at;
flat in highp vec3 box;
flat in highp vec2 tap;
flat in highp int taps;
flat in vec4 color;
out vec4 pixel;
void main() {
    highp vec2 texel = 1.0 / vec2(textureSize(atlas, 0));
    vec4 sum = vec4(0.0);
    for (int i = 0; i < taps; i++) {
        highp vec2 read = at + tap * (float(i) - 0.5 * float(taps - 1));
        // There is a frame of empty texels around every picture.
        sum += texture(atlas, (box.xy + clamp(read, vec2(-1.0), vec2(box.z + 1.0))) * texel);
    }
    pixel = sum / float(taps) * color;
    pixel.rgb = min(pixel.rgb, vec3(pixel.a));
}"#;
const PILE_VERTEX: &str = r#"#version 300 es
uniform vec2 screen;
uniform vec4 box;
out highp vec2 uv;
void main() {
    uv = vec2(gl_VertexID & 1, gl_VertexID >> 1);
    vec2 pixel = mix(box.xy, box.zw, uv);
    gl_Position = vec4(pixel / screen * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
}"#;
const PILE_FRAGMENT: &str = r#"#version 300 es
precision mediump float;
uniform sampler2D image;
uniform float strength;
in highp vec2 uv;
out vec4 pixel;
void main() { pixel = texture(image, uv) * strength; }"#;

struct Program {
    program: glow::Program,
    screen: Option<glow::UniformLocation>,
    area: Option<glow::UniformLocation>,
    strength: Option<glow::UniformLocation>,
}

/// The connection to the GPU. One is enough for all monitors.
pub struct Gpu {
    egl: Egl,
    display: egl::Display,
    config: egl::Config,
    context: egl::Context,
    swap: SwapWithDamage,
    gl: glow::Context,
    flakes: Program,
    piles: Program,
    instances: glow::Buffer,
    flake_layout: glow::VertexArray,
    no_layout: glow::VertexArray,
    windows: Library,
}

impl Gpu {
    /// Fails where there is no EGL, no OpenGL ES 3 or no way to report damage.
    pub fn open(connection: &Connection) -> Result<Rc<Self>, String> {
        let text = |error: &dyn std::fmt::Display| error.to_string();
        // Safety: these libraries are what their names say, and the display outlives us: the caller keeps
        // the connection for as long as the program runs.
        unsafe {
            let library = Library::new("libEGL.so.1").map_err(|e| text(&e))?;
            let windows = Library::new("libwayland-egl.so.1").map_err(|e| text(&e))?;
            let egl = Egl::load_required_from(library).map_err(|e| text(&e))?;
            const PLATFORM_WAYLAND: egl::Enum = 0x31D8;
            let native = connection.backend().display_ptr().cast();
            let display = egl
                .get_platform_display(PLATFORM_WAYLAND, native, &[egl::ATTRIB_NONE])
                .map_err(|e| text(&e))?;
            egl.initialize(display).map_err(|e| text(&e))?;
            egl.bind_api(egl::OPENGL_ES_API).map_err(|e| text(&e))?;

            // Deeper colors would only cost memory, so take exactly eight bits of each.
            let sizes = [
                egl::RED_SIZE,
                egl::GREEN_SIZE,
                egl::BLUE_SIZE,
                egl::ALPHA_SIZE,
            ];
            let mut wanted: Vec<i32> = sizes.iter().flat_map(|size| [*size, 8]).collect();
            wanted.extend([egl::RENDERABLE_TYPE, egl::OPENGL_ES3_BIT]);
            wanted.extend([egl::SURFACE_TYPE, egl::WINDOW_BIT, egl::NONE]);
            let mut configs = Vec::with_capacity(256);
            egl.choose_config(display, &wanted, &mut configs)
                .map_err(|e| text(&e))?;
            let exact = |config: &egl::Config| {
                sizes
                    .iter()
                    .all(|size| egl.get_config_attrib(display, *config, *size) == Ok(8))
            };
            let config = configs
                .into_iter()
                .find(exact)
                .ok_or("no suitable config")?;
            let version = [egl::CONTEXT_CLIENT_VERSION, 3, egl::NONE];
            let context = egl
                .create_context(display, config, None, &version)
                .map_err(|e| text(&e))?;
            egl.make_current(display, None, None, Some(context))
                .map_err(|e| text(&e))?;
            let swap = ["eglSwapBuffersWithDamageKHR", "eglSwapBuffersWithDamageEXT"]
                .into_iter()
                .find_map(|name| egl.get_proc_address(name))
                .ok_or("no eglSwapBuffersWithDamage")?;
            let swap = std::mem::transmute::<extern "system" fn(), SwapWithDamage>(swap);
            let gl = glow::Context::from_loader_function(|name| {
                egl.get_proc_address(name)
                    .map_or(std::ptr::null(), |f| f as *const c_void)
            });

            let flakes = program(&gl, FLAKE_VERTEX, FLAKE_FRAGMENT)?;
            let piles = program(&gl, PILE_VERTEX, PILE_FRAGMENT)?;
            let instances = gl.create_buffer()?;
            let flake_layout = gl.create_vertex_array()?;
            gl.bind_vertex_array(Some(flake_layout));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(instances));
            let stride = size_of::<Instance>() as i32;
            for index in 0..4 {
                gl.enable_vertex_attrib_array(index);
                gl.vertex_attrib_pointer_f32(
                    index,
                    4,
                    glow::FLOAT,
                    false,
                    stride,
                    index as i32 * 16,
                );
                gl.vertex_attrib_divisor(index, 1);
            }
            let no_layout = gl.create_vertex_array()?;
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);

            Ok(Rc::new(Self {
                egl,
                display,
                config,
                context,
                swap,
                gl,
                flakes,
                piles,
                instances,
                flake_layout,
                no_layout,
                windows,
            }))
        }
    }

    /// The name of the GPU that does the work.
    pub fn name(&self) -> String {
        // Safety: the context is current, and always stays so.
        unsafe { self.gl.get_parameter_string(glow::RENDERER) }
    }

    /// A texture of premultiplied `0xAARRGGBB` pixels, which are blue first in memory.
    unsafe fn texture(
        &self,
        width: i32,
        height: i32,
        pixels: Option<&[u32]>,
        filter: u32,
    ) -> glow::Texture {
        let gl = &self.gl;
        unsafe {
            let texture = gl.create_texture().expect("a texture");
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            for (name, value) in [
                (glow::TEXTURE_MIN_FILTER, filter),
                (glow::TEXTURE_MAG_FILTER, filter),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_SWIZZLE_R, glow::BLUE),
                (glow::TEXTURE_SWIZZLE_B, glow::RED),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
            }
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, width, height);
            if let Some(pixels) = pixels {
                self.fill(
                    Rect {
                        x0: 0,
                        y0: 0,
                        x1: width,
                        y1: height,
                    },
                    width,
                    pixels,
                );
            }
            texture
        }
    }

    /// Copies `area` out of `pixels`, which has rows of `stride`, to the same place in the bound texture.
    unsafe fn fill(&self, area: Rect, stride: i32, pixels: &[u32]) {
        let gl = &self.gl;
        unsafe {
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, stride);
            gl.pixel_store_i32(glow::UNPACK_SKIP_PIXELS, area.x0);
            gl.pixel_store_i32(glow::UNPACK_SKIP_ROWS, area.y0);
            gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                area.x0,
                area.y0,
                area.x1 - area.x0,
                area.y1 - area.y0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(bytemuck::cast_slice(pixels))),
            );
        }
    }
}

unsafe fn program(gl: &glow::Context, vertex: &str, fragment: &str) -> Result<Program, String> {
    unsafe {
        let program = gl.create_program()?;
        for (kind, source) in [
            (glow::VERTEX_SHADER, vertex),
            (glow::FRAGMENT_SHADER, fragment),
        ] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        let place = |name: &str| gl.get_uniform_location(program, name);
        Ok(Program {
            screen: place("screen"),
            area: place("box"),
            strength: place("strength"),
            program,
        })
    }
}

/// What the flakes and the piles of one monitor are drawn with.
pub struct Stage {
    gpu: Rc<Gpu>,
    atlas: glow::Texture,
    /// For each picture and each of its levels, the corner and the size in the atlas.
    places: Vec<Vec<[f32; 4]>>,
    piles: Vec<(PileKey, glow::Texture, Rect)>,
    /// Which version of the piles the textures show.
    version: u64,
}

impl Stage {
    pub fn new(gpu: &Rc<Gpu>, painter: &Painter) -> Self {
        /// Empty texels around each picture.
        const FRAME: usize = 2;
        let mut levels: Vec<(usize, usize, usize)> = painter
            .pictures()
            .enumerate()
            .flat_map(|(p, picture)| {
                let sizes = picture.levels.iter().enumerate();
                sizes.map(move |(l, level)| (level.size, p, l))
            })
            .collect();
        // In rows, the tallest first.
        levels.sort_unstable_by(|a, b| b.cmp(a));
        let width = levels
            .first()
            .map_or(1, |(size, ..)| size + 2 * FRAME)
            .max(1024);
        let (mut x, mut y, mut tall) = (0, 0, 0);
        let mut places: Vec<Vec<[f32; 4]>> = painter
            .pictures()
            .map(|picture| vec![[0.0; 4]; picture.levels.len()])
            .collect();
        for (size, p, l) in &levels {
            let side = size + 2 * FRAME;
            if x + side > width {
                (x, y, tall) = (0, y + tall, 0);
            }
            places[*p][*l] = [(x + FRAME) as f32, (y + FRAME) as f32, *size as f32, 0.0];
            x += side;
            tall = tall.max(side);
        }
        let height = y + tall;
        let mut pixels = vec![0u32; width * height];
        for (picture, places) in painter.pictures().zip(&places) {
            for (level, [x, y, ..]) in picture.levels.iter().zip(places) {
                for (row, line) in level.pixels.chunks(level.size).enumerate() {
                    let at = (*y as usize + row) * width + *x as usize;
                    pixels[at..at + level.size].copy_from_slice(line);
                }
            }
        }
        // Safety: the context is current, and the pixels fill the texture.
        let atlas =
            unsafe { gpu.texture(width as i32, height as i32, Some(&pixels), glow::LINEAR) };
        Self {
            gpu: gpu.clone(),
            atlas,
            places,
            piles: Vec::new(),
            version: 0,
        }
    }

    /// Brings the textures of the piles up to date.
    fn update_piles(&mut self, painter: &Painter) {
        if self.version == painter.version() {
            return;
        }
        let gpu = &self.gpu;
        let mut old = std::mem::take(&mut self.piles);
        for art in painter.piles() {
            let rect = art.rect();
            if rect.is_empty() {
                continue;
            }
            let (width, height) = (rect.x1 - rect.x0, rect.y1 - rect.y0);
            let known = old.iter().position(|(key, ..)| *key == art.key);
            // Safety: the context is current, and a picture has as many pixels as its box.
            unsafe {
                if let Some(at) = known {
                    let (key, texture, was) = old.swap_remove(at);
                    if was == rect {
                        gpu.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                        for stale in painter.stale(self.version) {
                            let part = stale.intersect(rect);
                            if !part.is_empty() {
                                let part = Rect {
                                    x0: part.x0 - rect.x0,
                                    y0: part.y0 - rect.y0,
                                    x1: part.x1 - rect.x0,
                                    y1: part.y1 - rect.y0,
                                };
                                gpu.fill(part, width, art.pixels());
                            }
                        }
                        self.piles.push((key, texture, rect));
                        continue;
                    }
                    gpu.gl.delete_texture(texture);
                }
                let texture = gpu.texture(width, height, Some(art.pixels()), glow::NEAREST);
                self.piles.push((art.key, texture, rect));
            }
        }
        for (_, texture, _) in old {
            // Safety: as above.
            unsafe { gpu.gl.delete_texture(texture) };
        }
        self.version = painter.version();
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        // Safety: the context is current, and nobody else has these.
        unsafe {
            self.gpu.gl.delete_texture(self.atlas);
            for (_, texture, _) in &self.piles {
                self.gpu.gl.delete_texture(*texture);
            }
        }
    }
}

/// A surface to draw on.
pub struct Window {
    gpu: Rc<Gpu>,
    window: *mut c_void,
    surface: egl::Surface,
    size: (i32, i32),
}

impl Window {
    /// `surface` has to stay alive for as long as the window. The size is in pixels.
    pub fn new(gpu: &Rc<Gpu>, surface: &WlSurface, size: (i32, i32)) -> Result<Self, String> {
        // Safety: the surface is alive, and `Drop` takes everything apart in the right order.
        unsafe {
            let create: Symbol<CreateWindow> = gpu
                .windows
                .get(b"wl_egl_window_create")
                .map_err(|e| e.to_string())?;
            let window = create(surface.id().as_ptr().cast(), size.0, size.1);
            let surface = gpu
                .egl
                .create_window_surface(gpu.display, gpu.config, window.cast(), None)
                .map_err(|e| e.to_string())?;
            let window = Self {
                gpu: gpu.clone(),
                window,
                surface,
                size,
            };
            window.enter()?;
            // We have a clock of our own, and the compositor tells us when it is ready.
            let _ = gpu.egl.swap_interval(gpu.display, 0);
            Ok(window)
        }
    }

    fn enter(&self) -> Result<(), String> {
        let Gpu {
            egl,
            display,
            context,
            ..
        } = &*self.gpu;
        egl.make_current(
            *display,
            Some(self.surface),
            Some(self.surface),
            Some(*context),
        )
        .map_err(|e| e.to_string())
    }

    pub fn draw(&self, stage: &mut Stage, painter: &Painter, items: &[Item], piles: bool) {
        self.enter().expect("a working GPU");
        stage.update_piles(painter);
        let gl = &self.gpu.gl;
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        // Safety: the context is current, and all of these objects belong to it.
        unsafe {
            gl.viewport(0, 0, self.size.0, self.size.1);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);

            if piles {
                let program = &self.gpu.piles;
                gl.use_program(Some(program.program));
                gl.bind_vertex_array(Some(self.gpu.no_layout));
                gl.uniform_2_f32(program.screen.as_ref(), w, h);
                for (key, texture, rect) in &stage.piles {
                    let strength = painter
                        .piles()
                        .iter()
                        .find(|art| art.key == *key)
                        .map_or(0.0, |art| art.strength());
                    let [x0, y0, x1, y1] = [rect.x0, rect.y0, rect.x1, rect.y1].map(|c| c as f32);
                    gl.bind_texture(glow::TEXTURE_2D, Some(*texture));
                    gl.uniform_4_f32(program.area.as_ref(), x0, y0, x1, y1);
                    gl.uniform_1_f32(program.strength.as_ref(), strength);
                    gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                }
            }

            let instances: Vec<Instance> = items
                .iter()
                .filter(|item| item.alpha() >= 1.0 / 512.0)
                .map(|item| {
                    let (picture, level) = painter.picture_of(item);
                    let Placement { x, y, half, matrix } = item.place();
                    let [r, g, b] = item.tint().map(|c| c * item.alpha());
                    Instance {
                        place: [x, y, half, 0.0],
                        matrix,
                        source: stage.places[picture][level],
                        tint: [r, g, b, item.alpha()],
                    }
                })
                .collect();
            let program = &self.gpu.flakes;
            gl.use_program(Some(program.program));
            gl.uniform_2_f32(program.screen.as_ref(), w, h);
            gl.bind_vertex_array(Some(self.gpu.flake_layout));
            gl.bind_texture(glow::TEXTURE_2D, Some(stage.atlas));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.gpu.instances));
            let bytes = bytemuck::cast_slice(&instances);
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
            gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, instances.len() as i32);
        }
    }

    /// Hands the picture to the compositor and tells it which parts are new. This commits the surface.
    pub fn present(&self, damage: &[Rect]) {
        // EGL counts rows from the bottom.
        let rects: Vec<i32> = damage
            .iter()
            .flat_map(|r| [r.x0, self.size.1 - r.y1, r.x1 - r.x0, r.y1 - r.y0])
            .collect();
        let (display, surface) = (self.gpu.display.as_ptr(), self.surface.as_ptr());
        // Safety: both are alive, and there are four numbers for each rectangle.
        unsafe { (self.gpu.swap)(display, surface, rects.as_ptr(), damage.len() as i32) };
    }

    /// The picture as it is before it is presented, for tests.
    #[cfg(test)]
    pub fn pixels(&self) -> Vec<u32> {
        let mut bytes = vec![0u8; (self.size.0 * self.size.1 * 4) as usize];
        let target = glow::PixelPackData::Slice(Some(&mut bytes));
        // Safety: the buffer is large enough.
        unsafe {
            let (w, h) = self.size;
            self.gpu
                .gl
                .read_pixels(0, 0, w, h, glow::RGBA, glow::UNSIGNED_BYTE, target);
        }
        bytes
            .chunks_exact(self.size.0 as usize * 4)
            .rev()
            .flat_map(|row| row.chunks_exact(4))
            .map(|p| u32::from_be_bytes([p[3], p[0], p[1], p[2]]))
            .collect()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let Gpu {
            egl,
            display,
            context,
            windows,
            ..
        } = &*self.gpu;
        // The context stays current, because textures are deleted in between.
        let _ = egl.make_current(*display, None, None, Some(*context));
        let _ = egl.destroy_surface(*display, self.surface);
        // Safety: the window came from the same library, and its surface is gone.
        unsafe {
            if let Ok(destroy) = windows.get::<DestroyWindow>(b"wl_egl_window_destroy") {
                destroy(self.window);
            }
        }
    }
}
