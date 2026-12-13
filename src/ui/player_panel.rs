use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::glow::{self, HasContext};
use egui::{Align, Color32, ComboBox, Frame, Layout, Rect, RichText, Sense, Ui, Vec2};

use crate::player::MpvPlayer;
use crate::ui::bidi::display_bidi;

pub struct HudState {
    pub last_interaction: Instant,
    pub dragging_seek: Option<f64>,
    pub last_viewport_px: (i32, i32),
}

impl Default for HudState {
    fn default() -> Self {
        Self {
            last_interaction: Instant::now(),
            dragging_seek: None,
            last_viewport_px: (960, 540),
        }
    }
}

pub enum PlayerAction {
    None,
    ToggleFullscreen,
    ToggleSidebar,
    PrevChannel,
    NextChannel,
}

pub fn show_player_panel(
    ui: &mut Ui,
    player: &mut Option<MpvPlayer>,
    mpv_init_error: Option<&str>,
    hud: &mut HudState,
    is_fullscreen: bool,
    sidebar_visible: bool,
) -> PlayerAction {
    let mut action = PlayerAction::None;

    let avail = ui.available_size();
    let (rect, resp) = ui.allocate_exact_size(avail, Sense::click());

    // Pure black video canvas background
    ui.painter().rect_filled(rect, 0.0, Color32::BLACK);

    let ppp = ui.ctx().pixels_per_point();
    let vp_w = ((rect.width() * ppp).round() as i32).clamp(64, 3840);
    let vp_h = ((rect.height() * ppp).round() as i32).clamp(64, 2160);
    hud.last_viewport_px = (vp_w, vp_h);

    if resp.hovered() {
        let moved = ui.input(|i| i.pointer.delta().length_sq() > 0.5 || i.pointer.any_click());
        if moved {
            hud.last_interaction = Instant::now();
        }
    }
    if resp.double_clicked() {
        action = PlayerAction::ToggleFullscreen;
        hud.last_interaction = Instant::now();
    }

    let Some(mpv) = player.as_mut() else {
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("Moteur média indisponible")
                            .size(20.0)
                            .strong()
                            .color(Color32::from_rgb(248, 113, 113)),
                    );
                    if let Some(err) = mpv_init_error {
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(err)
                                .size(13.0)
                                .color(Color32::from_rgb(203, 213, 225)),
                        );
                    }
                });
            });
        });
        return action;
    };

    // Render video frame: zero-copy OpenGL FBO when on Glow, or software egui::TextureHandle fallback
    if mpv.snapshot.is_active {
        let vid_w = mpv.snapshot.video_w;
        let vid_h = mpv.snapshot.video_h;
        let blit_rect = fit_aspect_rect(rect, vid_w, vid_h);

        if let Some((fbo, fbo_w, fbo_h)) = mpv.fbo_handle() {
            let cb = egui::PaintCallback {
                rect: blit_rect,
                callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                    let gl = painter.gl();
                    let vp = info.viewport_in_pixels();
                    let dst_x0 = vp.left_px;
                    let dst_y0 = vp.from_bottom_px;
                    let dst_x1 = vp.left_px + vp.width_px;
                    let dst_y1 = vp.from_bottom_px + vp.height_px;
                    unsafe {
                        // Preserve egui's current draw framebuffer (usually 0) and blit from our libmpv FBO
                        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
                        gl.blit_framebuffer(
                            0,
                            0,
                            fbo_w,
                            fbo_h,
                            dst_x0,
                            dst_y0,
                            dst_x1,
                            dst_y1,
                            glow::COLOR_BUFFER_BIT,
                            glow::LINEAR,
                        );
                        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
                    }
                })),
            };
            ui.painter().add(cb);
        } else if let Some(tex) = mpv.sw_texture() {
            ui.painter().image(
                tex.id(),
                blit_rect,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    } else {
        // Idle placeholder
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("Sélectionnez une chaîne, un film ou un épisode pour lancer la lecture")
                            .size(16.0)
                            .color(Color32::from_rgb(148, 163, 184)),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Raccourcis : Espace = Lecture/Pause  •  F = Plein écran  •  M = Muet  •  ←/→ = Avancer/Reculer")
                            .size(12.0)
                            .color(Color32::from_rgb(100, 116, 139)),
                    );
                    if let Some(err) = &mpv.snapshot.last_error {
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(format!("Dernière erreur de flux : {err}"))
                                .size(13.0)
                                .color(Color32::from_rgb(248, 113, 113)),
                        );
                    }
                });
            });
        });
    }

    // Center buffering spinner overlay
    if mpv.snapshot.is_active && mpv.snapshot.is_buffering {
        let spin_rect = Rect::from_center_size(rect.center(), Vec2::new(210.0, 44.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(spin_rect), |ui| {
            Frame::new()
                .fill(Color32::from_rgba_unmultiplied(10, 13, 20, 210))
                .corner_radius(8.0)
                .inner_margin(10.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Mise en mémoire tampon...").color(Color32::WHITE));
                    });
                });
        });
    }

    // Translucent HUD overlays (visible on mouse activity, pause, buffering, or non-fullscreen)
    let show_hud = !mpv.snapshot.is_active
        || mpv.snapshot.is_paused
        || mpv.snapshot.is_buffering
        || hud.dragging_seek.is_some()
        || !is_fullscreen
        || hud.last_interaction.elapsed() < Duration::from_millis(3500);

    if show_hud && mpv.snapshot.is_active {
        // Top translucent info bar
        let top_rect = Rect::from_min_size(rect.min + Vec2::new(12.0, 12.0), Vec2::new(rect.width() - 24.0, 38.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(top_rect), |ui| {
            Frame::new()
                .fill(Color32::from_rgba_unmultiplied(11, 15, 24, 195))
                .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 22)))
                .corner_radius(8.0)
                .inner_margin(egui::Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if mpv.snapshot.is_live {
                            Frame::new()
                                .fill(Color32::from_rgb(220, 38, 38))
                                .corner_radius(4.0)
                                .inner_margin(egui::Margin::symmetric(6, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("DIRECT")
                                            .size(11.0)
                                            .strong()
                                            .color(Color32::WHITE),
                                    );
                                });
                        } else {
                            Frame::new()
                                .fill(Color32::from_rgb(37, 99, 235))
                                .corner_radius(4.0)
                                .inner_margin(egui::Margin::symmetric(6, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("VOD")
                                            .size(11.0)
                                            .strong()
                                            .color(Color32::WHITE),
                                    );
                                });
                        }
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(display_bidi(&mpv.snapshot.title))
                                .size(14.0)
                                .strong()
                                .color(Color32::WHITE),
                        );

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if mpv.snapshot.video_w > 0 && mpv.snapshot.video_h > 0 {
                                let vcodec = short_codec(&mpv.snapshot.video_codec);
                                let acodec = short_codec(&mpv.snapshot.audio_codec);
                                let info = format!(
                                    "{}x{}  •  {}  •  {}",
                                    mpv.snapshot.video_w, mpv.snapshot.video_h, vcodec, acodec
                                );
                                ui.label(
                                    RichText::new(info.trim())
                                        .size(11.5)
                                        .color(Color32::from_rgb(148, 163, 184)),
                                );
                            }
                        });
                    });
                });
        });

        // Bottom translucent transport HUD
        let hud_height = if !mpv.snapshot.is_live && mpv.snapshot.duration > 1.0 {
            82.0
        } else {
            52.0
        };
        let bottom_rect = Rect::from_min_size(
            egui::pos2(rect.min.x + 12.0, rect.max.y - hud_height - 12.0),
            Vec2::new(rect.width() - 24.0, hud_height),
        );

        ui.scope_builder(egui::UiBuilder::new().max_rect(bottom_rect), |ui| {
            Frame::new()
                .fill(Color32::from_rgba_unmultiplied(11, 15, 24, 210))
                .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 24)))
                .corner_radius(10.0)
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        // Seek bar for VOD / Series episodes
                        if !mpv.snapshot.is_live && mpv.snapshot.duration > 1.0 {
                            ui.horizontal(|ui| {
                                let mut pos = hud.dragging_seek.unwrap_or(mpv.snapshot.time_pos);
                                let dur = mpv.snapshot.duration.max(1.0);
                                ui.label(
                                    RichText::new(format_hms(pos))
                                        .size(11.5)
                                        .monospace()
                                        .color(Color32::from_rgb(203, 213, 225)),
                                );
                                ui.spacing_mut().slider_width = (ui.available_width() - 78.0).max(80.0);
                                let slider_resp = ui.add(
                                    egui::Slider::new(&mut pos, 0.0..=dur)
                                        .show_value(false),
                                );
                                if slider_resp.dragged() {
                                    hud.dragging_seek = Some(pos);
                                }
                                if slider_resp.drag_stopped() || slider_resp.changed() && !slider_resp.dragged() {
                                    mpv.seek_absolute(pos);
                                    hud.dragging_seek = None;
                                }
                                ui.label(
                                    RichText::new(format_hms(dur))
                                        .size(11.5)
                                        .monospace()
                                        .color(Color32::from_rgb(148, 163, 184)),
                                );
                            });
                            ui.add_space(4.0);
                        }

                        // Controls row
                        ui.horizontal(|ui| {
                            if ui
                                .button(if mpv.snapshot.is_paused { "▶ Lecture" } else { "⏸ Pause" })
                                .clicked()
                            {
                                mpv.toggle_pause();
                            }
                            if ui.button("⏹ Stop").clicked() {
                                mpv.stop();
                            }
                            if mpv.snapshot.is_live {
                                if ui.button("⏮ Préc.").clicked() {
                                    action = PlayerAction::PrevChannel;
                                }
                                if ui.button("⏭ Suiv.").clicked() {
                                    action = PlayerAction::NextChannel;
                                }
                            }

                            ui.separator();
                            if ui
                                .button(if mpv.snapshot.muted { "🔇" } else { "🔊" })
                                .clicked()
                            {
                                mpv.toggle_mute();
                            }
                            let mut vol = mpv.snapshot.volume;
                            ui.spacing_mut().slider_width = 76.0;
                            if ui
                                .add(egui::Slider::new(&mut vol, 0.0..=130.0).show_value(false))
                                .changed()
                            {
                                mpv.set_volume(vol);
                            }

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .button(if is_fullscreen {
                                        "Quitter plein écran"
                                    } else {
                                        "Plein écran"
                                    })
                                    .clicked()
                                {
                                    action = PlayerAction::ToggleFullscreen;
                                }
                                if !is_fullscreen
                                    && ui
                                        .button(if sidebar_visible {
                                            "Masquer liste"
                                        } else {
                                            "Afficher liste"
                                        })
                                        .clicked()
                                {
                                    action = PlayerAction::ToggleSidebar;
                                }

                                // Subtitle track picker
                                let sub_tracks = mpv.snapshot.sub_tracks.clone();
                                if !sub_tracks.is_empty() {
                                    let current_sid = mpv.snapshot.selected_sid.clone();
                                    let mut chosen_sid = None;
                                    ComboBox::from_id_salt("sub_track_picker")
                                        .width(120.0)
                                        .selected_text(format!(
                                            "ST : {}",
                                            if current_sid == "no" || current_sid.is_empty() {
                                                "Désactivés".to_string()
                                            } else {
                                                format!("#{current_sid}")
                                            }
                                        ))
                                        .show_ui(ui, |ui| {
                                            if ui
                                                .selectable_label(current_sid == "no", "Désactivés")
                                                .clicked()
                                            {
                                                chosen_sid = Some("no".to_string());
                                            }
                                            for t in &sub_tracks {
                                                let id_str = t.id.to_string();
                                                if ui
                                                    .selectable_label(
                                                        t.selected || current_sid == id_str,
                                                        t.display_label(),
                                                    )
                                                    .clicked()
                                                {
                                                    chosen_sid = Some(id_str);
                                                }
                                            }
                                        });
                                    if let Some(sid) = chosen_sid {
                                        mpv.set_subtitle_track(&sid);
                                    }
                                }

                                // Audio track picker
                                let audio_tracks = mpv.snapshot.audio_tracks.clone();
                                if !audio_tracks.is_empty() {
                                    let current_aid = mpv.snapshot.selected_aid.clone();
                                    let mut chosen_aid = None;
                                    ComboBox::from_id_salt("audio_track_picker")
                                        .width(114.0)
                                        .selected_text(format!("Audio : #{current_aid}"))
                                        .show_ui(ui, |ui| {
                                            for t in &audio_tracks {
                                                let id_str = t.id.to_string();
                                                if ui
                                                    .selectable_label(
                                                        t.selected || current_aid == id_str,
                                                        t.display_label(),
                                                    )
                                                    .clicked()
                                                {
                                                    chosen_aid = Some(id_str);
                                                }
                                            }
                                        });
                                    if let Some(aid) = chosen_aid {
                                        mpv.set_audio_track(&aid);
                                    }
                                }
                            });
                        });
                    });
                });
        });
    }

    action
}

fn fit_aspect_rect(container: Rect, vid_w: i32, vid_h: i32) -> Rect {
    if vid_w <= 0 || vid_h <= 0 || container.width() <= 1.0 || container.height() <= 1.0 {
        return container;
    }
    let vid_aspect = (vid_w as f32) / (vid_h as f32);
    let box_aspect = container.width() / container.height();
    let (w, h) = if box_aspect > vid_aspect {
        let h = container.height();
        (h * vid_aspect, h)
    } else {
        let w = container.width();
        (w, w / vid_aspect)
    };
    Rect::from_center_size(container.center(), Vec2::new(w, h))
}

fn format_hms(secs: f64) -> String {
    let total = secs.max(0.0) as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn short_codec(raw: &str) -> String {
    let trimmed = raw
        .split('/')
        .next()
        .unwrap_or(raw)
        .split('(')
        .next()
        .unwrap_or(raw)
        .trim();
    if trimmed.is_empty() {
        "-".to_string()
    } else {
        trimmed.to_uppercase()
    }
}
