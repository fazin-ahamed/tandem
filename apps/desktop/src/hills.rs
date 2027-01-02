// SPDX-License-Identifier: AGPL-3.0-only
//! Furry mode's graphs: time as smooth hills, shaded with dots, instead of streams of dots with the two of them on top.

use crate::draw::{self, Stream, Wake, area, dot, fill, ink};
use crate::recorder::{Kind, Piece};
use crate::theme::{ORANGE, PINK, Theme, YELLOW};
use gpui::{
    Background, Bounds, PathBuilder, Pixels, Window, linear_color_stop, linear_gradient, point, px,
};
use std::ops::Range;

/// Work along a line of time: streams, or hills as high as each part of it was busy. `grown` runs from 0 to 1 as it
/// arrives, and `now` is where the marker stands.
pub fn stream(
    window: &mut Window,
    b: Bounds<Pixels>,
    s: &Stream,
    now: Option<i64>,
    t: Theme,
    grown: f32,
) {
    if !t.furry {
        return draw::stream(window, b, s, grown);
    }
    let (wide, tall) = (f32::from(b.size.width), f32::from(b.size.height));
    let count = (wide / 7.).round().max(1.) as usize;
    let of = |work: &[Vec<Piece>]| match work.is_empty() {
        true => Vec::new(),
        false => soften(&busy(work.iter().flatten(), &s.shown, count)),
    };
    let long = (s.shown.end - s.shown.start).max(1) as f32;
    let sheet = Hills {
        bands: of(&s.work),
        faint: of(&s.faint),
        line: tall / 2.,
        scale: tall / 2. - 7.,
        mark: now.map(|now| (now - s.shown.start) as f32 / long),
    };
    hills(window, b, &sheet, t, grown);
}

/// Days side by side, as one stream or as hills.
pub fn wake(window: &mut Window, b: Bounds<Pixels>, s: &Wake, t: Theme, grown: f32) {
    if !t.furry {
        return draw::wake(window, b, s, grown);
    }
    let days = s.days.iter();
    let sheet = Hills {
        bands: days
            .map(|c| [c.you as f32, c.tandem as f32, c.alone as f32])
            .collect(),
        faint: Vec::new(),
        line: s.line,
        scale: s.scale,
        mark: None,
    };
    hills(window, b, &sheet, t, grown);
}

/// An agent's pond: `full` of its height, orange as far up as `shared`. In furry mode two smooth swells, one behind the
/// other. `round` is the card's lower corners.
pub fn pond(window: &mut Window, b: Bounds<Pixels>, full: f32, shared: f32, round: f32, t: Theme) {
    if !t.furry {
        return draw::pond(window, b, full, shared, round);
    }
    let (wide, tall) = (f32::from(b.size.width), f32::from(b.size.height));
    let (left, floor) = (f32::from(b.origin.x), f32::from(b.origin.y) + tall);
    let deep = tall * full.max(0.);
    let swell = |x: f32, at: f32| (x * 0.021 + at).sin() * 7. + (x * 0.043 + at * 2.).sin() * 2.5;
    // Never lower than the round corners reach, once it has risen.
    let ran = |x: f32| (deep + swell(x, 0.6)).max(round + 1.) * (deep / 12.).min(1.);
    let both = |x: f32| match shared {
        part if part <= 0. => 0.,
        part if part >= 0.995 => ran(x),
        part => (deep * part + swell(x, 3.4) * 0.8).clamp(0., ran(x)),
    };
    // How far up the card's corner reaches at this place.
    let corner = |x: f32| {
        let aside = (round - x.min(wide - x)).max(0.);
        round - (round * round - aside * aside).max(0.).sqrt()
    };
    let mut layer = |height: &dyn Fn(f32) -> f32, from: u32, to: u32, deeper: u32| {
        let mut path = PathBuilder::fill();
        let end = (wide / 3.).ceil() as usize;
        let at = |i: usize| (i as f32 * 3.).min(wide);
        path.move_to(point(px(left), px(floor - height(0.).max(corner(0.)))));
        for x in (1..=end).map(at) {
            path.line_to(point(px(left + x), px(floor - height(x).max(corner(x)))));
        }
        for x in (0..=end).rev().map(at) {
            path.line_to(point(px(left + x), px(floor - corner(x))));
        }
        path.close();
        let fade = linear_gradient(
            180.,
            linear_color_stop(ink(from, 1.), 0.),
            linear_color_stop(ink(to, 1.), 1.),
        );
        if let Ok(path) = path.build() {
            window.paint_path(path, fade);
        }
        const CELL: f32 = 7.;
        let most = (0..=end).map(|i| height(at(i))).fold(0., f32::max) * 0.72;
        for row in 0..(most / (CELL * 0.87)) as usize {
            let up = (row as f32 + 0.5) * CELL * 0.87;
            let size = (1. - up / most).powf(1.3) * CELL * 0.36;
            let start = if row % 2 == 1 { CELL } else { CELL / 2. };
            for i in 0..((wide - start) / CELL).ceil().max(0.) as usize {
                let x = start + i as f32 * CELL;
                if size >= 0.4 && up + size < height(x) && up - size > corner(x) {
                    dot(window, left + x, floor - up, size, ink(deeper, 1.));
                }
            }
        }
    };
    layer(&ran, 0xffe267, YELLOW, 0xf2b705);
    if shared > 0. {
        layer(&both, 0xff8a52, ORANGE, 0xe2501a);
    }
}

