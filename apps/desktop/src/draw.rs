// SPDX-License-Identifier: AGPL-3.0-only
//! The shapes: you are round and pink, your agent is square and yellow, and where the two overlap is orange. Time is
//! drawn as dots on still water.

use crate::recorder::{Clock, Kind, Piece};
use crate::theme::{ORANGE, PINK, Theme, YELLOW};
use gpui::{
    BorderStyle, Bounds, Canvas, ContentMask, Hsla, Img, Pixels, SharedString, Window, canvas, img,
    point, prelude::*, px, quad, rgb, size, transparent_black,
};
use std::ops::Range;

pub fn area(x: Pixels, y: Pixels, w: Pixels, h: Pixels) -> Bounds<Pixels> {
    Bounds::new(point(x, y), size(w.max(px(0.)), h.max(px(0.))))
}

pub fn fill(window: &mut Window, bounds: Bounds<Pixels>, radius: Pixels, color: Hsla) {
    let style = BorderStyle::default();
    window.paint_quad(quad(
        bounds,
        radius,
        color,
        px(0.),
        transparent_black(),
        style,
    ));
}

/// A dot that starts and ends on whole pixels of the screen, so every one in a row comes out alike.
pub fn dot(window: &mut Window, x: f32, y: f32, radius: f32, color: Hsla) {
    let scale = window.scale_factor();
    let whole = |n: f32| (n * scale).round() / scale;
    let side = whole(radius * 2.).max(1. / scale);
    let bounds = area(
        px(whole(x - side / 2.)),
        px(whole(y - side / 2.)),
        px(side),
        px(side),
    );
    fill(window, bounds, px(side / 2.), color);
}

fn within(window: &mut Window, bounds: Bounds<Pixels>, paint: impl FnOnce(&mut Window)) {
    window.with_content_mask(Some(ContentMask { bounds }), paint);
}

pub fn ink(hex: u32, alpha: f32) -> Hsla {
    Hsla::from(rgb(hex)).opacity(alpha)
}

/// Who was there. A missing half is a dashed outline.
#[derive(Clone, Copy, PartialEq)]
pub struct Who {
    pub you: bool,
    pub agent: bool,
}

impl From<Kind> for Who {
    fn from(kind: Kind) -> Who {
        Who {
            you: kind != Kind::Alone,
            agent: kind != Kind::You,
        }
    }
}

/// The logo at this height, with the halves moved `apart`, in hundredths of the height.
pub fn mark(height: f32, who: Who, apart: f32, line: Hsla) -> Canvas<()> {
    let wide = height * (166. + apart.max(0.)) / 100.;
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let u = |n: f32| px(n * height / 100.);
            let at = |x: f32, y: f32, side: f32| {
                area(b.origin.x + u(x), b.origin.y + u(y), u(side), u(side))
            };
            let (round, square) = (at(2., 4., 92.), at(70. + apart, 4., 92.));
            let mut outline = |bounds, radius| {
                let (none, width) = (transparent_black(), u(8.).max(px(1.2)));
                window.paint_quad(quad(bounds, radius, none, width, line, BorderStyle::Dashed));
            };
            if !who.you {
                outline(round, u(46.));
            }
            if !who.agent {
                outline(square, u(8.));
            }
            if who.agent {
                fill(window, square, u(8.), ink(YELLOW, 1.));
            }
            if who.you {
                fill(window, round, u(46.), ink(PINK, 1.));
            }
            if who.you && who.agent {
                within(window, square, |w| {
                    fill(w, round, u(46.), ink(ORANGE, 1.));
                });
            }
        },
    )
    .w(px(wide))
    .h(px(height))
    .flex_none()
}

/// One of the two characters, pictured from the landing page's own.
pub fn pal(name: &'static str, furry: bool, side: f32) -> Img {
    let set = if furry { "furry/" } else { "" };
    img(SharedString::from(format!("pals/{set}{name}.png")))
        .size(px(side))
        .flex_none()
}

/// How thick a stream is: each half, how far the two overlap, the water over and under them, and how far apart its dots
/// are.
#[derive(Clone, Copy)]
pub struct Thick {
    pub half: f32,
    pub overlap: f32,
    pub shore: f32,
    pub cell: f32,
}

