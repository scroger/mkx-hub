//! Transfer the live, premultiplied Slint foreground to D3D11 on the GPU.
//! The WGL device, registration and GL objects never leave the window thread.
use super::{Region, fail};
use std::ffi::{CStr, c_void};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::{
    Direct3D11::*,
    Dxgi::Common::*,
    Gdi::{HDC, WindowFromDC},
    OpenGL::*,
};
use windows::core::{Interface, Result};

type Handle = *mut c_void;
type Open = unsafe extern "system" fn(Handle) -> Handle;
type Close = unsafe extern "system" fn(Handle) -> i32;
type Register = unsafe extern "system" fn(Handle, Handle, u32, u32, u32) -> Handle;
type Unregister = unsafe extern "system" fn(Handle, Handle) -> i32;
type Access = unsafe extern "system" fn(Handle, i32, *const Handle) -> i32;
type Gen = unsafe extern "system" fn(i32, *mut u32);
type Delete = unsafe extern "system" fn(i32, *const u32);
type Bind = unsafe extern "system" fn(u32, u32);
type Attach = unsafe extern "system" fn(u32, u32, u32, u32);
type Check = unsafe extern "system" fn(u32) -> u32;
type Blit = unsafe extern "system" fn(i32, i32, i32, i32, i32, i32, i32, i32, u32, u32);
type Extensions = unsafe extern "system" fn(HDC) -> *const i8;
const DRAW: u32 = 0x8CA9;
const DRAW_BINDING: u32 = 0x8CA6;
const READ_BINDING: u32 = 0x8CAA;
const RENDERBUFFER: u32 = 0x8D41;
const COLOR_ATTACHMENT: u32 = 0x8CE0;
const COMPLETE: u32 = 0x8CD5;
const DISCARD: u32 = 0x0002;

pub(super) type Resolver<'a> = &'a dyn Fn(&CStr) -> *const c_void;

struct Api {
    open: Open,
    close: Close,
    register: Register,
    unregister: Unregister,
    lock: Access,
    unlock: Access,
    gen_buffer: Gen,
    delete_buffer: Delete,
    gen_frame: Gen,
    delete_frame: Delete,
    bind: Bind,
    attach: Attach,
    check: Check,
    blit: Blit,
}

macro_rules! function {
    ($resolve:expr,$name:literal,$ty:ty) => {{
        let ptr = ($resolve)($name);
        if matches!(ptr as isize, -1..=3) {
            return Err(fail());
        }
        // SAFETY: Each literal is paired with its WGL/GL prototype.
        // Entry points are used only with this same current context.
        unsafe { std::mem::transmute::<*const c_void, $ty>(ptr) }
    }};
}
fn supports(resolve: Resolver<'_>, extension: &[u8]) -> Result<()> {
    let extensions = function!(resolve, c"wglGetExtensionsStringARB", Extensions);
    // SAFETY: Both the device context and the extension string are borrowed
    // only during a notification with Slint's current WGL context.
    unsafe {
        let dc = wglGetCurrentDC();
        if dc.is_invalid() {
            return Err(fail());
        }
        let ptr = extensions(dc);
        if ptr.is_null()
            || !CStr::from_ptr(ptr)
                .to_bytes()
                .split(|b| *b == b' ')
                .any(|name| name == extension)
        {
            return Err(fail());
        }
    }
    Ok(())
}

type Interval = unsafe extern "system" fn(i32) -> i32;
type GetInterval = unsafe extern "system" fn() -> i32;

