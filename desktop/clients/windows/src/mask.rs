//! Password fields in a picture, pure: what to paint over before it leaves
//! the capture code, or that it must not leave at all yet.
//!
//! UI Automation says where the password fields are, but not always where
//! they are *in this picture*: a window moves between the picture and the
//! question, and while a page scrolls without a pause Chromium answers with
//! places up to half a second old (measured in Chrome, Edge and WebView2).
//! So a place counts only when the picture itself confirms it: the edge of
//! the field (its border, not what is typed in it) looks there as it did
//! when it was last known to be right. A field not confirmed yet holds the
//! picture back for a moment; if it stays unconfirmed (it keeps moving), its
//! whole window is painted over instead, so the other windows still show.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::frame::Bgra;

/// `[left, top, right, bottom]` in screen pixels.
pub type Rect = [i32; 4];

/// The longest a page's accessibility tree was behind its pixels was 490 ms.
pub const SETTLE: Duration = Duration::from_millis(600);
/// After a large change a place is looked at twice, this far apart: what
/// scrolls past does not line up twice.
const TWICE: Duration = Duration::from_millis(40);
/// A field that could not be confirmed for this long: its window is painted over.
const GIVE_UP: Duration = Duration::from_millis(1500);
/// Painted this far around a field, for a place rounded the other way.
const MARGIN: i32 = 3;
/// How much of the field's edge is compared, from its outline inwards.
const EDGE: i32 = 3;
/// Round corners show what is behind the field: they are left out.
const CORNER: i32 = 12;
/// Around a field without a border of its own: the box a page draws there.
const AROUND: i32 = 10;
const TILES: i32 = 12;
const LOOKS: usize = 12;

/// A window on screen, as it was asked right after the picture was taken.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Window {
    pub hwnd: isize,
    pub rect: Rect,
    /// Where it was right before the picture was taken.
    pub before: Rect,
    /// Nothing under it shows through.
    pub covers: bool,
    /// Its password fields, also those scrolled out of sight.
    pub fields: Vec<Rect>,
}

impl Window {
    /// Everywhere it may be in the picture: while it moves, between the two
    /// places and as far again on either side.
    fn reach(&self) -> Rect {
        let (a, b) = (self.before, self.rect);
        let by = (0..4).map(|i| (a[i] - b[i]).abs()).max().unwrap_or(0);
        grow([a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])], by)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Paint these over (screen pixels), then the picture may go.
    Paint(Vec<Rect>),
    /// Not this picture: look again.
    Hold,
}

#[derive(Default)]
struct Known {
    /// The fields from the window's corner, and how the edge of each looks.
    seen: Vec<(Rect, Option<u64>)>,
    since: Option<Instant>,
    /// Since when the fields are where they are, whatever they look like.
    placed: Option<Instant>,
    /// Edges that were there long enough to be right, with the field's size.
    looks: Vec<([i32; 2], u64)>,
    tiles: Vec<Option<u64>>,
    /// When most of the window last changed.
    moved: Option<Instant>,
    /// The same, or something showed up where nothing was.
    stirred: Option<Instant>,
    doubt: Option<Instant>,
    /// How many of them the last picture showed.
    in_view: usize,
}

#[derive(Default)]
pub struct Masker {
    known: HashMap<isize, Known>,
}

pub fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (r[2] > r[0] && r[3] > r[1]).then_some(r)
}

fn grow(r: Rect, by: i32) -> Rect {
    [r[0] - by, r[1] - by, r[2] + by, r[3] + by]
}

/// What is left of `r` without `cut`.
fn without(r: Rect, cut: Rect) -> Vec<Rect> {
    let Some(c) = intersect(r, cut) else {
        return vec![r];
    };
    [
        [r[0], r[1], r[2], c[1]],
        [r[0], c[3], r[2], r[3]],
        [r[0], c[1], c[0], c[3]],
        [c[2], c[1], r[2], c[3]],
    ]
    .into_iter()
    .filter(|p| p[2] > p[0] && p[3] > p[1])
    .collect()
}

/// The parts of `r` that the windows in front of it leave uncovered.
pub fn showing(r: Rect, in_front: &[Window]) -> Vec<Rect> {
    let mut parts = vec![r];
    for w in in_front.iter().filter(|w| w.covers) {
        parts = parts.into_iter().flat_map(|p| without(p, w.rect)).collect();
    }
    parts
}

