//! Operations that reach partway into something already there: a round or a bevel that takes part of
//! a hole's mouth, a face moved into a hole or along a curved neighbour, a tray shelled round an
//! inside corner, a post that fills a corner round, and a bore cut again through what closed it.

use super::robust::gauss;
use super::rolling::{blend, top_edge_taken};
use super::*;
use crate::portable::Portable;

/// The plan of an L: `w × d` less the corner past `(b, a)`, counter-clockwise, its sides moved in by
/// `t`. The fourth corner is the concave one.
fn l_plan([w, d, a, b]: [f64; 4], t: f64) -> [[f64; 2]; 6] {
    [
        [t, t],
        [w - t, t],
        [w - t, a - t],
        [b - t, a - t],
        [b - t, d - t],
        [t, d - t],
    ]
}

/// A prism from `z` to `top` on a loop of lines and arcs, its bottom rim rounded by `r`, or sharp
/// where `r` is zero: its shape, its volume, and the area of its walls, its floor and its round.
///
/// The round takes the spandrel `S = r²(1 − π/4)` along each line. Round an arc of radius `R` and
/// angle `φ` it takes the spandrel turned, `φ(R·S ∓ c/2)` with `c = r³(5/3 − π/2)`, and leaves the
/// quarter circle turned, `φ((R ∓ r)·πr/2 ± r²)`: the upper signs for a convex arc, the lower for a
/// concave one. The floor is the loop's region moved in by `r`, `A − rL + πr²`.
fn floor_rounded(lp: &[Seg], z: f64, top: f64, r: f64) -> (Shape, f64, [f64; 3]) {
    let profile = Profile {
        loops: vec![lp.to_vec()],
    };
    let (a, l) = (profile.area(), profile.perimeter());
    let mut shape: Shape = Primitive::Extrude {
        frame: Frame::at([0.0, 0.0, z]),
        profile,
        height: top - z,
    }
    .into();
    let walls = l * (top - z - r);
    if r == 0.0 {
        return (shape, a * (top - z), [walls, a, 0.0]);
    }
    let (s, c) = (
        r * r * (1.0 - FRAC_PI_4),
        r.ppowi(3) * (5.0 / 3.0 - FRAC_PI_2),
    );
    let (mut gone, mut round) = (0.0, 0.0);
    for seg in lp {
        let piece: Shape = match *seg {
            Seg::Line { a, b } => {
                let len = (b[0] - a[0]).phypot(b[1] - a[1]);
                let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
                let n = [-u[1] * r, u[0] * r];
                gone += s * len;
                round += FRAC_PI_2 * r * len;
                let strip = Primitive::Box {
                    frame: Frame {
                        origin: [a[0], a[1], z],
                        x: [u[0], u[1], 0.0],
                        y: [-u[1], u[0], 0.0],
                        z: [0.0, 0.0, 1.0],
                    },
                    size: [len, r, r],
                };
                let ball = rod(
                    [a[0] + n[0] - u[0], a[1] + n[1] - u[1], z + r],
                    [b[0] + n[0] + u[0], b[1] + n[1] + u[1], z + r],
                    r,
                );
                Shape::bool(Op::Difference, strip, ball)
            }
            Seg::Arc {
                center,
                radius: big,
                start,
                sweep,
            } => {
                // The solid lies inside a convex arc and outside a concave one.
                let side = sweep.signum();
                let m = big - side * r;
                let phi = sweep.abs();
                gone += phi * (big * s - side * c / 2.0);
                round += phi * (m * FRAC_PI_2 * r + side * r * r);
                let from = if side > 0.0 { start } else { start + sweep };
                let (cs, sn) = (from.pcos(), from.psin());
                let arc = |start: f64, sweep: f64| Seg::Arc {
                    center: [m, r],
                    radius: r,
                    start,
                    sweep,
                };
                let line = |a: [f64; 2], b: [f64; 2]| Seg::Line { a, b };
                let spandrel = if side > 0.0 {
                    vec![
                        line([m, 0.0], [big, 0.0]),
                        line([big, 0.0], [big, r]),
                        arc(0.0, -FRAC_PI_2),
                    ]
                } else {
                    vec![
                        line([big, 0.0], [m, 0.0]),
                        arc(-FRAC_PI_2, -FRAC_PI_2),
                        line([big, r], [big, 0.0]),
                    ]
                };
                Primitive::Revolve {
                    frame: Frame {
                        origin: [center[0], center[1], z],
                        x: [cs, sn, 0.0],
                        y: [-sn, cs, 0.0],
                        z: [0.0, 0.0, 1.0],
                    },
                    profile: Profile {
                        loops: vec![spandrel],
                    },
                    angle: phi,
                }
                .into()
            }
            _ => unreachable!("a loop of lines and arcs"),
        };
        shape = Shape::bool(Op::Difference, shape, piece);
    }
    let floor = a - r * l + PI * r * r;
    (shape, a * (top - z) - gone, [walls, floor, round])
}

