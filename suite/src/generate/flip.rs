//! A round or bevel along the meeting of a box and a saddle. Put the origin of y at
//! the change of convexity, off centre so the cut and fill do not cancel.

use super::rolling::blend;
use super::*;
use crate::portable::Portable;

use crate::swept::{Section, Spine, Sweep, Truth, integrate};

#[derive(Clone, Copy)]
struct Saddle {
    k: f64,
    lo: f64,
    hi: f64,
    r: f64,
}

// (twist, length of convex half, radius, setback). The edge is 20 mm long.
// Even the shorter half has enough turn to show the arc in a faceted view.
const CASES: [(f64, f64, f64, f64); 4] = [
    (0.04, 8.0, 3.0, 1.0),
    (0.05, 12.0, 4.0, 1.5),
    (0.06, 7.0, 4.5, 2.0),
    (0.07, 11.0, 5.0, 2.5),
];

impl Saddle {
    fn new(i: usize) -> Self {
        let (k, length, r, _) = CASES[i];
        Self {
            k,
            lo: -length,
            hi: 20.0 - length,
            r,
        }
    }

    fn end(self, s: f64) -> f64 {
        if s < 0.0 { self.lo } else { self.hi }
    }

    /// One cubic span each way. A Bernstein basis reproduces the bilinear
    /// `z = 10 + k·x·y` from its values at the control abscissae.
    fn saddle_slab(self) -> Primitive {
        Primitive::Slab {
            frame: Frame::at([0.0, self.lo, 0.0]),
            size: [10.0, 20.0],
            knots_u: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            knots_v: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            heights: (0..4)
                .map(|i| {
                    (0..4)
                        .map(|j| {
                            let (u, v) = (i as f64 / 3.0, j as f64 / 3.0);
                            10.0 + self.k * 10.0 * u * (20.0 * v + self.lo)
                        })
                        .collect()
                })
                .collect(),
        }
    }

    /// The saddle's upward unit normal at `(x, y)`.
    fn saddle_normal(self, x: f64, y: f64) -> Vec3 {
        let n = [-self.k * y, -self.k * x, 1.0];
        let q = (n[0] * n[0] + n[1] * n[1] + 1.0).sqrt();
        [n[0] / q, n[1] / q, n[2] / q]
    }
}

/// How far from the flush point the truth's spines start: there the faces turn from flush by
/// `β ≈ K·0.001`, and the round lies within `R·β²/8 < 4·10⁻⁹` of the edge.
const FLUSH: f64 = 0.001;

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: Vec3, s: f64) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

impl Saddle {
    /// One side of the flush point: `s = −1` the convex half (y < 0), the ball inside the solid, its
    /// centre `R` under the box's top; `s = +1` the concave half (y > 0), the ball outside, `R` over.
    /// The ball touches the saddle at `P = (u, v, 10 + K·u·v)`, its centre `C = P + s·R·N(P)`, and
    /// `C_z = 10 + s·R` puts it `R` from the box's top: `K·u·v = s·R·(1 − 1/q)`,
    /// `q = √(1 + K²(u² + v²))`. With `u = v·g` and `1 − 1/q = a·h(a)`, `a = K²v²(1 + g²)`,
    /// `h(a) = 1/(√(1 + a)(√(1 + a) + 1))`, this is `g = s·R·K·(1 + g²)·h(a)`: smooth through
    /// `v = 0`, where the faces meet flush, the ball touches both at the edge and the round narrows
    /// to nothing. A contraction (its slope is under `2RK|g| + …`, far below 1), so it is iterated
    /// to its fixed point.
    fn lean(self, s: f64, v: f64) -> f64 {
        let mut g = 0.0;
        for _ in 0..100 {
            let b = 1.0 + g * g;
            let a = self.k * self.k * v * v * b;
            let w = (1.0 + a).sqrt();
            let next = s * self.r * self.k * b / (w * (w + 1.0));
            if next == g {
                break;
            }
            g = next;
        }
        g
    }

    /// The ball's centre on the side `s` with its saddle contact at y = `v`, less `(0, v, 10)`.
    fn centre_off(self, s: f64, v: f64) -> Vec3 {
        let u = v * self.lean(s, v);
        let n = self.saddle_normal(u, v);
        [
            u + s * self.r * n[0],
            s * self.r * n[1],
            self.k * u * v + s * self.r * n[2],
        ]
    }

