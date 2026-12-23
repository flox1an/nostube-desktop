//! Creating, freeing and drawing with libmpv render contexts (software and OpenGL).

use std::ffi::{CStr, c_int, c_void};
use std::ptr;

use anyhow::{Result, anyhow};

use super::ffi::*;
use crate::gpu_video::GpuVideo;

/// Decoded frames stay on the GPU where possible; mpv falls back to software decoding.
pub(super) const HWDEC_GPU: &CStr = c"auto-safe";
/// Decoded frames are copied to main memory for the software renderer.
pub(super) const HWDEC_SOFTWARE: &CStr = c"auto-copy";

pub(super) fn create_sw_render_context(mpv: *mut MpvHandle) -> Result<*mut MpvRenderContext> {
    create_render_context(mpv, c"sw", None, None)
        .map_err(|rc| anyhow!("mpv_render_context_create(sw) failed: {}", error_string(rc)))
}

pub(super) fn create_gl_render_context(
    mpv: *mut MpvHandle,
    gpu: &GpuVideo,
) -> Option<*mut MpvRenderContext> {
    let mut init = MpvOpenglInitParams {
        get_proc_address: gpu.proc_address_fn(),
        get_proc_address_ctx: ptr::null_mut(),
    };
    // mpv would call OpenGL without a context.
    if !gpu.make_current() {
        return None;
    }
    #[cfg(target_os = "linux")]
    let native_display = gpu.va_display().map(|data| MpvRenderParam {
        param_type: MPV_RENDER_PARAM_WL_DISPLAY,
        data,
    });
    #[cfg(not(target_os = "linux"))]
    let native_display = None;
    let ctx = create_render_context(mpv, c"opengl", Some(&mut init), native_display);
    gpu.release_current();
    ctx.inspect_err(|&rc| {
        eprintln!(
            "mpv_player: mpv_render_context_create(opengl) failed: {}",
            error_string(rc)
        );
    })
    .ok()
}

pub(super) fn create_render_context(
    mpv: *mut MpvHandle,
    api: &CStr,
    gl_init: Option<&mut MpvOpenglInitParams>,
    native_display: Option<MpvRenderParam>,
) -> std::result::Result<*mut MpvRenderContext, c_int> {
    let end = || MpvRenderParam {
        param_type: MPV_RENDER_PARAM_INVALID,
        data: ptr::null_mut(),
    };
    let mut params = [
        MpvRenderParam {
            param_type: MPV_RENDER_PARAM_API_TYPE,
            data: api.as_ptr() as *mut c_void,
        },
        gl_init.map_or_else(end, |init| MpvRenderParam {
            param_type: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
            data: ptr::from_mut(init).cast(),
        }),
        native_display.unwrap_or_else(end),
        end(),
    ];
    let mut ctx: *mut MpvRenderContext = ptr::null_mut();
    // SAFETY: `mpv` is initialized; `params` is terminated by MPV_RENDER_PARAM_INVALID and
    // everything it points to outlives the call.
    let rc = unsafe { mpv_render_context_create(&mut ctx, mpv, params.as_mut_ptr()) };
    if rc < 0 || ctx.is_null() {
        Err(rc)
    } else {
        Ok(ctx)
    }
}

/// # Safety
/// No other thread may use `ctx` (or the GL context of `gpu`) any more.
pub(super) unsafe fn free_render_context(ctx: *mut MpvRenderContext, gpu: Option<&GpuVideo>) {
    if let Some(gpu) = gpu {
        gpu.make_current();
    }
    // SAFETY: Guaranteed by the caller; the GL context is current if `ctx` needs one.
    unsafe {
        mpv_render_context_set_update_callback(ctx, None, ptr::null_mut());
        mpv_render_context_free(ctx);
    }
    if let Some(gpu) = gpu {
        gpu.release_current();
        // The UI may hold on to `gpu` for longer than the window lives.
        #[cfg(target_os = "linux")]
        gpu.shutdown();
    }
}

/// Renders the current frame into a GL framebuffer; the GL context must be current.
pub(super) fn draw_to_framebuffer(
    ctx: *mut MpvRenderContext,
    fbo: u32,
    width: u32,
    height: u32,
) -> bool {
    let mut target = MpvOpenglFbo {
        fbo: fbo as c_int,
        w: width as c_int,
        h: height as c_int,
        internal_format: 0,
    };
    // Rows of a window's own framebuffer start at the bottom.
    let mut flip_y = c_int::from(fbo == 0);
    let mut params = [
        MpvRenderParam {
            param_type: MPV_RENDER_PARAM_OPENGL_FBO,
            data: ptr::from_mut(&mut target).cast(),
        },
        MpvRenderParam {
            param_type: MPV_RENDER_PARAM_FLIP_Y,
            data: ptr::from_mut(&mut flip_y).cast(),
        },
        MpvRenderParam {
            param_type: MPV_RENDER_PARAM_INVALID,
            data: ptr::null_mut(),
        },
    ];
    // SAFETY: Called on the render thread; `params` and what it points to outlive the call.
    unsafe { mpv_render_context_render(ctx, params.as_mut_ptr()) >= 0 }
}
