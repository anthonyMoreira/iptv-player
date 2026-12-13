//! Windows hardware-compatibility helpers:
//! - Automatic Vulkan 1.1+ loader shim (`compat/vulkan-1.dll`) when the system
//!   `vulkan-1.dll` is missing or predates Vulkan 1.1 (e.g. legacy NVIDIA 376.54
//!   `1.0.26.0` lacking `vkGetPhysicalDeviceProperties2`).
//! - Pre-flight WGL / OpenGL capability probe so legacy GPUs (e.g. Intel HD 3000
//!   with OpenGL 3.1, Microsoft Basic Display Adapter / RDP with OpenGL 1.1)
//!   cleanly fall back to `eframe::Renderer::Wgpu` / WARP instead of crashing
//!   silently inside `glutin`.
//! - Native Win32 fatal error dialog so startup errors are never invisible under
//!   `windows_subsystem = "windows"`.

use std::path::PathBuf;
use std::sync::OnceLock;

/// User/CLI-selectable graphics backend preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RendererPreference {
    /// Probe hardware OpenGL >= 3.2 first; automatically fall back to Wgpu/WARP.
    Auto,
    /// Force OpenGL (`eframe::Renderer::Glow`).
    Glow,
    /// Force `eframe::Renderer::Wgpu` (DX12 / Vulkan / GL, falling back to WARP).
    Wgpu,
    /// Force `eframe::Renderer::Wgpu` with OpenGL backend only (for legacy WDDM 1.2 drivers).
    WgpuGl,
    /// Force CPU software rendering (`eframe::Renderer::Wgpu` with WARP fallback adapter).
    Software,
}

impl RendererPreference {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "glow" | "opengl" | "gl" => Some(Self::Glow),
            "wgpu" | "dx12" | "d3d12" | "directx" => Some(Self::Wgpu),
            "wgpu-gl" | "wgpu_gl" => Some(Self::WgpuGl),
            "software" | "sw" | "warp" | "cpu" => Some(Self::Software),
            _ => None,
        }
    }
}

/// Outcome of checking/loading a Vulkan 1.1+ compatible `vulkan-1.dll`.
#[derive(Debug, Clone)]
pub enum VulkanLoaderStatus {
    SystemNative,
    CompatLoaded(PathBuf),
    MissingOrOutdated { reason: String },
    NotApplicable,
}

/// Result of probing the active display adapter's OpenGL support via WGL.
#[derive(Debug, Clone, Default)]
pub struct OpenGlProbeResult {
    pub vendor: String,
    pub renderer: String,
    pub version_string: String,
    pub major: u32,
    pub minor: u32,
    pub is_gdi_generic: bool,
    pub supports_core_32: bool,
    pub supports_glow: bool,
    pub note: String,
}

/// Parses `"major.minor..."` from an OpenGL `GL_VERSION` string.
pub fn parse_gl_version(version_str: &str) -> (u32, u32) {
    for token in version_str.split_whitespace() {
        let mut parts = token.split('.');
        if let (Some(maj_s), Some(min_s)) = (parts.next(), parts.next()) {
            let maj_digits: String = maj_s.chars().take_while(|c| c.is_ascii_digit()).collect();
            let min_digits: String = min_s.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let (Ok(maj), Ok(min)) = (maj_digits.parse::<u32>(), min_digits.parse::<u32>()) {
                return (maj, min);
            }
        }
    }
    (0, 0)
}

/// Candidate paths where our bundled compatibility `vulkan-1.dll` may reside.
pub fn candidate_compat_vulkan_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            paths.push(dir.join("compat").join("vulkan-1.dll"));
            paths.push(dir.join("vulkan-1.dll"));
            // Handle cargo run (`target/debug`) and cargo test (`target/debug/deps`)
            let mut ancestor = dir.parent();
            for _ in 0..3 {
                if let Some(a) = ancestor {
                    paths.push(a.join("compat").join("vulkan-1.dll"));
                    ancestor = a.parent();
                } else {
                    break;
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        paths.push(cwd.join("compat").join("vulkan-1.dll"));
        paths.push(cwd.join("vulkan-1.dll"));
    }
    paths
}

