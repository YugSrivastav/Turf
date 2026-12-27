//! Pure frontend Screen 1 hero renderer.
//!
//! - **Primary (Windows 11 Windows Terminal & Sixel-capable terminals):**
//!   Renders the embedded full-resolution **`1024×576` 64-color palette asset**
//!   (`assets/launcher_hero_sixel.bin`) via **Sixel graphics** at exact viewport
//!   pixel dimensions (queried via `\x1b[14t` with clean fallback).
//! - **Fallback (Windows 10 conhost, `tmux`, SSH, or `TURF_NO_SIXEL=1`):**
//!   Renders `assets/launcher_hero.rgb` (`384×216`) using **24-bit TrueColor
//!   Unicode Braille (`⠀`–`⣿`)** (2×4 dots per cell).
//!
//! All Screen 1 text (`TURF` header, LAN notice, and `[1]–[4]` menu) is drawn
//! in purple directly over the **sampled image pixel colors** (no opaque black
//! rectangle) so the menu feels integrated into the artwork.

use std::env;
use std::io::{self, Write};
#[cfg(not(windows))]
use std::io::Read;
#[cfg(not(windows))]
use std::time::{Duration, Instant};

const HERO_WIDTH: usize = 384;
const HERO_HEIGHT: usize = 216;
const HERO_RGB: &[u8] = include_bytes!("../assets/launcher_hero.rgb");
const SCREEN2_RGB: &[u8] = include_bytes!("../assets/screen2_hero.rgb");
const HERO_SIXEL_BIN: &[u8] = include_bytes!("../assets/launcher_hero_sixel.bin");

/// Purple foreground palette for Screen 1 text.
const PURPLE_BRIGHT: &str = "\x1b[1;38;2;228;198;255m"; // #e4c6ff
const PURPLE_MAIN: &str = "\x1b[38;2;196;138;255m"; // #c48aff
const PURPLE_DEEP: &str = "\x1b[38;2;168;85;247m"; // #a855f7
const PURPLE_MUTED: &str = "\x1b[38;2;182;146;236m"; // #b692ec
const RESET: &str = "\x1b[0m";

/// Braille dot bit positions for a 2×4 sub-pixel block:
/// col 0: rows 0..3 -> 0x01, 0x02, 0x04, 0x40
/// col 1: rows 0..3 -> 0x08, 0x10, 0x20, 0x80
const BRAILLE_BITS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];

/// Decide whether to emit Sixel graphics for the current terminal.
/// Opt-in via `TURF_SIXEL=1` so Windows Terminal builds always get the
/// guaranteed crisp, resize-safe TrueColor Braille renderer by default.
pub fn supports_sixel() -> bool {
    if let Ok(v) = env::var("TURF_NO_SIXEL") {
        if matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes") {
            return false;
        }
    }
    if let Ok(v) = env::var("TURF_SIXEL") {
        if matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes") {
            return true;
        }
    }
    false
}

/// Query exact terminal viewport pixel dimensions via CSI `14t` (`\x1b[4;H;Wt`),
/// falling back cleanly to `(cols * 10, rows * 20)` if unsupported or timed out.
fn query_viewport_pixels(cols: u16, rows: u16) -> (usize, usize) {
    let fallback = (
        (cols as usize * 10).clamp(320, 1920),
        (rows as usize * 20).clamp(180, 1080),
    );

    #[cfg(windows)]
    {
        return fallback;
    }

    #[cfg(not(windows))]
    {
        if crossterm::terminal::enable_raw_mode().is_err() {
            return fallback;
        }

        let mut out = io::stdout();
        let _ = write!(out, "\x1b[14t");
        let _ = out.flush();

        let mut buf = Vec::with_capacity(32);
        let start = Instant::now();
        let mut stdin = io::stdin();
        let mut byte = [0u8; 1];
        while start.elapsed() < Duration::from_millis(60) && buf.len() < 32 {
            if let Ok(n) = stdin.read(&mut byte) {
                if n == 0 {
                    break;
                }
                buf.push(byte[0]);
                if byte[0] == b't' {
                    break;
                }
            } else {
                break;
            }
        }
        let _ = crossterm::terminal::disable_raw_mode();
        parse_csi_14t_reply(&buf).unwrap_or(fallback)
    }
}

