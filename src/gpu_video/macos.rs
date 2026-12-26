use std::ffi::{c_char, c_int, c_void};
use std::ptr::{self, NonNull};
use std::sync::{Arc, Mutex, MutexGuard};

use gpui::{App, NativeView, Rgba, Window};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{Encoding, MainThreadMarker, RefEncode, class, msg_send};
use objc2_app_kit::{NSColor, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize, ns_string};

use super::{FrameGate, target_size};
use crate::app::video_layer::VideoViewport;

// ---------------------------------------------------------------------------
// CGL / OpenGL / IOSurface bindings (only what is used here)
// ---------------------------------------------------------------------------

const CGL_PFA_ACCELERATED: c_int = 73;
const CGL_PFA_ALLOW_OFFLINE_RENDERERS: c_int = 96;
const CGL_PFA_OPENGL_PROFILE: c_int = 99;
const CGL_OGLP_VERSION_3_2_CORE: c_int = 0x3200;

const GL_UNSIGNED_INT_8_8_8_8_REV: u32 = 0x8367;
const GL_BGRA: u32 = 0x80E1;
const GL_RGBA8: u32 = 0x8058;
const GL_TEXTURE_RECTANGLE: u32 = 0x84F5;
const GL_FRAMEBUFFER: u32 = 0x8D40;
const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
const GL_FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;

const PIXEL_FORMAT_BGRA: c_int = i32::from_be_bytes(*b"BGRA");

#[link(name = "OpenGL", kind = "framework")]
unsafe extern "C" {
    fn CGLChoosePixelFormat(
        attributes: *const c_int,
        pixel_format: *mut *mut c_void,
        count: *mut c_int,
    ) -> c_int;
    fn CGLDestroyPixelFormat(pixel_format: *mut c_void) -> c_int;
    fn CGLCreateContext(
        pixel_format: *mut c_void,
        share: *mut c_void,
        context: *mut *mut c_void,
    ) -> c_int;
    fn CGLDestroyContext(context: *mut c_void) -> c_int;
    fn CGLSetCurrentContext(context: *mut c_void) -> c_int;
    fn CGLTexImageIOSurface2D(
        context: *mut c_void,
        target: u32,
        internal_format: u32,
        width: c_int,
        height: c_int,
        format: u32,
        kind: u32,
        surface: *mut c_void,
        plane: u32,
    ) -> c_int;

    fn glGenTextures(count: c_int, textures: *mut u32);
    fn glDeleteTextures(count: c_int, textures: *const u32);
    fn glBindTexture(target: u32, texture: u32);
    fn glGenFramebuffers(count: c_int, framebuffers: *mut u32);
    fn glDeleteFramebuffers(count: c_int, framebuffers: *const u32);
    fn glBindFramebuffer(target: u32, framebuffer: u32);
    fn glFramebufferTexture2D(
        target: u32,
        attachment: u32,
        texture_target: u32,
        texture: u32,
        level: c_int,
    );
    fn glCheckFramebufferStatus(target: u32) -> u32;
    fn glFlush();
}

#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {
    static kIOSurfaceColorSpace: *const c_void;
    fn IOSurfaceIsInUse(surface: *mut c_void) -> u8;
    fn IOSurfaceSetValue(surface: *mut c_void, key: *const c_void, value: *const c_void);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: *const c_void;
    fn CGColorSpaceCreateWithName(name: *const c_void) -> *mut c_void;
    fn CGColorSpaceCopyPropertyList(space: *mut c_void) -> *mut c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {}

unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}
/// `RTLD_DEFAULT` on macOS.
const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;

unsafe extern "C" fn gl_proc_address(_ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    // SAFETY: libmpv passes a NUL-terminated symbol name.
    unsafe { dlsym(RTLD_DEFAULT, name) }
}

// ---------------------------------------------------------------------------
// GpuVideo: shared between the UI thread and the mpv render thread
// ---------------------------------------------------------------------------

pub(crate) struct GpuVideo {
    context: *mut c_void,
    /// Shows the current surface; a sublayer of the layer that backs the native view.
    layer: Retained<AnyObject>,
    gate: Mutex<FrameGate>,
}

// SAFETY: The GL context is only used by the thread that made it current; its users hand
// it over explicitly (setup -> render thread -> teardown). Core Animation layers may be
// modified from any thread inside a `CATransaction`, which every access here uses.
unsafe impl Send for GpuVideo {}
unsafe impl Sync for GpuVideo {}

