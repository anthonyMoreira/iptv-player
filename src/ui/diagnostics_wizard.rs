use std::time::{Duration, Instant};

use egui::{Align, Color32, Frame, Layout, RichText, ScrollArea, Stroke, Ui, Vec2};

use crate::xtream::{
    DiagnosticFixAction, DiagnosticReport, DiagnosticSeverity, DiagnosticStatus,
    XtreamConnectionOptions, XtreamCredentials,
};

pub struct DiagnosticsWizardState {
    pub open: bool,
    pub run_id: u64,
    pub creds: Option<XtreamCredentials>,
    pub remember: bool,
    pub from_login: bool,
    pub report: Option<DiagnosticReport>,
    pub copied_at: Option<Instant>,
    pub expand_all: bool,
}

impl Default for DiagnosticsWizardState {
    fn default() -> Self {
        Self {
            open: false,
            run_id: 0,
            creds: None,
            remember: true,
            from_login: true,
            report: None,
            copied_at: None,
            expand_all: false,
        }
    }
}

pub enum DiagnosticsWizardAction {
    None,
    Rerun,
    ApplyFix {
        creds: XtreamCredentials,
        action: DiagnosticFixAction,
        remember: bool,
        from_login: bool,
    },
    ResetConnectionOptions,
}

pub fn copy_text_to_clipboard(ctx: &egui::Context, text: &str) {
    ctx.copy_text(text.to_owned());
    if let Ok(mut cb) = arboard::Clipboard::new() {
        let _ = cb.set_text(text.to_owned());
    }
}

