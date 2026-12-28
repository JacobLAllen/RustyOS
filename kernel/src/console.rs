//! Text console rendered on the framebuffer.
//!
//! The console uses the built-in 5x7 bitmap font at scale 2, giving 10x14
//! pixel glyphs in 12x16 cells. It handles newlines, carriage returns, tabs,
//! line wrapping, and scrolling. A self-test exercises wrapping, scrolling,
//! colors, clearing, and glyph coverage, and checks the rendered pixels
//! through the framebuffer readback path.

use core::fmt;

use crate::font;
use crate::graphics;

/// Cell width in pixels for the console font (10 px glyph plus 2 px gap).
pub const CELL_WIDTH: u32 = 12;
/// Cell height in pixels for the console font (14 px glyph plus 2 px gap).
pub const CELL_HEIGHT: u32 = 16;
const GLYPH_SCALE: u32 = 2;
const DEFAULT_MARGIN_X: u32 = 8;
const DEFAULT_MARGIN_Y: u32 = 8;
/// Default console foreground color.
pub const DEFAULT_FG: u32 = 0xE6EEF8;
/// Ice accent color used by the console color test.
pub const ICE: u32 = 0x7DD3FC;

#[derive(Clone, Copy)]
struct ConsoleState {
    cols: u32,
    rows: u32,
    row: u32,
    col: u32,
    margin_x: u32,
    margin_y: u32,
    bg: u32,
    fg: u32,
    chars: u32,
    wraps: u32,
    scrolls: u32,
}

const EMPTY_STATE: ConsoleState = ConsoleState {
    cols: 0,
    rows: 0,
    row: 0,
    col: 0,
    margin_x: 0,
    margin_y: 0,
    bg: 0,
    fg: 0,
    chars: 0,
    wraps: 0,
    scrolls: 0,
};

static mut STATE: ConsoleState = EMPTY_STATE;

fn load_state() -> ConsoleState {
    // SAFETY: The console state is a plain data struct written with
    // write_volatile in the single-threaded kernel boot path and panic path.
    unsafe { core::ptr::read_volatile(core::ptr::addr_of!(STATE)) }
}

fn store_state(state: ConsoleState) {
    // SAFETY: Same single-writer invariant as `load_state`.
    unsafe {
        core::ptr::write_volatile(core::ptr::addr_of_mut!(STATE), state);
    }
}

/// Snapshot of console geometry and counters.
#[derive(Clone, Copy)]
pub struct ConsoleStats {
    pub cols: u32,
    pub rows: u32,
    pub row: u32,
    pub col: u32,
    pub chars: u32,
    pub wraps: u32,
    pub scrolls: u32,
}

/// Current console geometry and counters.
pub fn stats() -> ConsoleStats {
    let state = load_state();
    ConsoleStats {
        cols: state.cols,
        rows: state.rows,
        row: state.row,
        col: state.col,
        chars: state.chars,
        wraps: state.wraps,
        scrolls: state.scrolls,
    }
}

/// Initialize the console for the full screen and clear it to the default
/// background color.
pub fn init() -> bool {
    if !graphics::is_ready() {
        return false;
    }
    let width = graphics::width();
    let height = graphics::height();
    if width <= 2 * DEFAULT_MARGIN_X || height <= 2 * DEFAULT_MARGIN_Y {
        return false;
    }
    let cols = (width - 2 * DEFAULT_MARGIN_X) / CELL_WIDTH;
    let rows = (height - 2 * DEFAULT_MARGIN_Y) / CELL_HEIGHT;
    if cols == 0 || rows == 0 {
        return false;
    }
    store_state(ConsoleState {
        cols,
        rows,
        row: 0,
        col: 0,
        margin_x: DEFAULT_MARGIN_X,
        margin_y: DEFAULT_MARGIN_Y,
        bg: graphics::CONSOLE_BG,
        fg: DEFAULT_FG,
        chars: 0,
        wraps: 0,
        scrolls: 0,
    });
    graphics::fill_rect(0, 0, width as i32, height as i32, graphics::CONSOLE_BG);
    true
}

