//! Rolling-ball blends past a box's edges: rounds that land on or are trimmed against earlier
//! rounds, rounds of turned parts' rims where a plane meets a sphere or a torus, and others whose
//! result is a profile or a meridian worked exactly in its plane.

use super::plane;
use super::*;
use crate::portable::Portable;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_6, SQRT_2};

/// The point of a turned part's meridian at `p`, turned to `phi` about the z axis.
fn turned(p: [f64; 2], phi: f64) -> Vec3 {
    [p[0] * phi.pcos(), p[0] * phi.psin(), p[1]]
}

pub(super) fn one_loop(lp: Vec<Seg>) -> Profile {
    Profile { loops: vec![lp] }
}

fn revolved(lp: Vec<Seg>) -> Primitive {
    Primitive::Revolve {
        frame: Frame::at([0.0; 3]),
        profile: one_loop(lp),
        angle: TAU,
    }
}

pub(super) fn extruded(lp: Vec<Seg>, h: f64) -> Primitive {
    Primitive::Extrude {
        frame: Frame::at([0.0; 3]),
        profile: one_loop(lp),
        height: h,
    }
}

pub(super) fn blend(act: Act, points: Vec<Vec3>, size: f64, radii: Vec<f64>) -> Feature {
    Feature {
        act,
        points,
        size,
        pull: None,
        radii,
        matrix: None,
    }
}

/// Two corners of a profile next to each other, rounded one call after the other: `first` at `r0`
/// and then `second` at `r1`, each corner named by where it stands. The loop the two rounds leave,
/// or `None` where the second ball does not fit.
fn two_rounds(
    pts: &[[f64; 2]],
    first: [f64; 2],
    r0: f64,
    second: [f64; 2],
    r1: f64,
) -> Option<Vec<Seg>> {
    let lp = plane::sharp(pts);
    let a = plane::round(&lp, plane::ending_at(&lp, first), r0)?;
    plane::round(&a, plane::ending_at(&a, second), r1)
}

/// An L prism's concave inner corner and the convex corner at the far end of the short step
/// beside it, rounded one call after the other, in either order. The step is shorter than the two
/// rounds' reach along it in a third of the cases, so the second round lands on the first and the
/// two make an S-curve; in a third the rounds exactly meet; in the rest they stay clear. Two convex
/// corners cannot do this: a first round that fits leaves room before it for any second one
/// small enough to land on it. The result is the prism on the loop the rounds leave, worked in the
/// profile: circle tangency, times the height. The concave round's three radii are taken in turn.
pub(super) fn onto_an_earlier_round_prism(r: &mut Rng) -> Drawn {
    loop {
        let (t, s, arm) = (r.range(4.0, 7.0), r.range(2.0, 3.5), r.range(5.0, 9.0));
        let (w, h) = (s + arm, r.range(3.0, 8.0));
        let pts = [
            [0.0, 0.0],
            [w, 0.0],
            [w, t],
            [arm, t],
            [arm, t + arm],
            [0.0, t + arm],
        ];
        let (inner, outer) = ([arm, t], [w, t]);
        // The convex round fits the arm t thick; the concave one is drawn against the step.
        let ro = t * r.range(0.15, 0.45);
        let ri = match r.turn(3) {
            0 => (s - ro) * r.range(0.3, 0.95),
            1 => s - ro,
            _ => (s - ro) + r.range(0.3, 1.5),
        };
        if ri <= 0.05 {
            continue;
        }
        let concave_first = r.next_u64().is_multiple_of(2);
        let z = h * r.range(0.2, 0.8);
        let at = |p: [f64; 2]| vec![[p[0], p[1], z]];
        let (a, b, ra, rb) = if concave_first {
            (inner, outer, ri, ro)
        } else {
            (outer, inner, ro, ri)
        };
        let Some(done) = two_rounds(&pts, a, ra, b, rb) else {
            continue;
        };
        let profile = one_loop(done.clone());
        let (area, len) = (profile.area(), profile.perimeter());
        let steps = vec![
            Step::Act(blend(Act::Fillet, at(a), ra, vec![])),
            Step::Act(blend(Act::Fillet, at(b), rb, vec![])),
        ];
        let exact = Exact {
            result_volume: Some(area * h),
            result_area: Some(2.0 * area + len * h),
            chain: Some(steps),
            variant: Some("fillets/onto-an-earlier-round/prism"),
            ..Default::default()
        };
        return (
            extruded(plane::sharp(&pts), h).into(),
            extruded(done, h).into(),
            exact,
        );
    }
}

/// The two corners at the ends of a short side AB of a prism, both convex, or both concave where
/// the outline is a pocket in a block, rounded one call after the other in either order. By the
/// contract a ball fits where each contact stays on its face, so it may reach past another side's
/// line, and where the second round's contact on AB reaches past AB's smooth edge with the first
/// round, which curves the same way, the second keeps its radius as if AB ran on, and is trimmed
/// against the first along a crease. Each round then takes the region between its circle and its
/// sharp corner, whichever comes first, so the order does not matter. On a rectangle whose first
/// round reaches past the far side the two regions overlap; where the sides beside AB lean apart
/// at 120° they overlap too, and a draw is kept only where the second round's arc crosses the
/// first's and nothing else, so that the trim closes. The result is the prism on the loop the
/// rounds leave, worked in the profile by circle tangency and the circles' crossing. The sides
/// upright and leaning, on a prism and in a pocket, are taken in turn.
pub(super) fn onto_an_earlier_round_short_side(r: &mut Rng) -> Drawn {
    let [leans, inside] = r.turns([2, 2]);
    loop {
        let len = r.range(1.5, 3.0);
        let lean = leans == 1;
        let r1 = len
            * if lean {
                r.range(1.3, 1.6)
            } else {
                r.range(0.55, 0.9)
            };
        let r2 = r1 * r.range(0.1, 1.0);
        let side = ShortSide {
            len,
            lean,
            r1,
            r2,
            pocket: inside == 1,
            a_first: r.next_u64().is_multiple_of(2),
        };
        if side.rounded().is_none() {
            continue;
        }
        let h = r.range(3.0, 8.0);
        let z = h * r.range(0.2, 0.8);
        if let Some(drawn) = side.drawn(h, z) {
            return drawn;
        }
    }
}

/// A draw of [`onto_an_earlier_round_short_side`]: AB `len` long on y = 0 from the origin, the
/// sides beside it upright or leaning apart at 120°, rounded `r1` at A and `r2` at B, A's first
/// where `a_first`; the outline a pocket in a block where `pocket`.
#[derive(Clone, Copy, Debug)]
struct ShortSide {
    len: f64,
    lean: bool,
    r1: f64,
    r2: f64,
    pocket: bool,
    a_first: bool,
}

impl ShortSide {
    /// The outline's corners, counter-clockwise from A.
    fn corners(&self) -> Vec<[f64; 2]> {
        let len = self.len;
        if self.lean {
            let (w, h) = (2.5 * len, 2.5 * len * 3f64.sqrt());
            vec![[0.0, 0.0], [len, 0.0], [len + w, h], [-w, h]]
        } else {
            let h = 5.0 * len;
            vec![[0.0, 0.0], [len, 0.0], [len, h], [0.0, h]]
        }
    }

    /// The sharp loop round the material: the outline, or reversed for a pocket.
    fn sharp(&self) -> Vec<Seg> {
        let mut pts = self.corners();
        if self.pocket {
            pts.reverse();
        }
        plane::sharp(&pts)
    }

    /// The corners in the order they are rounded, each with its radius.
    fn order(&self) -> [([f64; 2], f64); 2] {
        let pts = self.corners();
        let (a, b) = ((pts[0], self.r1), (pts[1], self.r2));
        if self.a_first { [a, b] } else { [b, a] }
    }

    /// The loop the two rounds leave, or `None` where one has no result.
    fn rounded(&self) -> Option<Vec<Seg>> {
        let [(p, r0), (q, r1)] = self.order();
        let lp = self.sharp();
        let first = plane::round_past(&lp, plane::ending_at(&lp, p), r0)?;
        plane::round_past(&first, plane::ending_at(&first, q), r1)
    }

    /// The case `h` high, each edge named at `z`.
    fn drawn(&self, h: f64, z: f64) -> Option<Drawn> {
        let done = self.rounded()?;
        let lp = self.sharp();
        let pts = self.corners();
        let steps = self
            .order()
            .iter()
            .map(|&(p, rad)| Step::Act(blend(Act::Fillet, vec![[p[0], p[1], z]], rad, vec![])))
            .collect();
        let measure = |lp: &[Seg]| {
            let p = one_loop(lp.to_vec());
            (p.area().abs(), p.perimeter())
        };
        let (area, length) = measure(&done);
        let (base, want, volume, surface) = if self.pocket {
            // A block 4 clear of the outline all round.
            let (lo, hi) = pts.iter().fold(
                ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]),
                |(lo, hi), p| {
                    (
                        [lo[0].min(p[0]), lo[1].min(p[1])],
                        [hi[0].max(p[0]), hi[1].max(p[1])],
                    )
                },
            );
            let outer = plane::sharp(&[
                [lo[0] - 4.0, lo[1] - 4.0],
                [hi[0] + 4.0, lo[1] - 4.0],
                [hi[0] + 4.0, hi[1] + 4.0],
                [lo[0] - 4.0, hi[1] + 4.0],
            ]);
            let (oa, ol) = measure(&outer);
            let block = |hole: Vec<Seg>| Primitive::Extrude {
                frame: Frame::at([0.0; 3]),
                profile: Profile {
                    loops: vec![outer.clone(), hole],
                },
                height: h,
            };
            (
                block(lp),
                block(done),
                (oa - area) * h,
                2.0 * (oa - area) + (ol + length) * h,
            )
        } else {
            (
                extruded(lp, h),
                extruded(done, h),
                area * h,
                2.0 * area + length * h,
            )
        };
        let exact = Exact {
            result_volume: Some(volume),
            result_area: Some(surface),
            chain: Some(steps),
            variant: Some("fillets/onto-an-earlier-round/prism"),
            ..Default::default()
        };
        Some((base.into(), want.into(), exact))
    }
}

/// Two corners of a loop next to each other, each named by where it stands.
type Pair = ([f64; 2], [f64; 2]);

/// A turned part's meridian, counter-clockwise from the axis, and the corners off the axis two
/// rounds may take, each with the next corner along: a shoulder between two cylinders, a cone
/// running into a cylinder, a ball's cap on a cylinder, and a blind bore's mouth and floor. Taken
/// in turn.
fn meridian(r: &mut Rng) -> (Vec<Seg>, Vec<Pair>) {
    match r.turn(4) {
        0 => {
            let (big, small) = (r.range(6.0, 10.0), r.range(2.5, 4.5));
            let (h1, h2) = (r.range(3.0, 6.0), r.range(9.0, 13.0));
            let pts = [
                [0.0, 0.0],
                [big, 0.0],
                [big, h1],
                [small, h1],
                [small, h2],
                [0.0, h2],
            ];
            (
                plane::sharp(&pts),
                vec![([big, h1], [small, h1]), ([small, h1], [big, h1])],
            )
        }
        1 => {
            let (big, small) = (r.range(6.0, 10.0), r.range(2.5, 4.5));
            let (h1, rise, h2) = (r.range(3.0, 6.0), r.range(1.5, 4.0), r.range(13.0, 16.0));
            let pts = [
                [0.0, 0.0],
                [big, 0.0],
                [big, h1],
                [small, h1 + rise],
                [small, h2],
                [0.0, h2],
            ];
            (
                plane::sharp(&pts),
                vec![
                    ([big, h1], [small, h1 + rise]),
                    ([small, h1 + rise], [big, h1]),
                ],
            )
        }
        2 => {
            // A cylinder of radius `rad` capped by a ball of radius `cap` > `rad` about the axis.
            let (rad, h) = (r.range(4.0, 7.0), r.range(4.0, 8.0));
            let cap = rad * r.range(1.3, 2.0);
            let zc = h - (cap * cap - rad * rad).sqrt();
            let start = (h - zc).patan2(rad);
            let lp = vec![
                Seg::Line {
                    a: [0.0, 0.0],
                    b: [rad, 0.0],
                },
                Seg::Line {
                    a: [rad, 0.0],
                    b: [rad, h],
                },
                Seg::Arc {
                    center: [0.0, zc],
                    radius: cap,
                    start,
                    sweep: FRAC_PI_2 - start,
                },
                Seg::Line {
                    a: [0.0, zc + cap],
                    b: [0.0, 0.0],
                },
            ];
            (lp, vec![([rad, 0.0], [rad, h]), ([rad, h], [rad, 0.0])])
        }
        _ => {
            let (rad, bore) = (r.range(7.0, 10.0), r.range(2.5, 4.5));
            let (h, floor) = (r.range(8.0, 12.0), r.range(3.0, 5.0));
            let pts = [
                [0.0, 0.0],
                [rad, 0.0],
                [rad, h],
                [bore, h],
                [bore, floor],
                [0.0, floor],
            ];
            (
                plane::sharp(&pts),
                vec![([rad, h], [bore, h]), ([bore, h], [rad, h])],
            )
        }
    }
}

/// [`onto_an_earlier_round_prism`] in a turned part's meridian: two corners next to each other
/// rounded one call after the other, worked in the meridian and turned, so the volume is Pappus's.
/// At a shoulder or a cone's foot the corners turn opposite ways, and the second round lands on the
/// first or stays clear of it. At a ball's cap on a cylinder and at a blind bore's mouth both are
/// convex: where the second round's contact reaches the first round it keeps its radius, as if
/// the face ran on, and is trimmed against the first along a crease, a draw kept only where that
/// trim closes.
pub(super) fn onto_an_earlier_round_turned(r: &mut Rng) -> Drawn {
    loop {
        let (lp, pairs) = meridian(r);
        let (a, b) = pairs[(r.next_u64() % pairs.len() as u64) as usize];
        // The side between them, and the rounds drawn to reach past it about half the time.
        let side = ((b[0] - a[0]).phypot(b[1] - a[1])).min(6.0);
        let ra = side * r.range(0.2, 0.7);
        let rb = side * r.range(0.2, 0.9);
        let Some(first) = plane::round(&lp, plane::ending_at(&lp, a), ra) else {
            continue;
        };
        // Where the two corners turn the same way and the second round's contact reaches the
        // first, it keeps its radius and is trimmed against the first; otherwise it rolls on.
        let (ia, ib) = (plane::ending_at(&lp, a), plane::ending_at(&first, b));
        let second = if plane::turns_left(&lp, ia) == plane::turns_left(&first, ib) {
            plane::round_past(&first, ib, rb)
        } else {
            plane::round(&first, ib, rb)
        };
        let Some(second) = second else {
            continue;
        };
        let phi = r.range(0.0, TAU);
        let steps = vec![
            Step::Act(blend(Act::Fillet, vec![turned(a, phi)], ra, vec![])),
            Step::Act(blend(Act::Fillet, vec![turned(b, phi + 1.0)], rb, vec![])),
        ];
        let want = revolved(second);
        let exact = Exact {
            result_volume: Some(want.volume()),
            result_area: Some(want.area()),
            chain: Some(steps),
            variant: Some("fillets/onto-an-earlier-round/turned"),
            ..Default::default()
        };
        return (revolved(lp).into(), want.into(), exact);
    }
}

/// A plane meeting a sphere or a torus round a circle, that rim rounded, chamfered or cut by two
/// distances: a hemisphere's equator, whose round's centre lies inside the ball `r` above the flat
/// and `R − r` from the ball's centre; and a ring whose section is a quarter of a torus's tube,
/// its outer rim rounded about a circle `√((ρ − r)² − r²)` out from the tube's centre. The
/// result is the meridian with that corner rounded or cut, turned; a chamfer's cut is the cone
/// through its two contact circles, each the straight distance from the edge. Pappus gives its
/// area from the meridian. The sphere and the torus are taken in turn, and a chamfer's one distance
/// and two.
pub(super) fn turned_rim(r: &mut Rng, fillet: bool) -> FeatureDraw {
    let [ball, cut] = r.turns([2, 2]);
    loop {
        let (lp, corner, rho) = if ball == 0 {
            let big = r.range(6.0, 12.0);
            let lp = vec![
                Seg::Line {
                    a: [0.0, 0.0],
                    b: [big, 0.0],
                },
                Seg::Arc {
                    center: [0.0, 0.0],
                    radius: big,
                    start: 0.0,
                    sweep: FRAC_PI_2,
                },
                Seg::Line {
                    a: [0.0, big],
                    b: [0.0, 0.0],
                },
            ];
            (lp, [big, 0.0], big)
        } else {
            let (major, tube) = (r.range(15.0, 25.0), r.range(3.0, 6.0));
            let lp = vec![
                Seg::Line {
                    a: [major, 0.0],
                    b: [major + tube, 0.0],
                },
                Seg::Arc {
                    center: [major, 0.0],
                    radius: tube,
                    start: 0.0,
                    sweep: FRAC_PI_2,
                },
                Seg::Line {
                    a: [major, tube],
                    b: [major, 0.0],
                },
            ];
            (lp, [major + tube, 0.0], tube)
        };
        let at = plane::ending_at(&lp, corner);
        let size = rho * r.range(0.08, 0.3);
        let phi = r.range(0.0, TAU);
        let edge = turned(corner, phi);
        let (act, done, radii, points) = match (fillet, cut) {
            (true, _) => (Act::Fillet, plane::round(&lp, at, size), vec![], vec![edge]),
            (false, 0) => (
                Act::Chamfer,
                plane::chamfer(&lp, at, size, size),
                vec![],
                vec![edge],
            ),
            _ => {
                // The first distance along the flat, which the face point names.
                let d2 = size * r.range(0.4, 0.9);
                let face = turned([corner[0] - size * 1.5, 0.0], phi);
                (
                    Act::ChamferTwo,
                    plane::chamfer(&lp, at, size, d2),
                    vec![d2],
                    vec![edge, face],
                )
            }
        };
        let Some(done) = done else {
            continue;
        };
        let want = revolved(done);
        let exact = Exact {
            result_area: Some(want.area()),
            variant: Some(if fillet {
                "fillets/turned-rim-on-a-sphere-spheroid-or-torus"
            } else {
                "chamfers/turned-rim-on-a-sphere-spheroid-or-torus"
            }),
            ..Default::default()
        };
        let feature = blend(act, points, size, radii);
        return (revolved(lp), feature, want.into(), exact);
    }
}