impl GpuVideo {
    /// `None` if software rendering was requested or no accelerated context is available.
    pub(crate) fn new() -> Option<Self> {
        if std::env::var_os("NOSTUBE_VIDEO_RENDERER").is_some_and(|v| v == "software") {
            return None;
        }
        let attributes = [
            CGL_PFA_OPENGL_PROFILE,
            CGL_OGLP_VERSION_3_2_CORE,
            CGL_PFA_ACCELERATED,
            CGL_PFA_ALLOW_OFFLINE_RENDERERS,
            0,
        ];
        let mut format = ptr::null_mut();
        let mut count = 0;
        let mut context = ptr::null_mut();
        // SAFETY: The attribute list is zero-terminated and all out-pointers are writable.
        unsafe {
            if CGLChoosePixelFormat(attributes.as_ptr(), &mut format, &mut count) != 0
                || format.is_null()
            {
                return None;
            }
            let status = CGLCreateContext(format, ptr::null_mut(), &mut context);
            CGLDestroyPixelFormat(format);
            if status != 0 || context.is_null() {
                return None;
            }
        }
        // SAFETY: Plain `CALayer` construction and property setters with matching types.
        let layer = unsafe {
            let layer: Retained<AnyObject> = msg_send![class!(CALayer), new];
            let _: () = msg_send![&*layer, setContentsGravity: ns_string!("resizeAspect")];
            let _: () = msg_send![&*layer, setMasksToBounds: true];
            let _: () = msg_send![&*layer, setHidden: true];
            layer
        };
        Some(Self {
            context,
            layer,
            gate: Mutex::default(),
        })
    }

    pub(crate) fn proc_address_fn(
        &self,
    ) -> unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void {
        gl_proc_address
    }

    /// Makes the GL context current on this thread. Every `mpv_render_*` call needs that,
    /// and only one thread may hold the context at a time. Returns whether it worked.
    pub(crate) fn make_current(&self) -> bool {
        // SAFETY: The context lives as long as `self`.
        unsafe { CGLSetCurrentContext(self.context) == 0 }
    }

    pub(crate) fn release_current(&self) {
        // SAFETY: Clearing the current context is always allowed.
        unsafe { CGLSetCurrentContext(ptr::null_mut()) };
    }

    /// Whether a frame of the current source is being shown.
    pub(crate) fn has_frame(&self) -> bool {
        self.gate().has_frame
    }

    /// Drops the current picture.
    pub(crate) fn clear(&self) {
        let mut gate = self.gate();
        gate.has_frame = false;
        self.set_contents(ptr::null_mut());
    }

    /// Drops the current picture and ignores frames until [`Self::load_started`] is called
    /// with the returned number.
    pub(crate) fn begin_load(&self) -> u64 {
        let mut gate = self.gate();
        let load = gate.begin_load();
        self.set_contents(ptr::null_mut());
        load
    }

    /// mpv shows a frame of this load, so all that follow belong to it.
    pub(crate) fn load_started(&self, load: u64) {
        self.gate().load_started(load);
    }

    /// Ignores frames until the next [`Self::load_started`], without dropping the picture.
    pub(crate) fn load_ended(&self) {
        self.gate().close();
    }

    /// Shows a finished frame unless it belongs to a source that is being replaced. The gate
    /// stays locked meanwhile, so the picture and `has_frame` always change together.
    fn show(&self, surface: *mut AnyObject) {
        let mut gate = self.gate();
        if gate.accepts_frames() {
            self.set_contents(surface);
            gate.has_frame = true;
        }
    }

    fn gate(&self) -> MutexGuard<'_, FrameGate> {
        self.gate.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_contents(&self, surface: *mut AnyObject) {
        // SAFETY: `contents` accepts an IOSurface or nil and retains it.
        without_animation(|| unsafe {
            let _: () = msg_send![&*self.layer, setContents: surface];
        });
    }

    /// Creates the native view that hosts the video layer. It is meant to fill the window;
    /// [`Self::place`] positions the picture inside it.
    pub(crate) fn attach(&self, window: &mut Window, cx: &mut App) -> Option<NativeView> {
        let mtm = MainThreadMarker::new()?;
        let view = NSView::new(mtm);
        // SAFETY: Assigning the layer before `wantsLayer` makes this a layer-hosting view,
        // whose sublayers are ours to manage. The view is live and in no hierarchy yet;
        // GPUI retains it.
        unsafe {
            let root: Retained<AnyObject> = msg_send![class!(CALayer), new];
            let _: () = msg_send![&*root, addSublayer: &*self.layer];
            let _: () = msg_send![&*view, setLayer: &*root];
            let _: () = msg_send![&*view, setWantsLayer: true];
            let canvas = gpui::rgb(crate::BG_CANVAS);
            set_background(&root, canvas);
            NativeView::new(NonNull::from(&*view).cast(), window, cx)
        }
        .inspect_err(|err| eprintln!("gpu_video: cannot attach native view: {err}"))
        .ok()
    }