impl Thick {
    pub const BIG: Thick = Thick {
        half: 54.,
        overlap: 24.,
        shore: 40.,
        cell: 8.,
    };
    pub const SHEET: Thick = Thick {
        half: 36.,
        overlap: 16.,
        shore: 22.,
        cell: 6.,
    };
    /// A day of the diary.
    pub const DAY: Thick = Thick {
        half: 42.,
        overlap: 18.,
        shore: 15.,
        cell: 7.,
    };
    /// Water with nothing on it.
    pub const CALM: Thick = Thick {
        half: 0.,
        overlap: 0.,
        shore: 13.,
        cell: 7.,
    };

    pub fn height(self) -> f32 {
        self.half * 2. - self.overlap + self.shore * 2.
    }
}

/// Joins pieces of one kind that touch, or whose gap is too small to see. Pieces come in order of time.
pub fn joined(pieces: &[Piece], wanted: impl Fn(Kind) -> bool, unseen: i64) -> Vec<Range<i64>> {
    let mut out: Vec<Range<i64>> = Vec::new();
    for p in pieces.iter().filter(|p| wanted(p.kind)) {
        match out.last_mut() {
            Some(last) if p.at.start - last.end <= unseen => last.end = last.end.max(p.at.end),
            _ => out.push(p.at.clone()),
        }
    }
    out
}

/// How much of a dot's own width was busy, how far it is from the nearer end, and how long the whole stretch is.
fn busy(all: &[Range<f32>], x: f32, cell: f32) -> (f32, f32, f32) {
    let mut most = (0., 0., 0.);
    for r in all {
        let part = (r.end.min(x + cell / 2.) - r.start.max(x - cell / 2.)) / cell;
        if part > most.0 {
            most = (part.min(1.), (x - r.start).min(r.end - x), r.end - r.start);
        }
    }
    most
}

/// The whole sheet rises and falls a little, so the streams lie on water and not on a ruler.
fn sway(x: f32) -> f32 {
    4. * (x * 0.011).sin() + 2.5 * (x * 0.027 + 1.).sin()
}

/// What a stream is drawn from.
#[derive(Clone)]
pub struct Stream {
    /// The work, a list for each session.
    pub work: Vec<Vec<Piece>>,
    /// Work that is there but not what's being looked at: only its shape shows.
    pub faint: Vec<Vec<Piece>>,
    pub shown: Range<i64>,
    pub thick: Thick,
    /// Water kept clear at the end, for the two of them to float on.
    pub after: f32,
    pub ink: Hsla,
}