#[allow(dead_code)]
fn parse_csi_14t_reply(bytes: &[u8]) -> Option<(usize, usize)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let idx = text.find("[4;")?;
    let rest = &text[idx + 3..];
    let end = rest.find('t')?;
    let mut parts = rest[..end].split(';');
    let h: usize = parts.next()?.parse().ok()?;
    let w: usize = parts.next()?.parse().ok()?;
    if w >= 100 && h >= 100 {
        Some((w.min(2560), h.min(1440)))
    } else {
        None
    }
}

/// Encode `assets/launcher_hero_sixel.bin` as a Sixel escape sequence scaled to `(out_w, out_h)`.
pub fn render_hero_sixel(out_w: usize, out_h: usize) -> Option<String> {
    if HERO_SIXEL_BIN.len() < 5 {
        return None;
    }
    let src_w = u16::from_le_bytes([HERO_SIXEL_BIN[0], HERO_SIXEL_BIN[1]]) as usize;
    let src_h = u16::from_le_bytes([HERO_SIXEL_BIN[2], HERO_SIXEL_BIN[3]]) as usize;
    let num_colors = HERO_SIXEL_BIN[4] as usize;
    let pal_start = 5;
    let idx_start = pal_start + num_colors * 3;
    if src_w == 0 || src_h == 0 || num_colors == 0 || HERO_SIXEL_BIN.len() < idx_start + src_w * src_h
    {
        return None;
    }

    let palette = &HERO_SIXEL_BIN[pal_start..idx_start];
    let indices = &HERO_SIXEL_BIN[idx_start..idx_start + src_w * src_h];

    let out_w = out_w.clamp(160, 2560);
    // Align height down to multiple of 6 pixels for clean Sixel bands
    let out_h = (out_h.clamp(96, 1440) / 6) * 6;

    let mut out = String::with_capacity(out_w * out_h / 2 + 4096);
    // Clear screen, move home, start Sixel DCS with raster attributes (1:1 aspect ratio)
    out.push_str("\x1b[2J\x1b[1;1H");
    out.push_str(&format!("\x1bPq\"1;1;{out_w};{out_h}"));

    // Emit color palette registers (RGB scaled 0..=100)
    for ci in 0..num_colors {
        let r = (palette[ci * 3] as u32 * 100 + 127) / 255;
        let g = (palette[ci * 3 + 1] as u32 * 100 + 127) / 255;
        let b = (palette[ci * 3 + 2] as u32 * 100 + 127) / 255;
        out.push_str(&format!("#{ci};2;{r};{g};{b}"));
    }

    // Precompute source X mapping table for fast inner loop
    let x_map: Vec<usize> = (0..out_w).map(|x| (x * src_w) / out_w).collect();
    let mut row_masks = vec![0u8; out_w];
    let mut used = vec![false; num_colors];
    let mut active_colors = Vec::with_capacity(num_colors);

    let bands = out_h / 6;
    for band in 0..bands {
        let y_base = band * 6;
        let mut sy_rows = [0usize; 6];
        for dy in 0..6 {
            sy_rows[dy] = ((y_base + dy) * src_h / out_h) * src_w;
        }

        // Identify colors present in this 6-row band
        used.fill(false);
        active_colors.clear();
        for dy in 0..6 {
            let row_off = sy_rows[dy];
            for &sx in &x_map {
                let ci = indices[row_off + sx] as usize;
                if ci < num_colors && !used[ci] {
                    used[ci] = true;
                    active_colors.push(ci);
                }
            }
        }

        for (pos, &ci) in active_colors.iter().enumerate() {
            if pos > 0 {
                out.push('$');
            }
            out.push_str(&format!("#{ci}"));

            let ci_u8 = ci as u8;
            for (x, &sx) in x_map.iter().enumerate() {
                let mut mask = 0u8;
                if indices[sy_rows[0] + sx] == ci_u8 {
                    mask |= 1;
                }
                if indices[sy_rows[1] + sx] == ci_u8 {
                    mask |= 2;
                }
                if indices[sy_rows[2] + sx] == ci_u8 {
                    mask |= 4;
                }
                if indices[sy_rows[3] + sx] == ci_u8 {
                    mask |= 8;
                }
                if indices[sy_rows[4] + sx] == ci_u8 {
                    mask |= 16;
                }
                if indices[sy_rows[5] + sx] == ci_u8 {
                    mask |= 32;
                }
                row_masks[x] = mask;
            }

            // Emit RLE-compressed Sixel characters (`?` = 63 .. `~` = 126)
            let mut x = 0;
            while x < out_w {
                let val = row_masks[x];
                let mut run = 1usize;
                while x + run < out_w && row_masks[x + run] == val {
                    run += 1;
                }
                let ch = (val + 63) as char;
                if run >= 4 {
                    out.push_str(&format!("!{run}{ch}"));
                } else {
                    for _ in 0..run {
                        out.push(ch);
                    }
                }
                x += run;
            }
        }

        if band + 1 < bands {
            out.push('-');
        }
    }

    // String Terminator (ST)
    out.push_str("\x1b\\");
    Some(out)
}

