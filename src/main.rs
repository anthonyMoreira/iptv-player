#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use iptv_player::ui::{AppLaunchConfig, IptvApp};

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

fn parse_launch_config() -> AppLaunchConfig {
    let mut args = std::env::args().skip(1);
    let mut smoke_test = false;
    let mut screenshot_dir = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--smoke-test" => smoke_test = true,
            "--screenshot-dir" => {
                if let Some(val) = args.next() {
                    screenshot_dir = Some(PathBuf::from(val));
                }
            }
            _ => {}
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

    AppLaunchConfig {
        smoke_test_url,
        screenshot_dir,
    }
}

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let config = parse_launch_config();
    let is_smoke = config.smoke_test_url.is_some();
    let exit_code_slot: Arc<Mutex<Option<i32>>> = Arc::new(Mutex::new(None));
    let exit_code_for_app = exit_code_slot.clone();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Lecteur IPTV d'Anthony")
        .with_inner_size([1280.0, 740.0])
        .with_min_inner_size([960.0, 560.0]);
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let native_options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    let run_res = eframe::run_native(
        "Lecteur IPTV d'Anthony",
        native_options,
        Box::new(move |cc| {
            let app = IptvApp::new(cc, config);
            Ok(Box::new(ExitCodeWrapper {
                inner: app,
                exit_slot: exit_code_for_app,
            }))
        }),
    );

    if is_smoke {
        if let Some(code) = *exit_code_slot.lock().unwrap() {
            if code != 0 {
                std::process::exit(code);
            }
        }
    }

    run_res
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
