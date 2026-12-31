//! Draws the scene with OpenGL ES in one instanced draw call, and presents it with precise damage,
//! which wgpu has no way to do.

use crate::paint::{Item, Painter};
use crate::raster::Rect;
use crate::sprites::{self, Shape};
use glow::HasContext;
use khronos_egl as egl;
use std::ffi::c_void;
use wayland_client::{Connection, Proxy, protocol::wl_surface::WlSurface};

type Egl = egl::DynamicInstance<egl::EGL1_5>;
type SwapWithDamage =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *const i32, i32) -> u32;

const SHAPES: [Shape; 7] = [
    Shape::Dot,
    Shape::Soft,
    Shape::Bokeh,
    Shape::Crystal(0),
    Shape::Crystal(1),
    Shape::Crystal(2),
    Shape::Glint,
];

/// One flake as the vertex shader reads it.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Instance {
    pub center: [f32; 2],
    pub half: f32,
    pub rotation: f32,
    pub alpha: f32,
    pub layer: f32,
}

impl Instance {
    pub fn of(item: &Item) -> Self {
        Self {
            center: [item.at.x, item.at.y],
            half: item.at.half,
            rotation: item.at.spin,
            alpha: item.alpha,
            layer: layer(item.shape),
        }
    }
}

fn layer(shape: Shape) -> f32 {
    match shape {
        Shape::Dot => 0.0,
        Shape::Soft => 1.0,
        Shape::Bokeh => 2.0,
        Shape::Crystal(i) => 3.0 + (i % 3) as f32,
        Shape::Glint => 6.0,
    }
}