/// Ensures a Vulkan 1.1+ compatible `vulkan-1.dll` (exporting `vkGetPhysicalDeviceProperties2`)
/// is available in the process before `eframe`/`wgpu` or `libmpv-2.dll` loads.
///
/// On modern Windows systems whose `System32\vulkan-1.dll` already supports Vulkan 1.1+,
/// this does nothing so native GPU drivers remain completely untouched.
/// On older systems (missing `vulkan-1.dll` or Vulkan 1.0 loaders like `1.0.26.0`),
/// this pre-loads the bundled Khronos loader from `compat\vulkan-1.dll`.
pub fn ensure_vulkan_loader_compat() -> &'static VulkanLoaderStatus {
    static STATUS: OnceLock<VulkanLoaderStatus> = OnceLock::new();
    STATUS.get_or_init(ensure_vulkan_loader_compat_inner)
}

#[cfg(not(windows))]
fn ensure_vulkan_loader_compat_inner() -> VulkanLoaderStatus {
    VulkanLoaderStatus::NotApplicable
}

#[cfg(not(windows))]
pub fn probe_opengl_capability() -> OpenGlProbeResult {
    OpenGlProbeResult {
        supports_glow: true,
        supports_core_32: true,
        major: 3,
        minor: 3,
        note: "Non-Windows platform; assuming OpenGL available".into(),
        ..Default::default()
    }
}

#[cfg(not(windows))]
pub fn show_fatal_error_dialog(title: &str, message: &str) {
    eprintln!("[{title}] {message}");
}

