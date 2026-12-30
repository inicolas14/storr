//! Paints an [`App`]. Changes nothing, so the same state always gives the same picture.

use ratatui::buffer::Buffer;
use ratatui::style::{Modifier, Style};

use super::app::{App, GAP, Header, Notice, Progress, Tile, TileKey};
use super::canvas::Canvas;
use super::layout::Rect;
use super::palette::{Palette, Role, role_for_share};
use super::text::{characters, clean, count, fit, size, width};

/// Rows above and below the treemap.
pub const HEADER_ROWS: u16 = 3;
pub const FOOTER_ROWS: u16 = 2;

const SMALLEST_WINDOW: (u16, u16) = (30, 10);

/// Labels shorter than this say too little to be worth showing.
const SHORTEST_LABEL: usize = 3;

/// Marks what a shape on the canvas is, so that text only lands on its own tile.
const UNDER: u32 = 0;
const OVER: u32 = 1 << 16;
const MESSAGE: u32 = 1 << 17;

/// Draws everything. `clock` is a time in seconds that moves the wave of a running scan.
pub fn draw(app: &App, palette: &Palette, clock: f64, buffer: &mut Buffer) {
    let area = buffer.area;
    if area.width < SMALLEST_WINDOW.0 || area.height < SMALLEST_WINDOW.1 {
        if !area.is_empty() {
            let text = "Make the window bigger";
            buffer.set_stringn(0, 0, text, area.width.into(), Style::new());
        }
        return;
    }
    let header = app.header();
    draw_path(&header, palette, buffer);
    draw_status(app, &header, palette, clock, buffer);
    draw_treemap(app, palette, buffer);
    if app.zoom().is_none()
        && let Some(notice) = app.notice()
    {
        draw_notice(app, notice, buffer);
    }
    draw_footer(app, palette, buffer);
}

/// Draws text on a coloured label with half-character ends, and returns the column after it.
fn pill(buffer: &mut Buffer, x: u16, y: u16, text: &str, role: Role, palette: &Palette) -> u16 {
    let edge = Style::new().fg(palette.fill(role));
    let inside = palette.text(role).add_modifier(Modifier::BOLD);
    let room = usize::from(buffer.area.width.saturating_sub(x));
    let (x, _) = buffer.set_stringn(x, y, "▐", room, edge);
    let (x, _) = buffer.set_stringn(x, y, text, room.saturating_sub(2), inside);
    let (x, _) = buffer.set_stringn(x, y, "▌", room, edge);
    x
}

fn pill_width(text: &str) -> usize {
    width(text) + 2
}

fn draw_path(header: &Header, palette: &Palette, buffer: &mut Buffer) {
    const NAME: &str = "storr";
    let names: Vec<String> = header.path.iter().map(|name| clean(name)).collect();
    let after_name = pill(buffer, 1, 0, NAME, Role::Selected, palette) + 1;
    let room = usize::from(buffer.area.width.saturating_sub(after_name + 1));

    // Every pill is followed by a space. Leave out folders from the top until the rest fits.
    let needed = |from: usize| {
        let pills: usize = names[from..].iter().map(|name| pill_width(name) + 1).sum();
        pills - 1 + if from > 0 { 2 } else { 0 }
    };
    let last = names.len() - 1;
    let first = (0..last).find(|from| needed(*from) <= room).unwrap_or(last);
    let mut x = after_name;
    if first > 0 {
        buffer.set_string(x, 0, "…", Style::new());
        x += 2;
    }
    for (i, name) in names.iter().enumerate().skip(first) {
        let role = if i == last { Role::Large } else { Role::Small };
        let left = usize::from(buffer.area.width.saturating_sub(x + 1));
        x = pill(
            buffer,
            x,
            0,
            &fit(name, left.saturating_sub(2)),
            role,
            palette,
        ) + 1;
    }
}

