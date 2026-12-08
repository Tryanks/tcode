use std::path::PathBuf;

pub mod mappings;

pub const MAX_TERMINAL_CELLS: u16 = 1000;
pub const DEFAULT_TERMINAL_HEIGHT: f32 = 240.;

bitflags::bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct TerminalMode: u32 {
        const SHOW_CURSOR             = 1;
        const APP_CURSOR              = 1 << 1;
        const APP_KEYPAD              = 1 << 2;
        const MOUSE_REPORT_CLICK      = 1 << 3;
        const BRACKETED_PASTE         = 1 << 4;
        const SGR_MOUSE               = 1 << 5;
        const MOUSE_MOTION            = 1 << 6;
        const LINE_WRAP               = 1 << 7;
        const LINE_FEED_NEW_LINE      = 1 << 8;
        const ORIGIN                  = 1 << 9;
        const INSERT                  = 1 << 10;
        const FOCUS_IN_OUT            = 1 << 11;
        const ALT_SCREEN              = 1 << 12;
        const MOUSE_DRAG              = 1 << 13;
        const UTF8_MOUSE              = 1 << 14;
        const ALTERNATE_SCROLL        = 1 << 15;
        const VI                      = 1 << 16;
        const URGENCY_HINTS           = 1 << 17;
        const DISAMBIGUATE_ESC_CODES  = 1 << 18;
        const REPORT_EVENT_TYPES      = 1 << 19;
        const REPORT_ALTERNATE_KEYS   = 1 << 20;
        const REPORT_ALL_KEYS_AS_ESC  = 1 << 21;
        const REPORT_ASSOCIATED_TEXT  = 1 << 22;
        const MOUSE_REPORT_X10        = 1 << 23;
        const GRAPHEME_CLUSTER        = 1 << 24;
        const MOUSE_MODE = Self::MOUSE_REPORT_CLICK.bits()
                         | Self::MOUSE_MOTION.bits()
                         | Self::MOUSE_DRAG.bits()
                         | Self::MOUSE_REPORT_X10.bits();
    }
}

bitflags::bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct KeyboardModes: u8 {
        const DISAMBIGUATE_ESC_CODES  = 0b0000_0001;
        const REPORT_EVENT_TYPES      = 0b0000_0010;
        const REPORT_ALTERNATE_KEYS   = 0b0000_0100;
        const REPORT_ALL_KEYS_AS_ESC  = 0b0000_1000;
        const REPORT_ASSOCIATED_TEXT  = 0b0001_0000;
    }
}

impl KeyboardModes {
    pub const NO_MODE: Self = Self::empty();
}