    /// Differentiate g = sRk·b·h(a) implicitly, using h′/h. The centre moves
    /// perpendicular to both normals, so C′x = −g C′y, C′z = 0.
    fn tangent(self, s: f64, v: f64) -> Vec3 {
        let g = self.lean(s, v);
        let b = 1.0 + g * g;
        let k2 = self.k * self.k;
        let w = (1.0 + k2 * v * v * b).sqrt();
        let log_h = -(2.0 * w + 1.0) / (2.0 * w * w * (w + 1.0));
        let dg =
            2.0 * g * log_h * k2 * v * b / (1.0 - 2.0 * g * g * (1.0 / b + log_h * k2 * v * v));
        let dy = 1.0 - s * self.r * self.k * (g + v * dg * (1.0 + k2 * v * v)) / w.powi(3);
        [-g * dy, dy, 0.0]
    }

    /// The ball at `v` on the side `s`: its centre, the centre's first two derivatives in `v`,
    /// the unit directions to its contacts on the box's top and the saddle, and the saddle contact.
    fn ball(self, s: f64, v: f64) -> (Vec3, Vec3, Vec3, Vec3, Vec3, Vec3) {
        let h = 0.01;
        let f = |k: f64| self.tangent(s, v + k * h);
        let (m2, m1, d1, p1, p2) = (f(-2.0), f(-1.0), f(0.0), f(1.0), f(2.0));
        let d2 = [0, 1, 2].map(|i| (m2[i] - 8.0 * m1[i] + 8.0 * p1[i] - p2[i]) / (12.0 * h));
        let c = add(self.centre_off(s, v), [0.0, v, 10.0]);
        let u = v * self.lean(s, v);
        let n = self.saddle_normal(u, v);
        (
            c,
            d1,
            d2,
            [0.0, 0.0, -s],
            scale(n, -s),
            [u, v, 10.0 + self.k * u * v],
        )
    }

    /// The part `[θ₀, θ₁]` of the ball's arc from its top contact (θ = 0) toward its saddle contact
    /// (θ = Θ) that lies between the end faces, where the round, run on past its edge's
    /// ends, is cut; `None` where none does. The arc's y is `C_y + R·sin θ·e2_y` (`d1` is upright),
    /// monotone over the arc, which is under a right angle.
    fn clipped(self, c: Vec3, e2: Vec3, th: f64) -> Option<[f64; 2]> {
        let y = |t: f64| c[1] + self.r * t.psin() * e2[1];
        let inside = |t: f64| (self.lo..=self.hi).contains(&y(t));
        let cross = |end: f64| {
            ((self.end(end) - c[1]) / (self.r * e2[1]))
                .clamp(-1.0, 1.0)
                .pasin()
        };
        match (inside(0.0), inside(th)) {
            (true, true) => Some([0.0, th]),
            (true, false) => Some([0.0, cross(y(th))]),
            (false, true) => Some([cross(y(0.0)), th]),
            (false, false) => None,
        }
    }

    /// Where along `v` on the side `s` the ball's arc meets the end face: from where its first
    /// contact reaches it to where its second does, past which the round is cut away.
    fn end_window(self, s: f64) -> [f64; 2] {
        let end = self.end(s);
        let cy = |v: f64| self.ball(s, v).0[1] - end;
        let at_top = crate::swept::brent(cy, end - 1.0, end + 1.0, 1e-15).expect("the top contact");
        let mut w = [at_top, end];
        w.sort_by(f64::total_cmp);
        w
    }