/// An L-shaped prism, its five convex uprights and its concave one rounded, shelled open at its top:
/// moving the walls in by `t` takes each convex round from `R` to `R − t` and the concave one from
/// `q` to `q + t`. Every other case rounds the bottom rim by `r` first, naming one edge of its
/// tangent chain, so the shell also carries that round, `r − t` inside, round convex corners where
/// the ball's path, `R − r`, is tighter than the ball, and round the concave one.
pub(super) fn shell_round_an_inside_corner(r: &mut Rng) -> Drawn {
    let t = r.range(1.0, 2.0);
    let rim = t + r.range(1.0, 2.0);
    let big = rim * r.range(1.15, 1.45);
    let q = r.range(3.0, 6.0);
    let arm = |r: &mut Rng| 2.0 * big + r.range(4.0, 8.0);
    let (a, b) = (arm(r), arm(r));
    let (w, d) = (
        b + q + big + r.range(6.0, 14.0),
        a + q + big + r.range(6.0, 14.0),
    );
    let h = rim + r.range(8.0, 16.0);
    let size = [w, d, a, b];
    let rim = if r.turn(2) == 0 { 0.0 } else { rim };
    let lp = |t: f64| {
        let o = big - t;
        rounded(&l_plan(size, t), &[o, o, o, q + t, o, o])
    };
    let (outer, inner) = (lp(0.0), lp(t));
    let region = |lp: &Vec<Seg>| {
        Profile {
            loops: vec![lp.clone()],
        }
        .area()
    };
    let (solid, v, faces) = floor_rounded(&outer, 0.0, h, rim);
    let (_, hollow, inside) = floor_rounded(&inner, t, h, (rim - t).max(0.0));
    // The cavity drawn runs on past the open top, which the result's area and volume do not count.
    let (cavity, ..) = floor_rounded(&inner, t, h + 1.0, (rim - t).max(0.0));
    let mut steps = Vec::new();
    if rim > 0.0 {
        let on = [w / 2.0, 0.0, 0.0];
        steps.push(Step::Act(blend(Act::Fillet, vec![on], rim, vec![])));
    }
    let open = [b / 2.0, a / 2.0, h];
    steps.push(Step::Act(face_act(Act::Shell, vec![open], t, None)));
    let exact = Exact {
        result_volume: Some(v - hollow),
        result_area: Some(
            faces.iter().chain(&inside).sum::<f64>() + region(&outer) - region(&inner),
        ),
        chain: Some(steps),
        variant: Some("modify/shell-round-an-inside-corner"),
        ..Default::default()
    };
    let base = prism_xy(
        Profile {
            loops: vec![outer.clone()],
        },
        h,
    );
    (
        base.into(),
        Shape::bool(Op::Difference, solid, cavity),
        exact,
    )
}

/// The motion up z by `dz`, or along x by `dx`.
fn shift(dx: f64, dz: f64) -> Option<[[f64; 4]; 3]> {
    Some([
        [1.0, 0.0, 0.0, dx],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, dz],
    ])
}

/// A block with a round hole through it, its end face moved back until it cuts the hole, past the
/// hole's axis or short of it in turn: the hole becomes an open notch and the end two faces. The
/// moved plane met no part of the hole before. Of the hole's disc, the part short of the plane is
/// lost, `ρ²(π − α + sin α·cos α)`, with `cos α` how far past the axis the plane stands in radii.
pub(super) fn move_a_face_into_a_hole(r: &mut Rng) -> FeatureDraw {
    let rho = r.range(3.0, 6.0);
    let (d, h) = (2.0 * rho + r.range(4.0, 10.0), r.range(5.0, 12.0));
    let cx = rho + r.range(4.0, 12.0);
    let w = cx + rho + r.range(3.0, 10.0);
    let cy = d / 2.0 + r.range(-1.0, 1.0);
    let off = r.range(0.2, 0.8) * if r.turn(2) == 0 { 1.0 } else { -1.0 };
    let to = cx + off * rho;
    let alpha = off.pacos();
    let mut plan = polygon(&[[0.0, 0.0], [w, 0.0], [w, d], [0.0, d]]);
    plan.loops.push(circle([cx, cy], rho, false));
    let lost = rho * rho * (PI - alpha + alpha.psin() * off);
    let mouth = 2.0 * rho * alpha.psin();
    let hole = Primitive::Cylinder {
        frame: Frame::at([cx, cy, -1.0]),
        radius: rho,
        height: h + 2.0,
    };
    let exact = Exact {
        result_volume: Some(h * (to * d - lost)),
        result_area: Some(
            2.0 * (to * d - lost) + h * (2.0 * to + 2.0 * d - mouth) + h * 2.0 * rho * (PI - alpha),
        ),
        variant: Some("modify/move-a-face-into-a-hole"),
        ..Default::default()
    };
    (
        prism_xy(plan, h),
        face_act(
            Act::MoveFaces,
            vec![[w, d / 2.0, h / 2.0]],
            0.0,
            shift(to - w, 0.0),
        ),
        Shape::bool(Op::Difference, axis_box([0.0; 3], [to, d, h]), hole),
        exact,
    )
}