/// What stands at one place: you on your own, the two of you, and the agent by itself.
type Band = [f32; 3];

/// A smooth line through the middle of every place. It never goes above or below the two it runs between.
fn smooth(values: Vec<f32>) -> impl Fn(f32) -> f32 {
    let last = values.len().saturating_sub(1);
    let step: Vec<f32> = values.windows(2).map(|w| w[1] - w[0]).collect();
    let lean: Vec<f32> = (0..values.len())
        .map(|i| match i == 0 || i == last {
            false if step[i - 1] * step[i] > 0. => 2. / (1. / step[i - 1] + 1. / step[i]),
            _ => 0.,
        })
        .collect();
    move |at| {
        let x = (at - 0.5).clamp(0., last as f32);
        let i = (x as usize).min(last.saturating_sub(1));
        let Some(&next) = values.get(i + 1) else {
            return values.first().copied().unwrap_or(0.);
        };
        let t = x - i as f32;
        let (t2, t3) = (t * t, t * t * t);
        (2. * t3 - 3. * t2 + 1.) * values[i]
            + (t3 - 2. * t2 + t) * lean[i]
            + (3. * t2 - 2. * t3) * next
            + (t3 - t2) * lean[i + 1]
    }
}

/// A stretch of the clock cut into `count` even parts, and how full each was, from 0 to 1. Projects at the same time
/// count once. A part with anything in it is more than half full, so a short moment doesn't go missing.
fn busy<'a>(work: impl Iterator<Item = &'a Piece>, shown: &Range<i64>, count: usize) -> Vec<Band> {
    const SEEN: f32 = 0.6;
    let mut out = vec![[0.; 3]; count];
    let part = (shown.end - shown.start) as f64 / count.max(1) as f64;
    if part <= 0. {
        return out;
    }
    let mut turns: Vec<(i64, i32, i32)> = work
        .flat_map(|p| {
            let (you, agent) = ((p.kind != Kind::Alone) as i32, (p.kind != Kind::You) as i32);
            [(p.at.start, you, agent), (p.at.end, -you, -agent)]
        })
        .collect();
    turns.sort_unstable_by_key(|t| t.0);
    let (mut you, mut agent) = (0, 0);
    for (i, turn) in turns.iter().enumerate() {
        you += turn.1;
        agent += turn.2;
        let next = turns.get(i + 1).map_or(turn.0, |t| t.0);
        let (from, to) = (turn.0.max(shown.start), next.min(shown.end));
        let kind = match (you > 0, agent > 0) {
            (true, false) => 0,
            (true, true) => 1,
            (false, true) => 2,
            _ => continue,
        };
        if to <= from {
            continue;
        }
        let place = |at: i64| (at - shown.start) as f64 / part;
        let (from, to) = (place(from), place(to));
        for (i, band) in out.iter_mut().enumerate().skip(from as usize) {
            if i as f64 >= to {
                break;
            }
            band[kind] += (to.min(i as f64 + 1.) - from.max(i as f64)) as f32;
        }
    }
    for band in &mut out {
        let mine = band[0] + band[1];
        if mine > 0. && mine < SEEN {
            band[0] *= SEEN / mine;
            band[1] *= SEEN / mine;
        }
        if band[2] > 0. {
            band[2] = band[2].max(SEEN);
        }
    }
    out
}