    /// Moves the picture to `viewport` (window coordinates from the top left), or hides it.
    pub(crate) fn place(&self, viewport: Option<VideoViewport>, window_height: f32) {
        // SAFETY: Property setters with matching argument types.
        without_animation(|| unsafe {
            let _: () = msg_send![&*self.layer, setHidden: viewport.is_none()];
            let Some(viewport) = viewport else {
                return;
            };
            let origin = viewport.bounds.origin;
            let size = viewport.bounds.size;
            // Core Animation measures from the bottom left.
            let bottom = window_height - origin.y.as_f32() - size.height.as_f32();
            let frame = NSRect::new(
                NSPoint::new(origin.x.as_f32().into(), bottom.into()),
                NSSize::new(size.width.as_f32().into(), size.height.as_f32().into()),
            );
            let radius: f64 = viewport.corner_radius.as_f32().into();
            let _: () = msg_send![&*self.layer, setFrame: frame];
            let _: () = msg_send![&*self.layer, setCornerRadius: radius];
            set_background(&self.layer, viewport.letterbox);
        });
    }
}

impl Drop for GpuVideo {
    fn drop(&mut self) {
        // SAFETY: The last owner is gone, so no thread uses the context any more.
        unsafe { CGLDestroyContext(self.context) };
    }
}

/// # Safety
/// `layer` must be a `CALayer`.
pub(crate) unsafe fn set_background(layer: &AnyObject, color: Rgba) {
    let color = NSColor::colorWithSRGBRed_green_blue_alpha(
        color.r.into(),
        color.g.into(),
        color.b.into(),
        color.a.into(),
    );
    // SAFETY: `CGColor` stays valid while `color` lives, and the layer retains it.
    unsafe {
        let cg_color: *const CGColor = msg_send![&*color, CGColor];
        let _: () = msg_send![layer, setBackgroundColor: cg_color];
    }
}

/// Opaque Core Graphics color, declared for its Objective-C type encoding.
#[repr(C)]
struct CGColor {
    _private: [u8; 0],
}

// SAFETY: `CGColorRef` is encoded as a pointer to an opaque `CGColor` struct.
unsafe impl RefEncode for CGColor {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGColor", &[]));
}

/// Runs `change` in its own transaction, so it is committed right away on any thread and
/// without Core Animation's implicit animations.
fn without_animation(change: impl FnOnce()) {
    autoreleasepool(|_| {
        // SAFETY: Balanced begin/commit around the change.
        unsafe {
            let _: () = msg_send![class!(CATransaction), begin];
            let _: () = msg_send![class!(CATransaction), setDisableActions: true];
        }
        change();
        // SAFETY: Ends the transaction begun above.
        unsafe {
            let _: () = msg_send![class!(CATransaction), commit];
        }
    });
}

// ---------------------------------------------------------------------------
// GpuRenderer: owned by the mpv render thread
// ---------------------------------------------------------------------------

/// One surface on screen, one queued in the compositor, one being rendered, one spare.
const POOL_SIZE: usize = 4;

struct Target {
    surface: Retained<AnyObject>,
    texture: u32,
    framebuffer: u32,
}

pub(crate) struct GpuRenderer {
    video: Arc<GpuVideo>,
    size: (u32, u32),
    pool: Vec<Target>,
    next: usize,
}

impl GpuRenderer {
    /// Takes over the GL context on the calling thread until dropped.
    pub(crate) fn new(video: Arc<GpuVideo>) -> Self {
        video.make_current();
        Self {
            video,
            size: (0, 0),
            pool: Vec::new(),
            next: 0,
        }
    }

    /// Core Animation scales the finished picture, so a new viewport needs no new frame.
    pub(crate) fn needs_redraw(&self) -> bool {
        false
    }

    /// Lets `draw(framebuffer, width, height)` render one frame and shows it.
    /// Returns whether a frame was drawn.
    pub(crate) fn render(
        &mut self,
        video_size: (u32, u32),
        draw: impl FnOnce(u32, u32, u32) -> bool,
    ) -> bool {
        let size = target_size(video_size.0, video_size.1);
        if self.size == size && self.pool.is_empty() {
            // Creating surfaces of this size has failed already.
            return false;
        }
        if self.size != size {
            self.delete_pool();
            self.size = size;
            self.pool = (0..POOL_SIZE)
                .map_while(|_| create_target(self.video.context, size))
                .collect();
            if self.pool.len() < POOL_SIZE {
                eprintln!("gpu_video: cannot create {}x{} surfaces", size.0, size.1);
                self.delete_pool();
                return false;
            }
        }
        // Prefer a surface the compositor has let go of, starting with the oldest.
        let index = (0..POOL_SIZE)
            .map(|offset| (self.next + offset) % POOL_SIZE)
            // SAFETY: The pool keeps every surface alive.
            .find(|&i| unsafe { IOSurfaceIsInUse(as_ptr(&self.pool[i].surface).cast()) } == 0)
            .unwrap_or(self.next);
        self.next = (index + 1) % POOL_SIZE;

        let target = &self.pool[index];
        if !draw(target.framebuffer, size.0, size.1) {
            return false;
        }
        // SAFETY: The context is current on this thread. The flush submits the frame, after
        // which the system orders the compositor's reads behind it.
        unsafe { glFlush() };
        self.video.show(as_ptr(&target.surface));
        true
    }