crate::wire::wire_types! {
    pub struct TerminalModes @copy @default { pub mode: u32, pub keyboard: u8, ? pub modify_other_keys: u8 }
    pub enum CursorShape @copy @default @snake { #[default] Block, Underline, Beam, Hidden }
    pub struct TerminalCursor @copy { pub row: u16, pub col: u16, ~ pub shape: CursorShape, ! pub blinking: bool }
    pub enum TerminalColor @copy @hash @tagged { Foreground, Background, Cursor, Indexed(u8), Rgb { r: u8, g: u8, b: u8 } }
}

impl TerminalModes {
    pub fn mode(&self) -> TerminalMode {
        TerminalMode::from_bits_truncate(self.mode)
    }

    pub fn keyboard(&self) -> KeyboardModes {
        KeyboardModes::from_bits_truncate(self.keyboard)
    }
}

bitflags::bitflags! {
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
    pub struct CellFlags: u16 {
        const INVERSE          = 1 << 0;
        const BOLD             = 1 << 1;
        const ITALIC           = 1 << 2;
        const DIM              = 1 << 3;
        const HIDDEN           = 1 << 4;
        const STRIKEOUT        = 1 << 5;
        const UNDERLINE        = 1 << 6;
        const DOUBLE_UNDERLINE = 1 << 7;
        const UNDERCURL        = 1 << 8;
        const DOTTED_UNDERLINE = 1 << 9;
        const DASHED_UNDERLINE = 1 << 10;
        const ALL_UNDERLINES   = Self::UNDERLINE.bits()
                               | Self::DOUBLE_UNDERLINE.bits()
                               | Self::UNDERCURL.bits()
                               | Self::DOTTED_UNDERLINE.bits()
                               | Self::DASHED_UNDERLINE.bits();
    }
}

crate::wire::wire_types! {
    pub struct TerminalStyle @copy @hash { pub fg: TerminalColor, pub bg: TerminalColor, ? pub underline_color: TerminalColor, ~ pub flags: u16 }
    pub enum CellWidth @copy @default @snake { #[default] Narrow, Wide, Spacer }
    pub struct TerminalLink { pub uri: String, ? pub id: String }
    pub struct TerminalCell @default { ~ pub text: String, ~ pub width: CellWidth, ~ pub style: u16, ? pub link: TerminalLink }
    pub struct TerminalRow @default { * pub cells: TerminalCell, ! pub wrapped: bool }
    pub struct TerminalRowUpdate { pub index: u16, pub row: TerminalRow }
    pub enum TerminalHistoryUpdate @tagged { Appended(Vec<TerminalRow>), Replaced(Vec<TerminalRow>) }
    pub struct TerminalExit @copy { pub exited: bool, ? pub code: i32 }
    pub struct TerminalClipboard { ! pub selection: bool, pub text: String }
    pub struct TerminalFrame @default {
        pub cols: u16, pub rows: u16, pub modes: TerminalModes, ? pub cursor: TerminalCursor,
        pub styles: Vec<TerminalStyle>, pub visible: Vec<TerminalRow>, * pub history: TerminalRow,
        ~ pub lines_evicted: u64, pub title: String, ? pub working_directory: PathBuf,
        ! pub exited: bool, ? pub exit_code: i32,
    }
    pub struct TerminalDelta @default {
        pub cols: u16, pub rows: u16, pub modes: TerminalModes, ? pub cursor: TerminalCursor,
        ~ pub lines_evicted: u64, * pub styles: TerminalStyle, ~ pub scrolled: u16,
        * pub rows_replaced: TerminalRowUpdate, ? pub history: TerminalHistoryUpdate,
        ? pub title: String, ? pub working_directory: PathBuf, ? pub exit: TerminalExit,
        ! pub bell: bool, ? pub clipboard: TerminalClipboard,
    }
}

impl Default for TerminalStyle {
    fn default() -> Self {
        Self {
            fg: TerminalColor::Foreground,
            bg: TerminalColor::Background,
            underline_color: None,
            flags: 0,
        }
    }
}

impl TerminalStyle {
    pub fn flags(&self) -> CellFlags {
        CellFlags::from_bits_truncate(self.flags)
    }
}

pub const HISTORY_LIMIT: usize = 1000;

impl TerminalFrame {
    pub fn apply(&mut self, delta: &TerminalDelta) {
        self.cols = delta.cols;
        self.rows = delta.rows;
        self.modes = delta.modes;
        self.cursor = delta.cursor;
        self.lines_evicted = delta.lines_evicted;
        let styles = remap_styles(&mut self.styles, &delta.styles);
        self.visible.drain(..usize::from(delta.scrolled));
        self.visible
            .resize_with(usize::from(delta.rows), Default::default);
        for update in &delta.rows_replaced {
            self.visible[usize::from(update.index)] = restyle_row(update.row.clone(), &styles);
        }
        match &delta.history {
            Some(TerminalHistoryUpdate::Appended(rows)) => {
                self.history
                    .extend(rows.iter().map(|row| restyle_row(row.clone(), &styles)));
                let overflow = self.history.len().saturating_sub(HISTORY_LIMIT);
                self.history.drain(..overflow);
            }
            Some(TerminalHistoryUpdate::Replaced(rows)) => {
                self.history = rows
                    .iter()
                    .map(|row| restyle_row(row.clone(), &styles))
                    .collect();
            }
            None => {}
        }
        if let Some(title) = &delta.title {
            self.title = title.clone();
        }
        if let Some(cwd) = &delta.working_directory {
            self.working_directory = Some(cwd.clone());
        }
        if let Some(exit) = delta.exit {
            self.exited = exit.exited;
            self.exit_code = exit.code;
        }
    }

    pub fn style(&self, cell: &TerminalCell) -> TerminalStyle {
        self.styles[usize::from(cell.style)]
    }
}

fn remap_styles(table: &mut Vec<TerminalStyle>, local: &[TerminalStyle]) -> Vec<u16> {
    if table.is_empty() {
        table.push(TerminalStyle::default());
    }
    local
        .iter()
        .map(
            |style| match table.iter().position(|existing| existing == style) {
                Some(index) => index as u16,
                None => {
                    table.push(*style);
                    (table.len() - 1) as u16
                }
            },
        )
        .collect()
}

fn restyle_row(mut row: TerminalRow, styles: &[u16]) -> TerminalRow {
    for cell in &mut row.cells {
        cell.style = styles[usize::from(cell.style)];
    }
    row
}