    /// What one side's round makes: the volume of the region `F` it takes off (convex) or fills in
    /// (concave), the plan areas it takes from the box's top and from the saddle, the area of `F`'s
    /// section by the end face, and the round's own area, all cut by the end faces.
    ///
    /// `F` lies between the round, the box's top, the saddle and the end face. By the divergence
    /// theorem with the field `(0, 0, z − 10)`, whose divergence is 1, its volume is the flux out
    /// through its boundary: nothing through the box's top (z = 10) or the upright end face; through
    /// the saddle `±∫∫ K·x·y dA` over the plan from the edge to the contact `x = u(y)`, out upward
    /// from a convex `F` under it and downward from a concave one over it; through the round, the
    /// flux of [`crate::swept::round_flux_z_over`] taken toward the centre. The end face's section is
    /// Green's `½∮(x dz − z dx)` about the edge's end, along the round's trace in it: the two faces'
    /// traces run straight through that point and add nothing.
    fn side(self, s: f64) -> (f64, f64, f64, f64, f64) {
        let [w0, w1] = self.end_window(s);
        // Spans along v from the flush point out to the end, split where the end face starts to cut.
        let (near, far) = if s > 0.0 {
            ([0.0, w0], [w0, w1])
        } else {
            ([w1, 0.0], [w0, w1])
        };
        let arc = |v: f64| {
            let (c, c1, c2, d1, d2, _) = self.ball(s, v);
            let (e2, th) = crate::swept::arc_frame(d1, d2);
            (c, c1, c2, d1, e2, self.clipped(c, e2, th))
        };
        let mut flux = 0.0;
        let mut round = 0.0;
        for [a, b] in [near, far] {
            flux += crate::swept::integrate(
                |v| {
                    let (c, c1, c2, d1, e2, range) = arc(v);
                    range.map_or(0.0, |t| {
                        crate::swept::round_flux_z_over(
                            self.r,
                            sub(c, [0.0, 0.0, 10.0]),
                            c1,
                            c2,
                            d1,
                            e2,
                            t,
                        )
                    })
                },
                a,
                b,
            );
            round += crate::swept::integrate(
                |v| {
                    let (_, c1, c2, d1, e2, range) = arc(v);
                    range.map_or(0.0, |t| {
                        crate::swept::round_area_over(self.r, c1, c2, d1, e2, t)
                    })
                },
                a,
                b,
            );
        }
        let ends = if s > 0.0 {
            [0.0, self.hi]
        } else {
            [self.lo, 0.0]
        };
        let u = |y: f64| y * self.lean(s, y);
        let band_flux = integrate(|y| self.k * y * u(y).powi(2) / 2.0, ends[0], ends[1]);
        let saddle = integrate(|y| self.band(y, u(y)), ends[0], ends[1]);
        // The box's top, from x = 0 back to the top contact over the centre, for its y from 0 out
        // to the end: `∫ |C_x| dC_y` along v, to where the top contact meets the end face.
        let at_face = if s > 0.0 { w1 } else { w0 };
        let top_span = if s > 0.0 {
            [0.0, at_face]
        } else {
            [at_face, 0.0]
        };
        let top = crate::swept::integrate(
            |v| {
                let (c, c1, ..) = self.ball(s, v);
                c[0].abs() * c1[1]
            },
            top_span[0],
            top_span[1],
        );
        // The end face's section: the round's trace in it over the window.
        let trace = |v: f64| {
            let (c, _, _, d1, e2, _) = arc(v);
            let t = ((self.end(s) - c[1]) / (self.r * e2[1]))
                .clamp(-1.0, 1.0)
                .pasin();
            let (sn, co) = t.psin_cos();
            let p = add(c, scale(add(scale(d1, co), scale(e2, sn)), self.r));
            [p[0], p[2] - 10.0]
        };
        let cap = crate::swept::integrate(
            |v| {
                // A step well inside the window.
                let h = 1e-3 * (far[1] - far[0]);
                let f = |k: f64| trace(v + k * h);
                let (m2, m1, p1, p2) = (f(-2.0), f(-1.0), f(1.0), f(2.0));
                let d = [0, 1].map(|i| (m2[i] - 8.0 * m1[i] + 8.0 * p1[i] - p2[i]) / (12.0 * h));
                let p = trace(v);
                (p[0] * d[1] - p[1] * d[0]) / 2.0
            },
            far[0],
            far[1],
        )
        .abs();
        let volume = -flux - s * band_flux;
        (volume, top.abs(), saddle, cap, round)
    }

    /// The truth's sweep for the side `s`: the ball's centre from near the flush point out past the
    /// end face, sampled in 1024 pieces.
    fn sweep(self, s: f64) -> Sweep {
        let far = if s > 0.0 {
            self.end_window(s)[1]
        } else {
            self.end_window(s)[0]
        };
        let (a, b) = if s > 0.0 { (FLUSH, far) } else { (far, -FLUSH) };
        let spine = Spine::sample(
            |v| {
                let (c, c1, _, d1, d2, _) = self.ball(s, v);
                (c, c1, [d1, d2])
            },
            a,
            b,
            1024,
            false,
        );
        Sweep {
            spine,
            // Beyond the edge even at the steepest end (checked at the spine samples).
            section: Section::Round {
                radius: self.r,
                reach: 1.1 * self.r,
            },
            fill: s > 0.0,
        }
    }