fn draw_status(app: &App, header: &Header, palette: &Palette, clock: f64, buffer: &mut Buffer) {
    let items = if header.items == 1 { "item" } else { "items" };
    let kind = if header.shows_file_size {
        " of files"
    } else {
        ""
    };
    let total = size(header.total, app.units());
    let mut summary = format!("{total}{kind} in {} {items}", count(header.items as u64));
    if header.page > 1 {
        summary += &format!("  page {}", header.page);
    }
    let room = usize::from(buffer.area.width) - 2;
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let (x, _) = buffer.set_stringn(2, 1, summary, room, bold);
    let x = x + 2;

    let progress = match header.progress {
        Progress::None => {
            let mut notes = Vec::new();
            if !header.to_scale {
                notes.push("not to scale".to_owned());
            }
            if header.unread > 0 {
                let folders = if header.unread == 1 {
                    "folder"
                } else {
                    "folders"
                };
                let number = count(header.unread as u64);
                notes.push(format!("{number} {folders} couldn't be read"));
            }
            if let Some(missing) = header.not_visible {
                notes.push(format!(
                    "{} not visible to storr",
                    size(missing, app.units())
                ));
            }
            let room = usize::from(buffer.area.width.saturating_sub(x + 1));
            if room >= SHORTEST_LABEL {
                buffer.set_string(x, 1, fit(&notes.join("  "), room), Style::new());
            }
            return;
        }
        Progress::Percent(percent) => (f64::from(percent) / 100.0, format!("{percent}%")),
        Progress::Files(files) => (1.0, format!("{} files", count(files))),
    };
    let (part, label) = progress;
    let label_at = usize::from(buffer.area.width).saturating_sub(width(&label) + 2) as u16;
    if label_at <= x {
        return;
    }
    buffer.set_string(label_at, 1, &label, Style::new());
    let bar = x..label_at.saturating_sub(1);
    let done = x + (bar.len() as f64 * part) as u16;
    for x in bar {
        let (symbol, role) = if x < done {
            (wave(x, clock), Role::Selected)
        } else {
            ("▁", Role::Small)
        };
        let style = Style::new().fg(palette.fill(role));
        buffer.set_string(x, 1, symbol, style);
    }
}

fn wave(x: u16, clock: f64) -> &'static str {
    let height = ((f64::from(x) * 0.75 - clock * 9.0).sin() + 1.0) / 2.0;
    ["▂", "▃", "▄", "▅", "▆"][(height * 4.99) as usize]
}

/// A level of tiles, drawn as if it filled `frame`.
struct Level<'a> {
    tiles: &'a [Tile],
    /// Only one level at a time shows the selection.
    is_current: bool,
    frame: Rect,
    whole: Rect,
    first_owner: u32,
}

