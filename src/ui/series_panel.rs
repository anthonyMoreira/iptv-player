use egui::{Color32, Frame, RichText, ScrollArea, Ui, Vec2};

use crate::storage::{CatalogEntry, ThumbnailCache};
use crate::ui::bidi::display_bidi;
use crate::xtream::{Episode, SeriesInfoResponse};

pub struct SeriesViewState {
    pub entry: CatalogEntry,
    pub loading: bool,
    pub error: Option<String>,
    pub info: Option<SeriesInfoResponse>,
    pub selected_season: Option<String>,
}

pub enum SeriesAction {
    None,
    Close,
    PlayEpisode { title: String, episode: Box<Episode> },
}

pub fn show_series_panel(
    ui: &mut Ui,
    state: &mut SeriesViewState,
    thumbs: &mut ThumbnailCache,
) -> SeriesAction {
    let mut action = SeriesAction::None;

    Frame::new()
        .fill(Color32::from_rgb(16, 20, 30))
        .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(35, 43, 61)))
        .corner_radius(8.0)
        .inner_margin(12.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("← Retour").clicked() {
                    action = SeriesAction::Close;
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new(display_bidi(&state.entry.name))
                        .size(16.0)
                        .strong()
                        .color(Color32::WHITE),
                );
            });
            ui.separator();

            // Header with poster & plot
            let ctx = ui.ctx().clone();
            ui.horizontal_top(|ui| {
                if let Some(cover) = state.entry.icon_url.as_deref() {
                    if let Some(handle) = thumbs.get_or_request(&ctx, cover) {
                        ui.add(
                            egui::Image::new(&handle)
                                .fit_to_exact_size(Vec2::new(72.0, 104.0))
                                .corner_radius(6.0),
                        );
                    }
                }
                ui.vertical(|ui| {
                    if let Some(date) = state.entry.release_date.as_deref() {
                        if !date.is_empty() && date != "0000-00-00" {
                            ui.label(
                                RichText::new(format!("Sortie : {date}"))
                                    .size(11.5)
                                    .color(Color32::from_rgb(148, 163, 184)),
                            );
                        }
                    }
                    let plot = state
                        .info
                        .as_ref()
                        .and_then(|i| i.info.as_ref())
                        .and_then(|d| d.plot.as_deref())
                        .or(state.entry.plot.as_deref())
                        .unwrap_or("")
                        .trim();
                    if !plot.is_empty() {
                        ui.label(
                            RichText::new(display_bidi(plot))
                                .size(12.0)
                                .color(Color32::from_rgb(203, 213, 225)),
                        );
                    }
                });
            });

            ui.add_space(8.0);

            if state.loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Chargement des saisons et épisodes...");
                });
                return;
            }
            if let Some(err) = &state.error {
                ui.label(RichText::new(err).color(Color32::from_rgb(248, 113, 113)));
                return;
            }

            let Some(info) = &state.info else {
                return;
            };
            if info.episodes.is_empty() {
                ui.label(
                    RichText::new("Aucun épisode disponible pour cette série.")
                        .color(Color32::from_rgb(148, 163, 184)),
                );
                return;
            }

            let mut season_keys: Vec<String> = info.episodes.keys().cloned().collect();
            season_keys.sort_by_key(|k| k.parse::<i64>().unwrap_or(i64::MAX));

            if state.selected_season.is_none() {
                state.selected_season = season_keys.first().cloned();
            }

            ui.horizontal_wrapped(|ui| {
                for key in &season_keys {
                    let selected = state.selected_season.as_deref() == Some(key.as_str());
                    if ui
                        .selectable_label(selected, format!("Saison {key}"))
                        .clicked()
                    {
                        state.selected_season = Some(key.clone());
                    }
                }
            });
            ui.separator();

            if let Some(season_key) = &state.selected_season {
                if let Some(episodes) = info.episodes.get(season_key) {
                    ScrollArea::vertical()
                        .id_salt(("series_eps", state.entry.item_id, season_key))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for ep in episodes {
                                let label = if ep.title.trim().is_empty() {
                                    format!("S{:02}E{:02}", ep.season, ep.episode_num)
                                } else {
                                    display_bidi(&ep.title)
                                };
                                let dur = ep
                                    .info
                                    .as_ref()
                                    .and_then(|i| i.duration.as_deref())
                                    .filter(|d| !d.is_empty())
                                    .map(|d| format!("  •  {d}"))
                                    .unwrap_or_default();

                                let btn = egui::Button::new(
                                    RichText::new(format!("▶  {label}{dur}"))
                                        .size(13.0)
                                        .color(Color32::from_rgb(226, 232, 240)),
                                )
                                .min_size(Vec2::new(ui.available_width(), 34.0))
                                .fill(Color32::from_rgb(23, 29, 44));

                                if ui.add(btn).clicked() {
                                    action = SeriesAction::PlayEpisode {
                                        title: format!(
                                            "{} — {}",
                                            state.entry.name,
                                            if ep.title.trim().is_empty() {
                                                format!("S{:02}E{:02}", ep.season, ep.episode_num)
                                            } else {
                                                ep.title.clone()
                                            }
                                        ),
                                        episode: Box::new(ep.clone()),
                                    };
                                }
                                ui.add_space(3.0);
                            }
                        });
                }
            }
        });

    action
}