/// Rounds the shoulders of every hill by letting each part run a little into the ones beside it.
fn soften(bands: &[Band]) -> Vec<Band> {
    const REACH: isize = 4;
    let weight = |far: isize| (-(far as f32 / 2.).powi(2) / 2.).exp();
    let sum: f32 = (-REACH..=REACH).map(weight).sum();
    (0..bands.len() as isize)
        .map(|i| {
            let mut out = [0.; 3];
            for far in -REACH..=REACH {
                let Some(band) = usize::try_from(i + far).ok().and_then(|i| bands.get(i)) else {
                    continue;
                };
                for (out, value) in out.iter_mut().zip(band) {
                    *out += value * weight(far) / sum;
                }
            }
            out
        })
        .collect()
}

/// Time as smooth hills: yours stand above the line, pink on your own and orange with your agent, and what the agent did
/// by itself hangs below it in yellow.
struct Hills {
    bands: Vec<Band>,
    /// Hills that are there but not what's being looked at: only their shape shows.
    faint: Vec<Band>,
    /// From the top to the line.
    line: f32,
    /// How many pixels high one is.
    scale: f32,
    /// Where the marker stands, from 0 to 1.
    mark: Option<f32>,
}

fn hills(window: &mut Window, b: Bounds<Pixels>, s: &Hills, t: Theme, grown: f32) {
    let (wide, tall) = (f32::from(b.size.width), f32::from(b.size.height));
    let (left, line) = (f32::from(b.origin.x), f32::from(b.origin.y) + s.line);
    // They come up from left to right, and the two ends of the sheet are round.
    let rise = |x: f32| {
        let up = 1. - (1. - (grown * 1.7 - x / wide * 0.7).clamp(0., 1.)).powi(3);
        let end = 1. - (x.min(wide - x) / 18.).clamp(0., 1.);
        up * (1. - end * end).sqrt() * s.scale
    };
    let heights = |bands: &[Band]| {
        let of = |part: fn(&Band) -> f32| {
            let count = bands.len() as f32;
            let at = smooth(bands.iter().map(part).collect());
            move |x: f32| at(x / wide * count) * rise(x)
        };
        (of(|b| b[0] + b[1]), of(|b| b[1]), of(|b| b[2]))
    };
    let shape = |height: &dyn Fn(f32) -> f32, way: f32, down: f32| {
        let mut path = PathBuilder::fill();
        let end = (wide / 3.).ceil() as usize;
        path.move_to(point(px(left), px(line)));
        for i in 0..=end {
            let x = (i as f32 * 3.).min(wide);
            path.line_to(point(px(left + x), px(line + way * height(x) + down)));
        }
        path.line_to(point(px(left + wide), px(line)));
        path.close();
        path.build().ok()
    };
    let paint = |window: &mut Window, path, color: Background| {
        if let Some(path) = path {
            window.paint_path(path, color);
        }
    };
    let fade = |from: u32, to: u32| {
        linear_gradient(
            180.,
            linear_color_stop(ink(from, 1.), 0.),
            linear_color_stop(ink(to, 1.), 1.),
        )
    };
    fill(
        window,
        area(b.origin.x, px(line - 0.75), b.size.width, px(1.5)),
        px(0.),
        t.ink.opacity(0.14),
    );
    if !s.faint.is_empty() {
        let (all, _, alone) = heights(&s.faint);
        paint(window, shape(&all, -1., 0.), t.ink.opacity(0.12).into());
        paint(window, shape(&alone, 1., 0.), t.ink.opacity(0.12).into());
    }
    if s.bands.is_empty() {
        return;
    }
    let (all, both, alone) = heights(&s.bands);
    paint(window, shape(&alone, 1., 0.), fade(YELLOW, 0xffe267));
    paint(window, shape(&all, -1., 0.), fade(0xff94c1, PINK));
    // The orange lies over the pink and leaves a soft shadow on it.
    for lift in [7., 4.5, 2.] {
        let over = |x: f32| match both(x) {
            height if height > 1. => (height + lift).min(all(x)),
            height => height,
        };
        paint(window, shape(&over, -1., 0.), ink(0x8f1f4a, 0.09).into());
    }
    paint(window, shape(&both, -1., 0.), fade(0xff8a52, ORANGE));

    // The same shade as on the two of them: dots of a deeper colour, larger towards the line.
    let most = |part: fn(&Band) -> f32| s.bands.iter().map(part).fold(0., f32::max) * s.scale;
    let cell = if tall < 130. { 5. } else { 7. };
    let step = cell * 0.87;
    for (way, high) in [(-1., most(|b| b[0] + b[1])), (1., most(|b| b[2]))] {
        for row in 0..(high * 0.72 / step) as usize {
            let off = (row as f32 + 0.5) * step;
            let size = (1. - off / (high * 0.72)).powf(1.3) * cell * 0.36;
            if size < 0.4 {
                break;
            }
            let start = if row % 2 == 1 { cell } else { cell / 2. };
            for i in 0..((wide - start) / cell).ceil().max(0.) as usize {
                let x = start + i as f32 * cell;
                let (reach, shared) = match way < 0. {
                    true => (all(x), both(x)),
                    false => (alone(x), 0.),
                };
                let color = match off + size < shared {
                    _ if off + size > reach => continue,
                    true => 0xe2501a,
                    false if way > 0. => 0xf2b705,
                    false if off - size > shared => 0xe8559a,
                    false => continue,
                };
                dot(window, left + x, line + way * off, size, ink(color, 1.));
            }
        }
    }

    if let Some(mark) = s.mark {
        let x = mark.clamp(0., 1.) * wide;
        let (up, down) = (all(x), alone(x));
        let stem = area(px(left + x - 1.), px(line - up), px(2.), px(up + down));
        fill(window, stem, px(0.), t.ink);
        let round = if tall < 130. { 5. } else { 6.5 };
        dot(window, left + x, line - up, round, t.ink);
        dot(window, left + x, line - up, round - 2.5, t.page);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hills_stand_at_each_days_own_height_and_never_pass_it() {
        let days = vec![3., 0., 5., 5., 1., 2., 9.];
        let at = smooth(days.clone());
        for (i, value) in days.iter().enumerate() {
            assert!((at(i as f32 + 0.5) - value).abs() < 1e-4);
        }
        for i in 0..=140 {
            let x = i as f32 / 20.;
            let left = ((x - 0.5).max(0.) as usize).min(6);
            let (a, b) = (days[left], days[(left + 1).min(6)]);
            assert!((a.min(b) - 1e-4..=a.max(b) + 1e-4).contains(&at(x)));
        }
        assert_eq!((smooth(vec![])(1.), smooth(vec![4.])(0.2)), (0., 4.));
    }

    #[test]
    fn each_part_of_the_clock_is_as_full_as_it_was_busy() {
        let piece = |at, kind| Piece { at, kind };
        let work = [
            piece(0..100, Kind::You),
            piece(0..100, Kind::You),
            piece(100..175, Kind::Tandem),
            piece(300..400, Kind::Alone),
            piece(350..400, Kind::You),
            piece(900..950, Kind::You),
        ];
        let parts = busy(work.iter(), &(0..400), 4);
        assert_eq!(parts[..3], [[1., 0., 0.], [0., 0.75, 0.], [0.; 3]]);
        assert_eq!(parts[3], [0., 0.6, 0.6]);
        assert!(busy([piece(5..6, Kind::You)].iter(), &(0..1000), 10)[0][0] > 0.5);
        assert_eq!(busy(work.iter(), &(5..5), 2), [[0.; 3]; 2]);
        let long = soften(&busy([piece(300..700, Kind::You)].iter(), &(0..1000), 100));
        assert!((long[50][0] - 1.).abs() < 1e-4);
        assert!((long.iter().map(|b| b[0]).sum::<f32>() - 40.).abs() < 1e-3);
    }
}
