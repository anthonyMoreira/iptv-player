//! Minimal, zero-bindgen dynamic FFI bindings to `libmpv-2.dll` (ABI v2)
//! loaded at runtime via `libloading`.

use std::ffi::{c_char, c_double, c_int, c_void, CStr, CString};
use std::path::PathBuf;

use libloading::Library;
use thiserror::Error;

pub type MpvHandle = c_void;
pub type MpvRenderContext = c_void;

// mpv_event_id constants (client.h)
pub const MPV_EVENT_NONE: c_int = 0;
pub const MPV_EVENT_SHUTDOWN: c_int = 1;
pub const MPV_EVENT_START_FILE: c_int = 6;
pub const MPV_EVENT_END_FILE: c_int = 7;
pub const MPV_EVENT_FILE_LOADED: c_int = 8;
pub const MPV_EVENT_PLAYBACK_RESTART: c_int = 21;

// mpv_end_file_reason constants (client.h)
pub const MPV_END_FILE_REASON_EOF: c_int = 0;
pub const MPV_END_FILE_REASON_STOP: c_int = 2;
pub const MPV_END_FILE_REASON_QUIT: c_int = 3;
pub const MPV_END_FILE_REASON_ERROR: c_int = 4;

// mpv_render_param_type constants (render.h)
pub const MPV_RENDER_PARAM_INVALID: c_int = 0;
pub const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
pub const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
pub const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;
pub const MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME: c_int = 12;
pub const MPV_RENDER_PARAM_SW_SIZE: c_int = 17;
pub const MPV_RENDER_PARAM_SW_FORMAT: c_int = 18;
pub const MPV_RENDER_PARAM_SW_STRIDE: c_int = 19;
pub const MPV_RENDER_PARAM_SW_POINTER: c_int = 20;

pub const MPV_RENDER_UPDATE_FRAME: u64 = 1;

