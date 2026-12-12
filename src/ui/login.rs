use egui::{Align, Color32, Frame, Layout, RichText, TextEdit, Ui, Vec2};

use crate::xtream::XtreamCredentials;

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
        }
    }
}

pub enum LoginAction {
    None,
    Submit {
        creds: XtreamCredentials,
        remember: bool,
    },
}

pub fn show_login_view(ui: &mut Ui, state: &mut LoginFormState) -> LoginAction {
    let mut action = LoginAction::None;

    ui.centered_and_justified(|ui| {
        Frame::new()
            .fill(Color32::from_rgb(18, 22, 32))
            .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(42, 51, 72)))
            .corner_radius(12.0)
            .inner_margin(28.0)
            .show(ui, |ui| {
                ui.set_width(540.0);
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
                            .selectable_label(state.mode == LoginMode::PasteUrl, "Coller une URL Xtream / M3U")
                            .clicked()
                        {
                            state.mode = LoginMode::PasteUrl;
                            state.error = None;
                        }
                        if ui
                            .selectable_label(state.mode == LoginMode::Manual, "Identifiants manuels")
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
                            ui.add(
                                TextEdit::singleline(&mut state.m3u_url)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("http://hote:port/get.php?username=...&password=...&type=m3u"),
                            );
                            if let Ok(preview) = XtreamCredentials::from_xtream_url(&state.m3u_url) {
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
                            ui.add(
                                TextEdit::singleline(&mut state.server_url)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("http://hote:2082"),
                            );
                            ui.add_space(6.0);
                            ui.label("Nom d'utilisateur");
                            ui.add(
                                TextEdit::singleline(&mut state.username)
                                    .desired_width(f32::INFINITY),
                            );
                            ui.add_space(6.0);
                            ui.label("Mot de passe");
                            ui.add(
                                TextEdit::singleline(&mut state.password)
                                    .password(true)
                                    .desired_width(f32::INFINITY),
                            );
                        }
                    }

                    ui.add_space(10.0);
                    ui.checkbox(
                        &mut state.remember_password,
                        "Enregistrer les identifiants dans le Gestionnaire d'identification Windows",
                    );

                    if let Some(err) = &state.error {
                        ui.add_space(8.0);
                        ui.label(RichText::new(err).color(Color32::from_rgb(248, 113, 113)));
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
                        let enter_pressed =
                            submit_enabled && ui.input(|i| i.key_pressed(egui::Key::Enter));

                        if clicked || enter_pressed {
                            let parsed = match state.mode {
                                LoginMode::PasteUrl => {
                                    XtreamCredentials::from_xtream_url(&state.m3u_url)
                                }
                                LoginMode::Manual => XtreamCredentials::from_parts(
                                    &state.server_url,
                                    &state.username,
                                    &state.password,
                                ),
                            };
                            match parsed {
                                Ok(creds) => {
                                    state.error = None;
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