    /// Area per unit y of the strip of saddle replaced by either blend.
    fn band(self, y: f64, width: f64) -> f64 {
        integrate(
            |x| (1.0 + self.k * self.k * (x * x + y * y)).sqrt(),
            0.0,
            width,
        )
    }

    /// At fixed y the contacts relative to the edge are (-d,0) and (d,m·d)/q
    /// in x,z, m = k·y, q = √(1+m²). The signed triangle between them and the
    /// edge has area d²m/(2q). Its integral is d²q/(2k). The bevel is the graph
    /// z = 10 + (x+d)m/(q+1), even at y = 0 where the triangle disappears.
    fn bevel(self, d: f64) -> (f64, f64, Vec<Sweep>) {
        let q = |y: f64| (1.0 + (self.k * y).powi(2)).sqrt();
        let cap = |y: f64| d * d * self.k * y / (2.0 * q(y));
        let volume = d * d * (q(self.hi) - q(self.lo)) / (2.0 * self.k);
        let area = cap(self.lo)
            + cap(self.hi)
            + integrate(
                |y| {
                    let w = q(y);
                    let dx = self.k * y / (w + 1.0);
                    let surface = integrate(
                        |x| {
                            let dy = (x + d) * self.k / (w * (w + 1.0));
                            (1.0 + dx * dx + dy * dy).sqrt()
                        },
                        -d,
                        d / w,
                    );
                    surface - d - self.band(y, d / w)
                },
                self.lo,
                self.hi,
            );
        let half = |a, b, fill| Sweep {
            spine: Spine::sample(
                |y| {
                    let x = d / q(y);
                    (
                        [0.0, y, 10.0],
                        [0.0, 1.0, 0.0],
                        [[-d, 0.0, 0.0], [x, 0.0, self.k * x * y]],
                    )
                },
                a,
                b,
                1024,
                false,
            ),
            section: Section::Ruled,
            fill,
        };
        (
            volume,
            area,
            vec![half(self.lo, 0.0, false), half(0.0, self.hi, true)],
        )
    }

    /// Bracket the surface on both halves, including near the flush point.
    /// For the round intersect the edge with the plane normal to the spine,
    /// then move from there towards the ball centre to either side of the arc.
    fn probes(self, bevel: Option<f64>) -> Vec<Vec3> {
        let mut points = Vec::new();
        for s in [-1.0, 1.0] {
            for v in [s * 0.25, s, 0.5 * self.end(s), 0.9 * self.end(s)] {
                let (edge, delta) = if let Some(d) = bevel {
                    let m = self.k * v;
                    (
                        [0.0, v, 10.0],
                        [0.0, 0.0, d * m / ((1.0 + m * m).sqrt() + 1.0)],
                    )
                } else {
                    let (c, t, ..) = self.ball(s, v);
                    let edge = [0.0, c[1] + c[0] * t[0] / t[1], 10.0];
                    let u = sub(c, edge);
                    let length = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
                    (edge, scale(u, 1.0 - self.r / length))
                };
                for f in [0.5, 1.5] {
                    points.push(add(edge, scale(delta, f)));
                }
            }
        }
        points
    }
}