/// Work along a line of time, as two streams of dots. `grown` runs from 0 to 1 as it arrives. Work too short for a dot of
/// its own still gets a small one.
pub fn stream(window: &mut Window, b: Bounds<Pixels>, s: &Stream, grown: f32) {
    let (wide, tall) = (f32::from(b.size.width), f32::from(b.size.height));
    let (left, top) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let Thick {
        half,
        overlap,
        shore,
        cell,
    } = s.thick;
    let scale = (wide - s.after) / (s.shown.end - s.shown.start).max(1) as f32;
    let unseen = (1. / scale) as i64;
    let lane = |work: &[Vec<Piece>], wanted: fn(Kind) -> bool| -> Vec<Range<f32>> {
        let place = |at: i64| (at.clamp(s.shown.start, s.shown.end) - s.shown.start) as f32 * scale;
        let each = work.iter().flat_map(|w| joined(w, wanted, unseen));
        each.map(|r| place(r.start)..place(r.end)).collect()
    };
    let lanes = [&s.work, &s.faint].map(|work| {
        (
            lane(work, |k| k != Kind::Alone),
            lane(work, |k| k != Kind::You),
        )
    });
    let (lower, middle) = (shore + half - overlap, shore + half / 2.);
    let rise = if shore > 10. { 1. } else { 0.3 };
    let step = cell * 0.87;
    // Every other row sits half a dot along.
    let rows = |odd: bool| {
        let start = if odd { cell } else { cell / 2. };
        let count = ((wide - start) / cell).ceil().max(0.) as usize;
        let xs = (0..count).map(move |i| start + i as f32 * cell);
        xs.map(|x| {
            let at = |l: &(Vec<_>, Vec<_>)| (busy(&l.0, x, cell), busy(&l.1, x, cell));
            (x, at(&lanes[0]), at(&lanes[1]))
        })
        .collect::<Vec<_>>()
    };
    let columns = [rows(false), rows(true)];
    for row in 0..(tall / step) as usize {
        let y = step * (row as f32 + 0.5);
        let mine = y > shore && y < shore + half;
        let its = y > lower && y < lower + half;
        let edge = (y.min(tall - y) / (tall * 0.26)).min(1.);
        // How much of this dot is yours, and how much the agent's.
        let shares = |(you, agent): &((f32, f32, f32), (f32, f32, f32))| {
            let mut human = if mine { you.0 } else { 0. };
            let round = (half / 2.).min(you.2 / 2.);
            if you.2 > cell * 4. && you.1 < round {
                // Your ends are round, like you are.
                let far = ((round - you.1).powi(2) + (y - middle).powi(2)).sqrt();
                if far > round + cell * 0.2 {
                    human = 0.;
                }
            }
            (human, if its { agent.0 } else { 0. })
        };
        for (x, work, faint) in &columns[row % 2] {
            let (human, machine) = shares(work);
            let (behind, beside) = shares(faint);
            let (part, back) = (human.max(machine), behind.max(beside));
            let arrived = (grown * 2. - x / wide).clamp(0.3, 1.);
            let (size, color) = if part > 0. {
                let color = match (human > 0., machine > 0.) {
                    (true, true) => ORANGE,
                    (true, _) => PINK,
                    _ => YELLOW,
                };
                ((0.22 + 0.18 * part) * arrived, ink(color, 1.))
            } else if back > 0. {
                ((0.22 + 0.18 * back) * arrived, s.ink.opacity(0.13))
            } else {
                let ripple =
                    0.035 * (x * 0.021 + y * 0.05).sin() + 0.02 * (x * 0.05 - y * 0.03).sin();
                (0.1 + ripple, s.ink.opacity(0.26 * edge))
            };
            let r = size * cell;
            let (x, y) = (left + x, top + y + sway(*x) * rise);
            dot(window, x, y, r, color);
        }
    }
}

/// The logo, stretched: a pink pill for your time, a yellow block for the agent's, orange where one lies over the other.
/// `most` is the length that would fill the whole width.
pub fn split(clock: Clock, most: i64) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let tall = b.size.height;
            let wide = |ms: i64| b.size.width * (ms as f32 / most.max(1) as f32).min(1.);
            let (you, counted) = (wide(clock.you), wide(clock.counted()));
            let block =
                |from: Pixels, to: Pixels| area(b.origin.x + from, b.origin.y, to - from, tall);
            if clock.alone > 0 {
                let from = (counted - tall / 2.).max(px(0.));
                let to = (counted + wide(clock.alone)).max(from + tall);
                fill(window, block(from, to), px(3.), ink(YELLOW, 1.));
            }
            if clock.counted() > 0 {
                let pill = block(px(0.), counted.max(tall));
                fill(window, pill, tall / 2., ink(PINK, 1.));
                within(window, block(you, counted.max(tall)), |w| {
                    if clock.tandem > 0 {
                        fill(w, pill, tall / 2., ink(ORANGE, 1.));
                    }
                });
            }
        },
    )
}

/// How high the water stands between two days. Around each day's middle it is at that day's own height.
fn level(values: &[f32], at: f32) -> f32 {
    let last = values.len().saturating_sub(1);
    let left = (at.floor().max(0.) as usize).min(last);
    let (from, to) = (values[left], values[(left + 1).min(last)]);
    let t = ((at - left as f32 - 0.08) / 0.84).clamp(0., 1.);
    from + (to - from) * t * t * (3. - 2. * t)
}

