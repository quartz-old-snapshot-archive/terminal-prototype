#![no_std]
//! Terminal viewport shared by the graphical preview and Terminal gem.
//! Handle the control sequences emitted by quartz::Screen, even across frames.

#[derive(Clone, Copy)]
pub struct Screen {
    pub cells: [[u8; 80]; 25],
    pub col: usize,
    pub row: usize,
    pub cursor: bool,
    pub app: u8,
    pub roles: [u8; 25],
    pub icons: [u8; 25],
    pub settings: u8,
}

pub const EMPTY: Screen = Screen {
    cells: [[32; 80]; 25],
    col: 0,
    row: 0,
    cursor: true,
    app: 0,
    roles: [0; 25],
    icons: [0; 25],
    settings: 0,
};

pub struct Terminal {
    pub screen: Screen,
    saved: Option<Screen>,
    pub cols: usize,
    pub rows: usize,
    history: [[u8; 80]; 128],
    next: usize,
    retained: usize,
    offset: usize,
    declared: bool,
    escape: [u8; 16],
    len: usize,
}

impl Terminal {
    pub fn new(cols: usize, rows: usize) -> Self {
        Self {
            screen: EMPTY,
            saved: None,
            cols: cols.clamp(1, 80),
            rows: rows.clamp(1, 25),
            history: [[32; 80]; 128],
            next: 0,
            retained: 0,
            offset: 0,
            declared: false,
            escape: [0; 16],
            len: 0,
        }
    }

    /// A bounded ring keeps scrollback independent of the live edit cursor.
    pub fn scroll(&mut self, lines: isize) {
        if self.saved.is_none() {
            self.offset = self.offset.saturating_add_signed(lines).min(self.retained);
        }
    }

    pub fn view(&self) -> Screen {
        if self.offset == 0 {
            return self.screen;
        }
        let mut view = Screen {
            settings: self.screen.settings,
            ..EMPTY
        };
        view.cursor = false;
        for row in 0..self.rows {
            view.cells[row] = if row < self.offset {
                self.history
                    [(self.next + self.history.len() + row - self.offset) % self.history.len()]
            } else {
                self.screen.cells[row - self.offset]
            };
        }
        view
    }

    fn control(&mut self) {
        let bytes = &self.escape[2..self.len];
        match bytes {
            b"?1049h" if self.saved.is_none() => {
                self.offset = 0;
                self.saved = Some(self.screen);
                self.screen = Screen {
                    settings: self.screen.settings,
                    ..EMPTY
                }
            }
            b"?1049l" => {
                if let Some(s) = self.saved.take() {
                    self.screen = s
                }
            }
            b"?25l" => self.screen.cursor = false,
            b"?25h" => self.screen.cursor = true,
            b"2J" => {
                self.screen = Screen {
                    app: self.screen.app,
                    settings: self.screen.settings,
                    ..EMPTY
                }
            }
            [b'?', b'9', b'1', v @ b'1'..=b'4', b'h'] if self.saved.is_some() => {
                self.screen.app = *v - b'0'
            }
            [b'?', b'9', b'2', v @ b'0'..=b'7', b'h'] if self.saved.is_none() => {
                self.screen.settings = *v - b'0'
            }
            [b'?', b'9', b'3', v @ b'1'..=b'3', b'h'] if self.screen.app == 1 => {
                self.screen.icons[self.screen.row] = *v - b'0';
            }
            [b'?', b'9', b'4', digits @ .., b'h'] if self.screen.app != 0 => {
                let value = core::str::from_utf8(digits)
                    .ok()
                    .and_then(|s| s.parse::<u8>().ok())
                    .unwrap_or(0);
                self.declared = true;
                self.screen.roles[self.screen.row] = value;
                self.screen.icons[self.screen.row] = 0;
            }
            b"K" => {
                if self.screen.col == 0 && !self.declared {
                    self.screen.roles[self.screen.row] = 0;
                    self.screen.icons[self.screen.row] = 0;
                }
                self.screen.cells[self.screen.row][self.screen.col..].fill(32)
            }
            [args @ .., b'H'] => {
                let mut fields = args.split(|b| *b == b';');
                let mut next = |limit: usize| {
                    fields
                        .next()
                        .and_then(|s| core::str::from_utf8(s).ok())
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(1)
                        .clamp(1, limit)
                        - 1
                };
                self.screen.row = next(self.rows);
                self.screen.col = next(self.cols);
                self.declared = false;
            }
            _ => (),
        }
    }

    pub fn put(&mut self, b: u8) {
        if b == 27 {
            self.len = 1;
            return;
        }
        if self.len != 0 {
            if self.len == 1 && b != b'[' {
                self.len = 0;
                return;
            }
            self.escape[self.len] = b;
            self.len += 1;
            if self.len > 2 && (64..127).contains(&b) {
                self.control();
                self.len = 0
            }
            if self.len == self.escape.len() {
                self.len = 0
            }
            return;
        }
        let s = &mut self.screen;
        match b {
            8 => s.col = s.col.saturating_sub(1),
            13 => s.col = 0,
            10 => {
                s.row += 1;
                s.col = 0
            }
            32..=126 => {
                if s.col == self.cols {
                    if self.saved.is_some() {
                        return;
                    }
                    s.col = 0;
                    s.row += 1
                }
            }
            _ => return,
        }
        if s.row >= self.rows {
            if self.saved.is_none() {
                self.history[self.next] = s.cells[0];
                self.next = (self.next + 1) % self.history.len();
                self.retained = (self.retained + 1).min(self.history.len());
                if self.offset != 0 {
                    self.offset = (self.offset + 1).min(self.retained)
                }
            }
            s.roles.copy_within(1..self.rows, 0);
            s.roles[self.rows - 1] = 0;
            s.icons.copy_within(1..self.rows, 0);
            s.icons[self.rows - 1] = 0;
            s.cells.copy_within(1..self.rows, 0);
            s.row = self.rows - 1;
            s.cells[s.row].fill(32);
        }
        if b >= 32 {
            s.cells[s.row][s.col] = b;
            s.col += 1
        }
    }
}

#[test]
fn alternate_screen_restores_shell() {
    let mut t = Terminal::new(80, 25);
    for &b in b"mica> \x1b[?1049h\x1b[?25l\x1b[2;1Htasks\x1b[2;3H\x1b[K" {
        t.put(b)
    }
    assert_eq!(&t.screen.cells[1][..5], b"ta   ");
    assert!(!t.screen.cursor);
    for &b in b"\x1b[?1049l" {
        t.put(b)
    }
    assert_eq!(&t.screen.cells[0][..6], b"mica> ");
    assert!(t.screen.cursor)
}
#[test]
fn wrap_and_scroll() {
    let mut t = Terminal::new(3, 2);
    for &b in b"abcdefg" {
        t.put(b)
    }
    assert_eq!(&t.screen.cells[0][..3], b"def");
    assert_eq!(&t.screen.cells[1][..3], b"g  ");
}

#[test]
fn scrollback_wraps_and_preserves_live_text() {
    let mut t = Terminal::new(10, 2);
    for _ in 0..140 {
        t.put(b'x');
        t.put(10)
    }
    t.put(b'y');
    t.scroll(999);
    assert_eq!(t.view().cells[1][0], b'x');
    assert!(!t.view().cursor);
    t.scroll(-999);
    assert_eq!(t.view().cells[1][0], b'y');
}

pub mod surface;