impl Level<'_> {
    fn place(&self, r: Rect) -> Rect {
        if self.frame == self.whole || self.whole.w <= 0.0 || self.whole.h <= 0.0 {
            return r;
        }
        let across = self.frame.w / self.whole.w;
        let down = self.frame.h / self.whole.h;
        Rect {
            x: self.frame.x + r.x * across,
            y: self.frame.y + r.y * down,
            w: r.w * across,
            h: r.h * down,
        }
    }

    fn shapes(&self, app: &App, palette: &Palette, canvas: &mut Canvas) {
        for (tile, owner) in self.tiles.iter().zip(self.first_owner..) {
            let r = without_gap(self.place(tile.rect.now()));
            let is_selected = self.is_current && app.selected() == Some(tile.key);
            let role = role_for_share(tile.share);
            let corner = tile.corner.value;
            if palette.is_plain() {
                canvas.fill(r, corner, owner, |_, _| role);
                if is_selected {
                    let inside = Rect {
                        x: r.x + 2.0,
                        y: r.y + 1.0,
                        w: r.w - 4.0,
                        h: r.h - 2.0,
                    };
                    canvas.fill(inside, corner - 2.0, owner, |_, _| Role::Selected);
                }
                continue;
            }
            // The whole tile at once. A colour that moves from one tile to the next would also touch
            // the ones in between, and hide names where it covers half a character.
            let role = if is_selected { Role::Selected } else { role };
            canvas.fill(r, corner, owner, |_, _| role);
        }
    }

    fn labels(&self, app: &App, palette: &Palette, canvas: &Canvas, buffer: &mut Buffer) {
        for (tile, owner) in self.tiles.iter().zip(self.first_owner..) {
            let r = self.place(tile.rect.now());
            // Half a character of space at the edge, and then a whole one. The same on the right,
            // but only if there is enough space.
            let left = ((r.x + 3.0) / 2.0).ceil();
            let columns = (((r.x + r.w - GAP.0) / 2.0).floor() - left).max(0.0) as usize;
            let columns = if columns > SHORTEST_LABEL {
                columns - 1
            } else {
                columns
            };
            if columns < SHORTEST_LABEL {
                continue;
            }
            let space_above = if r.h >= 8.0 { 2.0 } else { 0.0 };
            let mut row = ((r.y + space_above) / 2.0).ceil();
            let mut name = clean(&tile.name);
            if tile.key == TileKey::More && width(&name) > columns {
                // Only "+37", and nothing at all if that does not fit, because "+3…" is wrong.
                name.truncate(name.find(' ').unwrap_or(name.len()));
                if width(&name) > columns {
                    continue;
                }
            }
            if tile.is_folder {
                name.push('/');
            }
            let mut write = |text: &str, style: Modifier| {
                if row >= 0.0 && left >= 0.0 {
                    let at = (left as u16, row as u16);
                    write_on(canvas, buffer, palette, owner, at, text, style);
                }
                row += 1.0;
            };
            write(&fit(&name, columns), Modifier::BOLD);
            if r.h >= 5.0 {
                let bytes = size(tile.size, app.units());
                let with_share = format!("{bytes}  {}", percent(tile.share));
                // Half a number would be misleading, so these are never cut.
                let fitting = [with_share, bytes]
                    .into_iter()
                    .find(|t| width(t) <= columns);
                write(&fitting.unwrap_or_default(), Modifier::empty());
            }
        }
    }
}

fn percent(share: f64) -> String {
    let percent = (share * 100.0).round();
    if percent < 1.0 && share > 0.0 {
        return "<1%".into();
    }
    format!("{percent}%")
}

fn without_gap(r: Rect) -> Rect {
    Rect {
        w: r.w - GAP.0,
        h: r.h - GAP.1,
        ..r
    }
}

/// Writes text on a shape, leaving out characters that something else covers.
fn write_on(
    canvas: &Canvas,
    buffer: &mut Buffer,
    palette: &Palette,
    owner: u32,
    (mut column, row): (u16, u16),
    text: &str,
    modifier: Modifier,
) {
    for (character, width) in characters(text) {
        let next = column.saturating_add(width as u16);
        let below = canvas
            .owner(column, row)
            .filter(|(found, _)| *found == owner);
        let is_free = |column| canvas.owner(column, row) == below;
        if let Some((_, role)) = below
            && (column..next).all(is_free)
            && next <= buffer.area.width
        {
            let style = palette.text(role).add_modifier(modifier);
            buffer.set_string(column, row + HEADER_ROWS, character, style);
        }
        column = next;
    }
}

