use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use eframe::glow;
use egui::{Align, Color32, Frame, Layout, RichText, ScrollArea, Stroke};
use tokio::runtime::Runtime;

use crate::player::MpvPlayer;
use crate::storage::{
    credentials, default_cache_dir, default_data_dir, AccountMeta, CatalogCounts, CatalogDb,
    CatalogEntry, CatalogKind, CategoryRow, ThumbnailCache,
};
use crate::ui::browser::{show_browser_sidebar, BrowserAction};
use crate::ui::diagnostics_wizard::{
    copy_text_to_clipboard, show_diagnostics_wizard, DiagnosticsWizardAction,
    DiagnosticsWizardState,
};
use crate::ui::fonts::configure_fonts_and_theme;
use crate::ui::login::{show_login_view, LoginAction, LoginFormState};
use crate::ui::player_panel::{show_player_panel, HudState, PlayerAction};
use crate::ui::series_panel::{show_series_panel, SeriesAction, SeriesViewState};
use crate::ui::smoke_test::{ChannelCheck, SmokeStage, SmokeTestDriver, VodSeekCheck};
use crate::updater::{
    self, ReleaseInfo, UpdateCheckOutcome, CURRENT_VERSION, REPO_NAME, REPO_OWNER,
};
use crate::xtream::{
    diagnostics as net_diag, AuthResponse, Category, DiagnosticFixAction, DiagnosticReport,
    DiagnosticUpdate, LiveStream, SeriesInfoResponse, SeriesItem, VodStream, XtreamClient,
    XtreamConnectionOptions, XtreamCredentials,
};

#[derive(Debug, Clone)]
pub struct AppLaunchConfig {
    pub smoke_test_url: Option<String>,
    pub screenshot_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavTab {
    Live,
    Vod,
    Series,
    Favorites,
}

impl NavTab {
    fn kind(self) -> Option<CatalogKind> {
        match self {
            NavTab::Live => Some(CatalogKind::Live),
            NavTab::Vod => Some(CatalogKind::Vod),
            NavTab::Series => Some(CatalogKind::Series),
            NavTab::Favorites => None,
        }
    }
}

enum BgEvent {
    AuthOk {
        creds: XtreamCredentials,
        remember: bool,
        auth: AuthResponse,
    },
    AuthErr(String),
    SyncProgress(String),
    SyncDone {
        live_cats: Vec<Category>,
        live_streams: Vec<LiveStream>,
        vod_cats: Vec<Category>,
        vod_streams: Vec<VodStream>,
        series_cats: Vec<Category>,
        series: Vec<SeriesItem>,
    },
    SyncErr(String),
    SeriesInfoOk {
        series_id: i64,
        info: SeriesInfoResponse,
    },
    SeriesInfoErr {
        series_id: i64,
        error: String,
    },
    UpdateCheckResult {
        manual: bool,
        outcome: Result<UpdateCheckOutcome, String>,
    },
    UpdateDownloadProgress {
        downloaded: u64,
        total: u64,
    },
    UpdateInstalled(String),
    UpdateErr(String),
    DiagnosticUpdate {
        run_id: u64,
        update: DiagnosticUpdate,
    },
}

#[derive(Debug, Clone)]
enum UpdateUiState {
    Idle,
    Checking,
    UpToDate { latest: Option<String> },
    Available(ReleaseInfo),
    Downloading {
        release: ReleaseInfo,
        downloaded: u64,
        total: u64,
    },
    ReadyToRestart { version: String },
    Error(String),
}

pub struct IptvApp {
    rt: Runtime,
    db: CatalogDb,
    thumbs: ThumbnailCache,
    player: Option<MpvPlayer>,
    mpv_init_error: Option<String>,

    creds: Option<XtreamCredentials>,
    account: Option<AccountMeta>,
    connection_options: XtreamConnectionOptions,
    counts: CatalogCounts,

    login: LoginFormState,
    diagnostics: DiagnosticsWizardState,
    active_tab: NavTab,
    categories: Vec<CategoryRow>,
    selected_category: Option<String>,
    category_filter: String,
    search_query: String,
    search_input_id: Option<egui::Id>,
    focus_search_requested: bool,
    entries: Vec<CatalogEntry>,
    currently_playing_item: Option<(CatalogKind, i64)>,

    series_view: Option<SeriesViewState>,
    hud: HudState,
    sidebar_visible: bool,
    is_fullscreen: bool,

    sync_status: Option<String>,
    toast_error: Option<String>,
    toast_error_copied_at: Option<Instant>,

    update_state: UpdateUiState,
    show_update_window: bool,

    bg_tx: mpsc::Sender<BgEvent>,
    bg_rx: mpsc::Receiver<BgEvent>,

    smoke: Option<SmokeTestDriver>,
    smoke_url: Option<String>,
    is_ephemeral_db: bool,
}

impl IptvApp {
    pub fn new(cc: &eframe::CreationContext<'_>, config: AppLaunchConfig) -> Self {
        configure_fonts_and_theme(&cc.egui_ctx);

        let rt = Runtime::new().expect("tokio runtime");
        let is_smoke = config.smoke_test_url.is_some();

        let (db, thumb_dir) = if is_smoke {
            let db = CatalogDb::open_in_memory().expect("in-memory smoke db");
            let dir = std::env::temp_dir().join("iptv-player-smoke-thumbs");
            (db, dir)
        } else {
            let data_dir = default_data_dir();
            let db = CatalogDb::open(&data_dir.join("catalog.db")).expect("open catalog.db");
            let dir = default_cache_dir().join("thumbs");
            (db, dir)
        };

        let thumbs = ThumbnailCache::new(thumb_dir, rt.handle().clone());

        let (player, mpv_init_error) = match &cc.gl {
            Some(gl) => match MpvPlayer::new_opengl(gl, cc.egui_ctx.clone()) {
                Ok(p) => {
                    tracing::info!("libmpv initialized in OpenGL GPU FBO mode");
                    (Some(p), None)
                }
                Err(gl_err) => {
                    tracing::warn!(
                        "libmpv OpenGL init failed ({gl_err}); attempting software video fallback"
                    );
                    match MpvPlayer::new_software_ui(cc.egui_ctx.clone()) {
                        Ok(p) => {
                            tracing::info!(
                                "libmpv initialized in software compatibility mode (after OpenGL fallback)"
                            );
                            (Some(p), None)
                        }
                        Err(sw_err) => (None, Some(format!("{gl_err} | fallback logiciel: {sw_err}"))),
                    }
                }
            },
            None => match MpvPlayer::new_software_ui(cc.egui_ctx.clone()) {
                Ok(p) => {
                    tracing::info!("libmpv initialized in software compatibility mode (wgpu/WARP UI)");
                    (Some(p), None)
                }
                Err(e) => (None, Some(e.to_string())),
            },
        };

        let (bg_tx, bg_rx) = mpsc::channel();

        let smoke = config
            .screenshot_dir
            .clone()
            .filter(|_| is_smoke)
            .map(SmokeTestDriver::new);

        let connection_options = db.load_connection_options().unwrap_or_default();

        let mut app = Self {
            rt,
            db,
            thumbs,
            player,
            mpv_init_error,
            creds: None,
            account: None,
            connection_options,
            counts: CatalogCounts::default(),
            login: LoginFormState::default(),
            diagnostics: DiagnosticsWizardState::default(),
            active_tab: NavTab::Live,
            categories: Vec::new(),
            selected_category: None,
            category_filter: String::new(),
            search_query: String::new(),
            search_input_id: None,
            focus_search_requested: false,
            entries: Vec::new(),
            currently_playing_item: None,
            series_view: None,
            hud: HudState::default(),
            sidebar_visible: true,
            is_fullscreen: false,
            sync_status: None,
            toast_error: None,
            toast_error_copied_at: None,
            update_state: UpdateUiState::Idle,
            show_update_window: false,
            bg_tx,
            bg_rx,
            smoke,
            smoke_url: config.smoke_test_url,
            is_ephemeral_db: is_smoke,
        };

        if !is_smoke {
            if let Some(mpv) = &mut app.player {
                mpv.apply_network_options(&app.connection_options);
            }
            app.try_restore_saved_account(&cc.egui_ctx);
            app.start_update_check(&cc.egui_ctx, false);
        }
        app
    }