#[repr(C)]
pub struct MpvEvent {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvEventEndFile {
    pub reason: c_int,
    pub error: c_int,
    pub playlist_entry_id: i64,
    pub playlist_insert_id: i64,
    pub playlist_insert_num_entries: c_int,
}

#[repr(C)]
pub struct MpvRenderParam {
    pub param_type: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvOpenglInitParams {
    pub get_proc_address:
        unsafe extern "C" fn(ctx: *mut c_void, name: *const c_char) -> *mut c_void,
    pub get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
pub struct MpvOpenglFbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}

#[derive(Debug, Error)]
pub enum MpvError {
    #[error("Failed to load libmpv-2.dll ({0}). Run scripts/fetch-libmpv.ps1 to download it.")]
    LoadLibrary(String),
    #[error("Missing libmpv symbol '{0}'")]
    MissingSymbol(&'static str),
    #[error("libmpv returned error code {code}: {message}")]
    MpvCode { code: c_int, message: String },
    #[error("Invalid C string argument")]
    InvalidString,
}

type FnCreate = unsafe extern "C" fn() -> *mut MpvHandle;
type FnInitialize = unsafe extern "C" fn(*mut MpvHandle) -> c_int;
type FnTerminateDestroy = unsafe extern "C" fn(*mut MpvHandle);
type FnSetOptionString =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;
type FnSetPropertyString =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;
type FnGetPropertyString = unsafe extern "C" fn(*mut MpvHandle, *const c_char) -> *mut c_char;
type FnCommand = unsafe extern "C" fn(*mut MpvHandle, *const *const c_char) -> c_int;
type FnWaitEvent = unsafe extern "C" fn(*mut MpvHandle, c_double) -> *const MpvEvent;
type FnFree = unsafe extern "C" fn(*mut c_void);
type FnErrorString = unsafe extern "C" fn(c_int) -> *const c_char;

type FnRenderContextCreate = unsafe extern "C" fn(
    *mut *mut MpvRenderContext,
    *mut MpvHandle,
    *const MpvRenderParam,
) -> c_int;
type FnRenderContextSetUpdateCallback = unsafe extern "C" fn(
    *mut MpvRenderContext,
    unsafe extern "C" fn(*mut c_void),
    *mut c_void,
);
type FnRenderContextUpdate = unsafe extern "C" fn(*mut MpvRenderContext) -> u64;
type FnRenderContextRender =
    unsafe extern "C" fn(*mut MpvRenderContext, *const MpvRenderParam) -> c_int;
type FnRenderContextFree = unsafe extern "C" fn(*mut MpvRenderContext);

/// Dynamically loaded `libmpv-2.dll` function table.
pub struct MpvLib {
    _lib: Library,
    pub create: FnCreate,
    pub initialize: FnInitialize,
    pub terminate_destroy: FnTerminateDestroy,
    pub set_option_string: FnSetOptionString,
    pub set_property_string: FnSetPropertyString,
    pub get_property_string: FnGetPropertyString,
    pub command: FnCommand,
    pub wait_event: FnWaitEvent,
    pub free: FnFree,
    pub error_string: FnErrorString,
    pub render_context_create: FnRenderContextCreate,
    pub render_context_set_update_callback: FnRenderContextSetUpdateCallback,
    pub render_context_update: FnRenderContextUpdate,
    pub render_context_render: FnRenderContextRender,
    pub render_context_free: FnRenderContextFree,
}

impl MpvLib {
    pub fn load() -> Result<Self, MpvError> {
        // Ensure a Vulkan 1.1+ compatible vulkan-1.dll is available before loading libmpv-2.dll
        // (older Windows systems may lack vulkan-1.dll or ship a Vulkan 1.0 loader missing
        // vkGetPhysicalDeviceProperties2).
        let vk_status = crate::platform::ensure_vulkan_loader_compat();

        let candidates = candidate_dll_paths();
        let mut existing_err: Option<String> = None;
        let mut last_err = String::new();
        let mut loaded = None;
        for path in candidates {
            let exists_on_disk = path.is_file();
            match load_library_with_deps(&path) {
                Ok(lib) => {
                    tracing::info!("Loaded libmpv from {}", path.display());
                    loaded = Some(lib);
                    break;
                }
                Err(e) => {
                    let msg = format!("{}: {e}", path.display());
                    if exists_on_disk && existing_err.is_none() {
                        existing_err = Some(msg.clone());
                    }
                    last_err = msg;
                }
            }
        }
        let lib = loaded.ok_or_else(|| {
            let mut detail = existing_err.unwrap_or(last_err);
            if let crate::platform::VulkanLoaderStatus::MissingOrOutdated { reason } = vk_status {
                detail.push_str(&format!(" | Vulkan: {reason}"));
            }
            MpvError::LoadLibrary(detail)
        })?;

        unsafe {
            let create: FnCreate = *lib
                .get(b"mpv_create\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_create"))?;
            let initialize: FnInitialize = *lib
                .get(b"mpv_initialize\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_initialize"))?;
            let terminate_destroy: FnTerminateDestroy = *lib
                .get(b"mpv_terminate_destroy\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_terminate_destroy"))?;
            let set_option_string: FnSetOptionString = *lib
                .get(b"mpv_set_option_string\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_set_option_string"))?;
            let set_property_string: FnSetPropertyString = *lib
                .get(b"mpv_set_property_string\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_set_property_string"))?;
            let get_property_string: FnGetPropertyString = *lib
                .get(b"mpv_get_property_string\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_get_property_string"))?;
            let command: FnCommand = *lib
                .get(b"mpv_command\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_command"))?;
            let wait_event: FnWaitEvent = *lib
                .get(b"mpv_wait_event\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_wait_event"))?;
            let free: FnFree = *lib
                .get(b"mpv_free\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_free"))?;
            let error_string: FnErrorString = *lib
                .get(b"mpv_error_string\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_error_string"))?;
            let render_context_create: FnRenderContextCreate = *lib
                .get(b"mpv_render_context_create\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_render_context_create"))?;
            let render_context_set_update_callback: FnRenderContextSetUpdateCallback = *lib
                .get(b"mpv_render_context_set_update_callback\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_render_context_set_update_callback"))?;
            let render_context_update: FnRenderContextUpdate = *lib
                .get(b"mpv_render_context_update\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_render_context_update"))?;
            let render_context_render: FnRenderContextRender = *lib
                .get(b"mpv_render_context_render\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_render_context_render"))?;
            let render_context_free: FnRenderContextFree = *lib
                .get(b"mpv_render_context_free\0")
                .map_err(|_| MpvError::MissingSymbol("mpv_render_context_free"))?;

            Ok(Self {
                _lib: lib,
                create,
                initialize,
                terminate_destroy,
                set_option_string,
                set_property_string,
                get_property_string,
                command,
                wait_event,
                free,
                error_string,
                render_context_create,
                render_context_set_update_callback,
                render_context_update,
                render_context_render,
                render_context_free,
            })
        }
    }

    pub fn check(&self, code: c_int) -> Result<(), MpvError> {
        if code >= 0 {
            return Ok(());
        }
        let msg = unsafe {
            let ptr = (self.error_string)(code);
            if ptr.is_null() {
                "unknown error".to_string()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        };
        Err(MpvError::MpvCode { code, message: msg })
    }

    /// # Safety
    /// `handle` must be a valid non-null `mpv_handle` created by `mpv_create`.
    pub unsafe fn set_option(
        &self,
        handle: *mut MpvHandle,
        name: &str,
        value: &str,
    ) -> Result<(), MpvError> {
        let c_name = CString::new(name).map_err(|_| MpvError::InvalidString)?;
        let c_val = CString::new(value).map_err(|_| MpvError::InvalidString)?;
        let code = (self.set_option_string)(handle, c_name.as_ptr(), c_val.as_ptr());
        self.check(code)
    }

    /// # Safety
    /// `handle` must be a valid initialized `mpv_handle`.
    pub unsafe fn set_property(
        &self,
        handle: *mut MpvHandle,
        name: &str,
        value: &str,
    ) -> Result<(), MpvError> {
        let c_name = CString::new(name).map_err(|_| MpvError::InvalidString)?;
        let c_val = CString::new(value).map_err(|_| MpvError::InvalidString)?;
        let code = (self.set_property_string)(handle, c_name.as_ptr(), c_val.as_ptr());
        self.check(code)
    }

    /// # Safety
    /// `handle` must be a valid initialized `mpv_handle`.
    pub unsafe fn get_property(&self, handle: *mut MpvHandle, name: &str) -> Option<String> {
        let c_name = CString::new(name).ok()?;
        let ptr = (self.get_property_string)(handle, c_name.as_ptr());
        if ptr.is_null() {
            return None;
        }
        let val = CStr::from_ptr(ptr).to_string_lossy().into_owned();
        (self.free)(ptr as *mut c_void);
        Some(val)
    }

    /// # Safety
    /// `handle` must be a valid initialized `mpv_handle`.
    pub unsafe fn command(&self, handle: *mut MpvHandle, args: &[&str]) -> Result<(), MpvError> {
        let c_args: Vec<CString> = args
            .iter()
            .map(|s| CString::new(*s).map_err(|_| MpvError::InvalidString))
            .collect::<Result<_, _>>()?;
        let mut ptrs: Vec<*const c_char> = c_args.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        let code = (self.command)(handle, ptrs.as_ptr());
        self.check(code)
    }
}

