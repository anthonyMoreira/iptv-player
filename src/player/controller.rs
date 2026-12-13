use std::ffi::{c_int, c_void, CString};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eframe::glow::{self, HasContext};
use serde::{Deserialize, Serialize};

use super::mpv_ffi::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaTrack {
    pub id: i64,
    pub track_type: String, // "video" | "audio" | "sub"
    pub title: Option<String>,
    pub lang: Option<String>,
    pub codec: Option<String>,
    pub selected: bool,
}

impl MediaTrack {
    pub fn display_label(&self) -> String {
        let mut parts = vec![format!("#{}", self.id)];
        if let Some(lang) = &self.lang {
            if !lang.is_empty() {
                parts.push(lang.to_uppercase());
            }
        }
        if let Some(title) = &self.title {
            if !title.is_empty() {
                parts.push(title.clone());
            }
        }
        if let Some(codec) = &self.codec {
            if !codec.is_empty() {
                parts.push(format!("({codec})"));
            }
        }
        parts.join(" ")
    }
}

#[derive(Debug, Clone)]
pub struct NowPlaying {
    pub title: String,
    pub url: String,
    pub is_live: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PlaybackSnapshot {
    pub is_active: bool,
    pub file_loaded: bool,
    pub is_paused: bool,
    pub is_buffering: bool,
    pub is_live: bool,
    pub title: String,
    pub time_pos: f64,
    pub duration: f64,
    pub volume: f64,
    pub muted: bool,
    pub video_w: i32,
    pub video_h: i32,
    pub video_codec: String,
    pub audio_codec: String,
    pub audio_samplerate: i32,
    pub audio_tracks: Vec<MediaTrack>,
    pub sub_tracks: Vec<MediaTrack>,
    pub selected_aid: String,
    pub selected_sid: String,
    pub frames_rendered: u64,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FrameStats {
    pub width: u32,
    pub height: u32,
    pub mean_luma: f64,
    pub std_dev_luma: f64,
    pub non_black_ratio: f64,
    pub hash: u64,
}

struct RepaintState {
    needs_render: AtomicBool,
    egui_ctx: Option<egui::Context>,
}

unsafe extern "C" fn on_mpv_render_update(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    let state = &*(ctx as *const RepaintState);
    state.needs_render.store(true, Ordering::Release);
    if let Some(egui_ctx) = &state.egui_ctx {
        egui_ctx.request_repaint();
    }
}

/// GPU-backed OpenGL FBO + `libmpv-2.dll` player with automatic software-render fallback
/// and strict single-connection control.
pub struct MpvPlayer {
    lib: MpvLib,
    handle: *mut MpvHandle,
    render_ctx: *mut MpvRenderContext,
    _gl_loader: Option<Box<WinGlLoader>>,
    repaint_state: Box<RepaintState>,

    // Offscreen OpenGL framebuffer where libmpv draws zero-copy video frames (Glow backend)
    fbo: Option<glow::Framebuffer>,
    fbo_tex: Option<glow::Texture>,
    fbo_size: (i32, i32),

    // Software fallback RGBA buffer + egui texture (Wgpu / WARP / legacy OpenGL fallback)
    sw_texture: Option<egui::TextureHandle>,
    sw_buffer: Vec<u8>,
    sw_size: (usize, usize),

    pub now_playing: Option<NowPlaying>,
    pub snapshot: PlaybackSnapshot,
    last_prop_poll: Instant,
    is_sw_mode: bool,
}

impl MpvPlayer {
    /// Creates an OpenGL-backed `MpvPlayer` attached to `eframe`'s active `glow` context.
    pub fn new_opengl(
        gl: &glow::Context,
        egui_ctx: egui::Context,
    ) -> Result<Self, MpvError> {
        let lib = MpvLib::load()?;
        let handle = create_configured_mpv(&lib, MpvInitProfile::OpenGl)?;

        let mut gl_loader = Box::new(WinGlLoader::new()?);
        let api_type = CString::new("opengl").map_err(|_| MpvError::InvalidString)?;
        let mut gl_init = MpvOpenglInitParams {
            get_proc_address: wgl_proc_address_trampoline,
            get_proc_address_ctx: (&mut *gl_loader as *mut WinGlLoader) as *mut c_void,
        };

        let params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_API_TYPE,
                data: api_type.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: (&mut gl_init as *mut MpvOpenglInitParams) as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        let mut render_ctx: *mut MpvRenderContext = std::ptr::null_mut();
        let rc = unsafe { (lib.render_context_create)(&mut render_ctx, handle, params.as_ptr()) };
        if let Err(e) = lib.check(rc) {
            unsafe { (lib.terminate_destroy)(handle) };
            return Err(e);
        }

        let mut repaint_state = Box::new(RepaintState {
            needs_render: AtomicBool::new(false),
            egui_ctx: Some(egui_ctx),
        });
        unsafe {
            (lib.render_context_set_update_callback)(
                render_ctx,
                on_mpv_render_update,
                (&mut *repaint_state as *mut RepaintState) as *mut c_void,
            );
        }

        let mut player = Self {
            lib,
            handle,
            render_ctx,
            _gl_loader: Some(gl_loader),
            repaint_state,
            fbo: None,
            fbo_tex: None,
            fbo_size: (0, 0),
            sw_texture: None,
            sw_buffer: Vec::new(),
            sw_size: (0, 0),
            now_playing: None,
            snapshot: PlaybackSnapshot {
                volume: 85.0,
                ..Default::default()
            },
            last_prop_poll: Instant::now() - Duration::from_secs(1),
            is_sw_mode: false,
        };
        if !player.ensure_fbo(gl, 640, 360) {
            player.destroy_gl(gl);
            return Err(MpvError::MpvCode {
                code: -1,
                message: "OpenGL framebuffer initialization failed".into(),
            });
        }
        Ok(player)
    }

    /// Creates a UI-ready software-rendered `MpvPlayer` (with real audio output) for
    /// `eframe::Renderer::Wgpu`, Microsoft WARP, or legacy GPUs where OpenGL FBO init fails.
    pub fn new_software_ui(egui_ctx: egui::Context) -> Result<Self, MpvError> {
        let lib = MpvLib::load()?;
        let handle = create_configured_mpv(&lib, MpvInitProfile::SoftwareUi)?;
        Self::finish_software_init(lib, handle, Some(egui_ctx), 85.0, false)
    }

    /// Creates a headless software-rendered `MpvPlayer` for automated unit/integration tests.
    pub fn new_software() -> Result<Self, MpvError> {
        let lib = MpvLib::load()?;
        let handle = create_configured_mpv(&lib, MpvInitProfile::SoftwareHeadless)?;
        Self::finish_software_init(lib, handle, None, 0.0, true)
    }

    fn finish_software_init(
        lib: MpvLib,
        handle: *mut MpvHandle,
        egui_ctx: Option<egui::Context>,
        volume: f64,
        muted: bool,
    ) -> Result<Self, MpvError> {
        let api_type = CString::new("sw").map_err(|_| MpvError::InvalidString)?;
        let params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_API_TYPE,
                data: api_type.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        let mut render_ctx: *mut MpvRenderContext = std::ptr::null_mut();
        let rc = unsafe { (lib.render_context_create)(&mut render_ctx, handle, params.as_ptr()) };
        if let Err(e) = lib.check(rc) {
            unsafe { (lib.terminate_destroy)(handle) };
            return Err(e);
        }

        let mut repaint_state = Box::new(RepaintState {
            needs_render: AtomicBool::new(false),
            egui_ctx,
        });
        unsafe {
            (lib.render_context_set_update_callback)(
                render_ctx,
                on_mpv_render_update,
                (&mut *repaint_state as *mut RepaintState) as *mut c_void,
            );
        }

        Ok(Self {
            lib,
            handle,
            render_ctx,
            _gl_loader: None,
            repaint_state,
            fbo: None,
            fbo_tex: None,
            fbo_size: (0, 0),
            sw_texture: None,
            sw_buffer: Vec::new(),
            sw_size: (0, 0),
            now_playing: None,
            snapshot: PlaybackSnapshot {
                volume,
                muted,
                ..Default::default()
            },
            last_prop_poll: Instant::now() - Duration::from_secs(1),
            is_sw_mode: true,
        })
    }

    pub fn is_software_mode(&self) -> bool {
        self.is_sw_mode
    }

    /// Applies network options (User-Agent, proxy, TLS) to libmpv so stream playback matches API fixes.
    pub fn apply_network_options(&mut self, options: &crate::xtream::XtreamConnectionOptions) {
        unsafe {
            let _ = self
                .lib
                .set_property(self.handle, "user-agent", options.effective_user_agent());
            let proxy = options.custom_proxy.as_deref().unwrap_or("");
            let _ = self.lib.set_property(self.handle, "http-proxy", proxy);
            if options.accept_invalid_certs {
                let _ = self.lib.set_property(self.handle, "tls-verify", "no");
            }
        }
    }

    /// Enforces `max_connections = 1` by explicitly stopping any active stream before loading the next.
    pub fn play(&mut self, url: &str, title: &str, is_live: bool) -> Result<(), MpvError> {
        if self.snapshot.is_active {
            let _ = unsafe { self.lib.command(self.handle, &["stop"]) };
            // Give the TCP socket a brief moment to close cleanly on single-connection panels
            std::thread::sleep(Duration::from_millis(80));
        }

        self.snapshot.is_active = true;
        self.snapshot.file_loaded = false;
        self.snapshot.is_paused = false;
        self.snapshot.is_buffering = true;
        self.snapshot.is_live = is_live;
        self.snapshot.title = title.to_string();
        self.snapshot.time_pos = 0.0;
        self.snapshot.duration = 0.0;
        self.snapshot.video_w = 0;
        self.snapshot.video_h = 0;
        self.snapshot.frames_rendered = 0;
        self.snapshot.last_error = None;
        self.now_playing = Some(NowPlaying {
            title: title.to_string(),
            url: url.to_string(),
            is_live,
        });

        unsafe {
            let _ = self.lib.set_property(self.handle, "pause", "no");
            self.lib.command(self.handle, &["loadfile", url, "replace"])
        }
    }

    pub fn stop(&mut self) {
        let _ = unsafe { self.lib.command(self.handle, &["stop"]) };
        self.snapshot.is_active = false;
        self.snapshot.file_loaded = false;
        self.snapshot.is_buffering = false;
        self.snapshot.is_paused = false;
        self.snapshot.time_pos = 0.0;
        self.snapshot.duration = 0.0;
        self.snapshot.audio_tracks.clear();
        self.snapshot.sub_tracks.clear();
        self.now_playing = None;
    }

    pub fn toggle_pause(&mut self) {
        if !self.snapshot.is_active {
            return;
        }
        let next = if self.snapshot.is_paused { "no" } else { "yes" };
        if unsafe { self.lib.set_property(self.handle, "pause", next) }.is_ok() {
            self.snapshot.is_paused = !self.snapshot.is_paused;
        }
    }

    pub fn set_volume(&mut self, vol: f64) {
        let clamped = vol.clamp(0.0, 130.0);
        if unsafe {
            self.lib
                .set_property(self.handle, "volume", &format!("{clamped:.0}"))
        }
        .is_ok()
        {
            self.snapshot.volume = clamped;
        }
    }

    pub fn toggle_mute(&mut self) {
        let next = if self.snapshot.muted { "no" } else { "yes" };
        if unsafe { self.lib.set_property(self.handle, "mute", next) }.is_ok() {
            self.snapshot.muted = !self.snapshot.muted;
        }
    }

    pub fn seek_absolute(&mut self, seconds: f64) {
        if !self.snapshot.is_active || self.snapshot.is_live {
            return;
        }
        let target = seconds.max(0.0);
        let s = format!("{target:.2}");
        let _ = unsafe { self.lib.command(self.handle, &["seek", &s, "absolute"]) };
    }

    pub fn seek_relative(&mut self, delta_seconds: f64) {
        if !self.snapshot.is_active || self.snapshot.is_live {
            return;
        }
        let s = format!("{delta_seconds:.2}");
        let _ = unsafe { self.lib.command(self.handle, &["seek", &s, "relative"]) };
    }

    pub fn set_audio_track(&mut self, aid: &str) {
        if unsafe { self.lib.set_property(self.handle, "aid", aid) }.is_ok() {
            self.snapshot.selected_aid = aid.to_string();
            self.refresh_tracks();
        }
    }

    pub fn set_subtitle_track(&mut self, sid: &str) {
        if unsafe { self.lib.set_property(self.handle, "sid", sid) }.is_ok() {
            self.snapshot.selected_sid = sid.to_string();
            self.refresh_tracks();
        }
    }

    /// Drains pending `libmpv` events and periodically refreshes playback telemetry.
    pub fn poll_events(&mut self) {
        loop {
            let ev_ptr = unsafe { (self.lib.wait_event)(self.handle, 0.0) };
            if ev_ptr.is_null() {
                break;
            }
            let ev = unsafe { &*ev_ptr };
            match ev.event_id {
                MPV_EVENT_NONE => break,
                MPV_EVENT_START_FILE => {
                    self.snapshot.is_buffering = true;
                    self.snapshot.last_error = None;
                }
                MPV_EVENT_FILE_LOADED => {
                    self.snapshot.file_loaded = true;
                    self.snapshot.is_buffering = false;
                    self.refresh_properties();
                    self.refresh_tracks();
                }
                MPV_EVENT_PLAYBACK_RESTART => {
                    self.snapshot.is_buffering = false;
                    self.refresh_properties();
                }
                MPV_EVENT_END_FILE => {
                    if !ev.data.is_null() {
                        let ef = unsafe { &*(ev.data as *const MpvEventEndFile) };
                        if ef.reason == MPV_END_FILE_REASON_ERROR {
                            let err_msg = unsafe {
                                let p = (self.lib.error_string)(ef.error);
                                if p.is_null() {
                                    format!("Playback error ({})", ef.error)
                                } else {
                                    std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
                                }
                            };
                            self.snapshot.last_error = Some(err_msg);
                            self.snapshot.is_buffering = false;
                            self.snapshot.is_active = false;
                        } else if ef.reason == MPV_END_FILE_REASON_EOF {
                            self.snapshot.is_buffering = false;
                        }
                    }
                }
                MPV_EVENT_SHUTDOWN => {
                    self.snapshot.is_active = false;
                }
                _ => {}
            }
        }

        if self.snapshot.is_active && self.last_prop_poll.elapsed() >= Duration::from_millis(200) {
            self.refresh_properties();
            self.last_prop_poll = Instant::now();
        }
    }

    pub fn refresh_properties(&mut self) {
        unsafe {
            if let Some(v) = self.lib.get_property(self.handle, "time-pos") {
                if let Ok(f) = v.parse::<f64>() {
                    self.snapshot.time_pos = f;
                }
            }
            if let Some(v) = self.lib.get_property(self.handle, "duration") {
                if let Ok(f) = v.parse::<f64>() {
                    self.snapshot.duration = f;
                }
            }
            if let Some(v) = self.lib.get_property(self.handle, "pause") {
                self.snapshot.is_paused = v == "yes";
            }
            if let Some(v) = self.lib.get_property(self.handle, "paused-for-cache") {
                if self.snapshot.file_loaded {
                    self.snapshot.is_buffering = v == "yes";
                }
            }
            if let Some(v) = self.lib.get_property(self.handle, "video-params/w") {
                if let Ok(w) = v.parse::<i32>() {
                    self.snapshot.video_w = w;
                }
            }
            if let Some(v) = self.lib.get_property(self.handle, "video-params/h") {
                if let Ok(h) = v.parse::<i32>() {
                    self.snapshot.video_h = h;
                }
            }
            if let Some(v) = self.lib.get_property(self.handle, "video-codec") {
                self.snapshot.video_codec = v;
            }
            if let Some(v) = self.lib.get_property(self.handle, "audio-codec") {
                self.snapshot.audio_codec = v;
            }
            if let Some(v) = self.lib.get_property(self.handle, "audio-params/samplerate") {
                if let Ok(sr) = v.parse::<i32>() {
                    self.snapshot.audio_samplerate = sr;
                }
            }
            if let Some(v) = self.lib.get_property(self.handle, "aid") {
                self.snapshot.selected_aid = v;
            }
            if let Some(v) = self.lib.get_property(self.handle, "sid") {
                self.snapshot.selected_sid = v;
            }
        }
    }

    pub fn refresh_tracks(&mut self) {
        let Some(raw) = (unsafe { self.lib.get_property(self.handle, "track-list") }) else {
            return;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return;
        };
        let Some(arr) = val.as_array() else {
            return;
        };
        let mut audio = Vec::new();
        let mut subs = Vec::new();
        for item in arr {
            let track_type = item
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let id = item.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
            let track = MediaTrack {
                id,
                track_type: track_type.clone(),
                title: item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                lang: item
                    .get("lang")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                codec: item
                    .get("codec")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                selected: item
                    .get("selected")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            };
            match track_type.as_str() {
                "audio" => audio.push(track),
                "sub" => subs.push(track),
                _ => {}
            }
        }
        self.snapshot.audio_tracks = audio;
        self.snapshot.sub_tracks = subs;
    }

    /// Renders any pending video frame into our offscreen OpenGL FBO.
    pub fn render_to_fbo(&mut self, gl: &glow::Context, target_w: i32, target_h: i32) {
        if self.is_sw_mode || self.render_ctx.is_null() {
            return;
        }
        let w = target_w.clamp(64, 3840);
        let h = target_h.clamp(64, 2160);
        let resized = self.ensure_fbo(gl, w, h);

        let dirty = self.repaint_state.needs_render.swap(false, Ordering::AcqRel);
        if !dirty && !resized {
            return;
        }

        let flags = unsafe { (self.lib.render_context_update)(self.render_ctx) };
        if (flags & MPV_RENDER_UPDATE_FRAME) == 0 && !resized {
            return;
        }

        let Some(fbo) = self.fbo else {
            return;
        };

        let mut fbo_param = MpvOpenglFbo {
            fbo: fbo.0.get() as c_int,
            w: self.fbo_size.0,
            h: self.fbo_size.1,
            internal_format: 0,
        };
        // OpenGL FBO origin is bottom-left; mpv renders top-down by default, so flip_y = 1
        // aligns row 0 with the bottom of the FBO so gl.blit_framebuffer displays right-side-up.
        let mut flip_y: c_int = 1;
        let mut block: c_int = 0;

        let params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_OPENGL_FBO,
                data: (&mut fbo_param as *mut MpvOpenglFbo) as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_FLIP_Y,
                data: (&mut flip_y as *mut c_int) as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                data: (&mut block as *mut c_int) as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        unsafe {
            let rc = (self.lib.render_context_render)(self.render_ctx, params.as_ptr());
            // Restore default framebuffer and clean GL bindings for egui_glow
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, None);
            if rc >= 0 && self.snapshot.file_loaded {
                self.snapshot.frames_rendered += 1;
            }
        }
    }

    /// Renders any pending video frame into an `egui::TextureHandle` when running in
    /// software compatibility mode (e.g. `wgpu` / WARP / legacy GPU fallback).
    pub fn render_to_egui_texture(&mut self, ctx: &egui::Context, target_w: i32, target_h: i32) {
        if !self.is_sw_mode || self.render_ctx.is_null() || !self.snapshot.is_active {
            return;
        }

        // Cap software render size to 1280x720 (and native video size when smaller) so older CPUs
        // like 2nd-gen Core i3 keep smooth framerates without wasted software upscaling.
        let mut max_w = target_w.clamp(64, 1280);
        let mut max_h = target_h.clamp(64, 720);
        if self.snapshot.video_w > 0 && self.snapshot.video_h > 0 {
            max_w = max_w.min(self.snapshot.video_w.max(64));
            max_h = max_h.min(self.snapshot.video_h.max(64));
            let vid_aspect = (self.snapshot.video_w as f32) / (self.snapshot.video_h as f32);
            let box_aspect = (max_w as f32) / (max_h as f32);
            if box_aspect > vid_aspect {
                max_w = ((max_h as f32) * vid_aspect).round() as i32;
            } else {
                max_h = ((max_w as f32) / vid_aspect).round() as i32;
            }
        }
        // Align to even dimensions for clean YUV->RGB conversion
        let w = (max_w.max(64) & !1) as usize;
        let h = (max_h.max(64) & !1) as usize;
        let resized = self.sw_size != (w, h);

        let dirty = self.repaint_state.needs_render.swap(false, Ordering::AcqRel);
        if !dirty && !resized {
            return;
        }

        let flags = unsafe { (self.lib.render_context_update)(self.render_ctx) };
        if (flags & MPV_RENDER_UPDATE_FRAME) == 0 && !resized {
            return;
        }

        let stride = w * 4;
        let needed = stride * h;
        if self.sw_buffer.len() != needed {
            self.sw_buffer.resize(needed, 0);
        }
        self.sw_size = (w, h);

        let mut size: [c_int; 2] = [w as c_int, h as c_int];
        let Ok(format) = CString::new("rgba") else {
            return;
        };
        let mut stride_param: usize = stride;

        let params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_SIZE,
                data: size.as_mut_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_FORMAT,
                data: format.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_STRIDE,
                data: (&mut stride_param as *mut usize) as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_POINTER,
                data: self.sw_buffer.as_mut_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        let rc = unsafe { (self.lib.render_context_render)(self.render_ctx, params.as_ptr()) };
        if rc >= 0 {
            let color_img = egui::ColorImage::from_rgba_unmultiplied([w, h], &self.sw_buffer);
            match &mut self.sw_texture {
                Some(tex) => tex.set(color_img, egui::TextureOptions::LINEAR),
                None => {
                    self.sw_texture = Some(ctx.load_texture(
                        "mpv_sw_video_frame",
                        color_img,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            }
            if self.snapshot.file_loaded {
                self.snapshot.frames_rendered += 1;
            }
        }
    }

    pub fn sw_texture(&self) -> Option<&egui::TextureHandle> {
        self.sw_texture.as_ref()
    }

    /// Computes frame luminance stats from the last rendered software buffer (for smoke tests in Wgpu/SW mode).
    pub fn inspect_sw_pixels(&self, save_png: Option<&Path>) -> Option<FrameStats> {
        let (w, h) = self.sw_size;
        if w == 0 || h == 0 || self.sw_buffer.len() < w * h * 4 {
            return None;
        }
        if let Some(path) = save_png {
            if let Some(img) = image::RgbaImage::from_raw(w as u32, h as u32, self.sw_buffer.clone()) {
                let _ = img.save(path);
            }
        }
        Some(compute_frame_stats(&self.sw_buffer, w as u32, h as u32))
    }

    /// Computes frame luminance stats from either the OpenGL FBO or the software render buffer.
    pub fn inspect_video_pixels(
        &self,
        gl: Option<&glow::Context>,
        save_png: Option<&Path>,
    ) -> Option<FrameStats> {
        if self.is_sw_mode {
            self.inspect_sw_pixels(save_png)
        } else {
            gl.and_then(|g| self.inspect_fbo_pixels(g, save_png))
        }
    }

    pub fn fbo_handle(&self) -> Option<(glow::Framebuffer, i32, i32)> {
        self.fbo.map(|f| (f, self.fbo_size.0, self.fbo_size.1))
    }

    /// Reads back the current GPU FBO pixels (RGBA) to compute pixel luminance stats and optionally save a PNG.
    pub fn inspect_fbo_pixels(
        &self,
        gl: &glow::Context,
        save_png: Option<&Path>,
    ) -> Option<FrameStats> {
        let fbo = self.fbo?;
        let (w, h) = self.fbo_size;
        if w <= 0 || h <= 0 {
            return None;
        }
        let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
        unsafe {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
            gl.read_pixels(
                0,
                0,
                w,
                h,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut buf)),
            );
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
        }

        // Flip vertically for PNG output because GL read_pixels row 0 is bottom of image
        let row_bytes = (w as usize) * 4;
        let mut top_down = vec![0u8; buf.len()];
        for y in 0..(h as usize) {
            let src = ((h as usize) - 1 - y) * row_bytes;
            let dst = y * row_bytes;
            top_down[dst..dst + row_bytes].copy_from_slice(&buf[src..src + row_bytes]);
        }

        if let Some(path) = save_png {
            if let Some(img) = image::RgbaImage::from_raw(w as u32, h as u32, top_down.clone()) {
                let _ = img.save(path);
            }
        }

        Some(compute_frame_stats(&top_down, w as u32, h as u32))
    }

    /// Renders a frame via software API into an RGBA pixel buffer (used by offline unit tests).
    pub fn render_software_frame(
        &mut self,
        width: u32,
        height: u32,
        save_png: Option<&Path>,
    ) -> Option<FrameStats> {
        if !self.is_sw_mode || self.render_ctx.is_null() {
            return None;
        }
        let flags = unsafe { (self.lib.render_context_update)(self.render_ctx) };
        let _ = flags;

        let mut size: [c_int; 2] = [width as c_int, height as c_int];
        let format = CString::new("rgba").ok()?;
        let mut stride: usize = (width as usize) * 4;
        let mut pixels = vec![0u8; stride * (height as usize)];

        let params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_SIZE,
                data: size.as_mut_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_FORMAT,
                data: format.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_STRIDE,
                data: (&mut stride as *mut usize) as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_POINTER,
                data: pixels.as_mut_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        let rc = unsafe { (self.lib.render_context_render)(self.render_ctx, params.as_ptr()) };
        if rc < 0 {
            return None;
        }
        if let Some(path) = save_png {
            if let Some(img) = image::RgbaImage::from_raw(width, height, pixels.clone()) {
                let _ = img.save(path);
            }
        }
        Some(compute_frame_stats(&pixels, width, height))
    }

    pub fn destroy_gl(&mut self, gl: &glow::Context) {
        if !self.render_ctx.is_null() {
            unsafe { (self.lib.render_context_free)(self.render_ctx) };
            self.render_ctx = std::ptr::null_mut();
        }
        unsafe {
            if let Some(fbo) = self.fbo.take() {
                gl.delete_framebuffer(fbo);
            }
            if let Some(tex) = self.fbo_tex.take() {
                gl.delete_texture(tex);
            }
        }
    }

    fn ensure_fbo(&mut self, gl: &glow::Context, w: i32, h: i32) -> bool {
        if self.fbo.is_some() && self.fbo_size == (w, h) {
            return false;
        }
        unsafe {
            if let Some(old_fbo) = self.fbo.take() {
                gl.delete_framebuffer(old_fbo);
            }
            if let Some(old_tex) = self.fbo_tex.take() {
                gl.delete_texture(old_tex);
            }

            let Ok(tex) = gl.create_texture() else {
                tracing::error!("Failed to create OpenGL video texture");
                return false;
            };
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_S,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_T,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                w,
                h,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);

            let Ok(fbo) = gl.create_framebuffer() else {
                tracing::error!("Failed to create OpenGL video FBO");
                gl.delete_texture(tex);
                return false;
            };
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(tex),
                0,
            );
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            if status != glow::FRAMEBUFFER_COMPLETE {
                tracing::error!("OpenGL video FBO incomplete: 0x{status:X}");
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                gl.delete_framebuffer(fbo);
                gl.delete_texture(tex);
                return false;
            }
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);

            self.fbo = Some(fbo);
            self.fbo_tex = Some(tex);
            self.fbo_size = (w, h);
        }
        true
    }
}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        if !self.render_ctx.is_null() {
            unsafe { (self.lib.render_context_free)(self.render_ctx) };
            self.render_ctx = std::ptr::null_mut();
        }
        if !self.handle.is_null() {
            unsafe { (self.lib.terminate_destroy)(self.handle) };
            self.handle = std::ptr::null_mut();
        }
    }
}

