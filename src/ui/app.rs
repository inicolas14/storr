//! What is on screen and how it reacts. Turns keys, clicks, scan results and time into tiles.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use super::layout::{Item, Layout, Rect, arrange};
use super::motion::{MovingRect, Spring};
use super::source::Source;
pub use super::source::StartScan;
use super::text::{Units, root_name};
use crate::drives::Drive;
use crate::entry::EntryKind;
use crate::tree::{NodeId, Sizes, Tree};

/// How long a frame may spend on scan results. Keeps keys and motion smooth on huge drives.
const RECEIVE_LIMIT: Duration = Duration::from_millis(8);

/// Tiles find new places at most this often during a scan, in seconds.
const LAYOUT_PAUSE: f64 = 0.1;

const MESSAGE_SECONDS: f64 = 3.5;

const CORNER: f64 = 3.0;
const SELECTED_CORNER: f64 = 8.0;

/// Tiles leave this many pixels empty on their right and at their bottom.
pub const GAP: (f64, f64) = (2.0, 1.0);

/// Lists the drives as they are now.
pub type ListDrives = Box<dyn Fn() -> Vec<Drive>>;

pub struct Settings {
    pub motion: bool,
    /// Where to start. The list of drives if not given.
    pub start: Option<PathBuf>,
    pub units: Units,
    /// Between the folders of a path.
    pub separator: char,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Open,
    Back,
    SwitchSize,
    Rescan,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TileKey {
    Drive(usize),
    Item(NodeId),
    /// Everything too small to draw.
    More,
}

#[derive(Clone, Debug)]
pub struct Tile {
    pub key: TileKey,
    pub name: OsString,
    pub is_folder: bool,
    pub size: u64,
    /// Its part of everything on screen, from 0 to 1.
    pub share: f64,
    /// Includes the gap to the next tile.
    pub rect: MovingRect,
    pub corner: Spring,
}

/// One level growing out of a tile, or shrinking back into it.
pub struct Zoom {
    pub inward: bool,
    /// The level being left. [`App::tiles`] is the one being entered.
    pub others: Vec<Tile>,
    /// Where the inner level is drawn right now.
    pub rect: MovingRect,
}

/// Shown instead of tiles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Empty,
    NoDrives,
    Unreadable(String),
}

pub struct Header {
    /// From the drive, or the folder storr was started with, down to the current folder.
    pub path: Vec<OsString>,
    pub total: u64,
    pub items: usize,
    pub shows_file_size: bool,
    pub progress: Progress,
    /// Folders that could not be read.
    pub unread: usize,
    /// Used space on the drive that the scan did not find.
    pub not_visible: Option<u64>,
    /// Starts at 1. Later pages show what the ones before had no room for.
    pub page: usize,
    /// False if a tile is smaller than it should be, to leave room for others.
    pub to_scale: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Not scanning.
    None,
    Percent(u8),
    /// Files found so far, where the end cannot be known.
    Files(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Place {
    Drives,
    /// A folder in one of the sources.
    Folder(usize, NodeId),
}

/// What is on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct View {
    place: Place,
    /// Starts at 0. Each page shows what the ones before had no room for.
    page: usize,
}

impl View {
    fn first(place: Place) -> Self {
        Self { place, page: 0 }
    }
}

pub struct App {
    motion: bool,
    units: Units,
    separator: char,
    list_drives: ListDrives,
    start_scan: StartScan,
    /// All drives and the folder storr was started with, if any. Never removed or reordered,
    /// because tiles and views refer to them by number.
    sources: Vec<Source>,
    view: View,
    area: Rect,
    to_scale: bool,
    tiles: Vec<Tile>,
    selected: Option<TileKey>,
    /// What the user last selected. It can be hidden for a while when a scan finds bigger things.
    wanted: Option<TileKey>,
    /// The selection in each place that was left.
    remembered: HashMap<View, TileKey>,
    zoom: Option<Zoom>,
    by_file_size: bool,
    /// With the seconds it has left.
    message: Option<(String, f64)>,
    since_layout: f64,
    /// Scan results have arrived since the last layout.
    outdated: bool,
    changed: bool,
    quit: bool,
}

impl App {
    /// Fails if a scan of the starting folder cannot be started.
    pub fn new(
        settings: Settings,
        list_drives: ListDrives,
        start_scan: StartScan,
    ) -> io::Result<App> {
        let mut sources: Vec<_> = list_drives().into_iter().map(Source::drive).collect();
        let mut place = Place::Drives;
        if let Some(start) = settings.start {
            let known = sources.iter().position(|source| source.root == start);
            let source = known.unwrap_or(sources.len());
            if known.is_none() {
                sources.push(Source::folder(start));
            }
            sources[source].start(&start_scan)?;
            place = Place::Folder(source, Tree::ROOT);
        }
        let mut app = App {
            motion: settings.motion,
            units: settings.units,
            separator: settings.separator,
            list_drives,
            start_scan,
            sources,
            view: View::first(place),
            area: Rect::default(),
            to_scale: true,
            tiles: Vec::new(),
            selected: None,
            wanted: None,
            remembered: HashMap::new(),
            zoom: None,
            by_file_size: false,
            message: None,
            since_layout: 0.0,
            outdated: false,
            changed: true,
            quit: false,
        };
        app.lay_out(true);
        Ok(app)
    }