#[cfg(windows)]
fn load_library_with_deps(path: &std::path::Path) -> Result<Library, libloading::Error> {
    use libloading::os::windows::Library as WinLibrary;
    const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
    const LOAD_LIBRARY_SEARCH_DEFAULT_DIRS: u32 = 0x0000_1000;

    if path.is_absolute() {
        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
        unsafe { WinLibrary::load_with_flags(path, flags) }.map(Library::from)
    } else {
        unsafe { Library::new(path) }
    }
}

#[cfg(not(windows))]
fn load_library_with_deps(path: &std::path::Path) -> Result<Library, libloading::Error> {
    unsafe { Library::new(path) }
}

fn candidate_dll_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            paths.push(dir.join("libmpv-2.dll"));
            paths.push(dir.join("mpv-2.dll"));
            // Also check workspace root when running from target/debug, target/release, or target/debug/deps
            let mut ancestor = dir.parent();
            for _ in 0..3 {
                if let Some(a) = ancestor {
                    paths.push(a.join("libmpv-2.dll"));
                    ancestor = a.parent();
                } else {
                    break;
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        paths.push(cwd.join("libmpv-2.dll"));
        paths.push(cwd.join("mpv-2.dll"));
    }
    paths.push(PathBuf::from("libmpv-2.dll"));
    paths.push(PathBuf::from("mpv-2.dll"));
    paths
}

