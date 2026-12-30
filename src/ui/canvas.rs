//! Draws shapes at twice the resolution of the characters, using quarter-block symbols.

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Style};

use super::layout::Rect;
use super::palette::{Palette, Role};

/// Which quarters are filled, as bits: top left 1, top right 2, bottom left 4, bottom right 8.
const QUARTERS: [&str; 16] = [
    " ", "▘", "▝", "▀", "▖", "▌", "▞", "▛", "▗", "▚", "▐", "▜", "▄", "▙", "▟", "█",
];

/// What a pixel belongs to, and its colour.
type Pixel = Option<(u32, Role)>;

pub struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<Pixel>,
}

impl Canvas {
    pub fn new(columns: u16, rows: u16) -> Self {
        let (width, height) = (usize::from(columns) * 2, usize::from(rows) * 2);
        Self {
            width,
            height,
            pixels: vec![None; width * height],
        }
    }

    /// Fills a rectangle with rounded corners. `role` picks the colour at each point. `owner` is
    /// for finding out later which shape ended up on top.
    pub fn fill(&mut self, r: Rect, corner: f64, owner: u32, role: impl Fn(f64, f64) -> Role) {
        let (left, top) = (r.x.round(), r.y.round());
        let (right, bottom) = ((r.x + r.w).round(), (r.y + r.h).round());
        let corner = corner.min((right - left) / 2.0).min(bottom - top).max(0.0);
        self.each(r, |x, y, pixel| {
            // Distances into the corner. Pixels are twice as tall as wide.
            let across = (corner - (x - left).min(right - x)).max(0.0);
            let down = (corner - 2.0 * (y - top).min(bottom - y)).max(0.0);
            if corner == 0.0 || across.hypot(down) <= corner {
                *pixel = Some((owner, role(x, y)));
            }
        });
    }

    pub fn clear(&mut self, r: Rect) {
        self.each(r, |_, _, pixel| *pixel = None);
    }

    /// Visits the pixels of `r` that are on the canvas, with the position of their centres.
    fn each(&mut self, r: Rect, mut visit: impl FnMut(f64, f64, &mut Pixel)) {
        let (left, top) = (r.x.round(), r.y.round());
        let (right, bottom) = ((r.x + r.w).round(), (r.y + r.h).round());
        // Written so that it also turns away numbers that are not numbers.
        if !(left < right && top < bottom) {
            return;
        }
        let on = |value: f64, limit: usize| value.clamp(0.0, limit as f64) as usize;
        let columns = on(left, self.width)..on(right, self.width);
        for y in on(top, self.height)..on(bottom, self.height) {
            let row = &mut self.pixels[y * self.width..][columns.clone()];
            for (x, pixel) in columns.clone().zip(row) {
                visit(x as f64 + 0.5, y as f64 + 0.5, pixel);
            }
        }
    }

    fn cell(&self, column: u16, row: u16) -> Option<[Pixel; 4]> {
        let (x, y) = (usize::from(column) * 2, usize::from(row) * 2);
        if x >= self.width || y >= self.height {
            return None;
        }
        let at = y * self.width + x;
        let below = at + self.width;
        Some([at, at + 1, below, below + 1].map(|i| self.pixels[i]))
    }

    /// What covers a character, if a single shape in a single colour covers all of it. Text can
    /// only be written there.
    pub fn owner(&self, column: u16, row: u16) -> Option<(u32, Role)> {
        let [first, rest @ ..] = self.cell(column, row)?;
        first.filter(|_| rest.iter().all(|pixel| *pixel == first))
    }