#[derive(Clone, Copy)]
enum MpvInitProfile {
    OpenGl,
    SoftwareUi,
    SoftwareHeadless,
}

fn create_configured_mpv(lib: &MpvLib, profile: MpvInitProfile) -> Result<*mut MpvHandle, MpvError> {
    let handle = unsafe { (lib.create)() };
    if handle.is_null() {
        return Err(MpvError::MpvCode {
            code: -1,
            message: "mpv_create returned null".into(),
        });
    }

    let opts: &[(&str, &str)] = match profile {
        MpvInitProfile::OpenGl => &[
            ("vo", "libmpv"),
            ("hwdec", "auto-safe"),
            ("keep-open", "yes"),
            ("idle", "yes"),
            ("cache", "yes"),
            ("demuxer-max-bytes", "64MiB"),
            ("network-timeout", "15"),
            ("user-agent", "VLC/3.0.21 LibVLC/3.0.21"),
            (
                "stream-lavf-o",
                "reconnect=1,reconnect_streamed=1,reconnect_delay_max=5",
            ),
            ("volume", "85"),
            ("terminal", "no"),
        ],
        MpvInitProfile::SoftwareUi => &[
            ("vo", "libmpv"),
            ("hwdec", "no"),
            ("keep-open", "yes"),
            ("idle", "yes"),
            ("cache", "yes"),
            ("demuxer-max-bytes", "64MiB"),
            ("network-timeout", "15"),
            ("user-agent", "VLC/3.0.21 LibVLC/3.0.21"),
            (
                "stream-lavf-o",
                "reconnect=1,reconnect_streamed=1,reconnect_delay_max=5",
            ),
            ("volume", "85"),
            ("terminal", "no"),
        ],
        MpvInitProfile::SoftwareHeadless => &[
            ("vo", "libmpv"),
            ("ao", "null"),
            ("hwdec", "no"),
            ("keep-open", "yes"),
            ("idle", "yes"),
            ("cache", "yes"),
            ("network-timeout", "15"),
            ("user-agent", "VLC/3.0.21 LibVLC/3.0.21"),
            ("terminal", "no"),
        ],
    };

    for (k, v) in opts {
        let _ = unsafe { lib.set_option(handle, k, v) };
    }

    let rc = unsafe { (lib.initialize)(handle) };
    if let Err(e) = lib.check(rc) {
        unsafe { (lib.terminate_destroy)(handle) };
        return Err(e);
    }
    Ok(handle)
}