/// Days as one stream. Counted time rises above the line and the agent's own hangs under it, both to one scale.
pub struct Wake {
    pub days: Vec<Clock>,
    /// From the top to the line.
    pub line: f32,
    /// How many pixels a millisecond is.
    pub scale: f32,
    pub ink: Hsla,
}

pub fn wake(window: &mut Window, b: Bounds<Pixels>, s: &Wake, grown: f32) {
    const CELL: f32 = 8.;
    if s.days.is_empty() {
        return;
    }
    let (wide, tall) = (f32::from(b.size.width), f32::from(b.size.height));
    let (left, top) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let of = |part: fn(&Clock) -> i64| -> Vec<f32> {
        let grown = 1. - (1. - grown).powi(3);
        let days = s.days.iter();
        days.map(|c| part(c) as f32 * s.scale * grown).collect()
    };
    let (you, both, alone) = (of(|c| c.you), of(|c| c.tandem), of(|c| c.alone));
    let step = CELL * 0.87;
    for row in 0..(tall / step) as usize {
        let y = step * (row as f32 + 0.5);
        let start = if row % 2 == 1 { CELL } else { CELL / 2. };
        let edge = (y.min(tall - y) / (tall * 0.2)).min(1.);
        for i in 0..((wide - start) / CELL).ceil().max(0.) as usize {
            let x = start + i as f32 * CELL;
            let at = x / wide * s.days.len() as f32 - 0.5;
            let shared = level(&both, at);
            let above = s.line - y;
            let sunk = (shared + level(&you, at) - above).min(level(&alone, at) + above);
            let shore = ((x + CELL) / 26.).min((wide - x + CELL) / 26.).min(1.);
            let calm = 0.1 + 0.035 * (x * 0.021 + y * 0.05).sin();
            let (size, color) = if sunk > 0. {
                let color = match above {
                    up if up < 0. => YELLOW,
                    up if up < shared => ORANGE,
                    _ => PINK,
                };
                // Dots grow over the first row and a half, so the edge is a soft curve and not a staircase.
                ((calm + 0.24 * sunk / CELL).min(0.42), ink(color, 1.))
            } else {
                (calm, s.ink.opacity(0.26 * edge))
            };
            let y = top + y + sway(x) * 0.6;
            dot(window, left + x, y, size * shore * CELL, color);
        }
    }
}

/// Water in the bottom of a card, filled to `full` of its height, the lower `shared` of it orange.
pub fn pond(window: &mut Window, b: Bounds<Pixels>, full: f32, shared: f32, round: f32) {
    const CELL: f32 = 8.;
    let (wide, tall) = (f32::from(b.size.width), f32::from(b.size.height));
    let (left, top) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let (deep, step) = (tall * full, CELL * 0.87);
    for row in 0..(deep / step).ceil() as usize {
        let up = step * (row as f32 + 0.5);
        if up >= deep {
            break;
        }
        let color = ink(if up < deep * shared { ORANGE } else { YELLOW }, 1.);
        let size = (0.2 + 0.13 * (deep - up) / CELL).min(0.42) * CELL;
        let start = if row % 2 == 1 { 0. } else { CELL / 2. };
        for i in 0..=((wide - start) / CELL) as usize {
            let x = start + i as f32 * CELL;
            // The whole sheet bends, least at the bottom, so every row stays whole.
            let bend = up / deep * (4.5 * (x * 0.035 + full * 9.).sin() + 2. * (x * 0.08).sin());
            let y = up - bend;
            // The card's lower corners are round, and nothing clips to that here, so dots there shrink to fit.
            let (aside, below) = (round - x.min(wide - x), round - y);
            let size = match aside > 0. && below > 0. {
                true => size.min(round - aside.hypot(below)),
                false => size,
            };
            if size < 1.2 {
                continue;
            }
            within(window, b, |w| dot(w, left + x, top + tall - y, size, color));
        }
    }
}

