//! An OpenGL context that draws on a Wayland surface.

use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;

use gpui::Rgba;
use khronos_egl as egl;
use wayland_client::Proxy;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_sys::egl::{is_lib_available, wayland_egl_handle, wl_egl_window};
use wayland_sys::ffi_dispatch;

/// `EGL_PLATFORM_WAYLAND_KHR`
const PLATFORM_WAYLAND: egl::Enum = 0x31D8;
const GL_RENDERER: u32 = 0x1F01;
const GL_SCISSOR_TEST: u32 = 0x0C11;
const GL_COLOR_BUFFER_BIT: u32 = 0x4000;

pub(super) type Egl = egl::DynamicInstance<egl::EGL1_5>;

/// libEGL, or `None` if it is missing or older than 1.5. Never unloaded.
pub(super) fn egl() -> Option<&'static Egl> {
    static EGL: OnceLock<Option<Egl>> = OnceLock::new();
    EGL.get_or_init(|| {
        // SAFETY: Loads the system's EGL library, whose initializers are trusted.
        unsafe { Egl::load_required() }
            .inspect_err(|err| eprintln!("gpu_video: cannot load EGL 1.5: {err}"))
            .ok()
    })
    .as_ref()
}

pub(super) unsafe extern "C" fn gl_proc_address(
    _ctx: *mut c_void,
    name: *const c_char,
) -> *mut c_void {
    // SAFETY: libmpv passes a NUL-terminated symbol name.
    let name = unsafe { CStr::from_ptr(name) };
    let function = egl()
        .zip(name.to_str().ok())
        .and_then(|(egl, name)| egl.get_proc_address(name));
    function.map_or(std::ptr::null_mut(), |f| f as *mut c_void)
}

/// # Safety
/// `F` must be the function pointer type of `name`.
unsafe fn load<F: Copy>(egl: &Egl, name: &str) -> Option<F> {
    let function = egl.get_proc_address(name)?;
    assert_eq!(size_of::<F>(), size_of_val(&function));
    // SAFETY: Both are function pointers, and the caller vouches for the signature.
    Some(unsafe { std::mem::transmute_copy(&function) })
}

/// The few functions used besides mpv's own rendering.
pub(super) struct Gl {
    get_string: unsafe extern "C" fn(u32) -> *const c_char,
    enable: unsafe extern "C" fn(u32),
    disable: unsafe extern "C" fn(u32),
    scissor: unsafe extern "C" fn(i32, i32, i32, i32),
    clear_color: unsafe extern "C" fn(f32, f32, f32, f32),
    clear: unsafe extern "C" fn(u32),
    finish: unsafe extern "C" fn(),
}

impl Gl {
    fn load(egl: &Egl) -> Option<Self> {
        // SAFETY: The field types match the OpenGL functions of these names.
        unsafe {
            Some(Self {
                get_string: load(egl, "glGetString")?,
                enable: load(egl, "glEnable")?,
                disable: load(egl, "glDisable")?,
                scissor: load(egl, "glScissor")?,
                clear_color: load(egl, "glClearColor")?,
                clear: load(egl, "glClear")?,
                finish: load(egl, "glFinish")?,
            })
        }
    }

    /// Fills rectangles of the default framebuffer.
    pub(super) fn fill(&self, rects: &[[i32; 4]], color: Rgba) {
        // SAFETY: Called with a current context; the scissor test is off by default, which
        // is what mpv expects.
        unsafe {
            (self.clear_color)(color.r, color.g, color.b, 1.0);
            (self.enable)(GL_SCISSOR_TEST);
            for &[x, y, w, h] in rects.iter().filter(|[_, _, w, h]| *w > 0 && *h > 0) {
                (self.scissor)(x, y, w, h);
                (self.clear)(GL_COLOR_BUFFER_BIT);
            }
            (self.disable)(GL_SCISSOR_TEST);
            (self.clear_color)(0.0, 0.0, 0.0, 0.0);
        }
    }

    /// Waits until everything is drawn.
    pub(super) fn finish(&self) {
        // SAFETY: Called with a current context.
        unsafe { (self.finish)() };
    }

    pub(super) fn renderer(&self) -> String {
        // SAFETY: Called with a current context; the string is static or null.
        unsafe {
            let name = (self.get_string)(GL_RENDERER);
            if name.is_null() {
                return String::new();
            }
            CStr::from_ptr(name).to_string_lossy().into_owned()
        }
    }
}

/// mpv's own software path is faster than OpenGL on the CPU.
pub(super) fn is_software_gl(renderer: &str) -> bool {
    ["llvmpipe", "softpipe", "swrast", "SwiftShader"]
        .iter()
        .any(|name| renderer.contains(name))
}

pub(super) struct GlSurface {
    egl: &'static Egl,
    pub(super) gl: Gl,
    api: egl::Enum,
    display: egl::Display,
    context: egl::Context,
    surface: egl::Surface,
    window: *mut wl_egl_window,
}

