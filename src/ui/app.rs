//! What is on screen and how it reacts. Turns keys, clicks, scan results and time into tiles.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use super::layout::{Item, Layout, Rect, arrange};
use super::marks::{Marked, Marks};
use super::motion::{MovingRect, Spring};
pub use super::panel::{Panel, PanelState, Row};
use super::source::Source;
pub use super::source::StartScan;
use super::text::{Units, clean, root_name};
use crate::cleanup::identity::ItemId;
use crate::cleanup::{Cleanup, Step, Target};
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

/// What the app can do outside of itself.
pub struct Actions {
    pub list_drives: ListDrives,
    pub start_scan: StartScan,
    pub check: Check,
    pub clean_up: CleanUp,
}

/// Finds out whether an item may go to the bin, or why not.
pub type Check = Box<dyn Fn(&Path, EntryKind) -> Result<ItemId, String>>;

/// Starts moving items to the bin.
pub type CleanUp = Box<dyn Fn(Vec<Target>) -> io::Result<Cleanup>>;

pub struct Settings {
    pub motion: bool,
    /// Where to start. The list of drives if not given.
    pub start: Option<PathBuf>,
    pub units: Units,
    /// Between the folders of a path.
    pub separator: char,
    /// What this system calls its bin.
    pub bin: &'static str,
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
    Mark,
    Review,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TileKey {
    Drive(usize),
    Item(NodeId),
    /// Everything too small to draw.
    More,
}

/// Whether a tile is going to the bin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    No,
    Yes,
    /// As part of a marked folder.
    Inside,
}

#[derive(Clone, Debug)]
pub struct Tile {
    pub key: TileKey,
    pub name: OsString,
    pub is_folder: bool,
    pub size: u64,
    /// Its part of everything on screen, from 0 to 1.
    pub share: f64,
    pub mark: Mark,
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
    /// How many items are marked, on all drives, and their size.
    pub marked: (usize, u64),
    /// What was moved to the bin since the scan.
    pub in_bin: u64,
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
    bin: &'static str,
    actions: Actions,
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
    marks: Marks,
    panel: Option<Panel>,
    cleanup: Option<Cleanup>,
    /// The row of the panel for each item that the clean-up was given.
    cleaned_rows: Vec<usize>,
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
    pub fn new(settings: Settings, actions: Actions) -> io::Result<App> {
        let mut sources: Vec<_> = (actions.list_drives)()
            .into_iter()
            .map(Source::drive)
            .collect();
        let mut place = Place::Drives;
        if let Some(start) = settings.start {
            let known = sources.iter().position(|source| source.root == start);
            let source = known.unwrap_or(sources.len());
            if known.is_none() {
                sources.push(Source::folder(start));
            }
            sources[source].start(&actions.start_scan)?;
            place = Place::Folder(source, Tree::ROOT);
        }
        let mut app = App {
            motion: settings.motion,
            units: settings.units,
            separator: settings.separator,
            bin: settings.bin,
            actions,
            sources,
            view: View::first(place),
            area: Rect::default(),
            to_scale: true,
            tiles: Vec::new(),
            selected: None,
            wanted: None,
            remembered: HashMap::new(),
            zoom: None,
            marks: Marks::default(),
            panel: None,
            cleanup: None,
            cleaned_rows: Vec::new(),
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
            if let Some(panel) = &mut self.panel {
                panel.slide.jump();
            }
            self.lay_out(true);
        }
    }

