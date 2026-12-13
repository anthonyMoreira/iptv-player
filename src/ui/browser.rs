use egui::{Color32, ComboBox, RichText, ScrollArea, Sense, Stroke, Ui, Vec2};

use crate::storage::{CatalogEntry, CatalogKind, CategoryRow, ThumbnailCache};
use crate::ui::bidi::display_bidi;
use crate::ui::text_menu::text_edit_with_context_menu;

pub enum BrowserAction {
    None,
    SelectCategory(Option<String>),
    PlayOrOpen(CatalogEntry),
    ToggleFavorite(CatalogKind, i64),
}

#[allow(clippy::too_many_arguments)]
pub fn show_browser_sidebar(
    ui: &mut Ui,
    active_kind: Option<CatalogKind>,
    categories: &[CategoryRow],
    selected_category: &Option<String>,
    category_filter: &mut String,
    entries: &[CatalogEntry],
    currently_playing: Option<(CatalogKind, i64)>,
    thumbs: &mut ThumbnailCache,
) -> BrowserAction {
    let mut action = BrowserAction::None;

    if let Some(kind) = active_kind {
        // Category dropdown with quick inline filter
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Catégorie")
                    .size(12.0)
                    .color(Color32::from_rgb(148, 163, 184)),
            );
            let selected_label = selected_category
                .as_ref()
                .and_then(|id| categories.iter().find(|c| &c.category_id == id))
                .map(|c| format!("{} ({})", display_bidi(&c.name), c.item_count))
                .unwrap_or_else(|| format!("Tout — {} ({})", kind.label(), entries.len()));

            ComboBox::from_id_salt(("cat_combo", kind.as_str()))
                .width(ui.available_width() - 4.0)
                .selected_text(selected_label)
                .show_ui(ui, |ui| {
                    text_edit_with_context_menu(ui, category_filter, false, |edit| {
                        edit.desired_width(f32::INFINITY)
                            .hint_text("Filtrer les catégories...")
                    });
                    ui.separator();
                    if ui
                        .selectable_label(selected_category.is_none(), format!("Tout — {}", kind.label()))
                        .clicked()
                    {
                        action = BrowserAction::SelectCategory(None);
                    }
                    let needle = category_filter.trim().to_lowercase();
                    for cat in categories {
                        if !needle.is_empty() && !cat.name.to_lowercase().contains(&needle) {
                            continue;
                        }
                        let is_sel = selected_category.as_deref() == Some(cat.category_id.as_str());
                        let label = format!("{} ({})", display_bidi(&cat.name), cat.item_count);
                        if ui.selectable_label(is_sel, label).clicked() {
                            action = BrowserAction::SelectCategory(Some(cat.category_id.clone()));
                        }
                    }
                });
        });
        ui.add_space(4.0);
    }

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{} éléments", entries.len()))
                .size(11.5)
                .color(Color32::from_rgb(148, 163, 184)),
        );
    });
    ui.separator();

    if entries.is_empty() {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("Aucun élément correspondant")
                    .color(Color32::from_rgb(148, 163, 184)),
            );
        });
        return action;
    }

    let row_height = 54.0;
    let ctx = ui.ctx().clone();

    ScrollArea::vertical()
        .id_salt(("catalog_list", active_kind.map(|k| k.as_str()).unwrap_or("fav")))
        .auto_shrink([false, false])
        .show_rows(ui, row_height, entries.len(), |ui, row_range| {
            for idx in row_range {
                let entry = &entries[idx];
                let is_playing = currently_playing == Some((entry.kind, entry.item_id));

                let (row_rect, row_resp) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), row_height - 4.0),
                    Sense::click(),
                );

                let bg = if is_playing {
                    Color32::from_rgb(30, 58, 110)
                } else if row_resp.hovered() {
                    Color32::from_rgb(26, 33, 49)
                } else {
                    Color32::from_rgb(16, 20, 30)
                };

                let stroke = if is_playing {
                    Stroke::new(1.0_f32, Color32::from_rgb(96, 165, 250))
                } else {
                    Stroke::new(1.0_f32, Color32::from_rgb(27, 34, 48))
                };

                ui.painter().rect(row_rect, 6.0, bg, stroke, egui::StrokeKind::Inside);

                let inner = row_rect.shrink2(Vec2::new(8.0, 5.0));
                let thumb_w = match entry.kind {
                    CatalogKind::Live => 42.0,
                    CatalogKind::Vod | CatalogKind::Series => 30.0,
                };
                let thumb_rect = egui::Rect::from_min_size(
                    inner.min,
                    Vec2::new(thumb_w, inner.height()),
                );

                // Lazy-loaded thumbnail
                let tex = entry
                    .icon_url
                    .as_deref()
                    .and_then(|u| thumbs.get_or_request(&ctx, u));

                if let Some(handle) = tex {
                    egui::Image::new(&handle)
                        .fit_to_exact_size(thumb_rect.size())
                        .corner_radius(4.0)
                        .paint_at(ui, thumb_rect);
                } else {
                    ui.painter().rect_filled(
                        thumb_rect,
                        4.0,
                        Color32::from_rgb(26, 32, 46),
                    );
                    let badge = match entry.kind {
                        CatalogKind::Live => "TV",
                        CatalogKind::Vod => "MV",
                        CatalogKind::Series => "SR",
                    };
                    ui.painter().text(
                        thumb_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        badge,
                        egui::FontId::proportional(11.0),
                        Color32::from_rgb(100, 116, 139),
                    );
                }

                // Favorite button on far right
                let fav_rect = egui::Rect::from_min_size(
                    egui::pos2(inner.max.x - 28.0, inner.center().y - 13.0),
                    Vec2::new(26.0, 26.0),
                );
                let fav_resp = ui.interact(
                    fav_rect,
                    ui.id().with(("fav_btn", entry.kind.as_str(), entry.item_id)),
                    Sense::click(),
                );
                let fav_color = if entry.is_favorite {
                    Color32::from_rgb(250, 204, 21)
                } else if fav_resp.hovered() {
                    Color32::from_rgb(203, 213, 225)
                } else {
                    Color32::from_rgb(71, 85, 105)
                };
                ui.painter().text(
                    fav_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    if entry.is_favorite { "★" } else { "☆" },
                    egui::FontId::proportional(16.0),
                    fav_color,
                );

                // Text area
                let text_left = thumb_rect.max.x + 10.0;
                let text_right = fav_rect.min.x - 6.0;
                let title_rect = egui::Rect::from_min_max(
                    egui::pos2(text_left, inner.min.y + 2.0),
                    egui::pos2(text_right.max(text_left), inner.min.y + 22.0),
                );
                let sub_rect = egui::Rect::from_min_max(
                    egui::pos2(text_left, inner.min.y + 24.0),
                    egui::pos2(text_right.max(text_left), inner.max.y),
                );

                let display_name = display_bidi(&entry.name);
                ui.scope_builder(egui::UiBuilder::new().max_rect(title_rect), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(display_name)
                                .size(13.5)
                                .strong()
                                .color(if is_playing {
                                    Color32::from_rgb(191, 219, 254)
                                } else {
                                    Color32::from_rgb(241, 245, 249)
                                }),
                        )
                        .truncate()
                        .selectable(false),
                    );
                });

                let subtitle = match entry.kind {
                    CatalogKind::Live => {
                        if is_playing {
                            "EN DIRECT • Lecture".to_string()
                        } else {
                            "EN DIRECT • MPEG-TS".to_string()
                        }
                    }
                    CatalogKind::Vod => {
                        let rating = entry
                            .rating
                            .as_deref()
                            .filter(|r| !r.is_empty() && *r != "0")
                            .map(|r| format!(" ★ {r}"))
                            .unwrap_or_default();
                        format!("FILM • {}{}", entry.container_ext.to_uppercase(), rating)
                    }
                    CatalogKind::Series => {
                        let rating = entry
                            .rating
                            .as_deref()
                            .filter(|r| !r.is_empty() && *r != "0")
                            .map(|r| format!(" ★ {r}"))
                            .unwrap_or_default();
                        format!("SÉRIE{rating}")
                    }
                };

                ui.scope_builder(egui::UiBuilder::new().max_rect(sub_rect), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(subtitle)
                                .size(11.0)
                                .color(if is_playing {
                                    Color32::from_rgb(147, 197, 253)
                                } else {
                                    Color32::from_rgb(100, 116, 139)
                                }),
                        )
                        .truncate()
                        .selectable(false),
                    );
                });

                if fav_resp.clicked() {
                    action = BrowserAction::ToggleFavorite(entry.kind, entry.item_id);
                } else if row_resp.clicked() {
                    action = BrowserAction::PlayOrOpen(entry.clone());
                }

                ui.add_space(2.0);
            }
        });

    action
}