/// Configure a console region over the current screen without clearing it.
/// Returns false when the margins leave no usable cell.
pub fn configure(margin_x: u32, margin_y: u32, bottom_margin: u32, bg: u32, fg: u32) -> bool {
    if !graphics::is_ready() {
        return false;
    }
    let width = graphics::width();
    let height = graphics::height();
    if width <= 2 * margin_x || height <= margin_y.saturating_add(bottom_margin) {
        return false;
    }
    let cols = (width - 2 * margin_x) / CELL_WIDTH;
    let rows = (height - margin_y - bottom_margin) / CELL_HEIGHT;
    if cols == 0 || rows == 0 {
        return false;
    }
    store_state(ConsoleState {
        cols,
        rows,
        row: 0,
        col: 0,
        margin_x,
        margin_y,
        bg,
        fg,
        chars: 0,
        wraps: 0,
        scrolls: 0,
    });
    true
}

/// Set the foreground color used for later characters.
pub fn set_fg(rgb: u32) {
    let mut state = load_state();
    state.fg = rgb;
    store_state(state);
}

/// Clear the whole screen to the console background color and reset the
/// cursor to the top-left cell. Counters are kept.
pub fn clear() {
    let mut state = load_state();
    if state.cols == 0 || state.rows == 0 {
        return;
    }
    graphics::fill_rect(
        0,
        0,
        graphics::width() as i32,
        graphics::height() as i32,
        state.bg,
    );
    state.row = 0;
    state.col = 0;
    store_state(state);
}

fn scroll(state: &mut ConsoleState) {
    let top = state.margin_y as i32;
    let bottom = (state.margin_y + state.rows * CELL_HEIGHT) as i32;
    graphics::scroll_up(top, bottom, CELL_HEIGHT as i32, state.bg);
    state.row = state.rows - 1;
    state.scrolls = state.scrolls.saturating_add(1);
}

fn newline(state: &mut ConsoleState) {
    state.col = 0;
    state.row = state.row.saturating_add(1);
    if state.row >= state.rows {
        scroll(state);
    }
}

fn visible_byte(state: &mut ConsoleState, byte: u8) {
    if state.col >= state.cols {
        state.col = 0;
        state.row = state.row.saturating_add(1);
        state.wraps = state.wraps.saturating_add(1);
        if state.row >= state.rows {
            scroll(state);
        }
    }
    let x = state.margin_x + state.col * CELL_WIDTH;
    let y = state.margin_y + state.row * CELL_HEIGHT;
    graphics::draw_glyph(x as i32, y as i32, byte, GLYPH_SCALE, state.fg);
    state.col = state.col.saturating_add(1);
    state.chars = state.chars.saturating_add(1);
}

fn write_byte(state: &mut ConsoleState, byte: u8) {
    match byte {
        b'\n' => newline(state),
        b'\r' => state.col = 0,
        b'\t' => {
            for _ in 0..4 {
                visible_byte(state, b' ');
            }
        }
        0x20..=0x7e => visible_byte(state, byte),
        _ => visible_byte(state, b'?'),
    }
}

/// Write one byte to the console.
pub fn put_char(byte: u8) {
    let mut state = load_state();
    if state.cols == 0 || state.rows == 0 {
        return;
    }
    write_byte(&mut state, byte);
    store_state(state);
}

/// Write a string to the console.
pub fn write_str(text: &str) {
    let mut state = load_state();
    if state.cols == 0 || state.rows == 0 {
        return;
    }
    for byte in text.bytes() {
        write_byte(&mut state, byte);
    }
    store_state(state);
}

/// Write one byte repeated `count` times.
pub fn write_repeat(byte: u8, count: u32) {
    let mut state = load_state();
    if state.cols == 0 || state.rows == 0 {
        return;
    }
    for _ in 0..count {
        write_byte(&mut state, byte);
    }
    store_state(state);
}

/// Write a string followed by a newline.
pub fn write_line(text: &str) {
    write_str(text);
    put_char(b'\n');
}

struct ConsoleWriter;

impl fmt::Write for ConsoleWriter {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        write_str(text);
        Ok(())
    }
}

/// Write formatted text to the console.
pub fn write_fmt(args: fmt::Arguments<'_>) {
    let mut writer = ConsoleWriter;
    let _ = fmt::Write::write_fmt(&mut writer, args);
}

/// Result of the framebuffer console self-test.
pub struct ConsoleTestResult {
    pub cols: u32,
    pub rows: u32,
    pub glyphs: u32,
    pub chars: u32,
    pub wraps: u32,
    pub scrolls: u32,
    pub wrapped: bool,
    pub scrolled: bool,
    pub colored: bool,
    pub cleared: bool,
    pub glyphs_drawn: bool,
}