    /// Sets the size of the treemap, in characters.
    pub fn resize(&mut self, columns: u16, rows: u16) {
        let area = Rect {
            w: f64::from(columns) * 2.0,
            h: f64::from(rows) * 2.0,
            ..Rect::default()
        };
        if area != self.area {
            self.area = area;
            self.zoom = None;
            self.lay_out(true);
        }
    }

    pub fn press(&mut self, key: Key) {
        self.changed = true;
        match key {
            Key::Left => self.go(|r| (-r.x - r.w, -r.x), across),
            Key::Right => self.go(|r| (r.x, r.x + r.w), across),
            Key::Up => self.go(|r| (-r.y - r.h, -r.y), along),
            Key::Down => self.go(|r| (r.y, r.y + r.h), along),
            Key::Open => self.open(),
            Key::Back => self.back(),
            Key::SwitchSize => {
                self.by_file_size = !self.by_file_size;
                self.lay_out(false);
            }
            Key::Rescan => self.rescan(),
            Key::Quit => self.quit = true,
        }
    }

    /// Selects the tile at a character of the treemap, or opens it if it was selected already.
    pub fn click(&mut self, column: u16, row: u16) {
        let (x, y) = (f64::from(column) * 2.0, f64::from(row) * 2.0);
        let hit = self.tiles.iter().find(|tile| {
            let r = tile.rect.target();
            // True if any of the character's four pixels belongs to the tile.
            x < r.x + r.w - GAP.0 && x + 2.0 > r.x && y < r.y + r.h - GAP.1 && y + 2.0 > r.y
        });
        let Some(key) = hit.map(|tile| tile.key) else {
            return;
        };
        self.changed = true;
        if self.selected == Some(key) {
            self.open();
        } else {
            self.select(key);
        }
    }

    /// Takes in scan results, then moves everything on by `seconds`.
    pub fn tick(&mut self, seconds: f64) {
        self.since_layout += seconds;
        if let Place::Folder(source, _) = self.view.place {
            self.outdated |= self.sources[source].receive(RECEIVE_LIMIT);
            let now = self.tiles.is_empty() || !self.sources[source].is_scanning();
            if self.outdated && (now || self.since_layout >= LAYOUT_PAUSE) {
                self.lay_out(false);
            }
        }

        // The frame in which things come to rest has to be drawn too.
        self.changed |= self.is_moving();
        for tile in &mut self.tiles {
            tile.rect.step(seconds);
            tile.corner.step(seconds);
        }
        if let Some(zoom) = &mut self.zoom {
            zoom.rect.step(seconds);
        }
        if self.zoom.as_ref().is_some_and(|zoom| zoom.rect.is_still()) {
            self.zoom = None;
        }
        if let Some((_, left)) = &mut self.message {
            *left -= seconds;
            if *left <= 0.0 {
                self.message = None;
                self.changed = true;
            }
        }
    }

    /// True once after every change, and all the time while something moves or a scan runs.
    pub fn needs_redraw(&mut self) -> bool {
        std::mem::take(&mut self.changed) || self.is_busy()
    }

