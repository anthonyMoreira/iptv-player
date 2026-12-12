use unicode_bidi::BidiInfo;

/// Shapes Arabic contextual letter forms (Presentation Forms-B + Lam-Alef ligatures)
/// and reorders RTL text into visual display order so `egui` (`ab_glyph`) renders Arabic
/// cleanly connected and right-to-left. Pure LTR/Cyrillic strings pass through untouched.
pub fn display_bidi(input: &str) -> String {
    if !contains_rtl_char(input) {
        return input.to_string();
    }

    let shaped = shape_arabic(input);
    let bidi = BidiInfo::new(&shaped, None);
    let mut out = String::with_capacity(shaped.len());
    for (idx, para) in bidi.paragraphs.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let line = para.range.clone();
        let reordered = bidi.reorder_line(para, line);
        out.push_str(&reordered);
    }
    out
}

pub fn contains_rtl_char(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c as u32,
            0x0590..=0x05FF
                | 0x0600..=0x06FF
                | 0x0750..=0x077F
                | 0x08A0..=0x08FF
                | 0xFB50..=0xFDFF
                | 0xFE70..=0xFEFF
        )
    })
}

/// Arabic Presentation Forms-B entry: (isolated, final, initial, medial).
/// If `initial == 0`, the letter only connects to the previous (right) letter.
fn arabic_forms(c: char) -> Option<(u32, u32, u32, u32)> {
    Some(match c {
        '\u{0621}' => (0xFE80, 0xFE80, 0, 0),          // HAMZA
        '\u{0622}' => (0xFE81, 0xFE82, 0, 0),          // ALEF WITH MADDA
        '\u{0623}' => (0xFE83, 0xFE84, 0, 0),          // ALEF WITH HAMZA ABOVE
        '\u{0624}' => (0xFE85, 0xFE86, 0, 0),          // WAW WITH HAMZA
        '\u{0625}' => (0xFE87, 0xFE88, 0, 0),          // ALEF WITH HAMZA BELOW
        '\u{0626}' => (0xFE89, 0xFE8A, 0xFE8B, 0xFE8C), // YEH WITH HAMZA
        '\u{0627}' => (0xFE8D, 0xFE8E, 0, 0),          // ALEF
        '\u{0628}' => (0xFE8F, 0xFE90, 0xFE91, 0xFE92), // BEH
        '\u{0629}' => (0xFE93, 0xFE94, 0, 0),          // TEH MARBUTA
        '\u{062A}' => (0xFE95, 0xFE96, 0xFE97, 0xFE98), // TEH
        '\u{062B}' => (0xFE99, 0xFE9A, 0xFE9B, 0xFE9C), // THEH
        '\u{062C}' => (0xFE9D, 0xFE9E, 0xFE9F, 0xFEA0), // JEEM
        '\u{062D}' => (0xFEA1, 0xFEA2, 0xFEA3, 0xFEA4), // HAH
        '\u{062E}' => (0xFEA5, 0xFEA6, 0xFEA7, 0xFEA8), // KHAH
        '\u{062F}' => (0xFEA9, 0xFEAA, 0, 0),          // DAL
        '\u{0630}' => (0xFEAB, 0xFEAC, 0, 0),          // THAL
        '\u{0631}' => (0xFEAD, 0xFEAE, 0, 0),          // REH
        '\u{0632}' => (0xFEAF, 0xFEB0, 0, 0),          // ZAIN
        '\u{0633}' => (0xFEB1, 0xFEB2, 0xFEB3, 0xFEB4), // SEEN
        '\u{0634}' => (0xFEB5, 0xFEB6, 0xFEB7, 0xFEB8), // SHEEN
        '\u{0635}' => (0xFEB9, 0xFEBA, 0xFEBB, 0xFEBC), // SAD
        '\u{0636}' => (0xFEBD, 0xFEBE, 0xFEBF, 0xFEC0), // DAD
        '\u{0637}' => (0xFEC1, 0xFEC2, 0xFEC3, 0xFEC4), // TAH
        '\u{0638}' => (0xFEC5, 0xFEC6, 0xFEC7, 0xFEC8), // ZAH
        '\u{0639}' => (0xFEC9, 0xFECA, 0xFECB, 0xFECC), // AIN
        '\u{063A}' => (0xFECD, 0xFECE, 0xFECF, 0xFED0), // GHAIN
        '\u{0640}' => (0x0640, 0x0640, 0x0640, 0x0640), // TATWEEL
        '\u{0641}' => (0xFED1, 0xFED2, 0xFED3, 0xFED4), // FEH
        '\u{0642}' => (0xFED5, 0xFED6, 0xFED7, 0xFED8), // QAF
        '\u{0643}' => (0xFED9, 0xFEDA, 0xFEDB, 0xFEDC), // KAF
        '\u{0644}' => (0xFEDD, 0xFEDE, 0xFEDF, 0xFEE0), // LAM
        '\u{0645}' => (0xFEE1, 0xFEE2, 0xFEE3, 0xFEE4), // MEEM
        '\u{0646}' => (0xFEE5, 0xFEE6, 0xFEE7, 0xFEE8), // NOON
        '\u{0647}' => (0xFEE9, 0xFEEA, 0xFEEB, 0xFEEC), // HEH
        '\u{0648}' => (0xFEED, 0xFEEE, 0, 0),          // WAW
        '\u{0649}' => (0xFEEF, 0xFEF0, 0, 0),          // ALEF MAKSURA
        '\u{064A}' => (0xFEF1, 0xFEF2, 0xFEF3, 0xFEF4), // YEH
        _ => return None,
    })
}