#[inline]
fn sample_pixel_from(rgb: &[u8], x: usize, y: usize) -> (u8, u8, u8) {
    let sx = x.min(HERO_WIDTH - 1);
    let sy = y.min(HERO_HEIGHT - 1);
    let idx = (sy * HERO_WIDTH + sx) * 3;
    (rgb[idx], rgb[idx + 1], rgb[idx + 2])
}

#[inline]
fn luminance(rgb: (u8, u8, u8)) -> u32 {
    (rgb.0 as u32) * 21 + (rgb.1 as u32) * 72 + (rgb.2 as u32) * 7
}

#[inline]
fn sample_cell_avg_from(rgb: &[u8], col: usize, row: usize, cols: usize, rows: usize) -> (u8, u8, u8) {
    let x0 = (col * 2 * HERO_WIDTH) / (cols * 2);
    let x1 = ((col * 2 + 1) * HERO_WIDTH) / (cols * 2);
    let y0 = (row * 4 * HERO_HEIGHT) / (rows * 4);
    let y1 = ((row * 4 + 3) * HERO_HEIGHT) / (rows * 4);

    let mut r = 0u32;
    let mut g = 0u32;
    let mut b = 0u32;
    let mut count = 0u32;
    for sy in [y0, y1] {
        for sx in [x0, x1] {
            let p = sample_pixel_from(rgb, sx, sy);
            r += p.0 as u32;
            g += p.1 as u32;
            b += p.2 as u32;
            count += 1;
        }
    }
    ((r / count) as u8, (g / count) as u8, (b / count) as u8)
}

#[inline]
fn sample_cell_avg(col: usize, row: usize, cols: usize, rows: usize) -> (u8, u8, u8) {
    sample_cell_avg_from(HERO_RGB, col, row, cols, rows)
}

#[inline]
fn dim_bg(rgb: (u8, u8, u8)) -> (u8, u8, u8) {
    (
        ((rgb.0 as u16) * 42 / 100) as u8,
        ((rgb.1 as u16) * 42 / 100) as u8,
        ((rgb.2 as u16) * 42 / 100) as u8,
    )
}