    /// True while something moves or a scan runs.
    pub fn is_busy(&self) -> bool {
        self.is_moving() || self.is_scanning()
    }

    fn is_moving(&self) -> bool {
        let moves = |tile: &Tile| !tile.rect.is_still() || !tile.corner.is_still();
        self.zoom.is_some() || self.tiles.iter().any(moves)
    }

    fn is_scanning(&self) -> bool {
        matches!(self.view.place, Place::Folder(source, _) if self.sources[source].is_scanning())
    }

    pub fn wants_quit(&self) -> bool {
        self.quit
    }

    /// Largest first, with the one for hidden items at the end.
    pub fn tiles(&self) -> &[Tile] {
        &self.tiles
    }

    pub fn selected(&self) -> Option<TileKey> {
        self.selected
    }

    pub fn zoom(&self) -> Option<&Zoom> {
        self.zoom.as_ref()
    }

    /// The size of the treemap in pixels.
    pub fn area(&self) -> Rect {
        self.area
    }

    pub fn units(&self) -> Units {
        self.units
    }

    pub fn separator(&self) -> char {
        self.separator
    }

    pub fn is_among_drives(&self) -> bool {
        self.view.place == Place::Drives
    }

    /// Starts at 1.
    pub fn page(&self) -> usize {
        self.view.page + 1
    }

    pub fn shows_file_size(&self) -> bool {
        self.by_file_size
    }

    pub fn can_go_back(&self) -> bool {
        !self.is_among_drives() || self.view.page > 0
    }

    /// True where the list of drives is one level up.
    pub fn is_top_folder(&self) -> bool {
        matches!(self.view.place, Place::Folder(_, Tree::ROOT))
    }

    /// True at the top level of a drive, as opposed to any other folder.
    pub fn is_whole_drive(&self) -> bool {
        matches!(self.view.place, Place::Folder(source, Tree::ROOT)
            if self.sources[source].used.is_some())
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_ref().map(|(text, _)| text.as_str())
    }

    /// What to say when there are no tiles to show.
    pub fn notice(&self) -> Option<Notice> {
        let Place::Folder(source, folder) = self.view.place else {
            return self.listed().next().is_none().then_some(Notice::NoDrives);
        };
        let source = &self.sources[source];
        if let Some(problem) = &source.problem {
            return Some(Notice::Unreadable(problem.clone()));
        }
        let tree = source.tree.as_ref()?;
        if tree.children(folder).len() > 0 {
            return None;
        }
        let unread = tree.unread().iter().find(|(id, _)| *id == folder);
        match unread {
            Some((_, reason)) => Some(Notice::Unreadable(reason.clone())),
            // Until the end, it may just not have been its turn yet.
            None => tree.is_finished().then_some(Notice::Empty),
        }
    }

    pub fn header(&self) -> Header {
        let mut header = Header {
            path: vec!["Drives".into()],
            total: 0,
            items: self.listed().count(),
            shows_file_size: self.by_file_size,
            progress: Progress::None,
            unread: 0,
            not_visible: None,
            page: self.view.page + 1,
            to_scale: self.to_scale,
        };
        let Place::Folder(source, folder) = self.view.place else {
            // Without the starting folder, because that may well be on one of the drives.
            let used = self.listed().filter_map(|(_, source)| source.used);
            header.total = used.fold(0, u64::saturating_add);
            return header;
        };
        let source = &self.sources[source];
        header.path = vec![self.path_start(source)];
        let Some(tree) = &source.tree else {
            return header;
        };
        let first = header.path.len();
        let mut at = folder;
        while let Some(parent) = tree.parent(at) {
            header.path.insert(first, tree.name(at).to_owned());
            at = parent;
        }
        header.total = self.size(tree.sizes(folder));
        header.items = tree.children(folder).len();
        header.unread = tree.unread().len();
        let found = tree.sizes(Tree::ROOT).on_disk;
        if source.is_scanning() {
            header.progress = match source.used_at_start {
                Some(used) => {
                    let part = found as f64 / used.max(1) as f64;
                    Progress::Percent((part * 100.0).min(99.0) as u8)
                }
                None => Progress::Files(tree.counts().0),
            };
        } else if let Some(used) = source.used_at_start
            && folder == Tree::ROOT
            && source.problem.is_none()
        {
            let missing = used.saturating_sub(found);
            header.not_visible = (missing > used / 100).then_some(missing);
        }
        header
    }

