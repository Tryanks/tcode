use tcode_protocol::{
    MAX_STORED_OUTPUT_COLS, STORED_OUTPUT_ROWS,
    terminal::{TerminalDelta, TerminalExit, TerminalFrame, TerminalRow, TerminalRowUpdate},
};
use term::{GridEmulator, Projector};

use super::projection::same_row;

const TAIL_BYTES: usize = 512 * 1024;

pub fn render(output: &str, cols: u16) -> TerminalFrame {
    let cols = cols.min(MAX_STORED_OUTPUT_COLS);
    let (tail, dropped) = tail(output, TAIL_BYTES);
    let emulator =
        GridEmulator::with_scrollback(usize::from(cols), usize::from(STORED_OUTPUT_ROWS), 0);
    emulator.feed(&normalized(tail.as_bytes()));

    let snapshot = emulator.snapshot_since(0, 0);
    let mut projector = Projector::default();
    let mut visible = (0..snapshot.screen_lines)
        .map(|row| projector.visible_row(&snapshot, row))
        .collect::<Vec<_>>();
    while visible.last().is_some_and(|row| row.cells.is_empty()) {
        visible.pop();
    }

    TerminalFrame {
        cols: snapshot.cols as u16,
        rows: visible.len().min(u16::MAX as usize) as u16,
        styles: projector.into_styles(),
        visible,
        lines_evicted: dropped + snapshot.lines_evicted + snapshot.history_size as u64,
        ..TerminalFrame::default()
    }
}

pub fn delta(previous: &TerminalFrame, next: &TerminalFrame) -> TerminalDelta {
    let same =
        |held: &TerminalRow, row: &TerminalRow| same_row(held, &previous.styles, row, &next.styles);
    let scrolled = next
        .lines_evicted
        .checked_sub(previous.lines_evicted)
        .map_or(0, |rows| rows.min(previous.visible.len() as u64) as usize);
    let blank = TerminalRow::default();
    let rows_replaced = next
        .visible
        .iter()
        .enumerate()
        .filter(|(index, row)| {
            !same(
                previous.visible.get(index + scrolled).unwrap_or(&blank),
                row,
            )
        })
        .map(|(index, row)| TerminalRowUpdate {
            index: index.min(u16::MAX as usize) as u16,
            row: row.clone(),
        })
        .collect();
    let exit = (next.exited, next.exit_code) != (previous.exited, previous.exit_code);
    TerminalDelta {
        cols: next.cols,
        rows: next.rows,
        modes: next.modes,
        cursor: next.cursor,
        lines_evicted: next.lines_evicted,
        styles: next.styles.clone(),
        scrolled: scrolled.min(u16::MAX as usize) as u16,
        rows_replaced,
        history: None,
        title: (next.title != previous.title).then(|| next.title.clone()),
        working_directory: next
            .working_directory
            .clone()
            .filter(|_| next.working_directory != previous.working_directory),
        exit: exit.then_some(TerminalExit {
            exited: next.exited,
            code: next.exit_code,
        }),
        bell: false,
        clipboard: None,
    }
}

fn tail(output: &str, limit: usize) -> (&str, u64) {
    let start = output.ceil_char_boundary(output.len().saturating_sub(limit));
    let dropped = output.as_bytes()[..start]
        .iter()
        .filter(|&&byte| byte == b'\n')
        .count();
    (&output[start..], dropped as u64)
}

fn normalized(bytes: &[u8]) -> Vec<u8> {
    let mut previous_was_cr = false;
    let mut normalized = Vec::with_capacity(bytes.len());
    for &byte in bytes {
        if byte == b'\n' && !previous_was_cr {
            normalized.push(b'\r');
        }
        normalized.push(byte);
        previous_was_cr = byte == b'\r';
    }
    normalized
}

#[cfg(test)]
mod tests {
    use tcode_protocol::{STORED_OUTPUT_ROWS, terminal::TerminalRow};

    fn text(row: &TerminalRow) -> String {
        let text: String = row
            .cells
            .iter()
            .map(|cell| {
                if cell.text.is_empty() {
                    " "
                } else {
                    &cell.text
                }
            })
            .collect();
        text.trim_end().to_owned()
    }

    fn rows(frame: &tcode_protocol::terminal::TerminalFrame) -> Vec<String> {
        frame.visible.iter().map(text).collect()
    }

    fn lines(count: usize) -> String {
        (1..=count).map(|line| format!("line {line}\n")).collect()
    }

    #[test]
    fn a_frame_holds_an_outputs_last_rows_and_counts_the_rest() {
        let past_the_tail = 2 * super::TAIL_BYTES / "line 1\n".len();
        for count in [3, 300, past_the_tail] {
            let frame = super::render(&lines(count), 80);
            let rows = rows(&frame);
            assert!(rows.len() <= usize::from(STORED_OUTPUT_ROWS));
            assert_eq!(
                rows.last().map(String::as_str),
                Some(format!("line {count}").as_str())
            );
            assert_eq!(
                rows.first().map(String::as_str),
                Some(format!("line {}", frame.lines_evicted + 1).as_str()),
                "what comes before its rows is counted"
            );
            assert_eq!(rows.len() as u64 + frame.lines_evicted, count as u64);
            assert!(frame.history.is_empty());
        }
    }

    #[test]
    fn a_line_longer_than_the_tail_shows_its_end() {
        for ending in ["", "\n"] {
            let output = format!("{}END{ending}", "x".repeat(2 * super::TAIL_BYTES));
            let frame = super::render(&output, 80);
            let rows = rows(&frame);
            assert!(rows.len() <= usize::from(STORED_OUTPUT_ROWS));
            assert!(
                rows.last().is_some_and(|row| row.ends_with("xEND")),
                "the line's end: {:?}",
                rows.last()
            );
            assert!(frame.lines_evicted > 0);
        }
    }

    #[test]
    fn a_push_of_a_growing_output_sends_only_what_came_in() {
        for (before, after, replaced) in [
            (lines(3), lines(4), 1),
            (lines(40), lines(41), 1),
            (
                format!("{}10%\r", lines(40)),
                format!("{}20%\r", lines(40)),
                1,
            ),
            (lines(2_000), lines(2_002), 2),
        ] {
            let previous = super::render(&before, 80);
            let next = super::render(&after, 80);
            let delta = super::delta(&previous, &next);
            assert_eq!(delta.rows_replaced.len(), replaced);
            let mut held = previous;
            held.apply(&delta);
            assert_eq!(rows(&held), rows(&next));
            assert_eq!(held.lines_evicted, next.lines_evicted);
        }
    }
}