/// A day of the month as its own small logo: the bigger a half, the longer it was there.
pub fn day_mark(clock: Clock, most: i64, none: Hsla) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            let u = (w / 100.).min(h / 50.);
            let most = most.max(1) as f32;
            let ran = clock.tandem + clock.alone;
            let round = (clock.counted() as f32 / most).sqrt() * 48.;
            let side = (ran as f32 / most).sqrt() * 43.;
            let middle = b.center();
            if round + side < 1. {
                let dot = area(middle.x - px(1.5), middle.y - px(1.5), px(3.), px(3.));
                fill(window, dot, px(1.5), none);
                return;
            }
            let shared = clock.tandem as f32 / clock.counted().min(ran).max(1) as f32;
            let overlap = match clock.tandem {
                0 => -3.,
                _ => round.min(side) * 0.5 * shared.min(1.),
            };
            let both = round > 0. && side > 0.;
            let wide = round + side - if both { overlap } else { 0. };
            let left = middle.x - px(wide * u / 2.);
            let at = |x: f32, s: f32| {
                area(
                    left + px(x * u),
                    middle.y - px(s * u / 2.),
                    px(s * u),
                    px(s * u),
                )
            };
            let you = at(0., round);
            let agent = at(if both { round - overlap } else { 0. }, side);
            fill(window, agent, px(2.), ink(YELLOW, 1.));
            fill(window, you, px(round * u / 2.), ink(PINK, 1.));
            if clock.tandem > 0 {
                within(window, agent, |w| {
                    fill(w, you, px(round * u / 2.), ink(ORANGE, 1.));
                });
            }
        },
    )
}

/// A small picture of the app in light, in dark, or half and half.
pub fn look_picture(halves: [Theme; 2]) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let u = b.size.width / 200.;
            let middle = b.origin.x + b.size.width / 2.;
            for (i, t) in halves.into_iter().enumerate() {
                let left = if i == 0 { b.origin.x } else { middle };
                let half = area(left, b.origin.y, b.size.width / 2., b.size.height);
                let at = |x: f32, y: f32, w: f32, h: f32| {
                    area(b.origin.x + u * x, b.origin.y + u * y, u * w, u * h)
                };
                within(window, half, |w| {
                    fill(w, b, px(8.), if t.dark { t.page } else { t.line });
                    fill(w, at(14., 14., 26., 5.), u * 2.5, t.off);
                    fill(w, at(14., 26., 18., 5.), u * 2.5, t.rest);
                    fill(w, at(56., 14., 46., 13.), u * 3., t.ink);
                    let row = |w: &mut Window, y: f32, until: f32, hex: u32| {
                        let mut x = 56.;
                        while x < until {
                            fill(w, at(x, y, 4.6, 4.6), u * 2.3, ink(hex, 1.));
                            x += 6.;
                        }
                    };
                    row(w, 42., 134., PINK);
                    row(w, 48., 134., PINK);
                    row(w, 54., 152., ORANGE);
                    row(w, 60., 152., YELLOW);
                    row(w, 66., 152., YELLOW);
                    fill(w, at(126., 32., 27., 27.), u * 13.5, ink(PINK, 1.));
                    fill(w, at(155., 46., 26., 26.), u * 6., ink(YELLOW, 1.));
                });
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_water_stands_at_each_days_own_height() {
        let days = [3., 0., 5., 5., 1.];
        for (i, value) in days.iter().enumerate() {
            assert_eq!(level(&days, i as f32), *value);
        }
        assert_eq!((level(&days, -0.5), level(&days, 4.5)), (3., 1.));
        assert!((0..40).all(|i| (0. ..=5.).contains(&level(&days, i as f32 / 10.))));
        assert_eq!(level(&[2.], 0.4), 2.);
    }

    #[test]
    fn pieces_join_across_gaps_nobody_would_see() {
        let piece = |at, kind| Piece { at, kind };
        let pieces = [
            piece(0..10, Kind::You),
            piece(10..20, Kind::Tandem),
            piece(21..30, Kind::Tandem),
            piece(30..40, Kind::Alone),
            piece(60..70, Kind::You),
        ];
        assert_eq!(joined(&pieces, |k| k != Kind::Alone, 1), [0..30, 60..70]);
        assert!(
            joined(&pieces, |k| k != Kind::You, 1)
                .iter()
                .eq([&(10..40)])
        );
        assert_eq!(joined(&pieces, |k| k == Kind::Tandem, 0), [10..20, 21..30]);
    }
}
