//! Turns sizes into tiles: a squarified treemap, which keeps tiles close to square.

use std::cmp::Reverse;

/// Characters are about twice as tall as wide and labels are wide, so rows count for more. This
/// makes tiles wide enough for their names.
const ROW_WEIGHT: f64 = 3.0;

/// The smallest tile worth drawing, in pixels. Most names fit on it.
const SMALLEST: f64 = 320.0;

/// Tiles next to a large one are at least this wide and tall, in pixels, if the area allows it.
const THINNEST: (f64, f64) = (32.0, 6.0);

const MOST_TILES: usize = 100;

/// Measured in half-character pixels: two per column and two per row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub struct Item<K> {
    pub key: K,
    pub size: u64,
}

pub struct Placed<K> {
    pub key: K,
    pub rect: Rect,
}

pub struct Layout<K> {
    /// Largest first.
    pub tiles: Vec<Placed<K>>,
    /// The items without a tile of their own, in the order they came in.
    pub hidden: Vec<Item<K>>,
    pub hidden_size: u64,
    /// The tile that stands for all hidden items.
    pub more: Option<Rect>,
    /// False if a tile is smaller than it should be, to leave room for others.
    pub to_scale: bool,
}

/// Divides `area` between the items by size, with two exceptions that keep names readable. Nothing
/// takes more than half if there is anything else to show. And items too small for a name share one
/// tile, unless there is only one of them, which then gets a tile it does not quite deserve.
///
/// If there is any room, at least one item gets a tile. So arranging the hidden ones again and again
/// shows all of them in the end.
pub fn arrange<K: Copy>(items: Vec<Item<K>>, area: Rect) -> Layout<K> {
    let pixels = area.w.max(0.0) * area.h.max(0.0);
    let sum: f64 = items.iter().map(|item| item.size as f64).sum();
    // If everything is empty, everything is equal.
    let size = |item: &Item<K>| if sum > 0.0 { item.size as f64 } else { 1.0 };
    let total = if sum > 0.0 { sum } else { items.len() as f64 };

    // The positions of the largest items. Equal ones stay in order, or they would swap places
    // during a scan. One more than needed, in case that is the last one.
    let mut largest: Vec<usize> = (0..items.len()).collect();
    let order = |at: &usize| (Reverse(items[*at].size), *at);
    if largest.len() > MOST_TILES + 1 {
        largest.select_nth_unstable_by_key(MOST_TILES, order);
        largest.truncate(MOST_TILES + 1);
    }
    largest.sort_unstable_by_key(order);

    let first = largest.first().map_or(0.0, |at| size(&items[*at]));
    let mut drawn = 0;
    let mut drawn_size = 0.0;
    let mut scale = Scale::new(first, 0.0, total, pixels);
    for at in largest.iter().take(MOST_TILES) {
        let size = size(&items[*at]);
        // With every further item, tiles stay the same or get smaller. So the first that is too
        // small is the end.
        let next = Scale::new(first, total - drawn_size - size, total, pixels);
        if pixels == 0.0 || drawn > 0 && next.pixels(size) < SMALLEST {
            break;
        }
        (drawn, drawn_size, scale) = (drawn + 1, drawn_size + size, next);
    }
    let has_single = drawn > 0 && drawn + 1 == items.len();
    if has_single {
        drawn += 1;
        scale = Scale::new(first, 0.0, total, pixels);
    }
    largest.truncate(drawn);

    // Weights are in pixels, and have to go from large to small for good shapes.
    let mut weights: Vec<f64> = largest
        .iter()
        .map(|at| scale.pixels(size(&items[*at])))
        .collect();
    if has_single {
        weights[drawn - 1] = weights[drawn - 1].max(SMALLEST.min(weights[0]));
    }
    let tiles: Vec<K> = largest.iter().map(|at| items[*at].key).collect();
    largest.sort_unstable();
    let is_hidden = |at: &usize| largest.binary_search(at).is_err();
    let hidden: Vec<Item<K>> = items
        .into_iter()
        .enumerate()
        .filter(|(at, _)| is_hidden(at))
        .map(|(_, item)| item)
        .collect();
    let hidden_size = hidden
        .iter()
        .fold(0, |sum: u64, item| sum.saturating_add(item.size));
    let more_at = (!hidden.is_empty() && pixels > 0.0).then(|| {
        let weight = scale.pixels(total - drawn_size).max(SMALLEST);
        let at = weights.partition_point(|other| *other >= weight);
        weights.insert(at, weight);
        at
    });

    let edges = divide(&weights, area, THINNEST);
    let mut rects: Vec<Rect> = edges.into_iter().map(Edges::rounded).collect();
    let more = more_at.map(|at| rects.remove(at));
    let tiles = tiles.into_iter().zip(rects);
    Layout {
        tiles: tiles.map(|(key, rect)| Placed { key, rect }).collect(),
        hidden,
        hidden_size,
        more,
        to_scale: scale.is_true,
    }
}