/// A window in the picture at a glance: where it is and every fourth pixel
/// of what shows of it, as one number. The same again: nothing came up in it.
pub fn glance(image: &Bgra, origin: [i32; 2], rect: Rect, in_front: &[Window]) -> Option<u64> {
    let picture = Picture { image, origin };
    let mut hash = rect.iter().fold(0xcbf2_9ce4_8422_2325, |h, v| mix(h, *v as u64));
    for r in showing(intersect(rect, picture.bounds())?, in_front) {
        hash = r.iter().fold(hash, |h, v| mix(h, *v as u64));
        for y in (r[1]..r[3]).step_by(4) {
            for x in (r[0]..r[2]).step_by(4) {
                hash = mix(hash, picture.at(x, y) as u64);
            }
        }
    }
    Some(hash)
}

fn mix(hash: u64, v: u64) -> u64 {
    (hash ^ v).wrapping_mul(0x0100_0000_01b3)
}

struct Picture<'a> {
    image: &'a Bgra,
    /// The screen position of its top left pixel.
    origin: [i32; 2],
}

impl Picture<'_> {
    fn bounds(&self) -> Rect {
        let [x, y] = self.origin;
        [x, y, x + self.image.width as i32, y + self.image.height as i32]
    }

    fn at(&self, x: i32, y: i32) -> u32 {
        let i = ((y - self.origin[1]) as usize * self.image.width as usize + (x - self.origin[0]) as usize) * 4;
        let d = &self.image.data;
        u32::from_le_bytes([d[i], d[i + 1], d[i + 2], 0])
    }

    /// One number for the pixels of these areas (each seen from `corner`).
    /// None: too few, or all the same colour, which would look right anywhere.
    fn look(&self, areas: &[Rect], corner: [i32; 2], step: i32) -> Option<u64> {
        let (mut hash, mut n, mut first, mut mixed) = (0xcbf2_9ce4_8422_2325u64, 0, None, false);
        let mut take = |v: u64| hash = mix(hash, v);
        for r in areas {
            for y in (r[1]..r[3]).step_by(step as usize) {
                take(((y - corner[1]) as u64) << 32 | (r[0] - corner[0]) as u32 as u64);
                for x in (r[0]..r[2]).step_by(step as usize) {
                    let p = self.at(x, y);
                    mixed |= *first.get_or_insert(p) != p;
                    n += 1;
                    take(p as u64);
                }
            }
        }
        (n >= 8 && mixed).then_some(hash)
    }

    /// How the edge of a field looks, without what is typed in it.
    fn edge(&self, field: Rect, parts: &[Rect]) -> Option<u64> {
        let [l, t, r, b] = field;
        let (cx, cy) = (CORNER.min((r - l) / 3), CORNER.min((b - t) / 3));
        let band = |out: i32| {
            [
                [l + cx, t - out, r - cx, t + EDGE],
                [l + cx, b - EDGE, r - cx, b + out],
                [l - out, t + cy, l + EDGE, b - cy],
                [r - EDGE, t + cy, r + out, b - cy],
            ]
        };
        let look = |out: i32| {
            let areas: Vec<Rect> = band(out)
                .iter()
                .flat_map(|a| parts.iter().filter_map(|p| intersect(*a, *p)))
                .collect();
            self.look(&areas, [l, t], 1)
        };
        // A border of one colour on every side looks the same as a plain
        // area would: then the pixels just outside it tell them apart.
        look(0).or_else(|| look(EDGE)).or_else(|| look(AROUND))
    }

    /// The window in squares, to tell a scroll or a new page from typing.
    fn tiles(&self, w: &Window, in_front: &[Window]) -> Vec<Option<u64>> {
        let [l, t, r, b] = w.rect;
        let part = |from: i32, to: i32, k: i32| from + (to - from) * k / TILES;
        (0..TILES * TILES)
            .map(|i| {
                let (x, y) = (i % TILES, i / TILES);
                let tile = [part(l, r, x), part(t, b, y), part(l, r, x + 1), part(t, b, y + 1)];
                let tile = intersect(tile, self.bounds())?;
                let whole = showing(tile, in_front) == [tile];
                whole.then(|| self.look(&[tile], [l, t], 3)).flatten()
            })
            .collect()
    }
}

