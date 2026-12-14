//! Colors and screen-owned themes.
//!
//! Cells reference named [ThemeColor] slots (not raw RGB) so the whole app
//! can be re-themed by swapping the [Theme] on the context.

use std::fmt;

/// True RGB color packed into 32 bits.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Color(pub u32);

impl Color {
    pub const BLACK: Color = Color(0x000000);
    pub const RED: Color = Color(0xCD0000);
    pub const GREEN: Color = Color(0x00CD00);
    pub const YELLOW: Color = Color(0xCDCD00);
    pub const BLUE: Color = Color(0x0000EE);
    pub const MAGENTA: Color = Color(0xCD00CD);
    pub const CYAN: Color = Color(0x00CDCD);
    pub const WHITE: Color = Color(0xE5E5E5);

    /// Create a true RGB color.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color(((r as u32) << 16) | ((g as u32) << 8) | b as u32)
    }

    pub const fn to_rgb(self) -> (u8, u8, u8) {
        let v = self.0;
        ((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    /// Map to the nearest 256-color index (6x6x6 cube or grayscale ramp).
    pub fn to_256(self) -> u8 {
        let (r, g, b) = self.to_rgb();

        // Nearest in the 6x6x6 color cube
        let (qr, qg, qb) = (cube_level(r), cube_level(g), cube_level(b));
        let cube_idx: u8 = 16 + qr * 36 + qg * 6 + qb;
        let cube_d = sq_dist(r, g, b, cube_val(qr), cube_val(qg), cube_val(qb));

        // Nearest in the 24-step grayscale ramp (232-255)
        let avg: u8 = ((r as u16 + g as u16 + b as u16) / 3) as u8;
        let gi: u8 = if avg > 238 {
            23
        } else if avg < 13 {
            0
        } else {
            ((avg as u16 - 3) / 10) as u8
        };
        let gv: u8 = (8 + gi as u16 * 10) as u8;
        let gray_d = sq_dist(r, g, b, gv, gv, gv);

        if gray_d < cube_d { 232 + gi } else { cube_idx }
    }

}

impl fmt::Display for Color {
    /// Formats as the ANSI 24-bit color triple "r;g;b".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (r, g, b) = self.to_rgb();
        write!(f, "{r};{g};{b}")
    }
}

impl fmt::Debug for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Color({:06X})", self.0)
    }
}

fn cube_level(v: u8) -> u8 {
    if v < 48 {
        0
    } else if v < 115 {
        1
    } else if v < 155 {
        2
    } else if v < 195 {
        3
    } else if v < 235 {
        4
    } else {
        5
    }
}

fn cube_val(l: u8) -> u8 {
    if l == 0 { 0 } else { l * 40 + 55 }
}

fn sq_dist(r1: u8, g1: u8, b1: u8, r2: u8, g2: u8, b2: u8) -> u32 {
    let dr = r1 as i32 - r2 as i32;
    let dg = g1 as i32 - g2 as i32;
    let db = b1 as i32 - b2 as i32;
    (dr * dr + dg * dg + db * db) as u32
}

/// Named theme color slots. Cells reference these by index instead of raw RGB.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum ThemeColor {
    /// Default text
    #[default]
    Text = 0,
    /// Base bg
    Base1 = 1,
    /// Darker (elevation/nesting)
    Base2 = 2,
    /// Darkest
    Base3 = 3,
    /// Primary action
    Primary = 4,
    Secondary = 5,
    Accent = 6,
}

impl ThemeColor {
    pub fn resolve(self, theme: &Theme) -> Color {
        theme.colors[self as usize]
    }
}

/// Screen-owned theme: 7 color slots in [ThemeColor] index order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Theme {
    colors: [Color; 7],
}

impl Theme {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        text: Color,
        base1: Color,
        base2: Color,
        base3: Color,
        primary: Color,
        secondary: Color,
        accent: Color,
    ) -> Theme {
        Theme {
            colors: [text, base1, base2, base3, primary, secondary, accent],
        }
    }

    pub const NORD: Theme = Theme::new(
        Color(0xECEFF4),
        Color(0x2E3440),
        Color(0x3B4252),
        Color(0x434C5E),
        Color(0x88C0D0),
        Color(0x81A1C1),
        Color(0xA3BE8C),
    );
    pub const DRACULA: Theme = Theme::new(
        Color(0xF8F8F2),
        Color(0x282A36),
        Color(0x343746),
        Color(0x424450),
        Color(0xBD93F9),
        Color(0x6272A4),
        Color(0x8BE9FD),
    );
    pub const AYU_MIRAGE: Theme = Theme::new(
        Color(0xCCCAC2),
        Color(0x1F2430),
        Color(0x232834),
        Color(0x2A2F3A),
        Color(0x5CCFE6),
        Color(0xAAD94C),
        Color(0xFFCC66),
    );
    pub const CATPPUCCIN_MOCHA: Theme = Theme::new(
        Color(0xCDD6F4),
        Color(0x1E1E2E),
        Color(0x181825),
        Color(0x11111B),
        Color(0x89B4FA),
        Color(0xB4BEFE),
        Color(0xF5C2E7),
    );
    pub const CATPPUCCIN_LATTE: Theme = Theme::new(
        Color(0x4C4F69),
        Color(0xEFF1F5),
        Color(0xE6E9EF),
        Color(0xDCE0E8),
        Color(0x1E66F5),
        Color(0x7287FD),
        Color(0xEA76CB),
    );
}

impl Default for Theme {
    fn default() -> Self {
        Theme::NORD
    }
}