/// Turns sizes into pixels.
#[derive(Clone, Copy)]
struct Scale {
    pixels_per_byte: f64,
    most: f64,
    /// False if something is shown smaller than it is.
    is_true: bool,
}

impl Scale {
    /// `first` is the largest item and `hidden` the size of everything without a tile. Only one of
    /// those can be more than half of the total.
    fn new(first: f64, hidden: f64, total: f64, pixels: f64) -> Self {
        let others = total - first.max(hidden);
        // If the others are all empty, half would be far too much for them.
        let is_true = others >= total / 2.0 || others <= 0.0;
        let shown = if is_true { total } else { others * 2.0 };
        Self {
            // Without any items there is nothing to divide by.
            pixels_per_byte: if shown > 0.0 { pixels / shown } else { 0.0 },
            most: if is_true { pixels } else { pixels / 2.0 },
            is_true,
        }
    }

    fn pixels(&self, size: f64) -> f64 {
        (size * self.pixels_per_byte).min(self.most)
    }
}

/// Neighbours share the exact same edge, so rounding cannot open a gap between them.
#[derive(Clone, Copy)]
struct Edges {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Edges {
    fn rounded(self) -> Rect {
        let (x, y) = (self.left.round(), self.top.round());
        Rect {
            x,
            y,
            w: self.right.round() - x,
            h: self.bottom.round() - y,
        }
    }
}

/// Gives each weight its share of `area`. All weights must be above zero.
///
/// Tiles are added to a strip along the shorter side for as long as that makes them more square.
/// Then the strip is closed and the next one starts in the space that is left. A strip that would
/// leave less than `thinnest` for the rest gives up a little of its own space.
fn divide(weights: &[f64], area: Rect, thinnest: (f64, f64)) -> Vec<Edges> {
    let mut left_over = Edges {
        left: area.x,
        top: area.y,
        right: area.x + area.w,
        bottom: area.y + area.h,
    };
    let mut remaining: f64 = weights.iter().sum();
    let mut tiles = Vec::with_capacity(weights.len());
    while tiles.len() < weights.len() {
        let rest = &weights[tiles.len()..];
        let (w, h) = (
            left_over.right - left_over.left,
            (left_over.bottom - left_over.top) * ROW_WEIGHT,
        );
        let upright = w >= h;
        let side = w.min(h);
        let scale = w * h / remaining;

        let mut count = 1;
        let mut strip = rest[0];
        let mut shape = stretch(rest[0], rest[0], strip, side, scale);
        while let Some(next) = rest.get(count) {
            // The largest and smallest are the first and last, so only those can be the worst.
            let longer = strip + next;
            let new_shape = stretch(rest[0], *next, longer, side, scale);
            if new_shape > shape {
                break;
            }
            (count, strip, shape) = (count + 1, longer, new_shape);
        }

        let whole = count == rest.len();
        let part = if whole { 1.0 } else { strip / remaining };
        let mut tile = left_over;
        if upright {
            tile.right = cut(tile.left, tile.right, part, thinnest.0);
            left_over.left = tile.right;
        } else {
            tile.bottom = cut(tile.top, tile.bottom, part, thinnest.1);
            left_over.top = tile.bottom;
        }
        let strip_edges = tile;
        let mut used = 0.0;
        for (i, weight) in rest[..count].iter().enumerate() {
            used += weight;
            let end = |from: f64, to: f64| {
                if i + 1 == count {
                    to
                } else {
                    from + (to - from) * used / strip
                }
            };
            if upright {
                tile.bottom = end(strip_edges.top, strip_edges.bottom);
                tiles.push(tile);
                tile.top = tile.bottom;
            } else {
                tile.right = end(strip_edges.left, strip_edges.right);
                tiles.push(tile);
                tile.left = tile.right;
            }
        }
        remaining -= strip;
    }
    tiles
}

/// Where to cut so that the first piece is `part` of the whole, but at least `reserve` is left for
/// the second one. Without enough room for that, both get half.
fn cut(from: f64, to: f64, part: f64, reserve: f64) -> f64 {
    if part >= 1.0 {
        return to;
    }
    let latest = to - reserve.min((to - from) / 2.0);
    (from + (to - from) * part).min(latest)
}

/// How far the worst tile in a strip is from being square; 1 is perfect.
fn stretch(largest: f64, smallest: f64, strip: f64, side: f64, scale: f64) -> f64 {
    let thickness = strip * scale / side;
    let of = |weight: f64| {
        let length = weight * scale / thickness;
        (length / thickness).max(thickness / length)
    };
    of(largest).max(of(smallest))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small random number generator, so that a failure can be repeated.
    struct Random(u64);
    impl Random {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % limit
        }
    }