/// The flat of a turned part moved along its axis, so that its one curved neighbour runs on along
/// its own surface, or is trimmed: a ring's tube cut flat, the flat moved out and then in, and
/// a ball cut flat and a cone's base, each moved out and in alternately. Where the tube or the ball
/// runs on past its equator, it narrows again.
pub(super) fn move_a_flat_on_a_curved_neighbour(r: &mut Rng) -> FeatureDraw {
    let [kind, inward] = r.turns([4, 2]);
    let line = |a: [f64; 2], b: [f64; 2]| Seg::Line { a, b };
    let turned = |lp: Vec<Seg>| Primitive::Revolve {
        frame: Frame::at([0.0; 3]),
        profile: Profile { loops: vec![lp] },
        angle: TAU,
    };
    // The circle of radius `rad` about (m, 0) above the height z, closed along the flat.
    let above = |m: f64, rad: f64, z: f64| {
        let lo = (z / rad).pasin();
        let x = rad * lo.pcos();
        if m > 0.0 {
            turned(vec![
                Seg::Arc {
                    center: [m, 0.0],
                    radius: rad,
                    start: lo,
                    sweep: PI - 2.0 * lo,
                },
                line([m - x, z], [m + x, z]),
            ])
        } else {
            turned(vec![
                Seg::Arc {
                    center: [0.0, 0.0],
                    radius: rad,
                    start: lo,
                    sweep: FRAC_PI_2 - lo,
                },
                line([0.0, rad], [0.0, z]),
                line([0.0, z], [x, z]),
            ])
        }
    };
    let (base, want, on, dz) = match kind {
        3 => {
            let (bottom, slope, h) = (r.range(5.0, 9.0), r.range(0.2, 0.5), r.range(5.0, 9.0));
            let dz = r.range(1.0, 3.0) * if inward == 1 { 1.0 } else { -1.0 };
            let cone = |z: f64| Primitive::Cone {
                frame: Frame::at([0.0, 0.0, z]),
                bottom: bottom - slope * z,
                top: bottom - slope * h,
                height: h - z,
            };
            (cone(0.0), cone(dz), [0.5 * bottom, 0.0], dz)
        }
        _ => {
            let rad = r.range(3.0, 6.0);
            let m = if kind == 2 {
                0.0
            } else {
                rad * r.range(1.5, 2.5)
            };
            // The ring's flat moves out across its equator, then in; the ball's alternately.
            let out = if kind == 2 { inward == 0 } else { kind == 0 };
            let (hi, lo) = (r.range(0.0, 0.4) * rad, -r.range(0.2, 0.7) * rad);
            let (from, to) = if out { (hi, lo) } else { (lo, hi) };
            // The ring stands at its tube's middle, the ball between its axis and its rim.
            let on = if kind == 2 { 0.4 * rad } else { m };
            (
                above(m, rad, from),
                above(m, rad, to),
                [on, from],
                to - from,
            )
        }
    };
    let at = [on[0] * 1f64.pcos(), on[0] * 1f64.psin(), on[1]];
    let exact = Exact {
        variant: Some("modify/move-a-flat-on-a-curved-neighbour"),
        ..Default::default()
    };
    (
        base,
        face_act(Act::MoveFaces, vec![at], 0.0, shift(0.0, dz)),
        want.into(),
        exact,
    )
}