fn cell_to_braille_from(
    rgb: &[u8],
    col: usize,
    row: usize,
    cols: usize,
    rows: usize,
) -> (char, (u8, u8, u8), (u8, u8, u8)) {
    let virtual_w = cols * 2;
    let virtual_h = rows * 4;

    let mut pixels = [(0u8, 0u8, 0u8); 8];
    let mut lums = [0u32; 8];
    let mut min_lum = u32::MAX;
    let mut max_lum = 0u32;
    let mut sum_lum = 0u32;

    let mut i = 0;
    for dx in 0..2 {
        let sx = ((col * 2 + dx) * HERO_WIDTH) / virtual_w;
        for dy in 0..4 {
            let sy = ((row * 4 + dy) * HERO_HEIGHT) / virtual_h;
            let p = sample_pixel_from(rgb, sx, sy);
            let l = luminance(p);
            pixels[i] = p;
            lums[i] = l;
            if l < min_lum {
                min_lum = l;
            }
            if l > max_lum {
                max_lum = l;
            }
            sum_lum += l;
            i += 1;
        }
    }

    if max_lum.saturating_sub(min_lum) < 500 {
        let mut r = 0u32;
        let mut g = 0u32;
        let mut b = 0u32;
        for p in &pixels {
            r += p.0 as u32;
            g += p.1 as u32;
            b += p.2 as u32;
        }
        let avg = ((r / 8) as u8, (g / 8) as u8, (b / 8) as u8);
        return (' ', avg, avg);
    }

    let threshold = sum_lum / 8;
    let mut mask = 0u8;
    let (mut fg_r, mut fg_g, mut fg_b, mut fg_n) = (0u32, 0u32, 0u32, 0u32);
    let (mut bg_r, mut bg_g, mut bg_b, mut bg_n) = (0u32, 0u32, 0u32, 0u32);

    i = 0;
    for dx in 0..2 {
        for dy in 0..4 {
            let p = pixels[i];
            if lums[i] >= threshold {
                mask |= BRAILLE_BITS[dx][dy];
                fg_r += p.0 as u32;
                fg_g += p.1 as u32;
                fg_b += p.2 as u32;
                fg_n += 1;
            } else {
                bg_r += p.0 as u32;
                bg_g += p.1 as u32;
                bg_b += p.2 as u32;
                bg_n += 1;
            }
            i += 1;
        }
    }

    let fg = if fg_n > 0 {
        ((fg_r / fg_n) as u8, (fg_g / fg_n) as u8, (fg_b / fg_n) as u8)
    } else {
        (0, 0, 0)
    };
    let bg = if bg_n > 0 {
        ((bg_r / bg_n) as u8, (bg_g / bg_n) as u8, (bg_b / bg_n) as u8)
    } else {
        fg
    };

    let ch = char::from_u32(0x2800 + mask as u32).unwrap_or(' ');
    (ch, fg, bg)
}

/// Build a full-screen TrueColor Unicode Braille background from a `384×216` RGB buffer.
pub fn render_braille_bg_from(rgb: &[u8], cols: u16, rows: u16) -> String {
    let cols = cols.max(1) as usize;
    let rows = rows.max(1) as usize;
    let mut out = String::with_capacity(cols * rows * 32);
    out.push_str("\x1b[2J\x1b[H");

    let mut last_fg = (255u8, 255u8, 255u8);
    let mut last_bg = (255u8, 255u8, 255u8);
    let mut has_prev = false;

    for r in 0..rows {
        out.push_str(&format!("\x1b[{};1H", r + 1));
        for c in 0..cols {
            let (ch, fg, bg) = cell_to_braille_from(rgb, c, r, cols, rows);

            if !has_prev || bg != last_bg {
                out.push_str(&format!("\x1b[48;2;{};{};{}m", bg.0, bg.1, bg.2));
                last_bg = bg;
            }
            if ch != ' ' && (!has_prev || fg != last_fg) {
                out.push_str(&format!("\x1b[38;2;{};{};{}m", fg.0, fg.1, fg.2));
                last_fg = fg;
            }
            has_prev = true;
            out.push(ch);
        }
    }

    out.push_str(RESET);
    out
}

/// Build the full-screen Screen 1 TrueColor Unicode Braille background scaled to `(cols, rows)`.
pub fn render_hero_background(cols: u16, rows: u16) -> String {
    render_braille_bg_from(HERO_RGB, cols, rows)
}

/// Build the full-screen Screen 2 (CRT monitor wall) TrueColor Unicode Braille background.
pub fn render_screen2_background(cols: u16, rows: u16) -> String {
    render_braille_bg_from(SCREEN2_RGB, cols, rows)
}