    fn area(w: u64, h: u64) -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            w: w as f64,
            h: h as f64,
        }
    }

    /// Runs `check` on 500 folders in areas of many shapes. Item keys are their positions.
    fn for_many_folders(check: impl Fn(&[u64], Rect)) {
        let mut random = Random(0x2F6E_2B1A);
        for round in 0..500 {
            let count = match round % 4 {
                0 => random.below(5),
                1 => random.below(100),
                _ => random.below(5001),
            };
            // Real folders have a few huge items and many tiny ones.
            let sizes: Vec<u64> = (0..count)
                .map(|_| {
                    let largest = 1 << random.below(41);
                    random.below(largest)
                })
                .collect();
            let area = area(60 + random.below(363), 20 + random.below(95));
            check(&sizes, area);
        }
    }

    fn arranged(sizes: &[u64], area: Rect) -> Layout<usize> {
        let items = sizes.iter().enumerate();
        arrange(
            items.map(|(key, size)| Item { key, size: *size }).collect(),
            area,
        )
    }

    #[test]
    fn tiles_fill_the_area() {
        for_many_folders(|sizes, area| {
            let layout = arranged(sizes, area);
            if sizes.is_empty() {
                assert!(layout.tiles.is_empty() && layout.more.is_none());
                return;
            }
            let (width, height) = (area.w as usize, area.h as usize);
            let mut times_covered = vec![0; width * height];
            for r in layout.tiles.iter().map(|t| t.rect).chain(layout.more) {
                assert!(r.w >= 1.0 && r.h >= 1.0, "{r:?} is too thin to see");
                for y in r.y as usize..(r.y + r.h) as usize {
                    for x in r.x as usize..(r.x + r.w) as usize {
                        times_covered[y * width + x] += 1;
                    }
                }
            }
            assert!(times_covered.iter().all(|n| *n == 1));
        });
    }

    #[test]
    fn areas_follow_sizes() {
        for_many_folders(|sizes, area| {
            let mut weights: Vec<f64> = sizes.iter().map(|s| *s as f64 + 1.0).collect();
            weights.sort_by(|a, b| b.total_cmp(a));
            weights.truncate(100);
            let total: f64 = weights.iter().sum();
            for (weight, e) in weights.iter().zip(divide(&weights, area, (0.0, 0.0))) {
                let share = (e.right - e.left) * (e.bottom - e.top) / (area.w * area.h);
                let expected = weight / total;
                assert!((share - expected).abs() <= expected * 0.01 + 1e-9);
            }
            assert_eq!(divide(&weights, area, (0.0, 0.0)).len(), weights.len());
        });
    }

    #[test]
    fn bigger_items_come_first() {
        for_many_folders(|sizes, area| {
            let layout = arranged(sizes, area);
            assert!(
                layout
                    .tiles
                    .is_sorted_by(|a, b| sizes[a.key] >= sizes[b.key])
            );
            let largest_hidden = (0..sizes.len())
                .filter(|key| layout.tiles.iter().all(|t| t.key != *key))
                .map(|key| sizes[key])
                .max();
            if let (Some(hidden), Some(last)) = (largest_hidden, layout.tiles.last()) {
                assert!(hidden <= sizes[last.key]);
            }
        });
    }

    #[test]
    fn nothing_is_lost() {
        for_many_folders(|sizes, area| {
            let layout = arranged(sizes, area);
            assert_eq!(layout.tiles.len() + layout.hidden.len(), sizes.len());
            assert!(layout.tiles.len() <= 101);
            let drawn: u64 = layout.tiles.iter().map(|t| sizes[t.key]).sum();
            assert_eq!(drawn + layout.hidden_size, sizes.iter().sum::<u64>());
            assert_eq!(layout.more.is_some(), !layout.hidden.is_empty());
        });
    }

    /// When one item takes up nearly everything, the rest could end up as a sliver.
    #[test]
    fn every_tile_can_be_seen() {
        for_many_folders(|sizes, area| {
            let layout = arranged(sizes, area);
            for r in layout.tiles.iter().map(|t| t.rect).chain(layout.more) {
                assert!(r.w >= 6.0 && r.h >= 3.0, "{r:?} in {area:?}");
            }
        });
        for columns in 30..211 {
            // Empty items get no space of their own.
            let layout = arranged(&[1 << 40, 0, 0], area(columns * 2, 60));
            assert!(layout.more.unwrap().w >= 24.0);
        }
    }

    #[test]
    fn nothing_takes_more_than_half() {
        for_many_folders(|sizes, area| {
            if sizes.iter().filter(|size| **size > 0).count() < 2 {
                return;
            }
            let layout = arranged(sizes, area);
            // Edges are on whole pixels, which can add one row or column.
            let most = area.w * area.h / 2.0 + area.w.max(area.h);
            for r in layout.tiles.iter().map(|t| t.rect).chain(layout.more) {
                assert!(r.w * r.h <= most, "{r:?} in {area:?}");
            }
        });
    }

    #[test]
    fn the_others_keep_their_proportions() {
        let layout = arranged(&[900, 40, 20, 20, 20], area(240, 60));
        assert!(!layout.to_scale);
        let sizes: Vec<f64> = layout.tiles.iter().map(|t| t.rect.w * t.rect.h).collect();
        assert_eq!(sizes[0], 7200.0);
        assert!((sizes[1] / 2880.0 - 1.0).abs() < 0.05, "{sizes:?}");
        assert!((sizes[4] / 1440.0 - 1.0).abs() < 0.05, "{sizes:?}");

        let layout = arranged(&[50, 30, 20], area(240, 60));
        assert!(layout.to_scale);
    }

    /// Each page shows what the ones before had no room for.
    #[test]
    fn pages_show_everything_once() {
        let equal = vec![5; 700];
        let empty = vec![0; 300];
        let mixed: Vec<u64> = (0..900).map(|i| 1 << (i % 40)).collect();
        for sizes in [equal, empty, mixed] {
            for area in [area(60, 10), area(160, 38), area(422, 104)] {
                let mut seen = vec![0; sizes.len()];
                let mut layout = arranged(&sizes, area);
                loop {
                    assert!(!layout.tiles.is_empty(), "a page without items never ends");
                    layout.tiles.iter().for_each(|tile| seen[tile.key] += 1);
                    if layout.hidden.is_empty() {
                        break;
                    }
                    layout = arrange(layout.hidden, area);
                }
                assert!(seen.iter().all(|times| *times == 1));
            }
        }
    }

    #[test]
    fn many_similar_items_fill_half_a_page() {
        let layout = arranged(&[5; 3000], area(240, 54));
        assert!(layout.tiles.len() >= 15, "{}", layout.tiles.len());
    }

    #[test]
    fn one_small_item_is_not_grouped() {
        for_many_folders(|sizes, area| assert_ne!(arranged(sizes, area).hidden.len(), 1));

        let layout = arranged(&[1 << 40, 1], area(200, 60));
        assert_eq!((layout.tiles.len(), layout.hidden.len()), (2, 0));
        let small = layout.tiles[1].rect;
        assert!(
            small.w * small.h >= 100.0,
            "{small:?} is too small to select"
        );
    }

    #[test]
    fn zero_sizes_and_no_items() {
        let empty = arranged(&[], area(200, 60));
        assert!(empty.tiles.is_empty() && empty.hidden.is_empty() && empty.more.is_none());

        let zeros = arranged(&[0, 0, 0], area(200, 60));
        // All equal, so that they can still be told apart and opened.
        assert_eq!((zeros.tiles.len(), zeros.hidden.len()), (3, 0));

        let some = arranged(&[10, 0, 0], area(200, 60));
        assert_eq!((some.tiles.len(), some.hidden.len()), (1, 2));

        let single = arranged(&[0], area(200, 60));
        assert_eq!(single.tiles[0].rect, area(200, 60));
    }

    #[test]
    fn no_room_at_all() {
        assert_eq!(arranged(&[10], area(0, 60)).hidden.len(), 1);
        for area in [area(0, 0), area(0, 60), area(200, 0), area(2, 2)] {
            let layout = arranged(&[10, 5, 1], area);
            assert_eq!(layout.tiles.len() + layout.hidden.len(), 3);
            for r in layout.tiles.iter().map(|t| t.rect).chain(layout.more) {
                assert!([r.x, r.y, r.w, r.h].iter().all(|v| v.is_finite()), "{r:?}");
            }
        }
    }

    #[test]
    fn enormous_sizes_do_not_overflow() {
        let layout = arranged(&[u64::MAX; 5000], area(200, 60));
        assert_eq!(layout.hidden_size, u64::MAX);
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "only meaningful with --release")]
    fn a_huge_folder_is_quick() {
        let mut random = Random(7);
        let sizes: Vec<u64> = (0..1_000_000).map(|_| random.below(1 << 30)).collect();
        let items = sizes
            .iter()
            .map(|size| Item {
                key: (),
                size: *size,
            })
            .collect();

        let start = std::time::Instant::now();
        let layout = arrange(items, area(422, 114));

        let time = start.elapsed();
        assert!(!layout.hidden.is_empty());
        assert!(time.as_millis() < 100, "took {time:?}");
    }
}