    pub fn press(&mut self, key: Key) {
        self.changed = true;
        if self.panel.is_some() {
            self.press_in_panel(key);
            return;
        }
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
            Key::Mark => self.mark(),
            Key::Review => self.review(),
            Key::Quit => self.quit = true,
        }
    }

    /// Selects the tile at a character of the treemap, or opens it if it was selected already.
    pub fn click(&mut self, column: u16, row: u16) {
        if self.panel.is_some() {
            return;
        }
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
        self.follow_cleanup();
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
        if let Some(panel) = &mut self.panel {
            panel.slide.step(seconds);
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

    /// True while something moves, or a scan or a clean-up runs.
    pub fn is_busy(&self) -> bool {
        self.is_moving() || self.is_scanning() || self.cleanup.is_some()
    }

    fn is_moving(&self) -> bool {
        let moves = |tile: &Tile| !tile.rect.is_still() || !tile.corner.is_still();
        let slides = |panel: &Panel| !panel.slide.is_still();
        self.zoom.is_some()
            || self.panel.as_ref().is_some_and(slides)
            || self.tiles.iter().any(moves)
    }

    fn is_scanning(&self) -> bool {
        matches!(self.view.place, Place::Folder(source, _) if self.sources[source].is_scanning())
    }

    /// True once the user wants to go and nothing is on its way to the bin any more.
    pub fn wants_quit(&self) -> bool {
        self.quit && self.cleanup.is_none()
    }

    /// Everything that is marked, on all drives: how many items, and their size.
    pub fn marked(&self) -> (usize, u64) {
        let sizes = self.marks.iter().map(|mark| self.marked_size(mark));
        (self.marks.len(), sizes.fold(0, u64::saturating_add))
    }

    fn marked_size(&self, mark: &Marked) -> u64 {
        let tree = self.sources[mark.source].tree.as_ref();
        tree.map_or(0, |tree| self.size(tree.sizes(mark.node)))
    }

    /// The list of marked items, while it is open.
    pub fn panel(&self) -> Option<&Panel> {
        self.panel.as_ref()
    }

    /// What this system calls its bin.
    pub fn bin(&self) -> &'static str {
        self.bin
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
        if tree.child_count(folder) > 0 {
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
            marked: self.marked(),
            in_bin: 0,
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
        header.items = tree.child_count(folder);
        header.unread = tree.unread().len();
        header.in_bin = self.size(source.in_bin);
        // The bin is in a folder that storr cannot always read, but its contents are no mystery.
        let found = tree.sizes(Tree::ROOT).on_disk + source.in_bin.on_disk;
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
                mark: Mark::No,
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
        self.update_marks();
        self.update_selection(jump);
    }

    /// Brings tiles and the panel in line with what is marked.
    fn update_marks(&mut self) {
        if let Place::Folder(source, folder) = self.view.place
            && let Some(tree) = &self.sources[source].tree
        {
            let is_inside = self.marks.covering(source, folder, tree).is_some();
            for tile in &mut self.tiles {
                tile.mark = match tile.key {
                    TileKey::Item(_) if is_inside => Mark::Inside,
                    TileKey::Item(id) if self.marks.has(source, id) => Mark::Yes,
                    _ => Mark::No,
                };
            }
        }
        if let Some(mut panel) = self.panel.take() {
            for row in panel.rows.iter_mut().filter(|row| row.result.is_none()) {
                row.size = self.marked_size(&row.mark);
            }
            self.panel = Some(panel);
        }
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

    fn say(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), MESSAGE_SECONDS));
    }

    /// Marks the selected item, or takes its mark away.
    fn mark(&mut self) {
        let (node, source, folder) = match (self.selected, self.view.place) {
            (Some(TileKey::Item(node)), Place::Folder(source, folder)) => (node, source, folder),
            (Some(TileKey::Drive(_)), _) => return self.say("Open a drive to mark what's in it"),
            (Some(TileKey::More), Place::Folder(..)) => {
                return self.say("Open this to mark what's in it");
            }
            _ => return,
        };
        let Some(tree) = &self.sources[source].tree else {
            return;
        };
        if let Some(marked) = self.marks.covering(source, folder, tree) {
            let name = clean(tree.name(marked));
            return self.say(format!("It's in a folder you marked: {name}"));
        }
        if self.marks.has(source, node) {
            self.marks.remove(source, node);
        } else {
            let checked = match why_incomplete(tree, node) {
                Some(reason) => Err(reason.into()),
                None => (self.actions.check)(&tree.path(node), tree.kind(node)),
            };
            match checked {
                Ok(id) => self.marks.add(Marked { source, node, id }, tree),
                Err(reason) => return self.say(reason),
            }
        }
        self.update_marks();
    }

    /// Drops the marks on a source that starts over, and those on drives that are gone.
    fn forget_marks(&mut self, source: usize, culprit: &str) {
        let sources = &self.sources;
        let forgotten = self
            .marks
            .keep(|mark| mark.source != source && sources[mark.source].tree.is_some());
        if forgotten > 0 {
            let marks = if forgotten == 1 { "mark" } else { "marks" };
            self.say(format!("{culprit} forgot {forgotten} {marks}"));
        }
    }

    /// Opens the panel.
    fn review(&mut self) {
        let mut rows: Vec<Row> = self
            .marks
            .iter()
            .filter_map(|mark| {
                let tree = self.sources[mark.source].tree.as_ref()?;
                Some(Row {
                    path: tree.path(mark.node),
                    size: self.size(tree.sizes(mark.node)),
                    is_folder: tree.kind(mark.node) == EntryKind::Dir,
                    result: None,
                    mark: *mark,
                })
            })
            .collect();
        if rows.is_empty() {
            return self.say("Nothing is marked. Press Space on a tile");
        }
        rows.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
        let mut slide = Spring::at(self.area.h);
        slide.target = 0.0;
        if !self.motion {
            slide.jump();
        }
        self.message = None;
        self.panel = Some(Panel {
            rows,
            selected: 0,
            state: PanelState::Review,
            is_stopping: false,
            slide,
        });
    }

    fn press_in_panel(&mut self, key: Key) {
        let Some(panel) = &mut self.panel else {
            return;
        };
        let last = panel.rows.len() - 1;
        match (panel.state, key) {
            (PanelState::Moving(_), Key::Back | Key::Quit) => {
                panel.is_stopping = true;
                self.quit |= key == Key::Quit;
                if let Some(cleanup) = &self.cleanup {
                    cleanup.stop();
                }
            }
            (PanelState::Moving(_), _) => {}
            (_, Key::Quit) => self.quit = true,
            (_, Key::Up) => panel.selected = panel.selected.saturating_sub(1),
            (_, Key::Down) => panel.selected = (panel.selected + 1).min(last),
            (PanelState::Review, Key::Mark) => {
                let mark = panel.rows.remove(panel.selected).mark;
                panel.selected = panel.selected.min(last.saturating_sub(1));
                if panel.rows.is_empty() {
                    self.panel = None;
                }
                self.marks.remove(mark.source, mark.node);
                self.update_marks();
            }
            (PanelState::Review, Key::Open) => self.clean_up(),
            (_, Key::Back | Key::Review) | (PanelState::Finished, Key::Open) => self.panel = None,
            _ => {}
        }
    }

    /// Starts moving everything in the panel to the bin.
    fn clean_up(&mut self) {
        let Some(panel) = &mut self.panel else {
            return;
        };
        let mut marks = panel.rows.iter().map(|row| row.mark.source);
        if let Some(source) = marks.find(|source| self.sources[*source].is_scanning()) {
            let name = self.path_start(&self.sources[source]);
            return self.say(format!("The scan of {} is still running", clean(&name)));
        }

        let mut targets = Vec::new();
        let mut cleaned_rows = Vec::new();
        for (i, row) in panel.rows.iter_mut().enumerate() {
            let Some(tree) = &self.sources[row.mark.source].tree else {
                continue;
            };
            // The scan may have come across these after the folder was marked.
            if let Some(reason) = why_incomplete(tree, row.mark.node) {
                row.result = Some(Err(reason.into()));
                continue;
            }
            cleaned_rows.push(i);
            targets.push(Target {
                path: row.path.clone(),
                kind: tree.kind(row.mark.node),
                id: row.mark.id,
                bytes: tree.sizes(row.mark.node).apparent,
            });
        }
        let Some(first) = cleaned_rows.first().copied() else {
            panel.state = PanelState::Finished;
            return;
        };
        match (self.actions.clean_up)(targets) {
            Ok(cleanup) => {
                panel.state = PanelState::Moving(first);
                panel.selected = first;
                self.cleanup = Some(cleanup);
                self.cleaned_rows = cleaned_rows;
            }
            Err(error) => {
                panel.rows.iter_mut().for_each(|row| row.result = None);
                self.say(error.to_string());
            }
        }
    }

    /// Takes in what the clean-up has done.
    fn follow_cleanup(&mut self) {
        while let Some(cleanup) = &self.cleanup {
            let step = match cleanup.steps.try_recv() {
                Ok(step) => step,
                Err(TryRecvError::Empty) => return,
                // Nobody is left to finish it. Waiting forever would not help.
                Err(TryRecvError::Disconnected) => Step::Done,
            };
            self.changed = true;
            let Some(panel) = &mut self.panel else {
                return;
            };
            let row = |i: usize| self.cleaned_rows.get(i).copied();
            match step {
                Step::Moving(i) => {
                    if let Some(row) = row(i) {
                        panel.state = PanelState::Moving(row);
                        panel.selected = row;
                    }
                }
                Step::Moved(i) => {
                    if let Some(row) = row(i) {
                        panel.rows[row].result = Some(Ok(()));
                        let mark = panel.rows[row].mark;
                        self.take_out(mark);
                    }
                }
                Step::Kept(i, reason) => {
                    if let Some(row) = row(i) {
                        panel.rows[row].result = Some(Err(reason));
                    }
                }
                Step::Done => {
                    self.cleanup = None;
                    self.finish_cleanup();
                }
            }
        }
    }

    fn finish_cleanup(&mut self) {
        let Some(panel) = &mut self.panel else {
            return;
        };
        for row in panel.rows.iter_mut().filter(|row| row.result.is_none()) {
            row.result = Some(Err("storr lost track of this. Press R to rescan".into()));
        }
        let kept = |row: &Row| matches!(row.result, Some(Err(_)));
        if let Some(first) = panel.rows.iter().position(kept) {
            panel.state = PanelState::Finished;
            panel.selected = first;
            return;
        }
        let moved = panel.rows.len();
        let items = if moved == 1 { "item" } else { "items" };
        self.panel = None;
        self.say(format!("Moved {moved} {items} to the {}", self.bin));
    }

    /// Closes the gap that an item left behind.
    fn take_out(&mut self, mark: Marked) {
        let Marked { source, node, .. } = mark;
        self.marks.remove(source, node);
        self.sources[source].remove(node);
        let Some(tree) = &self.sources[source].tree else {
            return;
        };
        let is_gone = |place: Place| matches!(place, Place::Folder(s, folder) if s == source && tree.is_inside(folder, node));
        self.remembered.retain(|view, key| {
            let is_key_gone = matches!((view.place, *key), (Place::Folder(s, _), TileKey::Item(id))
                if s == source && tree.is_inside(id, node));
            !is_gone(view.place) && !is_key_gone
        });
        let is_here = matches!(self.view.place, Place::Folder(s, _) if s == source);
        if is_gone(self.view.place) {
            let up = tree.parent(node).unwrap_or(Tree::ROOT);
            self.zoom = None;
            self.wanted = None;
            self.change_view(View::first(Place::Folder(source, up)));
        } else if is_here {
            if self.wanted == Some(TileKey::Item(node)) {
                self.wanted = None;
            }
            self.lay_out(false);
        }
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
        if self.panel.is_some() {
            return;
        }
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
        if let (Place::Drives, TileKey::Drive(source)) = (place, came_from)
            && self.sources[source].leave()
        {
            self.forget_marks(source, "Leaving the scan");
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
        let _ = self.sources[source].start(&self.actions.start_scan);
        self.forget_marks(source, "The rescan");
        // The new scan can number its items differently.
        self.remembered
            .retain(|view, _| !matches!(view.place, Place::Folder(s, _) if s == source));
    }

    fn refresh_drives(&mut self) {
        let mut drives = (self.actions.list_drives)();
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
            self.forget_marks(usize::MAX, "The refresh");
            self.lay_out(false);
            return;
        };
        self.start(source);
        self.wanted = None;
        self.zoom = None;
        self.change_view(View::first(Place::Folder(source, Tree::ROOT)));
    }
}

/// Why storr cannot know what is in a folder, if so. Such a folder has to stay.
fn why_incomplete(tree: &Tree, folder: NodeId) -> Option<&'static str> {
    if tree.kind(folder) == EntryKind::Dir && tree.has_mount(folder) {
        Some("Another drive is mounted in this folder")
    } else if tree.has_unread(folder) {
        Some("storr couldn't read everything in this folder")
    } else {
        None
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