/// Render Screen 2 (`Host a Project Folder`) with the Matrix CRT monitor wall background
/// and purple `TURF` banner + status text blended directly over the artwork.
pub fn render_screen2_hero(status_line: &str) {
    let (cols, rows) = crossterm::terminal::size().unwrap_or((120, 32));
    if cols < 72 || rows < 20 || !crossterm::tty::IsTty::is_tty(&io::stdout()) {
        print!("\x1b[2J\x1b[1;1H");
        println!(
            "{PURPLE_BRIGHT}
  ╔═════════════════════════════════════════╗
  ║   ████████╗██╗   ██╗██████╗ ███████╗    ║
  ║   ╚══██╔══╝██║   ██║██╔══██╗██╔════╝    ║
  ║      ██║   ██║   ██║██████╔╝█████╗      ║
  ║      ██║   ██║   ██║██╔══██╗██╔══╝      ║{PURPLE_MAIN}
  ║      ██║   ╚██████╔╝██║  ██║██║         ║
  ║      ╚═╝    ╚═════╝ ╚═╝  ╚═╝╚═╝         ║{PURPLE_DEEP}
  ╚═════════════════════════════════════════╝
{RESET}"
        );
        println!("{PURPLE_BRIGHT}  Host a Project Folder{RESET}");
        println!("{PURPLE_MUTED}  {status_line}{RESET}\n");
        let _ = io::stdout().flush();
        return;
    }

    let mut stdout = io::stdout();
    let bg = render_screen2_background(cols, rows);
    let _ = stdout.write_all(bg.as_bytes());

    let cols_u = cols as usize;
    let rows_u = rows as usize;
    let start_col: usize = 3;
    let start_row: usize = 2;

    let lines: &[(&str, &str)] = &[
        ("╔═════════════════════════════════════════╗", PURPLE_BRIGHT),
        ("║   ████████╗██╗   ██╗██████╗ ███████╗    ║", PURPLE_BRIGHT),
        ("║   ╚══██╔══╝██║   ██║██╔══██╗██╔════╝    ║", PURPLE_BRIGHT),
        ("║      ██║   ██║   ██║██████╔╝█████╗      ║", PURPLE_BRIGHT),
        ("║      ██║   ██║   ██║██╔══██╗██╔══╝      ║", PURPLE_MAIN),
        ("║      ██║   ╚██████╔╝██║  ██║██║         ║", PURPLE_MAIN),
        ("║      ╚═╝    ╚═════╝ ╚═╝  ╚═╝╚═╝         ║", PURPLE_DEEP),
        ("╚═════════════════════════════════════════╝", PURPLE_DEEP),
        ("", ""),
        ("Host a Project Folder", PURPLE_BRIGHT),
        (status_line, PURPLE_MUTED),
    ];

    for (i, (text, fg_ansi)) in lines.iter().enumerate() {
        if text.is_empty() {
            continue;
        }
        let r = start_row + i;
        if r >= rows_u.saturating_sub(2) {
            break;
        }
        let _ = write!(stdout, "\x1b[{};{}H{}", r + 1, start_col + 1, fg_ansi);
        for (ci, ch) in text.chars().enumerate() {
            let c = start_col + ci;
            if c >= cols_u {
                break;
            }
            let bg_rgb = dim_bg(sample_cell_avg_from(SCREEN2_RGB, c, r, cols_u, rows_u));
            let _ = write!(
                stdout,
                "\x1b[48;2;{};{};{}m{}",
                bg_rgb.0, bg_rgb.1, bg_rgb.2, ch
            );
        }
        let _ = write!(stdout, "{RESET}");
    }

    // Position cursor neatly on the prompt row below the status line
    let next_row = (start_row + lines.len() + 2).min(rows_u.saturating_sub(1));
    let _ = write!(stdout, "\x1b[{};{}H{}", next_row, start_col + 1, PURPLE_BRIGHT);
    let _ = stdout.flush();
}