pub fn show_diagnostics_wizard(
    ctx: &egui::Context,
    state: &mut DiagnosticsWizardState,
    active_options: &XtreamConnectionOptions,
) -> DiagnosticsWizardAction {
    if !state.open {
        return DiagnosticsWizardAction::None;
    }

    let mut action = DiagnosticsWizardAction::None;
    let mut open = state.open;
    let mut close_clicked = false;

    let screen = ctx.screen_rect();
    let max_w = (screen.width() - 48.0).clamp(480.0, 760.0);
    let max_h = (screen.height() - 48.0).clamp(400.0, 680.0);

    egui::Window::new("Assistant de diagnostic réseau")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .default_size(Vec2::new(max_w, max_h))
        .max_size(Vec2::new(max_w, max_h))
        .show(ctx, |ui| {
            let Some(report) = &state.report else {
                ui.label("Aucun diagnostic initialisé.");
                return;
            };

            // Header summary
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Serveur analysé :")
                        .size(12.5)
                        .color(Color32::from_rgb(148, 163, 184)),
                );
                ui.label(
                    RichText::new(&report.base_url)
                        .size(12.5)
                        .strong()
                        .color(Color32::WHITE),
                );
            });

            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("Options actives : {}", active_options.describe_fr()))
                        .size(11.5)
                        .color(Color32::from_rgb(148, 163, 184)),
                );
                if !active_options.is_default()
                    && ui
                        .small_button("Réinitialiser options")
                        .on_hover_text("Revenir aux paramètres réseau par défaut")
                        .clicked()
                {
                    action = DiagnosticsWizardAction::ResetConnectionOptions;
                }
            });

            if !report.finished {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("Analyse réseau en cours (Internet, Proxy, DNS, TCP, TLS/HTTP, sondes alternatives)...")
                            .size(12.5)
                            .color(Color32::from_rgb(147, 197, 253)),
                    );
                });
            }

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            // Scrollable content area reserving room for the footer bar
            let scroll_height = (ui.available_height() - 42.0).max(160.0);
            ScrollArea::vertical()
                .id_salt("diag_wizard_scroll")
                .max_height(scroll_height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // 1. Conclusion banner (when finished)
                    if let Some(conclusion) = &report.conclusion {
                        let (fill, stroke, title_color) = match conclusion.severity {
                            DiagnosticSeverity::Success => (
                                Color32::from_rgb(18, 46, 33),
                                Color32::from_rgb(34, 197, 94),
                                Color32::from_rgb(134, 239, 172),
                            ),
                            DiagnosticSeverity::FixAvailable => (
                                Color32::from_rgb(20, 38, 66),
                                Color32::from_rgb(59, 130, 246),
                                Color32::from_rgb(147, 197, 253),
                            ),
                            DiagnosticSeverity::Warning => (
                                Color32::from_rgb(56, 40, 14),
                                Color32::from_rgb(245, 158, 11),
                                Color32::from_rgb(253, 224, 71),
                            ),
                            DiagnosticSeverity::Critical => (
                                Color32::from_rgb(58, 22, 26),
                                Color32::from_rgb(239, 68, 68),
                                Color32::from_rgb(252, 165, 165),
                            ),
                        };

                        Frame::new()
                            .fill(fill)
                            .stroke(Stroke::new(1.0_f32, stroke))
                            .corner_radius(8.0)
                            .inner_margin(12.0)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(&conclusion.headline)
                                        .size(14.5)
                                        .strong()
                                        .color(title_color),
                                );

                                // 1-click fixes if any probe succeeded
                                if !conclusion.fixes.is_empty() {
                                    ui.add_space(8.0);
                                    for fix in &conclusion.fixes {
                                        ui.horizontal_wrapped(|ui| {
                                            let btn = egui::Button::new(
                                                RichText::new(format!("⚡ {}", fix.label))
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(Color32::from_rgb(37, 99, 235));
                                            if ui.add(btn).clicked() {
                                                if let Some(creds) = state.creds.clone() {
                                                    action = DiagnosticsWizardAction::ApplyFix {
                                                        creds,
                                                        action: fix.action.clone(),
                                                        remember: state.remember,
                                                        from_login: state.from_login,
                                                    };
                                                }
                                            }
                                            ui.label(
                                                RichText::new(&fix.description)
                                                    .size(12.0)
                                                    .color(Color32::from_rgb(203, 213, 225)),
                                            );
                                        });
                                        ui.add_space(4.0);
                                    }
                                }

                                if !conclusion.likely_causes.is_empty() {
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new("Causes probables :")
                                            .size(12.5)
                                            .strong()
                                            .color(Color32::WHITE),
                                    );
                                    for cause in &conclusion.likely_causes {
                                        ui.label(
                                            RichText::new(format!("• {cause}"))
                                                .size(12.0)
                                                .color(Color32::from_rgb(226, 232, 240)),
                                        );
                                    }
                                }

                                if !conclusion.recommendations.is_empty() {
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new("Actions recommandées :")
                                            .size(12.5)
                                            .strong()
                                            .color(Color32::WHITE),
                                    );
                                    for rec in &conclusion.recommendations {
                                        ui.label(
                                            RichText::new(format!("• {rec}"))
                                                .size(12.0)
                                                .color(Color32::from_rgb(226, 232, 240)),
                                        );
                                    }
                                }
                            });

                        ui.add_space(10.0);
                    }

                    // 2. Step-by-step checks
                    for step in &report.steps {
                        let (badge_color, border_color) = status_colors(step.status);
                        Frame::new()
                            .fill(Color32::from_rgb(22, 27, 40))
                            .stroke(Stroke::new(1.0_f32, border_color))
                            .corner_radius(6.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    if step.status == DiagnosticStatus::Running {
                                        ui.spinner();
                                    } else {
                                        ui.label(
                                            RichText::new(step.status.icon())
                                                .strong()
                                                .size(14.0)
                                                .color(badge_color),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(&step.title)
                                            .strong()
                                            .size(13.0)
                                            .color(Color32::WHITE),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if let Some(ms) = step.duration_ms {
                                            ui.label(
                                                RichText::new(format!("{ms} ms"))
                                                    .size(11.0)
                                                    .color(Color32::from_rgb(148, 163, 184)),
                                            );
                                        }
                                        ui.label(
                                            RichText::new(step.status.label_fr())
                                                .size(11.5)
                                                .strong()
                                                .color(badge_color),
                                        );
                                    });
                                });

                                ui.label(
                                    RichText::new(&step.summary)
                                        .size(12.0)
                                        .color(Color32::from_rgb(203, 213, 225)),
                                );

                                if !step.details.trim().is_empty() {
                                    let default_open = state.expand_all
                                        || matches!(
                                            step.status,
                                            DiagnosticStatus::Fail | DiagnosticStatus::Warning
                                        );
                                    let header_id = ui.make_persistent_id((
                                        "diag_step_details",
                                        state.run_id,
                                        step.id,
                                    ));
                                    egui::collapsing_header::CollapsingState::load_with_default_open(
                                        ui.ctx(),
                                        header_id,
                                        default_open,
                                    )
                                    .show_header(ui, |ui| {
                                        ui.label(
                                            RichText::new("Détails techniques")
                                                .size(11.5)
                                                .color(Color32::from_rgb(147, 197, 253)),
                                        );
                                    })
                                    .body(|ui| {
                                        render_monospace_readonly_block(ui, &step.details);
                                    });
                                }
                            });
                        ui.add_space(5.0);
                    }

                    // 3. Original error verbatim section
                    if let Some(orig_err) = &report.original_error {
                        ui.add_space(4.0);
                        egui::CollapsingHeader::new(
                            RichText::new("Erreur d'origine complète")
                                .size(12.0)
                                .color(Color32::from_rgb(248, 113, 113)),
                        )
                        .id_salt(("diag_orig_err", state.run_id))
                        .default_open(false)
                        .show(ui, |ui| {
                            render_monospace_readonly_block(ui, orig_err);
                        });
                    }
                });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);

            // Footer bar
            let is_finished = state.report.as_ref().map(|r| r.finished).unwrap_or(false);
            let copied_recently = state
                .copied_at
                .map(|t| t.elapsed() < Duration::from_secs(3))
                .unwrap_or(false);
            if copied_recently {
                ctx.request_repaint_after(Duration::from_millis(250));
            }

            ui.horizontal(|ui| {
                if ui
                    .add_enabled(is_finished, egui::Button::new("↻ Relancer"))
                    .clicked()
                {
                    action = DiagnosticsWizardAction::Rerun;
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Fermer").clicked() {
                        close_clicked = true;
                    }

                    let copy_label = if copied_recently {
                        "✓ Rapport copié !"
                    } else {
                        "📋 Copier le rapport"
                    };
                    let copy_btn = egui::Button::new(
                        RichText::new(copy_label)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(if copied_recently {
                        Color32::from_rgb(22, 163, 74)
                    } else {
                        Color32::from_rgb(37, 99, 235)
                    });
                    if ui.add(copy_btn).clicked() {
                        if let Some(rep) = &state.report {
                            let text = rep.format_plain_text();
                            copy_text_to_clipboard(ctx, &text);
                            state.copied_at = Some(Instant::now());
                        }
                    }
                });
            });
        });

    state.open = open && !close_clicked;
    action
}