/// The spheroid `x²/a² + z²/c² ≤ 1` turned about z, as its meridian's ellipse
/// `(a cos θ, c sin θ)`.
#[derive(Clone, Copy, Debug)]
struct Spheroid {
    a: f64,
    c: f64,
}

impl Spheroid {
    fn point(&self, th: f64) -> [f64; 2] {
        let (s, co) = th.psin_cos();
        [self.a * co, self.c * s]
    }

    /// The outward unit normal at `th`.
    fn normal(&self, th: f64) -> [f64; 2] {
        let (s, co) = th.psin_cos();
        let n = [self.c * co, self.a * s];
        let q = n[0].phypot(n[1]);
        [n[0] / q, n[1] / q]
    }

    /// The meridian's arc from `t0` to `t1` (`t0 < t1`, less than a half turn apart) as one conic:
    /// the image of a circle's arc under the map that stretches the circle to the ellipse, so its
    /// apex is where the end tangents meet, `(a cos m, c sin m)/cos δ` with `m` the middle and
    /// `δ` half the sweep, and its weight `cos δ` (L. Piegl and W. Tiller, *The NURBS Book*,
    /// 2nd ed., Springer, 1997, §7.3).
    fn arc(&self, t0: f64, t1: f64) -> Seg {
        let (m, d) = ((t0 + t1) / 2.0, (t1 - t0) / 2.0);
        let w = d.pcos();
        let mid = self.point(m);
        Seg::Conic {
            a: self.point(t0),
            apex: [mid[0] / w, mid[1] / w],
            b: self.point(t1),
            w,
        }
    }
}

/// A spheroid cap's rim rounded, chamfered or cut by two distances: the spheroid `(a, c)` above
/// the plane `z = c/2`, with `(a, c)` one of (3, 2), (2, 3) and (2, 2), the size from 0.15 to
/// 0.35 so the ball keeps clear of the axis on the flattest cap, 1 high. The rim is the circle
/// `x = a√3/2` where the plane meets the spheroid, at the latitude π/6. A round's ball lies `r`
/// above the plane and `r` in from the spheroid, so its centre is `p(θ) − r·n(θ)` at the latitude
/// θ where `c·sin θ − r·n_z(θ) = c/2 + r`, found by Brent's method. A chamfer's contacts lie the
/// straight distance from the rim along the flat and on the spheroid, the latter by Brent's method,
/// and its cut is the cone through the two contact circles. The result is the meridian so cut,
/// turned: Pappus gives its volume and area from the meridian. The three spheroids are taken in
/// turn, and a chamfer's one distance and two.
pub(super) fn spheroid_cap_rim(r: &mut Rng, fillet: bool) -> FeatureDraw {
    let [shape, cut] = r.turns([3, 2]);
    let (a, c) = [(3.0, 2.0), (2.0, 3.0), (2.0, 2.0)][shape];
    let sp = Spheroid { a, c };
    let h = c / 2.0;
    let t0 = FRAC_PI_6;
    let corner = sp.point(t0);
    let phi = r.range(0.0, TAU);
    let edge = turned(corner, phi);
    let axis = Seg::Line {
        a: [0.0, c],
        b: [0.0, h],
    };
    let size = match r.next_u64() % 4 {
        0 => 0.3,
        _ => r.range(0.15, 0.35),
    };
    let (lp, feature) = if fillet {
        let th = crate::swept::brent(
            |t| sp.point(t)[1] - size * sp.normal(t)[1] - (h + size),
            t0,
            FRAC_PI_2,
            1e-15,
        )
        .expect("the ball touches the spheroid above the rim");
        let (p, n) = (sp.point(th), sp.normal(th));
        let centre = [p[0] - size * n[0], p[1] - size * n[1]];
        assert!(centre[0] > 2.0 * size, "the ball keeps clear of the axis");
        let lp = vec![
            Seg::Line {
                a: [0.0, h],
                b: [centre[0], h],
            },
            Seg::Arc {
                center: centre,
                radius: size,
                start: -FRAC_PI_2,
                sweep: n[1].patan2(n[0]) + FRAC_PI_2,
            },
            sp.arc(th, FRAC_PI_2),
            axis,
        ];
        (lp, blend(Act::Fillet, vec![edge], size, vec![]))
    } else {
        // The first distance along the flat, the second on the spheroid.
        let (d1, d2) = if cut == 0 {
            (size, size)
        } else {
            (size, size * r.range(0.4, 0.9))
        };
        let th = crate::swept::brent(
            |t| {
                let p = sp.point(t);
                (p[0] - corner[0]).phypot(p[1] - corner[1]) - d2
            },
            t0,
            FRAC_PI_2,
            1e-15,
        )
        .expect("the chamfer's contact lies on the cap");
        let lp = vec![
            Seg::Line {
                a: [0.0, h],
                b: [corner[0] - d1, h],
            },
            Seg::Line {
                a: [corner[0] - d1, h],
                b: sp.point(th),
            },
            sp.arc(th, FRAC_PI_2),
            axis,
        ];
        let feature = if cut == 0 {
            blend(Act::Chamfer, vec![edge], d1, vec![])
        } else {
            let face = turned([corner[0] - 1.5 * d1, h], phi);
            blend(Act::ChamferTwo, vec![edge, face], d1, vec![d2])
        };
        (lp, feature)
    };
    let base = vec![
        Seg::Line {
            a: [0.0, h],
            b: corner,
        },
        sp.arc(t0, FRAC_PI_2),
        Seg::Line {
            a: [0.0, c],
            b: [0.0, h],
        },
    ];
    let want = revolved(lp);
    let exact = Exact {
        result_volume: Some(want.volume()),
        result_area: Some(want.area()),
        variant: Some(if fillet {
            "fillets/turned-rim-on-a-sphere-spheroid-or-torus"
        } else {
            "chamfers/turned-rim-on-a-sphere-spheroid-or-torus"
        }),
        ..Default::default()
    };
    (revolved(base), feature, want.into(), exact)
}

/// The section a convex round of radius `r` takes off a square edge, `r²(1 − π/4)`, and its
/// centroid's distance in from each face, `r(10 − 3π)/(12 − 3π)`.
fn spandrel(r: f64) -> (f64, f64) {
    (
        r * r * (1.0 - FRAC_PI_4),
        r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI),
    )
}

/// A box with one corner at the origin.
fn block(hi: Vec3) -> Primitive {
    axis_box([0.0; 3], hi)
}

/// The cylinder of `radius` along x from `x0` to `x1` about the line `(y, z)`.
fn rod_x(y: f64, z: f64, x0: f64, x1: f64, radius: f64) -> Primitive {
    rod([x0, y, z], [x1, y, z], radius)
}

/// A cube of side `a` less a cube of side `b` at its far corner, the notch's three concave edges
/// rounded by `r` in one call: every edge named, all concave, so the result is what the balls
/// outside the solid leave. That is the cube less the notch opened by `r`: the notch shrunk by `r`
/// from its three inner faces and swelled by `r` again, so its inner corner is an eighth of a
/// ball and its edges quarter cylinders. `V = a³ − b³ + (1 − π/4)r²·3(b − r) + (1 − π/6)r³`.
pub(super) fn inside_corner_of_a_notch(r: &mut Rng) -> Drawn {
    let a = r.range(16.0, 24.0);
    let b = a * r.range(0.4, 0.6);
    let rad = b * r.range(0.1, 0.35);
    let (c, far) = (a - b, a + 1.0);
    let k = c + rad;
    let mut notch: Shape = axis_box([c, k, k], [far; 3]).into();
    notch = Shape::bool(Op::Union, notch, axis_box([k, c, k], [far; 3]));
    notch = Shape::bool(Op::Union, notch, axis_box([k, k, c], [far; 3]));
    for axis in 0..3 {
        let from = [k; 3];
        let mut to = [k; 3];
        to[axis] = far;
        notch = Shape::bool(Op::Union, notch, rod(from, to, rad));
    }
    notch = Shape::bool(Op::Union, notch, sphere([k; 3], rad));
    let cube = block([a; 3]);
    let base = Shape::bool(Op::Difference, cube.clone(), axis_box([c; 3], [far; 3]));
    let points = (0..3)
        .map(|axis| {
            let mut p = [c; 3];
            p[axis] = a - b * r.range(0.2, 0.8);
            p
        })
        .collect();
    let (q, rest) = (1.0 - FRAC_PI_4, b - rad);
    let volume =
        a.ppowi(3) - b.ppowi(3) + 3.0 * q * rad * rad * rest + (1.0 - PI / 6.0) * rad.ppowi(3);
    let inner = 3.0 * rest * rest + 3.0 * FRAC_PI_2 * rad * rest + FRAC_PI_2 * rad * rad;
    // Each outer face the notch opens loses its square less the rounded corner.
    let area = 6.0 * a * a - 3.0 * (b * b - q * rad * rad) + inner;
    let exact = Exact {
        result_volume: Some(volume),
        result_area: Some(area),
        chain: Some(vec![Step::Act(blend(Act::Fillet, points, rad, vec![]))]),
        variant: Some("fillets/inside-corner-of-a-notch"),
        ..Default::default()
    };
    (base, Shape::bool(Op::Difference, cube, notch), exact)
}

/// A 40 × 30 × 20 box's top edge along x at y = 0, filleted by `r` or chamfered by `d`: the box
/// less the quarter-square-less-quarter-disc, or the triangle, along the edge, with the volume
/// and area that leaves.
pub(super) fn top_edge_taken(act: Act, size: f64) -> (Shape, f64, f64) {
    let (l, w, h) = (40.0, 30.0, 20.0);
    let full = 2.0 * (l * w + l * h + w * h);
    if act == Act::Chamfer {
        let cut = halfspace(
            [0.0, 0.0, h - size],
            [0.0, -FRAC_1_SQRT_2, FRAC_1_SQRT_2],
            [1.0, 0.0, 0.0],
        );
        let shape = Shape::bool(Op::Difference, block([l, w, h]), cut);
        let area = full - 2.0 * size * l + SQRT_2 * size * l - size * size;
        (shape, l * w * h - l * size * size / 2.0, area)
    } else {
        let (q, _) = spandrel(size);
        let mut shape: Shape = axis_box([0.0, size, 0.0], [l, w, h]).into();
        shape = Shape::bool(Op::Union, shape, axis_box([0.0; 3], [l, w, h - size]));
        shape = Shape::bool(Op::Union, shape, rod_x(size, h - size, 0.0, l, size));
        let area = full - 2.0 * size * l + FRAC_PI_2 * size * l - 2.0 * q;
        (shape, l * w * h - l * q, area)
    }
}

/// A box with a hole of ⌀1.6 along x, or a cube void of 1, taken in turn, wholly in what a chamfer
/// of 4 or a fillet of 8 on its top edge at y = 0 takes away: the hole or void goes with the wedge,
/// and the result is the box blended as if it had none.
pub(super) fn removes_a_hole_in_its_wedge(r: &mut Rng, fillet: bool) -> Drawn {
    let (act, size) = if fillet {
        (Act::Fillet, 8.0)
    } else {
        (Act::Chamfer, 4.0)
    };
    let (shift, y) = (r.range(-0.1, 0.1), r.range(-0.1, 0.1));
    let gone: Primitive = if r.turn(2) == 0 {
        rod_x(1.2 + y, 18.8 + y, -1.0, 41.0, 0.8)
    } else {
        let lo = [20.0 + 10.0 * shift, 0.7 + y, 18.3 + y];
        axis_box(lo, [lo[0] + 1.0, lo[1] + 1.0, lo[2] + 1.0])
    };
    let base = Shape::bool(Op::Difference, block([40.0, 30.0, 20.0]), gone);
    let (want, volume, area) = top_edge_taken(act, size);
    let point = [r.range(5.0, 35.0), 0.0, 20.0];
    let exact = Exact {
        result_volume: Some(volume),
        result_area: Some(area),
        chain: Some(vec![Step::Act(blend(act, vec![point], size, vec![]))]),
        variant: Some(if fillet {
            "fillets/removes-a-hole-in-its-wedge"
        } else {
            "chamfers/removes-a-hole-in-its-wedge"
        }),
        ..Default::default()
    };
    (base, want, exact)
}

/// One edge of a 40 × 30 × 20 box named by two points in one fillet call: it is blended once.
pub(super) fn edge_named_twice(r: &mut Rng) -> FeatureDraw {
    let rad = r.range(2.0, 8.0);
    let points = vec![
        [r.range(2.0, 18.0), 0.0, 20.0],
        [r.range(22.0, 38.0), 0.0, 20.0],
    ];
    let (want, volume, area) = top_edge_taken(Act::Fillet, rad);
    let exact = Exact {
        result_volume: Some(volume),
        result_area: Some(area),
        variant: Some("fillets/edge-named-twice"),
        ..Default::default()
    };
    (
        block([40.0, 30.0, 20.0]),
        blend(Act::Fillet, points, rad, vec![]),
        want,
        exact,
    )
}

/// A cylinder's top rim blended at or a hair under its radius, past what the rim families draw.
/// Chamfered at the radius it leaves a cone on the cylinder; filleted at the radius, a hemisphere.
/// Filleted a part in 10⁴ or 10⁷ under it, the ball's centre runs round a circle `ε = R − r` about
/// the axis, and the top is the cylinder to `H − r` and the balls about the disc of radius `ε`:
/// turned, the meridian's rectangle `ε` wide and the half disc beside it, a spindle torus's outer
/// part. `V = πR²H − 2π(R − x̄)·r²(1 − π/4)`, `x̄` the section's centroid in from the wall.
/// Filleted a part in 10⁷ under, within `10·ε` of the radius, a build may meet the dome instead.
/// A fillet's three radii are taken in turn.
pub(super) fn rim_takes_the_whole_end(r: &mut Rng, fillet: bool) -> FeatureDraw {
    let big = r.range(4.0, 12.0);
    let h = big * r.range(2.0, 2.5);
    let phi = r.range(0.0, TAU);
    let edge = [big * phi.pcos(), big * phi.psin(), h];
    let base = Primitive::Cylinder {
        frame: Frame::at([0.0; 3]),
        radius: big,
        height: h,
    };
    let stem = |top: f64| Primitive::Cylinder {
        frame: Frame::at([0.0; 3]),
        radius: big,
        height: top,
    };
    let disc = PI * big * big;
    // Filleted at the radius: the end rounded into a dome.
    let dome = || {
        let v = disc * (h - big) + TAU / 3.0 * big.ppowi(3);
        let a = disc + TAU * big * (h - big) + TAU * big * big;
        let ball = sphere([0.0, 0.0, h - big], big);
        (Shape::bool(Op::Union, stem(h - big), ball), v, a)
    };
    let kind = if fillet { 1 + r.turn(3) } else { 0 };
    let mut limit_shape = None;
    let (act, size, want, volume, area) = match kind {
        0 => {
            let tip = cone(Frame::at([0.0, 0.0, h - big]), big, 0.0, big);
            let v = disc * (h - big) + disc * big / 3.0;
            let a = disc + TAU * big * (h - big) + PI * big * big * SQRT_2;
            (
                Act::Chamfer,
                big,
                Shape::bool(Op::Union, stem(h - big), tip),
                v,
                a,
            )
        }
        1 => {
            let (want, v, a) = dome();
            (Act::Fillet, big, want, v, a)
        }
        k => {
            let rad = big * (1.0 - if k == 2 { 1e-4 } else { 1e-7 });
            let eps = big - rad;
            // Within the band, the dome is the other answer.
            if super::inside_the_band(eps) {
                let (b, v, a) = dome();
                limit_shape = Some(LimitShape {
                    b,
                    result_volume: Some(v),
                    result_area: Some(a),
                });
            }
            let zc = h - rad;
            let top = revolved(vec![
                Seg::Line {
                    a: [0.0, zc - rad],
                    b: [eps, zc - rad],
                },
                Seg::Arc {
                    center: [eps, zc],
                    radius: rad,
                    start: -FRAC_PI_2,
                    sweep: PI,
                },
                Seg::Line {
                    a: [eps, h],
                    b: [0.0, h],
                },
                Seg::Line {
                    a: [0.0, h],
                    b: [0.0, zc - rad],
                },
            ]);
            let (q, bar) = spandrel(rad);
            let v = disc * h - TAU * (big - bar) * q;
            let a = disc
                + TAU * big * (h - rad)
                + PI * eps * eps
                + PI * PI * rad * eps
                + TAU * rad * rad;
            (
                Act::Fillet,
                rad,
                Shape::bool(Op::Union, stem(zc), top),
                v,
                a,
            )
        }
    };
    let exact = Exact {
        result_volume: Some(volume),
        result_area: Some(area),
        variant: Some(if fillet {
            "fillets/rim-blend-takes-the-whole-end"
        } else {
            "chamfers/rim-blend-takes-the-whole-end"
        }),
        // At the radius, or 10⁻⁷ of it under where that is within `10·ε`, the blend takes the
        // whole end: either answer.
        at_limit: (kind < 2 || (kind == 3 && super::inside_the_band(big * 1e-7)))
            .then_some(AtLimit::Formed),
        limit_shape,
        ..Default::default()
    };
    (base, blend(act, vec![edge], size, vec![]), want, exact)
}

