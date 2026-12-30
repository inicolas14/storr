//! Paints an [`App`]. Changes nothing, so the same state always gives the same picture.

use std::path::MAIN_SEPARATOR;

use ratatui::buffer::Buffer;
use ratatui::style::{Modifier, Style};

use super::app::{App, GAP, Header, Mark, Notice, Panel, PanelState, Progress, Row, Tile, TileKey};
use super::canvas::Canvas;
use super::layout::Rect;
use super::palette::{Palette, Role, role_for_share};
use super::text::{characters, clean, count, fit, fit_path, root_name, size, width};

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
    if is_too_small((area.width, area.height)) {
        if !area.is_empty() {
            let text = "Make the window bigger";
            buffer.set_stringn(0, 0, text, area.width.into(), Style::new());
        }
        return;
    }
    let header = app.header();
    draw_path(app, &header, palette, buffer);
    draw_status(app, &header, palette, clock, buffer);
    draw_treemap(app, palette, buffer);
    if app.zoom().is_none()
        && let Some(notice) = app.notice()
    {
        draw_notice(app, notice, buffer);
    }
    if let Some(panel) = app.panel() {
        draw_panel(app, panel, palette, clock, buffer);
    }
    draw_footer(app, palette, buffer);
}

fn is_too_small(window: (u16, u16)) -> bool {
    window.0 < SMALLEST_WINDOW.0 || window.1 < SMALLEST_WINDOW.1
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

/// For the half characters where a highlighted part begins or ends in the bar. The bar can be drawn
/// by reversing, which would turn them inside out.
fn edge_on_bar(palette: &Palette) -> Style {
    Style::new()
        .fg(palette.fill(Role::Large))
        .bg(palette.fill(Role::Bar))
        .remove_modifier(Modifier::REVERSED)
}

/// The start of the path, where storr's own name leads to the drives.
const NAME: &str = "storr";
const NAME_AT: u16 = 1;

/// A folder in the path.
struct Tab {
    text: String,
    at: u16,
    /// How many folders up it is from the current one.
    levels_up: usize,
}

/// The path, as far as it fits.
struct Path {
    /// Where the bar with all tabs begins.
    at: u16,
    /// False if folders at the start had to be left out.
    is_whole: bool,
    /// The last one is the current folder.
    tabs: Vec<Tab>,
}

impl Path {
    fn new(header: &Header, separator: char, columns: u16) -> Path {
        let names: Vec<String> = header.path.iter().map(|name| clean(name)).collect();
        let last = names.len() - 1;
        let at = NAME_AT + width(NAME) as u16 + 3;
        // Without the edges of the bar, and with a column of space after it.
        let room = usize::from(columns.saturating_sub(at + 3));

        // Leave out folders from the top until the rest fits.
        let with_joint = |name: &String| width(name) + joint(name, separator).len() + 1;
        let left_out = |from: usize| {
            if from > 0 {
                with_joint(&"…".into())
            } else {
                0
            }
        };
        let needed = |from: usize| {
            let before: usize = names[from..last].iter().map(with_joint).sum();
            left_out(from) + before + width(&names[last])
        };
        let first = (0..last).find(|from| needed(*from) <= room).unwrap_or(last);

        let mut used = left_out(first);
        let mut tabs = Vec::new();
        for (i, name) in names.iter().enumerate().skip(first) {
            tabs.push(Tab {
                text: fit(name, room.saturating_sub(used)),
                at: at + 1 + used as u16,
                levels_up: last - i,
            });
            used += with_joint(name);
        }
        Path {
            at,
            is_whole: first == 0,
            tabs,
        }
    }
}

/// What comes between a folder and the next one, apart from the column in which that begins.
fn joint(name: &str, separator: char) -> &'static str {
    match separator {
        // The top folder on Linux is called "/".
        _ if name.ends_with(separator) => "",
        '/' => " /",
        _ => r" \",
    }
}