fn status_colors(status: DiagnosticStatus) -> (Color32, Color32) {
    match status {
        DiagnosticStatus::Pending => (
            Color32::from_rgb(148, 163, 184),
            Color32::from_rgb(42, 51, 72),
        ),
        DiagnosticStatus::Running => (
            Color32::from_rgb(96, 165, 250),
            Color32::from_rgb(59, 130, 246),
        ),
        DiagnosticStatus::Pass => (
            Color32::from_rgb(74, 222, 128),
            Color32::from_rgb(34, 96, 62),
        ),
        DiagnosticStatus::Warning => (
            Color32::from_rgb(251, 191, 36),
            Color32::from_rgb(120, 88, 28),
        ),
        DiagnosticStatus::Fail => (
            Color32::from_rgb(248, 113, 113),
            Color32::from_rgb(138, 44, 48),
        ),
        DiagnosticStatus::Skipped => (
            Color32::from_rgb(148, 163, 184),
            Color32::from_rgb(42, 51, 72),
        ),
    }
}

fn render_monospace_readonly_block(ui: &mut Ui, text: &str) {
    Frame::new()
        .fill(Color32::from_rgb(12, 16, 24))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(38, 46, 64)))
        .corner_radius(4.0)
        .inner_margin(6.0)
        .show(ui, |ui| {
            let mut readonly_text: &str = text;
            ui.add(
                egui::TextEdit::multiline(&mut readonly_text)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY)
                    .desired_rows(text.lines().count().clamp(2, 12)),
            );
        });
}