    /// Puts the canvas into `buffer`, starting at row `top`. Empty characters are left alone, and
    /// so is the selection when there are no colours to show it with.
    pub fn paint(&self, buffer: &mut Buffer, top: u16, palette: &Palette) {
        let area = buffer.area;
        for row in 0..area.height.saturating_sub(top) {
            for column in 0..area.width {
                let Some(cell) = self.cell(column, row) else {
                    break;
                };
                let colors = cell.map(|pixel| {
                    let (_, role) = pixel?;
                    let see_through = palette.is_plain() && role == Role::Selected;
                    (!see_through).then(|| palette.fill(role))
                });
                if let Some((symbol, style)) = quarters(colors) {
                    buffer[(area.x + column, area.y + top + row)]
                        .set_symbol(symbol)
                        .set_style(style);
                }
            }
        }
    }
}

/// A character can only show two colours. Where three meet, the most common one stays, and gaps
/// win over the others.
fn quarters(colors: [Option<Color>; 4]) -> Option<(&'static str, Style)> {
    let count = |color: Color| colors.iter().filter(|c| **c == Some(color)).count();
    let mut front = colors.into_iter().flatten().max_by_key(|c| count(*c))?;
    let mut back = Color::Reset;
    if !colors.contains(&None) {
        back = colors
            .into_iter()
            .flatten()
            .find(|c| *c != front)
            .unwrap_or(back);
        if back == Color::Reset && count(front) < 4 {
            // The default text colour can only be used in front.
            (front, back) = (back, front);
        }
    }
    let bits = (0..4)
        .filter(|i| colors[*i] == Some(front))
        .fold(0, |bits, i| bits | 1 << i);
    Some((QUARTERS[bits], Style::new().fg(front).bg(back)))
}

#[cfg(test)]
mod tests {
    use ratatui::layout::Rect as Cells;
    use ratatui::style::Color;

    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    fn painted(canvas: &Canvas, columns: u16, rows: u16) -> Buffer {
        let mut buffer = Buffer::empty(Cells::new(0, 0, columns, rows));
        canvas.paint(&mut buffer, 0, &Palette::new(None, false));
        buffer
    }

    fn symbols(canvas: &Canvas, columns: u16, rows: u16) -> Vec<String> {
        let buffer = painted(canvas, columns, rows);
        let row = |y| (0..columns).map(|x| buffer[(x, y)].symbol()).collect();
        (0..rows).map(row).collect()
    }

    fn one_fill(columns: u16, rows: u16, r: Rect, corner: f64) -> Vec<String> {
        let mut canvas = Canvas::new(columns, rows);
        canvas.fill(r, corner, 1, |_, _| Role::Large);
        symbols(&canvas, columns, rows)
    }

    #[test]
    fn half_blocks() {
        assert_eq!(one_fill(1, 1, rect(0.0, 0.0, 1.0, 1.0), 0.0), ["▘"]);
        assert_eq!(one_fill(1, 1, rect(0.0, 0.0, 2.0, 2.0), 0.0), ["█"]);
        assert_eq!(one_fill(1, 1, rect(0.0, 0.0, 1.0, 2.0), 0.0), ["▌"]);
        assert_eq!(one_fill(1, 1, rect(0.0, 1.0, 2.0, 1.0), 0.0), ["▄"]);
        assert_eq!(one_fill(1, 1, rect(1.0, 1.0, 1.0, 1.0), 0.0), ["▗"]);
    }

    #[test]
    fn corners_are_cut() {
        let all = rect(0.0, 0.0, 12.0, 8.0);
        assert_eq!(
            one_fill(6, 4, all, 3.0),
            ["▟████▙", "██████", "██████", "▜████▛"]
        );
        assert_eq!(one_fill(6, 4, all, 0.0), ["██████"; 4]);
    }

