//! What each colour is for, and which text can be read on it. Only the terminal's own colours are
//! used, so storr looks at home in any theme.

use ratatui::style::{Color, Modifier, Style};

/// The job a coloured area does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// A quarter of the folder or more.
    Large,
    Medium,
    /// Under 8% of the folder.
    Small,
    Selected,
    Message,
    /// Behind the path and the keys.
    Bar,
    /// Going to the bin.
    Marked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// The colours a terminal says it uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalColors {
    pub palette: [Rgb; 16],
    pub foreground: Rgb,
    pub background: Rgb,
}

/// What text on a coloured area is written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Background,
    Foreground,
    Palette(u8),
}

/// The ratatui names of the terminal's 16 colours, in the terminal's order.
const NAMES: [Color; 16] = [
    Color::Black,
    Color::Red,
    Color::Green,
    Color::Yellow,
    Color::Blue,
    Color::Magenta,
    Color::Cyan,
    Color::Gray,
    Color::DarkGray,
    Color::LightRed,
    Color::LightGreen,
    Color::LightYellow,
    Color::LightBlue,
    Color::LightMagenta,
    Color::LightCyan,
    Color::White,
];

impl Role {
    const ALL: [Role; 7] = [
        Role::Large,
        Role::Medium,
        Role::Small,
        Role::Selected,
        Role::Message,
        Role::Bar,
        Role::Marked,
    ];

    /// Its place among the terminal's 16 colours. `None` is the default text colour.
    fn slot(self) -> Option<usize> {
        match self {
            Role::Large => Some(12),
            Role::Medium => Some(6),
            Role::Small | Role::Bar => Some(8),
            Role::Selected => Some(13),
            Role::Marked => Some(3),
            Role::Message => None,
        }
    }
}

/// Areas with less contrast to the background than this have no visible shape.
const LEAST_CONTRAST: f64 = 1.3;

/// How much of the text colour is mixed into the background for [`Role::Bar`].
const BAR_MIX: f64 = 0.2;

pub struct Palette {
    fills: [Color; Role::ALL.len()],
    inks: [Ink; Role::ALL.len()],
    plain: bool,
}

impl Palette {
    /// `colors` is what the terminal answered, if it did. `no_color` leaves colours out altogether.
    pub fn new(colors: Option<&TerminalColors>, no_color: bool) -> Palette {
        let colors = colors.filter(|_| !no_color);
        // The background is as readable on a colour as that colour is as text.
        let mut fills = Role::ALL.map(|role| role.slot().map_or(Color::Reset, |slot| NAMES[slot]));
        let mut inks = [Ink::Background; Role::ALL.len()];
        if let Some(colors) = colors {
            for role in Role::ALL {
                let Some(slot) = role.slot() else { continue };
                let (fill, shown) = match role {
                    // None of the 16 is faint in every theme.
                    Role::Bar => {
                        let mixed = mix(colors.background, colors.foreground, BAR_MIX);
                        (Color::Rgb(mixed.0, mixed.1, mixed.2), mixed)
                    }
                    Role::Small => {
                        let slot = visible_slot(slot, colors);
                        (NAMES[slot], colors.palette[slot])
                    }
                    _ => (NAMES[slot], colors.palette[slot]),
                };
                fills[role as usize] = fill;
                inks[role as usize] = best_ink(shown, colors);
            }
        }
        Palette {
            fills,
            inks,
            plain: no_color,
        }
    }

    /// The colour of the area itself.
    pub fn fill(&self, role: Role) -> Color {
        if self.plain {
            Color::Reset
        } else {
            self.fills[role as usize]
        }
    }

    /// For text on that area.
    pub fn text(&self, role: Role) -> Style {
        let fill = self.fill(role);
        if self.plain && role == Role::Selected {
            // Without colours, the selected tile is an outline with nothing behind its text.
            return Style::new().fg(fill).bg(fill);
        }
        if self.plain && role == Role::Bar {
            // No bar either, or keys and the current folder would not stand out from it.
            return Style::new();
        }
        match self.inks[role as usize] {
            // Reversing is the only way to write in the terminal's background colour.
            Ink::Background => Style::new()
                .fg(fill)
                .bg(Color::Reset)
                .add_modifier(Modifier::REVERSED),
            Ink::Foreground => Style::new().fg(Color::Reset).bg(fill),
            Ink::Palette(slot) => Style::new().fg(NAMES[slot as usize]).bg(fill),
        }
    }