/// Windows OpenGL function loader used by `mpv_opengl_init_params::get_proc_address`.
pub struct WinGlLoader {
    _opengl32: Library,
    _kernel32: Library,
    wgl_get_proc_address: unsafe extern "system" fn(*const c_char) -> *mut c_void,
    get_proc_address: unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_void,
    opengl32_handle: *mut c_void,
}

impl WinGlLoader {
    pub fn new() -> Result<Self, MpvError> {
        unsafe {
            let opengl32 = Library::new("opengl32.dll")
                .map_err(|e| MpvError::LoadLibrary(format!("opengl32.dll: {e}")))?;
            let kernel32 = Library::new("kernel32.dll")
                .map_err(|e| MpvError::LoadLibrary(format!("kernel32.dll: {e}")))?;

            let wgl_get_proc_address: unsafe extern "system" fn(*const c_char) -> *mut c_void =
                *opengl32
                    .get(b"wglGetProcAddress\0")
                    .map_err(|_| MpvError::MissingSymbol("wglGetProcAddress"))?;
            let get_module_handle_a: unsafe extern "system" fn(*const c_char) -> *mut c_void =
                *kernel32
                    .get(b"GetModuleHandleA\0")
                    .map_err(|_| MpvError::MissingSymbol("GetModuleHandleA"))?;
            let get_proc_address: unsafe extern "system" fn(
                *mut c_void,
                *const c_char,
            ) -> *mut c_void = *kernel32
                .get(b"GetProcAddress\0")
                .map_err(|_| MpvError::MissingSymbol("GetProcAddress"))?;

            let name = b"opengl32.dll\0";
            let opengl32_handle = get_module_handle_a(name.as_ptr() as *const c_char);

            Ok(Self {
                _opengl32: opengl32,
                _kernel32: kernel32,
                wgl_get_proc_address,
                get_proc_address,
                opengl32_handle,
            })
        }
    }

    /// # Safety
    /// `name` must be a valid NUL-terminated C string while an OpenGL context is current on this thread.
    pub unsafe fn resolve(&self, name: *const c_char) -> *mut c_void {
        let p = (self.wgl_get_proc_address)(name);
        let addr = p as usize;
        // Per Win32 docs, wglGetProcAddress returns 0, 1, 2, 3, or -1 when a function is core GL 1.1 or absent
        if addr != 0 && addr != 1 && addr != 2 && addr != 3 && addr != usize::MAX {
            return p;
        }
        if !self.opengl32_handle.is_null() {
            return (self.get_proc_address)(self.opengl32_handle, name);
        }
        std::ptr::null_mut()
    }
}

/// # Safety
/// `ctx` must point to a live `WinGlLoader` and `name` must be a valid NUL-terminated C string.
pub unsafe extern "C" fn wgl_proc_address_trampoline(
    ctx: *mut c_void,
    name: *const c_char,
) -> *mut c_void {
    if ctx.is_null() || name.is_null() {
        return std::ptr::null_mut();
    }
    let loader = &*(ctx as *const WinGlLoader);
    loader.resolve(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_libmpv_with_vulkan_compat_shim() {
        // Only run when libmpv-2.dll has been fetched into the workspace or exe dir
        let has_dll = candidate_dll_paths().iter().any(|p| p.is_file());
        if !has_dll {
            return;
        }
        let lib = MpvLib::load().expect("libmpv-2.dll should load cleanly with Vulkan compat shim");
        unsafe {
            let handle = (lib.create)();
            assert!(!handle.is_null(), "mpv_create must return a valid handle");
            let rc = (lib.initialize)(handle);
            assert!(rc >= 0, "mpv_initialize failed with code {rc}");
            (lib.terminate_destroy)(handle);
        }
    }
}