    /// How a path in this source begins. Without the label that a drive can have.
    fn path_start(&self, source: &Source) -> OsString {
        let start = root_name(&source.root);
        if self.separator == '\\'
            && let Some(start) = start.to_string_lossy().strip_suffix('\\')
        {
            return start.into();
        }
        start
    }

    /// Everything in the list of drives, with its place in `sources`.
    fn listed(&self) -> impl Iterator<Item = (usize, &Source)> {
        let sources = self.sources.iter().enumerate();
        sources.filter(|(_, source)| source.is_listed)
    }

    /// The used space of a drive, or what was found in a folder.
    fn source_size(&self, source: &Source) -> u64 {
        let found = || Some(self.size(source.tree.as_ref()?.sizes(Tree::ROOT)));
        source.used.or_else(found).unwrap_or(0)
    }

    fn size(&self, sizes: Sizes) -> u64 {
        if self.by_file_size {
            sizes.apparent
        } else {
            sizes.on_disk
        }
    }

    fn tree(&self) -> Option<&Tree> {
        match self.view.place {
            Place::Drives => None,
            Place::Folder(source, _) => self.sources[source].tree.as_ref(),
        }
    }

    /// Everything in a place, on whichever page.
    fn items(&self, place: Place) -> Vec<Item<TileKey>> {
        let Place::Folder(source, folder) = place else {
            return self
                .listed()
                .map(|(i, source)| Item {
                    key: TileKey::Drive(i),
                    size: self.source_size(source),
                })
                .collect();
        };
        let Some(tree) = &self.sources[source].tree else {
            return Vec::new();
        };
        tree.children(folder)
            .map(|id| Item {
                key: TileKey::Item(id),
                size: self.size(tree.sizes(id)),
            })
            .collect()
    }

    /// Gives every tile its place. Tiles that stay move there, unless `jump` is set.
    fn lay_out(&mut self, jump: bool) {
        let jump = jump || !self.motion;
        self.changed = true;
        self.outdated = false;
        self.since_layout = 0.0;

        let items = self.items(self.view.place);
        let total: f64 = items.iter().map(|item| item.size as f64).sum();
        let Layout {
            tiles: placed,
            hidden,
            hidden_size,
            more,
            to_scale,
        } = self.arrange_page(items);
        self.to_scale = to_scale;
        let hidden = hidden.len();
        let mut old: HashMap<TileKey, Tile> =
            self.tiles.drain(..).map(|tile| (tile.key, tile)).collect();
        let more = more.map(|rect| (TileKey::More, rect));
        let mut tiles = Vec::with_capacity(placed.len() + 1);
        for (key, rect) in placed.iter().map(|p| (p.key, p.rect)).chain(more) {
            let (name, is_folder, size) = match key {
                TileKey::More => (format!("+{hidden} more").into(), false, hidden_size),
                _ => self.describe(key),
            };
            // New tiles grow from the middle of their place.
            let (now, corner) = old.remove(&key).map_or_else(
                || (MovingRect::at(middle(rect)), Spring::at(CORNER)),
                |tile| (tile.rect, tile.corner),
            );
            let mut tile = Tile {
                key,
                name,
                is_folder,
                size,
                share: if total > 0.0 {
                    size as f64 / total
                } else {
                    0.0
                },
                rect: now,
                corner,
            };
            tile.rect.aim(rect);
            if jump {
                tile.rect.jump();
            }
            tiles.push(tile);
        }
        self.tiles = tiles;
        self.update_selection(jump);
    }

    /// Lays out the current page. If there are fewer pages by now, goes to the last one.
    fn arrange_page(&mut self, items: Vec<Item<TileKey>>) -> Layout<TileKey> {
        let mut layout = arrange(items, self.area);
        for page in 0..self.view.page {
            // In a window without any room, there are no pages to count.
            if layout.tiles.is_empty() {
                break;
            }
            if layout.hidden.is_empty() {
                self.view.page = page;
                break;
            }
            layout = arrange(layout.hidden, self.area);
        }
        layout
    }