/// A single edge along x = 0. Pick it once on each half, always on the
/// original solid. Both picks must give the full cut and fill.
pub(super) fn convexity_flips_along_an_edge(rng: &mut Rng, fillet: bool) -> Drawn {
    let i = rng.turn(CASES.len());
    let g = Saddle::new(i);
    let boxed = axis_box([-10.0, g.lo, 0.0], [0.0, g.hi, 10.0]);
    let slab = g.saddle_slab();
    // The box and the slab share the face x = 0, 20 × 10, the saddle being 10 high there.
    let base_area = boxed.area() + slab.area() - 400.0;
    let whole = boxed.volume() + slab.volume();
    let base = Shape::bool(Op::Union, boxed, slab);
    let d = CASES[i].3;
    let (act, size, path) = if fillet {
        (Act::Fillet, g.r, "fillets/convexity-flips-along-an-edge")
    } else {
        (Act::Chamfer, d, "chamfers/convexity-flips-along-an-edge")
    };
    let (dv, da, sweeps) = if fillet {
        let change = |s| {
            let (volume, top, saddle, cap, round) = g.side(s);
            (s * volume, round - top - saddle + s * cap)
        };
        let (v1, a1) = change(-1.0);
        let (v2, a2) = change(1.0);
        (v1 + v2, a1 + a2, vec![g.sweep(-1.0), g.sweep(1.0)])
    } else {
        g.bevel(d)
    };
    let truth = Truth {
        base: base.clone(),
        sweeps,
        cut: vec![
            axis_box([-20.0, g.hi, -10.0], [20.0, 20.0, 30.0]).into(),
            axis_box([-20.0, -20.0, -10.0], [20.0, g.lo, 30.0]).into(),
        ],
        join: vec![],
    };
    let fraction = rng.range(0.3, 0.8);
    let exact = Exact {
        variant: Some(path),
        chain: Some(vec![Step::Act(blend(
            act,
            vec![[0.0, g.lo * fraction, 10.0]],
            size,
            vec![],
        ))]),
        other_pick: Some([0.0, g.hi * fraction, 10.0]),
        blend_samples: g.probes((!fillet).then_some(d)),
        result_volume: Some(whole + dv),
        result_area: Some(base_area + da),
        truth: Some(truth),
        ..Default::default()
    };
    (base.clone(), base, exact)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(a: Vec3, b: Vec3) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    fn norm(a: Vec3) -> f64 {
        dot(a, a).sqrt()
    }

    /// Verify the graph integral independently, by meshing straight rulings
    /// between the setbacks. Integrate signed section triangles for volume.
    #[test]
    fn bevels_join_both_setbacks_through_the_flush_point() {
        for (i, &(_, _, _, d)) in CASES.iter().enumerate() {
            let g = Saddle::new(i);
            let (dv, da, _) = g.bevel(d);
            let contact = |y: f64| {
                let u = [1.0, 0.0, g.k * y];
                scale(u, d / norm(u))
            };
            let section = |y| d * contact(y)[2] / 2.0;
            assert!((integrate(section, g.lo, g.hi) - dv).abs() < 1e-10);
            let strip = |y: f64, t: f64| scale(contact(y), t);
            let ruling = |y: f64, t: f64| add(strip(y, t), [-d * (1.0 - t), y, 10.0]);
            let bevel = crate::swept::mesh_area(&ruling, g.lo, g.hi, 512, 64);
            let removed = crate::swept::mesh_area(
                &|y, t| add(strip(y, t), [0.0, y, 10.0]),
                g.lo,
                g.hi,
                512,
                64,
            );
            let mesh = bevel - removed - d * (g.hi - g.lo) + section(g.lo) + section(g.hi);
            assert!((mesh - da).abs() < 1e-8, "{mesh} {da}");
        }
    }

    #[test]
    fn both_picks_name_one_edge_and_the_samples_straddle_each_blend() {
        for i in 0..CASES.len() {
            for fillet in [true, false] {
                let mut rng = Rng::new(1);
                rng.at_case(i);
                let (_, _, x) = convexity_flips_along_an_edge(&mut rng, fillet);
                let [Step::Act(f)] = x.chain.as_deref().unwrap() else {
                    panic!()
                };
                assert!(f.points[0][1] < 0.0 && x.other_pick.unwrap()[1] > 0.0);
                let truth = x.truth.unwrap();
                for pair in x.blend_samples.chunks_exact(2) {
                    let fill = pair[0][1] > 0.0;
                    assert_eq!(truth.contains(pair[0]), fill);
                    assert_eq!(truth.contains(pair[1]), !fill);
                    assert_ne!(crate::oracle::contains(&truth.base, pair[0]), fill);
                }
                for sweep in &truth.sweeps {
                    if let Section::Round { reach, .. } = sweep.section {
                        for (&c, &t) in sweep.spine.points.iter().zip(&sweep.spine.tangents) {
                            let y = c[1] + c[0] * t[0] / t[1];
                            assert!(norm(sub(c, [0.0, y, 10.0])) < reach);
                        }
                    }
                }
            }
        }
    }

    /// Integrate 10 + kxy over the plan. The four sides are trapezoids.
    #[test]
    fn the_saddle_slab_meets_its_closed_forms() {
        for g in (0..CASES.len()).map(Saddle::new) {
            let slab = g.saddle_slab();
            let volume = 2000.0 + 25.0 * g.k * (g.hi * g.hi - g.lo * g.lo);
            assert!((slab.volume() - volume).abs() < 1e-9, "{}", slab.volume());
            let top = crate::swept::integrate2(
                |x, y| (1.0 + g.k * g.k * (x * x + y * y)).sqrt(),
                [0.0, 10.0],
                [g.lo, g.hi],
            );
            assert!(
                (slab.area() - (top + 800.0 + 150.0 * g.k * (g.lo + g.hi))).abs() < 1e-9,
                "{}",
                slab.area()
            );
            for (u, v) in [(0.2, 0.7), (0.9, 0.1), (0.5, 0.5)] {
                let (x, y) = (10.0 * u, 20.0 * v + g.lo);
                for dz in [-1e-9, 1e-9] {
                    let inside = crate::oracle::contains(
                        &slab.clone().into(),
                        [x, y, 10.0 + g.k * x * y + dz],
                    );
                    assert_eq!(inside, dz < 0.0, "{x} {y}");
                }
            }
        }
    }

    /// Each ball touches both tops: its centre `R` from the box's top and `R` from its saddle
    /// contact along the saddle's normal there, its saddle contact on the slab's side of the
    /// edge and its top contact on the box's; through the flush point its contacts close on the
    /// edge. The centre's derivatives against wider differences.
    #[test]
    fn the_balls_touch_both_tops() {
        for g in (0..CASES.len()).map(Saddle::new) {
            for s in [-1.0, 1.0] {
                for k in 1..=40 {
                    let v = g.end(s) * k as f64 / 40.0;
                    let (c, c1, c2, d1, d2, p) = g.ball(s, v);
                    assert!((c[2] - (10.0 + s * g.r)).abs() < 1e-14);
                    let n = g.saddle_normal(p[0], p[1]);
                    let off = sub(c, p);
                    assert!((norm(off) - g.r).abs() < 1e-14, "{v}");
                    assert!((dot(off, n) - s * g.r).abs() < 1e-14, "{v}");
                    assert!(p[0] > 0.0 && c[0] < 0.0, "{v}: {p:?} {c:?}");
                    assert!((norm(d1) - 1.0).abs() < 1e-15 && (norm(d2) - 1.0).abs() < 1e-14);
                    let h = 1e-4;
                    let (a, ..) = g.ball(s, v - h);
                    let (b, ..) = g.ball(s, v + h);
                    let (a1, ..) = (g.ball(s, v - h).1, ());
                    let (b1, ..) = (g.ball(s, v + h).1, ());
                    for i in 0..3 {
                        assert!((c1[i] - (b[i] - a[i]) / (2.0 * h)).abs() < 1e-8, "{v}");
                        assert!((c2[i] - (b1[i] - a1[i]) / (2.0 * h)).abs() < 1e-7, "{v}");
                    }
                }
                let (c, .., p) = g.ball(s, 1e-9 * s);
                assert!(
                    p[0].abs() < 1e-9 && c[0].abs() < 1e-9 && (c[2] - 10.0 - s * g.r).abs() < 1e-15
                );
            }
        }
    }

    /// Each side's volume by the tube formula (Pappus–Guldin with the curvature's correction:
    /// Gray, *Tubes*, ch. 1), `∫ (A|C′| − M·C″/|C′|) dv`, each section in the plane square to the
    /// centre's path by rays from the centre past the ball to the box's top or the saddle
    /// (a quadric: the root of a quadratic), split at the edge and cut by the end faces: a method
    /// apart from the divergence theorem [`side`] uses.
    #[test]
    fn each_sides_volume_is_the_tube_formula() {
        for g in (0..CASES.len()).map(Saddle::new) {
            for s in [-1.0, 1.0] {
                let to_faces = |c: Vec3, u: Vec3| {
                    let top = (10.0 - c[2]) / u[2];
                    let a = g.k * u[0] * u[1];
                    let b = g.k * (c[0] * u[1] + c[1] * u[0]) - u[2];
                    let cc = 10.0 + g.k * c[0] * c[1] - c[2];
                    let disc = (b * b - 4.0 * a * cc).max(0.0).sqrt();
                    let roots = [(-b - disc) / (2.0 * a), (-b + disc) / (2.0 * a)];
                    let saddle = roots
                        .into_iter()
                        .filter(|t| *t > 0.0)
                        .fold(f64::INFINITY, f64::min);
                    let top = if top > 0.0 { top } else { f64::INFINITY };
                    (top, saddle)
                };
                let section = |v: f64| {
                    let (c, c1, c2, d1, d2, _) = g.ball(s, v);
                    let (e2, th) = crate::swept::arc_frame(d1, d2);
                    let dir = |a: f64| {
                        let (sn, co) = a.psin_cos();
                        add(scale(d1, co), scale(e2, sn))
                    };
                    // The edge's direction: where the first face the ray meets changes.
                    let (mut lo, mut hi) = (0.0, th);
                    for _ in 0..60 {
                        let m = 0.5 * (lo + hi);
                        let (top, saddle) = to_faces(c, dir(m));
                        if top < saddle {
                            lo = m;
                        } else {
                            hi = m;
                        }
                    }
                    let split = 0.5 * (lo + hi);
                    // Along the ray from the ball to the face, between the ends.
                    let span = |a: f64| {
                        let u = dir(a);
                        let (top, saddle) = to_faces(c, u);
                        let far = top.min(saddle);
                        let (mut from, mut to) = (g.r, far);
                        if u[1] != 0.0 {
                            for end in [g.lo, g.hi] {
                                let t = (end - c[1]) / u[1];
                                if (end > 0.0) == (u[1] > 0.0) {
                                    to = to.min(t);
                                } else {
                                    from = from.max(t);
                                }
                            }
                        }
                        (from, to.max(from))
                    };
                    let mut area = 0.0;
                    let mut moment = [0.0; 3];
                    // At an end the ray can meet the end plane at either
                    // limit of its span. Split there as well as at the edge.
                    let mut cuts = vec![0.0, split, th];
                    if v.abs() > g.end(s).abs() {
                        let end = g.end(s);
                        let at_face = |a| {
                            let u = dir(a);
                            let (top, saddle) = to_faces(c, u);
                            c[1] + u[1] * top.min(saddle) - end
                        };
                        cuts.push(crate::swept::brent(at_face, 0.0, th, 1e-14).unwrap());
                        cuts.push(((end - c[1]) / (g.r * e2[1])).clamp(-1.0, 1.0).pasin());
                        cuts.sort_by(f64::total_cmp);
                    }
                    for pair in cuts.windows(2) {
                        let (lo, hi) = (pair[0], pair[1]);
                        area += crate::swept::gauss(
                            &|a| {
                                let (f, t) = span(a);
                                (t * t - f * f) / 2.0
                            },
                            lo,
                            hi,
                            4,
                        );
                        for (m, slot) in moment.iter_mut().enumerate() {
                            *slot += crate::swept::gauss(
                                &|a| {
                                    let (f, t) = span(a);
                                    (t.powi(3) - f.powi(3)) / 3.0 * dir(a)[m]
                                },
                                lo,
                                hi,
                                4,
                            );
                        }
                    }
                    let l = norm(c1);
                    area * l - dot(moment, c2) / l
                };
                let [w0, w1] = g.end_window(s);
                let at_edge = |v| {
                    let (c, t, ..) = g.ball(s, v);
                    c[1] + c[0] * t[0] / t[1] - g.end(s)
                };
                let mid = crate::swept::brent(at_edge, w0, w1, 1e-14).unwrap();
                let spans = [
                    [0.0_f64.min(g.end(s)), 0.0_f64.max(g.end(s))],
                    [w0, mid],
                    [mid, w1],
                ];
                let tube: f64 = spans
                    .iter()
                    .map(|[a, b]| crate::swept::gauss(&section, *a, *b, 256))
                    .sum();
                let want = g.side(s).0;
                assert!((tube - want).abs() < 1e-8 * want, "{s}: {tube} {want}");
            }
        }
    }

    /// Each side's areas against meshes: the round's arc as cut by the end face, the box's top
    /// and the saddle from the edge to their contacts, and the end face's section by the
    /// polygon of the round's trace in it.
    #[test]
    fn each_sides_areas_meet_their_meshes() {
        for g in (0..CASES.len()).map(Saddle::new) {
            for s in [-1.0, 1.0] {
                let (_, top, saddle, cap, round) = g.side(s);
                let [w0, w1] = g.end_window(s);
                let spans = if s > 0.0 {
                    [[FLUSH * 1e-3, w0], [w0, w1]]
                } else {
                    [[w1, -FLUSH * 1e-3], [w0, w1]]
                };
                let arc = |v: f64, l: f64| {
                    let (c, _, _, d1, d2, _) = g.ball(s, v);
                    let (e2, th) = crate::swept::arc_frame(d1, d2);
                    let [t0, t1] = g.clipped(c, e2, th).unwrap_or([0.0, 0.0]);
                    let (sn, co) = (t0 + l * (t1 - t0)).psin_cos();
                    add(c, scale(add(scale(d1, co), scale(e2, sn)), g.r))
                };
                let mesh: f64 = spans
                    .iter()
                    .map(|[a, b]| crate::swept::mesh_area(&arc, *a, *b, 2048, 64))
                    .sum();
                assert!((mesh - round).abs() < 1e-8 * round, "{s}: {mesh} {round}");
                let ends = if s > 0.0 { [0.0, g.hi] } else { [g.lo, 0.0] };
                let on_saddle = |y: f64, l: f64| {
                    let x = l * y * g.lean(s, y);
                    [x, y, 10.0 + g.k * x * y]
                };
                let mesh = crate::swept::mesh_area(&on_saddle, ends[0], ends[1], 1024, 4);
                assert!(
                    (mesh - saddle).abs() < 1e-8 * saddle,
                    "{s}: {mesh} {saddle}"
                );
                // The box's top: the trapezoids under the top contact's curve, between the ends, and the
                // cap: the shoelace sum of the trace's polygon closed through the edge's end.
                let along = |n: usize| {
                    let [a, b] = if s > 0.0 { [0.0, w1] } else { [w0, 0.0] };
                    (0..n)
                        .map(|i| {
                            let p = g.ball(s, a + (b - a) * i as f64 / n as f64).0;
                            let q = g.ball(s, a + (b - a) * (i + 1) as f64 / n as f64).0;
                            let (py, qy) = (p[1].clamp(g.lo, g.hi), q[1].clamp(g.lo, g.hi));
                            (p[0].abs() + q[0].abs()) / 2.0 * (qy - py)
                        })
                        .sum::<f64>()
                };
                let mesh = (4.0 * along(4096) - along(2048)) / 3.0;
                assert!((mesh - top).abs() < 1e-8 * top, "{s}: {mesh} {top}");
                let lace = |n: usize| {
                    (0..n)
                        .map(|i| {
                            let t = |k: usize| {
                                let v = w0 + (w1 - w0) * k as f64 / n as f64;
                                let (c, _, _, d1, d2, _) = g.ball(s, v);
                                let (e2, _) = crate::swept::arc_frame(d1, d2);
                                let th = ((g.end(s) - c[1]) / (g.r * e2[1])).pasin();
                                let (sn, co) = th.psin_cos();
                                let p = add(c, scale(add(scale(d1, co), scale(e2, sn)), g.r));
                                [p[0], p[2] - 10.0]
                            };
                            let (a, b) = (t(i), t(i + 1));
                            (a[0] * b[1] - b[0] * a[1]) / 2.0
                        })
                        .sum::<f64>()
                        .abs()
                };
                let mesh = (4.0 * lace(2048) - lace(1024)) / 3.0;
                assert!((mesh - cap).abs() < 1e-8 * cap, "{s}: {mesh} {cap}");
            }
        }
    }

    /// The truth takes off (convex) or fills in (concave) what lies between the ball and the
    /// edge in the plane square to the centre's path, and keeps the ball's side as it was; past
    /// the end faces it holds nothing.
    #[test]
    fn the_truth_takes_and_fills_between_the_ball_and_the_edge() {
        for (i, g) in (0..CASES.len()).map(Saddle::new).enumerate() {
            let mut rng = Rng::new(3);
            rng.at_case(i);
            let (_, _, exact) = convexity_flips_along_an_edge(&mut rng, true);
            let truth = exact.truth.expect("a truth");
            for s in [-1.0, 1.0] {
                for v in [0.5, 1.0, 3.0, 6.0, 0.95 * g.end(s).abs()] {
                    let (c, c1, ..) = g.ball(s, s * v);
                    // The edge's point in the plane square to the path through the centre.
                    let y = c[1] + (c[0] * c1[0] - (10.0 - c[2]) * c1[2]) / c1[1];
                    let e = [0.0, y, 10.0];
                    let to_c = sub(c, e);
                    let gap = norm(to_c) - g.r;
                    assert!(gap > 0.0, "{v}");
                    let between = add(e, scale(to_c, 0.5 * gap / norm(to_c)));
                    let in_ball = add(c, scale(to_c, -0.9 * g.r / norm(to_c)));
                    assert_eq!(truth.contains(between), s > 0.0, "{s} {v}");
                    assert_eq!(truth.contains(in_ball), s < 0.0, "{s} {v}");
                }
            }
            assert!(!truth.contains([0.01, g.hi + 0.0005, 10.0005]));
            assert!(truth.contains([-1.0, 5.0, 9.0]) && !truth.contains([1.0, -5.0, 10.0]));
        }
    }
}