fn draw_path(app: &App, header: &Header, palette: &Palette, buffer: &mut Buffer) {
    pill(buffer, NAME_AT, 0, NAME, Role::Selected, palette);
    let path = Path::new(header, app.separator(), buffer.area.width);
    let (current, others) = path.tabs.split_last().expect("a path is never empty");
    let quiet = palette.text(Role::Bar);
    let bar = palette.fill(Role::Bar);
    let mut write = |x: u16, text: &str, style| {
        let room = buffer.area.width.saturating_sub(x);
        buffer.set_stringn(x, 0, text, room.into(), style).0
    };

    let mut is_first = true;
    let cut = (!path.is_whole).then_some(("…", path.at + 1));
    let others = others.iter().map(|tab| (tab.text.as_str(), tab.at));
    for (text, at) in cut.into_iter().chain(others) {
        if is_first && !palette.is_plain() {
            write(path.at, "▐", Style::new().fg(bar));
        }
        is_first = false;
        let after = write(at, text, quiet);
        write(after, &format!("{} ", joint(text, app.separator())), quiet);
    }
    // The current folder begins in the bar, not next to it.
    let edge = Style::new().fg(palette.fill(Role::Large));
    let joined = if is_first { edge } else { edge_on_bar(palette) };
    write(current.at - 1, "▐", joined);
    let active = palette.text(Role::Large).add_modifier(Modifier::BOLD);
    let after = write(current.at, &current.text, active);
    write(after, "▌", edge);
}

/// How many folders up a click on the path leads, if there is another folder in that column.
/// `window` is its number of columns and rows.
pub fn levels_up_at(app: &App, window: (u16, u16), column: u16) -> Option<usize> {
    if is_too_small(window) || app.is_among_drives() {
        return None;
    }
    let header = app.header();
    let is_on = |at: u16, text: &str| (at..at + width(text) as u16).contains(&column);
    if is_on(NAME_AT + 1, NAME) {
        return Some(header.path.len());
    }
    let path = Path::new(&header, app.separator(), window.0);
    let tab = path.tabs.iter().find(|tab| is_on(tab.at, &tab.text))?;
    (tab.levels_up > 0).then_some(tab.levels_up)
}