/// A cylinder's top rim filleted 2·10⁻⁵ past its radius, well clear of the contract's band of
/// either answer at a limit: no ball fits.
pub(super) fn rim_past_the_radius(r: &mut Rng) -> FeatureDraw {
    let big = r.range(4.0, 12.0);
    let h = big * r.range(2.0, 2.5);
    let phi = r.range(0.0, TAU);
    let base = Primitive::Cylinder {
        frame: Frame::at([0.0; 3]),
        radius: big,
        height: h,
    };
    let f = blend(
        Act::Fillet,
        vec![[big * phi.pcos(), big * phi.psin(), h]],
        big + 2e-5,
        vec![],
    );
    let exact = Exact {
        variant: Some("fillets/rim-blend-takes-the-whole-end"),
        ..Default::default()
    };
    (base.clone(), f, base.into(), exact)
}

/// An L prism, legs 40 × 10 and 10 × 30, 20 high, the top edge of its inner face y = 10 chamfered
/// or filleted. That edge ends on the other inner face, x = 10, which grows by the blend's end
/// section: `V = 12000 − 30·S`, the section `S` along the 30 of the edge.
pub(super) fn edge_ending_at_an_inner_corner(r: &mut Rng, chamfer: bool) -> FeatureDraw {
    let pts = [
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0, 10.0],
        [10.0, 10.0],
        [10.0, 30.0],
        [0.0, 30.0],
    ];
    let base = extruded(plane::sharp(&pts), 20.0);
    let size = r.range(0.5, 4.0);
    let along_x = Frame {
        origin: [10.0, 0.0, 0.0],
        x: [0.0, 1.0, 0.0],
        y: [0.0, 0.0, 1.0],
        z: [1.0, 0.0, 0.0],
    };
    let (act, taken, section, face) = if chamfer {
        let tri = Primitive::Extrude {
            frame: along_x,
            profile: polygon(&[[10.0 - size, 20.0], [10.0, 20.0 - size], [10.0, 20.0]]),
            height: 30.0,
        };
        (
            Act::Chamfer,
            Shape::from(tri),
            size * size / 2.0,
            SQRT_2 * size,
        )
    } else {
        let corner = axis_box([10.0, 10.0 - size, 20.0 - size], [40.0, 10.0, 20.0]);
        let round = rod_x(10.0 - size, 20.0 - size, 10.0, 40.0, size);
        let (q, _) = spandrel(size);
        (
            Act::Fillet,
            Shape::bool(Op::Difference, corner, round),
            q,
            FRAC_PI_2 * size,
        )
    };
    let exact = Exact {
        result_volume: Some(12000.0 - 30.0 * section),
        result_area: Some(4000.0 - 60.0 * size + 30.0 * face),
        variant: Some(if chamfer {
            "chamfers/edge-ending-at-an-inner-corner"
        } else {
            "fillets/edge-ending-at-an-inner-corner"
        }),
        ..Default::default()
    };
    let point = [r.range(15.0, 35.0), 10.0, 20.0];
    (
        base.clone(),
        blend(act, vec![point], size, vec![]),
        Shape::bool(Op::Difference, base, taken),
        exact,
    )
}

/// The section a concave round of radius `r` fills at the foot of a wall whose floor runs only
/// `g` out before it ends at a convex rim: with `g < r` the ball, outside the solid, rides the rim,
/// its centre `r` from the wall and `r` from the rim, `h = √(r² − (r − g)²)` up. The section is
/// the rectangle `g × h` less the disc's part in it: `g·h − (πr²/4 − ½((r − g)h + r²·asin((r −
/// g)/r)))`; with `g ≥ r` it is the plain round's. Also the reach `g` and height `h` it fills.
fn ridden(r: f64, g: f64) -> (f64, f64, f64) {
    let g = g.min(r);
    let h = (r * r - (r - g) * (r - g)).sqrt();
    let disc = PI * r * r / 4.0 - 0.5 * ((r - g) * h + r * r * ((r - g) / r).pasin());
    (g * h - disc, g, h)
}

/// A wall standing `g` back from a low ledge's front edge, its foot in front rounded by `r`: with
/// `g` under `r` the ball rides the ledge's front rim all along, a hair under `r`, at `r` or past
/// it. On a ledge 10 × 4 × 30 with a wall 4 × 6 × 20, `V = 1680 + 20·S` with the section `S` of
/// [`ridden`]; on a disc with a boss standing on it, turned, by Pappus. The kinds are taken in
/// turn.
pub(super) fn rides_a_rim_along_its_edge(r: &mut Rng) -> Drawn {
    let rad = r.range(1.5, 3.0);
    let kind = r.turn(4) as u64;
    let g = rad
        * match kind {
            0 => r.range(0.3, 0.7),
            1 => 1.0 - 1e-6,
            2 => 1.0,
            _ => r.range(1.1, 1.5),
        };
    // The ledge at the radius is at the limit where the ball stops riding the rim: either
    // answer. A millionth of it under moves the ledge more than `10·ε`, and must be built.
    let at_limit = (kind == 2 || super::inside_the_band(rad - g)).then_some(AtLimit::Formed);
    let (section, reach, h) = ridden(rad, g);
    let ledge = block([10.0, 30.0, 4.0]);
    let wall = axis_box([g, 5.0, 4.0], [g + 4.0, 25.0, 10.0]);
    let base = Shape::bool(Op::Union, ledge, wall);
    let (x0, centre) = (g - reach, [g - rad, 4.0 + h]);
    let fill = Shape::bool(
        Op::Difference,
        axis_box([x0, 5.0, 4.0], [g, 25.0, 4.0 + h]),
        rod(
            [centre[0], 4.0, centre[1]],
            [centre[0], 26.0, centre[1]],
            rad,
        ),
    );
    let turn = ((rad - reach) / rad).pacos();
    let area = 1208.0 - 20.0 * reach - 20.0 * h + 20.0 * rad * turn + 2.0 * section;
    let point = [g, r.range(8.0, 22.0), 4.0];
    let exact = Exact {
        result_volume: Some(1680.0 + 20.0 * section),
        result_area: Some(area),
        chain: Some(vec![Step::Act(blend(
            Act::Fillet,
            vec![point],
            rad,
            vec![],
        ))]),
        variant: Some("fillets/rides-a-rim-along-its-edge"),
        at_limit,
        ..Default::default()
    };
    (base.clone(), Shape::bool(Op::Union, base, fill), exact)
}

/// The meridian of a disc of radius `disc`, 4 thick, with a boss `g` inside its rim standing 6
/// higher, the boss's foot rounded by `rad`.
fn ridden_meridian(disc: f64, g: f64, rad: f64) -> Vec<Seg> {
    let boss = disc - g;
    let (_, reach, h) = ridden(rad, g);
    let centre = [boss + rad, 4.0 + h];
    let foot = [boss + reach, 4.0];
    let start = (foot[1] - centre[1]).patan2(foot[0] - centre[0]);
    let mut lp = vec![
        Seg::Line {
            a: [0.0, 0.0],
            b: [disc, 0.0],
        },
        Seg::Line {
            a: [disc, 0.0],
            b: [disc, 4.0],
        },
    ];
    if foot[0] < disc {
        lp.push(Seg::Line {
            a: [disc, 4.0],
            b: foot,
        });
    }
    lp.extend([
        Seg::Arc {
            center: centre,
            radius: rad,
            start,
            sweep: -(start + PI),
        },
        Seg::Line {
            a: [boss, 4.0 + h],
            b: [boss, 10.0],
        },
        Seg::Line {
            a: [boss, 10.0],
            b: [0.0, 10.0],
        },
        Seg::Line {
            a: [0.0, 10.0],
            b: [0.0, 0.0],
        },
    ]);
    lp
}

/// [`rides_a_rim_along_its_edge`] turned: a disc of radius `R` 4 thick with a boss `g` inside its
/// rim, 6 higher, the boss's foot rounded by `r`. Pappus gives the result's area from the
/// meridian. The kinds are taken in turn.
pub(super) fn rides_a_rim_turned(r: &mut Rng) -> FeatureDraw {
    let rad = r.range(1.5, 3.0);
    let kind = r.turn(4) as u64;
    let g = rad
        * match kind {
            0 => r.range(0.3, 0.7),
            1 => 1.0 - 1e-6,
            2 => 1.0,
            _ => r.range(1.1, 1.5),
        };
    // The ledge at the radius is at the limit where the ball stops riding the rim: either
    // answer. A millionth of it under moves the ledge more than `10·ε`, and must be built.
    let at_limit = (kind == 2 || super::inside_the_band(rad - g)).then_some(AtLimit::Formed);
    let disc = r.range(9.0, 12.0);
    let boss = disc - g;
    let lp = ridden_meridian(disc, g, rad);
    let pts = [
        [0.0, 0.0],
        [disc, 0.0],
        [disc, 4.0],
        [boss, 4.0],
        [boss, 10.0],
        [0.0, 10.0],
    ];
    let phi = r.range(0.0, TAU);
    let want = revolved(lp);
    let exact = Exact {
        result_area: Some(want.area()),
        variant: Some("fillets/rides-a-rim-along-its-edge"),
        at_limit,
        ..Default::default()
    };
    (
        revolved(plane::sharp(&pts)),
        blend(Act::Fillet, vec![turned([boss, 4.0], phi)], rad, vec![]),
        want.into(),
        exact,
    )
}

/// A block `g` tall standing on a slab, its top's front edge rounded by `r`: the ball, inside the
/// solid, touches the block's top, and with `g` under `r` the block's front face ends within its
/// reach, so it rides the concave edge where that face meets the slab, its centre `r` under the top
/// and `h = √(r² − (r − g)²)` back from the front. The corner it takes is [`ridden`]'s section
/// turned inside out: the rectangle `h` along the top and `g` down the front less the disc's part
/// in it, the top in the wall's place and the front in the floor's; with `g ≥ r` the plain
/// round's. On a slab 12 × 30 × 6 with a block 8 × 20 × `g` flush with its back,
/// `V = 2160 + 160g − 20·S`; on a disc with a boss, turned, by Pappus. The kinds are taken in turn.
pub(super) fn rides_a_rim_inside(r: &mut Rng) -> Drawn {
    let rad = r.range(1.5, 3.0);
    let kind = r.turn(4) as u64;
    let g = rad
        * match kind {
            0 => r.range(0.3, 0.7),
            1 => 1.0 - 1e-6,
            2 => 1.0,
            _ => r.range(1.1, 1.5),
        };
    // The front face as tall as the radius is at the limit where the ball stops riding the edge:
    // either answer. A millionth of it under moves the face more than `10·ε`, and must be built.
    let at_limit = (kind == 2 || super::inside_the_band(rad - g)).then_some(AtLimit::Formed);
    let (section, reach, h) = ridden(rad, g);
    let top = 6.0 + g;
    let slab = block([12.0, 30.0, 6.0]);
    let step = axis_box([0.0, 5.0, 6.0], [8.0, 25.0, top]);
    let base = Shape::bool(Op::Union, slab, step);
    let centre = [8.0 - h, top - rad];
    let corner = Shape::bool(
        Op::Difference,
        axis_box([8.0 - h, 5.0, top - reach], [8.0, 25.0, top]),
        rod(
            [centre[0], 4.0, centre[1]],
            [centre[0], 26.0, centre[1]],
            rad,
        ),
    );
    // The slab's faces, 1224, and the block's front, back and sides, 56g; less the top's strip `h`
    // and the front's `reach` the round takes, the sides' section each, plus the round's strip.
    let turn = ((rad - reach) / rad).pacos();
    let area = 1224.0 + 56.0 * g - 20.0 * h - 20.0 * reach + 20.0 * rad * turn - 2.0 * section;
    let point = [8.0, r.range(8.0, 22.0), top];
    let exact = Exact {
        result_volume: Some(2160.0 + 160.0 * g - 20.0 * section),
        result_area: Some(area),
        chain: Some(vec![Step::Act(blend(
            Act::Fillet,
            vec![point],
            rad,
            vec![],
        ))]),
        variant: Some("fillets/rides-a-rim-along-its-edge"),
        at_limit,
        ..Default::default()
    };
    (
        base.clone(),
        Shape::bool(Op::Difference, base, corner),
        exact,
    )
}

/// The meridian of a disc of radius `disc`, 6 thick, with a boss of radius `boss` standing `g` on
/// it, the boss's top rim rounded by `rad` with the ball inside, riding the boss's foot where `g`
/// is under `rad`.
fn ridden_inside_meridian(disc: f64, boss: f64, g: f64, rad: f64) -> Vec<Seg> {
    let (_, reach, h) = ridden(rad, g);
    let top = 6.0 + g;
    let centre = [boss - h, top - rad];
    let low = [boss, top - reach];
    let start = (low[1] - centre[1]).patan2(low[0] - centre[0]);
    let mut lp = vec![
        Seg::Line {
            a: [0.0, 0.0],
            b: [disc, 0.0],
        },
        Seg::Line {
            a: [disc, 0.0],
            b: [disc, 6.0],
        },
        Seg::Line {
            a: [disc, 6.0],
            b: [boss, 6.0],
        },
    ];
    if low[1] > 6.0 {
        lp.push(Seg::Line {
            a: [boss, 6.0],
            b: low,
        });
    }
    lp.extend([
        Seg::Arc {
            center: centre,
            radius: rad,
            start,
            sweep: FRAC_PI_2 - start,
        },
        Seg::Line {
            a: [boss - h, top],
            b: [0.0, top],
        },
        Seg::Line {
            a: [0.0, top],
            b: [0.0, 0.0],
        },
    ]);
    lp
}

/// [`rides_a_rim_inside`] turned: a disc of radius `R` 6 thick with a boss 3 inside its rim
/// standing `g` on it, the boss's top rim rounded by `r`, the ball inside riding the boss's foot
/// where `g` is under `r`. Pappus gives the result's volume and area from the meridian. The kinds
/// are taken in turn.
pub(super) fn rides_a_rim_inside_turned(r: &mut Rng) -> FeatureDraw {
    let rad = r.range(1.5, 3.0);
    let kind = r.turn(4) as u64;
    let g = rad
        * match kind {
            0 => r.range(0.3, 0.7),
            1 => 1.0 - 1e-6,
            2 => 1.0,
            _ => r.range(1.1, 1.5),
        };
    // The boss as tall as the radius is at the limit where the ball stops riding its foot: either
    // answer. A millionth of it under moves the boss more than `10·ε`, and must be built.
    let at_limit = (kind == 2 || super::inside_the_band(rad - g)).then_some(AtLimit::Formed);
    let disc = r.range(10.0, 13.0);
    let boss = disc - 3.0;
    let top = 6.0 + g;
    let lp = ridden_inside_meridian(disc, boss, g, rad);
    let pts = [
        [0.0, 0.0],
        [disc, 0.0],
        [disc, 6.0],
        [boss, 6.0],
        [boss, top],
        [0.0, top],
    ];
    let phi = r.range(0.0, TAU);
    let want = revolved(lp);
    let exact = Exact {
        result_area: Some(want.area()),
        variant: Some("fillets/rides-a-rim-along-its-edge"),
        at_limit,
        ..Default::default()
    };
    (
        revolved(plane::sharp(&pts)),
        blend(Act::Fillet, vec![turned([boss, top], phi)], rad, vec![]),
        want.into(),
        exact,
    )
}

/// The balls of radius `r` about a disc of radius `eps` square to z at `centre`: turned, the
/// meridian's rectangle `eps` wide and `2r` high and the half disc beside it. With `eps` under
/// `r` this is a spindle torus's outer part, which no torus primitive is; at zero, a ball.
pub(super) fn balls_about_a_disc(centre: Vec3, eps: f64, r: f64) -> Primitive {
    if eps == 0.0 {
        return sphere(centre, r);
    }
    Primitive::Revolve {
        frame: Frame::at(centre),
        profile: one_loop(vec![
            Seg::Line {
                a: [0.0, -r],
                b: [eps, -r],
            },
            Seg::Arc {
                center: [eps, 0.0],
                radius: r,
                start: -FRAC_PI_2,
                sweep: PI,
            },
            Seg::Line {
                a: [eps, r],
                b: [0.0, r],
            },
            Seg::Line {
                a: [0.0, r],
                b: [0.0, -r],
            },
        ]),
        angle: TAU,
    }
}