impl ConsoleTestResult {
    const fn failed() -> Self {
        Self {
            cols: 0,
            rows: 0,
            glyphs: 0,
            chars: 0,
            wraps: 0,
            scrolls: 0,
            wrapped: false,
            scrolled: false,
            colored: false,
            cleared: false,
            glyphs_drawn: false,
        }
    }

    /// True when all console rendering checks passed. The minimum geometry
    /// is a 640x480 framebuffer (52x29 cells); 1280x800 gives 105x49 cells.
    pub fn ok(&self) -> bool {
        self.cols >= 52
            && self.rows >= 25
            && self.glyphs == font::GLYPH_COUNT
            && self.chars > 0
            && self.wraps >= 1
            && self.scrolls >= 1
            && self.wrapped
            && self.scrolled
            && self.colored
            && self.cleared
            && self.glyphs_drawn
    }
}

/// Exercise console output, wrapping, scrolling, colors, and clearing, using
/// framebuffer readback to verify the drawn pixels. Leaves the screen cleared.
pub fn run_console_test() -> ConsoleTestResult {
    if !init() {
        return ConsoleTestResult::failed();
    }
    let screen_w = graphics::width() as i32;
    let screen_h = graphics::height() as i32;
    let margin_x = DEFAULT_MARGIN_X as i32;
    let margin_y = DEFAULT_MARGIN_Y as i32;
    let cell_w = CELL_WIDTH as i32;
    let cell_h = CELL_HEIGHT as i32;

    let mut background_ok = graphics::pixel_matches(0, 0, graphics::CONSOLE_BG)
        && graphics::pixel_matches(screen_w - 1, 0, graphics::CONSOLE_BG)
        && graphics::pixel_matches(screen_w / 2, screen_h / 2, graphics::CONSOLE_BG)
        && graphics::pixel_matches(screen_w - 1, screen_h - 1, graphics::CONSOLE_BG);

    write_line("RustyOS kernel console 0123456789");
    // The first glyph cell must contain both foreground and background pixels.
    let glyphs_drawn = graphics::count_color(margin_x, margin_y, cell_w, cell_h, DEFAULT_FG) > 0
        && graphics::count_color(margin_x, margin_y, cell_w, cell_h, graphics::CONSOLE_BG) > 0;

    let colored_y = margin_y + cell_h;
    set_fg(ICE);
    write_line("Colored text in ice");
    set_fg(DEFAULT_FG);
    let colored = graphics::count_color(margin_x, colored_y, cell_w * 8, cell_h, ICE) > 0;

    let before_wrap = stats();
    write_repeat(b'W', before_wrap.cols + 5);
    let after_wrap = stats();
    let wrapped = after_wrap.wraps > before_wrap.wraps;
    write_line("");

    let rows = after_wrap.rows;
    let cols = after_wrap.cols;
    let before_scroll = stats();
    for _ in 0..(rows + 3) {
        write_line("scroll line 0123456789");
    }
    // Leave the final line without a newline so it stays on the bottom row.
    let bottom_marker = "bottom row marker";
    write_str(bottom_marker);
    let after_scroll = stats();
    let cursor_at_bottom = after_scroll.row == rows.saturating_sub(1)
        && after_scroll.col == bottom_marker.len() as u32;
    let scrolled = after_scroll.scrolls > before_scroll.scrolls && cursor_at_bottom;
    let last_row_y = margin_y + (rows.saturating_sub(1) * CELL_HEIGHT) as i32;
    let bottom_text = graphics::count_color(
        margin_x,
        last_row_y,
        (cols * CELL_WIDTH) as i32,
        cell_h,
        DEFAULT_FG,
    ) > 0;
    let glyphs_drawn = glyphs_drawn && bottom_text;

    clear();
    let cleared = graphics::pixel_matches(0, 0, graphics::CONSOLE_BG)
        && graphics::pixel_matches(screen_w - 1, screen_h - 1, graphics::CONSOLE_BG)
        && graphics::count_color(margin_x, margin_y, cell_w * 4, cell_h, DEFAULT_FG) == 0;
    background_ok = background_ok && cleared;

    let mut glyphs = 0u32;
    for byte in font::FIRST_BYTE..=font::LAST_BYTE {
        if font::glyph(byte).is_some() {
            glyphs += 1;
        }
    }
    let final_stats = stats();
    ConsoleTestResult {
        cols,
        rows,
        glyphs,
        chars: final_stats.chars,
        wraps: final_stats.wraps,
        scrolls: final_stats.scrolls,
        wrapped,
        scrolled,
        colored,
        cleared: background_ok,
        glyphs_drawn,
    }
}