impl GlSurface {
    pub(super) fn new(
        egl: &'static Egl,
        display: *mut c_void,
        surface: &WlSurface,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(is_lib_available(), "libwayland-egl is missing");
        // The display is never terminated: GPUI's renderer may use the same one.
        // SAFETY: `display` is GPUI's live `wl_display`.
        let display =
            unsafe { egl.get_platform_display(PLATFORM_WAYLAND, display, &[egl::ATTRIB_NONE])? };
        egl.initialize(display)?;
        let (api, config, context) = create_context(egl, display)
            .ok_or_else(|| anyhow::anyhow!("no usable OpenGL context"))?;

        // SAFETY: `surface` is alive and outlives the window, which outlives the EGL surface.
        let window = unsafe {
            ffi_dispatch!(
                wayland_egl_handle(),
                wl_egl_window_create,
                surface.id().as_ptr(),
                1,
                1
            )
        };
        let created = if window.is_null() {
            Err(anyhow::anyhow!("wl_egl_window_create failed"))
        } else {
            // SAFETY: The window was just created for this display.
            unsafe { egl.create_window_surface(display, config, window.cast(), None) }
                .map_err(Into::into)
        };
        let loaded = Gl::load(egl).ok_or_else(|| anyhow::anyhow!("OpenGL functions are missing"));
        match (created, loaded) {
            (Ok(surface), Ok(gl)) => Ok(Self {
                egl,
                gl,
                api,
                display,
                context,
                surface,
                window,
            }),
            (surface, gl) => {
                let error = surface.as_ref().err().map(ToString::to_string);
                if let Ok(surface) = surface {
                    let _ = egl.destroy_surface(display, surface);
                }
                let _ = egl.destroy_context(display, context);
                destroy_window(window);
                anyhow::bail!(
                    error
                        .or(gl.err().map(|e| e.to_string()))
                        .unwrap_or_default()
                )
            }
        }
    }

    pub(super) fn make_current(&self) -> Result<(), egl::Error> {
        // The selected API is a property of the thread.
        self.egl.bind_api(self.api)?;
        let surface = Some(self.surface);
        self.egl
            .make_current(self.display, surface, surface, Some(self.context))
    }

    pub(super) fn release_current(&self) {
        let _ = self.egl.bind_api(self.api);
        let _ = self.egl.make_current(self.display, None, None, None);
    }

    pub(super) fn resize(&self, (width, height): (u32, u32)) {
        // SAFETY: Called by the thread that renders; the window lives as long as `self`.
        unsafe {
            ffi_dispatch!(
                wayland_egl_handle(),
                wl_egl_window_resize,
                self.window,
                width as i32,
                height as i32,
                0,
                0
            );
        }
    }

    /// Makes [`Self::swap`] not wait for the display.
    pub(super) fn disable_vsync(&self) -> Result<(), egl::Error> {
        self.egl.swap_interval(self.display, 0)
    }

    /// Presents the back buffer. Without a swap interval this does not wait for the
    /// compositor to show it, which would take forever for a window nobody sees.
    pub(super) fn swap(&self) -> Result<(), egl::Error> {
        self.egl.swap_buffers(self.display, self.surface)
    }

    pub(super) fn destroy(&self) {
        self.release_current();
        let _ = self.egl.destroy_surface(self.display, self.surface);
        let _ = self.egl.destroy_context(self.display, self.context);
        destroy_window(self.window);
    }
}

fn destroy_window(window: *mut wl_egl_window) {
    if !window.is_null() {
        // SAFETY: Its EGL surface is gone, and no caller uses the pointer afterwards.
        unsafe { ffi_dispatch!(wayland_egl_handle(), wl_egl_window_destroy, window) };
    }
}

/// Prefers desktop OpenGL and settles for OpenGL ES.
fn create_context(
    egl: &Egl,
    display: egl::Display,
) -> Option<(egl::Enum, egl::Config, egl::Context)> {
    let core = [
        egl::CONTEXT_MAJOR_VERSION,
        3,
        egl::CONTEXT_MINOR_VERSION,
        2,
        egl::CONTEXT_OPENGL_PROFILE_MASK,
        egl::CONTEXT_OPENGL_CORE_PROFILE_BIT,
        egl::NONE,
    ];
    let es = |version| [egl::CONTEXT_MAJOR_VERSION, version, egl::NONE];
    let variants: [(egl::Enum, egl::Int, &[egl::Int]); 3] = [
        (egl::OPENGL_API, egl::OPENGL_BIT, &core),
        (egl::OPENGL_ES_API, egl::OPENGL_ES3_BIT, &es(3)),
        (egl::OPENGL_ES_API, egl::OPENGL_ES2_BIT, &es(2)),
    ];
    variants
        .into_iter()
        .find_map(|(api, renderable, attributes)| {
            egl.bind_api(api).ok()?;
            let config = choose_config(egl, display, renderable)?;
            let context = egl.create_context(display, config, None, attributes).ok()?;
            Some((api, config, context))
        })
}

/// An 8-bit config, if possible without an alpha channel.
fn choose_config(egl: &Egl, display: egl::Display, renderable: egl::Int) -> Option<egl::Config> {
    let wanted = [
        egl::SURFACE_TYPE,
        egl::WINDOW_BIT,
        egl::RENDERABLE_TYPE,
        renderable,
        egl::RED_SIZE,
        8,
        egl::GREEN_SIZE,
        8,
        egl::BLUE_SIZE,
        8,
        egl::NONE,
    ];
    let mut configs = Vec::with_capacity(egl.get_config_count(display).ok()?);
    egl.choose_config(display, &wanted, &mut configs).ok()?;
    let bits = |config, attribute| egl.get_config_attrib(display, config, attribute);
    configs
        .into_iter()
        // EGL lists deeper formats first, but the video is mapped to 8-bit sRGB.
        .filter(|&config| bits(config, egl::RED_SIZE) == Ok(8))
        .min_by_key(|&config| bits(config, egl::ALPHA_SIZE).unwrap_or(egl::Int::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn software_renderers_are_recognized() {
        assert!(is_software_gl("llvmpipe (LLVM 17.0.6, 128 bits)"));
        assert!(!is_software_gl("AMD Radeon RX 6600 (radeonsi, navi23)"));
    }
}