/// A prism on a convex polygon with every corner rounded by ρ, its top loop filleted at `r = ρ`,
/// or a part in a million or a thousand under it, which the chain families never draw. At `r = ρ`
/// the ball's centre stands still at each corner, which closes with a ball. The result is the
/// prism to `h − r` and the inset prism, of corner radius `ρ − r`, swelled by `r` above it:
/// `V = A(h − r) + A′r + πr²L′/4 + 2πr³/3`, `S = A + L(h − r) + A′ + πrL′/2 + 2πr²`. The kinds are
/// taken in turn.
pub(super) fn corner_radius_equals_round(r: &mut Rng) -> FeatureDraw {
    let pts = convex_polygon(r);
    let n = pts.len();
    let rho = round_limit(&pts) * r.range(0.4, 1.0);
    let kind = r.turn(3) as u64;
    let rad = rho
        * match kind {
            0 => 1.0,
            1 => 1.0 - 1e-6,
            _ => 1.0 - 1e-3,
        };
    let eps = rho - rad;
    let h = r.range(2.0 * rho + 1.0, 2.0 * rho + 8.0);
    let outer = one_loop(rounded(&pts, &vec![rho; n]));
    let core = inset(&pts, rad);
    let inner_loop = rounded(&core, &vec![eps; n]);
    let inner = one_loop(inner_loop.clone());
    let z = h - rad;
    let mut shape = Shape::bool(
        Op::Union,
        extruded(outer.loops[0].clone(), z),
        extruded(inner_loop.clone(), h),
    );
    // The inset loop's straight runs carry rods, its corners the balls about each corner's disc.
    for c in inset(&pts, rho) {
        shape = Shape::bool(
            Op::Union,
            shape,
            balls_about_a_disc([c[0], c[1], z], eps, rad),
        );
    }
    for seg in &inner_loop {
        if let Seg::Line { a, b } = *seg
            && (b[0] - a[0]).phypot(b[1] - a[1]) > 1e-9
        {
            shape = Shape::bool(Op::Union, shape, rod([a[0], a[1], z], [b[0], b[1], z], rad));
        }
    }
    let i = (r.next_u64() % n as u64) as usize;
    let (p, q) = (pts[i], pts[(i + 1) % n]);
    let feature = blend(
        Act::Fillet,
        vec![[(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0, h]],
        rad,
        vec![],
    );
    let (a, l) = (outer.area(), outer.perimeter());
    let (ai, li) = (inner.area(), inner.perimeter());
    let exact = Exact {
        result_volume: Some(
            a * z + ai * rad + PI * rad * rad / 4.0 * li + TAU / 3.0 * rad.ppowi(3),
        ),
        result_area: Some(a + l * z + ai + FRAC_PI_2 * rad * li + TAU * rad * rad),
        variant: Some("fillets/corner-radius-equals-round"),
        // At the corners' radius, or a millionth of it under where that is within `10·ε`, the
        // ball's centre stands still at each corner: either answer.
        at_limit: (kind == 0 || (kind == 1 && super::inside_the_band(eps)))
            .then_some(AtLimit::Formed),
        ..Default::default()
    };
    (extruded(outer.loops[0].clone(), h), feature, shape, exact)
}

/// The core polygon `core` swelled by a frustum: between heights `z0` and `z1` the balls of radius
/// running evenly from `r0` to `r1` about it. Its prism, a cone at each corner and a trapezoid
/// prism along each side; the Minkowski sum of a convex polygon and a frustum.
fn swelled_by_a_frustum(core: &[[f64; 2]], z0: f64, z1: f64, r0: f64, r1: f64) -> Shape {
    let n = core.len();
    let rise = z1 - z0;
    let mut shape: Shape = Primitive::Extrude {
        frame: Frame::at([0.0, 0.0, z0]),
        profile: polygon(core),
        height: rise,
    }
    .into();
    for i in 0..n {
        let (p, q) = (core[i], core[(i + 1) % n]);
        let tip = cone(Frame::at([p[0], p[1], z0]), r0, r1, rise);
        shape = Shape::bool(Op::Union, shape, tip);
        let len = (q[0] - p[0]).phypot(q[1] - p[1]);
        let u = [(q[0] - p[0]) / len, (q[1] - p[1]) / len, 0.0];
        let frame = Frame {
            origin: [p[0], p[1], z0],
            x: [-u[1], u[0], 0.0],
            y: [0.0, 0.0, 1.0],
            z: u,
        };
        let section = if r1 <= 1e-12 * r0 {
            polygon(&[[-r0, 0.0], [r0, 0.0], [0.0, rise]])
        } else {
            polygon(&[[-r0, 0.0], [r0, 0.0], [r1, rise], [-r1, rise]])
        };
        let side = Primitive::Extrude {
            frame,
            profile: section,
            height: len,
        };
        shape = Shape::bool(Op::Union, shape, side);
    }
    shape
}

/// The top loop of a prism on a convex polygon with every corner rounded by ρ, chamfered by
/// `d < ρ` or at `d = ρ`, where each corner's cone runs to its apex on the corner's axis. The top
/// at depth `s` is the core polygon swelled by `ρ − s`, so
/// `V = A·h − (d²/2)(L + 2π(ρ − d/3))`, `L` the core's perimeter, the straight run; or a rounded
/// pocket through a plate, its rim chamfered, `V = V₀ − (d²/2)(L + 2π(ρ + d/3))`. The pocket every
/// third case, and the prism's two distances, are taken in turn.
pub(super) fn chamfered_top_loop(r: &mut Rng) -> FeatureDraw {
    let variant = Some("chamfers/top-loop-of-a-rounded-prism");
    let root2 = SQRT_2;
    let [pocket, apex] = r.turns([3, 2]);
    if pocket == 0 {
        let (w, dp, t) = (60.0, 40.0, 10.0);
        let (cw, cd) = (r.range(18.0, 28.0), r.range(4.0, 8.0));
        let rho = r.range(2.0, 4.0);
        let d = r.range(0.5, 1.5);
        let c = [w / 2.0, dp / 2.0];
        let core = rect(
            [c[0] - cw / 2.0, c[1] - cd / 2.0],
            [c[0] + cw / 2.0, c[1] + cd / 2.0],
        );
        let hole: Vec<Seg> = rounded(&inset(&core, -rho), &[rho; 4])
            .into_iter()
            .rev()
            .map(|s| match s {
                Seg::Line { a, b } => Seg::Line { a: b, b: a },
                Seg::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => Seg::Arc {
                    center,
                    radius,
                    start: start + sweep,
                    sweep: -sweep,
                },
                other => other,
            })
            .collect();
        let plate = Primitive::Extrude {
            frame: Frame::at([0.0; 3]),
            profile: Profile {
                loops: vec![plane::sharp(&rect([0.0, 0.0], [w, dp])), hole],
            },
            height: t,
        };
        let (per, round_len) = (2.0 * (cw + cd), TAU * rho);
        let a_hole = cw * cd + per * rho + PI * rho * rho;
        let v0 = (w * dp - a_hole) * t;
        let s0 = 2.0 * (w * dp - a_hole) + 2.0 * (w + dp) * t + (per + round_len) * t;
        let volume = v0 - d * d / 2.0 * (per + TAU * (rho + d / 3.0));
        let ring = per * d + PI * ((rho + d).ppowi(2) - rho * rho);
        let cut = root2 * d * per + PI * (2.0 * rho + d) * root2 * d;
        let area = s0 - ring - (per + round_len) * d + cut;
        let flare = swelled_by_a_frustum(&core, t - d, t, rho, rho + d);
        let point = [c[0], c[1] - cd / 2.0 - rho, t];
        let exact = Exact {
            result_volume: Some(volume),
            result_area: Some(area),
            variant,
            ..Default::default()
        };
        let want = Shape::bool(Op::Difference, plate.clone(), flare);
        return (
            plate,
            blend(Act::Chamfer, vec![point], d, vec![]),
            want,
            exact,
        );
    }
    let pts = convex_polygon(r);
    let n = pts.len();
    let rho = round_limit(&pts) * r.range(0.4, 1.0);
    let d = if apex == 0 {
        rho
    } else {
        rho * r.range(0.2, 0.9)
    };
    let h = r.range(d + 1.0, d + 8.0);
    let outer = one_loop(rounded(&pts, &vec![rho; n]));
    let core = inset(&pts, rho);
    let core_profile = polygon(&core);
    let (ac, per) = (core_profile.area(), core_profile.perimeter());
    let (a, l) = (outer.area(), outer.perimeter());
    let top = ac + per * (rho - d) + PI * (rho - d).ppowi(2);
    let volume = a * h - d * d / 2.0 * (per + TAU * (rho - d / 3.0));
    let cut = root2 * d * per + PI * (2.0 * rho - d) * root2 * d;
    let area = a + top + l * (h - d) + cut;
    let want = Shape::bool(
        Op::Union,
        extruded(outer.loops[0].clone(), h - d),
        swelled_by_a_frustum(&core, h - d, h, rho, rho - d),
    );
    let i = (r.next_u64() % n as u64) as usize;
    let (p, q) = (pts[i], pts[(i + 1) % n]);
    let exact = Exact {
        result_volume: Some(volume),
        result_area: Some(area),
        variant,
        ..Default::default()
    };
    let point = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0, h];
    (
        extruded(outer.loops[0].clone(), h),
        blend(Act::Chamfer, vec![point], d, vec![]),
        want,
        exact,
    )
}