fn draw_status(app: &App, header: &Header, palette: &Palette, clock: f64, buffer: &mut Buffer) {
    let kind = if header.shows_file_size {
        " of files"
    } else {
        ""
    };
    let total = size(header.total, app.units());
    let mut summary = format!("{total}{kind} in {}", items(header.items));
    if header.page > 1 {
        summary += &format!("  page {}", header.page);
    }
    let room = usize::from(buffer.area.width) - 2;
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let (x, _) = buffer.set_stringn(2, 1, summary, room, bold);
    let mut x = x + 2;

    let (marked, bytes) = header.marked;
    let bytes = size(bytes, app.units());
    let whole = format!("✓ {bytes} in {} marked", items(marked));
    let room = usize::from(buffer.area.width.saturating_sub(x + 1));
    let mut fitting = [whole, format!("✓ {bytes}")].into_iter();
    if marked > 0
        && let Some(text) = fitting.find(|text| width(text) <= room)
    {
        x = buffer.set_stringn(x, 1, text, room, bold).0 + 2;
    }

    let progress = match header.progress {
        Progress::None => {
            let mut notes = Vec::new();
            if header.in_bin > 0 {
                let bytes = size(header.in_bin, app.units());
                notes.push(format!("{bytes} still in {}", app.bin()));
            }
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

fn items(number: usize) -> String {
    let items = if number == 1 { "item" } else { "items" };
    format!("{} {items}", count(number as u64))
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
            let role = match tile.mark {
                Mark::No => role_for_share(tile.share),
                Mark::Yes | Mark::Inside => Role::Marked,
            };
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
            if tile.mark != Mark::No {
                name.insert_str(0, "✓ ");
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
    // The panel has a place of its own for messages.
    let message = app.message().filter(|_| app.panel().is_none());
    let message = message.map(|text| {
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

/// Wider lists are harder to read.
const WIDEST_PANEL: u16 = 90;

/// Rows of the panel that are not part of the list: two edges, the summary, and space above that.
const PANEL_EXTRA: u16 = 4;

fn draw_panel(app: &App, panel: &Panel, palette: &Palette, clock: f64, buffer: &mut Buffer) {
    let rows = buffer.area.height - HEADER_ROWS - FOOTER_ROWS;
    // With a column of space on both sides, so that it does not touch the tiles.
    let columns = (buffer.area.width - 2).min(WIDEST_PANEL + 2);
    let kept = panel.rows.iter().filter(|row| kept_reason(row).is_some());
    let lines = panel.rows.len() + kept.count();
    let height = rows.min((lines as u16).saturating_add(PANEL_EXTRA));

    // Drawn on its own first, so that a part of it can be shown while it slides in.
    let mut own = Buffer::empty(ratatui::layout::Rect::new(0, 0, columns, height));
    draw_panel_frame(app, panel, &mut own);
    draw_panel_list(app, panel, palette, clock, &mut own);

    let left = (buffer.area.width - columns) / 2;
    let below = (panel.slide.value / 2.0).round();
    let top = f64::from(HEADER_ROWS + (rows - height) / 2) + below;
    let top = top.max(f64::from(HEADER_ROWS)) as u16;
    for y in 0..height.min((HEADER_ROWS + rows).saturating_sub(top)) {
        if left > 0 && width(buffer[(left - 1, top + y)].symbol()) > 1 {
            // Half of this character would be under the panel.
            buffer[(left - 1, top + y)].set_symbol(" ");
        }
        for x in 0..columns {
            buffer[(left + x, top + y)] = own[(x, y)].clone();
        }
    }
}

fn draw_panel_frame(app: &App, panel: &Panel, own: &mut Buffer) {
    let (last_column, last_row) = (own.area.width - 2, own.area.height - 1);
    let inside = usize::from(last_column - 2);
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let line = "─".repeat(inside);
    own.set_string(1, 0, format!("╭{line}╮"), Style::new());
    own.set_string(1, last_row, format!("╰{line}╯"), Style::new());
    for y in 1..last_row {
        own.set_string(1, y, "│", Style::new());
        own.set_string(last_column, y, "│", Style::new());
    }
    let title = match panel.state {
        PanelState::Review => format!("Move to the {}?", app.bin()),
        PanelState::Moving(_) => format!("Moving to the {}", app.bin()),
        PanelState::Finished => "Some items stayed".into(),
    };
    let title = format!(" {} ", fit(&title, inside.saturating_sub(4)));
    own.set_string(3, 0, title, bold);

    let is_moved = |row: &&Row| row.result == Some(Ok(()));
    let moved = panel.rows.iter().filter(is_moved).count();
    let (text, style) = match (app.message(), panel.state) {
        (Some(message), _) => (message.to_owned(), bold),
        (_, PanelState::Review) => {
            let sizes = panel.rows.iter().map(|row| row.size);
            let bytes = size(sizes.fold(0, u64::saturating_add), app.units());
            let total = format!("{bytes} in {}", items(panel.rows.len()));
            let whole = format!("{total}. The space is free once you empty the bin.");
            let fits = width(&whole) <= inside - 2;
            (if fits { whole } else { total }, Style::new())
        }
        (_, PanelState::Moving(_)) if panel.is_stopping => {
            ("Stopping after this one".into(), Style::new())
        }
        (_, PanelState::Moving(at)) => {
            let text = format!("Moving {} of {}", at + 1, panel.rows.len());
            (text, Style::new())
        }
        (_, PanelState::Finished) => {
            let kept = panel.rows.len() - moved;
            (
                format!("{} moved, {kept} stayed", items(moved)),
                Style::new(),
            )
        }
    };
    own.set_string(3, last_row - 1, fit(&text, inside - 2), style);
}

fn kept_reason(row: &Row) -> Option<&str> {
    row.result.as_ref()?.as_ref().err().map(String::as_str)
}

/// As much of the list as there is space for, around the selected row.
fn draw_panel_list(app: &App, panel: &Panel, palette: &Palette, clock: f64, own: &mut Buffer) {
    let space = usize::from(own.area.height - PANEL_EXTRA);
    let right = own.area.width - 2;
    let columns = usize::from(right - 4);
    // Every row, and under some of them why they stayed.
    let mut lines: Vec<(usize, Option<&str>)> = Vec::new();
    for (i, row) in panel.rows.iter().enumerate() {
        lines.push((i, None));
        lines.extend(kept_reason(row).map(|reason| (i, Some(reason))));
    }
    let selected = lines.iter().position(|(row, _)| *row == panel.selected);
    let first = (selected.unwrap_or(0) + 1).saturating_sub(space.div_ceil(2));
    let first = first.min(lines.len().saturating_sub(space));

    let sizes: Vec<String> = panel
        .rows
        .iter()
        .map(|r| size(r.size, app.units()))
        .collect();
    let size_columns = sizes.iter().map(|text| width(text)).max().unwrap_or(0);
    let color = Style::new().fg(palette.fill(Role::Selected));
    for ((i, reason), y) in lines.iter().skip(first).take(space).zip(1..) {
        if let Some(reason) = reason {
            let text = fit(&clean(reason.as_ref()), columns - 3);
            own.set_string(6, y, text, Style::new());
            continue;
        }
        let row = &panel.rows[*i];
        let is_selected = *i == panel.selected;
        let (state, style) = match row.result {
            Some(Ok(())) => ("✓", Style::new()),
            Some(Err(_)) => ("×", Style::new()),
            None if panel.state == PanelState::Moving(*i) => (wave(0, clock), color),
            None => (" ", Style::new()),
        };
        if is_selected {
            own.set_string(3, y, "▌", color);
        }
        own.set_string(4, y, state, style);
        let mut path = clean(&root_name(&row.path));
        let end = usize::from(row.is_folder);
        let room = columns.saturating_sub(size_columns + 4 + end);
        path = fit_path(&path, room, MAIN_SEPARATOR);
        if row.is_folder {
            path.push(MAIN_SEPARATOR);
        }
        let style = if is_selected {
            Style::new().add_modifier(Modifier::BOLD)
        } else {
            Style::new()
        };
        own.set_string(6, y, format!("{:>size_columns$} {path}", sizes[*i]), style);
    }
    if first > 0 {
        own.set_string(right, 1, "▲", Style::new());
    }
    if first + space < lines.len() {
        own.set_string(right, space as u16, "▼", Style::new());
    }
}

/// One or more keys that do something, and what that is.
struct Control {
    keys: &'static [&'static str],
    action: String,
}

impl Control {
    fn new(keys: &'static [&'static str], action: impl Into<String>) -> Self {
        let action = action.into();
        Self { keys, action }
    }

    fn width(&self) -> usize {
        let keys: usize = self.keys.iter().map(|key| width(key) + 2).sum();
        keys + 1 + width(&self.action)
    }
}

/// Columns between one control and the next.
const CONTROL_GAP: usize = 2;

/// The controls that fit, from left to right.
fn controls(app: &App, columns: u16) -> Vec<Control> {
    let versions = match app.panel() {
        Some(panel) => panel_controls(app, panel),
        None => treemap_controls(app),
    };
    let fits = |controls: &[(u8, Control)]| {
        let widths: usize = controls.iter().map(|(_, c)| c.width() + CONTROL_GAP).sum();
        // One column of space on both sides, but no gap after the last one.
        widths + 2 <= usize::from(columns) + CONTROL_GAP
    };
    let mut shown = Vec::new();
    for (least, mut version) in versions {
        // Leave out what matters least, but not more than this version may lose.
        let mut rank = u8::MAX;
        while !fits(&version) && rank > least {
            rank = version.iter().map(|(rank, _)| *rank).max().unwrap_or(0);
            if rank > least {
                version.retain(|(other, _)| *other < rank);
            }
        }
        let is_enough = fits(&version);
        shown = version;
        if is_enough {
            break;
        }
    }
    shown.into_iter().map(|(_, control)| control).collect()
}

/// Ways to show the controls, from the widest to the narrowest. Each control has a rank, and the
/// ones with the highest rank matter least. The first number is the highest rank that has to stay.
type Versions = Vec<(u8, Vec<(u8, Control)>)>;

fn treemap_controls(app: &App) -> Versions {
    let among_drives = app.is_among_drives();
    let back = match app.page() {
        _ if !app.can_go_back() => None,
        1 if app.is_top_folder() => Some("All drives"),
        1 => Some("Up one folder"),
        _ => Some("Previous page"),
    };
    let size = if app.shows_file_size() {
        "Disk space"
    } else {
        "File size"
    };
    let refresh = if among_drives { "Refresh" } else { "Rescan" };
    let mut tiles = app.tiles().iter();
    let selected = tiles.find(|tile| Some(tile.key) == app.selected());
    let is_marked = selected.is_some_and(|tile| tile.mark == Mark::Yes);
    let mark = if is_marked { "Unmark" } else { "Mark" };

    let others = |is_short: bool| {
        let mut others = vec![(1, Control::new(&["ENTER"], "Open"))];
        if let Some(back) = back {
            let action = if is_short { "Back" } else { back };
            others.push((3, Control::new(&["ESC"], action)));
        }
        if !among_drives {
            others.push((5, Control::new(&["SPACE"], mark)));
        }
        if app.marked().0 > 0 {
            others.push((4, Control::new(&["D"], "Review")));
        }
        if !among_drives {
            let action = if is_short { "Size" } else { size };
            others.push((6, Control::new(&["S"], action)));
        }
        others.push((7, Control::new(&["R"], refresh)));
        others.push((0, Control::new(&["Q"], "Quit")));
        others
    };
    let each = || {
        vec![
            (2, Control::new(&["↑"], "Up")),
            (2, Control::new(&["↓"], "Down")),
            (2, Control::new(&["←"], "Left")),
            (2, Control::new(&["→"], "Right")),
        ]
    };
    let all = vec![(2, Control::new(&["↑", "↓", "←", "→"], "Move"))];
    let join = |mut start: Vec<_>, end| {
        start.extend(end);
        start
    };
    vec![
        (7, join(each(), others(false))),
        (5, join(each(), others(true))),
        (0, join(all, others(true))),
    ]
}

fn panel_controls(app: &App, panel: &Panel) -> Versions {
    let quit = || (4, Control::new(&["Q"], "Quit"));
    let close = || (0, Control::new(&["ESC"], "Close"));
    let up_and_down = |is_short: bool| {
        if is_short {
            vec![(2, Control::new(&["↑", "↓"], "Select"))]
        } else {
            vec![
                (2, Control::new(&["↑"], "Up")),
                (2, Control::new(&["↓"], "Down")),
            ]
        }
    };
    let version = |is_short: bool| {
        let mut controls = Vec::new();
        match panel.state {
            PanelState::Moving(_) => {
                controls.push((0, Control::new(&["ESC"], "Stop after this one")));
            }
            PanelState::Review => {
                controls = up_and_down(is_short);
                let action = if is_short {
                    "Move".into()
                } else {
                    format!("Move to {}", app.bin())
                };
                controls.push((3, Control::new(&["SPACE"], "Unmark")));
                controls.push((0, Control::new(&["ENTER"], action)));
                controls.push(close());
            }
            PanelState::Finished => {
                controls = up_and_down(is_short);
                controls.push(close());
            }
        }
        controls.push(quit());
        controls
    };
    vec![(4, version(false)), (0, version(true))]
}

fn draw_footer(app: &App, palette: &Palette, buffer: &mut Buffer) {
    let y = buffer.area.height - 1;
    let columns = buffer.area.width;
    let quiet = palette.text(Role::Bar);
    buffer.set_style(ratatui::layout::Rect::new(0, y, columns, 1), quiet);
    let edge = edge_on_bar(palette);
    let key_style = palette.text(Role::Large).add_modifier(Modifier::BOLD);
    let mut x = 1;
    for control in controls(app, columns) {
        for key in control.keys {
            for (text, style) in [("▐", edge), (*key, key_style), ("▌", edge)] {
                (x, _) = buffer.set_stringn(x, y, text, columns.saturating_sub(x).into(), style);
            }
        }
        x += 1;
        let room = columns.saturating_sub(x).into();
        (x, _) = buffer.set_stringn(x, y, &control.action, room, quiet);
        x += CONTROL_GAP as u16;
    }
}