    /// True when colours were turned off with `NO_COLOR`.
    pub fn is_plain(&self) -> bool {
        self.plain
    }
}

/// The role of a tile that takes up this much of its folder, from 0 to 1.
pub fn role_for_share(share: f64) -> Role {
    if share >= 0.25 {
        Role::Large
    } else if share >= 0.08 {
        Role::Medium
    } else {
        Role::Small
    }
}

/// `slot`, unless it can't be told from the background. Then the quietest colour that can, and that
/// has no other job.
fn visible_slot(slot: usize, colors: &TerminalColors) -> usize {
    let visibility = |slot: usize| contrast(colors.palette[slot], colors.background);
    if visibility(slot) >= LEAST_CONTRAST {
        return slot;
    }
    let has_job = |slot: &usize| Role::ALL.iter().any(|role| role.slot() == Some(*slot));
    (0..NAMES.len())
        .filter(|slot| !has_job(slot) && visibility(*slot) >= LEAST_CONTRAST)
        .min_by(|a, b| visibility(*a).total_cmp(&visibility(*b)))
        .unwrap_or(slot)
}

/// `part` of `b` and the rest of `a`.
fn mix(a: Rgb, b: Rgb, part: f64) -> Rgb {
    let mix = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * part).round() as u8;
    Rgb(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

fn best_ink(tile: Rgb, colors: &TerminalColors) -> Ink {
    let palette = [0, 7, 15].map(|slot| (Ink::Palette(slot), colors.palette[slot as usize]));
    let mut best = (Ink::Background, contrast(tile, colors.background));
    for (ink, color) in [(Ink::Foreground, colors.foreground)]
        .into_iter()
        .chain(palette)
    {
        let contrast = contrast(tile, color);
        if contrast > best.1 {
            best = (ink, contrast);
        }
    }
    best.0
}

/// How well two colours can be told apart, from 1 to 21, as defined by the web's accessibility
/// guidelines (WCAG).
fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (brightness(a), brightness(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn brightness(Rgb(r, g, b): Rgb) -> f64 {
    let linear = |channel: u8| {
        let c = f64::from(channel) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

#[cfg(test)]
mod tests {
    use ratatui::style::Modifier;

    use super::*;

    fn rgb(hex: u32) -> Rgb {
        Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
    }

    /// The default colours of Windows Terminal.
    fn campbell() -> TerminalColors {
        let palette = [
            0x0C0C0C, 0xC50F1F, 0x13A10E, 0xC19C00, 0x0037DA, 0x881798, 0x3A96DD, 0xCCCCCC,
            0x767676, 0xE74856, 0x16C60C, 0xF9F1A5, 0x3B78FF, 0xB4009E, 0x61D6D6, 0xF2F2F2,
        ];
        TerminalColors {
            palette: palette.map(rgb),
            foreground: rgb(0xCCCCCC),
            background: rgb(0x0C0C0C),
        }
    }

    /// Catppuccin Mocha, a popular dark theme.
    fn mocha() -> TerminalColors {
        let palette = [
            0x45475A, 0xF38BA8, 0xA6E3A1, 0xF9E2AF, 0x89B4FA, 0xF5C2E7, 0x94E2D5, 0xBAC2DE,
            0x585B70, 0xF38BA8, 0xA6E3A1, 0xF9E2AF, 0x89B4FA, 0xF5C2E7, 0x94E2D5, 0xA6ADC8,
        ];
        TerminalColors {
            palette: palette.map(rgb),
            foreground: rgb(0xCDD6F4),
            background: rgb(0x1E1E2E),
        }
    }

    #[test]
    fn role_follows_share() {
        assert_eq!(role_for_share(1.0), Role::Large);
        assert_eq!(role_for_share(0.25), Role::Large);
        assert_eq!(role_for_share(0.249), Role::Medium);
        assert_eq!(role_for_share(0.08), Role::Medium);
        assert_eq!(role_for_share(0.079), Role::Small);
        assert_eq!(role_for_share(0.0), Role::Small);
    }

    #[test]
    fn ink_is_the_easiest_to_read() {
        // White on magenta (5.4 to 1) beats black (3.2 to 1).
        assert_eq!(best_ink(rgb(0xB4009E), &campbell()), Ink::Palette(15));
        assert_eq!(best_ink(rgb(0x767676), &campbell()), Ink::Background);
        // Dark text on this grey was hard to read in the demo.
        assert_eq!(best_ink(rgb(0x585B70), &mocha()), Ink::Foreground);
    }

    /// Solarized Dark, a popular theme whose bright black is its background.
    #[test]
    fn small_tiles_stand_out_from_the_background() {
        let palette = [
            0x073642, 0xDC322F, 0x859900, 0xB58900, 0x268BD2, 0xD33682, 0x2AA198, 0xEEE8D5,
            0x002B36, 0xCB4B16, 0x586E75, 0x657B83, 0x839496, 0x6C71C4, 0x93A1A1, 0xFDF6E3,
        ];
        let solarized = TerminalColors {
            palette: palette.map(rgb),
            foreground: rgb(0x839496),
            background: rgb(0x002B36),
        };
        let solarized = Palette::new(Some(&solarized), false);
        // The quietest color that can still be seen, which is this theme's grey.
        assert_eq!(solarized.fill(Role::Small), Color::LightGreen);
        assert_eq!(solarized.fill(Role::Large), Color::LightBlue);

        for usual in [campbell(), mocha()] {
            let palette = Palette::new(Some(&usual), false);
            assert_eq!(palette.fill(Role::Small), Color::DarkGray);
        }
    }

    /// The bar is barely there, but it can be seen and its text can be read.
    #[test]
    fn the_bar_is_faint_in_every_theme() {
        let light = TerminalColors {
            foreground: rgb(0x383A42),
            background: rgb(0xFAFAFA),
            ..campbell()
        };
        let solarized = TerminalColors {
            foreground: rgb(0x839496),
            background: rgb(0x002B36),
            ..campbell()
        };
        for colors in [campbell(), mocha(), light, solarized] {
            let palette = Palette::new(Some(&colors), false);
            let Color::Rgb(r, g, b) = palette.fill(Role::Bar) else {
                panic!("not a mix of the terminal's own colours");
            };
            let bar = Rgb(r, g, b);
            let visibility = contrast(bar, colors.background);
            assert!((LEAST_CONTRAST..2.0).contains(&visibility), "{visibility}");
            let ink = match best_ink(bar, &colors) {
                Ink::Background => colors.background,
                Ink::Foreground => colors.foreground,
                Ink::Palette(slot) => colors.palette[slot as usize],
            };
            assert!(contrast(bar, ink) >= 4.5, "{}", contrast(bar, ink));
        }
    }

    #[test]
    fn text_uses_the_chosen_ink() {
        let windows = Palette::new(Some(&campbell()), false);
        let white = Style::new().fg(Color::White).bg(Color::LightMagenta);
        assert_eq!(windows.text(Role::Selected), white);
        let reversed = Style::new().fg(Color::DarkGray).bg(Color::Reset).reversed();
        assert_eq!(windows.text(Role::Small), reversed);

        let dark = Palette::new(Some(&mocha()), false);
        let light = Style::new().fg(Color::Reset).bg(Color::DarkGray);
        assert_eq!(dark.text(Role::Small), light);
    }

    #[test]
    fn unknown_colours_use_the_background_as_ink() {
        let palette = Palette::new(None, false);

        for role in [
            Role::Large,
            Role::Medium,
            Role::Small,
            Role::Selected,
            Role::Message,
        ] {
            let style = palette.text(role);
            assert!(style.add_modifier.contains(Modifier::REVERSED));
            assert_eq!(style.fg, Some(palette.fill(role)));
        }
        assert_eq!(palette.fill(Role::Large), Color::LightBlue);
        assert_eq!(palette.fill(Role::Medium), Color::Cyan);
        assert_eq!(palette.fill(Role::Small), Color::DarkGray);
        assert_eq!(palette.fill(Role::Selected), Color::LightMagenta);
        assert_eq!(palette.fill(Role::Message), Color::Reset);
        // Nothing to mix, so the quietest of the 16.
        assert_eq!(palette.fill(Role::Bar), Color::DarkGray);
        assert!(!palette.is_plain());
    }

    #[test]
    fn no_color_means_none() {
        let palette = Palette::new(Some(&campbell()), true);

        for role in [
            Role::Large,
            Role::Medium,
            Role::Small,
            Role::Selected,
            Role::Message,
        ] {
            assert_eq!(palette.fill(role), Color::Reset);
            assert_eq!(palette.text(role).fg, Some(Color::Reset));
            assert_eq!(palette.text(role).bg, Some(Color::Reset));
        }
        assert_eq!(palette.text(Role::Bar), Style::new());
        assert!(palette.is_plain());
    }
}