/// Render Screen 1 hero (Sixel on Windows 11 WT / Sixel terminals, Braille fallback otherwise)
/// and overlay the `TURF` banner + `[1]–[4]` menu in purple blended into the artwork.
pub fn render_screen1_hero_and_menu(cols: u16, rows: u16) -> (u16, u16) {
    let mut stdout = io::stdout();

    let drew_sixel = if supports_sixel() {
        let (px_w, px_h) = query_viewport_pixels(cols, rows);
        if let Some(sixel) = render_hero_sixel(px_w, px_h) {
            stdout.write_all(sixel.as_bytes()).is_ok()
        } else {
            false
        }
    } else {
        false
    };

    if !drew_sixel {
        let bg = render_hero_background(cols, rows);
        let _ = stdout.write_all(bg.as_bytes());
    }

    let start_col: usize = 3;
    let start_row: usize = 2;

    let lines: &[(&str, &str)] = &[
        ("╔═════════════════════════════════════════╗", PURPLE_BRIGHT),
        ("║   ████████╗██╗   ██╗██████╗ ███████╗    ║", PURPLE_BRIGHT),
        ("║   ╚══██╔══╝██║   ██║██╔══██╗██╔════╝    ║", PURPLE_BRIGHT),
        ("║      ██║   ██║   ██║██████╔╝█████╗      ║", PURPLE_BRIGHT),
        ("║      ██║   ██║   ██║██╔══██╗██╔══╝      ║", PURPLE_MAIN),
        ("║      ██║   ╚██████╔╝██║  ██║██║         ║", PURPLE_MAIN),
        ("║      ╚═╝    ╚═════╝ ╚═╝  ╚═╝╚═╝         ║", PURPLE_DEEP),
        ("╚═════════════════════════════════════════╝", PURPLE_DEEP),
        ("", ""),
        ("● Local network: same Wi-Fi, LAN, or hotspot", PURPLE_BRIGHT),
        ("  (direct encrypted · no Bluetooth/relay yet)", PURPLE_MUTED),
        ("", ""),
        ("[1] Create a Turf   (Host a project folder)", PURPLE_BRIGHT),
        ("[2] Join a Turf     (Room code & host LAN IP)", PURPLE_MAIN),
        ("[3] Attach Session  (Re-attach daemon session)", PURPLE_MAIN),
        ("[4] Exit", PURPLE_MUTED),
        ("", ""),
    ];

    let cols_u = cols as usize;
    let rows_u = rows as usize;

    for (i, (text, fg_ansi)) in lines.iter().enumerate() {
        if text.is_empty() {
            continue;
        }
        let r = start_row + i;
        if r >= rows_u.saturating_sub(2) {
            break;
        }
        let _ = write!(stdout, "\x1b[{};{}H{}", r + 1, start_col + 1, fg_ansi);
        for (ci, ch) in text.chars().enumerate() {
            let c = start_col + ci;
            if c >= cols_u {
                break;
            }
            let bg_rgb = dim_bg(sample_cell_avg(c, r, cols_u, rows_u));
            let _ = write!(
                stdout,
                "\x1b[48;2;{};{};{}m{}",
                bg_rgb.0, bg_rgb.1, bg_rgb.2, ch
            );
        }
        let _ = write!(stdout, "{RESET}");
    }

    let prompt_row_0 = (start_row + lines.len()).min(rows_u.saturating_sub(2));
    let prompt_label = "Select option [1-4]: ";
    let _ = write!(
        stdout,
        "\x1b[{};{}H{}",
        prompt_row_0 + 1,
        start_col + 1,
        PURPLE_BRIGHT
    );
    for (ci, ch) in prompt_label.chars().enumerate() {
        let c = start_col + ci;
        if c >= cols_u {
            break;
        }
        let bg_rgb = dim_bg(sample_cell_avg(c, prompt_row_0, cols_u, rows_u));
        let _ = write!(
            stdout,
            "\x1b[48;2;{};{};{}m{}",
            bg_rgb.0, bg_rgb.1, bg_rgb.2, ch
        );
    }

    let prompt_col_0 = start_col + prompt_label.chars().count();
    let cur_bg = dim_bg(sample_cell_avg(prompt_col_0, prompt_row_0, cols_u, rows_u));
    let _ = write!(
        stdout,
        "\x1b[{};{}H\x1b[48;2;{};{};{}m{}",
        prompt_row_0 + 1,
        prompt_col_0 + 1,
        cur_bg.0,
        cur_bg.1,
        cur_bg.2,
        PURPLE_BRIGHT
    );
    let _ = stdout.flush();

    ((prompt_row_0 + 1) as u16, (prompt_col_0 + 1) as u16)
}

