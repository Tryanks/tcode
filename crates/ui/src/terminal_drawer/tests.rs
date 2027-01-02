use super::*;
use std::collections::HashMap;
use tcode_protocol::terminal::{TerminalCell, TerminalFrame, TerminalRow, TerminalStyle};

fn cell(ch: char, width: CellWidth) -> TerminalCell {
    TerminalCell {
        text: if ch == ' ' { String::new() } else { ch.into() },
        width,
        ..TerminalCell::default()
    }
}

fn palette() -> TerminalPalette {
    TerminalPalette {
        foreground: fuju::Color::hex(0xffffff),
        background: fuju::Color::hex(0x000000),
        selection: fuju::Color::hex(0x336699),
    }
}

fn model_with_styles(cells: Vec<TerminalCell>, styles: Vec<TerminalStyle>) -> TerminalModel {
    let mut model = TerminalModel::new(String::new());
    model.apply_frame(TerminalFrame {
        cols: cells.len() as u16,
        rows: 1,
        styles,
        visible: vec![TerminalRow {
            cells,
            wrapped: false,
        }],
        ..TerminalFrame::default()
    });
    model
}

#[test]
fn shell_quotes_paths() {
    for (raw, quoted) in [("/tmp/a b", "'/tmp/a b'"), ("a'b", "'a'\\''b'")] {
        assert_eq!(shell_quote(raw), quoted);
    }
}

#[test]
fn clipboard_shortcuts_are_platform_specific() {
    let mods = |platform, control, shift| fuju::Modifiers {
        meta: platform,
        ctrl: control,
        shift,
        ..Default::default()
    };
    for (key, mods, macos, expected) in [
        (
            "c",
            mods(true, false, false),
            true,
            Some(ClipboardShortcut::Copy),
        ),
        (
            "v",
            mods(true, false, false),
            true,
            Some(ClipboardShortcut::Paste),
        ),
        ("c", mods(false, true, true), true, None),
        ("c", mods(true, false, false), false, None),
        (
            "C",
            mods(false, true, true),
            false,
            Some(ClipboardShortcut::Copy),
        ),
        (
            "V",
            mods(false, true, true),
            false,
            Some(ClipboardShortcut::Paste),
        ),
        ("c", mods(false, true, false), false, None),
    ] {
        assert_eq!(terminal_clipboard_shortcut(key, mods, macos), expected);
    }
}

#[test]
fn terminal_paste_preparation_is_shared_by_clipboard_paths() {
    assert_eq!(prepare_terminal_paste("a\r\nb\nc", false), "a\rb\rc");
    assert_eq!(
        prepare_terminal_paste("a\x1bb", true),
        "\x1b[200~ab\x1b[201~"
    );
}

#[test]
fn grid_paint_preserves_column_boundaries_and_style() {
    let mut undercurl = cell('x', CellWidth::Narrow);
    undercurl.style = 1;
    let plain = vec![TerminalStyle::default()];
    for (state, expected, wavy) in [
        (
            model_with_styles(
                vec![
                    cell('a', CellWidth::Narrow),
                    cell('中', CellWidth::Wide),
                    cell(' ', CellWidth::Spacer),
                    cell('b', CellWidth::Narrow),
                    cell('文', CellWidth::Wide),
                    cell(' ', CellWidth::Spacer),
                    cell('c', CellWidth::Narrow),
                ],
                plain,
            ),
            vec![(0, "a中", 2), (3, "b文", 2), (6, "c", 1)],
            false,
        ),
        (
            model_with_styles(
                vec![undercurl],
                vec![
                    TerminalStyle::default(),
                    TerminalStyle {
                        flags: CellFlags::UNDERCURL.bits(),
                        ..TerminalStyle::default()
                    },
                ],
            ),
            vec![(0, "x", 1)],
            true,
        ),
    ] {
        let paint = layout_grid(&state, palette(), false, None, true, true);
        let boundaries: Vec<_> = paint.rows[0]
            .text_runs
            .iter()
            .map(|r| (r.start_col, r.text.as_ref(), r.cell_count))
            .collect();
        assert_eq!(boundaries, expected);
        assert!(paint.rows[0].selections.is_empty() && paint.rows[0].backgrounds.is_empty());
        for run in &paint.rows[0].text_runs {
            assert_eq!(
                (run.style.underline, run.style.underline_wavy),
                (wavy, wavy)
            );
        }
    }
}

#[test]
fn an_underline_includes_both_columns_of_the_last_wide_character() {
    let state = model_with_styles(
        vec![
            cell('a', CellWidth::Narrow),
            cell('中', CellWidth::Wide),
            cell(' ', CellWidth::Spacer),
            cell('b', CellWidth::Narrow),
        ],
        vec![TerminalStyle {
            flags: CellFlags::UNDERLINE.bits(),
            ..Default::default()
        }],
    );
    let mut app = fuju::App::new(|ui| {
        ui.element(TerminalRows {
            grid: CellGrid {
                width: 8.,
                height: 18.,
                palette: palette(),
            },
            data: layout_grid(&state, palette(), false, None, false, false),
            cursor: false,
            preedit: None,
        })
        .size(32., 18.);
    });
    let scene = app.scene();
    let mut lines = Vec::new();
    let mut text = Vec::new();
    for draw in &scene.items {
        match &draw.paint {
            fuju::Paint::Text {
                origin,
                text: glyphs,
                ..
            } => text.push((origin.x, glyphs.as_ref())),
            fuju::Paint::Quad { rect, .. } if rect.height == 1. => {
                lines.push((rect.x, rect.right()))
            }
            _ => {}
        }
    }
    assert_eq!(text, [(0., "a中"), (24., "b")]);
    assert_eq!(lines, [(0., 24.), (24., 32.)]);
}

#[test]
fn cached_grid_paint_follows_rows_the_screen_scrolls() {
    let row = |ch| TerminalRow {
        cells: vec![cell(ch, CellWidth::Narrow)],
        wrapped: false,
    };
    let mut state = TerminalModel::new(String::new());
    state.apply_frame(TerminalFrame {
        cols: 1,
        rows: 3,
        styles: vec![TerminalStyle::default()],
        visible: vec![row('a'), row('b'), row('c')],
        ..TerminalFrame::default()
    });
    let mut caches = HashMap::new();
    let text = |paint: &GridPaintData| -> Vec<String> {
        paint
            .rows
            .iter()
            .map(|r| r.text_runs.iter().map(|t| t.text.to_string()).collect())
            .collect()
    };
    let first = layout_grid_cached(&mut caches, 7, &state, palette(), None, None, true, true);
    assert_eq!(text(&first), ["a", "b", "c"]);

    state.clear_damage();
    state.apply_delta(&tcode_protocol::terminal::TerminalDelta {
        cols: 1,
        rows: 3,
        styles: vec![TerminalStyle::default()],
        scrolled: 1,
        rows_replaced: vec![tcode_protocol::terminal::TerminalRowUpdate {
            index: 2,
            row: row('d'),
        }],
        history: Some(tcode_protocol::terminal::TerminalHistoryUpdate::Appended(
            vec![row('a')],
        )),
        ..Default::default()
    });
    let scrolled = layout_grid_cached(&mut caches, 7, &state, palette(), None, None, true, true);
    assert_eq!(text(&scrolled), ["b", "c", "d"]);
}