fn draw_treemap(app: &App, palette: &Palette, buffer: &mut Buffer) {
    let columns = buffer.area.width;
    let rows = buffer.area.height - HEADER_ROWS - FOOTER_ROWS;
    let mut canvas = Canvas::new(columns, rows);
    let level = |tiles, is_current, frame, first_owner| Level {
        tiles,
        is_current,
        frame,
        whole: app.area(),
        first_owner,
    };
    let levels = match app.zoom() {
        None => vec![level(app.tiles(), true, app.area(), UNDER)],
        Some(zoom) => {
            let (under, over) = if zoom.inward {
                (zoom.others.as_slice(), app.tiles())
            } else {
                (app.tiles(), zoom.others.as_slice())
            };
            vec![
                level(under, !zoom.inward, app.area(), UNDER),
                level(over, zoom.inward, zoom.rect.now(), OVER),
            ]
        }
    };
    for level in &levels {
        if level.first_owner == OVER {
            // Make room, with a gap around it.
            canvas.clear(Rect {
                x: level.frame.x - GAP.0,
                y: level.frame.y - GAP.1,
                w: level.frame.w + GAP.0,
                h: level.frame.h + GAP.1,
            });
        }
        level.shapes(app, palette, &mut canvas);
    }
    let message = app.message().map(|text| {
        let text = fit(text, usize::from(columns) - 6);
        // Two characters of space on both sides, and three rows tall.
        let space = width(&text) as u16 + 4;
        let left = (columns - space) / 2;
        let shape = Rect {
            x: f64::from(left) * 2.0,
            y: f64::from(rows.saturating_sub(3)) * 2.0,
            w: f64::from(space) * 2.0,
            h: 6.0,
        };
        canvas.clear(Rect {
            x: shape.x - GAP.0,
            y: shape.y - GAP.1,
            w: shape.w + GAP.0 * 2.0,
            h: shape.h + GAP.1,
        });
        canvas.fill(shape, 5.0, MESSAGE, |_, _| Role::Message);
        (text, (left + 2, rows.saturating_sub(2)))
    });

    canvas.paint(buffer, HEADER_ROWS, palette);
    for level in &levels {
        level.labels(app, palette, &canvas, buffer);
    }
    if let Some((text, at)) = message {
        write_on(&canvas, buffer, palette, MESSAGE, at, &text, Modifier::BOLD);
    }
}

fn draw_notice(app: &App, notice: Notice, buffer: &mut Buffer) {
    let (title, reason) = match notice {
        Notice::Empty => ("This folder is empty", None),
        Notice::NoDrives => ("No drives found", None),
        Notice::Unreadable(reason) if app.is_whole_drive() => {
            ("Can't read this drive", Some(reason))
        }
        Notice::Unreadable(reason) => ("Can't read this folder", Some(reason)),
    };
    let area = buffer.area;
    let middle = HEADER_ROWS + (area.height - HEADER_ROWS - FOOTER_ROWS) / 2;
    let mut line = |y: u16, text: &str, style| {
        let text = fit(text, usize::from(area.width) - 4);
        let x = (area.width - width(&text) as u16) / 2;
        buffer.set_string(x, y, text, style);
    };
    line(middle - 1, title, Style::new().add_modifier(Modifier::BOLD));
    if let Some(reason) = reason {
        line(middle, &clean(reason.as_ref()), Style::new());
    }
}

fn draw_footer(app: &App, palette: &Palette, buffer: &mut Buffer) {
    // With the ones that are left out first in a narrow window getting the highest numbers.
    let mut keys = vec![("←↑↓→ move", 2), ("⏎ open", 1)];
    if app.can_go_back() {
        keys.push(("bksp up", 3));
    }
    if app.is_among_drives() {
        keys.push(("r refresh", 5));
    } else {
        keys.extend([("s size", 4), ("r rescan", 5)]);
    }
    keys.push(("q quit", 0));
    let needed =
        |keys: &[(&str, u8)]| -> usize { keys.iter().map(|(text, _)| pill_width(text) + 1).sum() };
    while needed(&keys) + 1 > buffer.area.width.into() && keys.len() > 1 {
        let least = (0..keys.len()).max_by_key(|i| keys[*i].1);
        keys.remove(least.expect("there are keys"));
    }
    let mut x = 1;
    for (text, _) in keys {
        x = pill(
            buffer,
            x,
            buffer.area.height - 1,
            text,
            Role::Small,
            palette,
        ) + 1;
    }
}
