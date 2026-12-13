use egui::text::{CCursor, CCursorRange};
use egui::{Button, Id, PointerButton, Response, TextEdit, Ui};
use egui::text_edit::TextEditState;

/// Renders a single-line [`TextEdit`] with a Windows-style right-click context menu
/// ("Couper", "Copier", "Coller", "Tout sélectionner").
///
/// For password fields (`password == true`), "Couper" and "Copier" are disabled while
/// "Coller" and "Tout sélectionner" remain available.
pub fn text_edit_with_context_menu(
    ui: &mut Ui,
    text: &mut String,
    password: bool,
    configure: impl FnOnce(TextEdit<'_>) -> TextEdit<'_>,
) -> Response {
    let id = ui.next_auto_id();
    let prev_char_range = TextEditState::load(ui.ctx(), id).and_then(|s| s.cursor.char_range());

    let (secondary_pressed, secondary_only_down) = ui.input(|i| {
        (
            i.pointer.button_pressed(PointerButton::Secondary),
            i.pointer.secondary_down() && !i.pointer.primary_down(),
        )
    });

    let edit = configure(TextEdit::singleline(text).password(password).id(id));
    let mut output = edit.show(ui);

    let mut state_dirty = false;

    // egui 0.31 treats `pointer.any_pressed()` (including right-click) as a cursor-move click,
    // which collapses an active text selection right before the context menu opens.
    // Restore the previous non-empty selection on secondary press/hold so "Couper"/"Copier"
    // act on what the user had selected.
    if (secondary_pressed || secondary_only_down) && output.response.hovered() {
        if let Some(prev) = prev_char_range.filter(|r| r.primary != r.secondary) {
            output.state.cursor.set_char_range(Some(prev));
            state_dirty = true;
            ui.ctx().request_repaint();
        }
    }

    let clipboard_cache_id = clipboard_availability_id(id);
    if output.response.secondary_clicked() {
        let has_text = clipboard_has_text();
        ui.ctx()
            .data_mut(|d| d.insert_temp(clipboard_cache_id, has_text));
    }

    let mut mutated = false;
    let mut updated_range: Option<CCursorRange> = None;
    let mut focus_requested = false;

    let current_range = output.state.cursor.char_range();
    let has_selection = has_non_empty_selection(text, current_range);
    let can_cut_or_copy = !password && has_selection;
    let can_paste = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(clipboard_cache_id))
        .unwrap_or(true);
    let can_select_all = !text.is_empty();

    output.response.context_menu(|ui| {
        ui.set_min_width(170.0);

        if ui
            .add_enabled(
                can_cut_or_copy,
                Button::new("Couper").shortcut_text("Ctrl+X"),
            )
            .clicked()
        {
            if let Some((cut, next_range)) = cut_selected(text, current_range) {
                ui.ctx().copy_text(cut);
                updated_range = Some(next_range);
                mutated = true;
                focus_requested = true;
            }
            ui.close_menu();
        }

        if ui
            .add_enabled(
                can_cut_or_copy,
                Button::new("Copier").shortcut_text("Ctrl+C"),
            )
            .clicked()
        {
            let selected = selected_slice(text, current_range);
            if !selected.is_empty() {
                ui.ctx().copy_text(selected.to_owned());
            }
            focus_requested = true;
            ui.close_menu();
        }

        if ui
            .add_enabled(can_paste, Button::new("Coller").shortcut_text("Ctrl+V"))
            .clicked()
        {
            if let Some(pasted) = read_clipboard_text() {
                if let Some(next_range) = paste_text(text, current_range, &pasted) {
                    updated_range = Some(next_range);
                    mutated = true;
                }
            }
            focus_requested = true;
            ui.close_menu();
        }

        ui.separator();

        if ui
            .add_enabled(
                can_select_all,
                Button::new("Tout sélectionner").shortcut_text("Ctrl+A"),
            )
            .clicked()
        {
            updated_range = Some(select_all_range(text));
            focus_requested = true;
            ui.close_menu();
        }
    });

    if let Some(range) = updated_range {
        output.state.cursor.set_char_range(Some(range));
        state_dirty = true;
    }

    if state_dirty {
        output.state.store(ui.ctx(), id);
    }

    if focus_requested {
        ui.ctx().memory_mut(|m| m.request_focus(id));
    }

    if mutated {
        output.response.mark_changed();
    }

    output.response
}

fn clipboard_availability_id(widget_id: Id) -> Id {
    widget_id.with("context_menu_clipboard_has_text")
}

fn read_clipboard_text() -> Option<String> {
    arboard::Clipboard::new()
        .ok()
        .and_then(|mut cb| cb.get_text().ok())
}

fn clipboard_has_text() -> bool {
    match arboard::Clipboard::new().and_then(|mut cb| cb.get_text()) {
        Ok(text) => !text.replace(['\r', '\n'], "").is_empty(),
        Err(arboard::Error::ContentNotAvailable) => false,
        // If Windows temporarily locks the clipboard, keep "Coller" enabled so clicking can retry.
        Err(_) => true,
    }
}

fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(byte_idx, _)| byte_idx)
        .unwrap_or(s.len())
}

fn selected_char_bounds(text: &str, range: Option<CCursorRange>) -> (usize, usize) {
    let char_len = text.chars().count();
    match range {
        Some(r) => {
            let a = r.primary.index.min(char_len);
            let b = r.secondary.index.min(char_len);
            (a.min(b), a.max(b))
        }
        None => (char_len, char_len),
    }
}

fn has_non_empty_selection(text: &str, range: Option<CCursorRange>) -> bool {
    let (start, end) = selected_char_bounds(text, range);
    start < end
}