pub(super) fn dot3(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn sub3(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(super) fn unit_3(v: Vec3) -> Vec3 {
    let l = dot3(v, v).sqrt();
    [v[0] / l, v[1] / l, v[2] / l]
}

/// A convex polyhedron as the half-spaces `n·x ≤ c`, `n` unit: its corners, and each face's
/// corners in order counter-clockwise seen from outside, with the face's plane; a face that has
/// shrunk to an edge or a point is left out.
pub(super) struct Polytope {
    pub(super) corners: Vec<Vec3>,
    pub(super) faces: Vec<(usize, Vec<usize>)>,
}

impl Polytope {
    pub(super) fn of(planes: &[(Vec3, f64)]) -> Polytope {
        let size = planes.iter().map(|p| p.1.abs()).fold(1.0, f64::max);
        let tol = 1e-9 * size;
        let mut corners: Vec<Vec3> = Vec::new();
        let n = planes.len();
        for i in 0..n {
            for j in i + 1..n {
                for k in j + 1..n {
                    let (a, b, c) = (planes[i].0, planes[j].0, planes[k].0);
                    let bc = cross3(b, c);
                    let det = dot3(a, bc);
                    if det.abs() < 1e-12 {
                        continue;
                    }
                    // Cramer's rule: x = (cₐ (b × c) + c_b (c × a) + c_c (a × b)) / det.
                    let (ca, ab) = (cross3(c, a), cross3(a, b));
                    let x = [0, 1, 2].map(|m| {
                        (planes[i].1 * bc[m] + planes[j].1 * ca[m] + planes[k].1 * ab[m]) / det
                    });
                    let inside = planes.iter().all(|&(nn, cc)| dot3(nn, x) <= cc + tol);
                    if inside
                        && !corners
                            .iter()
                            .any(|q| dot3(sub3(*q, x), sub3(*q, x)) < tol * tol)
                    {
                        corners.push(x);
                    }
                }
            }
        }
        let mut faces = Vec::new();
        for (f, &(nn, cc)) in planes.iter().enumerate() {
            let on: Vec<usize> = (0..corners.len())
                .filter(|&v| (dot3(nn, corners[v]) - cc).abs() <= tol)
                .collect();
            if on.len() < 3 {
                continue;
            }
            let mid = on.iter().fold([0.0; 3], |m, &v| {
                [0, 1, 2].map(|k| m[k] + corners[v][k] / on.len() as f64)
            });
            let x = unit_3(sub3(corners[on[0]], mid));
            let y = cross3(nn, x);
            let mut ring = on.clone();
            ring.sort_by(|&a, &b| {
                let (da, db) = (sub3(corners[a], mid), sub3(corners[b], mid));
                let ta = dot3(da, y).patan2(dot3(da, x));
                let tb = dot3(db, y).patan2(dot3(db, x));
                ta.total_cmp(&tb)
            });
            faces.push((f, ring));
        }
        Polytope { corners, faces }
    }

    /// Each edge once: its two corners and the planes of the two faces that meet there.
    pub(super) fn edges(&self) -> Vec<(usize, usize, usize, usize)> {
        let mut out = Vec::new();
        for (fi, (pa, ring)) in self.faces.iter().enumerate() {
            for k in 0..ring.len() {
                let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
                for (pb, other) in &self.faces[fi + 1..] {
                    let m = other.len();
                    if (0..m).any(|l| other[l] == b && other[(l + 1) % m] == a) {
                        out.push((a, b, *pa, *pb));
                    }
                }
            }
        }
        out
    }

    /// Volume and area, by the divergence theorem over the faces.
    pub(super) fn measure(&self, planes: &[(Vec3, f64)]) -> (f64, f64) {
        let (mut v, mut s) = (0.0, 0.0);
        for (f, ring) in &self.faces {
            let p0 = self.corners[ring[0]];
            let mut a = 0.0;
            for k in 1..ring.len() - 1 {
                let (p1, p2) = (self.corners[ring[k]], self.corners[ring[k + 1]]);
                a += dot3(cross3(sub3(p1, p0), sub3(p2, p0)), planes[*f].0) / 2.0;
            }
            s += a;
            v += a * planes[*f].1 / 3.0;
        }
        (v, s)
    }
}

/// A convex polyhedron with every edge filleted by `r` in one call: the union of the balls of
/// radius `r` inside it, which is its core, the polyhedron shrunk by `r`, swelled by `r` again:
/// the core, a prism `r` high on each face, a rod along each edge and a ball at each corner. By
/// Steiner's formula, `V = V′ + S′r + M′r² + 4πr³/3` and `S = S′ + 2M′r + 4πr²`, with `M′` the sum
/// over the core's edges of their length times half the angle between their faces' normals (J.
/// Steiner, 1840; see R. Schneider, *Convex Bodies: The Brunn–Minkowski Theory*, 2nd ed., 2014,
/// §4.2). The octahedron `|x| + |y| + |z| ≤ 10`, four faces at a corner; a pyramid whose apex no
/// ball fits, so its core is a hip roof; and a parallelepiped with no square corner. The kinds are
/// taken in turn.
pub(super) fn every_edge_of_a_convex_polyhedron(r: &mut Rng) -> Drawn {
    let plane_through = |n: Vec3, p: Vec3| {
        let n = unit_3(n);
        (n, dot3(n, p))
    };
    let (planes, rad): (Vec<(Vec3, f64)>, f64) = match r.turn(3) {
        0 => {
            let a = r.range(8.0, 12.0);
            let mut out = Vec::new();
            for k in 0..8 {
                let n = [0, 1, 2].map(|m| if k & (1 << m) == 0 { 1.0 } else { -1.0 });
                out.push(plane_through(n, [n[0] * a, 0.0, 0.0]));
            }
            (out, a * r.range(0.1, 0.25))
        }
        1 => {
            let (w, d, h) = (r.range(8.0, 12.0), r.range(5.0, 7.0), r.range(10.0, 14.0));
            let apex = [0.0, 0.0, h];
            let out = vec![
                ([0.0, 0.0, -1.0], 0.0),
                plane_through([h, 0.0, w], apex),
                plane_through([-h, 0.0, w], apex),
                plane_through([0.0, h, d], apex),
                plane_through([0.0, -h, d], apex),
            ];
            (out, r.range(1.0, 2.0))
        }
        _ => {
            let a = [r.range(7.0, 9.0), 0.0, 0.0];
            let b = [r.range(-1.0, 1.0), r.range(3.5, 4.5), 0.0];
            let c = [r.range(6.0, 9.0), r.range(4.0, 6.0), r.range(2.5, 3.5)];
            let mut out = Vec::new();
            for (u, v, w) in [(a, b, c), (b, c, a), (c, a, b)] {
                let n = unit_3(cross3(u, v));
                let n = if dot3(n, w) > 0.0 {
                    n
                } else {
                    [-n[0], -n[1], -n[2]]
                };
                // The face through the origin, and its twin through the far corner `w`.
                out.push(([-n[0], -n[1], -n[2]], 0.0));
                out.push((n, dot3(n, w)));
            }
            (out, r.range(0.3, 0.6))
        }
    };
    let solid = Polytope::of(&planes);
    let core_planes: Vec<(Vec3, f64)> = planes.iter().map(|&(n, c)| (n, c - rad)).collect();
    let core = Polytope::of(&core_planes);
    let halfspaces = |ps: &[(Vec3, f64)]| -> Shape {
        let mut shape: Option<Shape> = None;
        for &(n, c) in ps {
            let y = unit_3(cross3(
                n,
                if n[0].abs() < 0.9 {
                    [1.0, 0.0, 0.0]
                } else {
                    [0.0, 1.0, 0.0]
                },
            ));
            let h = halfspace([n[0] * c, n[1] * c, n[2] * c], [-n[0], -n[1], -n[2]], y);
            shape = Some(match shape {
                None => h.into(),
                Some(s) => Shape::bool(Op::Intersection, s, h),
            });
        }
        shape.unwrap_or_else(|| unreachable!("a polyhedron has faces"))
    };
    let mut want = halfspaces(&core_planes);
    for (f, ring) in &core.faces {
        let n = core_planes[*f].0;
        let o = core.corners[ring[0]];
        let x = unit_3(sub3(core.corners[ring[1]], o));
        let y = cross3(n, x);
        let pts: Vec<[f64; 2]> = ring
            .iter()
            .map(|&v| {
                let d = sub3(core.corners[v], o);
                [dot3(d, x), dot3(d, y)]
            })
            .collect();
        let prism = Primitive::Extrude {
            frame: Frame {
                origin: o,
                x,
                y,
                z: n,
            },
            profile: polygon(&pts),
            height: rad,
        };
        want = Shape::bool(Op::Union, want, prism);
    }
    let mut bend = 0.0;
    for (a, b, fa, fb) in core.edges() {
        let (p, q) = (core.corners[a], core.corners[b]);
        want = Shape::bool(Op::Union, want, rod(p, q, rad));
        let turn = dot3(core_planes[fa].0, core_planes[fb].0)
            .clamp(-1.0, 1.0)
            .pacos();
        bend += dot3(sub3(q, p), sub3(q, p)).sqrt() * turn / 2.0;
    }
    for &c in &core.corners {
        want = Shape::bool(Op::Union, want, sphere(c, rad));
    }
    let (v0, s0) = core.measure(&core_planes);
    let volume = v0 + s0 * rad + bend * rad * rad + 4.0 * PI / 3.0 * rad.ppowi(3);
    let area = s0 + 2.0 * bend * rad + 4.0 * PI * rad * rad;
    let points = solid
        .edges()
        .iter()
        .map(|&(a, b, _, _)| {
            let t = r.range(0.3, 0.7);
            let (p, q) = (solid.corners[a], solid.corners[b]);
            [0, 1, 2].map(|k| p[k] + t * (q[k] - p[k]))
        })
        .collect();
    let exact = Exact {
        result_volume: Some(volume),
        result_area: Some(area),
        chain: Some(vec![Step::Act(blend(Act::Fillet, points, rad, vec![]))]),
        variant: Some("fillets/every-edge-of-a-convex-polyhedron"),
        ..Default::default()
    };
    (halfspaces(&planes), want, exact)
}

/// The space a round of radius `r` sweeps along a rim or a foot, by pieces: for each straight run
/// the strip `r` wide beside its wall less the rod about the ball's centre line; for each arc the
/// ring `r` wide beside it less the torus its ball's centre runs round. Where strips cross at a
/// corner they overlap, and each runs to its end, so the rounds are trimmed against each other.
/// At each sharp corner where the strips part, the upright there is of the other convexity: under
/// `corner_other: miter` the two runs go on past it and are trimmed against each other
/// ([`miter_piece`]); under `sweep`, the wedge of the cylinder of radius `r` about the corner less
/// the horn torus of the ball rolling round it. The pieces lie in the band from `z0` to `z0 + r`,
/// the ball's centre at `zc`, on the `side` of the loop's direction (+1 left). For a rim the
/// result is the solid less this; for a foot, the solid with it.
struct Band {
    r: f64,
    z0: f64,
    zc: f64,
    side: f64,
    corner: CornerOther,
}

fn cross2(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

/// The region `{p : n·(p − o) ≥ 0}`, `n` horizontal.
fn upright_halfspace(o: [f64; 2], n: [f64; 2]) -> Primitive {
    halfspace([o[0], o[1], 0.0], [n[0], n[1], 0.0], [0.0, 0.0, 1.0])
}

impl Band {
    fn left(&self, u: [f64; 2]) -> [f64; 2] {
        [-u[1] * self.side, u[0] * self.side]
    }

    /// The pieces along `segs`, a chain closed when `closed`.
    fn pieces(&self, segs: &[Seg], closed: bool) -> Shape {
        let r = self.r;
        let mut out: Vec<Shape> = Vec::new();
        for s in segs {
            match *s {
                Seg::Line { a, b } => {
                    let len = (b[0] - a[0]).phypot(b[1] - a[1]);
                    let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
                    let n = self.left(u);
                    let frame = Frame {
                        origin: [a[0], a[1], self.z0],
                        x: [u[0], u[1], 0.0],
                        y: [n[0], n[1], 0.0],
                        z: [0.0, 0.0, 1.0],
                    };
                    // A left-handed frame where the band lies right: flip its z.
                    let frame = if self.side > 0.0 {
                        frame
                    } else {
                        Frame {
                            origin: [a[0], a[1], self.z0 + r],
                            z: [0.0, 0.0, -1.0],
                            ..frame
                        }
                    };
                    let strip = Primitive::Box {
                        frame,
                        size: [len, r, r],
                    };
                    let c = [n[0] * r, n[1] * r];
                    let line = rod(
                        [a[0] + c[0], a[1] + c[1], self.zc],
                        [b[0] + c[0], b[1] + c[1], self.zc],
                        r,
                    );
                    out.push(Shape::bool(Op::Difference, strip, line));
                }
                Seg::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => {
                    // The band lies away from the centre: the arc turns against the band's side.
                    assert!(sweep * self.side < 0.0, "a band inside an arc is not drawn");
                    let wedge = self.wedge(center, start, start + sweep);
                    let ring = Primitive::Cylinder {
                        frame: Frame::at([center[0], center[1], self.z0]),
                        radius: radius + r,
                        height: r,
                    };
                    let tube = Primitive::Torus {
                        frame: Frame::at([center[0], center[1], self.zc]),
                        major: radius + r,
                        minor: r,
                    };
                    let piece = Shape::bool(Op::Intersection, ring, wedge);
                    out.push(Shape::bool(Op::Difference, piece, tube));
                }
                _ => unreachable!("a rim of lines and arcs"),
            }
        }
        let n = segs.len();
        let joins = if closed { n } else { n - 1 };
        for k in 0..joins {
            let (s, t) = (&segs[k], &segs[(k + 1) % n]);
            let u = {
                let d = s.eval(1.0).1;
                let l = d[0].phypot(d[1]);
                [d[0] / l, d[1] / l]
            };
            let v = {
                let d = t.eval(0.0).1;
                let l = d[0].phypot(d[1]);
                [d[0] / l, d[1] / l]
            };
            let turn = cross2(u, v);
            // Strips part where the chain turns away from the band's side.
            if turn.abs() < 1e-9 || turn * self.side > 0.0 {
                continue;
            }
            let o = s.eval(1.0).0;
            let (nu, nv) = (self.left(u), self.left(v));
            if self.corner == CornerOther::Miter {
                out.push(miter_piece(o, nu, nv, self.z0, self.zc, r));
                continue;
            }
            let a0 = nu[1].patan2(nu[0]);
            let a1 = nv[1].patan2(nv[0]);
            let wedge = self.wedge(o, a0, a1);
            let can = Primitive::Cylinder {
                frame: Frame::at([o[0], o[1], self.z0]),
                radius: r,
                height: r,
            };
            let horn = Primitive::Revolve {
                frame: Frame::at([o[0], o[1], self.zc]),
                profile: one_loop(circle([r, 0.0], r, true)),
                angle: TAU,
            };
            let piece = Shape::bool(Op::Intersection, can, wedge);
            out.push(Shape::bool(Op::Difference, piece, horn));
        }
        let mut it = out.into_iter();
        let first = it
            .next()
            .unwrap_or_else(|| unreachable!("a band has pieces"));
        it.fold(first, |acc, p| Shape::bool(Op::Union, acc, p))
    }

    /// The upright wedge about `o` between the directions at angles `a0` and `a1`, the short way
    /// round: two half-spaces through the axis.
    fn wedge(&self, o: [f64; 2], a0: f64, a1: f64) -> Shape {
        let (s0, c0) = a0.psin_cos();
        let (s1, c1) = a1.psin_cos();
        let (u0, u1) = ([c0, s0], [c1, s1]);
        let ccw = cross2(u0, u1) > 0.0;
        let (lo, hi) = if ccw { (u0, u1) } else { (u1, u0) };
        // Inside: left of `lo` and right of `hi`.
        Shape::bool(
            Op::Intersection,
            upright_halfspace(o, [-lo[1], lo[0]]),
            upright_halfspace(o, [hi[1], -hi[0]]),
        )
    }
}

/// `x̄` of [`spandrel`] times the section: the moment `r³(5/6 − π/4)` of the section about each
/// face, so that a quarter turn about the corner's axis takes `(π/4)·r³(5/3 − π/2)`.
fn corner_term(r: f64) -> f64 {
    r.ppowi(3) * (5.0 / 3.0 - FRAC_PI_2)
}

/// What a right-angled corner where two runs part, across a sharp upright of the other
/// convexity, adds to the volume a round takes or fills, in units of [`corner_term`], and to the
/// area, in units of `r²`. Mitered, the two runs go on to the plane halving the corner: the square
/// both reach in each slice, `1`; the face there loses the square `r²` and each quarter cylinder
/// runs on `r²(π/2 − 1)`, `π − 3`. Swept, the section turns a quarter turn about the upright:
/// `π/4`; the face loses a quarter disc and the horn torus gains `(π/2)·r²(π/2 − 1)`,
/// `(π/4)(π − 3)`.
fn parted(corner: CornerOther) -> (f64, f64) {
    match corner {
        CornerOther::Miter => (1.0, PI - 3.0),
        CornerOther::Sweep => (FRAC_PI_4, FRAC_PI_4 * (PI - 3.0)),
    }
}

/// What a round of radius `r` along `len` of right-angled edges adds to the area, with `crossed`
/// corners where two rounds cross in a miter and `parts` where they part at a sharp upright of the
/// other convexity, as [`parted`] says for `corner`. Each face loses a strip `r` wide and the
/// round gains `(π/2)·r` a unit of edge; at a crossing the strips share an `r` square and each
/// quarter cylinder ends at the miter, `r²(π/2 − 1)` short. In all,
/// `−(2 − π/2)·r·len + (3 − π)·r²·crossed + parted(corner).1·r²·parts`.
fn sharp_round_area_change(r: f64, len: f64, crossed: f64, parts: f64, corner: CornerOther) -> f64 {
    -(2.0 - FRAC_PI_2) * r * len + (3.0 - PI) * r * r * crossed + parted(corner).1 * r * r * parts
}

/// A block with a square pocket, its upright corners rounded ρ in a first call (ρ = 0 leaves them
/// sharp), then its top rim rounded `r`. Over a rounded corner the rim is one tangent chain and
/// its ball rolls round the corner's round, about a torus of major radius `ρ + r`: removed
/// `= (4a − (8 − 2π)ρ)·r²(1 − π/4) + π·r³(5/3 − π/2)`. At ρ = 0 the rim's four edges, each named,
/// meet at each corner across the sharp concave upright, so the two rounds run on and are trimmed
/// against each other: the corners take `4·r³(5/3 − π/2)` in place of `π·r³(5/3 − π/2)`. The four
/// corner radii are taken in turn.
pub(super) fn pocket_rim_over_corner_rounds(r: &mut Rng) -> Drawn {
    pocket_rim_over_corner_rounds_at(r, CornerOther::Miter)
}

/// [`pocket_rim_over_corner_rounds`] at either value of `corner_other`: under `Sweep`, at ρ = 0
/// the ball swings round the sharp upright, a horn torus, and the formula for every ρ holds.
fn pocket_rim_over_corner_rounds_at(r: &mut Rng, corner: CornerOther) -> Drawn {
    let (w, a, depth) = (20.0, r.range(9.0, 11.0), r.range(3.5, 5.0));
    let h = 10.0;
    let rad = r.range(1.0, 2.0);
    let rho = [0.0, 0.5, 1.5, 3.0][r.turn(4)] * a / 10.0;
    let lo = [(w - a) / 2.0; 2];
    let hi = [(w + a) / 2.0; 2];
    let pocket_pts = rect(lo, hi);
    let block = axis_box([0.0; 3], [w, w, h]);
    let base = Shape::bool(
        Op::Difference,
        block.clone(),
        axis_box([lo[0], lo[1], h - depth], [hi[0], hi[1], h + 1.0]),
    );
    let pocket_loop = rounded(&pocket_pts, &[rho; 4]);
    let rounded_pocket = Primitive::Extrude {
        frame: Frame::at([0.0, 0.0, h - depth]),
        profile: one_loop(pocket_loop.clone()),
        height: depth + 1.0,
    };
    let band = Band {
        r: rad,
        z0: h - rad,
        zc: h - rad,
        side: -1.0,
        corner,
    };
    let want = Shape::bool(
        Op::Difference,
        Shape::bool(Op::Difference, block, rounded_pocket),
        band.pieces(&pocket_loop, true),
    );
    let (q, _) = spandrel(rad);
    // The torus's figures below hold for every ρ, and at ρ = 0 they are the swept corner's. Where
    // the corners are sharp and mitered, the four corners change by [`parted`]'s difference.
    let (dv, da) = if rho == 0.0 {
        let ((mv, ma), (sv, sa)) = (parted(corner), parted(CornerOther::Sweep));
        (4.0 * (mv - sv), 4.0 * (ma - sa))
    } else {
        (0.0, 0.0)
    };
    let removed = (4.0 * a - (8.0 - TAU) * rho) * q + (PI + dv) * corner_term(rad);
    let volume = w * w * h - (a * a - (4.0 - PI) * rho * rho) * depth - removed;
    // The pocket's rim, `4a − (8 − 2π)ρ` round, loses a strip `r` wide from the top, the ring
    // between the rim and its outward offset by `r`, and a strip `r` high from the wall; it gains a
    // quarter cylinder `(π/2)·r` a unit of straight run and, round the four corners, the side of
    // the torus of major radius `ρ + r` facing its axis, `2π·r·((ρ + r)π/2 − r)`.
    let rim_len = 4.0 * a - (8.0 - TAU) * rho;
    let before = 2.0 * w * w + 4.0 * w * h + rim_len * depth;
    let area = before - 2.0 * rim_len * rad - PI * rad * rad
        + FRAC_PI_2 * rad * (4.0 * a - 8.0 * rho)
        + TAU * rad * ((rho + rad) * FRAC_PI_2 - rad)
        + da * rad * rad;
    let z = h - depth * r.range(0.3, 0.7);
    let mut steps = Vec::new();
    if rho > 0.0 {
        let corners = pocket_pts.iter().map(|p| [p[0], p[1], z]).collect();
        steps.push(Step::Act(blend(Act::Fillet, corners, rho, vec![])));
    }
    let rim = [r.range(lo[0] + a * 0.4, hi[0] - a * 0.4), lo[1], h];
    // Rounded corners make the rim one tangent chain; sharp ones end it at each corner, so then
    // every side of the rim is named.
    let rims = if rho > 0.0 {
        vec![rim]
    } else {
        mids(&pocket_pts, h)
    };
    steps.push(Step::Act(blend(Act::Fillet, rims, rad, vec![])));
    let exact = Exact {
        result_volume: Some(volume),
        result_area: Some(area),
        chain: Some(steps),
        variant: Some("fillets/pocket-rim-over-corner-rounds"),
        ..Default::default()
    };
    (base, want, exact)
}

/// An L prism, `w` square less a quarter, `h` tall, its concave upright edge rounded ρ, then its
/// top rim, now one tangent chain round that round's arc, rounded `r`: in two calls, or with
/// `ρ = r` in one, where by the odd-edge rule the concave upright is made first. The rim runs to
/// the inner legs' ends at the convex corners, where it is cut by their end faces. The result, its
/// volume and its area are [`l_rim_over_round`]'s with both legs `w` long. Where `equal`, `ρ = r`.
fn after_a_concave_round(
    r: &mut Rng,
    equal: bool,
) -> (Primitive, Vec<Step>, Feature, Shape, f64, f64) {
    let w = r.range(18.0, 22.0);
    let t = w * r.range(0.45, 0.55);
    let h = r.range(8.0, 12.0);
    let rad = r.range(1.0, 2.0);
    let rho = if equal { rad } else { r.range(0.8, 2.5) };
    let (base, want, volume, area) = l_rim_over_round(w, w, t, h, rho, rad);
    let z = h * r.range(0.3, 0.7);
    let upright = blend(Act::Fillet, vec![[t, t, z]], rho, vec![]);
    let rims = [
        [r.range(t + 3.0, w - 1.0), t, h],
        [t, r.range(t + 3.0, w - 1.0), h],
    ];
    let steps = vec![
        Step::Act(upright),
        Step::Act(blend(Act::Fillet, vec![rims[0]], rad, vec![])),
    ];
    let one = blend(Act::Fillet, vec![[t, t, z], rims[0], rims[1]], rad, vec![]);
    (base, steps, one, want, volume, area)
}

/// An L prism on `(0, 0), (a, 0), (a, t), (t, t), (t, b), (0, b)`, `h` tall, its concave upright
/// edge at `(t, t)` rounded `rho`, and its top rim from `(a, t)` round that round's arc to
/// `(t, b)`, one tangent chain, rounded `r`: the base, the result, its volume and its area. Along
/// each straight run the ball touches the top and the wall; round the arc it touches the top and
/// the earlier round's cylinder from outside, its centre on the circle of radius `rho + r` about
/// the arc's axis at `h − r`, and sweeps the inner side of that torus of tube `r`. Each run is cut
/// by the end face it runs to. With `Ls` the runs' length, `S = r²(1 − π/4)` and `x̄` the rim
/// section's area and centroid (Pappus–Guldin round the arc), `V = h·A − S·(Ls + (π/2)(ρ + x̄))`,
/// `A` the rounded outline's area. The area takes from the top a strip `r` wide along each run and
/// the quarter annulus from ρ to ρ + r, from the walls a strip `r` high along each run and the
/// round's top `r`, and from each end face a spandrel `S`; it adds `(π/2)·r` a unit of run and the
/// torus piece `(π/2)·r·((ρ + r)π/2 − r)`.
pub(super) fn l_rim_over_round(
    a: f64,
    b: f64,
    t: f64,
    h: f64,
    rho: f64,
    rad: f64,
) -> (Primitive, Shape, f64, f64) {
    let pts = [[0.0, 0.0], [a, 0.0], [a, t], [t, t], [t, b], [0.0, b]];
    let lp = rounded(&pts, &[0.0, 0.0, 0.0, rho, 0.0, 0.0]);
    let base = extruded(plane::sharp(&pts), h);
    let chain: Vec<Seg> = lp
        .iter()
        .skip_while(|s| !matches!(s, Seg::Line { a: p, .. } if *p == [a, t]))
        .take(3)
        .cloned()
        .collect();
    // One tangent chain: no corner where its runs part.
    let band = Band {
        r: rad,
        z0: h - rad,
        zc: h - rad,
        side: 1.0,
        corner: CornerOther::Miter,
    };
    let want = Shape::bool(Op::Difference, extruded(lp, h), band.pieces(&chain, false));
    let (q, bar) = spandrel(rad);
    let runs = (a - t - rho) + (b - t - rho);
    let outline = a * t + t * (b - t) + (1.0 - FRAC_PI_4) * rho * rho;
    let rim = 2.0 * (a + b) - 2.0 * rho + FRAC_PI_2 * rho;
    let volume = h * outline - q * (runs + FRAC_PI_2 * (rho + bar));
    let area = 2.0 * outline + h * rim
        - (2.0 - FRAC_PI_2) * rad * runs
        - FRAC_PI_4 * ((rho + rad).ppowi(2) - rho * rho)
        - FRAC_PI_2 * rho * rad
        + FRAC_PI_2 * rad * ((rho + rad) * FRAC_PI_2 - rad)
        - 2.0 * q;
    (base, want, volume, area)
}

/// [`after_a_concave_round`] in two calls, at equal radii and a drawn ρ taken in turn.
pub(super) fn rim_after_a_concave_round(r: &mut Rng) -> Drawn {
    let (base, steps, _, want, volume, area) = after_a_concave_round(r, r.turn(2) == 0);
    let exact = Exact {
        result_volume: Some(volume),
        result_area: Some(area),
        chain: Some(steps),
        variant: Some("fillets/rim-after-a-concave-round"),
        ..Default::default()
    };
    (base.into(), want, exact)
}

/// [`after_a_concave_round`] in one call, its upright and both rim edges named at one radius.
pub(super) fn rim_after_a_concave_round_at_once(r: &mut Rng) -> FeatureDraw {
    let (base, _, one, want, volume, area) = after_a_concave_round(r, true);
    let exact = Exact {
        result_volume: Some(volume),
        result_area: Some(area),
        variant: Some("fillets/rim-after-a-concave-round"),
        ..Default::default()
    };
    (base, one, want, exact)
}

/// The middle of each side of the closed polygon `pts`, at height `z`: one point naming each edge
/// of a prism's sharp top loop.
fn mids(pts: &[[f64; 2]], z: f64) -> Vec<Vec3> {
    let n = pts.len();
    (0..n)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, z]
        })
        .collect()
}