#[cfg(windows)]
fn ensure_vulkan_loader_compat_inner() -> VulkanLoaderStatus {
    use win32::*;

    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
    const LOAD_LIBRARY_SEARCH_DEFAULT_DIRS: u32 = 0x0000_1000;

    // 1. Check whether System32\vulkan-1.dll already exists and supports Vulkan 1.1+.
    let sys_name = to_wide("vulkan-1.dll");
    let sys_handle =
        unsafe { LoadLibraryExW(sys_name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    let sys_reason = if !sys_handle.is_null() {
        let sym = unsafe { GetProcAddress(sys_handle, c"vkGetPhysicalDeviceProperties2".as_ptr()) };
        let has_vk11 = !sym.is_null();
        // Always release the temporary probe handle before possibly loading compat\vulkan-1.dll.
        unsafe { FreeLibrary(sys_handle) };
        if has_vk11 {
            tracing::info!("System vulkan-1.dll supports Vulkan 1.1+ (vkGetPhysicalDeviceProperties2 present)");
            return VulkanLoaderStatus::SystemNative;
        }
        "System32\\vulkan-1.dll is outdated (Vulkan 1.0, missing vkGetPhysicalDeviceProperties2)"
            .to_string()
    } else {
        let err = unsafe { GetLastError() };
        format!("System32\\vulkan-1.dll is not installed (Win32 error {err})")
    };

    tracing::warn!(
        "{sys_reason}; searching for bundled compat\\vulkan-1.dll..."
    );

    // 2. Pre-load our bundled official Khronos Vulkan Loader so libmpv-2.dll resolves against it.
    let mut tried = Vec::new();
    for path in candidate_compat_vulkan_paths() {
        if !path.is_file() {
            continue;
        }
        let wide = to_wide(&path.to_string_lossy());
        let handle = unsafe {
            LoadLibraryExW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            )
        };
        if handle.is_null() {
            let err = unsafe { GetLastError() };
            tried.push(format!("{} (Win32 error {err})", path.display()));
            continue;
        }
        let sym = unsafe { GetProcAddress(handle, c"vkGetPhysicalDeviceProperties2".as_ptr()) };
        if sym.is_null() {
            unsafe { FreeLibrary(handle) };
            tried.push(format!("{} (missing vkGetPhysicalDeviceProperties2)", path.display()));
            continue;
        }
        // Intentionally keep `handle` loaded for the lifetime of the process so
        // libmpv-2.dll's static import table binds to this Vulkan 1.1+ loader.
        tracing::info!("Pre-loaded bundled Vulkan loader: {}", path.display());
        return VulkanLoaderStatus::CompatLoaded(path);
    }

    let detail = if tried.is_empty() {
        format!("{sys_reason}; bundled compat\\vulkan-1.dll not found")
    } else {
        format!("{sys_reason}; failed compat candidates: {}", tried.join("; "))
    };
    tracing::warn!("{detail}");
    VulkanLoaderStatus::MissingOrOutdated { reason: detail }
}

/// Probes the current GPU's WGL OpenGL support on a tiny hidden dummy window
/// BEFORE `winit` / `eframe` creates its event loop.
#[cfg(windows)]
pub fn probe_opengl_capability() -> OpenGlProbeResult {
    use std::ffi::CStr;
    use win32::*;

    let mut res = OpenGlProbeResult::default();

    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        let class_name = to_wide("IptvGlProbeDummyWindow");

        let wc = WndClassW {
            style: CS_OWNDC,
            lpfn_wnd_proc: DefWindowProcW,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinstance,
            h_icon: std::ptr::null_mut(),
            h_cursor: std::ptr::null_mut(),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
        };
        let atom = RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            class_name.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            16,
            16,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            res.note = format!("CreateWindowExW failed (err={})", GetLastError());
            if atom != 0 {
                UnregisterClassW(class_name.as_ptr(), hinstance);
            }
            return res;
        }

        let hdc = GetDC(hwnd);
        if hdc.is_null() {
            res.note = "GetDC returned null".into();
            DestroyWindow(hwnd);
            if atom != 0 {
                UnregisterClassW(class_name.as_ptr(), hinstance);
            }
            return res;
        }

        let pfd = PixelFormatDescriptor {
            n_size: std::mem::size_of::<PixelFormatDescriptor>() as u16,
            n_version: 1,
            dw_flags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
            i_pixel_type: PFD_TYPE_RGBA,
            c_color_bits: 32,
            c_alpha_bits: 8,
            c_depth_bits: 24,
            c_stencil_bits: 8,
            i_layer_type: PFD_MAIN_PLANE,
            ..Default::default()
        };

        let pf = ChoosePixelFormat(hdc, &pfd);
        if pf == 0 || SetPixelFormat(hdc, pf, &pfd) == 0 {
            res.note = format!("Choose/SetPixelFormat failed (err={})", GetLastError());
            ReleaseDC(hwnd, hdc);
            DestroyWindow(hwnd);
            if atom != 0 {
                UnregisterClassW(class_name.as_ptr(), hinstance);
            }
            return res;
        }

        let opengl32 = to_wide("opengl32.dll");
        let gl_mod = LoadLibraryExW(opengl32.as_ptr(), std::ptr::null_mut(), 0);
        if gl_mod.is_null() {
            res.note = "Failed to load opengl32.dll".into();
            ReleaseDC(hwnd, hdc);
            DestroyWindow(hwnd);
            if atom != 0 {
                UnregisterClassW(class_name.as_ptr(), hinstance);
            }
            return res;
        }

        type FnWglCreateContext = unsafe extern "system" fn(Hdc) -> Hglrc;
        type FnWglDeleteContext = unsafe extern "system" fn(Hglrc) -> i32;
        type FnWglMakeCurrent = unsafe extern "system" fn(Hdc, Hglrc) -> i32;
        type FnWglGetProcAddress = unsafe extern "system" fn(*const i8) -> *mut std::ffi::c_void;
        type FnGlGetString = unsafe extern "system" fn(u32) -> *const u8;
        type FnWglCreateContextAttribsArb =
            unsafe extern "system" fn(Hdc, Hglrc, *const i32) -> Hglrc;

        let p_create = GetProcAddress(gl_mod, c"wglCreateContext".as_ptr());
        let p_delete = GetProcAddress(gl_mod, c"wglDeleteContext".as_ptr());
        let p_current = GetProcAddress(gl_mod, c"wglMakeCurrent".as_ptr());
        let p_getproc = GetProcAddress(gl_mod, c"wglGetProcAddress".as_ptr());
        let p_getstr = GetProcAddress(gl_mod, c"glGetString".as_ptr());

        if p_create.is_null()
            || p_delete.is_null()
            || p_current.is_null()
            || p_getproc.is_null()
            || p_getstr.is_null()
        {
            res.note = "Missing core WGL/GL symbols in opengl32.dll".into();
            FreeLibrary(gl_mod);
            ReleaseDC(hwnd, hdc);
            DestroyWindow(hwnd);
            if atom != 0 {
                UnregisterClassW(class_name.as_ptr(), hinstance);
            }
            return res;
        }

        let wgl_create: FnWglCreateContext = std::mem::transmute(p_create);
        let wgl_delete: FnWglDeleteContext = std::mem::transmute(p_delete);
        let wgl_make_current: FnWglMakeCurrent = std::mem::transmute(p_current);
        let wgl_get_proc: FnWglGetProcAddress = std::mem::transmute(p_getproc);
        let gl_get_string: FnGlGetString = std::mem::transmute(p_getstr);

        let hglrc = wgl_create(hdc);
        if hglrc.is_null() || wgl_make_current(hdc, hglrc) == 0 {
            res.note = format!("wglCreateContext/MakeCurrent failed (err={})", GetLastError());
            if !hglrc.is_null() {
                wgl_delete(hglrc);
            }
            FreeLibrary(gl_mod);
            ReleaseDC(hwnd, hdc);
            DestroyWindow(hwnd);
            if atom != 0 {
                UnregisterClassW(class_name.as_ptr(), hinstance);
            }
            return res;
        }

        let read_gl_str = |name: u32| -> String {
            let ptr = gl_get_string(name);
            if ptr.is_null() {
                String::new()
            } else {
                CStr::from_ptr(ptr as *const i8)
                    .to_string_lossy()
                    .into_owned()
            }
        };

        res.vendor = read_gl_str(0x1F00); // GL_VENDOR
        res.renderer = read_gl_str(0x1F01); // GL_RENDERER
        res.version_string = read_gl_str(0x1F02); // GL_VERSION
        let (maj, min) = parse_gl_version(&res.version_string);
        res.major = maj;
        res.minor = min;
        res.is_gdi_generic = res.renderer.to_ascii_lowercase().contains("gdi generic");

        // Test creating an OpenGL 3.2 Core context via wglCreateContextAttribsARB,
        // matching what glutin/eframe requires on Windows.
        let p_attribs = wgl_get_proc(c"wglCreateContextAttribsARB".as_ptr());
        let addr = p_attribs as usize;
        if addr != 0 && addr != 1 && addr != 2 && addr != 3 && addr != usize::MAX {
            let wgl_create_attribs: FnWglCreateContextAttribsArb = std::mem::transmute(p_attribs);
            const WGL_CONTEXT_MAJOR_VERSION_ARB: i32 = 0x2091;
            const WGL_CONTEXT_MINOR_VERSION_ARB: i32 = 0x2092;
            const WGL_CONTEXT_PROFILE_MASK_ARB: i32 = 0x9126;
            const WGL_CONTEXT_CORE_PROFILE_BIT_ARB: i32 = 0x0001;
            let attribs = [
                WGL_CONTEXT_MAJOR_VERSION_ARB,
                3,
                WGL_CONTEXT_MINOR_VERSION_ARB,
                2,
                WGL_CONTEXT_PROFILE_MASK_ARB,
                WGL_CONTEXT_CORE_PROFILE_BIT_ARB,
                0,
            ];
            let core_ctx = wgl_create_attribs(hdc, std::ptr::null_mut(), attribs.as_ptr());
            if !core_ctx.is_null() {
                res.supports_core_32 = true;
                wgl_delete(core_ctx);
            } else {
                res.note = format!(
                    "wglCreateContextAttribsARB(3.2 Core) rejected (err=0x{:08X})",
                    GetLastError()
                );
            }
        } else {
            res.note = "wglCreateContextAttribsARB not exposed by GPU driver".into();
        }

        res.supports_glow = !res.is_gdi_generic
            && res.supports_core_32
            && (res.major > 3 || (res.major == 3 && res.minor >= 2));

        if res.supports_glow && res.note.is_empty() {
            res.note = "Hardware OpenGL >= 3.2 Core ready".into();
        } else if res.note.is_empty() {
            res.note = format!(
                "OpenGL {}.{} ({}) below OpenGL 3.2 Core requirement",
                res.major, res.minor, res.renderer
            );
        }

        wgl_make_current(std::ptr::null_mut(), std::ptr::null_mut());
        wgl_delete(hglrc);
        FreeLibrary(gl_mod);
        ReleaseDC(hwnd, hdc);
        DestroyWindow(hwnd);
        if atom != 0 {
            UnregisterClassW(class_name.as_ptr(), hinstance);
        }
    }

    res
}

