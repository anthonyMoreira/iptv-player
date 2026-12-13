#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use iptv_player::platform::{self, RendererPreference};
use iptv_player::storage::default_data_dir;
use iptv_player::ui::{AppLaunchConfig, IptvApp};

// Hint NVIDIA Optimus and AMD Switchable Graphics drivers on hybrid-GPU laptops
// to automatically select the discrete high-performance GPU on double-click.
#[cfg(windows)]
#[used]
#[no_mangle]
#[allow(non_upper_case_globals)]
pub static NvOptimusEnablement: u32 = 0x0000_0001;

#[cfg(windows)]
#[used]
#[no_mangle]
#[allow(non_upper_case_globals)]
pub static AmdPowerXpressRequestHighPerformance: i32 = 1;

const ENV_FALLBACK_STAGE: &str = "IPTV_FALLBACK_STAGE";

struct TeeWriter {
    file: Arc<Mutex<Option<File>>>,
}

impl Write for TeeWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(buf);
        if let Ok(mut guard) = self.file.lock() {
            if let Some(f) = guard.as_mut() {
                let _ = f.write_all(buf);
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let _ = std::io::stderr().flush();
        if let Ok(mut guard) = self.file.lock() {
            if let Some(f) = guard.as_mut() {
                let _ = f.flush();
            }
        }
        Ok(())
    }
}

fn init_logging() -> Option<PathBuf> {
    let data_dir = default_data_dir();
    let _ = std::fs::create_dir_all(&data_dir);
    let log_path = data_dir.join("iptv-player.log");
    let file = File::create(&log_path).ok();
    let has_file = file.is_some();
    let shared_file = Arc::new(Mutex::new(file));

    let make_writer = move || TeeWriter {
        file: shared_file.clone(),
    };

    let _ = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(make_writer)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                tracing_subscriber::EnvFilter::new("info,wgpu_hal=warn,wgpu_core=warn,naga=warn")
            }),
        )
        .try_init();

    if has_file {
        Some(log_path)
    } else {
        None
    }
}

fn load_window_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/icon.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

struct CliArgs {
    app_config: AppLaunchConfig,
    renderer: RendererPreference,
    renderer_explicit: bool,
    passthrough_args: Vec<String>,
}

fn parse_cli_args() -> CliArgs {
    let mut args = std::env::args().skip(1);
    let mut smoke_test = false;
    let mut screenshot_dir = None;
    let mut renderer = std::env::var("IPTV_RENDERER")
        .ok()
        .and_then(|v| RendererPreference::parse(&v))
        .unwrap_or(RendererPreference::Auto);
    let mut renderer_explicit = std::env::var("IPTV_RENDERER").is_ok();
    let mut passthrough_args = Vec::new();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--smoke-test" => {
                smoke_test = true;
                passthrough_args.push(arg);
            }
            "--screenshot-dir" => {
                passthrough_args.push(arg);
                if let Some(val) = args.next() {
                    passthrough_args.push(val.clone());
                    screenshot_dir = Some(PathBuf::from(val));
                }
            }
            "--renderer" => {
                if let Some(val) = args.next() {
                    if let Some(pref) = RendererPreference::parse(&val) {
                        renderer = pref;
                        renderer_explicit = pref != RendererPreference::Auto;
                    }
                }
            }
            other if other.starts_with("--renderer=") => {
                let val = &other["--renderer=".len()..];
                if let Some(pref) = RendererPreference::parse(val) {
                    renderer = pref;
                    renderer_explicit = pref != RendererPreference::Auto;
                }
            }
            _ => {
                passthrough_args.push(arg);
            }
        }
    }

    let smoke_test_url = if smoke_test {
        std::env::var("IPTV_TEST_URL").ok()
    } else {
        None
    };

    if smoke_test && screenshot_dir.is_none() {
        screenshot_dir = Some(PathBuf::from("smoke_output"));
    }

    CliArgs {
        app_config: AppLaunchConfig {
            smoke_test_url,
            screenshot_dir,
        },
        renderer,
        renderer_explicit,
        passthrough_args,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveBackend {
    Glow,
    WgpuAuto,
    WgpuGl,
    WgpuSoftware,
}

impl ActiveBackend {
    fn as_flag(self) -> &'static str {
        match self {
            Self::Glow => "glow",
            Self::WgpuAuto => "wgpu",
            Self::WgpuGl => "wgpu-gl",
            Self::WgpuSoftware => "software",
        }
    }
}