/// Show a purple inline validation message right under the prompt, blended over the artwork.
pub fn show_screen1_prompt_error(prompt_row: u16, msg: &str) {
    let mut stdout = io::stdout();
    let (cols, rows) = crossterm::terminal::size().unwrap_or((120, 32));
    let cols_u = cols.max(1) as usize;
    let rows_u = rows.max(1) as usize;
    let r = (prompt_row as usize).min(rows_u.saturating_sub(1));
    let start_col = 3usize;

    let _ = write!(stdout, "\x1b[{};{}H{}", r + 1, start_col + 1, PURPLE_MAIN);
    for (ci, ch) in msg.chars().enumerate() {
        let c = start_col + ci;
        if c >= cols_u {
            break;
        }
        let bg_rgb = dim_bg(sample_cell_avg(c, r, cols_u, rows_u));
        let _ = write!(
            stdout,
            "\x1b[48;2;{};{};{}m{}",
            bg_rgb.0, bg_rgb.1, bg_rgb.2, ch
        );
    }
    let _ = write!(stdout, "{RESET}");
    let _ = stdout.flush();
}

/// Clear previous input characters on the prompt line using the underlying artwork pixels.
pub fn reset_screen1_prompt_cursor(prompt_row: u16, prompt_col: u16) {
    let mut stdout = io::stdout();
    let (cols, rows) = crossterm::terminal::size().unwrap_or((120, 32));
    let cols_u = cols.max(1) as usize;
    let rows_u = rows.max(1) as usize;
    let r = prompt_row.saturating_sub(1) as usize;
    let start_c = prompt_col.saturating_sub(1) as usize;

    let _ = write!(stdout, "\x1b[{};{}H", prompt_row, prompt_col);
    for offset in 0..16usize {
        let c = start_c + offset;
        if c >= cols_u {
            break;
        }
        let bg_rgb = dim_bg(sample_cell_avg(c, r, cols_u, rows_u));
        let _ = write!(stdout, "\x1b[48;2;{};{};{}m ", bg_rgb.0, bg_rgb.1, bg_rgb.2);
    }
    let cur_bg = dim_bg(sample_cell_avg(start_c, r, cols_u, rows_u));
    let _ = write!(
        stdout,
        "\x1b[{};{}H\x1b[48;2;{};{};{}m{}",
        prompt_row, prompt_col, cur_bg.0, cur_bg.1, cur_bg.2, PURPLE_BRIGHT
    );
    let _ = stdout.flush();
}