    /// The page of `place` on which a tile is.
    fn page_with(&self, place: Place, key: TileKey) -> usize {
        let mut layout = arrange(self.items(place), self.area);
        let mut page = 0;
        while layout.tiles.iter().all(|tile| tile.key != key) {
            if layout.tiles.is_empty() || layout.hidden.is_empty() {
                return 0;
            }
            layout = arrange(layout.hidden, self.area);
            page += 1;
        }
        page
    }

    fn describe(&self, key: TileKey) -> (OsString, bool, u64) {
        match (key, self.tree()) {
            (TileKey::Drive(i), _) => {
                let source = &self.sources[i];
                (source.name.clone(), false, self.source_size(source))
            }
            (TileKey::Item(id), Some(tree)) => (
                tree.name(id).to_owned(),
                tree.kind(id) == EntryKind::Dir,
                self.size(tree.sizes(id)),
            ),
            _ => (OsString::new(), false, 0),
        }
    }

    fn select(&mut self, key: TileKey) {
        self.wanted = Some(key);
        self.update_selection(!self.motion);
    }

    /// Selects what the user wants, or the next best thing if that is not on screen.
    fn update_selection(&mut self, jump: bool) {
        let is_there = |key: &TileKey| self.tiles.iter().any(|tile| tile.key == *key);
        self.selected = self
            .wanted
            .filter(is_there)
            // It was there before, so now it must be among the hidden ones.
            .or_else(|| self.wanted.and(Some(TileKey::More)).filter(is_there))
            .or_else(|| self.tiles.first().map(|tile| tile.key));
        if self.wanted.is_none() && !self.is_scanning() {
            // During a scan the selection follows the largest item until the user chooses. After
            // that it stays where it is.
            self.wanted = self.selected.filter(|key| *key != TileKey::More);
        }

        for tile in &mut self.tiles {
            let is_selected = self.selected == Some(tile.key);
            tile.corner.target = if is_selected { SELECTED_CORNER } else { CORNER };
            if jump {
                tile.corner.jump();
            }
        }
    }

    /// Selects the tile next to the selected one. `direction` gives the near and far edge of a tile
    /// in the direction of travel, and `sides` its edges at a right angle to that.
    fn go(&mut self, direction: fn(Rect) -> (f64, f64), sides: fn(Rect) -> (f64, f64)) {
        let from = self.tiles.iter().find(|t| Some(t.key) == self.selected);
        let Some(from) = from.map(|tile| tile.rect.target()) else {
            return;
        };
        let (_, edge) = direction(from);
        let (start, end) = sides(from);
        let mut best = None;
        let mut most_in_line = 0.0;
        for tile in &self.tiles {
            let rect = tile.rect.target();
            let (near, _) = direction(rect);
            let (tile_start, tile_end) = sides(rect);
            let in_line = end.min(tile_end) - start.max(tile_start);
            if (near - edge).abs() < 0.5 && in_line > most_in_line {
                (best, most_in_line) = (Some(tile.key), in_line);
            }
        }
        if let Some(key) = best {
            self.select(key);
        }
    }

    fn open(&mut self) {
        match (self.selected, self.view.place) {
            (Some(TileKey::Drive(source)), _) => {
                if self.sources[source].tree.is_none() {
                    self.start(source);
                }
                self.enter(View::first(Place::Folder(source, Tree::ROOT)));
            }
            (Some(TileKey::Item(id)), Place::Folder(source, _)) => {
                match self.tree().map(|tree| tree.kind(id)) {
                    Some(EntryKind::Dir) => self.enter(View::first(Place::Folder(source, id))),
                    Some(EntryKind::Link) => self.say("That's a link, storr doesn't follow those"),
                    Some(EntryKind::Mount) => {
                        self.say("Another drive is mounted here, storr stays on this one");
                    }
                    _ => self.say("That's a file, nothing to open"),
                }
            }
            (Some(TileKey::More), place) => self.enter(View {
                place,
                page: self.view.page + 1,
            }),
            _ => {}
        }
    }

    fn say(&mut self, text: &str) {
        self.message = Some((text.into(), MESSAGE_SECONDS));
    }