// FemtoVG submits two command batches when a rendering notifier is present.
// Let DWM pace the window instead of busy-waiting in the driver's buffer swap.
// The swap interval belongs only to the current window's drawable.
pub(super) struct FrameClock {
    context: HGLRC,
    set: Interval,
    previous: i32,
}
impl FrameClock {
    pub(super) fn new(resolve: Resolver<'_>) -> Result<Self> {
        supports(resolve, b"WGL_EXT_swap_control")?;
        let set = function!(resolve, c"wglSwapIntervalEXT", Interval);
        let get = function!(resolve, c"wglGetSwapIntervalEXT", GetInterval);
        // SAFETY: Both functions belong to the current WGL context. Only
        // change its interval after the compositor has accepted a flush.
        unsafe {
            let context = wglGetCurrentContext();
            if context.is_invalid() {
                return Err(fail());
            }
            windows::Win32::Graphics::Dwm::DwmFlush()?;
            let previous = get();
            if previous < 0 || set(0) == 0 {
                return Err(fail());
            }
            Ok(Self {
                context,
                set,
                previous,
            })
        }
    }
    pub(super) fn wait(&self) -> Result<()> {
        // SAFETY: The call waits only for this process's queued updates.
        unsafe { windows::Win32::Graphics::Dwm::DwmFlush() }
    }
}
impl Drop for FrameClock {
    fn drop(&mut self) {
        // SAFETY: Restore on failure or teardown, never touch a new context.
        unsafe {
            if wglGetCurrentContext() == self.context {
                (self.set)(self.previous);
            }
        }
    }
}

impl Api {
    fn load(resolve: Resolver<'_>) -> Result<Self> {
        supports(resolve, b"WGL_NV_DX_interop2")?;
        Ok(Self {
            open: function!(resolve, c"wglDXOpenDeviceNV", Open),
            close: function!(resolve, c"wglDXCloseDeviceNV", Close),
            register: function!(resolve, c"wglDXRegisterObjectNV", Register),
            unregister: function!(resolve, c"wglDXUnregisterObjectNV", Unregister),
            lock: function!(resolve, c"wglDXLockObjectsNV", Access),
            unlock: function!(resolve, c"wglDXUnlockObjectsNV", Access),
            gen_buffer: function!(resolve, c"glGenRenderbuffers", Gen),
            delete_buffer: function!(resolve, c"glDeleteRenderbuffers", Delete),
            gen_frame: function!(resolve, c"glGenFramebuffers", Gen),
            delete_frame: function!(resolve, c"glDeleteFramebuffers", Delete),
            bind: function!(resolve, c"glBindFramebuffer", Bind),
            attach: function!(resolve, c"glFramebufferRenderbuffer", Attach),
            check: function!(resolve, c"glCheckFramebufferStatus", Check),
            blit: function!(resolve, c"glBlitFramebuffer", Blit),
        })
    }
}

pub(super) fn window() -> Option<HWND> {
    // SAFETY: Both handles are borrowed from the current rendering callback.
    unsafe {
        let dc = wglGetCurrentDC();
        if dc.is_invalid() {
            return None;
        }
        let hwnd = WindowFromDC(dc);
        (!hwnd.is_invalid()).then_some(hwnd)
    }
}

pub(super) struct Bridge {
    api: Api,
    context: HGLRC,
    device: Handle,
    object: Handle,
    buffer: u32,
    frame: u32,
    texture: ID3D11Texture2D,
}

impl Bridge {
    pub(super) fn new(resolve: Resolver<'_>, d3: &ID3D11Device, r: Region) -> Result<Self> {
        // SAFETY: Called on the GL thread with the window's framebuffer bound.
        let context = unsafe { wglGetCurrentContext() };
        if context.is_invalid() {
            return Err(fail());
        }
        let api = Api::load(resolve)?;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: r.w as u32,
            Height: r.h as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let mut texture = None;
        // SAFETY: Size checked by Region. No initial data; the first blit fills it.
        unsafe {
            d3.CreateTexture2D(&desc, None, Some(&mut texture))?;
        }
        let texture = texture.ok_or_else(fail)?;
        // SAFETY: The COM device remains alive while the texture is registered.
        let device = unsafe { (api.open)(d3.as_raw()) };
        if device.is_null() {
            return Err(fail());
        }
        let mut bridge = Self {
            api,
            context,
            device,
            texture,
            object: std::ptr::null_mut(),
            buffer: 0,
            frame: 0,
        };
        // SAFETY: Fresh GL names, single-sample texture and current WGL context.
        unsafe {
            (bridge.api.gen_frame)(1, &mut bridge.frame);
            (bridge.api.gen_buffer)(1, &mut bridge.buffer);
            if bridge.frame == 0 || bridge.buffer == 0 {
                return Err(fail());
            }
            bridge.object = (bridge.api.register)(
                device,
                bridge.texture.as_raw(),
                bridge.buffer,
                RENDERBUFFER,
                DISCARD,
            );
        }
        if bridge.object.is_null() {
            return Err(fail());
        }
        Ok(bridge)
    }