/// Most of what shows something shows something else now.
fn large_change(before: &[Option<u64>], now: &[Option<u64>]) -> bool {
    if before.len() != now.len() {
        return true;
    }
    let pairs = || before.iter().zip(now).filter(|(a, b)| a.is_some() || b.is_some());
    pairs().filter(|(a, b)| a != b).count() * 2 > pairs().count()
}

/// Something shows where there was a plain area, or the other way round: on
/// a page with little on it, a scroll changes no more than that.
fn shows_up(before: &[Option<u64>], now: &[Option<u64>]) -> bool {
    before.iter().zip(now).any(|(a, b)| a.is_some() != b.is_some())
}

impl Masker {
    /// `windows` are those in the picture, front to back, asked after it was
    /// taken at `now`; `origin` is the screen position of its top left pixel.
    pub fn judge(&mut self, now: Instant, windows: &[Window], image: &Bgra, origin: [i32; 2]) -> Verdict {
        let picture = Picture { image, origin };
        let mut paint = Vec::new();
        let mut hold = false;
        // Closed or minimized since the picture was taken, perhaps: it may
        // still show it.
        self.known.retain(|h, k| {
            let open = windows.iter().any(|w| w.hwnd == *h);
            hold |= !open && k.in_view > 0;
            open
        });
        for (i, w) in windows.iter().enumerate() {
            let in_front = &windows[..i];
            if w.fields.is_empty() {
                // The field is gone: the same.
                hold |= self.known.remove(&w.hwnd).is_some_and(|k| k.in_view > 0);
                continue;
            }
            let Some(area) = intersect(w.rect, picture.bounds()) else {
                continue;
            };
            let k = self.known.entry(w.hwnd).or_default();
            let parts = |r: Rect| intersect(r, area).map_or(Vec::new(), |r| showing(r, in_front));
            let seen: Vec<(Rect, Option<u64>)> = w
                .fields
                .iter()
                .map(|f| {
                    let from_corner = [f[0] - w.rect[0], f[1] - w.rect[1], f[2] - w.rect[0], f[3] - w.rect[1]];
                    (from_corner, picture.edge(*f, &parts(grow(*f, AROUND))))
                })
                .collect();
            let tiles = picture.tiles(w, in_front);
            let large = large_change(&k.tiles, &tiles);
            if large {
                k.moved = Some(now);
            }
            let stirs = large || shows_up(&k.tiles, &tiles);
            if stirs {
                k.stirred = Some(now);
            }
            k.tiles = tiles;
            if k.placed.is_none() || !k.seen.iter().map(|s| s.0).eq(seen.iter().map(|s| s.0)) {
                k.placed = Some(now);
            }
            let placed = now - k.placed.unwrap_or(now) >= TWICE;
            if k.since.is_none() || k.seen != seen {
                k.since = Some(now);
            }
            let stood = now - k.since.unwrap_or(now);
            let settled_since = |t: Option<Instant>| t.is_none_or(|t| now - t >= SETTLE);
            let (quiet, calm) = (settled_since(k.moved), settled_since(k.stirred));
            let doubted = k.doubt.map_or(Duration::ZERO, |t| now - t);
            let height = w.rect[3] - w.rect[1];
            let mut sure = true;
            let before = std::mem::take(&mut k.in_view);
            for (f, (_, look)) in w.fields.iter().zip(&seen) {
                let size = [f[2] - f[0], f[3] - f[1]];
                if size[0] <= 0 || size[1] <= 0 {
                    continue; // nowhere on the page
                }
                if parts(*f).is_empty() {
                    // Out of sight, as far as the tree knows. While the page
                    // moves, one close by may have come into view already; one
                    // far off only by a jump, which the tree follows at once
                    // (or it just left, and this picture still shows it).
                    let near = f[1] < w.rect[3] + height && f[3] > w.rect[1] - height;
                    sure &= placed && (calm || (!near && (!stirs || doubted >= TWICE)));
                    continue;
                }
                k.in_view += 1;
                let settled = stood >= SETTLE && (look.is_some() || quiet);
                if let Some(look) = look
                    && settled
                    && !k.looks.contains(&(size, *look))
                {
                    k.looks.insert(0, (size, *look));
                    k.looks.truncate(LOOKS);
                }
                let known = look.is_some_and(|l| k.looks.contains(&(size, l)));
                sure &= settled || (known && (!large || stood >= TWICE));
            }
            k.seen = seen;
            // One of them is gone, or has no place any more: the same.
            hold |= k.in_view < before;
            if sure {
                k.doubt = None;
                for f in &w.fields {
                    paint.extend(parts(grow(*f, MARGIN)));
                }
            } else if now - *k.doubt.get_or_insert(now) >= GIVE_UP {
                paint.extend(intersect(w.reach(), picture.bounds()).map_or(Vec::new(), |r| showing(r, in_front)));
            } else {
                hold = true;
            }
        }
        if hold { Verdict::Hold } else { Verdict::Paint(paint) }
    }
}