fn build_wgpu_configuration(mode: ActiveBackend) -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::wgpu;

    let prefer_software = mode == ActiveBackend::WgpuSoftware;
    let backends = match mode {
        ActiveBackend::WgpuGl => wgpu::Backends::GL,
        // Microsoft WARP (D3D12 software rasterizer) is built into every Windows 10/11 OS;
        // include GL as secondary fallback for legacy WDDM 1.2 display drivers where D3D12 flip swapchains fail.
        ActiveBackend::WgpuSoftware => wgpu::Backends::DX12 | wgpu::Backends::GL,
        _ => wgpu::Backends::DX12 | wgpu::Backends::VULKAN | wgpu::Backends::GL,
    };

    let selector: eframe::egui_wgpu::NativeAdapterSelectorMethod =
        Arc::new(move |adapters, surface| {
            let mut candidates: Vec<(i32, &wgpu::Adapter)> = Vec::new();
            for adapter in adapters {
                let info = adapter.get_info();
                let supported = surface.is_none_or(|s| adapter.is_surface_supported(s));
                // Note: wgpu's DX12 backend may report Microsoft Basic Render Driver (WARP, vendor 0x1414)
                // as IntegratedGpu instead of Cpu, so detect it explicitly by vendor/name too.
                let is_software = info.device_type == wgpu::DeviceType::Cpu
                    || info.vendor == 0x1414
                    || info
                        .name
                        .to_ascii_lowercase()
                        .contains("microsoft basic render");
                tracing::info!(
                    "wgpu adapter candidate: '{}' (type={:?}, backend={:?}, vendor=0x{:04X}, software={}, surface_supported={})",
                    info.name,
                    info.device_type,
                    info.backend,
                    info.vendor,
                    is_software,
                    supported
                );
                if !supported {
                    continue;
                }

                let device_rank = if prefer_software {
                    if is_software {
                        0
                    } else {
                        match info.device_type {
                            wgpu::DeviceType::VirtualGpu => 1,
                            wgpu::DeviceType::IntegratedGpu => 2,
                            wgpu::DeviceType::Other => 3,
                            wgpu::DeviceType::DiscreteGpu => 4,
                            wgpu::DeviceType::Cpu => 0,
                        }
                    }
                } else if is_software {
                    // Keep WARP as a clean fallback below all real hardware GPUs
                    4
                } else {
                    match info.device_type {
                        wgpu::DeviceType::DiscreteGpu => 0,
                        wgpu::DeviceType::IntegratedGpu => 1,
                        // wgpu's GL backend reports real hardware GPUs (e.g. GeForce GT 520MX) as Other
                        wgpu::DeviceType::Other => 2,
                        wgpu::DeviceType::VirtualGpu => 3,
                        wgpu::DeviceType::Cpu => 4,
                    }
                };
                let backend_rank = match info.backend {
                    wgpu::Backend::Dx12 => 0,
                    wgpu::Backend::Vulkan => 1,
                    wgpu::Backend::Gl => 2,
                    _ => 3,
                };
                candidates.push((device_rank * 10 + backend_rank, adapter));
            }

            candidates.sort_by_key(|(rank, _)| *rank);
            if let Some((_, chosen)) = candidates.first() {
                let info = chosen.get_info();
                tracing::info!(
                    "Selected wgpu adapter: '{}' ({:?}, {:?})",
                    info.name,
                    info.device_type,
                    info.backend
                );
                Ok((*chosen).clone())
            } else {
                Err("Aucun adaptateur graphique wgpu compatible trouvé".to_string())
            }
        });

    let device_descriptor = Arc::new(|adapter: &wgpu::Adapter| {
        let limits = wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
        wgpu::DeviceDescriptor {
            label: Some("iptv-player wgpu device"),
            required_features: wgpu::Features::default(),
            required_limits: limits,
            memory_hints: wgpu::MemoryHints::default(),
        }
    });

    eframe::egui_wgpu::WgpuConfiguration {
        wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(
            eframe::egui_wgpu::WgpuSetupCreateNew {
                instance_descriptor: wgpu::InstanceDescriptor {
                    backends,
                    ..Default::default()
                },
                native_adapter_selector: Some(selector),
                device_descriptor,
                ..Default::default()
            },
        ),
        ..Default::default()
    }
}

