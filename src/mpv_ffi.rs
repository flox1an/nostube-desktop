use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::ptr;

// ---------------------------------------------------------------------------
// Verified FFI bindings against Homebrew mpv 0.42.0 headers:
//   /opt/homebrew/include/mpv/client.h  (MPV_CLIENT_API_VERSION 2.6)
//   /opt/homebrew/include/mpv/render.h
// ---------------------------------------------------------------------------

#[repr(C)]
pub(super) struct MpvHandle {
    _private: [u8; 0],
}

#[repr(C)]
pub(super) struct MpvRenderContext {
    _private: [u8; 0],
}

// enum mpv_format
#[allow(dead_code)]
pub(super) const MPV_FORMAT_NONE: c_int = 0;
#[allow(dead_code)]
pub(super) const MPV_FORMAT_STRING: c_int = 1;
pub(super) const MPV_FORMAT_FLAG: c_int = 3;
pub(super) const MPV_FORMAT_INT64: c_int = 4;
pub(super) const MPV_FORMAT_DOUBLE: c_int = 5;

// enum mpv_event_id
pub(super) const MPV_ERROR_OPTION_ERROR: c_int = -7;
pub(super) const MPV_EVENT_NONE: c_int = 0;
pub(super) const MPV_EVENT_SHUTDOWN: c_int = 1;
pub(super) const MPV_EVENT_START_FILE: c_int = 6;
pub(super) const MPV_EVENT_END_FILE: c_int = 7;
pub(super) const MPV_EVENT_FILE_LOADED: c_int = 8;
pub(super) const MPV_EVENT_VIDEO_RECONFIG: c_int = 17;
pub(super) const MPV_EVENT_PLAYBACK_RESTART: c_int = 21;

// enum mpv_end_file_reason
pub(super) const MPV_END_FILE_REASON_EOF: c_int = 0;
pub(super) const MPV_END_FILE_REASON_STOP: c_int = 2;
#[allow(dead_code)]
pub(super) const MPV_END_FILE_REASON_QUIT: c_int = 3;
pub(super) const MPV_END_FILE_REASON_ERROR: c_int = 4;

// enum mpv_render_param_type
pub(super) const MPV_RENDER_PARAM_INVALID: c_int = 0;
pub(super) const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
pub(super) const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub(super) const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
pub(super) const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;
#[cfg(target_os = "linux")]
pub(super) const MPV_RENDER_PARAM_WL_DISPLAY: c_int = 9;
pub(super) const MPV_RENDER_PARAM_SW_SIZE: c_int = 17;
pub(super) const MPV_RENDER_PARAM_SW_FORMAT: c_int = 18;
pub(super) const MPV_RENDER_PARAM_SW_STRIDE: c_int = 19;
pub(super) const MPV_RENDER_PARAM_SW_POINTER: c_int = 20;

// enum mpv_render_update_flag
pub(super) const MPV_RENDER_UPDATE_FRAME: u64 = 1 << 0;

#[repr(C)]
pub(super) struct MpvEvent {
    pub(super) event_id: c_int,
    pub(super) error: c_int,
    pub(super) reply_userdata: u64,
    pub(super) data: *mut c_void,
}

#[repr(C)]
pub(super) struct MpvEventEndFile {
    pub(super) reason: c_int,
    pub(super) error: c_int,
    pub(super) playlist_entry_id: i64,
    pub(super) playlist_insert_id: i64,
    pub(super) playlist_insert_num_entries: c_int,
}

#[repr(C)]
pub(super) struct MpvRenderParam {
    pub(super) param_type: c_int,
    pub(super) data: *mut c_void,
}

// render_gl.h
#[repr(C)]
pub(super) struct MpvOpenglInitParams {
    pub(super) get_proc_address:
        unsafe extern "C" fn(ctx: *mut c_void, name: *const c_char) -> *mut c_void,
    pub(super) get_proc_address_ctx: *mut c_void,
}

// render_gl.h
#[repr(C)]
pub(super) struct MpvOpenglFbo {
    pub(super) fbo: c_int,
    pub(super) w: c_int,
    pub(super) h: c_int,
    pub(super) internal_format: c_int,
}

pub(super) type MpvRenderUpdateFn = Option<unsafe extern "C" fn(cb_ctx: *mut c_void)>;

unsafe extern "C" {
    // client.h
    pub(super) fn mpv_error_string(error: c_int) -> *const c_char;
    pub(super) fn mpv_create() -> *mut MpvHandle;
    pub(super) fn mpv_initialize(ctx: *mut MpvHandle) -> c_int;
    pub(super) fn mpv_terminate_destroy(ctx: *mut MpvHandle);
    pub(super) fn mpv_set_option_string(
        ctx: *mut MpvHandle,
        name: *const c_char,
        data: *const c_char,
    ) -> c_int;
    pub(super) fn mpv_command(ctx: *mut MpvHandle, args: *const *const c_char) -> c_int;
    pub(super) fn mpv_set_property(
        ctx: *mut MpvHandle,
        name: *const c_char,
        format: c_int,
        data: *mut c_void,
    ) -> c_int;
    pub(super) fn mpv_get_property(
        ctx: *mut MpvHandle,
        name: *const c_char,
        format: c_int,
        data: *mut c_void,
    ) -> c_int;
    pub(super) fn mpv_get_property_string(ctx: *mut MpvHandle, name: *const c_char) -> *mut c_char;
    pub(super) fn mpv_free(data: *mut c_void);
    pub(super) fn mpv_wait_event(ctx: *mut MpvHandle, timeout: c_double) -> *mut MpvEvent;

    // render.h
    pub(super) fn mpv_render_context_create(
        res: *mut *mut MpvRenderContext,
        mpv: *mut MpvHandle,
        params: *mut MpvRenderParam,
    ) -> c_int;
    pub(super) fn mpv_render_context_set_update_callback(
        ctx: *mut MpvRenderContext,
        callback: MpvRenderUpdateFn,
        callback_ctx: *mut c_void,
    );
    pub(super) fn mpv_render_context_update(ctx: *mut MpvRenderContext) -> u64;
    pub(super) fn mpv_render_context_render(
        ctx: *mut MpvRenderContext,
        params: *mut MpvRenderParam,
    ) -> c_int;
    pub(super) fn mpv_render_context_report_swap(ctx: *mut MpvRenderContext);
    pub(super) fn mpv_render_context_free(ctx: *mut MpvRenderContext);
}