    fn delete_pool(&mut self) {
        for target in self.pool.drain(..) {
            // SAFETY: The names were created in this context, which is current here.
            unsafe {
                glDeleteFramebuffers(1, &target.framebuffer);
                glDeleteTextures(1, &target.texture);
            }
        }
        self.next = 0;
    }
}

impl Drop for GpuRenderer {
    fn drop(&mut self) {
        self.delete_pool();
        self.video.release_current();
    }
}

fn as_ptr(object: &Retained<AnyObject>) -> *mut AnyObject {
    Retained::as_ptr(object).cast_mut()
}

fn create_target(context: *mut c_void, (width, height): (u32, u32)) -> Option<Target> {
    let surface = autoreleasepool(|_| create_surface(width, height))?;
    let (mut texture, mut framebuffer) = (0, 0);
    // SAFETY: `context` is current on this thread, the surface matches the given size and
    // format, and the default bindings mpv expects are restored afterwards.
    let complete = unsafe {
        glGenTextures(1, &mut texture);
        glBindTexture(GL_TEXTURE_RECTANGLE, texture);
        let status = CGLTexImageIOSurface2D(
            context,
            GL_TEXTURE_RECTANGLE,
            GL_RGBA8,
            width as c_int,
            height as c_int,
            GL_BGRA,
            GL_UNSIGNED_INT_8_8_8_8_REV,
            as_ptr(&surface).cast(),
            0,
        );
        glGenFramebuffers(1, &mut framebuffer);
        glBindFramebuffer(GL_FRAMEBUFFER, framebuffer);
        glFramebufferTexture2D(
            GL_FRAMEBUFFER,
            GL_COLOR_ATTACHMENT0,
            GL_TEXTURE_RECTANGLE,
            texture,
            0,
        );
        let complete =
            status == 0 && glCheckFramebufferStatus(GL_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE;
        glBindFramebuffer(GL_FRAMEBUFFER, 0);
        glBindTexture(GL_TEXTURE_RECTANGLE, 0);
        if !complete {
            glDeleteFramebuffers(1, &framebuffer);
            glDeleteTextures(1, &texture);
        }
        complete
    };
    complete.then_some(Target {
        surface,
        texture,
        framebuffer,
    })
}

/// `IOSurface` is toll-free bridged with `IOSurfaceRef`.
fn create_surface(width: u32, height: u32) -> Option<Retained<AnyObject>> {
    // SAFETY: Standard Foundation calls; the keys are the documented values of
    // `IOSurfacePropertyKeyWidth` and friends, and `alloc`/`init` transfers ownership.
    unsafe {
        let properties: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), new];
        for (key, value) in [
            (ns_string!("IOSurfaceWidth"), width as c_int),
            (ns_string!("IOSurfaceHeight"), height as c_int),
            (ns_string!("IOSurfaceBytesPerElement"), 4),
            (ns_string!("IOSurfacePixelFormat"), PIXEL_FORMAT_BGRA),
        ] {
            let number: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithInt: value];
            let _: () = msg_send![&*properties, setObject: &*number, forKey: key];
        }
        let allocated: *mut AnyObject = msg_send![class!(IOSurface), alloc];
        let surface: *mut AnyObject = msg_send![allocated, initWithProperties: &*properties];
        let surface = Retained::from_raw(surface)?;
        tag_as_srgb(&surface);
        Some(surface)
    }
}

/// Untagged surfaces are shown in the display's own color space, which oversaturates the
/// picture on wide-gamut screens.
fn tag_as_srgb(surface: &Retained<AnyObject>) {
    // SAFETY: `surface` is a live IOSurface. The objects from the Create/Copy functions are
    // checked for null and released; the surface keeps its own copy of the value.
    unsafe {
        let space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        if space.is_null() {
            return;
        }
        let description = CGColorSpaceCopyPropertyList(space);
        CFRelease(space);
        if !description.is_null() {
            IOSurfaceSetValue(as_ptr(surface).cast(), kIOSurfaceColorSpace, description);
            CFRelease(description);
        }
    }
}