fn selected_slice(text: &str, range: Option<CCursorRange>) -> &str {
    let (start, end) = selected_char_bounds(text, range);
    let start_b = char_to_byte_idx(text, start);
    let end_b = char_to_byte_idx(text, end);
    &text[start_b..end_b]
}

fn cut_selected(text: &mut String, range: Option<CCursorRange>) -> Option<(String, CCursorRange)> {
    let (start, end) = selected_char_bounds(text, range);
    if start >= end {
        return None;
    }
    let start_b = char_to_byte_idx(text, start);
    let end_b = char_to_byte_idx(text, end);
    let removed: String = text.drain(start_b..end_b).collect();
    Some((removed, CCursorRange::one(CCursor::new(start))))
}

fn paste_text(text: &mut String, range: Option<CCursorRange>, raw_paste: &str) -> Option<CCursorRange> {
    let sanitized = raw_paste.replace(['\r', '\n'], "");
    if sanitized.is_empty() {
        return None;
    }
    let (start, end) = selected_char_bounds(text, range);
    let start_b = char_to_byte_idx(text, start);
    let end_b = char_to_byte_idx(text, end);
    text.replace_range(start_b..end_b, &sanitized);
    let new_pos = start + sanitized.chars().count();
    Some(CCursorRange::one(CCursor::new(new_pos)))
}

fn select_all_range(text: &str) -> CCursorRange {
    CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_into_empty_strips_newlines() {
        let mut s = String::new();
        let next = paste_text(&mut s, None, "http://host:8080/get.php?u=a&p=b\r\n");
        assert_eq!(s, "http://host:8080/get.php?u=a&p=b");
        assert_eq!(next, Some(CCursorRange::one(CCursor::new(s.chars().count()))));
    }

    #[test]
    fn paste_replaces_selection_with_unicode() {
        let mut s = "Chaîne française 📺".to_owned();
        // Select "française" (chars 7..16)
        let range = Some(CCursorRange::two(CCursor::new(7), CCursor::new(16)));
        assert_eq!(selected_slice(&s, range), "française");

        let next = paste_text(&mut s, range, "العربية");
        assert_eq!(s, "Chaîne العربية 📺");
        assert_eq!(next, Some(CCursorRange::one(CCursor::new(7 + 7))));
    }

    #[test]
    fn cut_removes_selected_slice_and_handles_reversed_range() {
        let mut s = "http://hote:8080/live".to_owned();
        // Reversed cursor range (dragging right-to-left)
        let range = Some(CCursorRange::two(CCursor::new(16), CCursor::new(7)));
        let (cut, next) = cut_selected(&mut s, range).expect("should cut");
        assert_eq!(cut, "hote:8080");
        assert_eq!(s, "http:///live");
        assert_eq!(next, CCursorRange::one(CCursor::new(7)));
    }

    #[test]
    fn cut_with_no_selection_is_noop() {
        let mut s = "hello".to_owned();
        assert!(cut_selected(&mut s, None).is_none());
        assert!(cut_selected(&mut s, Some(CCursorRange::one(CCursor::new(2)))).is_none());
        assert_eq!(s, "hello");
    }

    #[test]
    fn select_all_covers_unicode_char_count() {
        let s = "Séries été";
        let range = select_all_range(s);
        assert_eq!(selected_slice(s, Some(range)), s);
        assert!(has_non_empty_selection(s, Some(range)));
    }

    #[test]
    fn paste_only_newlines_is_noop() {
        let mut s = "abc".to_owned();
        assert!(paste_text(&mut s, None, "\r\n\n").is_none());
        assert_eq!(s, "abc");
    }

    #[test]
    fn right_click_preserves_selection_and_opens_context_menu() {
        let ctx = egui::Context::default();
        let mut text = "http://example.com".to_owned();
        let mut widget_rect = egui::Rect::NOTHING;
        let mut widget_id = Id::NULL;

        // Frame 1: initial layout
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let resp = text_edit_with_context_menu(ui, &mut text, false, |e| e);
                widget_rect = resp.rect;
                widget_id = resp.id;
            });
        });

        // Pre-set an active selection ("example": chars 7..14)
        let mut state = TextEditState::load(&ctx, widget_id).unwrap_or_default();
        let expected = CCursorRange::two(CCursor::new(7), CCursor::new(14));
        state.cursor.set_char_range(Some(expected));
        state.store(&ctx, widget_id);

        let center = widget_rect.center();

        // Frame 2: right mouse button pressed down over the text field
        let press_input = egui::RawInput {
            events: vec![
                egui::Event::PointerMoved(center),
                egui::Event::PointerButton {
                    pos: center,
                    button: PointerButton::Secondary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(press_input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                text_edit_with_context_menu(ui, &mut text, false, |e| e);
            });
        });

        let after_press = TextEditState::load(&ctx, widget_id)
            .and_then(|s| s.cursor.char_range());
        assert_eq!(
            after_press,
            Some(expected),
            "right-click press must not collapse existing selection"
        );

        // Frame 3: right mouse button released -> opens context menu
        let release_input = egui::RawInput {
            events: vec![
                egui::Event::PointerMoved(center),
                egui::Event::PointerButton {
                    pos: center,
                    button: PointerButton::Secondary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let mut menu_open = false;
        let _ = ctx.run(release_input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let resp = text_edit_with_context_menu(ui, &mut text, false, |e| e);
                menu_open = resp.context_menu_opened();
            });
        });

        assert!(menu_open, "right-click should open the context menu");
        let after_release = TextEditState::load(&ctx, widget_id)
            .and_then(|s| s.cursor.char_range());
        assert_eq!(
            after_release,
            Some(expected),
            "selection must still be intact when context menu is open"
        );
    }
}