/// Rim and foot chains of sharp corners: a box's top loop, where the rounds cross at every convex
/// corner; an L's top rim, where at its concave corner the rims meet across the sharp upright of
/// the other convexity; a square pocket's rim, parting so at all four; and a boss's two foot
/// edges at one corner, filled, parting at the boss's convex upright, each run cut flush at its
/// far end. Where they part the two runs go on and are trimmed against each other. With `L` the
/// edges' length and `S = r²(1 − π/4)`, removed `= S·L − n_crossed·r³(5/3 − π/2) +
/// n_parted·r³(5/3 − π/2)`, and a foot adds what a rim removes. A sharp corner ends a tangent
/// chain, so the call names every edge of the loop or run, by its middle. The area is the solid's
/// less what [`sharp_round_area_change`] says, and a foot's two flush ends add a spandrel `S`
/// each. The kinds are taken in turn.
pub(super) fn sharp_chain_mixed_corners(r: &mut Rng) -> Drawn {
    sharp_chain_mixed_corners_at(r, CornerOther::Miter)
}

/// [`sharp_chain_mixed_corners`] at either value of `corner_other`: under `Sweep` the ball swings
/// a quarter turn round each parting upright, `(π/4)·r³(5/3 − π/2)` there ([`parted`]).
fn sharp_chain_mixed_corners_at(r: &mut Rng, corner: CornerOther) -> Drawn {
    let rad = r.range(1.0, 2.0);
    let (q, _) = spandrel(rad);
    let c = corner_term(rad);
    let part = parted(corner).0 * c;
    let variant = Some("fillets/sharp-chain-mixed-corners");
    let (base, want, volume, area, point): (Shape, Shape, f64, f64, _) = match r.turn(4) {
        0 => {
            let size = [r.range(8.0, 14.0), r.range(8.0, 14.0), r.range(5.0, 8.0)];
            let pts = rect([0.0, 0.0], [size[0], size[1]]);
            let band = Band {
                r: rad,
                z0: size[2] - rad,
                zc: size[2] - rad,
                side: 1.0,
                corner,
            };
            let b = axis_box([0.0; 3], size);
            let want = Shape::bool(
                Op::Difference,
                b.clone(),
                band.pieces(&plane::sharp(&pts), true),
            );
            let len = 2.0 * (size[0] + size[1]);
            let v = size[0] * size[1] * size[2] - q * len + 4.0 * c;
            let s = 2.0 * (size[0] * size[1] + (size[0] + size[1]) * size[2])
                + sharp_round_area_change(rad, len, 4.0, 0.0, corner);
            (b.into(), want, v, s, mids(&pts, size[2]))
        }
        1 => {
            let (w, t, h) = (r.range(14.0, 20.0), r.range(5.0, 8.0), r.range(5.0, 8.0));
            let pts = [[0.0, 0.0], [w, 0.0], [w, t], [t, t], [t, w], [0.0, w]];
            let band = Band {
                r: rad,
                z0: h - rad,
                zc: h - rad,
                side: 1.0,
                corner,
            };
            let b = extruded(plane::sharp(&pts), h);
            let want = Shape::bool(
                Op::Difference,
                b.clone(),
                band.pieces(&plane::sharp(&pts), true),
            );
            let v = (w * w - (w - t) * (w - t)) * h - q * 4.0 * w + 5.0 * c - part;
            let s = 2.0 * (w * w - (w - t) * (w - t))
                + 4.0 * w * h
                + sharp_round_area_change(rad, 4.0 * w, 5.0, 1.0, corner);
            (b.into(), want, v, s, mids(&pts, h))
        }
        2 => {
            let (w, a, h, depth) = (40.0, r.range(10.0, 14.0), 12.0, r.range(5.0, 7.0));
            let (lo, hi) = ([(w - a) / 2.0; 2], [(w + a) / 2.0; 2]);
            let block = axis_box([0.0; 3], [w, w, h]);
            let b = Shape::bool(
                Op::Difference,
                block,
                axis_box([lo[0], lo[1], h - depth], [hi[0], hi[1], h + 1.0]),
            );
            let band = Band {
                r: rad,
                z0: h - rad,
                zc: h - rad,
                side: -1.0,
                corner,
            };
            let want = Shape::bool(
                Op::Difference,
                b.clone(),
                band.pieces(&plane::sharp(&rect(lo, hi)), true),
            );
            let v = w * w * h - a * a * depth - q * 4.0 * a - 4.0 * part;
            let s = 2.0 * w * w
                + 4.0 * w * h
                + 4.0 * a * depth
                + sharp_round_area_change(rad, 4.0 * a, 0.0, 4.0, corner);
            (b, want, v, s, mids(&rect(lo, hi), h))
        }
        _ => {
            let (w, s, h, tall) = (20.0, r.range(8.0, 12.0), 10.0, r.range(3.0, 5.0));
            let (lo, hi) = ([(w - s) / 2.0; 2], [(w + s) / 2.0; 2]);
            let b = Shape::bool(
                Op::Union,
                axis_box([0.0; 3], [w, w, h]),
                axis_box([lo[0], lo[1], h], [hi[0], hi[1], h + tall]),
            );
            // The boss's foot along y = lo from its far corner to (hi, lo), then up x = hi; the
            // fill lies outside the boss, to the right going round it counter-clockwise.
            let chain = vec![
                Seg::Line {
                    a: [lo[0], lo[1]],
                    b: [hi[0], lo[1]],
                },
                Seg::Line {
                    a: [hi[0], lo[1]],
                    b: [hi[0], hi[1]],
                },
            ];
            let band = Band {
                r: rad,
                z0: h,
                zc: h + rad,
                side: -1.0,
                corner,
            };
            let want = Shape::bool(Op::Union, b.clone(), band.pieces(&chain, false));
            let v = w * w * h + s * s * tall + q * 2.0 * s + part;
            let area = 2.0 * w * w
                + 4.0 * w * h
                + 4.0 * s * tall
                + sharp_round_area_change(rad, 2.0 * s, 0.0, 1.0, corner)
                + 2.0 * q;
            let pts = vec![[w / 2.0, lo[1], h], [hi[0], w / 2.0, h]];
            (b, want, v, area, pts)
        }
    };
    let exact = Exact {
        result_volume: Some(volume),
        result_area: Some(area),
        chain: Some(vec![Step::Act(blend(Act::Fillet, point, rad, vec![]))]),
        variant,
        ..Default::default()
    };
    (base, want, exact)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oracle;

    /// The issue's worked figures: a hemisphere R 10 rounded 2 has its round's centre at (√60, 2);
    /// a quarter tube R 20, r 5 rounded 1 at (20 + √15, 1).
    /// The short-side family draws rounds that stay clear and rounds trimmed against each other
    /// at a crease, convex and as pockets, and its outline is the same in either order.
    #[test]
    fn the_short_side_family_stays_clear_or_trims() {
        let mut rng = Rng::new(3);
        let mut seen = std::collections::BTreeSet::new();
        for case in 0..300 {
            rng.at_case(case);
            let (_, want, _) = onto_an_earlier_round_short_side(&mut rng);
            let Shape::Prim(Primitive::Extrude { profile, .. }) = want else {
                panic!("a prism");
            };
            let lp = profile.loops.last().unwrap();
            let arcs: Vec<usize> = (0..lp.len())
                .filter(|&i| matches!(lp[i], Seg::Arc { .. }))
                .collect();
            let ab = lp.iter().any(|s| match *s {
                Seg::Line { a, b } => a[1].abs() < 1e-12 && b[1].abs() < 1e-12,
                _ => false,
            });
            // Trimmed, the two arcs follow each other, and turn at the crease.
            let crease = arcs.len() == 2 && (arcs[1] == arcs[0] + 1 || arcs == [0, lp.len() - 1]);
            let kind = match (arcs.len(), ab, crease) {
                (2, true, false) => "clear",
                (2, false, true) => "trimmed",
                other => panic!("{other:?}"),
            };
            seen.insert((profile.loops.len() == 2, kind));
        }
        assert_eq!(seen.len(), 4, "{seen:?}");
        let mut rng = Rng::new(5);
        for _ in 0..200 {
            let side = ShortSide {
                len: rng.range(1.5, 3.0),
                lean: rng.next_u64().is_multiple_of(2),
                r1: rng.range(1.0, 4.0),
                r2: rng.range(0.2, 4.0),
                pocket: rng.next_u64().is_multiple_of(2),
                a_first: true,
            };
            let other = ShortSide {
                a_first: false,
                ..side
            };
            let area = |s: ShortSide| s.rounded().map(|lp| one_loop(lp).area().abs());
            if let (Some(a), Some(b)) = (area(side), area(other)) {
                assert!((a - b).abs() < 1e-12 * a, "{side:?}: {a} {b}");
            }
        }
    }

    /// Two convex rims of a turned part trimmed against each other: a blind bore's mouth, its
    /// outer rim at (8, 10) rounded 2.4 and then its bore's rim at (3, 10) rounded 2.8; and a
    /// cylinder of radius 5 capped by a ball of 8, its rim under the cap rounded 2.4 and then its
    /// foot 4.8. What the second round takes is, turned, `2π ∫ x dA` over its spandrel less the
    /// first's: across the top, `∫ x (f₂ − f₁)⁺ dx` with each `f = r − √(r² − (x − c)²)` the depth
    /// a spandrel reaches; up the wall, `∫ ½((5 − g₁)² − (5 − g₂)²) dz` with `g` its depth in from
    /// the wall. Each integral is taken by quadrature, apart from the profile's own measure.
    #[test]
    fn convex_rims_of_a_turned_part_trim_as_their_integrals() {
        let turned = |lp: &[Seg]| revolved(lp.to_vec()).volume();
        let bore = plane::sharp(&[
            [0.0, 0.0],
            [8.0, 0.0],
            [8.0, 10.0],
            [3.0, 10.0],
            [3.0, 4.0],
            [0.0, 4.0],
        ]);
        let first = plane::round(&bore, plane::ending_at(&bore, [8.0, 10.0]), 2.4).unwrap();
        let at = plane::ending_at(&first, [3.0, 10.0]);
        let done = plane::round_past(&first, at, 2.8).unwrap();
        let f1 = |x: f64| {
            if x < 5.6 {
                0.0
            } else {
                2.4 - (2.4f64.powi(2) - (x - 5.6).powi(2)).sqrt()
            }
        };
        let f2 = |x: f64| 2.8 - (2.8f64.powi(2) - (5.8 - x).powi(2)).sqrt();
        let (mut lo, mut hi) = (5.6, 5.8);
        for _ in 0..200 {
            let m = 0.5 * (lo + hi);
            if f2(m) > f1(m) { lo = m } else { hi = m }
        }
        let x = 0.5 * (lo + hi);
        let taken = TAU
            * (crate::swept::integrate(
                // x = 5.8 − 2.8 cos t, so the bore's vertical tangent leaves no singularity.
                |t: f64| {
                    let u = 5.8 - 2.8 * t.cos();
                    u * f2(u) * 2.8 * t.sin()
                },
                0.0,
                (0.2f64 / 2.8).acos(),
            ) + crate::swept::integrate(|u| u * (f2(u) - f1(u)), 5.6, x));
        let got = turned(&first) - turned(&done);
        assert!((got - taken).abs() < 1e-10 * taken, "{got} {taken}");

        let (rad, h, cap) = (5.0f64, 6.0f64, 8.0f64);
        let zc = h - (cap * cap - rad * rad).sqrt();
        let start = (h - zc).atan2(rad);
        let capped = vec![
            Seg::Line {
                a: [0.0, 0.0],
                b: [rad, 0.0],
            },
            Seg::Line {
                a: [rad, 0.0],
                b: [rad, h],
            },
            Seg::Arc {
                center: [0.0, zc],
                radius: cap,
                start,
                sweep: FRAC_PI_2 - start,
            },
            Seg::Line {
                a: [0.0, zc + cap],
                b: [0.0, 0.0],
            },
        ];
        let first = plane::round(&capped, 1, 2.4).unwrap();
        let c1 = plane::tests::centre(&first, 2.4);
        assert!(c1[1] < 4.8, "the foot's round reaches the first");
        let at = plane::ending_at(&first, [rad, 0.0]);
        let done = plane::round_past(&first, at, 4.8).unwrap();
        let g1 = |z: f64| {
            if z < c1[1] {
                0.0
            } else {
                2.4 - (2.4f64.powi(2) - (z - c1[1]).powi(2)).sqrt()
            }
        };
        let g2 = |z: f64| 4.8 - (4.8f64.powi(2) - (4.8 - z).powi(2)).sqrt();
        let (mut lo, mut hi) = (c1[1], 4.8);
        for _ in 0..200 {
            let m = 0.5 * (lo + hi);
            if g2(m) > g1(m) { lo = m } else { hi = m }
        }
        let z = 0.5 * (lo + hi);
        let ring = |u: f64| 0.5 * ((rad - g1(u)).powi(2) - (rad - g2(u)).powi(2));
        let taken = TAU
            * (crate::swept::integrate(
                |t: f64| ring(4.8 - 4.8 * t.cos()) * 4.8 * t.sin(),
                0.0,
                ((4.8 - c1[1]) / 4.8).acos(),
            ) + crate::swept::integrate(ring, c1[1], z));
        let got = turned(&first) - turned(&done);
        assert!((got - taken).abs() < 1e-10 * taken, "{got} {taken}");
    }

    #[test]
    fn turned_rims_round_about_their_closed_form_centres() {
        let hemi = vec![
            Seg::Line {
                a: [0.0, 0.0],
                b: [10.0, 0.0],
            },
            Seg::Arc {
                center: [0.0, 0.0],
                radius: 10.0,
                start: 0.0,
                sweep: FRAC_PI_2,
            },
            Seg::Line {
                a: [0.0, 10.0],
                b: [0.0, 0.0],
            },
        ];
        let c = plane::tests::centre(&plane::round(&hemi, 0, 2.0).unwrap(), 2.0);
        assert!((c[0] - 60f64.sqrt()).abs() < 1e-12 && (c[1] - 2.0).abs() < 1e-12);
        let tube = vec![
            Seg::Line {
                a: [20.0, 0.0],
                b: [25.0, 0.0],
            },
            Seg::Arc {
                center: [20.0, 0.0],
                radius: 5.0,
                start: 0.0,
                sweep: FRAC_PI_2,
            },
            Seg::Line {
                a: [20.0, 5.0],
                b: [20.0, 0.0],
            },
        ];
        let c = plane::tests::centre(&plane::round(&tube, 0, 1.0).unwrap(), 1.0);
        assert!((c[0] - 20.0 - 15f64.sqrt()).abs() < 1e-12);
        assert!((c[1] - 1.0).abs() < 1e-12);
    }

    /// The prism family draws each outcome: the second round landing on the first (an arc cut
    /// short of its quarter turn), the two meeting end to end, and the two apart.
    #[test]
    fn the_prism_family_lands_meets_and_stays_clear() {
        let mut rng = Rng::new(7);
        let (mut lands, mut meets, mut clear) = (0, 0, 0);
        for case in 0..60 {
            rng.at_case(case);
            let (_, want, _) = onto_an_earlier_round_prism(&mut rng);
            let Shape::Prim(Primitive::Extrude { profile, .. }) = want else {
                unreachable!()
            };
            let lp = &profile.loops[0];
            let arcs: Vec<usize> = (0..lp.len())
                .filter(|&i| matches!(lp[i], Seg::Arc { .. }))
                .collect();
            let short = arcs.iter().any(|&i| match lp[i] {
                Seg::Arc { sweep, .. } => (sweep.abs() - FRAC_PI_2).abs() > 1e-9,
                _ => false,
            });
            let touching = arcs.windows(2).any(|w| w[1] == w[0] + 1);
            match (short, touching) {
                (true, _) => lands += 1,
                (false, true) => meets += 1,
                _ => clear += 1,
            }
        }
        assert!(
            lands > 5 && meets > 5 && clear > 5,
            "{lands} {meets} {clear}"
        );
    }

    /// The issue's worked figures for a ball riding a rim, r = 3 and g = 2: the section kept,
    /// the ledge and the turned disc.
    #[test]
    fn a_ball_riding_a_rim_keeps_the_worked_section() {
        let (kept, _, h) = ridden(3.0, 2.0);
        assert!((h - 8f64.sqrt()).abs() < 1e-15);
        let closed = 5.0 * SQRT_2 + 4.5 * (1.0f64 / 3.0).pasin() - 9.0 * PI / 4.0;
        assert!((kept - closed).abs() < 1e-13, "{kept} {closed}");
        assert!((1680.0 + 20.0 * kept - 1710.6350).abs() < 1e-4);
        let disc = revolved(ridden_meridian(10.0, 2.0, 3.0));
        assert!(
            (disc.volume() - 2545.1803).abs() < 1e-4,
            "{}",
            disc.volume()
        );
        // m = ∫₀² x·w(x) dx with w(x) = √8 − √(9 − (x − 3)²), x out from the wall; with
        // x = 3 − 3cos θ the root is 3 sin θ, smooth to the rim.
        let m = crate::swept::integrate(
            |t| {
                let (s, c) = t.psin_cos();
                let x = 3.0 - 3.0 * c;
                (8.0 + x) * (8f64.sqrt() - 3.0 * s) * 3.0 * s
            },
            0.0,
            (1.0f64 / 3.0).pacos(),
        );
        let pappus = 784.0 * PI + TAU * m;
        assert!(
            (disc.volume() - pappus).abs() < 1e-9,
            "{} {pappus}",
            disc.volume()
        );
    }

    /// How far a point lies inside a loop, from its nearest segment; negative outside.
    fn depth(lp: &[Seg], q: [f64; 2]) -> f64 {
        let d = lp
            .iter()
            .map(|s| plane::distance(s, q))
            .fold(f64::INFINITY, f64::min);
        if one_loop(lp.to_vec()).contains(q) {
            d
        } else {
            -d
        }
    }

    /// The blended prisms' boolean of primitives holds just the points the blends' definitions
    /// do: a chamfered top loop, the points at depth `s` below the top at least `d − s` inside the
    /// outline; a top loop rounded at the corner radius, the points within the ball's reach of
    /// the inset loop.
    #[test]
    fn blended_top_loops_hold_what_their_definitions_do() {
        let mut rng = Rng::new(11);
        let mut checked = 0;
        for k in 0..24 {
            let (base, f, want, _) = if k % 2 == 0 {
                chamfered_top_loop(&mut rng)
            } else {
                corner_radius_equals_round(&mut rng)
            };
            let Primitive::Extrude {
                profile, height: h, ..
            } = &base
            else {
                unreachable!()
            };
            if profile.loops.len() > 1 {
                continue;
            }
            let lp = &profile.loops[0];
            let size = f.size;
            let bx = oracle::bounds(&want).unwrap();
            for p in oracle::samples(bx, 3000) {
                let inside = depth(lp, [p[0], p[1]]);
                let below = h - p[2];
                let held = if f.act == Act::Chamfer {
                    inside >= 0.0 && below >= 0.0 && p[2] >= 0.0 && inside >= size - below
                } else {
                    let up = size - below;
                    let reach = (size * size - up * up).max(0.0).sqrt();
                    inside >= 0.0
                        && below >= 0.0
                        && p[2] >= 0.0
                        && (up <= 0.0 || inside - size >= -reach)
                };
                let margin = (inside - size).abs().min(below.abs()).min(inside.abs());
                if margin > 1e-6 {
                    assert_eq!(oracle::contains(&want, p), held, "{p:?} {f:?}");
                    checked += 1;
                }
            }
        }
        assert!(checked > 30000, "{checked}");
    }

    /// The octahedron |x| + |y| + |z| ≤ 10 at r = 2: its core is the octahedron of 10 − 2√3,
    /// whose edges total 12·√2·s and turn by acos(1/3) each.
    #[test]
    fn an_octahedrons_core_has_steiners_edge_sum() {
        let planes: Vec<(Vec3, f64)> = (0..8)
            .map(|k| {
                let n = [0, 1, 2].map(|m| if k & (1 << m) == 0 { 1.0 } else { -1.0 });
                (unit_3(n), 10.0 / 3f64.sqrt() - 2.0)
            })
            .collect();
        let core = Polytope::of(&planes);
        assert_eq!(core.corners.len(), 6);
        assert_eq!(core.faces.len(), 8);
        let s = 10.0 - 2.0 * 3f64.sqrt();
        let mut bend = 0.0;
        for (a, b, fa, fb) in core.edges() {
            let d = sub3(core.corners[a], core.corners[b]);
            bend += dot3(d, d).sqrt() * dot3(planes[fa].0, planes[fb].0).pacos() / 2.0;
        }
        let want = 12.0 * SQRT_2 * s * (1.0f64 / 3.0).pacos() / 2.0;
        assert!((bend - want).abs() < 1e-12, "{bend} {want}");
        let (v, _) = core.measure(&planes);
        assert!((v - 4.0 / 3.0 * s.ppowi(3)).abs() < 1e-11, "{v}");
    }

    /// A pocket's rim round holds just what its definition does: a point of the block outside
    /// the pocket is taken where it lies above the ball's centre, within `r` of the pocket in plan
    /// at `d`, and farther than `r` from the ball's centre curve, `(r − d)² + (z − z_c)² > r²`;
    /// whether the pocket's corners are rounded or sharp. Past a sharp corner `d` is the distance
    /// from the nearer side's line where the ball swings round the upright, and from the farther
    /// one's where the two runs are mitered: there a point is taken where both runs take it.
    #[test]
    fn a_pocket_rim_round_takes_what_its_definition_does() {
        let mut checked = 0;
        let both = |c| [(c, CornerOther::Miter), (c, CornerOther::Sweep)];
        for (case, corner) in (0..12).flat_map(both) {
            let mut rng = Rng::new(5);
            rng.at_case(case);
            let (_, want, e) = pocket_rim_over_corner_rounds_at(&mut rng, corner);
            let Some(steps) = &e.chain else {
                unreachable!()
            };
            let Some(Step::Act(rim)) = steps.last() else {
                unreachable!()
            };
            let rad = rim.size;
            let rho = match steps.first() {
                Some(Step::Act(f)) if steps.len() == 2 => f.size,
                _ => 0.0,
            };
            // The pocket's rounded square, from its rim edge's point.
            let lo = rim.points[0][1];
            let hi = 20.0 - lo;
            let pocket = rounded(&rect([lo, lo], [hi, hi]), &[rho; 4]);
            let bx = ([lo - 3.0, lo - 3.0, 10.0 - 3.0], [hi + 3.0, hi + 3.0, 10.0]);
            let mitered = rho == 0.0 && corner == CornerOther::Miter;
            for p in oracle::samples(bx, 4000) {
                let q = [p[0], p[1]];
                let d = if mitered {
                    // Outside the square, its farthest side's line.
                    [lo - q[0], q[0] - hi, lo - q[1], q[1] - hi]
                        .into_iter()
                        .fold(f64::NEG_INFINITY, f64::max)
                } else {
                    pocket
                        .iter()
                        .map(|s| plane::distance(s, q))
                        .fold(f64::INFINITY, f64::min)
                };
                if one_loop(pocket.clone()).contains(q) {
                    continue;
                }
                let zc = 10.0 - rad;
                let reach = ((rad - d).powi(2) + (p[2] - zc).powi(2)).sqrt();
                let taken = p[2] > zc && d < rad && reach > rad;
                let margin = (reach - rad)
                    .abs()
                    .min((d - rad).abs())
                    .min((p[2] - zc).abs());
                if margin > 1e-6 {
                    assert_eq!(oracle::contains(&want, p), !taken, "{p:?} {rho} {rad}");
                    checked += 1;
                }
            }
        }
        assert!(checked > 40000, "{checked}");
    }

    /// The length of a run of segments.
    fn length(lp: &[Seg]) -> f64 {
        lp.iter().map(Seg::length).sum()
    }

    /// A loop of lines and arcs, each line moved `d` to its left and each arc's radius changed to
    /// match: the loop's level line at distance `d` to its left, where its runs meet tangent.
    fn moved_left(lp: &[Seg], d: f64) -> Vec<Seg> {
        lp.iter()
            .map(|s| match *s {
                Seg::Line { a, b } => {
                    let l = (b[0] - a[0]).phypot(b[1] - a[1]);
                    let n = [-(b[1] - a[1]) / l * d, (b[0] - a[0]) / l * d];
                    Seg::Line {
                        a: [a[0] + n[0], a[1] + n[1]],
                        b: [b[0] + n[0], b[1] + n[1]],
                    }
                }
                Seg::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => Seg::Arc {
                    center,
                    radius: radius - d * sweep.signum(),
                    start,
                    sweep,
                },
                _ => unreachable!("a loop of lines and arcs"),
            })
            .collect()
    }

    /// A round of radius `r` over a band of plan whose level line at distance `d` from the edge
    /// is `level(d)` long: the band's plan area `∫ level`, and the round's area as a graph over it.
    /// The round rises `√(r² − (r − d)²)` across the band, so its element is
    /// `r/√(d(2r − d))·level(d)`; with `d = r(1 − cos θ)` that is `r·level` over a quarter turn.
    fn band_under_a_round(r: f64, level: impl Fn(f64) -> f64) -> (f64, f64) {
        let plan = crate::swept::integrate(&level, 0.0, r);
        let graph = crate::swept::integrate(|t| r * level(r * (1.0 - t.pcos())), 0.0, FRAC_PI_2);
        (plan, graph)
    }

    /// A pocket's rim round has the area of its faces taken another way: the top and the round
    /// together as a graph over the plan outside the pocket, integrated across the band by the
    /// length of the pocket's outward offsets, and the wall only below the round.
    #[test]
    fn a_pocket_rim_rounds_area_is_its_top_as_a_graph() {
        let mut seen = std::collections::BTreeSet::new();
        let both = |c| [(c, CornerOther::Miter), (c, CornerOther::Sweep)];
        for (case, corner) in (0..40).flat_map(both) {
            let mut rng = Rng::new(17);
            rng.at_case(case);
            let (base, _, e) = pocket_rim_over_corner_rounds_at(&mut rng, corner);
            let Some(steps) = &e.chain else {
                unreachable!()
            };
            let Some(Step::Act(rim)) = steps.last() else {
                unreachable!()
            };
            let rad = rim.size;
            let rho = match steps.first() {
                Some(Step::Act(f)) if steps.len() == 2 => f.size,
                _ => 0.0,
            };
            let Shape::Bool(Op::Difference, _, cut) = &base else {
                unreachable!()
            };
            let Shape::Prim(Primitive::Box { frame, .. }) = &**cut else {
                unreachable!()
            };
            let depth = 10.0 - frame.origin[2];
            let lo = rim.points[0][1];
            let square = rect([lo, lo], [20.0 - lo, 20.0 - lo]);
            let pocket = rounded(&square, &[rho; 4]);
            let (inside, round) = (one_loop(pocket.clone()).area(), length(&pocket));
            // Past a sharp corner the level lines meet square where the runs are mitered, and
            // round it on an arc where the ball swings.
            let mitered = rho == 0.0 && corner == CornerOther::Miter;
            let (plan, graph) = band_under_a_round(rad, |d| {
                let turn = if mitered { 0.0 } else { rho + d };
                length(&rounded(&inset(&square, -d), &[turn; 4]))
            });
            let want =
                400.0 + 800.0 + inside + round * (depth - rad) + (400.0 - inside) - plan + graph;
            let got = e.result_area.unwrap();
            assert!(
                (got - want).abs() < 1e-10 * want,
                "{got} {want} {rho} {rad}"
            );
            seen.insert((rho > 0.0, corner == CornerOther::Miter));
        }
        assert_eq!(seen.len(), 4);
    }

    /// Sharp chains' areas taken another way: the top and the round as a graph over the plan,
    /// integrated across the band by the length of the outline's offsets, which cross at a
    /// convex corner and, where the runs part, meet square when mitered and swing round on an arc
    /// when swept; the walls only below the round, and a foot's flush end faces as the
    /// spandrel's integral.
    #[test]
    fn sharp_chains_areas_are_their_tops_as_graphs() {
        let mut seen = std::collections::BTreeSet::new();
        let both = |c| [(c, CornerOther::Miter), (c, CornerOther::Sweep)];
        for (case, corner) in (0..40).flat_map(both) {
            let mut rng = Rng::new(19);
            rng.at_case(case);
            let (base, _, e) = sharp_chain_mixed_corners_at(&mut rng, corner);
            // The level lines' turn about a parting corner at offset `d`.
            let arc = |d: f64| if corner == CornerOther::Miter { 0.0 } else { d };
            let Some([Step::Act(f)]) = e.chain.as_deref() else {
                unreachable!()
            };
            let r = f.size;
            let got = e.result_area.unwrap();
            let (kind, want) = match &base {
                Shape::Prim(Primitive::Box { size, .. }) => {
                    let pts = rect([0.0, 0.0], [size[0], size[1]]);
                    let outline = plane::sharp(&pts);
                    let (a, l) = (one_loop(outline.clone()).area(), length(&outline));
                    let (plan, graph) =
                        band_under_a_round(r, |d| length(&rounded(&inset(&pts, d), &[0.0; 4])));
                    ("box", a + l * (size[2] - r) + a - plan + graph)
                }
                Shape::Prim(Primitive::Extrude {
                    profile, height, ..
                }) => {
                    let lp = &profile.loops[0];
                    let (Seg::Line { b: p, .. }, Seg::Line { b: q, .. }) = (&lp[0], &lp[1]) else {
                        unreachable!()
                    };
                    let (w, t) = (p[0], q[1]);
                    let pts = [[0.0, 0.0], [w, 0.0], [w, t], [t, t], [t, w], [0.0, w]];
                    let (a, l) = (profile.area(), profile.perimeter());
                    let (plan, graph) = band_under_a_round(r, |d| {
                        length(&rounded(
                            &inset(&pts, d),
                            &[0.0, 0.0, 0.0, arc(d), 0.0, 0.0],
                        ))
                    });
                    ("l", a + l * (height - r) + a - plan + graph)
                }
                Shape::Bool(op, block, other) => {
                    let (
                        Shape::Prim(Primitive::Box { size: bs, .. }),
                        Shape::Prim(Primitive::Box { frame, size }),
                    ) = (&**block, &**other)
                    else {
                        unreachable!()
                    };
                    let (w, h) = (bs[0], bs[2]);
                    let (lo, s) = (frame.origin[0], size[0]);
                    let square = rect([lo, lo], [lo + s, lo + s]);
                    if *op == Op::Difference {
                        let depth = h - frame.origin[2];
                        let (plan, graph) = band_under_a_round(r, |d| {
                            length(&rounded(&inset(&square, -d), &[arc(d); 4]))
                        });
                        let want =
                            w * w + 4.0 * w * h + s * s + 4.0 * s * (depth - r) + (w * w - s * s)
                                - plan
                                + graph;
                        ("pocket", want)
                    } else {
                        let hi = lo + s;
                        let (plan, graph) = band_under_a_round(r, |d| {
                            let round = Seg::Arc {
                                center: [hi, lo],
                                radius: d,
                                start: -FRAC_PI_2,
                                sweep: FRAC_PI_2,
                            };
                            let (end, turn) = if arc(d) > 0.0 {
                                (hi, round)
                            } else {
                                // On to where the two lines meet, and up.
                                let up = Seg::Line {
                                    a: [hi + d, lo - d],
                                    b: [hi + d, lo],
                                };
                                (hi + d, up)
                            };
                            length(&[
                                Seg::Line {
                                    a: [lo, lo - d],
                                    b: [end, lo - d],
                                },
                                turn,
                                Seg::Line {
                                    a: [hi + d, lo],
                                    b: [hi + d, hi],
                                },
                            ])
                        });
                        // The spandrel `r − √(d(2r − d))` high across the band, with
                        // `d = r(1 − cos θ)`.
                        let end = crate::swept::integrate(
                            |t| (r - r * t.psin()) * r * t.psin(),
                            0.0,
                            FRAC_PI_2,
                        );
                        let want = w * w
                            + 4.0 * w * h
                            + (w * w - s * s - plan)
                            + graph
                            + s * s
                            + 4.0 * s * size[2]
                            - 2.0 * s * r
                            + 2.0 * end;
                        ("foot", want)
                    }
                }
                _ => unreachable!(),
            };
            assert!((got - want).abs() < 1e-10 * want, "{kind}: {got} {want}");
            seen.insert((kind, corner == CornerOther::Miter));
        }
        assert_eq!(seen.len(), 8, "{seen:?}");
    }

    /// The rounded prisms' blended top loops have the area of their faces taken another way:
    /// the top and the blend as a graph over the plan, integrated across the band by the length
    /// of the outline's level lines, a round's by [`band_under_a_round`] and a chamfer's, at a
    /// slope of one, `√2` times the band's plan.
    #[test]
    fn blended_top_loops_areas_are_their_tops_as_graphs() {
        let mut rng = Rng::new(23);
        let mut plates = 0;
        for k in 0..48 {
            let (base, f, _, e) = if k % 2 == 0 {
                chamfered_top_loop(&mut rng)
            } else {
                corner_radius_equals_round(&mut rng)
            };
            let Primitive::Extrude {
                profile, height: h, ..
            } = &base
            else {
                unreachable!()
            };
            let size = f.size;
            let edge = profile.loops.last().unwrap();
            let level = |d: f64| length(&moved_left(edge, d));
            let (plan, top) = if f.act == Act::Chamfer {
                let plan = crate::swept::integrate(level, 0.0, size);
                (plan, SQRT_2 * plan)
            } else {
                band_under_a_round(size, level)
            };
            let a = profile.area();
            // The outer wall whole, the blended loop's wall to the blend.
            let walls = profile.perimeter() * h - length(edge) * size;
            let want = a + walls + a - plan + top;
            let got = e.result_area.unwrap();
            assert!((got - want).abs() < 1e-10 * want, "{k}: {got} {want}");
            plates += usize::from(profile.loops.len() == 2);
        }
        assert!(plates > 0);
    }

    /// The spheroid cap's meridian as conics against the cap's closed-form volume
    /// `πa²((c − h) − (c³ − h³)/(3c²))`, and the round's centre on a ball against the closed form
    /// `(√((R − r)² − (h + r)²), h + r)`.
    #[test]
    fn spheroid_caps_meet_their_closed_forms() {
        let mut rng = Rng::new(9);
        let mut seen = std::collections::BTreeSet::new();
        for i in 0..60 {
            rng.at_case(i / 2);
            let (base, feature, want, exact) = spheroid_cap_rim(&mut rng, i % 2 == 0);
            let Primitive::Revolve { profile, .. } = &base else {
                panic!("a turned cap");
            };
            let [Seg::Line { b, .. }, ..] = profile.loops[0][..] else {
                panic!("the flat first");
            };
            let a = b[0] / (3f64.sqrt() / 2.0);
            let c = 2.0 * b[1];
            let h = c / 2.0;
            let cap = PI * a * a * ((c - h) - (c.ppowi(3) - h.ppowi(3)) / (3.0 * c * c));
            assert!(
                (base.volume() - cap).abs() < 1e-12 * cap,
                "{} {cap}",
                base.volume()
            );
            let v = exact.result_volume.unwrap();
            assert!(v < cap && v > 0.7 * cap, "{v} {cap}");
            seen.insert(format!("{:?}", feature.act));
            if feature.act == Act::Fillet && (a - c).abs() < 1e-12 {
                let Shape::Prim(Primitive::Revolve { profile, .. }) = want else {
                    panic!("a turned result");
                };
                let Seg::Arc { center, radius, .. } = profile.loops[0][1] else {
                    panic!("the round second");
                };
                let x = ((a - radius).ppowi(2) - (h + radius).ppowi(2)).sqrt();
                assert!((center[0] - x).abs() < 1e-12 && (center[1] - h - radius).abs() < 1e-12);
            }
        }
        assert_eq!(seen.len(), 3, "{seen:?}");
    }

    /// The area the arc of radius `r` about `c`, from the angle `a0` through `w`, sweeps turned
    /// about the axis, by Pappus from its centroid, `r·sin(w/2)/(w/2)` from the centre along the
    /// bisector.
    fn arc_turned(c: [f64; 2], r: f64, a0: f64, w: f64) -> f64 {
        let (m, half) = (a0 + w / 2.0, w.abs() / 2.0);
        TAU * r * w.abs() * (c[0] + r * half.sin() / half * m.cos())
    }

    /// The side of the frustum the segment `p`–`q` sweeps turned about the axis.
    fn cone_side(p: [f64; 2], q: [f64; 2]) -> f64 {
        PI * (p[0] + q[0]) * (q[0] - p[0]).hypot(q[1] - p[1])
    }

    /// A turned rim's result area face by face, from the base's sphere or tube and the act alone:
    /// the flat out to the blend, the tube's inner wall, the curved face from the blend's contact
    /// up, and the blend: a round's torus about `(ρ' + √((ρ − r)² − r²), r)`, its contact on the
    /// curved face on the line from the tube's centre through it, or a chamfer's cone from the
    /// distance `d1` in along the flat to the chord `d2` up the curved face.
    #[test]
    fn turned_rims_state_their_face_by_face_area() {
        let mut rng = Rng::new(21);
        let mut seen = std::collections::BTreeSet::new();
        for i in 0..60 {
            rng.at_case(i / 2);
            let (base, feature, _, exact) = turned_rim(&mut rng, i % 2 == 0);
            let Primitive::Revolve { profile, .. } = &base else {
                panic!("a turned part");
            };
            let Seg::Line { a, b } = profile.loops[0][0] else {
                panic!("the flat first");
            };
            // The tube's centre `m` out (none for a hemisphere) and its radius.
            let (m, rho) = (a[0], b[0] - a[0]);
            let size = feature.size;
            let (flat_to, beta, blend) = match feature.act {
                Act::Fillet => {
                    let c = [m + ((rho - size).powi(2) - size * size).sqrt(), size];
                    let beta = size.atan2(c[0] - m);
                    (
                        c[0],
                        beta,
                        arc_turned(c, size, -FRAC_PI_2, beta + FRAC_PI_2),
                    )
                }
                _ => {
                    let d2 = feature.radii.first().copied().unwrap_or(size);
                    let beta = 2.0 * (d2 / (2.0 * rho)).asin();
                    let x = m + rho - size;
                    let q = [m + rho * beta.cos(), rho * beta.sin()];
                    (x, beta, cone_side([x, 0.0], q))
                }
            };
            let area = PI * (flat_to * flat_to - m * m)
                + TAU * m * rho
                + arc_turned([m, 0.0], rho, beta, FRAC_PI_2 - beta)
                + blend;
            let got = exact.result_area.unwrap();
            assert!((got - area).abs() < 1e-12 * area, "{got} {area}");
            seen.insert((m > 0.0, format!("{:?}", feature.act)));
        }
        assert_eq!(seen.len(), 6, "{seen:?}");
    }

    /// A spheroid cap's result area face by face: the flat disc, the round's torus by Pappus from
    /// its arc's centroid or the chamfer's cone, and the spheroid's zone from the contact up in
    /// closed form, `2πa∫√(c² + (a² − c²)u²) du` over `u = sin θ`. The contact is checked to be
    /// where the round's ball touches the spheroid, or the chord `d2` from the rim.
    #[test]
    fn spheroid_cap_rims_state_their_face_by_face_area() {
        // ∫ √(c² + k·u²) du.
        let zone = |k: f64, c: f64, u: f64| {
            let root = (c * c + k * u * u).sqrt();
            let s = k.abs().sqrt();
            let tail = if k > 0.0 {
                c * c / (2.0 * s) * (s * u / c).asinh()
            } else if k < 0.0 {
                c * c / (2.0 * s) * (s * u / c).asin()
            } else {
                c * u / 2.0
            };
            u / 2.0 * root + tail
        };
        let mut rng = Rng::new(23);
        let mut seen = std::collections::BTreeSet::new();
        for i in 0..60 {
            rng.at_case(i / 2);
            let (base, feature, want, exact) = spheroid_cap_rim(&mut rng, i % 2 == 0);
            let (
                Primitive::Revolve { profile: was, .. },
                Shape::Prim(Primitive::Revolve { profile, .. }),
            ) = (&base, &want)
            else {
                panic!("turned caps");
            };
            let Seg::Line { b: rim, .. } = was.loops[0][0] else {
                panic!("the flat first");
            };
            let (a, c) = (rim[0] / (3f64.sqrt() / 2.0), 2.0 * rim[1]);
            let h = c / 2.0;
            let lp = &profile.loops[0];
            let Seg::Line { b: inner, .. } = lp[0] else {
                panic!("the flat first");
            };
            let Seg::Conic { a: p, .. } = lp[2] else {
                panic!("the spheroid third");
            };
            assert!(((p[0] / a).powi(2) + (p[1] / c).powi(2) - 1.0).abs() < 1e-13);
            let blend = match lp[1] {
                Seg::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => {
                    assert!((center[1] - h - radius).abs() < 1e-12);
                    assert!((inner[0] - center[0]).abs() < 1e-12);
                    // The ball touches the spheroid along its normal there.
                    let n = [p[0] / (a * a), p[1] / (c * c)];
                    let off = [p[0] - center[0], p[1] - center[1]];
                    assert!((off[0].hypot(off[1]) - radius).abs() < 1e-12);
                    assert!((off[0] * n[1] - off[1] * n[0]).abs() < 1e-12 * n[0].hypot(n[1]));
                    arc_turned(center, radius, start, sweep)
                }
                Seg::Line { a: q0, b: q1 } => {
                    let d2 = feature.radii.first().copied().unwrap_or(feature.size);
                    assert!((rim[0] - q0[0] - feature.size).abs() < 1e-12);
                    assert!(((q1[0] - rim[0]).hypot(q1[1] - rim[1]) - d2).abs() < 1e-12);
                    cone_side(q0, q1)
                }
                _ => panic!("a round or a cut second"),
            };
            let k = a * a - c * c;
            let cap = TAU * a * (zone(k, c, 1.0) - zone(k, c, p[1] / c));
            let area = PI * inner[0] * inner[0] + blend + cap;
            let got = exact.result_area.unwrap();
            assert!((got - area).abs() < 1e-11 * area, "{got} {area}");
            seen.insert((a.to_bits(), c.to_bits(), format!("{:?}", feature.act)));
        }
        assert_eq!(seen.len(), 9, "{seen:?}");
    }

    /// Simpson's rule on `n` panels (even) of `f` over `[a, b]`.
    fn simpson(f: impl Fn(f64) -> f64, a: f64, b: f64, n: usize) -> f64 {
        let w = (b - a) / n as f64;
        let mut s = f(a) + f(b);
        for i in 1..n {
            s += f(a + w * i as f64) * if i % 2 == 1 { 4.0 } else { 2.0 };
        }
        s * w / 3.0
    }

    /// The corner an inside ride takes, `∫ (h − √(r² − (r − u)²)) du` over the depth `u` under the
    /// top, and its first moment about the axis for a boss of radius `boss`, with
    /// `u = r(1 − cos θ)` so the root is `r sin θ`, smooth to the edge.
    fn inside_corner(r: f64, g: f64, boss: f64) -> (f64, f64) {
        let reach = g.min(r);
        let h = (r * r - (r - reach).powi(2)).sqrt();
        let end = ((r - reach) / r).acos();
        let area = simpson(|t| (h - r * t.sin()) * r * t.sin(), 0.0, end, 4000);
        // Across the strip `x` in from the front runs from 0 to `w`, at radius `boss − x`.
        let moment = simpson(
            |t| {
                let w = h - r * t.sin();
                (boss * w - w * w / 2.0) * r * t.sin()
            },
            0.0,
            end,
            4000,
        );
        (area, moment)
    }

    /// The inside ride's corner is the outside ride's section, by the integral across its depth,
    /// and the issue's worked figures hold for it, r = 3 and g = 2; every draw's volume and area
    /// meet the slab and block less the corner, face by face.
    #[test]
    fn an_inside_ride_takes_the_ridden_section() {
        let (kept, _, _) = ridden(3.0, 2.0);
        let (corner, _) = inside_corner(3.0, 2.0, 0.0);
        assert!((kept - corner).abs() < 1e-12, "{kept} {corner}");
        let mut rng = Rng::new(31);
        let mut seen = std::collections::BTreeSet::new();
        for case in 0..40 {
            rng.at_case(case);
            let (_, _, exact) = rides_a_rim_inside(&mut rng);
            let Some(Step::Act(act)) = exact.chain.as_ref().and_then(|c| c.first()) else {
                panic!("one round");
            };
            let (rad, top) = (act.size, act.points[0][2]);
            let g = top - 6.0;
            let (s, _) = inside_corner(rad, g, 0.0);
            let v = exact.result_volume.unwrap();
            assert!((v - (2160.0 + 160.0 * g - 20.0 * s)).abs() < 1e-10, "{v}");
            let reach = g.min(rad);
            let h = (rad * rad - (rad - reach).powi(2)).sqrt();
            // Faces: the slab's bottom 360, its ends 2·72 and long sides 2·180, its top 360 less
            // the block's foot 160; the block's top less `h`, its front less `reach`, its back,
            // its ends less the corner each; the round's strip, its arc `r·acos((r − reach)/r)`.
            let slab = 360.0 + 2.0 * 72.0 + 2.0 * 180.0 + (360.0 - 160.0);
            let block = 20.0 * (8.0 - h) + 20.0 * (g - reach) + 20.0 * g + 2.0 * (8.0 * g - s);
            let round = 20.0 * rad * ((rad - reach) / rad).acos();
            let a = exact.result_area.unwrap();
            assert!((a - (slab + block + round)).abs() < 1e-10, "{a}");
            seen.insert((g < rad, exact.at_limit.is_some()));
        }
        assert_eq!(seen.len(), 4, "{seen:?}");
    }

    /// The turned inside ride's meridian turned by Pappus against the disc and boss less the corner
    /// by its first moment, and its area face by face.
    #[test]
    fn a_turned_inside_ride_states_its_volume_and_area() {
        let mut rng = Rng::new(37);
        let mut seen = std::collections::BTreeSet::new();
        for case in 0..40 {
            rng.at_case(case);
            let (base, feature, _, exact) = rides_a_rim_inside_turned(&mut rng);
            let Primitive::Revolve { profile, .. } = &base else {
                panic!("a turned part");
            };
            let lp = &profile.loops[0];
            let (Seg::Line { b: edge, .. }, Seg::Line { b: foot, .. }) = (&lp[1], &lp[3]) else {
                panic!("a sharp meridian");
            };
            let (disc, boss, rad) = (edge[0], foot[0], feature.size);
            let g = foot[1] - 6.0;
            let (_, moment) = inside_corner(rad, g, boss);
            let want = revolved(ridden_inside_meridian(disc, boss, g, rad));
            let v = PI * disc * disc * 6.0 + PI * boss * boss * g - TAU * moment;
            assert!(
                (want.volume() - v).abs() < 1e-9 * v,
                "{} {v}",
                want.volume()
            );
            let reach = g.min(rad);
            let h = (rad * rad - (rad - reach).powi(2)).sqrt();
            let centre = [boss - h, 6.0 + g - rad];
            let from = (rad - reach).atan2(h);
            let area = PI * disc * disc
                + TAU * disc * 6.0
                + PI * (disc * disc - boss * boss)
                + TAU * boss * (g - reach)
                + arc_turned(centre, rad, from, FRAC_PI_2 - from)
                + PI * (boss - h).powi(2);
            let got = exact.result_area.unwrap();
            assert!((got - area).abs() < 1e-12 * area, "{got} {area}");
            seen.insert((g < rad, exact.at_limit.is_some()));
        }
        assert_eq!(seen.len(), 4, "{seen:?}");
    }

    /// The turned ride's result area face by face from [`ridden`]'s reach and height: the disc's
    /// foot, side and top ring out from the round's foot, the round's torus by Pappus from its
    /// arc's centroid, the boss's wall above the round and its top.
    #[test]
    fn a_turned_ride_states_its_face_by_face_area() {
        let mut rng = Rng::new(25);
        let mut seen = std::collections::BTreeSet::new();
        for case in 0..40 {
            rng.at_case(case);
            let (base, feature, _, exact) = rides_a_rim_turned(&mut rng);
            let Primitive::Revolve { profile, .. } = &base else {
                panic!("a turned part");
            };
            let lp = &profile.loops[0];
            let (Seg::Line { b: edge, .. }, Seg::Line { b: foot, .. }) = (&lp[1], &lp[2]) else {
                panic!("a sharp meridian");
            };
            let (disc, boss, rad) = (edge[0], foot[0], feature.size);
            let g = (disc - boss).min(rad);
            let rise = (rad * rad - (rad - g).powi(2)).sqrt();
            let centre = [boss + rad, 4.0 + rise];
            let from = (-rise).atan2(g - rad);
            let round = arc_turned(centre, rad, from, -(from + PI));
            let area = PI * disc * disc
                + TAU * disc * 4.0
                + PI * (disc * disc - (boss + g).powi(2))
                + round
                + TAU * boss * (6.0 - rise)
                + PI * boss * boss;
            let got = exact.result_area.unwrap();
            assert!((got - area).abs() < 1e-12 * area, "{got} {area}");
            seen.insert(disc - boss < rad);
        }
        assert_eq!(seen.len(), 2, "{seen:?}");
    }

    /// The rim after a concave round, in two calls and at once, against its area summed slice by
    /// slice: below the rim's round the walls stand whole; at the angle φ up the round each wall
    /// along the chain stands `e = r(1 − cos φ)` in, the end faces lose `e`, and the round's own
    /// strip runs the chain's offset length, `2(w − t − ρ) + (π/2)(ρ + e)`, by `r dφ`.
    #[test]
    fn rims_after_a_concave_round_state_their_sliced_area() {
        let sliced = |base: &Shape, rho: f64, r: f64| {
            let Shape::Prim(Primitive::Extrude {
                profile, height: h, ..
            }) = base
            else {
                panic!("an L prism");
            };
            let (Seg::Line { b: wt, .. }, Seg::Line { b: tt, .. }) =
                (&profile.loops[0][1], &profile.loops[0][2])
            else {
                panic!("a sharp outline");
            };
            let (w, t, h) = (wt[0], tt[0], *h);
            assert_eq!(*tt, [t, t]);
            let outline = 2.0 * w * t - t * t + (1.0 - FRAC_PI_4) * rho * rho;
            let rim = 4.0 * w - 2.0 * rho + FRAC_PI_2 * rho;
            let runs = 2.0 * (w - t - rho);
            let eaten = |p: f64| r - r * p.cos();
            let top = |e: f64| outline - e * runs - FRAC_PI_4 * ((rho + e).powi(2) - rho * rho);
            let walls = (h - r) * rim
                + crate::swept::integrate(
                    |p| (rim - runs - FRAC_PI_2 * rho - 2.0 * eaten(p)) * r * p.cos(),
                    0.0,
                    FRAC_PI_2,
                );
            let round = crate::swept::integrate(
                |p| (runs + FRAC_PI_2 * (rho + eaten(p))) * r,
                0.0,
                FRAC_PI_2,
            );
            outline + top(r) + walls + round
        };
        let mut rng = Rng::new(27);
        let mut kinds = std::collections::BTreeSet::new();
        for case in 0..12 {
            rng.at_case(case);
            let (base, _, exact) = rim_after_a_concave_round(&mut rng);
            let Some(chain) = &exact.chain else {
                panic!("a chain");
            };
            let [Step::Act(upright), Step::Act(rim)] = &chain[..] else {
                panic!("two rounds");
            };
            let area = sliced(&base, upright.size, rim.size);
            let got = exact.result_area.unwrap();
            assert!((got - area).abs() < 1e-11 * area, "{got} {area}");
            kinds.insert(upright.size == rim.size);
        }
        assert_eq!(kinds.len(), 2, "{kinds:?}");
        for case in 0..4 {
            rng.at_case(case);
            let (base, feature, _, exact) = rim_after_a_concave_round_at_once(&mut rng);
            let area = sliced(&base.into(), feature.size, feature.size);
            let got = exact.result_area.unwrap();
            assert!((got - area).abs() < 1e-11 * area, "{got} {area}");
        }
    }
}