    fn start_update_check(&mut self, ctx: &egui::Context, manual: bool) {
        if matches!(
            self.update_state,
            UpdateUiState::Checking | UpdateUiState::Downloading { .. }
        ) {
            return;
        }
        self.update_state = UpdateUiState::Checking;
        if manual {
            self.show_update_window = true;
        }

        let tx = self.bg_tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            let outcome = updater::check_for_updates()
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::UpdateCheckResult { manual, outcome });
            repaint.request_repaint();
        });
    }

    fn start_update_install(&mut self, ctx: &egui::Context, release: ReleaseInfo) {
        let total = release.asset_size;
        self.update_state = UpdateUiState::Downloading {
            release: release.clone(),
            downloaded: 0,
            total,
        };

        let tx = self.bg_tx.clone();
        let repaint = ctx.clone();
        let staging_dir = default_cache_dir().join("updates");

        self.rt.spawn(async move {
            let tx_prog = tx.clone();
            let repaint_prog = repaint.clone();
            let staged = updater::download_and_stage_update(
                &release,
                &staging_dir,
                move |downloaded, total| {
                    let _ = tx_prog.send(BgEvent::UpdateDownloadProgress { downloaded, total });
                    repaint_prog.request_repaint();
                },
            )
            .await;

            match staged {
                Ok(new_exe) => {
                    let replace_res =
                        tokio::task::spawn_blocking(move || updater::apply_staged_update(&new_exe))
                            .await;
                    match replace_res {
                        Ok(Ok(())) => {
                            let _ = tx.send(BgEvent::UpdateInstalled(release.tag_name));
                        }
                        Ok(Err(e)) => {
                            let _ = tx.send(BgEvent::UpdateErr(e.to_string()));
                        }
                        Err(e) => {
                            let _ = tx.send(BgEvent::UpdateErr(e.to_string()));
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::UpdateErr(e.to_string()));
                }
            }
            repaint.request_repaint();
        });
    }

    fn show_update_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_update_window {
            return;
        }

        let mut open = self.show_update_window;
        let mut trigger_check = false;
        let mut trigger_install: Option<ReleaseInfo> = None;
        let mut trigger_restart = false;

        egui::Window::new("Mises à jour")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .fixed_size(egui::vec2(460.0, 260.0))
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!("Lecteur IPTV d'Anthony v{CURRENT_VERSION}"))
                        .size(16.0)
                        .strong()
                        .color(Color32::WHITE),
                );
                ui.label(
                    RichText::new(format!("Dépôt GitHub : {REPO_OWNER}/{REPO_NAME}"))
                        .size(12.0)
                        .color(Color32::from_rgb(148, 163, 184)),
                );
                ui.separator();
                ui.add_space(6.0);

                match &self.update_state {
                    UpdateUiState::Idle => {
                        ui.label("Cliquez ci-dessous pour vérifier les nouvelles versions sur GitHub.");
                        ui.add_space(12.0);
                        if ui.button("Vérifier maintenant").clicked() {
                            trigger_check = true;
                        }
                    }
                    UpdateUiState::Checking => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Recherche de mises à jour sur GitHub Releases...");
                        });
                    }
                    UpdateUiState::UpToDate { latest } => {
                        let msg = match latest {
                            Some(tag) => format!(
                                "Vous utilisez déjà la dernière version (v{CURRENT_VERSION}, dernière release : {tag})."
                            ),
                            None => format!(
                                "Vous utilisez la version v{CURRENT_VERSION} (aucune release publiée pour le moment)."
                            ),
                        };
                        ui.label(RichText::new(msg).color(Color32::from_rgb(134, 239, 172)));
                        ui.add_space(12.0);
                        if ui.button("Vérifier à nouveau").clicked() {
                            trigger_check = true;
                        }
                    }
                    UpdateUiState::Available(release) => {
                        ui.label(
                            RichText::new(format!(
                                "Nouvelle version disponible : {}",
                                release.tag_name
                            ))
                            .size(14.5)
                            .strong()
                            .color(Color32::from_rgb(96, 165, 250)),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Fichier : {} ({:.1} Mo)",
                                release.asset_name,
                                (release.asset_size as f64) / (1024.0 * 1024.0)
                            ))
                            .size(12.0)
                            .color(Color32::from_rgb(148, 163, 184)),
                        );
                        if !release.notes.trim().is_empty() {
                            ui.add_space(6.0);
                            egui::ScrollArea::vertical()
                                .max_height(110.0)
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(release.notes.trim())
                                            .size(12.0)
                                            .color(Color32::from_rgb(203, 213, 225)),
                                    );
                                });
                        }
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            let install_btn = egui::Button::new(
                                RichText::new("Télécharger et installer")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(Color32::from_rgb(37, 99, 235));
                            if ui.add(install_btn).clicked() {
                                trigger_install = Some(release.clone());
                            }
                            if !release.html_url.is_empty() {
                                ui.hyperlink_to("Voir sur GitHub", &release.html_url);
                            }
                        });
                    }
                    UpdateUiState::Downloading {
                        release,
                        downloaded,
                        total,
                    } => {
                        ui.label(format!(
                            "Téléchargement de {} ({})...",
                            release.tag_name, release.asset_name
                        ));
                        ui.add_space(6.0);
                        let frac = if *total > 0 {
                            (*downloaded as f32 / *total as f32).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let text = if *total > 0 {
                            format!(
                                "{:.0} % ({:.1} Mo / {:.1} Mo)",
                                frac * 100.0,
                                *downloaded as f64 / (1024.0 * 1024.0),
                                *total as f64 / (1024.0 * 1024.0)
                            )
                        } else {
                            format!("{:.1} Mo téléchargés...", *downloaded as f64 / (1024.0 * 1024.0))
                        };
                        ui.add(egui::ProgressBar::new(frac).text(text).animate(true));
                    }
                    UpdateUiState::ReadyToRestart { version } => {
                        ui.label(
                            RichText::new(format!(
                                "Mise à jour {version} installée avec succès !"
                            ))
                            .strong()
                            .color(Color32::from_rgb(134, 239, 172)),
                        );
                        ui.label("Redémarrez l'application pour utiliser la nouvelle version.");
                        ui.add_space(12.0);
                        let btn = egui::Button::new(
                            RichText::new("Redémarrer maintenant")
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(Color32::from_rgb(22, 163, 74));
                        if ui.add(btn).clicked() {
                            trigger_restart = true;
                        }
                    }
                    UpdateUiState::Error(err) => {
                        ui.label(RichText::new(err).color(Color32::from_rgb(248, 113, 113)));
                        ui.add_space(10.0);
                        if ui.button("Réessayer").clicked() {
                            trigger_check = true;
                        }
                    }
                }
            });

        self.show_update_window = open;

        if trigger_check {
            self.start_update_check(ctx, true);
        } else if let Some(rel) = trigger_install {
            self.start_update_install(ctx, rel);
        } else if trigger_restart {
            if let Some(mpv) = &mut self.player {
                mpv.stop();
            }
            match updater::spawn_restarted_app() {
                Ok(()) => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(e) => {
                    self.update_state = UpdateUiState::Error(format!(
                        "Impossible de relancer automatiquement : {e}"
                    ));
                }
            }
        }
    }

    fn try_restore_saved_account(&mut self, ctx: &egui::Context) {
        if let Ok(Some(meta)) = self.db.load_account_meta() {
            if let Ok(Some(password)) = credentials::load_password(&meta.account_key()) {
                let creds = XtreamCredentials {
                    base_url: meta.base_url.clone(),
                    username: meta.username.clone(),
                    password,
                };
                self.creds = Some(creds);
                self.account = Some(meta);
                self.reload_browser_data();
                if self.counts.live == 0 && self.counts.vod == 0 {
                    self.start_catalog_sync(ctx);
                }
            }
        }
    }

    fn start_login(&mut self, ctx: &egui::Context, creds: XtreamCredentials, remember: bool) {
        self.login.busy = true;
        self.login.error = None;
        self.login.last_attempted_creds = Some(creds.clone());
        let options = self.connection_options.clone();
        let tx = self.bg_tx.clone();
        let repaint = ctx.clone();

        self.rt.spawn(async move {
            match XtreamClient::with_options(creds.clone(), options) {
                Ok(client) => match client.authenticate().await {
                    Ok(auth) => {
                        let _ = tx.send(BgEvent::AuthOk {
                            creds,
                            remember,
                            auth,
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::AuthErr(e.to_string()));
                    }
                },
                Err(e) => {
                    let _ = tx.send(BgEvent::AuthErr(e.to_string()));
                }
            }
            repaint.request_repaint();
        });
    }

    fn start_diagnostics(
        &mut self,
        ctx: &egui::Context,
        creds: XtreamCredentials,
        remember: bool,
        from_login: bool,
        original_error: Option<String>,
    ) {
        self.diagnostics.run_id = self.diagnostics.run_id.wrapping_add(1);
        let run_id = self.diagnostics.run_id;
        let options = self.connection_options.clone();

        self.diagnostics.open = true;
        self.diagnostics.creds = Some(creds.clone());
        self.diagnostics.remember = remember;
        self.diagnostics.from_login = from_login;
        self.diagnostics.copied_at = None;
        self.diagnostics.report = Some(DiagnosticReport::new_initial(
            &creds,
            options.clone(),
            original_error,
            CURRENT_VERSION,
        ));

        let tx = self.bg_tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            net_diag::run_diagnostics(creds, options, move |update| {
                let _ = tx.send(BgEvent::DiagnosticUpdate { run_id, update });
                repaint.request_repaint();
            })
            .await;
        });
    }

    fn show_diagnostics_dialog(&mut self, ctx: &egui::Context) {
        let action = show_diagnostics_wizard(ctx, &mut self.diagnostics, &self.connection_options);
        match action {
            DiagnosticsWizardAction::None => {}
            DiagnosticsWizardAction::Rerun => {
                if let Some(creds) = self.diagnostics.creds.clone() {
                    let remember = self.diagnostics.remember;
                    let from_login = self.diagnostics.from_login;
                    let orig_err = self
                        .diagnostics
                        .report
                        .as_ref()
                        .and_then(|r| r.original_error.clone());
                    self.start_diagnostics(ctx, creds, remember, from_login, orig_err);
                }
            }
            DiagnosticsWizardAction::ResetConnectionOptions => {
                self.connection_options = XtreamConnectionOptions::default();
                let _ = self.db.save_connection_options(&self.connection_options);
                if let Some(mpv) = &mut self.player {
                    mpv.apply_network_options(&self.connection_options);
                }
            }
            DiagnosticsWizardAction::ApplyFix {
                mut creds,
                action,
                remember,
                from_login,
            } => {
                match action {
                    DiagnosticFixAction::ApplyOptions(new_opts) => {
                        self.connection_options = new_opts;
                    }
                    DiagnosticFixAction::ChangeBaseUrl {
                        new_base_url,
                        options,
                    } => {
                        self.connection_options = options;
                        creds.base_url = new_base_url.clone();
                        self.login.apply_base_url(&new_base_url);
                    }
                }
                let _ = self.db.save_connection_options(&self.connection_options);
                if let Some(mpv) = &mut self.player {
                    mpv.apply_network_options(&self.connection_options);
                }
                self.diagnostics.open = false;

                if from_login || self.creds.is_none() {
                    self.start_login(ctx, creds, remember);
                } else {
                    if let Some(acc) = &mut self.account {
                        if acc.base_url != creds.base_url {
                            let old_key = acc.account_key();
                            acc.base_url = creds.base_url.clone();
                            if !self.is_ephemeral_db {
                                let _ = credentials::delete_password(&old_key);
                                let _ =
                                    credentials::save_password(&acc.account_key(), &creds.password);
                            }
                            let _ = self.db.save_account_meta(acc);
                        }
                    }
                    self.creds = Some(creds);
                    self.toast_error = None;
                    self.start_catalog_sync(ctx);
                }
            }
        }
    }

    fn start_catalog_sync(&mut self, ctx: &egui::Context) {
        let Some(creds) = self.creds.clone() else {
            return;
        };
        if self.sync_status.is_some() {
            return;
        }
        self.sync_status = Some("Synchronisation du catalogue...".to_string());
        self.toast_error = None;

        let options = self.connection_options.clone();
        let tx = self.bg_tx.clone();
        let repaint = ctx.clone();

        self.rt.spawn(async move {
            let client = match XtreamClient::with_options(creds, options) {
                Ok(c) => c,
                Err(e) => {
                    let _ = tx.send(BgEvent::SyncErr(e.to_string()));
                    repaint.request_repaint();
                    return;
                }
            };

            let _ = tx.send(BgEvent::SyncProgress("Récupération des chaînes TV...".into()));
            repaint.request_repaint();

            let live_res = tokio::try_join!(
                client.get_live_categories(),
                client.get_live_streams()
            );
            let (live_cats, live_streams) = match live_res {
                Ok(pair) => pair,
                Err(e) => {
                    let _ = tx.send(BgEvent::SyncErr(format!("Échec synchro TV en direct : {e}")));
                    repaint.request_repaint();
                    return;
                }
            };

            let _ = tx.send(BgEvent::SyncProgress(format!(
                "{} chaînes récupérées. Récupération des films et séries...",
                live_streams.len()
            )));
            repaint.request_repaint();

            let rest_res = tokio::try_join!(
                client.get_vod_categories(),
                client.get_vod_streams(),
                client.get_series_categories(),
                client.get_series()
            );
            match rest_res {
                Ok((vod_cats, vod_streams, series_cats, series)) => {
                    let _ = tx.send(BgEvent::SyncDone {
                        live_cats,
                        live_streams,
                        vod_cats,
                        vod_streams,
                        series_cats,
                        series,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::SyncErr(format!("Échec synchro films/séries : {e}")));
                }
            }
            repaint.request_repaint();
        });
    }

    fn fetch_series_info(&mut self, ctx: &egui::Context, entry: CatalogEntry) {
        let Some(creds) = self.creds.clone() else {
            return;
        };
        let series_id = entry.item_id;
        self.series_view = Some(SeriesViewState {
            entry,
            loading: true,
            error: None,
            info: None,
            selected_season: None,
        });

        let options = self.connection_options.clone();
        let tx = self.bg_tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            match XtreamClient::with_options(creds, options) {
                Ok(client) => match client.get_series_info(series_id).await {
                    Ok(info) => {
                        let _ = tx.send(BgEvent::SeriesInfoOk { series_id, info });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::SeriesInfoErr {
                            series_id,
                            error: e.to_string(),
                        });
                    }
                },
                Err(e) => {
                    let _ = tx.send(BgEvent::SeriesInfoErr {
                        series_id,
                        error: e.to_string(),
                    });
                }
            }
            repaint.request_repaint();
        });
    }

    fn reload_browser_data(&mut self) {
        if let Ok(c) = self.db.counts() {
            self.counts = c;
        }
        if let Some(kind) = self.active_tab.kind() {
            self.categories = self.db.categories(kind).unwrap_or_default();
        } else {
            self.categories.clear();
        }
        self.reload_entries();
    }

    fn reload_entries(&mut self) {
        let fav_only = self.active_tab == NavTab::Favorites;
        self.entries = self
            .db
            .query_entries(
                self.active_tab.kind(),
                self.selected_category.as_deref(),
                &self.search_query,
                fav_only,
                50_000,
            )
            .unwrap_or_default();
    }

    fn play_entry(&mut self, ctx: &egui::Context, entry: &CatalogEntry) {
        let Some(creds) = &self.creds else {
            return;
        };
        match entry.kind {
            CatalogKind::Live => {
                let fmt = self
                    .account
                    .as_ref()
                    .map(|a| a.output_format.as_str())
                    .unwrap_or("ts");
                let url = creds.live_stream_url(entry.item_id, fmt);
                if let Some(mpv) = &mut self.player {
                    match mpv.play(&url, &entry.name, true) {
                        Ok(()) => {
                            self.currently_playing_item = Some((CatalogKind::Live, entry.item_id));
                            self.toast_error = None;
                        }
                        Err(e) => self.toast_error = Some(e.to_string()),
                    }
                }
            }
            CatalogKind::Vod => {
                let url = creds.vod_stream_url(entry.item_id, &entry.container_ext);
                if let Some(mpv) = &mut self.player {
                    match mpv.play(&url, &entry.name, false) {
                        Ok(()) => {
                            self.currently_playing_item = Some((CatalogKind::Vod, entry.item_id));
                            self.toast_error = None;
                        }
                        Err(e) => self.toast_error = Some(e.to_string()),
                    }
                }
            }
            CatalogKind::Series => {
                self.fetch_series_info(ctx, entry.clone());
            }
        }
    }

    fn zap_live_channel(&mut self, ctx: &egui::Context, delta: isize) {
        let Some((CatalogKind::Live, cur_id)) = self.currently_playing_item else {
            return;
        };
        if let Some(pos) = self
            .entries
            .iter()
            .position(|e| e.kind == CatalogKind::Live && e.item_id == cur_id)
        {
            let len = self.entries.len() as isize;
            if len == 0 {
                return;
            }
            let next_idx = ((pos as isize + delta).rem_euclid(len)) as usize;
            let next_entry = self.entries[next_idx].clone();
            self.play_entry(ctx, &next_entry);
        }
    }

    fn set_fullscreen(&mut self, ctx: &egui::Context, full: bool) {
        self.is_fullscreen = full;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(full));
    }

    fn poll_bg_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.bg_rx.try_recv() {
            match ev {
                BgEvent::AuthOk {
                    creds,
                    remember,
                    auth,
                } => {
                    self.login.busy = false;
                    let meta = AccountMeta {
                        base_url: creds.base_url.clone(),
                        username: creds.username.clone(),
                        output_format: auth.user_info.preferred_live_format(),
                        status: auth.user_info.status.clone(),
                        exp_date: auth.user_info.exp_date,
                        max_connections: auth.user_info.max_connections,
                        last_synced_at: None,
                    };
                    if remember && !self.is_ephemeral_db {
                        let _ = credentials::save_password(&meta.account_key(), &creds.password);
                    }
                    let _ = self.db.save_account_meta(&meta);
                    self.creds = Some(creds);
                    self.account = Some(meta);
                    if let Some(s) = &mut self.smoke {
                        s.report.auth_ok = true;
                    }
                    self.start_catalog_sync(ctx);
                }
                BgEvent::AuthErr(msg) => {
                    self.login.busy = false;
                    self.login.error = Some(msg.clone());
                    if let Some(s) = &mut self.smoke {
                        s.report.errors.push(format!("Auth failed: {msg}"));
                    }
                }
                BgEvent::SyncProgress(msg) => {
                    self.sync_status = Some(msg);
                }
                BgEvent::SyncDone {
                    live_cats,
                    live_streams,
                    vod_cats,
                    vod_streams,
                    series_cats,
                    series,
                } => {
                    let now = Utc::now().timestamp();
                    if let Err(e) = self.db.replace_full_catalog(
                        &live_cats,
                        &live_streams,
                        &vod_cats,
                        &vod_streams,
                        &series_cats,
                        &series,
                        now,
                    ) {
                        self.toast_error = Some(format!("SQLite cache failed: {e}"));
                    } else if let Some(acc) = &mut self.account {
                        acc.last_synced_at = Some(now);
                    }
                    self.sync_status = None;
                    self.reload_browser_data();
                }
                BgEvent::SyncErr(msg) => {
                    self.sync_status = None;
                    self.toast_error = Some(msg.clone());
                    if let Some(s) = &mut self.smoke {
                        s.report.errors.push(msg);
                    }
                }
                BgEvent::SeriesInfoOk { series_id, info } => {
                    if let Some(sv) = &mut self.series_view {
                        if sv.entry.item_id == series_id {
                            sv.loading = false;
                            sv.info = Some(info);
                        }
                    }
                }
                BgEvent::SeriesInfoErr { series_id, error } => {
                    if let Some(sv) = &mut self.series_view {
                        if sv.entry.item_id == series_id {
                            sv.loading = false;
                            sv.error = Some(error);
                        }
                    }
                }
                BgEvent::UpdateCheckResult { manual, outcome } => match outcome {
                    Ok(UpdateCheckOutcome::UpdateAvailable(rel)) => {
                        self.update_state = UpdateUiState::Available(rel);
                        self.show_update_window = true;
                    }
                    Ok(UpdateCheckOutcome::UpToDate { latest, .. }) => {
                        self.update_state = UpdateUiState::UpToDate { latest };
                        if manual {
                            self.show_update_window = true;
                        }
                    }
                    Err(e) => {
                        if manual {
                            self.update_state = UpdateUiState::Error(e);
                            self.show_update_window = true;
                        } else {
                            // Keep silent startup checks non-intrusive when offline
                            tracing::warn!("Startup update check failed: {e}");
                            self.update_state = UpdateUiState::Idle;
                        }
                    }
                },
                BgEvent::UpdateDownloadProgress { downloaded, total } => {
                    if let UpdateUiState::Downloading {
                        downloaded: d,
                        total: t,
                        ..
                    } = &mut self.update_state
                    {
                        *d = downloaded;
                        if total > 0 {
                            *t = total;
                        }
                    }
                }
                BgEvent::UpdateInstalled(version) => {
                    self.update_state = UpdateUiState::ReadyToRestart { version };
                    self.show_update_window = true;
                }
                BgEvent::UpdateErr(e) => {
                    self.update_state = UpdateUiState::Error(e);
                    self.show_update_window = true;
                }
                BgEvent::DiagnosticUpdate { run_id, update } => {
                    if run_id == self.diagnostics.run_id {
                        if let Some(report) = &mut self.diagnostics.report {
                            report.apply_update(update);
                        }
                    }
                }
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.creds.is_none() {
            return;
        }

        // Ctrl+F focuses the global catalog search bar even when another widget has focus
        if !self.is_fullscreen && !self.diagnostics.open && !self.show_update_window {
            let ctrl_f = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F));
            if ctrl_f {
                self.sidebar_visible = true;
                self.focus_search_requested = true;
                return;
            }
        }

        if ctx.wants_keyboard_input() {
            return;
        }
        let mut toggle_pause = false;
        let mut toggle_full = false;
        let mut exit_full = false;
        let mut toggle_mute = false;
        let mut seek_delta = 0.0;
        let mut zap_delta = 0isize;

        ctx.input(|i| {
            let no_mods = !i.modifiers.ctrl && !i.modifiers.command && !i.modifiers.alt;
            if no_mods && i.key_pressed(egui::Key::Space) {
                toggle_pause = true;
            }
            if no_mods && i.key_pressed(egui::Key::F) {
                toggle_full = true;
            }
            if i.key_pressed(egui::Key::Escape) && self.is_fullscreen {
                exit_full = true;
            }
            if no_mods && i.key_pressed(egui::Key::M) {
                toggle_mute = true;
            }
            if no_mods && i.key_pressed(egui::Key::ArrowRight) {
                seek_delta = 10.0;
            }
            if no_mods && i.key_pressed(egui::Key::ArrowLeft) {
                seek_delta = -10.0;
            }
            if no_mods && i.key_pressed(egui::Key::PageUp) {
                zap_delta = -1;
            }
            if no_mods && i.key_pressed(egui::Key::PageDown) {
                zap_delta = 1;
            }
        });

        if toggle_pause {
            if let Some(mpv) = &mut self.player {
                mpv.toggle_pause();
            }
        }
        if toggle_full {
            self.set_fullscreen(ctx, !self.is_fullscreen);
        } else if exit_full {
            self.set_fullscreen(ctx, false);
        }
        if toggle_mute {
            if let Some(mpv) = &mut self.player {
                mpv.toggle_mute();
            }
        }
        if seek_delta != 0.0 {
            if let Some(mpv) = &mut self.player {
                mpv.seek_relative(seek_delta);
            }
        }
        if zap_delta != 0 {
            self.zap_live_channel(ctx, zap_delta);
        }
    }

    fn advance_smoke_test(&mut self, ctx: &egui::Context, gl: Option<&glow::Context>) {
        if self.smoke.is_none() {
            return;
        }
        // Keep the smoke test ticking even while waiting on network/video frames
        ctx.request_repaint_after(Duration::from_millis(50));

        // Handle any incoming screenshot event first
        let mut captured_img = None;
        ctx.input(|i| {
            for ev in &i.events {
                if let egui::Event::Screenshot { image, .. } = ev {
                    captured_img = Some(image.clone());
                }
            }
        });
        if let Some(img) = captured_img {
            if let Some(smoke) = &mut self.smoke {
                if let Some(name) = smoke.pending_screenshot_name.take() {
                    smoke.save_screenshot_image(&name, &img);
                }
            }
        }

        let stage = self.smoke.as_ref().unwrap().stage.clone();
        let elapsed = self.smoke.as_ref().unwrap().stage_elapsed();
        let has_pending_shot = self
            .smoke
            .as_ref()
            .unwrap()
            .pending_screenshot_name
            .is_some();

        match stage {
            SmokeStage::StartLogin => {
                if let Some(url) = self.smoke_url.clone() {
                    match XtreamCredentials::from_xtream_url(&url) {
                        Ok(creds) => {
                            self.start_login(ctx, creds, false);
                            self.smoke.as_mut().unwrap().transition(SmokeStage::WaitSync);
                        }
                        Err(e) => {
                            let s = self.smoke.as_mut().unwrap();
                            s.report.errors.push(format!("Invalid IPTV_TEST_URL: {e}"));
                            s.transition(SmokeStage::Done);
                        }
                    }
                }
            }
            SmokeStage::WaitSync => {
                if self.account.is_some() && self.sync_status.is_none() && self.counts.live > 0 {
                    let counts = self.counts;
                    // Prefer well-known live channels in category 11 (Beinsport) or top channels
                    let mut live_list = self
                        .db
                        .query_entries(Some(CatalogKind::Live), Some("11"), "", false, 10)
                        .unwrap_or_default();
                    if live_list.len() < 3 {
                        live_list = self
                            .db
                            .query_entries(Some(CatalogKind::Live), None, "", false, 10)
                            .unwrap_or_default();
                    }
                    let cands: Vec<(i64, String)> = live_list
                        .into_iter()
                        .take(5)
                        .map(|e| (e.item_id, e.name))
                        .collect();

                    self.active_tab = NavTab::Live;
                    self.selected_category = Some("11".to_string());
                    self.reload_browser_data();

                    let s = self.smoke.as_mut().unwrap();
                    s.report.live_count = counts.live;
                    s.report.vod_count = counts.vod;
                    s.report.series_count = counts.series;
                    s.live_candidates = cands;
                    s.transition(SmokeStage::PlayLive1);
                } else if elapsed > Duration::from_secs(45) {
                    let s = self.smoke.as_mut().unwrap();
                    s.report.errors.push("Catalog sync timed out".into());
                    s.transition(SmokeStage::Done);
                }
            }
            SmokeStage::PlayLive1 => {
                if let Some((id, name)) = self.smoke.as_ref().unwrap().live_candidates.first().cloned()
                {
                    let entry = CatalogEntry {
                        kind: CatalogKind::Live,
                        item_id: id,
                        name: name.clone(),
                        category_id: "11".into(),
                        icon_url: None,
                        container_ext: String::new(),
                        rating: None,
                        plot: None,
                        release_date: None,
                        is_favorite: false,
                    };
                    if let Some(mpv) = &mut self.player {
                        mpv.set_volume(0.0);
                    }
                    self.play_entry(ctx, &entry);
                    let s = self.smoke.as_mut().unwrap();
                    s.temp_live_id = id;
                    s.temp_live_name = name;
                    s.temp_time_start = -1.0;
                    s.transition(SmokeStage::WaitLive1Advance);
                } else {
                    let s = self.smoke.as_mut().unwrap();
                    s.report.errors.push("No live channels found".into());
                    s.transition(SmokeStage::Done);
                }
            }
            SmokeStage::WaitLive1Advance => {
                let snap = self.player.as_ref().map(|p| p.snapshot.clone());
                if let Some(snap) = snap {
                    if snap.file_loaded && snap.video_w > 0 && snap.frames_rendered >= 15 {
                        let s = self.smoke.as_mut().unwrap();
                        if s.temp_time_start < 0.0 {
                            s.temp_time_start = snap.time_pos;
                        }
                        if snap.frames_rendered >= 35
                            && (snap.time_pos - s.temp_time_start >= 0.8 || elapsed > Duration::from_secs(6))
                        {
                            let dump = s.fbo_dump_path("fbo_live1.png");
                            let stats = self
                                .player
                                .as_ref()
                                .and_then(|p| p.inspect_video_pixels(gl, Some(&dump)));
                            let non_black = stats
                                .as_ref()
                                .map(|st| st.mean_luma > 5.0 && st.std_dev_luma > 4.0)
                                .unwrap_or(false);
                            let passed = snap.video_w > 0
                                && snap.video_h > 0
                                && !snap.video_codec.is_empty()
                                && snap.audio_samplerate > 0
                                && non_black;
                            s.report.live_channels.push(ChannelCheck {
                                name: s.temp_live_name.clone(),
                                stream_id: s.temp_live_id,
                                video_w: snap.video_w,
                                video_h: snap.video_h,
                                video_codec: snap.video_codec,
                                audio_codec: snap.audio_codec,
                                audio_samplerate: snap.audio_samplerate,
                                frames_rendered: snap.frames_rendered,
                                time_pos_start: s.temp_time_start,
                                time_pos_end: snap.time_pos,
                                fbo_stats: stats,
                                passed,
                            });
                            s.report.thumbnails_loaded = self.thumbs.ready_count();
                            s.pending_screenshot_name = Some("01_docked_live.png".into());
                            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                                Default::default(),
                            ));
                            s.transition(SmokeStage::CaptureDockedLive);
                        }
                    } else if elapsed > Duration::from_secs(20) {
                        let s = self.smoke.as_mut().unwrap();
                        s.report.errors.push(format!(
                            "Live channel 1 failed to render within 20s (err: {:?})",
                            snap.last_error
                        ));
                        s.transition(SmokeStage::PlayLive2);
                    }
                }
            }
            SmokeStage::CaptureDockedLive => {
                if !has_pending_shot || elapsed > Duration::from_secs(3) {
                    self.set_fullscreen(ctx, true);
                    self.smoke.as_mut().unwrap().transition(SmokeStage::EnterFullscreen);
                }
            }
            SmokeStage::EnterFullscreen => {
                if elapsed >= Duration::from_millis(900) {
                    let s = self.smoke.as_mut().unwrap();
                    s.pending_screenshot_name = Some("02_fullscreen_live.png".into());
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
                    s.transition(SmokeStage::CaptureFullscreenLive);
                }
            }
            SmokeStage::CaptureFullscreenLive => {
                if !has_pending_shot || elapsed > Duration::from_secs(3) {
                    self.set_fullscreen(ctx, false);
                    let s = self.smoke.as_mut().unwrap();
                    s.report.fullscreen_captured = true;
                    s.transition(SmokeStage::PlayLive2);
                }
            }
            SmokeStage::PlayLive2 => {
                if let Some((id, name)) = self.smoke.as_ref().unwrap().live_candidates.get(1).cloned()
                {
                    let entry = CatalogEntry {
                        kind: CatalogKind::Live,
                        item_id: id,
                        name: name.clone(),
                        category_id: "11".into(),
                        icon_url: None,
                        container_ext: String::new(),
                        rating: None,
                        plot: None,
                        release_date: None,
                        is_favorite: false,
                    };
                    self.play_entry(ctx, &entry);
                    let s = self.smoke.as_mut().unwrap();
                    s.temp_live_id = id;
                    s.temp_live_name = name;
                    s.transition(SmokeStage::WaitLive2);
                } else {
                    self.smoke.as_mut().unwrap().transition(SmokeStage::PlayVod);
                }
            }
            SmokeStage::WaitLive2 => {
                if let Some(snap) = self.player.as_ref().map(|p| p.snapshot.clone()) {
                    if snap.file_loaded && snap.video_w > 0 && snap.frames_rendered >= 18 {
                        let s = self.smoke.as_mut().unwrap();
                        let stats = gl.and_then(|g| self.player.as_ref()?.inspect_fbo_pixels(g, None));
                        let non_black = stats
                            .as_ref()
                            .map(|st| st.mean_luma > 5.0 && st.std_dev_luma > 4.0)
                            .unwrap_or(false);
                        s.report.live_channels.push(ChannelCheck {
                            name: s.temp_live_name.clone(),
                            stream_id: s.temp_live_id,
                            video_w: snap.video_w,
                            video_h: snap.video_h,
                            video_codec: snap.video_codec,
                            audio_codec: snap.audio_codec,
                            audio_samplerate: snap.audio_samplerate,
                            frames_rendered: snap.frames_rendered,
                            time_pos_start: 0.0,
                            time_pos_end: snap.time_pos,
                            fbo_stats: stats,
                            passed: snap.video_w > 0 && non_black,
                        });
                        s.transition(SmokeStage::PlayLive3);
                    } else if elapsed > Duration::from_secs(18) {
                        let s = self.smoke.as_mut().unwrap();
                        s.report.errors.push(format!("Live channel 2 timed out: {:?}", snap.last_error));
                        s.transition(SmokeStage::PlayLive3);
                    }
                }
            }
            SmokeStage::PlayLive3 => {
                if let Some((id, name)) = self.smoke.as_ref().unwrap().live_candidates.get(2).cloned()
                {
                    let entry = CatalogEntry {
                        kind: CatalogKind::Live,
                        item_id: id,
                        name: name.clone(),
                        category_id: "11".into(),
                        icon_url: None,
                        container_ext: String::new(),
                        rating: None,
                        plot: None,
                        release_date: None,
                        is_favorite: false,
                    };
                    self.play_entry(ctx, &entry);
                    let s = self.smoke.as_mut().unwrap();
                    s.temp_live_id = id;
                    s.temp_live_name = name;
                    s.transition(SmokeStage::WaitLive3);
                } else {
                    self.smoke.as_mut().unwrap().transition(SmokeStage::PlayVod);
                }
            }
            SmokeStage::WaitLive3 => {
                if let Some(snap) = self.player.as_ref().map(|p| p.snapshot.clone()) {
                    if snap.file_loaded && snap.video_w > 0 && snap.frames_rendered >= 18 {
                        let s = self.smoke.as_mut().unwrap();
                        let stats = gl.and_then(|g| self.player.as_ref()?.inspect_fbo_pixels(g, None));
                        let non_black = stats
                            .as_ref()
                            .map(|st| st.mean_luma > 5.0 && st.std_dev_luma > 4.0)
                            .unwrap_or(false);
                        s.report.live_channels.push(ChannelCheck {
                            name: s.temp_live_name.clone(),
                            stream_id: s.temp_live_id,
                            video_w: snap.video_w,
                            video_h: snap.video_h,
                            video_codec: snap.video_codec,
                            audio_codec: snap.audio_codec,
                            audio_samplerate: snap.audio_samplerate,
                            frames_rendered: snap.frames_rendered,
                            time_pos_start: 0.0,
                            time_pos_end: snap.time_pos,
                            fbo_stats: stats,
                            passed: snap.video_w > 0 && non_black,
                        });
                        s.transition(SmokeStage::PlayVod);
                    } else if elapsed > Duration::from_secs(18) {
                        let s = self.smoke.as_mut().unwrap();
                        s.report.errors.push(format!("Live channel 3 timed out: {:?}", snap.last_error));
                        s.transition(SmokeStage::PlayVod);
                    }
                }
            }
            SmokeStage::PlayVod => {
                self.active_tab = NavTab::Vod;
                self.selected_category = Some("131".to_string());
                self.reload_browser_data();
                if let Some(vod) = self.entries.first().cloned() {
                    self.play_entry(ctx, &vod);
                    let s = self.smoke.as_mut().unwrap();
                    s.temp_vod_id = vod.item_id;
                    s.temp_vod_name = vod.name;
                    s.transition(SmokeStage::WaitVodInitial);
                } else {
                    self.smoke
                        .as_mut()
                        .unwrap()
                        .transition(SmokeStage::OpenArabicSeries);
                }
            }
            SmokeStage::WaitVodInitial => {
                if let Some(snap) = self.player.as_ref().map(|p| p.snapshot.clone()) {
                    if snap.file_loaded && snap.video_w > 0 && snap.frames_rendered >= 15 {
                        let before_stats = self
                            .player
                            .as_ref()
                            .and_then(|p| p.inspect_video_pixels(gl, None));
                        let s = self.smoke.as_mut().unwrap();
                        s.temp_time_start = snap.time_pos;
                        s.temp_hash_before = before_stats.map(|b| b.hash).unwrap_or(0);
                        // Seek forward to 300s (past any black studio intro logos!)
                        let target = if snap.duration > 400.0 {
                            300.0
                        } else {
                            (snap.duration * 0.25).max(30.0)
                        };
                        if let Some(mpv) = &mut self.player {
                            mpv.seek_absolute(target);
                        }
                        s.transition(SmokeStage::WaitVodSeeked);
                    } else if elapsed > Duration::from_secs(20) {
                        let s = self.smoke.as_mut().unwrap();
                        s.report.errors.push("VOD initial load timed out".into());
                        s.transition(SmokeStage::OpenArabicSeries);
                    }
                }
            }
            SmokeStage::WaitVodSeeked => {
                if let Some(snap) = self.player.as_ref().map(|p| p.snapshot.clone()) {
                    if snap.time_pos >= 25.0 && elapsed >= Duration::from_millis(2200) {
                        let s = self.smoke.as_mut().unwrap();
                        let dump = s.fbo_dump_path("fbo_vod_seeked.png");
                        let after = self
                            .player
                            .as_ref()
                            .and_then(|p| p.inspect_video_pixels(gl, Some(&dump)));
                        let after_hash = after.as_ref().map(|a| a.hash).unwrap_or(0);
                        let non_black = after
                            .as_ref()
                            .map(|a| a.mean_luma > 3.0 && a.std_dev_luma > 3.0)
                            .unwrap_or(false);
                        let passed = snap.duration > 0.0
                            && snap.time_pos > s.temp_time_start + 15.0
                            && after_hash != s.temp_hash_before
                            && non_black;
                        s.report.vod_seek = Some(VodSeekCheck {
                            name: s.temp_vod_name.clone(),
                            stream_id: s.temp_vod_id,
                            duration: snap.duration,
                            time_before_seek: s.temp_time_start,
                            time_after_seek: snap.time_pos,
                            hash_before: s.temp_hash_before,
                            hash_after: after_hash,
                            fbo_stats_after: after,
                            passed,
                        });
                        s.pending_screenshot_name = Some("03_vod_seeked.png".into());
                        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
                        s.transition(SmokeStage::CaptureVodSeeked);
                    } else if elapsed > Duration::from_secs(18) {
                        let s = self.smoke.as_mut().unwrap();
                        s.report.errors.push("VOD seek verification timed out".into());
                        s.transition(SmokeStage::OpenArabicSeries);
                    }
                }
            }
            SmokeStage::CaptureVodSeeked => {
                if !has_pending_shot || elapsed > Duration::from_secs(3) {
                    self.smoke
                        .as_mut()
                        .unwrap()
                        .transition(SmokeStage::OpenArabicSeries);
                }
            }
            SmokeStage::OpenArabicSeries => {
                self.active_tab = NavTab::Series;
                self.selected_category = Some("1386".to_string());
                self.reload_browser_data();
                if self.entries.is_empty() {
                    self.selected_category = None;
                    self.reload_browser_data();
                }
                if let Some(series) = self.entries.first().cloned() {
                    self.fetch_series_info(ctx, series);
                    self.smoke
                        .as_mut()
                        .unwrap()
                        .transition(SmokeStage::WaitSeriesInfo);
                } else {
                    self.smoke.as_mut().unwrap().transition(SmokeStage::Done);
                }
            }
            SmokeStage::WaitSeriesInfo => {
                let first_ep = self.series_view.as_ref().and_then(|sv| {
                    let info = sv.info.as_ref()?;
                    let (_, eps) = info.episodes.iter().next()?;
                    let ep = eps.first()?.clone();
                    Some((sv.entry.name.clone(), ep))
                });
                if let Some((series_name, ep)) = first_ep {
                    if let Some(creds) = &self.creds {
                        let url = creds.series_episode_url(&ep.id, &ep.container_extension);
                        let title = format!("{series_name} — {}", ep.title);
                        if let Some(mpv) = &mut self.player {
                            let _ = mpv.play(&url, &title, false);
                        }
                        let s = self.smoke.as_mut().unwrap();
                        s.temp_live_name = title;
                        s.temp_live_id = ep.id.parse::<i64>().unwrap_or(0);
                        s.transition(SmokeStage::WaitSeriesEpisode);
                    }
                } else if elapsed > Duration::from_secs(15) {
                    let s = self.smoke.as_mut().unwrap();
                    s.report.errors.push("get_series_info timed out".into());
                    s.transition(SmokeStage::Done);
                }
            }
            SmokeStage::WaitSeriesEpisode => {
                if let Some(snap) = self.player.as_ref().map(|p| p.snapshot.clone()) {
                    if snap.file_loaded && snap.video_w > 0 && snap.frames_rendered >= 15 {
                        // Jump to 120s so we aren't on a black fade-in
                        if snap.time_pos < 10.0 && elapsed < Duration::from_secs(6) {
                            if let Some(mpv) = &mut self.player {
                                mpv.seek_absolute(120.0);
                            }
                        } else if elapsed >= Duration::from_millis(2500) {
                            let s = self.smoke.as_mut().unwrap();
                            let dump = s.fbo_dump_path("fbo_series_ep.png");
                            let stats = self
                                .player
                                .as_ref()
                                .and_then(|p| p.inspect_video_pixels(gl, Some(&dump)));
                            let non_black = stats
                                .as_ref()
                                .map(|st| st.mean_luma > 3.0 && st.std_dev_luma > 3.0)
                                .unwrap_or(false);
                            s.report.series_episode = Some(ChannelCheck {
                                name: s.temp_live_name.clone(),
                                stream_id: s.temp_live_id,
                                video_w: snap.video_w,
                                video_h: snap.video_h,
                                video_codec: snap.video_codec,
                                audio_codec: snap.audio_codec,
                                audio_samplerate: snap.audio_samplerate,
                                frames_rendered: snap.frames_rendered,
                                time_pos_start: 0.0,
                                time_pos_end: snap.time_pos,
                                fbo_stats: stats,
                                passed: snap.video_w > 0 && non_black,
                            });
                            s.report.thumbnails_loaded = self.thumbs.ready_count();
                            s.pending_screenshot_name = Some("04_series_rtl.png".into());
                            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                                Default::default(),
                            ));
                            s.transition(SmokeStage::CaptureSeriesRtl);
                        }
                    } else if elapsed > Duration::from_secs(20) {
                        let s = self.smoke.as_mut().unwrap();
                        s.report.errors.push("Series episode playback timed out".into());
                        s.transition(SmokeStage::Done);
                    }
                }
            }
            SmokeStage::CaptureSeriesRtl => {
                if !has_pending_shot || elapsed > Duration::from_secs(3) {
                    self.smoke.as_mut().unwrap().transition(SmokeStage::Done);
                }
            }
            SmokeStage::Done => {
                if let Some(mpv) = &mut self.player {
                    mpv.stop();
                }
                let code = self.smoke.as_mut().unwrap().write_report_and_finish();
                tracing::info!("Smoke test finished with exit code {code}");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    pub fn smoke_exit_code(&self) -> Option<i32> {
        self.smoke.as_ref().and_then(|s| s.finished_exit_code)
    }
}

