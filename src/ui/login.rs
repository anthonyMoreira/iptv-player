use std::time::{Duration, Instant};

use egui::{Align, Color32, Frame, Layout, RichText, ScrollArea, Stroke, Ui, Vec2};
use url::Url;

use crate::ui::diagnostics_wizard::copy_text_to_clipboard;
use crate::ui::text_menu::text_edit_with_context_menu;
use crate::xtream::{XtreamConnectionOptions, XtreamCredentials};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginMode {
    PasteUrl,
    Manual,
}

pub struct LoginFormState {
    pub mode: LoginMode,
    pub m3u_url: String,
    pub server_url: String,
    pub username: String,
    pub password: String,
    pub remember_password: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub last_attempted_creds: Option<XtreamCredentials>,
    pub error_copied_at: Option<Instant>,
}

impl Default for LoginFormState {
    fn default() -> Self {
        Self {
            mode: LoginMode::PasteUrl,
            m3u_url: String::new(),
            server_url: String::new(),
            username: String::new(),
            password: String::new(),
            remember_password: true,
            busy: false,
            error: None,
            last_attempted_creds: None,
            error_copied_at: None,
        }
    }
}

impl LoginFormState {
    /// Updates the form URL fields when a diagnostic 1-click fix switches scheme/port.
    pub fn apply_base_url(&mut self, new_base_url: &str) {
        self.server_url = new_base_url.to_string();
        if let (Ok(mut existing), Ok(new_base)) =
            (Url::parse(self.m3u_url.trim()), Url::parse(new_base_url))
        {
            let _ = existing.set_scheme(new_base.scheme());
            if let Some(host) = new_base.host_str() {
                let _ = existing.set_host(Some(host));
            }
            let _ = existing.set_port(new_base.port());
            self.m3u_url = existing.into();
        }
    }

    pub fn try_parse_current_creds(&self) -> Result<XtreamCredentials, crate::xtream::XtreamUrlError> {
        match self.mode {
            LoginMode::PasteUrl => XtreamCredentials::from_xtream_url(&self.m3u_url),
            LoginMode::Manual => {
                XtreamCredentials::from_parts(&self.server_url, &self.username, &self.password)
            }
        }
    }
}

pub enum LoginAction {
    None,
    Submit {
        creds: XtreamCredentials,
        remember: bool,
    },
    Diagnose {
        creds: XtreamCredentials,
        remember: bool,
    },
    ResetConnectionOptions,
}