pub(super) fn error_string(code: c_int) -> String {
    // SAFETY: `mpv_error_string` returns a static NUL-terminated string valid forever.
    unsafe {
        let ptr = mpv_error_string(code);
        if ptr.is_null() {
            format!("mpv error {code}")
        } else {
            CStr::from_ptr(ptr).to_string_lossy().into_owned()
        }
    }
}

pub(super) fn set_option_string(mpv: *mut MpvHandle, name: &CStr, value: &CStr) -> c_int {
    // SAFETY: `mpv` is a valid uninitialized handle; both CStrs are NUL-terminated.
    unsafe { mpv_set_option_string(mpv, name.as_ptr(), value.as_ptr()) }
}

pub(super) fn run_command(mpv: *mut MpvHandle, args: &[&str]) -> c_int {
    let mut cstrings = Vec::with_capacity(args.len());
    for arg in args {
        match CString::new(*arg) {
            Ok(cs) => cstrings.push(cs),
            Err(_) => return -4, // MPV_ERROR_INVALID_PARAMETER
        }
    }
    let mut ptrs: Vec<*const c_char> = cstrings.iter().map(|s| s.as_ptr()).collect();
    ptrs.push(ptr::null());
    // SAFETY: `mpv` is valid on the control thread; `cstrings` outlives `ptrs` which is NULL-terminated.
    unsafe { mpv_command(mpv, ptrs.as_ptr()) }
}

pub(super) fn set_flag_property(mpv: *mut MpvHandle, name: &CStr, value: bool) -> c_int {
    let mut flag: c_int = if value { 1 } else { 0 };
    // SAFETY: `mpv` is valid on the control thread; `flag` matches MPV_FORMAT_FLAG (int).
    unsafe {
        mpv_set_property(
            mpv,
            name.as_ptr(),
            MPV_FORMAT_FLAG,
            (&mut flag as *mut c_int) as *mut c_void,
        )
    }
}

pub(super) fn set_double_property(mpv: *mut MpvHandle, name: &CStr, value: f64) -> c_int {
    let mut v: c_double = value;
    // SAFETY: `mpv` is valid on the control thread; `v` matches MPV_FORMAT_DOUBLE (double).
    unsafe {
        mpv_set_property(
            mpv,
            name.as_ptr(),
            MPV_FORMAT_DOUBLE,
            (&mut v as *mut c_double) as *mut c_void,
        )
    }
}

pub(super) fn get_string_property(mpv: *mut MpvHandle, name: &CStr) -> Option<String> {
    // SAFETY: mpv returns null or a NUL-terminated string that has to go back to `mpv_free`.
    unsafe {
        let value = mpv_get_property_string(mpv, name.as_ptr());
        if value.is_null() {
            return None;
        }
        let text = CStr::from_ptr(value).to_string_lossy().into_owned();
        mpv_free(value.cast());
        Some(text)
    }
}

pub(super) fn get_flag_property(mpv: *mut MpvHandle, name: &CStr) -> Option<bool> {
    let mut flag: c_int = 0;
    // SAFETY: `mpv` is valid on the control thread; `flag` matches MPV_FORMAT_FLAG (int).
    let rc = unsafe {
        mpv_get_property(
            mpv,
            name.as_ptr(),
            MPV_FORMAT_FLAG,
            (&mut flag as *mut c_int) as *mut c_void,
        )
    };
    if rc >= 0 { Some(flag != 0) } else { None }
}

pub(super) fn get_i64_property(mpv: *mut MpvHandle, name: &CStr) -> Option<i64> {
    let mut v: i64 = 0;
    // SAFETY: `mpv` is valid on the control thread; `v` matches MPV_FORMAT_INT64 (int64_t).
    let rc = unsafe {
        mpv_get_property(
            mpv,
            name.as_ptr(),
            MPV_FORMAT_INT64,
            (&mut v as *mut i64) as *mut c_void,
        )
    };
    if rc >= 0 { Some(v) } else { None }
}

pub(super) fn get_double_property(mpv: *mut MpvHandle, name: &CStr) -> Option<f64> {
    let mut v: c_double = 0.0;
    // SAFETY: `mpv` is valid on the control thread; `v` matches MPV_FORMAT_DOUBLE (double).
    let rc = unsafe {
        mpv_get_property(
            mpv,
            name.as_ptr(),
            MPV_FORMAT_DOUBLE,
            (&mut v as *mut c_double) as *mut c_void,
        )
    };
    if rc >= 0 { Some(v) } else { None }
}