/// A 40 × 30 × 20 box's top edge along x at y = 0, filleted by `s` or chamfered by `s`, beside an
/// upright hole, square or round in turn, whose mouth the line the blend leaves the top along
/// crosses. The blend runs straight on and takes the near part of the mouth, so the hole's wall
/// rises to the top on its far side and to the blend on its near side: the box blended as if it had
/// no hole, less the hole. The hole stays clear of the box's side.
///
/// With `g(y)` how far the blend lies below the top, the hole takes `∫∫ (h − g)` of the blended
/// box's volume, and `∫∫ √(1 + g′²)` of its upper faces, and adds `∮ (h − g)` of wall.
///
/// A fillet's ball is inside the solid and cannot ride the mouth's convex rim, so the fillet runs
/// straight on. A chamfer's line leaves the top face along part of the edge there, which a kernel
/// may refuse or cut as if the face ran on.
pub(super) fn across_part_of_a_holes_mouth(r: &mut Rng, fillet: bool) -> Drawn {
    let (act, s, variant) = if fillet {
        (
            Act::Fillet,
            r.range(5.0, 8.0),
            "fillets/across-part-of-a-holes-mouth",
        )
    } else {
        (
            Act::Chamfer,
            r.range(4.0, 7.0),
            "chamfers/across-part-of-a-holes-mouth",
        )
    };
    let (l, w, h) = (40.0, 30.0, 20.0);
    let near = s * r.range(0.25, 0.75);
    // At least a millimetre of the mouth lies past the blend.
    let half = r.range(2.5, 5.0).max((s - near) / 2.0 + 0.5);
    let (cx, cy) = (r.range(12.0, 28.0), near + half);
    let below = |y: f64| {
        if fillet {
            s - (s * s - (s - y).ppowi(2)).sqrt()
        } else {
            s - y
        }
    };
    let slope = |y: f64| {
        if fillet {
            s / (s * s - (s - y).ppowi(2)).sqrt()
        } else {
            std::f64::consts::SQRT_2
        }
    };
    let square = r.turn(2) == 0;
    let mut plan = polygon(&[[0.0, 0.0], [l, 0.0], [l, w], [0.0, w]]);
    // The mouth's area and rim, and over its near part ∫∫ g, ∫∫ (√(1 + g′²) − 1) and ∮ g.
    let (hole, mouth, rim, deep, more, low) = if square {
        let (x0, x1, y1) = (cx - half, cx + half, near + 2.0 * half);
        plan.loops.push(
            polygon(&[[x0, near], [x0, y1], [x1, y1], [x1, near]])
                .loops
                .remove(0),
        );
        let along = |g: &dyn Fn(f64) -> f64| gauss(near, s, 16, |y, k| k * g(y));
        let depth = along(&below);
        (
            axis_box([x0, near, -1.0], [x1, y1, h + 1.0]),
            4.0 * half * half,
            8.0 * half,
            2.0 * half * depth,
            2.0 * half * along(&|y| slope(y) - 1.0),
            2.0 * half * below(near) + 2.0 * depth,
        )
    } else {
        plan.loops.push(circle([cx, cy], half, false));
        // y = cy − ρ·cos θ, where the chord is 2ρ·sin θ and the two sides run 2ρ dθ.
        let to = ((cy - s) / half).clamp(-1.0, 1.0).pacos();
        let y = |q: f64| cy - half * q.pcos();
        let over = |g: &dyn Fn(f64) -> f64| {
            gauss(0.0, to, 16, |q, k| {
                k * 2.0 * (half * q.psin()).ppowi(2) * g(y(q))
            })
        };
        (
            Primitive::Cylinder {
                frame: Frame::at([cx, cy, -1.0]),
                radius: half,
                height: h + 2.0,
            },
            PI * half * half,
            TAU * half,
            over(&below),
            over(&|y| slope(y) - 1.0),
            gauss(0.0, to, 16, |q, k| k * 2.0 * half * below(y(q))),
        )
    };
    let (blended, volume, area) = top_edge_taken(act, s);
    let point = [r.range(5.0, 35.0), 0.0, h];
    let exact = Exact {
        result_volume: Some(volume - (mouth * h - deep)),
        result_area: Some(area - 2.0 * mouth - more + rim * h - low),
        chain: Some(vec![Step::Act(blend(act, vec![point], s, vec![]))]),
        variant: Some(variant),
        at_limit: (!fillet).then_some(AtLimit::Formed),
        ..Default::default()
    };
    (
        prism_xy(plan, h).into(),
        Shape::bool(Op::Difference, blended, hole),
        exact,
    )
}