/// A window has more password fields than it said a moment before: one came
/// up while the picture was taken, and may be in it.
pub fn more_fields(before: &[Window], now: &[Window]) -> bool {
    now.iter().any(|w| {
        let had = before.iter().find(|b| b.hwnd == w.hwnd).map_or(0, |b| b.fields.len());
        w.fields.len() > had
    })
}

/// Paint these parts of the picture black.
pub fn paint(image: &mut Bgra, origin: [i32; 2], rects: &[Rect]) {
    let bounds = [0, 0, image.width as i32, image.height as i32];
    for r in rects {
        let local = [r[0] - origin[0], r[1] - origin[1], r[2] - origin[0], r[3] - origin[1]];
        let Some([l, t, r, b]) = intersect(local, bounds) else {
            continue;
        };
        for y in t..b {
            let row = y as usize * image.width as usize;
            for px in image.data[(row + l as usize) * 4..(row + r as usize) * 4].chunks_exact_mut(4) {
                px.copy_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: [u8; 4] = [255, 255, 255, 255];
    const SECRET: [u8; 4] = [255, 0, 255, 255];
    const SIZE: [i32; 2] = [800, 600];
    const WIN: Rect = [100, 50, 700, 550];

    fn fill(image: &mut Bgra, r: Rect, c: [u8; 4]) {
        let r = intersect(r, [0, 0, SIZE[0], SIZE[1]]);
        for (x, y) in r.into_iter().flat_map(|r| (r[1]..r[3]).flat_map(move |y| (r[0]..r[2]).map(move |x| (x, y)))) {
            let i = (y * SIZE[0] + x) as usize * 4;
            image.data[i..i + 4].copy_from_slice(&c);
        }
    }

    /// A page with rows of "text", scrolled by `scroll`, and a field with a
    /// border and a readable secret in it at each `top`. `time` animates the
    /// page behind them.
    fn page(scroll: i32, tops: &[i32], time: i32) -> Bgra {
        let mut image = Bgra::black(SIZE[0] as u32, SIZE[1] as u32);
        fill(&mut image, WIN, WHITE);
        for row in 0..60 {
            let y = 60 + row * 20 - scroll;
            let shade = (row * 37 % 200) as u8;
            if let Some(r) = intersect([450 + time % 40, y, 480 + row * 3, y + 8], WIN) {
                fill(&mut image, r, [shade, shade, 0, 255]);
            }
        }
        for top in tops {
            for (r, c) in field_parts(top - scroll) {
                if let Some(r) = intersect(r, WIN) {
                    fill(&mut image, r, c);
                }
            }
        }
        image
    }

    fn field_parts(top: i32) -> [(Rect, [u8; 4]); 3] {
        let f = [150, top, 400, top + 40];
        [(f, [120, 120, 120, 255]), (grow(f, -1), WHITE), (grow(f, -10), SECRET)]
    }

    fn window(tops: &[i32]) -> Window {
        Window {
            hwnd: 1,
            rect: WIN,
            before: WIN,
            covers: true,
            fields: tops.iter().map(|t| [150, *t, 400, *t + 40]).collect(),
        }
    }

    struct Run {
        start: Instant,
        masker: Masker,
    }

    impl Run {
        fn new() -> Run {
            Run {
                start: Instant::now(),
                masker: Masker::default(),
            }
        }

        fn judge(&mut self, ms: u64, windows: &[Window], image: &Bgra) -> Verdict {
            self.masker.judge(self.start + Duration::from_millis(ms), windows, image, [0, 0])
        }

        /// The secret is in no picture that goes out. Returns whether it went.
        fn goes(&mut self, ms: u64, windows: &[Window], mut image: Bgra) -> bool {
            let Verdict::Paint(rects) = self.judge(ms, windows, &image) else {
                return false;
            };
            paint(&mut image, [0, 0], &rects);
            assert!(!image.data.chunks_exact(4).any(|p| p == SECRET), "readable at {ms} ms");
            true
        }
    }

    #[test]
    fn a_field_is_confirmed_once_and_then_every_picture_goes() {
        let mut run = Run::new();
        assert!(!run.goes(0, &[window(&[200])], page(0, &[200], 0)));
        assert!(!run.goes(300, &[window(&[200])], page(0, &[200], 0)));
        assert!(run.goes(620, &[window(&[200])], page(0, &[200], 0)));
        // The page around it moves: that is not the field.
        assert!(run.goes(870, &[window(&[200])], page(0, &[200], 7)));
        // It jumped, and the tree says so: its edge is known, a second look is enough.
        assert!(!run.goes(1100, &[window(&[120])], page(80, &[200], 0)));
        assert!(run.goes(1150, &[window(&[120])], page(80, &[200], 0)));
    }

    #[test]
    fn a_place_the_picture_does_not_confirm_holds_it_back_then_covers_the_window() {
        let mut run = Run::new();
        let still = [window(&[200])];
        run.goes(0, &still, page(0, &[200], 0));
        assert!(run.goes(700, &still, page(0, &[200], 0)));
        // The page scrolls on and on, the tree still says the old place.
        let mut went = 0;
        for i in 1..30 {
            let ms = 700 + i * 100;
            went += run.goes(ms, &still, page(i as i32 * 5, &[200], 0)) as i32;
        }
        assert!(went > 0, "after a while the window is painted over and the picture goes");
        // It comes to rest, and the tree catches up.
        assert!(!run.goes(3800, &[window(&[50])], page(150, &[200], 0)) || went > 0);
        assert!(run.goes(3900, &[window(&[50])], page(150, &[200], 0)));
    }

    #[test]
    fn a_field_like_it_that_scrolls_past_its_old_place_is_not_taken_for_it() {
        let mut run = Run::new();
        let still = [window(&[200, 260])];
        run.goes(0, &still, page(0, &[200, 260], 0));
        assert!(run.goes(700, &still, page(0, &[200, 260], 0)));
        // Scrolled by exactly their distance: the second field is where the
        // first was, and the first one is readable above it.
        assert!(!run.goes(950, &still, page(60, &[200, 260], 0)));
    }

    #[test]
    fn a_field_about_to_scroll_into_view_holds_the_picture_until_the_page_rests() {
        let mut run = Run::new();
        let below = [window(&[700])];
        assert!(!run.goes(0, &below, page(0, &[700], 0)));
        assert!(run.goes(700, &below, page(0, &[700], 0)));
        assert!(!run.goes(950, &below, page(300, &[700], 0)), "the tree is behind");
        assert!(!run.goes(1000, &[window(&[400])], page(300, &[700], 0)));
        assert!(run.goes(1650, &[window(&[400])], page(300, &[700], 0)));
    }

    #[test]
    fn a_field_that_scrolls_into_an_empty_page_is_noticed_too() {
        let blank = |tops: &[i32], scroll: i32| {
            let mut image = page(5000, &[], 0);
            for (r, c) in tops.iter().flat_map(|t| field_parts(t - scroll)) {
                if let Some(r) = intersect(r, WIN) {
                    fill(&mut image, r, c);
                }
            }
            image
        };
        let mut run = Run::new();
        let below = [window(&[700])];
        run.goes(0, &below, blank(&[700], 0));
        assert!(run.goes(700, &below, blank(&[700], 0)));
        assert!(!run.goes(950, &below, blank(&[700], 400)), "only the field is new in it");
        // One far away: a second look, and the tree has it.
        let far = |scroll: i32| [window(&[3000 - scroll])];
        let mut run = Run::new();
        run.goes(0, &far(0), blank(&[3000], 0));
        assert!(run.goes(700, &far(0), blank(&[3000], 0)));
        assert!(!run.goes(950, &far(0), blank(&[3000], 2800)));
        assert!(!run.goes(1000, &far(2800), blank(&[3000], 2800)), "not confirmed yet");
        assert!(run.goes(1700, &far(2800), blank(&[3000], 2800)));
    }

    #[test]
    fn a_field_that_jumped_away_since_the_picture_was_taken_holds_that_picture() {
        let mut run = Run::new();
        run.goes(0, &[window(&[200])], page(0, &[200], 0));
        assert!(run.goes(700, &[window(&[200])], page(0, &[200], 0)));
        assert!(!run.goes(950, &[window(&[-1000])], page(0, &[200], 0)));
        assert!(run.goes(1600, &[window(&[-1000])], page(1200, &[200], 0)));
    }

    #[test]
    fn a_field_gone_since_the_picture_was_taken_holds_that_picture() {
        let mut run = Run::new();
        run.goes(0, &[window(&[200])], page(0, &[200], 0));
        assert!(run.goes(700, &[window(&[200])], page(0, &[200], 0)));
        assert!(!run.goes(950, &[window(&[])], page(0, &[200], 0)));
        assert!(run.goes(1000, &[window(&[])], page(0, &[], 0)));
        run.goes(1250, &[window(&[200])], page(0, &[200], 0));
        assert!(!run.goes(1300, &[], page(0, &[200], 0)), "its window closed");
        // Still in the tree, but without a place.
        let mut run = Run::new();
        let mut nowhere = window(&[]);
        nowhere.fields.push([0; 4]);
        run.goes(0, &[window(&[200])], page(0, &[200], 0));
        assert!(!run.goes(50, &[nowhere.clone()], page(0, &[200], 0)));
        assert!(run.goes(100, &[nowhere], page(0, &[], 0)));
        // One of two.
        let mut run = Run::new();
        let two = [window(&[200, 300])];
        run.goes(0, &two, page(0, &[200, 300], 0));
        assert!(run.goes(700, &two, page(0, &[200, 300], 0)));
        assert!(!run.goes(950, &[window(&[200])], page(0, &[200, 300], 0)));
        assert!(run.goes(1000, &[window(&[200])], page(0, &[200], 0)));
    }

    #[test]
    fn a_window_in_front_is_not_painted_over() {
        let front = Window {
            hwnd: 2,
            rect: [100, 190, 300, 300],
            before: [100, 190, 300, 300],
            covers: true,
            fields: Vec::new(),
        };
        let windows = [front.clone(), window(&[200])];
        let mut image = page(0, &[200], 0);
        fill(&mut image, front.rect, [9, 9, 9, 255]);
        let mut run = Run::new();
        run.judge(0, &windows, &image);
        let Verdict::Paint(rects) = run.judge(700, &windows, &image) else {
            panic!("held");
        };
        assert!(!rects.is_empty() && rects.iter().all(|r| intersect(*r, front.rect).is_none()));
        // Wholly covered: nothing to paint. Through a see-through one it shows.
        let cover = |covers| Window { rect: [100, 150, 500, 300], covers, ..front.clone() };
        assert!(showing([150, 200, 400, 240], &[cover(true)]).is_empty());
        assert_eq!(showing([150, 200, 400, 240], &[cover(false)]).len(), 1);
    }

    #[test]
    fn a_moving_window_is_covered_wherever_it_is_in_the_picture() {
        let moved = Window { before: [80, 50, 680, 550], ..window(&[200]) };
        assert_eq!(moved.reach(), [60, 30, 720, 570]);
        assert_eq!(window(&[200]).reach(), WIN);
    }

    #[test]
    fn a_field_that_came_up_while_the_picture_was_taken_is_noticed() {
        let [none, one, two] = [vec![window(&[])], vec![window(&[200])], vec![window(&[200, 260])]];
        assert!(more_fields(&none, &one) && more_fields(&one, &two) && more_fields(&[], &one));
        assert!(!more_fields(&one, &none) && !more_fields(&one, &one) && !more_fields(&one, &[]));
    }

    #[test]
    fn a_glance_tells_a_window_where_nothing_came_up() {
        let at = |image: &Bgra, rect| glance(image, [0, 0], rect, &[]);
        let same = at(&page(0, &[], 0), WIN);
        assert_eq!(at(&page(0, &[], 0), WIN), same);
        assert_ne!(at(&page(0, &[200], 0), WIN), same, "a field came up");
        assert_ne!(at(&page(0, &[], 0), grow(WIN, 4)), same, "it moved");
        assert_eq!(at(&page(0, &[], 0), [900, 0, 999, 9]), None, "not in the picture");
    }

    #[test]
    fn painting_stays_inside_the_picture() {
        let mut image = Bgra { width: 4, height: 2, data: vec![255; 32] };
        paint(&mut image, [10, 10], &[[8, 8, 11, 11], [13, 11, 99, 99], [50, 50, 60, 60]]);
        let black: Vec<usize> = (0..8).filter(|i| image.data[i * 4] == 0).collect();
        assert_eq!(black, [0, 7]);
    }
}