/// Interactive, **resize-safe** Screen 1 hero menu loop using Crossterm alternate screen.
///
/// Re-renders cleanly on every `Event::Resize`, prevents line wrapping/striping at any
/// window size, ignores `KeyEventKind::Release`, and returns the selected option
/// (`"1"`, `"2"`, `"3"`, or `"4"`).
pub fn run_screen1_hero_interactive() -> io::Result<String> {
    use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
    use crossterm::terminal::{
        disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
    };

    let mut stdout = io::stdout();
    enable_raw_mode()?;
    crossterm::execute!(stdout, EnterAlternateScreen)?;

    let mut input_buf = String::new();
    let mut error_msg: Option<&str> = None;

    let redraw = |input: &str, err: Option<&str>| {
        let (cols, rows) = crossterm::terminal::size().unwrap_or((120, 32));
        if cols >= 72 && rows >= 22 {
            let (prompt_row, prompt_col) = render_screen1_hero_and_menu(cols, rows);
            if !input.is_empty() {
                let mut out = io::stdout();
                let _ = write!(out, "\x1b[{};{}H{}{}", prompt_row, prompt_col, PURPLE_BRIGHT, input);
                let _ = out.flush();
            }
            if let Some(m) = err {
                show_screen1_prompt_error(prompt_row, m);
            }
        } else {
            let mut out = io::stdout();
            let _ = write!(out, "\x1b[2J\x1b[1;1H");
            let _ = out.flush();
            print_purple_menu_fallback();
            let _ = write!(out, "  \x1b[1;38;2;228;198;255mSelect option [1-4]: \x1b[0m{}", input);
            if let Some(m) = err {
                let _ = write!(out, "\r\n  \x1b[38;2;196;138;255m{}\x1b[0m", m);
            }
            let _ = out.flush();
        }
    };

    redraw(&input_buf, error_msg);

    let choice = loop {
        match event::read()? {
            Event::Resize(_, _) => {
                redraw(&input_buf, error_msg);
            }
            Event::Key(key) => {
                if key.kind == KeyEventKind::Release {
                    continue;
                }
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
                {
                    break "4".to_string();
                }
                match key.code {
                    KeyCode::Esc => break "4".to_string(),
                    KeyCode::Enter => {
                        let trimmed = input_buf.trim().to_string();
                        if matches!(trimmed.as_str(), "1" | "2" | "3" | "4") {
                            break trimmed;
                        }
                        input_buf.clear();
                        error_msg = Some("Please enter 1, 2, 3, or 4.");
                        redraw(&input_buf, error_msg);
                    }
                    KeyCode::Backspace => {
                        input_buf.pop();
                        error_msg = None;
                        redraw(&input_buf, error_msg);
                    }
                    KeyCode::Char(c @ '1'..='4') if input_buf.is_empty() => {
                        break c.to_string();
                    }
                    KeyCode::Char(c) if input_buf.len() < 8 => {
                        input_buf.push(c);
                        error_msg = None;
                        redraw(&input_buf, error_msg);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    };

    let _ = disable_raw_mode();
    let _ = crossterm::execute!(stdout, LeaveAlternateScreen);
    Ok(choice)
}

/// Compact purple fallback when running in a narrow terminal or non-interactive environment.
pub fn print_purple_menu_fallback() {
    println!(
        "{PURPLE_BRIGHT}
  ╔═════════════════════════════════════════╗
  ║   ████████╗██╗   ██╗██████╗ ███████╗    ║
  ║   ╚══██╔══╝██║   ██║██╔══██╗██╔════╝    ║
  ║      ██║   ██║   ██║██████╔╝█████╗      ║
  ║      ██║   ██║   ██║██╔══██╗██╔══╝      ║{PURPLE_MAIN}
  ║      ██║   ╚██████╔╝██║  ██║██║         ║
  ║      ╚═╝    ╚═════╝ ╚═╝  ╚═╝╚═╝         ║{PURPLE_DEEP}
  ╚═════════════════════════════════════════╝
{RESET}"
    );
    println!("{PURPLE_BRIGHT}  ● Local network: both laptops must be on the same Wi-Fi, LAN, or hotspot{RESET}");
    println!("{PURPLE_MUTED}    (direct encrypted connection · Bluetooth & cloud relay not supported yet){RESET}\n");
    println!("{PURPLE_BRIGHT}  [1] Create a Turf   {PURPLE_MUTED}(Pick a folder to host for your collaborator){RESET}");
    println!("{PURPLE_MAIN}  [2] Join a Turf     {PURPLE_MUTED}(Enter host's room code & LAN IP){RESET}");
    println!("{PURPLE_MAIN}  [3] Attach Session  {PURPLE_MUTED}(Re-attach to background daemon session){RESET}");
    println!("{PURPLE_MUTED}  [4] Exit{RESET}\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hero_rgb_asset_has_expected_size() {
        assert_eq!(HERO_RGB.len(), HERO_WIDTH * HERO_HEIGHT * 3);
        assert_eq!(SCREEN2_RGB.len(), HERO_WIDTH * HERO_HEIGHT * 3);
    }

    #[test]
    fn render_screen2_background_emits_truecolor_braille() {
        let rendered = render_screen2_background(40, 12);
        assert!(rendered.contains("\x1b[48;2;"));
        assert!(rendered.chars().any(|c| ('\u{2800}'..='\u{28FF}').contains(&c)));
        assert!(rendered.ends_with(RESET));
    }

    #[test]
    fn render_hero_background_emits_truecolor_braille() {
        let rendered = render_hero_background(40, 12);
        assert!(rendered.contains("\x1b[48;2;"));
        assert!(rendered.chars().any(|c| ('\u{2800}'..='\u{28FF}').contains(&c)));
        assert!(rendered.ends_with(RESET));
    }

    #[test]
    fn render_hero_sixel_emits_valid_dcs_sequence() {
        let sixel = render_hero_sixel(320, 180).expect("sixel asset should decode");
        assert!(sixel.contains("\x1bPq\"1;1;320;180"));
        assert!(sixel.ends_with("\x1b\\"));
    }

    #[test]
    fn parse_csi_14t_reply_extracts_dimensions() {
        assert_eq!(parse_csi_14t_reply(b"\x1b[4;720;1280t"), Some((1280, 720)));
        assert_eq!(parse_csi_14t_reply(b"garbage"), None);
    }
}