pub fn show_login_view(
    ui: &mut Ui,
    state: &mut LoginFormState,
    connection_options: &XtreamConnectionOptions,
    modal_open: bool,
) -> LoginAction {
    let mut action = LoginAction::None;
    let card_width = (ui.available_width() - 48.0).clamp(460.0, 620.0);

    ui.centered_and_justified(|ui| {
        Frame::new()
            .fill(Color32::from_rgb(18, 22, 32))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(42, 51, 72)))
            .corner_radius(12.0)
            .inner_margin(28.0)
            .show(ui, |ui| {
                ui.set_width(card_width);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Lecteur IPTV d'Anthony")
                            .size(26.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.label(
                        RichText::new("API Xtream Codes • 100 % Rust + libmpv")
                            .size(13.0)
                            .color(Color32::from_rgb(148, 163, 184)),
                    );
                    ui.add_space(16.0);

                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(
                                state.mode == LoginMode::PasteUrl,
                                "Coller une URL Xtream / M3U",
                            )
                            .clicked()
                        {
                            state.mode = LoginMode::PasteUrl;
                            state.error = None;
                        }
                        if ui
                            .selectable_label(
                                state.mode == LoginMode::Manual,
                                "Identifiants manuels",
                            )
                            .clicked()
                        {
                            state.mode = LoginMode::Manual;
                            state.error = None;
                        }
                    });
                    ui.separator();
                    ui.add_space(8.0);

                    match state.mode {
                        LoginMode::PasteUrl => {
                            ui.label(
                                RichText::new("URL du fournisseur (get.php ou player_api.php)")
                                    .color(Color32::from_rgb(203, 213, 225)),
                            );
                            text_edit_with_context_menu(ui, &mut state.m3u_url, false, |edit| {
                                edit.desired_width(f32::INFINITY).hint_text(
                                    "http://hote:port/get.php?username=...&password=...&type=m3u",
                                )
                            });
                            if let Ok(preview) = XtreamCredentials::from_xtream_url(&state.m3u_url)
                            {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(format!(
                                        "Serveur détecté : {}  |  Utilisateur : {}",
                                        preview.base_url, preview.username
                                    ))
                                    .size(12.0)
                                    .color(Color32::from_rgb(96, 165, 250)),
                                );
                            }
                        }
                        LoginMode::Manual => {
                            ui.label("URL du serveur (ex. http://hote:2082)");
                            text_edit_with_context_menu(ui, &mut state.server_url, false, |edit| {
                                edit.desired_width(f32::INFINITY)
                                    .hint_text("http://hote:2082")
                            });
                            ui.add_space(6.0);
                            ui.label("Nom d'utilisateur");
                            text_edit_with_context_menu(ui, &mut state.username, false, |edit| {
                                edit.desired_width(f32::INFINITY)
                            });
                            ui.add_space(6.0);
                            ui.label("Mot de passe");
                            text_edit_with_context_menu(ui, &mut state.password, true, |edit| {
                                edit.desired_width(f32::INFINITY)
                            });
                        }
                    }

                    ui.add_space(10.0);
                    ui.checkbox(
                        &mut state.remember_password,
                        "Enregistrer les identifiants dans le Gestionnaire d'identification Windows",
                    );

                    if !connection_options.is_default() {
                        ui.add_space(6.0);
                        Frame::new()
                            .fill(Color32::from_rgb(20, 34, 58))
                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(59, 130, 246)))
                            .corner_radius(6.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "⚙ Options réseau personnalisées : {}",
                                            connection_options.describe_fr()
                                        ))
                                        .size(11.5)
                                        .color(Color32::from_rgb(147, 197, 253)),
                                    );
                                    if ui.small_button("Réinitialiser").clicked() {
                                        action = LoginAction::ResetConnectionOptions;
                                    }
                                });
                            });
                    }

                    if let Some(err) = state.error.clone() {
                        ui.add_space(10.0);
                        let copied_recently = state
                            .error_copied_at
                            .map(|t| t.elapsed() < Duration::from_secs(3))
                            .unwrap_or(false);
                        if copied_recently {
                            ui.ctx().request_repaint_after(Duration::from_millis(250));
                        }

                        Frame::new()
                            .fill(Color32::from_rgb(44, 18, 22))
                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(185, 28, 28)))
                            .corner_radius(8.0)
                            .inner_margin(10.0)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                let first_line = err.lines().next().unwrap_or(&err);
                                ui.label(
                                    RichText::new(first_line)
                                        .strong()
                                        .size(13.0)
                                        .color(Color32::from_rgb(252, 165, 165)),
                                );

                                if err.contains('\n') {
                                    ui.add_space(6.0);
                                    ScrollArea::vertical()
                                        .id_salt("login_error_details_scroll")
                                        .max_height(150.0)
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| {
                                            let mut readonly: &str = &err;
                                            ui.add(
                                                egui::TextEdit::multiline(&mut readonly)
                                                    .font(egui::TextStyle::Monospace)
                                                    .desired_width(f32::INFINITY)
                                                    .desired_rows(
                                                        err.lines().count().clamp(3, 10),
                                                    ),
                                            );
                                        });
                                }

                                ui.add_space(8.0);
                                ui.horizontal_wrapped(|ui| {
                                    let diag_creds = state
                                        .try_parse_current_creds()
                                        .ok()
                                        .or_else(|| state.last_attempted_creds.clone());

                                    let diag_btn = egui::Button::new(
                                        RichText::new("🔍 Diagnostiquer")
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(Color32::from_rgb(217, 119, 6));

                                    if ui
                                        .add_enabled(diag_creds.is_some() && !state.busy, diag_btn)
                                        .on_hover_text(
                                            "Lancer l'assistant de diagnostic réseau automatique",
                                        )
                                        .clicked()
                                    {
                                        if let Some(creds) = diag_creds {
                                            action = LoginAction::Diagnose {
                                                creds,
                                                remember: state.remember_password,
                                            };
                                        }
                                    }

                                    let copy_label = if copied_recently {
                                        "✓ Erreur copiée !"
                                    } else {
                                        "📋 Copier l'erreur"
                                    };
                                    if ui.button(copy_label).clicked() {
                                        copy_text_to_clipboard(ui.ctx(), &err);
                                        state.error_copied_at = Some(Instant::now());
                                    }
                                });
                            });
                    }

                    ui.add_space(14.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let submit_enabled = !state.busy;
                        let btn = egui::Button::new(
                            RichText::new(if state.busy {
                                "Connexion en cours..."
                            } else {
                                "Se connecter et synchroniser"
                            })
                            .strong()
                            .color(Color32::WHITE),
                        )
                        .fill(Color32::from_rgb(37, 99, 235))
                        .min_size(Vec2::new(190.0, 34.0));

                        let clicked = ui.add_enabled(submit_enabled, btn).clicked();
                        let enter_pressed = submit_enabled
                            && !modal_open
                            && ui.input(|i| i.key_pressed(egui::Key::Enter));

                        if clicked || enter_pressed {
                            match state.try_parse_current_creds() {
                                Ok(creds) => {
                                    state.error = None;
                                    state.last_attempted_creds = Some(creds.clone());
                                    action = LoginAction::Submit {
                                        creds,
                                        remember: state.remember_password,
                                    };
                                }
                                Err(e) => {
                                    state.error = Some(e.to_string());
                                }
                            }
                        }
                    });
                });
            });
    });

    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_base_url_updates_both_m3u_and_manual_urls() {
        let mut state = LoginFormState {
            m3u_url: "https://iptv.example.com:2082/get.php?username=u1&password=p1&type=m3u"
                .to_string(),
            server_url: "https://iptv.example.com:2082".to_string(),
            ..Default::default()
        };
        state.apply_base_url("http://iptv.example.com:8080");
        assert_eq!(state.server_url, "http://iptv.example.com:8080");
        assert_eq!(
            state.m3u_url,
            "http://iptv.example.com:8080/get.php?username=u1&password=p1&type=m3u"
        );
    }
}
