use std::sync::Arc;

use egui::{Context, FontData, FontDefinitions, FontFamily, Style, Visuals};

/// Configures Windows system fallback fonts (Segoe UI / Arial) so Latin, Cyrillic,
/// and Arabic glyphs render cleanly without missing-glyph tofu boxes.
pub fn configure_fonts_and_theme(ctx: &Context) {
    let mut fonts = FontDefinitions::default();

    let candidates = [
        ("win_segoe_ui", r"C:\Windows\Fonts\segoeui.ttf"),
        ("win_arial", r"C:\Windows\Fonts\arial.ttf"),
        ("win_tahoma", r"C:\Windows\Fonts\tahoma.ttf"),
    ];

    let mut loaded_names = Vec::new();
    for (name, path) in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert(name.to_owned(), Arc::new(FontData::from_owned(bytes)));
            loaded_names.push(name.to_owned());
        }
    }

    if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
        // Prefer Segoe UI first for crisp Windows typography, keeping egui defaults as fallback
        for name in loaded_names.iter().rev() {
            prop.insert(0, name.clone());
        }
    }
    if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
        for name in &loaded_names {
            mono.push(name.clone());
        }
    }

    ctx.set_fonts(fonts);

    let mut visuals = Visuals::dark();
    visuals.panel_fill = egui::Color32::from_rgb(13, 16, 23);
    visuals.window_fill = egui::Color32::from_rgb(18, 22, 32);
    visuals.extreme_bg_color = egui::Color32::from_rgb(8, 10, 15);
    visuals.faint_bg_color = egui::Color32::from_rgb(20, 25, 36);
    visuals.selection.bg_fill = egui::Color32::from_rgb(37, 99, 235);
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(147, 197, 253));
    visuals.widgets.noninteractive.bg_fill = egui::Color32::from_rgb(18, 22, 32);
    visuals.widgets.noninteractive.bg_stroke =
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(33, 40, 56));
    visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(25, 31, 45);
    visuals.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(22, 27, 40);
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(36, 45, 65);
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(47, 62, 92);

    let mut style = Style {
        visuals,
        ..Default::default()
    };
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    // Lock dark theme so Windows Light Mode never overrides the top bar or sidebar
    ctx.options_mut(|opts| {
        opts.theme_preference = egui::ThemePreference::Dark;
    });
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
}
