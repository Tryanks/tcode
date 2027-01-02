use super::*;
use fuju::{Canvas, Element, Font, Path, Size};

#[derive(Clone, Copy)]
pub(crate) struct CellGrid {
    pub width: f32,
    pub height: f32,
    pub palette: TerminalPalette,
}

impl CellGrid {
    pub(super) fn rect(self, row: usize, col: usize, cells: usize) -> Rect {
        Rect::new(
            col as f32 * self.width,
            row as f32 * self.height,
            cells as f32 * self.width,
            self.height,
        )
    }
    fn background(self, canvas: &mut Canvas, row: usize, bg: &BackgroundRect) {
        canvas.fill(self.rect(row, bg.start_col, bg.cell_count), bg.color, 0.);
    }

    fn cursor(self, canvas: &mut Canvas, cursor: CursorPaint) {
        let r = self.rect(cursor.row, cursor.start_col, cursor.cell_count);
        match (cursor.focused, cursor.shape) {
            (_, CursorShape::Hidden) => {}
            (false, _) => canvas.draw(fuju::Paint::Quad {
                rect: r,
                color: Color::TRANSPARENT,
                radius: 0.,
                border: 1.,
                border_color: cursor.color,
            }),
            (_, CursorShape::Beam) => canvas.fill(Rect { width: 2., ..r }, cursor.color, 0.),
            (_, CursorShape::Underline) => canvas.fill(
                Rect {
                    y: r.bottom() - 2.,
                    height: 2.,
                    ..r
                },
                cursor.color,
                0.,
            ),
            (_, CursorShape::Block) => canvas.fill(r, cursor.color, 0.),
        }
    }

    fn run(
        self,
        canvas: &mut Canvas,
        row: usize,
        run: &BatchedTextRun,
        font: &Font,
        baseline: f32,
    ) {
        let style = run.style;
        let color = terminal_color(if style.cursor { style.bg } else { style.fg }, self.palette);
        let columns = run.cell_count + usize::from(run.wide_tail);
        let rect = self.rect(row, run.start_col, columns);
        let font = Font {
            italic: style.italic,
            weight: if style.bold { 700 } else { 400 },
            ..font.clone()
        };
        canvas.text(
            Point::new(rect.x, rect.y + baseline),
            run.text.clone(),
            font,
            color,
        );
        if !style.underline {
            return;
        }
        let y = (rect.y + baseline + 2.).min(rect.bottom() - 1.);
        if style.underline_wavy {
            let mut wave = Path::new();
            wave.move_to(Point::new(rect.x, y));
            let mut x = rect.x;
            let mut rise = 1.;
            while x < rect.right() {
                x = (x + 2.).min(rect.right());
                wave.line_to(Point::new(x, y + rise));
                rise = -rise;
            }
            canvas.path(wave, color, 1.);
        } else {
            canvas.fill(Rect::new(rect.x, y, rect.width, 1.), color, 0.);
        }
    }

    fn preedit(
        self,
        canvas: &mut Canvas,
        cursor: CursorPaint,
        text: &str,
        font: Font,
        baseline: f32,
    ) {
        let rect = self.rect(cursor.row, cursor.start_col, cursor.cell_count);
        let width = (canvas.fonts.measure(text, &font).width / self.width)
            .ceil()
            .max(1.)
            * self.width;
        let rect = Rect {
            x: rect.x.min(canvas.size.width - width).max(0.),
            width,
            ..rect
        };
        canvas.fill(rect, self.palette.background, 0.);
        canvas.text(
            Point::new(rect.x, rect.y + baseline),
            text,
            font,
            self.palette.foreground,
        );
        canvas.fill(
            Rect::new(rect.x, rect.bottom() - 1., width, 1.),
            self.palette.foreground,
            0.,
        );
    }
}

pub(crate) struct TerminalRows {
    pub grid: CellGrid,
    pub data: GridPaintData,
    pub cursor: bool,
    pub preedit: Option<String>,
}

impl Element for TerminalRows {
    fn measure(&mut self, limits: fuju::Limits, _: &dyn fuju::TextSystem) -> Size {
        limits.constrain(Size::new(
            0.,
            self.data.rows.len() as f32 * self.grid.height,
        ))
    }