pub fn compute_frame_stats(rgba: &[u8], width: u32, height: u32) -> FrameStats {
    let pixel_count = (width as usize) * (height as usize);
    if pixel_count == 0 || rgba.len() < pixel_count * 4 {
        return FrameStats {
            width,
            height,
            mean_luma: 0.0,
            std_dev_luma: 0.0,
            non_black_ratio: 0.0,
            hash: 0,
        };
    }

    let mut sum = 0.0f64;
    let mut sum_sq = 0.0f64;
    let mut non_black = 0usize;
    let mut hash: u64 = 0xcbf29ce484222325;

    // Stride by 4 pixels for fast stats while remaining representative
    let step = 4usize;
    let mut sampled = 0usize;
    for i in (0..pixel_count).step_by(step) {
        let base = i * 4;
        let r = rgba[base] as f64;
        let g = rgba[base + 1] as f64;
        let b = rgba[base + 2] as f64;
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        sum += luma;
        sum_sq += luma * luma;
        if luma > 8.0 {
            non_black += 1;
        }
        hash ^= (rgba[base] as u64) ^ ((rgba[base + 1] as u64) << 8) ^ ((rgba[base + 2] as u64) << 16);
        hash = hash.wrapping_mul(0x100000001b3);
        sampled += 1;
    }

    let mean = sum / (sampled.max(1) as f64);
    let variance = (sum_sq / (sampled.max(1) as f64) - mean * mean).max(0.0);
    FrameStats {
        width,
        height,
        mean_luma: mean,
        std_dev_luma: variance.sqrt(),
        non_black_ratio: (non_black as f64) / (sampled.max(1) as f64),
        hash,
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn offline_ffmpeg_mpegts_decodes_non_black_video_and_audio_in_libmpv() {
        // Skip gracefully only if ffmpeg isn't on PATH (it is installed on this Windows host)
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }

        let tmp = std::env::temp_dir().join("iptv_player_test_sample.ts");
        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=25:duration=3",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=3",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-f",
                "mpegts",
                tmp.to_str().unwrap(),
            ])
            .status()
            .expect("ffmpeg should run");
        assert!(status.success(), "ffmpeg failed to synthesize MPEG-TS fixture");

        let mut player = MpvPlayer::new_software().expect("libmpv-2.dll must load");
        player
            .play(tmp.to_str().unwrap(), "Synthetic TS Test", false)
            .expect("play synthetic TS");

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut frame_stats = None;
        while Instant::now() < deadline {
            player.poll_events();
            if player.snapshot.file_loaded && player.snapshot.video_w > 0 {
                if let Some(stats) = player.render_software_frame(320, 180, None) {
                    if stats.mean_luma > 10.0 && stats.std_dev_luma > 10.0 {
                        frame_stats = Some(stats);
                        break;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        let stats = frame_stats.expect("libmpv should decode a non-black MPEG-TS frame");
        assert_eq!(player.snapshot.video_w, 320);
        assert_eq!(player.snapshot.video_h, 180);
        assert!(player.snapshot.audio_samplerate > 0);
        assert!(stats.mean_luma > 10.0);
        assert!(stats.std_dev_luma > 10.0);
        assert!(stats.non_black_ratio > 0.5);

        player.stop();
        let _ = std::fs::remove_file(&tmp);
    }
}