fn spawn_fallback_instance(
    next_backend: ActiveBackend,
    passthrough_args: &[String],
    wait_for_exit: bool,
) -> std::io::Result<Option<i32>> {
    let exe = std::env::current_exe()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--renderer").arg(next_backend.as_flag());
    cmd.args(passthrough_args);
    cmd.env(ENV_FALLBACK_STAGE, next_backend.as_flag());
    tracing::warn!(
        "Relaunching with fallback graphics backend: --renderer {}",
        next_backend.as_flag()
    );
    if wait_for_exit {
        let status = cmd.status()?;
        Ok(Some(status.code().unwrap_or(1)))
    } else {
        cmd.spawn()?;
        Ok(None)
    }
}

fn main() -> eframe::Result<()> {
    let log_path = init_logging();
    tracing::info!(
        "Starting Lecteur IPTV d'Anthony v{}",
        env!("CARGO_PKG_VERSION")
    );

    // Ensure a Vulkan 1.1+ compatible loader is loaded BEFORE eframe/wgpu or libmpv initializes.
    let vk_status = platform::ensure_vulkan_loader_compat();
    tracing::info!("Vulkan loader status: {:?}", vk_status);

    let cli = parse_cli_args();
    let is_smoke = cli.app_config.smoke_test_url.is_some();
    let fallback_stage = std::env::var(ENV_FALLBACK_STAGE).ok();

    let chosen_backend = match cli.renderer {
        RendererPreference::Auto => {
            let probe = platform::probe_opengl_capability();
            tracing::info!(
                "OpenGL probe: vendor='{}' renderer='{}' version='{}' ({}.{}) core32={} gdi={} -> supports_glow={} ({})",
                probe.vendor,
                probe.renderer,
                probe.version_string,
                probe.major,
                probe.minor,
                probe.supports_core_32,
                probe.is_gdi_generic,
                probe.supports_glow,
                probe.note
            );
            if probe.supports_glow {
                ActiveBackend::Glow
            } else {
                tracing::warn!(
                    "OpenGL hardware < 3.2 Core detected ({}); selecting wgpu/WARP compatibility backend automatically",
                    probe.note
                );
                ActiveBackend::WgpuAuto
            }
        }
        RendererPreference::Glow => ActiveBackend::Glow,
        RendererPreference::Wgpu => ActiveBackend::WgpuAuto,
        RendererPreference::WgpuGl => ActiveBackend::WgpuGl,
        RendererPreference::Software => ActiveBackend::WgpuSoftware,
    };

    tracing::info!("Launching eframe with backend: {:?}", chosen_backend);

    let exit_code_slot: Arc<Mutex<Option<i32>>> = Arc::new(Mutex::new(None));
    let exit_code_for_app = exit_code_slot.clone();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Lecteur IPTV d'Anthony")
        .with_inner_size([1280.0, 740.0])
        .with_min_inner_size([960.0, 560.0]);
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let native_options = match chosen_backend {
        ActiveBackend::Glow => eframe::NativeOptions {
            viewport,
            renderer: eframe::Renderer::Glow,
            ..Default::default()
        },
        ActiveBackend::WgpuAuto | ActiveBackend::WgpuGl | ActiveBackend::WgpuSoftware => {
            eframe::NativeOptions {
                viewport,
                renderer: eframe::Renderer::Wgpu,
                wgpu_options: build_wgpu_configuration(chosen_backend),
                ..Default::default()
            }
        }
    };

    let app_config = cli.app_config;
    // Catch panics from eframe/wgpu (e.g. DX12 swapchain failure on legacy WDDM 1.2 drivers)
    // so we can automatically fall back to the next graphics tier instead of dying silently.
    let run_outcome: Result<eframe::Result<()>, String> =
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            eframe::run_native(
                "Lecteur IPTV d'Anthony",
                native_options,
                Box::new(move |cc| {
                    let app = IptvApp::new(cc, app_config);
                    Ok(Box::new(ExitCodeWrapper {
                        inner: app,
                        exit_slot: exit_code_for_app,
                    }))
                }),
            )
        })) {
            Ok(res) => Ok(res),
            Err(payload) => {
                let panic_msg = if let Some(s) = payload.downcast_ref::<&str>() {
                    (*s).to_string()
                } else if let Some(s) = payload.downcast_ref::<String>() {
                    s.clone()
                } else {
                    "panic interne du moteur graphique".to_string()
                };
                Err(panic_msg)
            }
        };

    let failure_msg: Option<String> = match &run_outcome {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(e.to_string()),
        Err(panic_msg) => Some(panic_msg.clone()),
    };

    if let Some(err_str) = failure_msg {
        tracing::error!("eframe failed with backend {:?}: {err_str}", chosen_backend);

        // winit does not allow recreating an EventLoop in the same process, so when a backend
        // fails during startup we cleanly relaunch with the next compatibility tier.
        let allow_auto_fallback = !cli.renderer_explicit || fallback_stage.is_some();
        let next_backend = if allow_auto_fallback {
            match chosen_backend {
                ActiveBackend::Glow if fallback_stage.is_none() => Some(ActiveBackend::WgpuAuto),
                ActiveBackend::WgpuAuto if fallback_stage.as_deref() != Some("wgpu-gl") && fallback_stage.as_deref() != Some("software") => {
                    Some(ActiveBackend::WgpuGl)
                }
                ActiveBackend::WgpuGl if fallback_stage.as_deref() != Some("software") => {
                    Some(ActiveBackend::WgpuSoftware)
                }
                _ => None,
            }
        } else if chosen_backend == ActiveBackend::WgpuSoftware
            && fallback_stage.as_deref() != Some("wgpu-gl")
        {
            // If DX12 WARP swapchain fails on a WDDM 1.2 display driver, retry Wgpu GL
            Some(ActiveBackend::WgpuGl)
        } else {
            None
        };

        if let Some(next) = next_backend {
            match spawn_fallback_instance(next, &cli.passthrough_args, is_smoke) {
                Ok(Some(code)) => std::process::exit(code),
                Ok(None) => return Ok(()),
                Err(spawn_err) => {
                    tracing::error!("Failed to spawn fallback instance: {spawn_err}");
                }
            }
        }

        if !is_smoke {
            let log_hint = log_path
                .as_ref()
                .map(|p| format!("\n\nJournal technique : {}", p.display()))
                .unwrap_or_default();
            let msg = format!(
                "Impossible d'initialiser l'affichage graphique ({:?}).\n\nDétail : {err_str}{log_hint}",
                chosen_backend
            );
            platform::show_fatal_error_dialog("Lecteur IPTV d'Anthony — Erreur de démarrage", &msg);
        }
    }

    if is_smoke {
        if let Some(code) = *exit_code_slot.lock().unwrap() {
            if code != 0 {
                std::process::exit(code);
            }
        }
    }

    match run_outcome {
        Ok(res) => res,
        Err(msg) => Err(eframe::Error::AppCreation(Box::new(std::io::Error::other(
            msg,
        )))),
    }
}

struct ExitCodeWrapper {
    inner: IptvApp,
    exit_slot: Arc<Mutex<Option<i32>>>,
}

impl eframe::App for ExitCodeWrapper {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.inner.update(ctx, frame);
        if let Some(code) = self.inner.smoke_exit_code() {
            *self.exit_slot.lock().unwrap() = Some(code);
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.inner.on_exit(gl);
    }
}