    pub(super) fn clear(&self, r: Region) -> Result<()> {
        // SAFETY: Save/restore the scissor and clear color around a bounded clear.
        // Slint clears the rest of the window as usual.
        unsafe {
            if wglGetCurrentContext() != self.context {
                return Err(fail());
            }
            let mut alpha = 0;
            glGetIntegerv(GL_ALPHA_BITS, &mut alpha);
            if alpha < 8 {
                return Err(fail());
            }
            let mut box_ = [0; 4];
            let mut clear = [0.; 4];
            glGetIntegerv(GL_SCISSOR_BOX, box_.as_mut_ptr());
            glGetFloatv(GL_COLOR_CLEAR_VALUE, clear.as_mut_ptr());
            let scissor = glIsEnabled(GL_SCISSOR_TEST) != 0;
            glEnable(GL_SCISSOR_TEST);
            glScissor(r.x, r.bottom, r.w, r.h);
            glClearColor(0., 0., 0., 0.);
            glClear(GL_COLOR_BUFFER_BIT);
            glClearColor(clear[0], clear[1], clear[2], clear[3]);
            glScissor(box_[0], box_[1], box_[2], box_[3]);
            if !scissor {
                glDisable(GL_SCISSOR_TEST);
            }
        }
        Ok(())
    }

    pub(super) fn copy(&self, r: Region) -> Result<&ID3D11Texture2D> {
        let gl = &self.api;
        // SAFETY: The registered surface belongs to this context. The lock
        // covers every GL access. There are no early exits while locked.
        unsafe {
            if wglGetCurrentContext() != self.context {
                return Err(fail());
            }
            let mut draw = 0;
            let mut read = 0;
            glGetIntegerv(DRAW_BINDING, &mut draw);
            glGetIntegerv(READ_BINDING, &mut read);
            if read != 0 || (gl.lock)(self.device, 1, &self.object) == 0 {
                return Err(fail());
            }
            let scissor = glIsEnabled(GL_SCISSOR_TEST) != 0;
            glDisable(GL_SCISSOR_TEST);
            (gl.bind)(DRAW, self.frame);
            (gl.attach)(DRAW, COLOR_ATTACHMENT, RENDERBUFFER, self.buffer);
            let complete = (gl.check)(DRAW) == COMPLETE;
            if complete {
                // Flip from OpenGL's bottom-left to the D3D top-left origin.
                (gl.blit)(
                    r.x,
                    r.bottom + r.h,
                    r.x + r.w,
                    r.bottom,
                    0,
                    0,
                    r.w,
                    r.h,
                    GL_COLOR_BUFFER_BIT,
                    GL_NEAREST,
                );
            }
            (gl.bind)(DRAW, draw as u32);
            if scissor {
                glEnable(GL_SCISSOR_TEST);
            }
            if (gl.unlock)(self.device, 1, &self.object) == 0
                || !complete
                || glGetError() != GL_NO_ERROR
            {
                return Err(fail());
            }
        }
        Ok(&self.texture)
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        // SAFETY: Only delete resources created by this object. If the driver
        // already discarded the context its GL names cannot be reused here.
        unsafe {
            if wglGetCurrentContext() != self.context {
                return;
            }
            if self.frame != 0 {
                (self.api.delete_frame)(1, &self.frame);
            }
            if !self.object.is_null() {
                (self.api.unregister)(self.device, self.object);
            }
            if self.buffer != 0 {
                (self.api.delete_buffer)(1, &self.buffer);
            }
            (self.api.close)(self.device);
        }
    }
}
