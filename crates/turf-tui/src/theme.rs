//! Catppuccin Mocha / Herdr Dark Slate Design System and Theme Tokens for TurfCode TUI.
//!
//! Conforms to [MD-050] Herdr-Grade Visual Polish, Catppuccin Theme Architecture,
//! and Non-Conflicting Spatial Keybindings.

use ratatui::style::{Color, Modifier, Style};

/// Transparent/native terminal background (`Color::Reset`).
pub const COLOR_BG: Color = Color::Reset;

/// Deep emerald-obsidian header background (#0e1711) matching Screens 1 & 2.
pub const COLOR_HEADER_BG: Color = Color::Rgb(14, 23, 17);

/// Matrix Green primary accent (#4ade80) matching Screens 1 & 2.
pub const COLOR_ACCENT: Color = Color::Rgb(74, 222, 128);

/// Subtle dark emerald border (#1f3626).
pub const COLOR_MUTED_BORDER: Color = Color::Rgb(31, 54, 38);

/// Crisp mint-tinted white primary text (#e6f4ea).
pub const COLOR_TEXT_PRIMARY: Color = Color::Rgb(230, 244, 234);

/// Alias for bright / primary text.
pub const COLOR_TEXT_BRIGHT: Color = COLOR_TEXT_PRIMARY;

/// Muted sage secondary text (#6f947a).
pub const COLOR_TEXT_MUTED: Color = Color::Rgb(111, 148, 122);

/// Dim forest-gray text (#4a6653).
pub const COLOR_TEXT_DIM: Color = Color::Rgb(74, 102, 83);

/// Dark crust text for bright green pills (#08120b).
pub const COLOR_CRUST: Color = Color::Rgb(8, 18, 11);

/// Dark emerald active pill highlight (#14291b).
pub const COLOR_ACTIVE_PILL: Color = Color::Rgb(20, 41, 27);

/// Matrix Green indicator dot (#4ade80) matching Screens 1 & 2 artwork.
pub const COLOR_GREEN_DOT: Color = Color::Rgb(74, 222, 128);

/// Bright emerald accent for git branch label (#4ade80).
pub const COLOR_CYAN: Color = Color::Rgb(74, 222, 128);

/// Status badge: Queued (#6f947a).
pub const COLOR_STATUS_QUEUED: Color = Color::Rgb(111, 148, 122);

/// Status badge: In Progress bright green (#4ade80).
pub const COLOR_STATUS_PROGRESS: Color = Color::Rgb(74, 222, 128);

/// Status badge: Done Matrix green (#4ade80).
pub const COLOR_STATUS_DONE: Color = Color::Rgb(74, 222, 128);

/// Status badge: Conflict / lock red (#f38ba8).
pub const COLOR_STATUS_LOCKED: Color = Color::Rgb(243, 139, 168);

/// Status badge: Peer indicator Matrix green (#4ade80).
pub const COLOR_STATUS_PEER: Color = Color::Rgb(74, 222, 128);

/// Backward compatibility alias for Electric Lime.
pub const COLOR_ELECTRIC_LIME: Color = Color::Rgb(57, 255, 20);

/// Backward compatibility alias for Bright Green.
pub const COLOR_BRIGHT_GREEN: Color = COLOR_GREEN_DOT;

/// Backward compatibility alias for Active Border.
pub const COLOR_ACTIVE_BORDER: Color = COLOR_ACCENT;

// Divider glyphs
pub const GLYPH_DIVIDER_V: char = '│';
pub const GLYPH_DIVIDER_H: char = '─';
pub const GLYPH_CROSS: char = '┼';
pub const GLYPH_TEE_L: char = '├';
pub const GLYPH_TEE_R: char = '┤';
pub const GLYPH_TEE_T: char = '┬';
pub const GLYPH_TEE_B: char = '┴';

/// Styles collection for easy application across cockpit components.
pub struct Theme;

impl Theme {
    /// Sleek solid Catppuccin Blue pill with dark crust text (matching Herdr).
    pub fn active_tab_pill() -> Style {
        Style::default()
            .bg(COLOR_ACCENT)
            .fg(COLOR_CRUST)
            .add_modifier(Modifier::BOLD)
    }

    /// Inactive tab styling: subtle dark pill with muted text.
    pub fn inactive_tab() -> Style {
        Style::default()
            .fg(COLOR_TEXT_MUTED)
            .bg(COLOR_ACTIVE_PILL)
    }

    /// Add new tab "+" indicator styling.
    pub fn tab_add_button() -> Style {
        Style::default()
            .fg(COLOR_TEXT_MUTED)
            .bg(COLOR_HEADER_BG)
    }

    /// Background style for the top tab strip.
    pub fn tab_strip_bg() -> Style {
        Style::default().bg(COLOR_HEADER_BG).fg(COLOR_TEXT_PRIMARY)
    }

    /// Subtle single hairline divider line style.
    pub fn divider() -> Style {
        Style::default().fg(COLOR_MUTED_BORDER).bg(COLOR_BG)
    }

    /// Highlighted divider line style.
    pub fn active_divider() -> Style {
        Style::default().fg(COLOR_ACCENT).bg(COLOR_BG)
    }

    /// Sidebar section header style: clean lowercase muted text.
    pub fn sidebar_header() -> Style {
        Style::default().fg(COLOR_TEXT_MUTED).bg(COLOR_BG)
    }

    /// Subtle sidebar item style.
    pub fn sidebar_item() -> Style {
        Style::default().fg(COLOR_TEXT_PRIMARY).bg(COLOR_BG)
    }

    /// Subtle dim sidebar label.
    pub fn sidebar_dim() -> Style {
        Style::default().fg(COLOR_TEXT_DIM).bg(COLOR_BG)
    }

    /// Active peer capsule highlight pill.
    pub fn active_peer_pill() -> Style {
        Style::default().bg(COLOR_ACTIVE_PILL).fg(COLOR_ACCENT)
    }

    /// Bottom prompt symbol (`> `).
    pub fn prompt_prefix() -> Style {
        Style::default()
            .fg(COLOR_ACCENT)
            .bg(COLOR_BG)
            .add_modifier(Modifier::BOLD)
    }

    /// Bottom input text style.
    pub fn prompt_input() -> Style {
        Style::default().fg(COLOR_TEXT_PRIMARY).bg(COLOR_BG)
    }

    /// Shortcut key label style.
    pub fn shortcut_key() -> Style {
        Style::default().fg(COLOR_TEXT_DIM).bg(COLOR_BG)
    }

    /// Shortcut description style.
    pub fn shortcut_desc() -> Style {
        Style::default().fg(COLOR_TEXT_DIM).bg(COLOR_BG)
    }

    /// Subtle dimmed scrollback indicator badge (e.g. `[+120 lines]`).
    pub fn scrollback_badge() -> Style {
        Style::default().fg(COLOR_TEXT_DIM).bg(COLOR_ACTIVE_PILL)
    }
}