const FLAKE_VERTEX: &str = r#"#version 300 es
layout(location = 0) in vec4 place;
layout(location = 1) in vec2 look;
uniform vec2 screen;
out vec3 uv;
out float alpha;
void main() {
    vec2 corner = vec2(gl_VertexID & 1, gl_VertexID >> 1);
    vec2 local = (corner * 2.0 - 1.0) * place.z;
    float s = sin(place.w), c = cos(place.w);
    vec2 at = place.xy + vec2(local.x * c - local.y * s, local.x * s + local.y * c);
    gl_Position = vec4(at / screen * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
    uv = vec3(corner, look.y);
    alpha = look.x;
}"#;
const FLAKE_FRAGMENT: &str = r#"#version 300 es
precision mediump float;
precision mediump sampler2DArray;
uniform sampler2DArray shapes;
uniform vec3 color;
in vec3 uv;
in float alpha;
out vec4 pixel;
void main() {
    float a = texture(shapes, uv).r * alpha;
    pixel = vec4(color * a, a);
}"#;
const PILE_VERTEX: &str = r#"#version 300 es
uniform vec2 screen;
uniform vec4 box;
out vec2 uv;
void main() {
    uv = vec2(gl_VertexID & 1, gl_VertexID >> 1);
    vec2 at = mix(box.xy, box.zw, uv);
    gl_Position = vec4(at / screen * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
}"#;
const PILE_FRAGMENT: &str = r#"#version 300 es
precision mediump float;
uniform sampler2D image;
in vec2 uv;
out vec4 pixel;
void main() { pixel = texture(image, uv).bgra; }"#;

pub struct Gl {
    egl: Egl,
    display: egl::Display,
    surface: egl::Surface,
    context: egl::Context,
    swap: SwapWithDamage,
    gl: glow::Context,
    flakes: glow::Program,
    piles: glow::Program,
    vao: glow::VertexArray,
    empty: glow::VertexArray,
    buffer: glow::Buffer,
    shapes: glow::Texture,
    pictures: Vec<glow::Texture>,
    version: u64,
    size: (i32, i32),
    color: [f32; 3],
    _window: libloading::Library,
}

impl Gl {
    pub fn new(connection: &Connection, surface: &WlSurface, size: (u32, u32), color: [u8; 3]) -> Self {
        unsafe {
            let library = libloading::Library::new("libEGL.so.1").expect("libEGL");
            let egl = Egl::load_required_from(library).expect("EGL 1.5");
            const PLATFORM_WAYLAND: egl::Enum = 0x31D8;
            let display = egl
                .get_platform_display(
                    PLATFORM_WAYLAND,
                    connection.backend().display_ptr().cast(),
                    &[egl::ATTRIB_NONE],
                )
                .expect("an EGL display");
            egl.initialize(display).expect("EGL");
            egl.bind_api(egl::OPENGL_ES_API).expect("OpenGL ES");
            let config = egl
                .choose_first_config(
                    display,
                    &[
                        egl::RED_SIZE, 8, egl::GREEN_SIZE, 8, egl::BLUE_SIZE, 8, egl::ALPHA_SIZE, 8,
                        egl::RENDERABLE_TYPE, egl::OPENGL_ES3_BIT, egl::NONE,
                    ],
                )
                .expect("a config")
                .expect("a config with alpha");
            let context = egl
                .create_context(display, config, None, &[egl::CONTEXT_CLIENT_VERSION, 3, egl::NONE])
                .expect("a context");
            let window_library = libloading::Library::new("libwayland-egl.so.1").expect("libwayland-egl");
            let create: libloading::Symbol<unsafe extern "C" fn(*mut c_void, i32, i32) -> *mut c_void> =
                window_library.get(b"wl_egl_window_create").expect("wl_egl_window_create");
            let window = create(surface.id().as_ptr().cast(), size.0 as i32, size.1 as i32);
            let egl_surface = egl
                .create_window_surface(display, config, window.cast(), None)
                .expect("a window surface");
            egl.make_current(display, Some(egl_surface), Some(egl_surface), Some(context))
                .expect("make current");
            // Our own clock decides when to draw.
            egl.swap_interval(display, 0).expect("swap interval");
            let swap = egl
                .get_proc_address("eglSwapBuffersWithDamageKHR")
                .expect("eglSwapBuffersWithDamageKHR");
            let swap = std::mem::transmute::<extern "system" fn(), SwapWithDamage>(swap);
            let gl = glow::Context::from_loader_function(|name| {
                egl.get_proc_address(name).map_or(std::ptr::null(), |f| f as *const c_void)
            });
            eprintln!("renderer: {}", gl.get_parameter_string(glow::RENDERER));

            let program = |vertex: &str, fragment: &str| {
                let program = gl.create_program().unwrap();
                for (kind, source) in [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)] {
                    let shader = gl.create_shader(kind).unwrap();
                    gl.shader_source(shader, source);
                    gl.compile_shader(shader);
                    assert!(gl.get_shader_compile_status(shader), "{}", gl.get_shader_info_log(shader));
                    gl.attach_shader(program, shader);
                }
                gl.link_program(program);
                assert!(gl.get_program_link_status(program), "{}", gl.get_program_info_log(program));
                program
            };
            let flakes = program(FLAKE_VERTEX, FLAKE_FRAGMENT);
            let piles = program(PILE_VERTEX, PILE_FRAGMENT);

            let shapes = gl.create_texture().unwrap();
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(shapes));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            const SIDE: i32 = 96;
            gl.tex_storage_3d(glow::TEXTURE_2D_ARRAY, 6, glow::R8, SIDE, SIDE, SHAPES.len() as i32);
            for (i, shape) in SHAPES.into_iter().enumerate() {
                let alpha: Vec<u8> = sprites::rasterize(shape, SIDE as u32, [255; 3])
                    .chunks(4)
                    .map(|pixel| pixel[3])
                    .collect();
                gl.tex_sub_image_3d(
                    glow::TEXTURE_2D_ARRAY, 0, 0, 0, i as i32, SIDE, SIDE, 1, glow::RED,
                    glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(&alpha)),
                );
            }
            gl.generate_mipmap(glow::TEXTURE_2D_ARRAY);
            gl.tex_parameter_i32(glow::TEXTURE_2D_ARRAY, glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32);
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);

            let vao = gl.create_vertex_array().unwrap();
            let empty = gl.create_vertex_array().unwrap();
            let buffer = gl.create_buffer().unwrap();
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            let stride = std::mem::size_of::<Instance>() as i32;
            for (index, count, offset) in [(0, 4, 0), (1, 2, 16)] {
                gl.enable_vertex_attrib_array(index);
                gl.vertex_attrib_pointer_f32(index, count, glow::FLOAT, false, stride, offset);
                gl.vertex_attrib_divisor(index, 1);
            }
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.viewport(0, 0, size.0 as i32, size.1 as i32);

            Self {
                egl, display, surface: egl_surface, context, swap, gl, flakes, piles, vao, empty, buffer, shapes,
                pictures: Vec::new(),
                version: 0,
                size: (size.0 as i32, size.1 as i32),
                color: color.map(|c| c as f32 / 255.0),
                _window: window_library,
            }
        }
    }

    pub fn draw(&mut self, painter: &Painter, instances: &[Instance]) {
        let gl = &self.gl;
        unsafe {
            if self.version != painter.version() {
                self.version = painter.version();
                for texture in self.pictures.drain(..) {
                    gl.delete_texture(texture);
                }
                for (rect, pixels) in painter.pictures() {
                    let texture = gl.create_texture().unwrap();
                    gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                    gl.tex_image_2d(
                        glow::TEXTURE_2D, 0, glow::RGBA8 as i32, rect.x1 - rect.x0, rect.y1 - rect.y0, 0,
                        glow::RGBA, glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(bytemuck::cast_slice(pixels))),
                    );
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
                    self.pictures.push(texture);
                }
            }

            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            let screen = (self.size.0 as f32, self.size.1 as f32);

            gl.use_program(Some(self.piles));
            gl.uniform_2_f32(gl.get_uniform_location(self.piles, "screen").as_ref(), screen.0, screen.1);
            let place = gl.get_uniform_location(self.piles, "box");
            gl.bind_vertex_array(Some(self.empty));
            for ((rect, _), texture) in painter.pictures().zip(&self.pictures) {
                gl.bind_texture(glow::TEXTURE_2D, Some(*texture));
                gl.uniform_4_f32(
                    place.as_ref(), rect.x0 as f32, rect.y0 as f32, rect.x1 as f32, rect.y1 as f32,
                );
                gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            }

            gl.use_program(Some(self.flakes));
            gl.uniform_2_f32(gl.get_uniform_location(self.flakes, "screen").as_ref(), screen.0, screen.1);
            let [r, g, b] = self.color;
            gl.uniform_3_f32(gl.get_uniform_location(self.flakes, "color").as_ref(), r, g, b);
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(self.shapes));
            gl.bind_vertex_array(Some(self.vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.buffer));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytemuck::cast_slice(instances), glow::STREAM_DRAW);
            gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, instances.len() as i32);
        }
    }

    /// Presents the frame and tells the compositor which parts of it are new.
    pub fn present(&self, damage: &[Rect]) {
        // EGL counts rows from the bottom.
        let rects: Vec<i32> = damage
            .iter()
            .flat_map(|r| [r.x0, self.size.1 - r.y1, r.x1 - r.x0, r.y1 - r.y0])
            .collect();
        unsafe {
            (self.swap)(self.display.as_ptr(), self.surface.as_ptr(), rects.as_ptr(), damage.len() as i32);
        }
    }
}