/// An open tray with rounded uprights and a post on the axis of one of its cavity's corner rounds,
/// of the round's own radius `ρ`: a quarter of the post's side lies on the round and leaves both
/// walls along a line where they are tangent. The post stands on the floor, sharing no volume with
/// the tray, or is sunk partway into it; and it stops below the rim, at it or above it.
pub(super) fn post_in_a_corner_round(r: &mut Rng) -> Drawn {
    let [sunk, top] = r.turns([2, 3]);
    let t = r.range(1.5, 3.0);
    let rho = r.range(2.0, 5.0);
    let (w, d) = (
        2.0 * (t + rho) + r.range(12.0, 30.0),
        2.0 * (t + rho) + r.range(8.0, 20.0),
    );
    let h = t + r.range(10.0, 20.0);
    let plan = |t: f64, c: f64| Profile {
        loops: vec![rounded(
            &[[t, t], [w - t, t], [w - t, d - t], [t, d - t]],
            &[c; 4],
        )],
    };
    let cavity = Primitive::Extrude {
        frame: Frame::at([0.0, 0.0, t]),
        profile: plan(t, rho),
        height: h,
    };
    let tray = Shape::bool(Op::Difference, prism_xy(plan(0.0, rho + t), h), cavity);
    let deep = if sunk == 1 {
        t * r.range(0.3, 0.7)
    } else {
        0.0
    };
    let reach = match top {
        0 => h - (h - t) * r.range(0.2, 0.5),
        1 => h,
        _ => h + r.range(1.0, 4.0),
    };
    let post = Primitive::Cylinder {
        frame: Frame::at([t + rho, t + rho, t - deep]),
        radius: rho,
        height: reach - t + deep,
    };
    let exact = Exact {
        intersection_volume: Some(PI * rho * rho * deep),
        intersection_area: Some(if sunk == 1 {
            TAU * rho * (rho + deep)
        } else {
            0.0
        }),
        distance: Some(0.0),
        betti_a: Some([1, 0, 0]),
        betti_union: Some([1, 0, 0]),
        betti_difference: Some([1, 0, 0]),
        variant: Some("booleans/coincident/post-in-a-corner-round"),
        ..Default::default()
    };
    (tray, post.into(), exact)
}

/// A tube with an arm let into its side that pokes into its bore, and a cylinder of the bore's own
/// radius and axis, which cuts the bore open again: the cylinder's side lies on what the arm leaves
/// of the bore's wall, facing it, and crosses the arm. The cylinder runs past both ends of the tube,
/// stops flush with them, or stops partway up the arm. They share the arm's part in the bore:
/// `2∫₀ᵉ √(ρ² − y²) dy − 2e·x₀` of the plan, for an arm `2e` wide that reaches in to `x₀`.
pub(super) fn bore_cut_again(r: &mut Rng) -> Drawn {
    let rho = r.range(3.0, 7.0);
    let outer = rho + r.range(2.0, 4.0);
    let h = r.range(12.0, 20.0);
    let e = rho * r.range(0.3, 0.6);
    let x0 = rho * r.range(0.1, 0.6);
    let (z0, z1) = (h * r.range(0.2, 0.35), h * r.range(0.6, 0.8));
    let mut ring = Profile {
        loops: vec![circle([0.0; 2], outer, true)],
    };
    ring.loops.push(circle([0.0; 2], rho, false));
    let arm = axis_box([x0, -e, z0], [outer + r.range(10.0, 25.0), e, z1]);
    let lever = Shape::bool(Op::Union, prism_xy(ring, h), arm);
    let (lo, hi, shared) = match r.turn(3) {
        0 => (-1.0, h + 1.0, z1 - z0),
        1 => (0.0, h, z1 - z0),
        _ => {
            let part = (z1 - z0) * r.range(0.3, 0.7);
            (-1.0, z0 + part, part)
        }
    };
    let cutter = Primitive::Cylinder {
        frame: Frame::at([0.0, 0.0, lo]),
        radius: rho,
        height: hi - lo,
    };
    let half = (e / rho).pasin();
    let end = (rho * rho - e * e).sqrt();
    let plan = e * end + rho * rho * half - 2.0 * e * x0;
    let round = 2.0 * e + 2.0 * (end - x0) + 2.0 * rho * half;
    let exact = Exact {
        intersection_volume: Some(plan * shared),
        intersection_area: Some(2.0 * plan + round * shared),
        betti_a: Some([1, 1, 0]),
        betti_union: Some([1, 0, 0]),
        betti_difference: Some([1, 1, 0]),
        betti_intersection: Some([1, 0, 0]),
        variant: Some("booleans/coincident/bore-cut-again"),
        ..Default::default()
    };
    (lever, cutter.into(), exact)
}
