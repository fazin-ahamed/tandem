// SPDX-License-Identifier: AGPL-3.0-only
//! The shapes: you are round and pink, your agent is square and yellow, and where the two overlap is orange.

use crate::recorder::{Clock, Kind, Piece};
use crate::theme::{ORANGE, PINK, Theme, YELLOW, white};
use gpui::{
    BorderStyle, Bounds, Canvas, ContentMask, Hsla, Pixels, Window, canvas, point, prelude::*, px,
    quad, rgb, size, transparent_black,
};
use std::ops::Range;

fn area(x: Pixels, y: Pixels, w: Pixels, h: Pixels) -> Bounds<Pixels> {
    Bounds::new(point(x, y), size(w.max(px(0.)), h.max(px(0.))))
}

fn fill(window: &mut Window, bounds: Bounds<Pixels>, radius: Pixels, color: Hsla) {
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

fn within(window: &mut Window, bounds: Bounds<Pixels>, paint: impl FnOnce(&mut Window)) {
    window.with_content_mask(Some(ContentMask { bounds }), paint);
}

fn ink(hex: u32, alpha: f32) -> Hsla {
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

/// How thick a ribbon is: each half, and how far the two overlap.
#[derive(Clone, Copy)]
pub struct Thick {
    pub half: f32,
    pub overlap: f32,
}

impl Thick {
    pub const BIG: Thick = Thick {
        half: 46.,
        overlap: 22.,
    };
    pub const SHEET: Thick = Thick {
        half: 34.,
        overlap: 16.,
    };
    pub const SLIM: Thick = Thick {
        half: 18.,
        overlap: 9.,
    };

    pub fn height(self) -> f32 {
        self.half * 2. - self.overlap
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

/// One stretch of work along a line of time. `grown` runs from 0 to 1 as it arrives.
pub fn stretch(
    window: &mut Window,
    b: Bounds<Pixels>,
    thick: Thick,
    pieces: &[Piece],
    shown: &Range<i64>,
    grown: f32,
) {
    let (Some(first), true) = (pieces.first(), shown.end > shown.start) else {
        return;
    };
    let scale = f32::from(b.size.width) / (shown.end - shown.start) as f32;
    let unseen = (2. / scale) as i64;
    let start = first.at.start.max(shown.start);
    let alpha = grown.clamp(0., 1.);
    let spread = 0.3 + 0.7 * grown;
    let x = |at: i64| {
        let at = at.clamp(shown.start, shown.end);
        let from_left = (start - shown.start) as f32 + (at - start) as f32 * spread;
        b.origin.x + px(from_left * scale)
    };
    let (half, lower) = (px(thick.half), px(thick.half - thick.overlap));
    let bar = |r: &Range<i64>, top: Pixels| {
        let left = x(r.start);
        area(left, b.origin.y + top, (x(r.end) - left).max(px(3.)), half)
    };
    let you = joined(pieces, |k| k != Kind::Alone, unseen);
    let agent = joined(pieces, |k| k != Kind::You, unseen);
    let both = joined(pieces, |k| k == Kind::Tandem, unseen);
    for r in &agent {
        fill(window, bar(r, lower), px(4.), ink(YELLOW, alpha));
    }
    for r in &you {
        let pill = bar(r, px(0.));
        let radius = (pill.size.width / 2.).min(half / 2.);
        fill(window, pill, radius, ink(PINK, alpha));
        for o in both.iter().filter(|o| o.start < r.end && o.end > r.start) {
            within(window, bar(o, lower), |w| {
                fill(w, pill, radius, ink(ORANGE, alpha));
            });
        }
    }
}

/// A day of the month as its own small logo: the bigger a half, the longer it was there.
pub fn day_mark(clock: Clock, most: i64) -> Canvas<()> {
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
                fill(window, dot, px(1.5), white(0.3));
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
                    fill(w, at(56., 14., 130., 84.), u * 8., t.hero);
                    fill(w, at(68., 26., 42., 11.), u * 3., white(1.));
                    let (pill, square) = (at(68., 56., 58., 18.), at(88., 66., 74., 16.));
                    fill(w, square, u * 2., ink(YELLOW, 1.));
                    fill(w, pill, u * 9., ink(PINK, 1.));
                    within(w, square, |w| fill(w, pill, u * 9., ink(ORANGE, 1.)));
                });
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(joined(&pieces, |k| k != Kind::You, 1), [10..40]);
        assert_eq!(joined(&pieces, |k| k == Kind::Tandem, 0), [10..20, 21..30]);
    }
}