    fn paint(&self, canvas: &mut Canvas) {
        let grid = self.grid;
        let font = terminal_font();
        let metrics = canvas.fonts.measure("M", &font);
        let baseline = (grid.height + metrics.ascent - metrics.descent) / 2.;
        for (i, row) in self.data.rows.iter().enumerate() {
            for bg in row.backgrounds.iter().chain(&row.selections) {
                grid.background(canvas, i, bg);
            }
        }
        let cursor = self.data.cursor.filter(|_| self.cursor);
        if let Some(cursor) = cursor.filter(|c| c.visible)
            && self.preedit.is_none()
        {
            grid.cursor(canvas, cursor);
        }
        for (i, row) in self.data.rows.iter().enumerate() {
            for run in &row.text_runs {
                grid.run(canvas, i, run, &font, baseline);
            }
        }
        if let Some(cursor) = cursor
            && let Some(text) = self.preedit.as_deref()
        {
            grid.preedit(canvas, cursor, text, font, baseline);
        }
    }
}

pub(crate) fn layout_grid(
    state: &TerminalModel,
    palette: TerminalPalette,
    composing: bool,
    hovered_link: Option<&HyperlinkMatch>,
    focused: bool,
    blink_phase: bool,
) -> GridPaintData {
    layout_grid_cached(
        &mut HashMap::new(),
        0,
        state,
        palette,
        composing.then_some(""),
        hovered_link,
        focused,
        blink_phase,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn layout_grid_cached(
    caches: &mut HashMap<u64, TerminalGridCache>,
    terminal_id: u64,
    state: &TerminalModel,
    palette: TerminalPalette,
    marked_text: Option<&str>,
    hovered_link: Option<&HyperlinkMatch>,
    focused: bool,
    blink_phase: bool,
) -> GridPaintData {
    let composing = marked_text.is_some();
    let cursor = layout_cursor(state, palette);
    let cursor_cell = cursor.map(|cursor| (cursor.row, cursor.start_col));
    let grid_key = GridCacheKey {
        cols: state.cols(),
        screen_lines: state.rows(),
        display_offset: state.display_offset(),
        palette,
    };
    let cache = caches
        .entry(terminal_id)
        .or_insert_with(|| TerminalGridCache {
            key: grid_key,
            rows: vec![None; state.rows()],
        });
    if cache.key != grid_key || state.fully_damaged() {
        cache.key = grid_key;
        cache.rows = vec![None; state.rows()];
    } else {
        let scrolled = state.scrolled_rows().min(cache.rows.len());
        cache.rows.drain(..scrolled);
        cache.rows.resize(state.rows(), None);
    }

    let mut rows = Vec::with_capacity(state.rows());
    for (row, cached_row) in cache.rows.iter_mut().enumerate() {
        let row_key = row_layout_key(
            state,
            row,
            cursor_cell,
            marked_text,
            hovered_link,
            focused,
            blink_phase,
        );
        let clean = !state.row_damaged(row);
        let cached = cached_row
            .as_ref()
            .filter(|cached| clean && cached.key == row_key)
            .map(|cached| cached.paint.clone());
        let row_paint = cached.unwrap_or_else(|| {
            let paint = Rc::new(layout_row(
                state,
                row,
                palette,
                composing,
                hovered_link,
                focused,
                blink_phase,
                cursor_cell,
            ));
            *cached_row = Some(CachedRowLayout {
                key: row_key,
                paint: paint.clone(),
            });
            paint
        });
        rows.push(row_paint);
    }

    GridPaintData {
        rows,
        cursor: cursor.map(|mut cursor| {
            cursor.focused = focused;
            cursor.visible &= !composing && (!state.cursor_blinking() || blink_phase);
            cursor
        }),
    }
}

pub(super) fn row_layout_key(
    state: &TerminalModel,
    row: usize,
    cursor_cell: Option<(usize, usize)>,
    marked_text: Option<&str>,
    hovered_link: Option<&HyperlinkMatch>,
    focused: bool,
    blink_phase: bool,
) -> RowLayoutKey {
    let mut selected = (0..state.cols()).filter(|col| state.is_selected(row, *col));
    let selection = selected
        .next()
        .map(|first| (first, selected.next_back().unwrap_or(first)));
    let hovered_link = hovered_link
        .filter(|link| row >= link.start.0 && row <= link.end.0)
        .map(|link| (link.start, link.end));
    let cursor = cursor_cell
        .filter(|(cursor_row, _)| *cursor_row == row)
        .map(|position| CursorRowKey {
            position,
            shape: state.cursor_shape(),
            blinking: state.cursor_blinking(),
            marked_text: marked_text.map(str::to_owned),
            focused,
            blink_phase,
        });
    RowLayoutKey {
        selection,
        hovered_link,
        cursor,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn layout_row(
    state: &TerminalModel,
    row: usize,
    palette: TerminalPalette,
    composing: bool,
    hovered_link: Option<&HyperlinkMatch>,
    focused: bool,
    blink_phase: bool,
    cursor_cell: Option<(usize, usize)>,
) -> RowPaintData {
    let mut paint = RowPaintData::default();
    let mut runs: Vec<(usize, String, usize, GridTextStyle)> = Vec::new();
    let mut previous_cell_had_extras = false;
    for col in 0..state.cols() {
        let Some(cell) = state.cell(row, col) else {
            break;
        };
        let style = state.style(cell);
        let flags = style.flags();
        let selected = state.is_selected(row, col);
        let (fg, bg) = cell_colors(style.fg, style.bg, flags);

        let background = if bg == TerminalColor::Background {
            None
        } else {
            Some(terminal_color(bg, palette))
        };
        if let Some(color) = background {
            push_background(&mut paint.backgrounds, col, color);
        }
        if selected {
            push_background(&mut paint.selections, col, palette.selection);
        }

        if cell.width == CellWidth::Spacer {
            continue;
        }

        let blank = cell.text.is_empty();
        if blank && previous_cell_had_extras {
            previous_cell_had_extras = false;
            continue;
        }
        previous_cell_had_extras = cell.text.chars().nth(1).is_some();

        let underline = flags.intersects(CellFlags::ALL_UNDERLINES);
        if blank && !underline {
            continue;
        }

        let cursor_visible = !composing
            && !selected
            && cursor_cell == Some((row, col))
            && focused
            && state.cursor_shape() == CursorShape::Block
            && (!state.cursor_blinking() || blink_phase);
        let hyperlink_hovered =
            hovered_link.is_some_and(|link| (row, col) >= link.start && (row, col) <= link.end);
        let text = if blank { " " } else { cell.text.as_str() };
        let style = GridTextStyle {
            fg,
            bg,
            bold: flags.contains(CellFlags::BOLD),
            italic: flags.contains(CellFlags::ITALIC),
            underline: underline || hyperlink_hovered,
            underline_wavy: flags.contains(CellFlags::UNDERCURL),
            selected,
            cursor: cursor_visible,
        };

        if let Some((start_col, run_text, cell_count, run_style)) = runs.last_mut()
            && *start_col + *cell_count == col
            && *run_style == style
        {
            run_text.push_str(text);
            *cell_count += 1;
        } else {
            runs.push((col, text.to_owned(), 1, style));
        }
    }
    paint.text_runs = runs
        .into_iter()
        .map(|(start_col, text, cell_count, style)| BatchedTextRun {
            start_col,
            text: text.into(),
            cell_count,
            wide_tail: state
                .cell(row, start_col + cell_count - 1)
                .is_some_and(|cell| cell.width == CellWidth::Wide),
            style,
        })
        .collect();
    paint
}

pub(super) fn push_background(backgrounds: &mut Vec<BackgroundRect>, col: usize, color: Color) {
    if let Some(previous) = backgrounds.last_mut()
        && previous.start_col + previous.cell_count == col
        && previous.color == color
    {
        previous.cell_count += 1;
    } else {
        backgrounds.push(BackgroundRect {
            start_col: col,
            cell_count: 1,
            color,
        });
    }
}

pub(super) fn cell_colors(
    foreground: TerminalColor,
    background: TerminalColor,
    flags: CellFlags,
) -> (TerminalColor, TerminalColor) {
    let (mut fg, mut bg) = (foreground, background);
    if flags.contains(CellFlags::INVERSE) {
        std::mem::swap(&mut fg, &mut bg);
    }
    (fg, bg)
}

pub(super) fn layout_cursor(
    state: &TerminalModel,
    palette: TerminalPalette,
) -> Option<CursorPaint> {
    let (row, col) = state.cursor()?;
    let cell = state.cell(row, col)?;
    let (start_col, cell_count, color_col) = if cell.width == CellWidth::Spacer && col > 0 {
        (col - 1, 2, col - 1)
    } else if cell.width == CellWidth::Wide {
        (col, 2, col)
    } else {
        (col, 1, col)
    };
    let style = state.style(state.cell(row, color_col)?);
    let (fg, _) = cell_colors(style.fg, style.bg, style.flags());
    Some(CursorPaint {
        row,
        start_col,
        cell_count,
        color: terminal_color(fg, palette).opacity(0.72),
        visible: !state.is_selected(row, color_col),
        shape: state.cursor_shape(),
        focused: true,
    })
}