    /// Goes into the selected tile.
    fn enter(&mut self, view: View) {
        let tile = self.tiles.iter().find(|t| Some(t.key) == self.selected);
        let from = tile.map_or(self.area, |tile| tile.rect.now());
        let others = self.change_view(view);
        self.start_zoom(true, others, from, self.area);
    }

    fn back(&mut self) {
        if self.view.page > 0 {
            let page = self.view.page - 1;
            self.leave_to(View { page, ..self.view }, TileKey::More);
        } else {
            self.climb(1);
        }
    }

    /// Goes up this many folders at once, but not further than the list of drives.
    pub fn climb(&mut self, levels: usize) {
        let mut place = self.view.place;
        let mut came_from = None;
        for _ in 0..levels {
            let Place::Folder(source, folder) = place else {
                break;
            };
            (place, came_from) = match self.tree().and_then(|tree| tree.parent(folder)) {
                Some(up) => (Place::Folder(source, up), Some(TileKey::Item(folder))),
                None => (Place::Drives, Some(TileKey::Drive(source))),
            };
        }
        let Some(came_from) = came_from else {
            return;
        };
        if let (Place::Drives, TileKey::Drive(source)) = (place, came_from) {
            self.sources[source].leave();
        }
        let page = self.page_with(place, came_from);
        self.leave_to(View { place, page }, came_from);
    }

    /// Shrinks what is on screen into a tile of another place.
    fn leave_to(&mut self, view: View, into: TileKey) {
        self.remembered.insert(view, into);
        let others = self.change_view(view);
        let tile = self.tiles.iter().find(|t| Some(t.key) == self.selected);
        let to = tile.map_or(middle(self.area), |tile| tile.rect.target());
        self.start_zoom(false, others, self.area, to);
    }

    /// Shows another place at once, and returns the tiles that were on screen.
    fn change_view(&mut self, view: View) -> Vec<Tile> {
        if let Some(wanted) = self.wanted {
            self.remembered.insert(self.view, wanted);
        }
        self.view = view;
        self.wanted = self.remembered.get(&view).copied();
        self.selected = None;
        let others = std::mem::take(&mut self.tiles);
        self.lay_out(true);
        others
    }

    fn start_zoom(&mut self, inward: bool, others: Vec<Tile>, from: Rect, to: Rect) {
        let mut rect = MovingRect::at(from);
        rect.aim(to);
        self.zoom = (self.motion && !rect.is_still()).then_some(Zoom {
            inward,
            others,
            rect,
        });
    }

    /// Scans a source from the beginning.
    fn start(&mut self, source: usize) {
        // Its used space may have changed, for example because something was deleted.
        self.refresh_drives();
        // A failure is kept in the source and shown as a notice.
        let _ = self.sources[source].start(&self.start_scan);
        // The new scan can number its items differently.
        self.remembered
            .retain(|view, _| !matches!(view.place, Place::Folder(s, _) if s == source));
    }

    fn refresh_drives(&mut self) {
        let mut drives = (self.list_drives)();
        for source in self.sources.iter_mut().filter(|s| s.used.is_some()) {
            match drives.iter().position(|drive| drive.root == source.root) {
                Some(i) => {
                    let drive = drives.swap_remove(i);
                    source.name = drive.name.into();
                    source.used = Some(drive.used);
                    source.is_listed = true;
                }
                None => source.unlist(),
            }
        }
        self.sources.extend(drives.into_iter().map(Source::drive));
    }

    fn rescan(&mut self) {
        let Place::Folder(source, _) = self.view.place else {
            self.refresh_drives();
            self.lay_out(false);
            return;
        };
        self.start(source);
        self.wanted = None;
        self.zoom = None;
        self.change_view(View::first(Place::Folder(source, Tree::ROOT)));
    }
}

fn across(r: Rect) -> (f64, f64) {
    (r.y, r.y + r.h)
}

fn along(r: Rect) -> (f64, f64) {
    (r.x, r.x + r.w)
}

/// The middle of a rectangle, as a rectangle without a size.
fn middle(r: Rect) -> Rect {
    Rect {
        x: r.x + r.w / 2.0,
        y: r.y + r.h / 2.0,
        w: 0.0,
        h: 0.0,
    }
}