/// Displays a native Windows error MessageBox so fatal startup errors are visible.
#[cfg(windows)]
pub fn show_fatal_error_dialog(title: &str, message: &str) {
    use win32::*;
    let title_w = to_wide(title);
    let msg_w = to_wide(message);
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            msg_w.as_ptr(),
            title_w.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;

    pub type Hmodule = *mut c_void;
    pub type Hinstance = *mut c_void;
    pub type Hwnd = *mut c_void;
    pub type Hdc = *mut c_void;
    pub type Hglrc = *mut c_void;

    pub const CS_OWNDC: u32 = 0x0020;
    pub const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
    pub const PFD_DOUBLEBUFFER: u32 = 0x0000_0001;
    pub const PFD_DRAW_TO_WINDOW: u32 = 0x0000_0004;
    pub const PFD_SUPPORT_OPENGL: u32 = 0x0000_0020;
    pub const PFD_TYPE_RGBA: u8 = 0;
    pub const PFD_MAIN_PLANE: u8 = 0;
    pub const MB_OK: u32 = 0x0000_0000;
    pub const MB_ICONERROR: u32 = 0x0000_0010;

    #[repr(C)]
    pub struct WndClassW {
        pub style: u32,
        pub lpfn_wnd_proc: unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize,
        pub cb_cls_extra: i32,
        pub cb_wnd_extra: i32,
        pub h_instance: Hinstance,
        pub h_icon: *mut c_void,
        pub h_cursor: *mut c_void,
        pub hbr_background: *mut c_void,
        pub lpsz_menu_name: *const u16,
        pub lpsz_class_name: *const u16,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct PixelFormatDescriptor {
        pub n_size: u16,
        pub n_version: u16,
        pub dw_flags: u32,
        pub i_pixel_type: u8,
        pub c_color_bits: u8,
        pub c_red_bits: u8,
        pub c_red_shift: u8,
        pub c_green_bits: u8,
        pub c_green_shift: u8,
        pub c_blue_bits: u8,
        pub c_blue_shift: u8,
        pub c_alpha_bits: u8,
        pub c_alpha_shift: u8,
        pub c_accum_bits: u8,
        pub c_accum_red_bits: u8,
        pub c_accum_green_bits: u8,
        pub c_accum_blue_bits: u8,
        pub c_accum_alpha_bits: u8,
        pub c_depth_bits: u8,
        pub c_stencil_bits: u8,
        pub c_aux_buffers: u8,
        pub i_layer_type: u8,
        pub b_reserved: u8,
        pub dw_layer_mask: u32,
        pub dw_visible_mask: u32,
        pub dw_damage_mask: u32,
    }

    pub fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn LoadLibraryExW(lp_lib_file_name: *const u16, h_file: *mut c_void, dw_flags: u32) -> Hmodule;
        pub fn GetProcAddress(h_module: Hmodule, lp_proc_name: *const i8) -> *mut c_void;
        pub fn FreeLibrary(h_lib_module: Hmodule) -> i32;
        pub fn GetLastError() -> u32;
        pub fn GetModuleHandleW(lp_module_name: *const u16) -> Hinstance;
    }

    #[link(name = "user32")]
    extern "system" {
        pub fn RegisterClassW(lp_wnd_class: *const WndClassW) -> u16;
        pub fn UnregisterClassW(lp_class_name: *const u16, h_instance: Hinstance) -> i32;
        pub fn CreateWindowExW(
            dw_ex_style: u32,
            lp_class_name: *const u16,
            lp_window_name: *const u16,
            dw_style: u32,
            x: i32,
            y: i32,
            n_width: i32,
            n_height: i32,
            h_wnd_parent: Hwnd,
            h_menu: *mut c_void,
            h_instance: Hinstance,
            lp_param: *mut c_void,
        ) -> Hwnd;
        pub fn DestroyWindow(h_wnd: Hwnd) -> i32;
        pub fn DefWindowProcW(h_wnd: Hwnd, msg: u32, w_param: usize, l_param: isize) -> isize;
        pub fn GetDC(h_wnd: Hwnd) -> Hdc;
        pub fn ReleaseDC(h_wnd: Hwnd, h_dc: Hdc) -> i32;
        pub fn MessageBoxW(
            h_wnd: Hwnd,
            lp_text: *const u16,
            lp_caption: *const u16,
            u_type: u32,
        ) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        pub fn ChoosePixelFormat(hdc: Hdc, ppfd: *const PixelFormatDescriptor) -> i32;
        pub fn SetPixelFormat(hdc: Hdc, format: i32, ppfd: *const PixelFormatDescriptor) -> i32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_various_opengl_version_strings() {
        assert_eq!(parse_gl_version("3.1.0 - Build 9.17.10.4459"), (3, 1));
        assert_eq!(parse_gl_version("4.6.0 NVIDIA 376.54"), (4, 6));
        assert_eq!(parse_gl_version("1.1.0"), (1, 1));
        assert_eq!(parse_gl_version("OpenGL ES 3.0 Mesa 23.1"), (3, 0));
        assert_eq!(parse_gl_version(""), (0, 0));
    }

    #[test]
    fn parses_renderer_preferences() {
        assert_eq!(RendererPreference::parse("auto"), Some(RendererPreference::Auto));
        assert_eq!(RendererPreference::parse("GLOW"), Some(RendererPreference::Glow));
        assert_eq!(RendererPreference::parse("wgpu"), Some(RendererPreference::Wgpu));
        assert_eq!(RendererPreference::parse("software"), Some(RendererPreference::Software));
        assert_eq!(RendererPreference::parse("warp"), Some(RendererPreference::Software));
        assert_eq!(RendererPreference::parse("unknown"), None);
    }
}
