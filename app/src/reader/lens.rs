//! The pointer's lens drawn by a shader from the page's own sheet, its colours made more
//! vivid on the GPU: no second, vivid copy of every sheet is kept. Without it (another
//! renderer, or no GLSL 1.40 / ES 3.00) the sheets come with that copy as before.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui_glow::{CallbackFn, ShaderVersion};
use eframe::glow::{self, HasContext as _};
use egui::{Mesh, PaintCallback, Shape};

struct Shader {
    program: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ibo: glow::Buffer,
}

static READY: AtomicBool = AtomicBool::new(false);

thread_local! {
    static SHADER: RefCell<Option<Shader>> = const { RefCell::new(None) };
}

/// Whether the lens is drawn by the shader (else sheets need their vivid copy).
pub fn ready() -> bool {
    READY.load(Ordering::Relaxed)
}

/// Make the shader, on the thread that paints.
pub fn init(gl: Option<&glow::Context>) {
    let Some(shader) = gl.and_then(|gl| unsafe { Shader::new(gl) }) else { return };
    SHADER.with(|s| *s.borrow_mut() = Some(shader));
    READY.store(true, Ordering::Relaxed);
}

/// `mesh` (quads of the sheet `mesh.texture_id`) drawn with its colours boosted as `pointer::boosted` does.
pub fn shape(mut mesh: Mesh, boost: (f32, f32), opacity: f32) -> Shape {
    if opacity < 1.0 {
        mesh.vertices.iter_mut().for_each(|v| v.color = v.color.gamma_multiply(opacity));
    }
    let m = crate::pointer::matrix(boost);
    // Column-major, as GLSL takes it.
    let matrix = [m[0][0], m[1][0], m[2][0], m[0][1], m[1][1], m[2][1], m[0][2], m[1][2], m[2][2]];
    let rect = mesh.calc_bounds();
    let callback = CallbackFn::new(move |info, painter| {
        let Some(texture) = painter.texture(mesh.texture_id) else { return };
        let gl = painter.gl();
        SHADER.with(|s| {
            if let Some(s) = &*s.borrow() {
                unsafe { s.draw(gl, &mesh, texture, &matrix, info.screen_size_px, info.pixels_per_point) };
            }
        });
    });
    Shape::Callback(PaintCallback { rect, callback: Arc::new(callback) })
}

impl Shader {
    unsafe fn new(gl: &glow::Context) -> Option<Self> {
        let version = ShaderVersion::get(gl);
        if !matches!(version, ShaderVersion::Gl140 | ShaderVersion::Es300) {
            return None;
        }
        let head = match version {
            ShaderVersion::Es300 => format!("{}precision highp float;\n", version.version_declaration()),
            _ => version.version_declaration().to_owned(),
        };
        let vertex = "uniform vec2 u_screen;
in vec2 a_pos; in vec2 a_tc; in vec4 a_rgba;
out vec2 v_tc; out vec4 v_rgba;
void main() {
    gl_Position = vec4(2.0 * a_pos.x / u_screen.x - 1.0, 1.0 - 2.0 * a_pos.y / u_screen.y, 0.0, 1.0);
    v_tc = a_tc; v_rgba = a_rgba;
}";
        let fragment = "uniform sampler2D u_sampler; uniform mat3 u_boost;
in vec2 v_tc; in vec4 v_rgba; out vec4 f_color;
void main() {
    vec4 t = texture(u_sampler, v_tc);
    f_color = v_rgba * vec4(clamp(u_boost * t.rgb, 0.0, t.a), t.a);
}";
        unsafe {
            let program = gl.create_program().ok()?;
            let mut shaders = vec![];
            for (kind, source) in [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)] {
                let shader = gl.create_shader(kind).ok()?;
                gl.shader_source(shader, &format!("{head}{source}"));
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    eprintln!("quran-eg: lens shader: {}", gl.get_shader_info_log(shader));
                    return None;
                }
                gl.attach_shader(program, shader);
                shaders.push(shader);
            }
            for (i, name) in ["a_pos", "a_tc", "a_rgba"].into_iter().enumerate() {
                gl.bind_attrib_location(program, i as u32, name);
            }
            gl.link_program(program);
            for shader in shaders {
                gl.detach_shader(program, shader);
                gl.delete_shader(shader);
            }
            if !gl.get_program_link_status(program) {
                eprintln!("quran-eg: lens shader: {}", gl.get_program_info_log(program));
                return None;
            }
            let (vao, vbo, ibo) = (gl.create_vertex_array().ok()?, gl.create_buffer().ok()?, gl.create_buffer().ok()?);
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            use egui::epaint::Vertex;
            let stride = size_of::<Vertex>() as i32;
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, stride, std::mem::offset_of!(Vertex, pos) as i32);
            gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, stride, std::mem::offset_of!(Vertex, uv) as i32);
            gl.vertex_attrib_pointer_f32(2, 4, glow::UNSIGNED_BYTE, true, stride, std::mem::offset_of!(Vertex, color) as i32);
            (0..3).for_each(|i| gl.enable_vertex_attrib_array(i));
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ibo));
            gl.bind_vertex_array(None);
            Some(Self { program, vao, vbo, ibo })
        }
    }

    unsafe fn draw(&self, gl: &glow::Context, mesh: &Mesh, texture: glow::Texture, matrix: &[f32; 9], [w, h]: [u32; 2], ppp: f32) {
        unsafe {
            gl.viewport(0, 0, w as i32, h as i32);
            gl.use_program(Some(self.program));
            gl.uniform_2_f32(gl.get_uniform_location(self.program, "u_screen").as_ref(), w as f32 / ppp, h as f32 / ppp);
            gl.uniform_1_i32(gl.get_uniform_location(self.program, "u_sampler").as_ref(), 0);
            gl.uniform_matrix_3_f32_slice(gl.get_uniform_location(self.program, "u_boost").as_ref(), false, matrix);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.bind_vertex_array(Some(self.vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytemuck::cast_slice(&mesh.vertices), glow::STREAM_DRAW);
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(self.ibo));
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, bytemuck::cast_slice(&mesh.indices), glow::STREAM_DRAW);
            gl.draw_elements(glow::TRIANGLES, mesh.indices.len() as i32, glow::UNSIGNED_INT, 0);
            gl.bind_vertex_array(None);
        }
    }
}