fn connects_left(c: char) -> bool {
    arabic_forms(c).map(|(_, _, init, _)| init != 0).unwrap_or(false)
}

fn connects_right(c: char) -> bool {
    c != '\u{0621}' && arabic_forms(c).is_some()
}

fn is_arabic_diacritic(c: char) -> bool {
    matches!(c as u32, 0x064B..=0x065F | 0x0670)
}

fn lam_alef_ligature(alef: char, prev_connects: bool) -> Option<char> {
    let code = match (alef, prev_connects) {
        ('\u{0622}', false) => 0xFEF5,
        ('\u{0622}', true) => 0xFEF6,
        ('\u{0623}', false) => 0xFEF7,
        ('\u{0623}', true) => 0xFEF8,
        ('\u{0625}', false) => 0xFEF9,
        ('\u{0625}', true) => 0xFEFA,
        ('\u{0627}', false) => 0xFEFB,
        ('\u{0627}', true) => 0xFEFC,
        _ => return None,
    };
    char::from_u32(code)
}

fn shape_arabic(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len() * 2);
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        if is_arabic_diacritic(c) {
            out.push(c);
            i += 1;
            continue;
        }

        let Some((iso, fin, init, med)) = arabic_forms(c) else {
            out.push(c);
            i += 1;
            continue;
        };

        // Find previous non-diacritic character
        let prev = chars[..i]
            .iter()
            .rev()
            .copied()
            .find(|&ch| !is_arabic_diacritic(ch));
        let prev_joins = prev.map(connects_left).unwrap_or(false);

        // Handle mandatory Lam + Alef ligature
        if c == '\u{0644}' {
            if let Some(next_idx) = ((i + 1)..chars.len()).find(|&j| !is_arabic_diacritic(chars[j])) {
                if let Some(lig) = lam_alef_ligature(chars[next_idx], prev_joins) {
                    out.push(lig);
                    i = next_idx + 1;
                    continue;
                }
            }
        }

        // Find next non-diacritic character
        let next = chars[(i + 1)..]
            .iter()
            .copied()
            .find(|&ch| !is_arabic_diacritic(ch));
        let next_joins = init != 0 && next.map(connects_right).unwrap_or(false);

        let shaped_code = match (prev_joins && connects_right(c), next_joins) {
            (true, true) => med,
            (true, false) => fin,
            (false, true) => init,
            (false, false) => iso,
        };
        if let Some(ch) = char::from_u32(shaped_code) {
            out.push(ch);
        } else {
            out.push(c);
        }
        i += 1;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_ltr_and_cyrillic_unchanged() {
        assert_eq!(display_bidi("Bein Sports News HD"), "Bein Sports News HD");
        assert_eq!(display_bidi("ТНТ MUSIC HD"), "ТНТ MUSIC HD");
    }

    #[test]
    fn shapes_and_reorders_arabic_rtl_text() {
        let input = "قسمة العدل";
        assert!(contains_rtl_char(input));
        let visual = display_bidi(input);
        assert_ne!(visual, input);
        // Should contain Presentation Forms-B glyphs (joined Arabic)
        assert!(visual.chars().any(|c| (0xFE80..=0xFEFC).contains(&(c as u32))));
    }
}