impl eframe::App for IptvApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.poll_bg_events(ctx);
        self.thumbs.poll_uploads(ctx);

        if let Some(mpv) = &mut self.player {
            mpv.poll_events();
            let (w, h) = self.hud.last_viewport_px;
            if mpv.is_software_mode() {
                mpv.render_to_egui_texture(ctx, w, h);
            } else if let Some(gl) = frame.gl() {
                mpv.render_to_fbo(gl, w, h);
            }
            if mpv.snapshot.is_active {
                // Keep UI telemetry (seek bar / buffering state) smoothly updated
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }

        self.handle_shortcuts(ctx);
        self.advance_smoke_test(ctx, frame.gl().map(|g| g.as_ref()));

        // Show Login view if not authenticated
        if self.creds.is_none() {
            let modal_open = self.diagnostics.open || self.show_update_window;
            egui::CentralPanel::default().show(ctx, |ui| {
                match show_login_view(ui, &mut self.login, &self.connection_options, modal_open) {
                    LoginAction::None => {}
                    LoginAction::Submit { creds, remember } => {
                        self.start_login(ctx, creds, remember);
                    }
                    LoginAction::Diagnose { creds, remember } => {
                        let err = self.login.error.clone();
                        self.start_diagnostics(ctx, creds, remember, true, err);
                    }
                    LoginAction::ResetConnectionOptions => {
                        self.connection_options = XtreamConnectionOptions::default();
                        let _ = self.db.save_connection_options(&self.connection_options);
                        if let Some(mpv) = &mut self.player {
                            mpv.apply_network_options(&self.connection_options);
                        }
                    }
                }
            });
            self.show_diagnostics_dialog(ctx);
            self.show_update_dialog(ctx);
            return;
        }

        // Top navigation & prominent search bar (two-row layout to prevent overlap; hidden in fullscreen)
        if !self.is_fullscreen {
            let top_panel_frame = Frame::new()
                .fill(Color32::from_rgb(13, 16, 23))
                .inner_margin(egui::Margin {
                    left: 12,
                    right: 12,
                    top: 6,
                    bottom: 8,
                });
            egui::TopBottomPanel::top("top_nav")
                .frame(top_panel_frame)
                .show(ctx, |ui| {
                    // Row 1: Brand title, navigation tabs, compact subscription badge & action buttons
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 30.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.spacing_mut().button_padding = egui::vec2(8.0, 4.0);

                            ui.label(
                                RichText::new("Lecteur IPTV d'Anthony")
                                    .size(15.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                            ui.separator();

                            let tabs = [
                                (NavTab::Live, format!("TV en direct ({})", self.counts.live)),
                                (NavTab::Vod, format!("Films ({})", self.counts.vod)),
                                (NavTab::Series, format!("Séries ({})", self.counts.series)),
                                (
                                    NavTab::Favorites,
                                    format!("★ Favoris ({})", self.counts.favorites),
                                ),
                            ];
                            for (tab, label) in tabs {
                                if ui.selectable_label(self.active_tab == tab, label).clicked() {
                                    self.active_tab = tab;
                                    self.selected_category = None;
                                    self.category_filter.clear();
                                    self.series_view = None;
                                    self.reload_browser_data();
                                }
                            }

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let (upd_label, upd_highlight) = match &self.update_state {
                                    UpdateUiState::Available(r) => {
                                        (format!("↑ {}", r.tag_name), true)
                                    }
                                    UpdateUiState::ReadyToRestart { .. } => {
                                        ("↻ Redémarrer".into(), true)
                                    }
                                    UpdateUiState::Downloading { .. } => {
                                        ("↓ MAJ...".into(), true)
                                    }
                                    _ => (format!("v{CURRENT_VERSION}"), false),
                                };
                                let upd_btn = if upd_highlight {
                                    egui::Button::new(
                                        RichText::new(upd_label).color(Color32::WHITE).strong(),
                                    )
                                    .fill(Color32::from_rgb(37, 99, 235))
                                } else {
                                    egui::Button::new(
                                        RichText::new(upd_label)
                                            .size(11.5)
                                            .color(Color32::from_rgb(148, 163, 184)),
                                    )
                                };
                                if ui
                                    .add(upd_btn)
                                    .on_hover_text("Vérifier les mises à jour GitHub")
                                    .clicked()
                                {
                                    if matches!(
                                        self.update_state,
                                        UpdateUiState::Idle | UpdateUiState::UpToDate { .. }
                                    ) {
                                        self.start_update_check(ctx, true);
                                    } else {
                                        self.show_update_window = true;
                                    }
                                }

                                if ui.button("Changer de compte").clicked() {
                                    if let Some(mpv) = &mut self.player {
                                        mpv.stop();
                                    }
                                    if let Some(acc) = &self.account {
                                        if !self.is_ephemeral_db {
                                            let _ =
                                                credentials::delete_password(&acc.account_key());
                                        }
                                    }
                                    let _ = self.db.clear_account_and_catalog();
                                    self.creds = None;
                                    self.account = None;
                                    self.connection_options = XtreamConnectionOptions::default();
                                    if let Some(mpv) = &mut self.player {
                                        mpv.apply_network_options(&self.connection_options);
                                    }
                                    self.entries.clear();
                                    self.categories.clear();
                                    self.series_view = None;
                                    self.currently_playing_item = None;
                                    return;
                                }

                                let syncing = self.sync_status.is_some();
                                if ui
                                    .add_enabled(!syncing, egui::Button::new("↻ Synchroniser"))
                                    .clicked()
                                {
                                    self.start_catalog_sync(ctx);
                                }

                                if let Some(acc) = &self.account {
                                    let (exp_short, exp_full) = acc
                                        .exp_date
                                        .and_then(|ts| DateTime::from_timestamp(ts, 0))
                                        .map(|dt| {
                                            (
                                                dt.format("%d/%m/%y").to_string(),
                                                dt.format("%d/%m/%Y").to_string(),
                                            )
                                        })
                                        .unwrap_or_else(|| ("N/A".to_string(), "N/A".to_string()));
                                    let conns = acc.max_connections.unwrap_or(1);
                                    let is_active = acc.status.eq_ignore_ascii_case("Active");
                                    let status_fr = if is_active {
                                        "Actif"
                                    } else {
                                        acc.status.as_str()
                                    };
                                    let (pill_fill, pill_stroke, dot_color, text_color) =
                                        if is_active {
                                            (
                                                Color32::from_rgb(15, 41, 34),
                                                Color32::from_rgb(22, 163, 74),
                                                Color32::from_rgb(34, 197, 94),
                                                Color32::from_rgb(134, 239, 172),
                                            )
                                        } else {
                                            (
                                                Color32::from_rgb(44, 18, 22),
                                                Color32::from_rgb(185, 28, 28),
                                                Color32::from_rgb(248, 113, 113),
                                                Color32::from_rgb(252, 165, 165),
                                            )
                                        };
                                    let badge_resp = Frame::new()
                                        .fill(pill_fill)
                                        .stroke(Stroke::new(1.0_f32, pill_stroke))
                                        .corner_radius(10.0)
                                        .inner_margin(egui::Margin::symmetric(8, 3))
                                        .show(ui, |ui| {
                                            ui.with_layout(
                                                Layout::left_to_right(Align::Center),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing.x = 5.0;
                                                    let (dot_rect, _) = ui.allocate_exact_size(
                                                        egui::vec2(6.0, 6.0),
                                                        egui::Sense::hover(),
                                                    );
                                                    ui.painter().circle_filled(
                                                        dot_rect.center(),
                                                        3.0,
                                                        dot_color,
                                                    );
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "{status_fr} · {exp_short}"
                                                        ))
                                                        .size(10.5)
                                                        .color(text_color),
                                                    );
                                                },
                                            );
                                        })
                                        .response;
                                    let tooltip = format!(
                                        "Abonnement : {status_fr}\nExpiration : {exp_full}\nConnexions max : {conns}"
                                    );
                                    ui.interact(
                                        badge_resp.rect,
                                        ui.id().with("subscription_badge_hover"),
                                        egui::Sense::hover(),
                                    )
                                    .on_hover_text(tooltip);
                                }
                            });
                        },
                    );

                    // Subtle horizontal divider between navigation row and search row
                    ui.add_space(5.0);
                    let (sep_rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 1.0),
                        egui::Sense::hover(),
                    );
                    ui.painter()
                        .rect_filled(sep_rect, 0.0, Color32::from_rgb(28, 36, 52));
                    ui.add_space(6.0);

                    // Row 2: Dedicated high-visibility search bar (+ sync status on the right when active)
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 34.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            let search_box_width = (ui.available_width() * 0.50)
                                .clamp(360.0, 560.0)
                                .min(ui.available_width());
                            let search_focused = self
                                .search_input_id
                                .is_some_and(|id| ctx.memory(|m| m.has_focus(id)));
                            let search_fill = if search_focused {
                                Color32::from_rgb(32, 44, 66)
                            } else {
                                Color32::from_rgb(28, 38, 57)
                            };
                            let search_stroke = if search_focused {
                                Stroke::new(2.0_f32, Color32::from_rgb(96, 165, 250))
                            } else {
                                Stroke::new(1.5_f32, Color32::from_rgb(59, 130, 246))
                            };

                            let mut clear_clicked = false;
                            let search_frame_resp = Frame::new()
                                .fill(search_fill)
                                .stroke(search_stroke)
                                .corner_radius(8.0)
                                .inner_margin(egui::Margin::symmetric(10, 5))
                                .show(ui, |ui| {
                                    ui.allocate_ui_with_layout(
                                        egui::vec2((search_box_width - 20.0).max(120.0), 22.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0;

                                            // Crisp vector magnifying glass icon
                                            let (icon_rect, _) = ui.allocate_exact_size(
                                                egui::vec2(16.0, 16.0),
                                                egui::Sense::hover(),
                                            );
                                            let icon_color = Color32::from_rgb(96, 165, 250);
                                            let lens_center =
                                                icon_rect.min + egui::vec2(6.5, 6.5);
                                            ui.painter().circle_stroke(
                                                lens_center,
                                                4.5,
                                                Stroke::new(1.6_f32, icon_color),
                                            );
                                            ui.painter().line_segment(
                                                [
                                                    icon_rect.min + egui::vec2(10.0, 10.0),
                                                    icon_rect.min + egui::vec2(14.2, 14.2),
                                                ],
                                                Stroke::new(1.8_f32, icon_color),
                                            );

                                            let trailing_w = if self.search_query.is_empty() {
                                                52.0
                                            } else {
                                                28.0
                                            };
                                            let input_w =
                                                (ui.available_width() - trailing_w).max(100.0);

                                            let search_resp =
                                                crate::ui::text_menu::text_edit_with_context_menu(
                                                    ui,
                                                    &mut self.search_query,
                                                    false,
                                                    |edit| {
                                                        edit.frame(false)
                                                            .desired_width(input_w)
                                                            .font(egui::FontId::proportional(13.5))
                                                            .text_color(Color32::WHITE)
                                                            .hint_text(
                                                                RichText::new(
                                                                    "Rechercher une chaîne, un film ou une série (55 000+ titres)...",
                                                                )
                                                                .size(13.5)
                                                                .color(Color32::from_rgb(
                                                                    176, 190, 208,
                                                                )),
                                                            )
                                                    },
                                                );
                                            self.search_input_id = Some(search_resp.id);
                                            if self.focus_search_requested {
                                                search_resp.request_focus();
                                                self.focus_search_requested = false;
                                            }
                                            if search_resp.has_focus()
                                                && ui.input(|i| i.key_pressed(egui::Key::Escape))
                                            {
                                                search_resp.surrender_focus();
                                            }
                                            if search_resp.changed() {
                                                if !self.search_query.is_empty() {
                                                    self.sidebar_visible = true;
                                                }
                                                self.reload_entries();
                                            }

                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if !self.search_query.is_empty() {
                                                        ui.spacing_mut().button_padding =
                                                            egui::vec2(5.0, 2.0);
                                                        let clear_btn = egui::Button::new(
                                                            RichText::new("✕")
                                                                .size(11.5)
                                                                .color(Color32::from_rgb(
                                                                    203, 213, 225,
                                                                )),
                                                        )
                                                        .fill(Color32::from_rgb(40, 52, 74))
                                                        .corner_radius(4.0)
                                                        .min_size(egui::vec2(22.0, 20.0));
                                                        if ui
                                                            .add(clear_btn)
                                                            .on_hover_text("Effacer la recherche")
                                                            .clicked()
                                                        {
                                                            clear_clicked = true;
                                                            self.search_query.clear();
                                                            self.reload_entries();
                                                            search_resp.request_focus();
                                                        }
                                                    } else {
                                                        Frame::new()
                                                            .fill(Color32::from_rgb(15, 23, 42))
                                                            .stroke(Stroke::new(
                                                                1.0_f32,
                                                                Color32::from_rgb(51, 65, 85),
                                                            ))
                                                            .corner_radius(4.0)
                                                            .inner_margin(egui::Margin::symmetric(
                                                                6, 2,
                                                            ))
                                                            .show(ui, |ui| {
                                                                ui.label(
                                                                    RichText::new("Ctrl+F")
                                                                        .size(10.5)
                                                                        .color(Color32::from_rgb(
                                                                            148, 163, 184,
                                                                        )),
                                                                );
                                                            });
                                                    }
                                                },
                                            );
                                        },
                                    );
                                })
                                .response;

                            if !clear_clicked
                                && ui.input(|i| {
                                    i.pointer.primary_clicked()
                                        && i.pointer
                                            .interact_pos()
                                            .is_some_and(|p| search_frame_resp.rect.contains(p))
                                })
                            {
                                if let Some(id) = self.search_input_id {
                                    ctx.memory_mut(|m| m.request_focus(id));
                                }
                            }

                            if let Some(status) = &self.sync_status {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(status)
                                            .size(11.5)
                                            .color(Color32::from_rgb(147, 197, 253)),
                                    );
                                    ui.spinner();
                                });
                            }
                        },
                    );
                });
        }

        // Optional toast error bar with full details + diagnostic wizard trigger
        if let Some(err) = self.toast_error.clone() {
            let copied_recently = self
                .toast_error_copied_at
                .map(|t| t.elapsed() < Duration::from_secs(3))
                .unwrap_or(false);
            if copied_recently {
                ctx.request_repaint_after(Duration::from_millis(250));
            }

            egui::TopBottomPanel::bottom("toast_error").show(ctx, |ui| {
                Frame::new()
                    .fill(Color32::from_rgb(44, 18, 22))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(185, 28, 28)))
                    .corner_radius(6.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let first_line = err.lines().next().unwrap_or(&err);
                            ui.label(
                                RichText::new(first_line)
                                    .strong()
                                    .color(Color32::from_rgb(252, 165, 165)),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("Fermer").clicked() {
                                    self.toast_error = None;
                                }
                                let copy_label = if copied_recently {
                                    "✓ Copié"
                                } else {
                                    "📋 Copier"
                                };
                                if ui.small_button(copy_label).clicked() {
                                    copy_text_to_clipboard(ctx, &err);
                                    self.toast_error_copied_at = Some(Instant::now());
                                }
                                if let Some(creds) = self.creds.clone() {
                                    let diag_btn = egui::Button::new(
                                        RichText::new("🔍 Diagnostiquer")
                                            .size(11.5)
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(Color32::from_rgb(217, 119, 6));
                                    if ui.add(diag_btn).clicked() {
                                        self.start_diagnostics(
                                            ctx,
                                            creds,
                                            true,
                                            false,
                                            Some(err.clone()),
                                        );
                                    }
                                }
                            });
                        });

                        if err.contains('\n') {
                            ui.add_space(4.0);
                            ScrollArea::vertical()
                                .id_salt("toast_error_details_scroll")
                                .max_height(110.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    let mut readonly: &str = &err;
                                    ui.add(
                                        egui::TextEdit::multiline(&mut readonly)
                                            .font(egui::TextStyle::Monospace)
                                            .desired_width(f32::INFINITY)
                                            .desired_rows(err.lines().count().clamp(2, 6)),
                                    );
                                });
                        }
                    });
            });
        }

        // Left catalog browser panel (docked split-view; hidden in fullscreen or when collapsed)
        if !self.is_fullscreen && self.sidebar_visible {
            egui::SidePanel::left("catalog_sidebar")
                .default_width(370.0)
                .width_range(260.0..=560.0)
                .show(ctx, |ui| {
                    if let Some(sv) = &mut self.series_view {
                        match show_series_panel(ui, sv, &mut self.thumbs) {
                            SeriesAction::None => {}
                            SeriesAction::Close => {
                                self.series_view = None;
                            }
                            SeriesAction::PlayEpisode { title, episode } => {
                                if let Some(creds) = &self.creds {
                                    let url = creds.series_episode_url(
                                        &episode.id,
                                        &episode.container_extension,
                                    );
                                    if let Some(mpv) = &mut self.player {
                                        if let Err(e) = mpv.play(&url, &title, false) {
                                            self.toast_error = Some(e.to_string());
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        match show_browser_sidebar(
                            ui,
                            self.active_tab.kind(),
                            &self.categories,
                            &self.selected_category,
                            &mut self.category_filter,
                            &self.entries,
                            self.currently_playing_item,
                            &mut self.thumbs,
                        ) {
                            BrowserAction::None => {}
                            BrowserAction::SelectCategory(cat_id) => {
                                self.selected_category = cat_id;
                                self.reload_entries();
                            }
                            BrowserAction::PlayOrOpen(entry) => {
                                self.play_entry(ctx, &entry);
                            }
                            BrowserAction::ToggleFavorite(kind, id) => {
                                let _ = self.db.toggle_favorite(kind, id);
                                self.reload_browser_data();
                            }
                        }
                    }
                });
        }

        // Central embedded video player panel
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(0.0))
            .show(ctx, |ui| {
                match show_player_panel(
                    ui,
                    &mut self.player,
                    self.mpv_init_error.as_deref(),
                    &mut self.hud,
                    self.is_fullscreen,
                    self.sidebar_visible,
                ) {
                    PlayerAction::None => {}
                    PlayerAction::ToggleFullscreen => {
                        self.set_fullscreen(ctx, !self.is_fullscreen);
                    }
                    PlayerAction::ToggleSidebar => {
                        self.sidebar_visible = !self.sidebar_visible;
                    }
                    PlayerAction::PrevChannel => {
                        self.zap_live_channel(ctx, -1);
                    }
                    PlayerAction::NextChannel => {
                        self.zap_live_channel(ctx, 1);
                    }
                }
            });

        self.show_diagnostics_dialog(ctx);
        self.show_update_dialog(ctx);
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        if let Some(mpv) = &mut self.player {
            mpv.stop();
            if let Some(gl) = gl {
                mpv.destroy_gl(gl);
            }
        }
    }
}