    #[test]
    fn drawing_outside_is_ignored() {
        let around = rect(-50.0, -50.0, 500.0, 500.0);
        assert_eq!(one_fill(3, 2, around, 8.0), ["███"; 2]);
        for r in [
            rect(-10.0, 0.0, 5.0, 4.0),
            rect(6.0, 0.0, 9.0, 4.0),
            rect(0.0, 4.0, 6.0, 9.0),
            rect(0.0, -9.0, 6.0, 9.0),
            rect(3.0, 3.0, -2.0, -2.0),
            rect(f64::NAN, 0.0, 6.0, 4.0),
            rect(1e300, 1e300, 1e300, 1e300),
        ] {
            assert_eq!(one_fill(3, 2, r, 3.0), ["   "; 2], "{r:?}");
        }
        let mut canvas = Canvas::new(3, 2);
        canvas.fill(around, 0.0, 1, |_, _| Role::Large);
        canvas.clear(rect(100.0, 0.0, 5.0, 5.0));
        assert_eq!(symbols(&canvas, 3, 2), ["███"; 2]);
        assert_eq!(canvas.owner(3, 0), None);
        assert_eq!(canvas.owner(0, 2), None);
        // A window that shrank between measuring and drawing.
        painted(&canvas, 1, 1);
        painted(&Canvas::new(0, 0), 2, 2);
    }

    #[test]
    fn two_colours_share_a_cell() {
        let mut canvas = Canvas::new(1, 1);
        canvas.fill(rect(0.0, 0.0, 2.0, 2.0), 0.0, 1, |x, _| {
            if x < 1.0 {
                Role::Selected
            } else {
                Role::Medium
            }
        });

        let buffer = painted(&canvas, 1, 1);

        let cell = &buffer[(0, 0)];
        let colors = [cell.fg, cell.bg];
        assert!(["▌", "▐"].contains(&cell.symbol()));
        assert!(colors.contains(&Color::LightMagenta) && colors.contains(&Color::Cyan));
        assert_eq!(canvas.owner(0, 0), None);
    }

    /// The selected tile is an outline when there are no colours to tell it apart.
    #[test]
    fn selected_is_see_through_without_colours() {
        let mut canvas = Canvas::new(2, 1);
        canvas.fill(rect(0.0, 0.0, 4.0, 2.0), 0.0, 1, |x, _| {
            if x < 1.0 { Role::Small } else { Role::Selected }
        });
        let mut buffer = Buffer::empty(Cells::new(0, 0, 2, 1));
        canvas.paint(&mut buffer, 0, &Palette::new(None, true));

        assert_eq!(buffer[(0, 0)].symbol(), "▌");
        assert_eq!(buffer[(1, 0)].symbol(), " ");
        assert_eq!(canvas.owner(1, 0), Some((1, Role::Selected)));
    }

    #[test]
    fn gap_wins_over_neighbour() {
        let mut canvas = Canvas::new(1, 1);
        canvas.fill(rect(0.0, 0.0, 2.0, 1.0), 0.0, 1, |_, _| Role::Large);
        canvas.fill(rect(0.0, 1.0, 1.0, 1.0), 0.0, 2, |_, _| Role::Small);

        let buffer = painted(&canvas, 1, 1);

        let cell = &buffer[(0, 0)];
        assert_eq!(
            (cell.symbol(), cell.fg, cell.bg),
            ("▀", Color::LightBlue, Color::Reset)
        );
    }

    #[test]
    fn owner_needs_the_whole_cell() {
        let mut canvas = Canvas::new(3, 1);
        canvas.fill(rect(0.0, 0.0, 3.0, 2.0), 0.0, 7, |_, _| Role::Small);

        assert_eq!(canvas.owner(0, 0), Some((7, Role::Small)));
        assert_eq!(canvas.owner(1, 0), None);
        assert_eq!(canvas.owner(2, 0), None);

        canvas.clear(rect(0.0, 0.0, 1.0, 1.0));
        assert_eq!(canvas.owner(0, 0), None);
    }

    #[test]
    fn paints_below_the_top() {
        let mut canvas = Canvas::new(1, 1);
        canvas.fill(rect(0.0, 0.0, 2.0, 2.0), 0.0, 1, |_, _| Role::Large);
        let mut buffer = Buffer::empty(Cells::new(0, 0, 1, 3));
        canvas.paint(&mut buffer, 2, &Palette::new(None, false));
        assert_eq!(buffer[(0, 0)].symbol(), " ");
        assert_eq!(buffer[(0, 2)].symbol(), "█");
    }
}
