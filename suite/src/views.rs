//! What the report's viewer shows for a case: named views, each a few solids (a shape, maybe
//! moved by a matrix) drawn as the subject, a second subject, or a ghost behind them, with a plane
//! or a box laid over where the case is about one. The views follow what the case tests, so a
//! mirror join shows the part and its image, a split its two pieces, a loft its sections.

use serde_json::{Value, json};

use crate::generate::Case;
use crate::model::{Frame, Op, Primitive, Shape, Vec3};
use crate::oracle;

/// The keys of what a case's views lay over its drawing, which the export copies into the file.
pub const OVERLAY: &[&str] = &[
    "points",
    "box",
    "plane",
    "lines",
    "look",
    "clashes",
    "closest",
    "sides",
    "normals",
    "curvature",
];

thread_local! {
    /// The shapes of the case whose views are being drawn up, each once, by its JSON's text.
    static TABLE: std::cell::RefCell<Vec<(String, Value)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The index of `s` in the case's table of shapes, adding it the first time.
fn index(s: &Shape) -> usize {
    let v = s.to_json();
    let key = v.to_string();
    TABLE.with(|t| {
        let mut t = t.borrow_mut();
        if let Some(i) = t.iter().position(|(k, _)| *k == key) {
            return i;
        }
        t.push((key, v));
        t.len() - 1
    })
}

/// A solid in a view, as the subject (`main`), a second subject (`alt`) or a ghost behind them:
/// a shape of the table by index, or a boolean of two of them as `[op, i, j]`.
fn solid(role: &str, s: &Shape, matrix: Option<[[f64; 4]; 3]>) -> Value {
    let shape = match s {
        Shape::Bool(op, a, b) => json!([op.word(), index(a), index(b)]),
        _ => json!(index(s)),
    };
    let mut v = json!({"role": role, "s": shape});
    if let Some(m) = matrix {
        v["matrix"] = json!(m);
    }
    v
}

/// `a` as a ghost behind `b`, a result made from it: only where it lies outside `b`, so it ends at
/// the result's faces instead of lying on them, where two meshes of one curved surface would
/// show through each other.
fn ghost_outside(a: &Shape, b: &Shape) -> Value {
    ghost_as("ghost", a, b)
}

/// [`ghost_outside`] in the tone of `role`.
fn ghost_as(role: &str, a: &Shape, b: &Shape) -> Value {
    // A boolean result by its operands' indices, so the table holds no second copy of them.
    let b = match b {
        Shape::Bool(op, x, y) => json!([op.word(), index(x), index(y)]),
        _ => json!(index(b)),
    };
    json!({"role": role, "s": ["outside", index(a), b], "flush": true})
}

fn view(name: &str, solids: Vec<Value>) -> Value {
    json!({"name": name, "solids": solids})
}

/// A view with a line saying what it shows.
fn noted(name: &str, note: &str, solids: Vec<Value>) -> Value {
    json!({"name": name, "note": note, "solids": solids})
}

/// A view of the kernel's own result alone, as its runner keeps it: where the kernel made none,
/// the view is left empty, for no shape of the suite's is the answer. `s` only sizes the drawing.
fn own(name: &str, note: &str, s: &Shape) -> Value {
    json!({"name": name, "note": note, "own": true, "solids": [solid("main", s, None)]})
}

/// `v`, drawn only from the result its runner kept: where the kernel made none, the view stays
/// empty, never filled by the suite's shape built in its place.
fn kept(mut v: Value) -> Value {
    v["kept"] = json!(true);
    v
}

/// A view of a result a check builds and then judges, beside the case's own: drawn only where one
/// of `clauses` failed and the runner kept the result, moved back by `unmove` where the check
/// moved it. `s` only sizes the drawing.
fn derived(
    name: &str,
    note: &str,
    clauses: &[&str],
    s: &Shape,
    unmove: Option<[[f64; 4]; 3]>,
) -> Value {
    let mut v = json!({"name": name, "note": note, "derived": clauses,
                       "solids": [solid("main", s, None)]});
    if let Some(m) = unmove {
        v["unmove"] = json!(m);
    }
    v
}

/// The motion a case's moved run gives its operands, undone: rows `[Rᵀ | −Rᵀt]`.
fn unmoved(m: &crate::model::Rigid) -> [[f64; 4]; 3] {
    let rt = |i: usize, j: usize| m.r[j][i];
    [0, 1, 2].map(|i| {
        let back = -(0..3).map(|j| rt(i, j) * m.t[j]).sum::<f64>();
        [rt(i, 0), rt(i, 1), rt(i, 2), back]
    })
}

/// The motion in words: the angle it turns by and how far it carries the origin.
fn motion_words(m: &crate::model::Rigid) -> String {
    let trace = m.r[0][0] + m.r[1][1] + m.r[2][2];
    let angle = ((trace - 1.0) / 2.0).clamp(-1.0, 1.0).acos().to_degrees();
    let shift = (0..3).map(|k| m.t[k] * m.t[k]).sum::<f64>().sqrt();
    format!("turned {angle:.1}° and carried {shift:.2} mm")
}

/// The results a boolean case's checks build again and judge: the intersection of the moved
/// operands (B6, B12), the union and a difference read back from STEP (B17), and the intersection
/// asked for twice (B20).
fn boolean_derived(c: &Case) -> Vec<Value> {
    let (a, b) = (&c.a, &c.b);
    let i = bool(Op::Intersection, a, b);
    let mut v = vec![
        derived(
            "moved a ∩ moved b",
            &format!(
                "The intersection of the operands {}, as the kernel made it, moved back to compare: what B6 and B12 judged.",
                motion_words(&c.motion)
            ),
            &["B6", "B12"],
            &i,
            Some(unmoved(&c.motion)),
        ),
        derived(
            "a ∪ b from STEP",
            "The union written as STEP and read back by the kernel: what B17 judged.",
            &["B17"],
            &bool(Op::Union, a, b),
            None,
        ),
    ];
    for name in ["a ∖ b from STEP", "b ∖ a from STEP"] {
        v.push(derived(
            name,
            "The difference written as STEP and read back by the kernel: what B17 judged.",
            &["B17"],
            &bool(Op::Difference, a, b),
            None,
        ));
    }
    v.push(derived(
        "a ∩ b again",
        "The intersection asked for a second time: what B20 judged against the first.",
        &["B20"],
        &i,
        None,
    ));
    v
}

/// The results a feature case's checks build again and judge: the act on the moved solid (B16),
/// the result read back from STEP (B17), the act on a solid made afresh (B44), and, on a round
/// base, the act on the base turned about its own axis (B43).
fn feature_derived(c: &Case) -> Vec<Value> {
    let mut v = feature_redone(c);
    if let (Some(f), Shape::Prim(base)) = (&c.feature, &c.a)
        && f.act != crate::generate::Act::FilletVariable
    {
        for (what, _) in crate::run::seam_spins(base, f) {
            v.push(derived(
                &format!("after, turned {what}"),
                &format!(
                    "The act on the base turned about its own axis {what}, as the kernel made it. The base is the same solid, so the result lies where the first does: what B43 judged."
                ),
                &["B43"],
                &c.b,
                None,
            ));
        }
    }
    v
}

/// [`feature_derived`]'s views for every feature case.
fn feature_redone(c: &Case) -> Vec<Value> {
    vec![
        derived(
            "after, moved",
            &format!(
                "The act on the solid {}, as the kernel made it, moved back to compare: what B16 judged.",
                motion_words(&c.motion)
            ),
            &["B16"],
            &c.b,
            Some(unmoved(&c.motion)),
        ),
        derived(
            "after, from STEP",
            "The result written as STEP and read back by the kernel: what B17 judged.",
            &["B17"],
            &c.b,
            None,
        ),
        derived(
            "after, afresh",
            "The act again on a solid made afresh: what B44 judged against the first.",
            &["B44"],
            &c.b,
            None,
        ),
    ]
}

/// A view that may draw solids in the second tone, and what that tone marks, for the key.
fn toned(name: &str, note: &str, alt: &str, solids: Vec<Value>) -> Value {
    let two = solids.iter().any(|s| s["role"] == "alt");
    let mut v = noted(name, note, solids);
    if two {
        v["alt"] = json!(alt);
    }
    v
}

fn bool(op: Op, a: &Shape, b: &Shape) -> Shape {
    Shape::bool(op, a.clone(), b.clone())
}

/// The half-space on `n`'s side of the plane through `o`, as a block reaching well past `s`.
fn half_space(s: &Shape, o: Vec3, n: Vec3) -> Shape {
    let reach = oracle::bounds(s).map_or(100.0, |(lo, hi)| {
        let d = (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt();
        let far = (0..3)
            .map(|k| (o[k] - 0.5 * (lo[k] + hi[k])).powi(2))
            .sum::<f64>()
            .sqrt();
        4.0 * d + 2.0 * far + 1.0
    });
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    let z = n.map(|x| x / len);
    let x0 = if z[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let d = x0[0] * z[0] + x0[1] * z[1] + x0[2] * z[2];
    let x = [0, 1, 2].map(|k| x0[k] - d * z[k]);
    let xl = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
    let x = x.map(|v| v / xl);
    let y = [
        z[1] * x[2] - z[2] * x[1],
        z[2] * x[0] - z[0] * x[2],
        z[0] * x[1] - z[1] * x[0],
    ];
    let origin = [0, 1, 2].map(|k| o[k] - reach * (x[k] + y[k]));
    Shape::Prim(Primitive::Box {
        frame: Frame { origin, x, y, z },
        size: [2.0 * reach, 2.0 * reach, reach],
    })
}

/// The four booleans of `a` and `b`, behind each what of the operands it leaves out, and each alone.
fn booleans(a: &Shape, b: &Shape, operands_first: bool) -> Vec<Value> {
    // Each operand where it is not the result: in a union, nothing.
    let with = |s: Shape| {
        vec![
            solid("main", &s, None),
            ghost_as("ghost", a, &s),
            ghost_as("ghost2", b, &s),
        ]
    };
    let results = vec![
        view("a ∩ b", with(bool(Op::Intersection, a, b))),
        view("a ∪ b", with(bool(Op::Union, a, b))),
        view("a ∖ b", with(bool(Op::Difference, a, b))),
        view("b ∖ a", with(bool(Op::Difference, b, a))),
    ];
    let alone = vec![
        view("a", vec![solid("main", a, None)]),
        view("b", vec![solid("main", b, None)]),
    ];
    if operands_first {
        [alone, results].concat()
    } else {
        [results, alone].concat()
    }
}

/// A triangle's size for every solid of the case: a 160th of the box round its operands, the
/// parts of an assembly or a pattern, and their moved copies.
fn cell(a: &Shape, b: &Shape, c: &Case) -> f64 {
    let mut boxes: Vec<oracle::Bounds> = [a, b].iter().filter_map(|s| oracle::bounds(s)).collect();
    let placed = |bx: oracle::Bounds, m: &[[f64; 4]; 3]| -> oracle::Bounds {
        let corners: Vec<Vec3> = (0..8)
            .map(|n| {
                let p = [0, 1, 2].map(|k| if n >> k & 1 == 1 { bx.1[k] } else { bx.0[k] });
                [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
            })
            .collect();
        let lo = [0, 1, 2].map(|k| corners.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min));
        let hi = [0, 1, 2].map(|k| {
            corners
                .iter()
                .map(|p| p[k])
                .fold(f64::NEG_INFINITY, f64::max)
        });
        (lo, hi)
    };
    if let Some(m) = c.matrix.or(c.exact.mirror.as_ref().map(|m| m.matrix))
        && let Some(bx) = oracle::bounds(a)
    {
        boxes.push(placed(bx, &m));
    }
    if let Some(asm) = &c.exact.assembly {
        for (i, place) in &asm.parts {
            if let Some(bx) = oracle::bounds(&Shape::Prim(asm.shapes[*i].clone())) {
                boxes.push(placed(bx, place));
            }
        }
    }
    if let Some(m) = &c.exact.many {
        for p in m.target.iter().chain(&m.tools) {
            boxes.extend(oracle::bounds(&Shape::Prim(p.clone())));
        }
    }
    let lo = [0, 1, 2].map(|k| boxes.iter().map(|b| b.0[k]).fold(f64::INFINITY, f64::min));
    let hi = [0, 1, 2].map(|k| {
        boxes
            .iter()
            .map(|b| b.1[k])
            .fold(f64::NEG_INFINITY, f64::max)
    });
    let d = (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt();
    if d.is_finite() && d > 0.0 {
        d / 160.0
    } else {
        0.05
    }
}

/// A prism's faces as thin plates, bottom, top, then the sides in profile order as the sewing
/// case writes them, each with how far to pull it out along its normal to show it apart.
fn loose_faces(s: &Shape) -> Option<Vec<(Shape, Vec3)>> {
    let Shape::Prim(Primitive::Extrude {
        frame: f,
        profile,
        height,
    }) = s
    else {
        return None;
    };
    let pts: Vec<[f64; 2]> = profile
        .loops
        .first()?
        .iter()
        .map(|seg| match seg {
            crate::profile::Seg::Line { a, .. } => Some(*a),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let (lo, hi) = profile.bounds();
    let size = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(*height);
    let (thick, pull) = (0.02 * size, 0.18 * size);
    let world = |x: f64, y: f64, z: f64| {
        [0, 1, 2].map(|k| f.origin[k] + f.x[k] * x + f.y[k] * y + f.z[k] * z)
    };
    let along = |d: Vec3, t: f64| d.map(|x| x * t);
    let plate = |z: f64| {
        Shape::Prim(Primitive::Extrude {
            frame: Frame {
                origin: world(0.0, 0.0, z - 0.5 * thick),
                ..*f
            },
            profile: profile.clone(),
            height: thick,
        })
    };
    let mut out = vec![
        (plate(0.0), along(f.z, -pull)),
        (plate(*height), along(f.z, pull)),
    ];
    let n = pts.len();
    for i in 0..n {
        let (p, q) = (pts[i], pts[(i + 1) % n]);
        let (a, b) = (world(p[0], p[1], 0.0), world(q[0], q[1], 0.0));
        let len = (0..3).map(|k| (b[k] - a[k]).powi(2)).sum::<f64>().sqrt();
        let x = [0, 1, 2].map(|k| (b[k] - a[k]) / len);
        let y = f.z;
        // Out of a counter-clockwise profile: the edge's direction across the axis.
        let z = [
            x[1] * y[2] - x[2] * y[1],
            x[2] * y[0] - x[0] * y[2],
            x[0] * y[1] - x[1] * y[0],
        ];
        let origin = [0, 1, 2].map(|k| a[k] - z[k] * 0.5 * thick);
        let side = Shape::Prim(Primitive::Box {
            frame: Frame { origin, x, y, z },
            size: [len, *height, thick],
        });
        out.push((side, along(z, pull)));
    }
    Some(out)
}

/// The views of a case, the first shown when it opens; the viewer moves on past a first view that
/// comes out empty.
/// A box corner case's three edges at the far corner filleted the ordinary way, each at its own
/// radius: the box less, along each edge, the square strip there less the cylinder rounding it.
/// Inside the case's zone the corner is open, so only the fillets outside it are the answer.
fn corner_fillets(a: &Shape, f: &crate::generate::Feature) -> Option<Shape> {
    use crate::generate::Act;
    let Shape::Prim(Primitive::Box { size: w, .. }) = a else {
        return None;
    };
    let radii: Vec<f64> = match f.act {
        Act::FilletSetback | Act::FilletSetbackG2 => vec![f.size; 3],
        Act::FilletRadii if f.radii.len() == 3 => f.radii.clone(),
        _ => return None,
    };
    let mut s = a.clone();
    for (i, &r) in radii.iter().enumerate() {
        let (j, l) = ((i + 1) % 3, (i + 2) % 3);
        let mut lo = [0.0; 3];
        let mut hi = [0.0; 3];
        (lo[i], hi[i]) = (-1.0, w[i] + 1.0);
        (lo[j], hi[j]) = (w[j] - r, w[j] + 1.0);
        (lo[l], hi[l]) = (w[l] - r, w[l] + 1.0);
        let strip = Primitive::Box {
            frame: Frame::at(lo),
            size: [0, 1, 2].map(|k| hi[k] - lo[k]),
        };
        let mut axis = [0.0; 3];
        axis[i] = 1.0;
        let mut at = [0.0; 3];
        (at[i], at[j], at[l]) = (-1.0, w[j] - r, w[l] - r);
        let rod = Primitive::Cylinder {
            frame: Frame::along(at, axis),
            radius: r,
            height: w[i] + 2.0,
        };
        s = bool(
            Op::Difference,
            &s,
            &bool(Op::Difference, &strip.into(), &rod.into()),
        );
    }
    Some(s)
}

pub fn views(c: &Case) -> Value {
    TABLE.with(|t| t.borrow_mut().clear());
    let (a, b) = (&c.a, &c.b);
    let mut extra = json!({});
    // A NIST file has no shape of the suite's to show: only what the kernel read, which its runner
    // keeps as `read`.
    if c.nist.is_some() {
        let v = vec![own(
            "read",
            "The solid the kernel read from NIST's file, as it draws it.",
            a,
        )];
        return finish_views(c, extra, v);
    }
    let v: Vec<Value> = if let Some(f) = &c.feature {
        // The points naming the edges or faces the act is asked of.
        extra["points"] = json!(f.points);
        if c.refuse {
            vec![noted(
                "input (refused)",
                "The kernel must refuse this act on the marked edges or faces.",
                vec![solid("main", a, None)],
            )]
        } else if let Some(sound) = &c.exact.sound {
            // No one shape is right: draw the limits. The zone where the result is left open as a
            // box, the points it must touch or leave as dots, and, where it is a shape, the least
            // result every acceptable one holds.
            if let Some(zone) = &sound.zone
                && let Some(bx) = oracle::bounds(zone)
            {
                extra["box"] = json!([bx.0, bx.1]);
            }
            let mut pts = f.points.clone();
            pts.extend(sound.contacts.iter().map(|c| c.0));
            pts.extend(sound.probes.iter().map(|p| p.point));
            pts.extend(&sound.away);
            extra["points"] = json!(pts);
            let clear = if sound.away.is_empty() {
                ""
            } else {
                ", and points just under each face that the corner must clear"
            };
            if let Some(fillets) = corner_fillets(a, f) {
                return finish_views(
                    c,
                    extra,
                    vec![
                        own(
                            "result",
                            &format!(
                                "The corner the kernel made. No one corner is expected: inside the box the corner is open, its volume between bounds; outside it the result must be the fillets of each edge alone exactly. Dots mark the edges named, where the fillets must touch their faces{clear}."
                            ),
                            a,
                        ),
                        noted(
                            "edges alone",
                            "Each edge filleted on its own, the ordinary way: what the result must be outside the box. Inside it these run into each other and make no corner.",
                            vec![solid("main", &fillets, None), ghost_outside(a, &fillets)],
                        ),
                        view("input", vec![solid("main", a, None)]),
                    ],
                );
            }
            vec![
                own(
                    "result",
                    &format!(
                        "The shape the kernel made. No one shape is expected: inside the box the corner is open, outside it the result must be the ordinary fillet exactly, and its volume lies between bounds. Dots mark the edges named, where the fillets must touch their faces{clear}."
                    ),
                    a,
                ),
                view("input", vec![solid("main", a, None)]),
            ]
        } else {
            let mut v = vec![
                kept(noted(
                    "after",
                    "The result, the input faint behind it; dots mark the edges or faces the act names.",
                    vec![solid("main", b, None), ghost_outside(a, b)],
                )),
                view("before", vec![solid("main", a, None)]),
            ];
            v.extend(feature_derived(c));
            v
        }
    } else if let Some(steps) = &c.exact.chain {
        use crate::generate::Step;
        let pts: Vec<Vec3> = steps
            .iter()
            .flat_map(|s| match s {
                Step::Act(f) => f.points.clone(),
                _ => Vec::new(),
            })
            .chain(c.exact.other_pick)
            .collect();
        extra["points"] = json!(pts);
        if c.test.starts_with("parts/") {
            // A part's test is the finished shape; the blank its recipe starts from says little.
            vec![noted(
                "part",
                "The finished part; dots mark the edges or faces its steps name.",
                vec![solid("main", b, None)],
            )]
        } else {
            vec![
                kept(noted(
                    "after",
                    if c.exact.other_pick.is_some() {
                        "Each dot picks the same edge in a separate call on the starting solid. Both must give the same blend; the first result is shown."
                    } else {
                        "The result of every step made, the starting solid faint behind it; dots mark the edges or faces the steps name."
                    },
                    vec![solid("main", b, None), ghost_outside(a, b)],
                )),
                view("before", vec![solid("main", a, None)]),
            ]
        }
    } else if c.refuse && c.exact.loft.is_none() {
        // A constructor's input the contract rules out: the input itself, as the suite reads it.
        vec![noted(
            "input (refused)",
            "An input the contract rules out: the kernel must refuse it.",
            vec![solid("main", a, None)],
        )]
    } else if let Some(bx) = c.exact.bbox {
        extra["box"] = json!(bx);
        vec![view("solid", vec![solid("main", a, None)])]
    } else if let Some((o, n)) = c.exact.split {
        let half = half_space(a, o, n);
        extra["plane"] = json!({"origin": o, "normal": n});
        vec![
            toned(
                "pieces",
                "The two pieces the plane cuts the solid into, one in each tone.",
                "the other piece",
                vec![
                    solid("main", &bool(Op::Intersection, a, &half), None),
                    solid("alt", &bool(Op::Difference, a, &half), None),
                ],
            ),
            view("solid", vec![solid("main", a, None)]),
        ]
    } else if let Some(s) = &c.exact.section {
        let half = half_space(a, s.origin, s.normal);
        extra["plane"] = json!({"origin": s.origin, "normal": s.normal});
        let cut = bool(Op::Difference, a, &half);
        vec![
            noted(
                "cut",
                "The solid cut open at the plane: the section is the cut face's outline.",
                vec![solid("main", &cut, None), ghost_outside(a, &cut)],
            ),
            view("solid", vec![solid("main", a, None)]),
        ]
    } else if let Some(m) = c.matrix {
        vec![
            noted(
                "moved",
                "The solid moved by the case's matrix, the original faint behind it.",
                vec![solid("main", a, Some(m)), solid("ghost", a, None)],
            ),
            view("solid", vec![solid("main", a, None)]),
        ]
    } else if let Some(m) = &c.exact.mirror {
        vec![
            own(
                "result",
                "The part joined to its mirror image, as the kernel made it.",
                a,
            ),
            toned(
                "joined",
                "The part and its mirror image, which the kernel must join.",
                "the mirror image",
                vec![solid("main", a, None), solid("alt", a, Some(m.matrix))],
            ),
            view("part", vec![solid("main", a, None)]),
        ]
    } else if let Some(m) = &c.exact.many {
        // Hundreds of tools nest too deep as a chain of booleans: the result goes in flat.
        let mut flat = json!({"kind": "many",
            "tools": m.tools.iter().map(Primitive::to_json).collect::<Vec<_>>()});
        if let Some(t) = &m.target {
            flat["target"] = t.to_json();
        }
        let result = TABLE.with(|t| {
            let mut t = t.borrow_mut();
            t.push((flat.to_string(), flat));
            t.len() - 1
        });
        let pieces: Vec<Value> = m
            .target
            .iter()
            .map(|t| solid("main", &Shape::Prim(t.clone()), None))
            .chain(
                m.tools
                    .iter()
                    .map(|t| solid("alt", &Shape::Prim(t.clone()), None)),
            )
            .collect();
        vec![
            view("result", vec![json!({"role": "main", "s": result})]),
            toned(
                "pieces",
                "Every solid of the pattern or the many-solid boolean, before they are combined.",
                "a tool",
                pieces,
            ),
        ]
    } else if let Some(asm) = &c.exact.assembly {
        let pairs: Vec<[usize; 2]> = asm.clashes.iter().map(|x| [x.i, x.j]).collect();
        let parts: Vec<Value> = asm
            .parts
            .iter()
            .enumerate()
            .map(|(k, (i, place))| {
                let clashes = pairs.iter().any(|p| p.contains(&k));
                let role = if clashes { "alt" } else { "main" };
                solid(role, &Shape::Prim(asm.shapes[*i].clone()), Some(*place))
            })
            .collect();
        extra["clashes"] = json!(pairs);
        vec![toned(
            "parts",
            "The parts at their placements; those in the second tone clash with another, which the kernel must find.",
            "clashes with another part",
            parts,
        )]
    } else if let Some(l) = &c.exact.loft {
        // The smooth loft has no closed form to draw: its sections, each a thin plate where it
        // lies.
        let thick = 0.01
            * l.profiles
                .iter()
                .map(|p| {
                    let (lo, hi) = p.bounds();
                    (hi[0] - lo[0]).max(hi[1] - lo[1])
                })
                .fold(0.0, f64::max);
        let plates: Vec<Value> = l
            .profiles
            .iter()
            .zip(&l.heights)
            .map(|(p, &h)| {
                let f = &l.frame;
                let frame = Frame {
                    origin: [0, 1, 2].map(|k| f.origin[k] + f.z[k] * (h - 0.5 * thick)),
                    ..*f
                };
                solid(
                    "main",
                    &Shape::Prim(Primitive::Extrude {
                        frame,
                        profile: p.clone(),
                        height: thick,
                    }),
                    None,
                )
            })
            .collect();
        let sections = noted(
            "sections",
            "The sections the loft must pass through, in order.",
            plates,
        );
        // A loft the kernel must refuse has no result to show.
        if c.refuse {
            vec![sections]
        } else {
            vec![
                own(
                    "result",
                    "The loft the kernel made; it has no closed form, and must pass through the sections.",
                    &c.a,
                ),
                sections,
            ]
        }
    } else if let Some(cv) = &c.exact.curvature {
        extra["points"] = json!(cv.points);
        // Where the boundary lies nearest each point, its normal, its first principal direction and
        // both curvatures, for the viewer to draw the directions as ticks on the surface.
        let frames: Vec<Value> = c
            .exact
            .curvature_frames
            .iter()
            .zip(&cv.want)
            .map(|(f, k)| json!({"foot": f.foot, "n": f.normal, "d1": f.d1, "k": k}))
            .collect();
        extra["curvature"] = Value::Array(frames);
        vec![noted(
            "solid",
            "Each point lies a little off the surface, inside or out; the kernel must find where the surface lies nearest it, at the end of its stick, and give the principal curvatures there. Ticks run along their directions: blue where the surface bends outward, violet where inward, grey where it is flat.",
            vec![solid("main", a, None)],
        )]
    } else if let Some(dr) = &c.exact.drawing {
        // Each stretch of the drawing as points along it, open looking along its direction.
        let lines: Vec<Value> = dr
            .pieces
            .iter()
            .filter(|p| p.t1 > p.t0)
            .map(|p| {
                let n = match p.curve {
                    crate::generate::Curve3::Line { .. } => 1,
                    crate::generate::Curve3::Circle { .. } => {
                        (96.0 * (p.t1 - p.t0)).ceil().max(4.0) as usize
                    }
                };
                let pts: Vec<Vec3> = (0..=n)
                    .map(|j| p.curve.at(p.t0 + (p.t1 - p.t0) * j as f64 / n as f64))
                    .collect();
                json!({"seen": p.visible, "pts": pts})
            })
            .collect();
        extra["lines"] = Value::Array(lines);
        extra["look"] = json!(dr.direction.map(|x| -x));
        vec![noted(
            "drawing",
            "Seen along the case's direction: the edges and outlines the viewer sees in blue, those the solid hides dashed.",
            vec![solid("main", a, None)],
        )]
    } else if let Some(n) = &c.exact.normals {
        let s = match n.op {
            Some(op) => bool(op, a, b),
            None => a.clone(),
        };
        vec![view("solid", vec![solid("main", &s, None)])]
    } else if let (Some(sew), Some(faces)) = (&c.exact.sew, loose_faces(a)) {
        // Each face as a thin plate pulled out from the prism along its normal, as an exploded
        // drawing would; the faces written inside out in the second tone.
        let plates = faces
            .into_iter()
            .enumerate()
            .map(|(k, (plate, out))| {
                let role = if sew.flipped.get(k).copied().unwrap_or(false) {
                    "alt"
                } else {
                    "main"
                };
                let m = [0, 1, 2].map(|r| {
                    let mut row = [0.0; 4];
                    row[r] = 1.0;
                    row[3] = out[r];
                    row
                });
                solid(role, &plate, Some(m))
            })
            .collect();
        vec![
            own("sewn", "The solid the kernel sewed the faces into.", a),
            toned(
                "loose faces",
                "Each face is written on its own, apart from its neighbours by up to 0.0001 mm; faces in the second tone are written inside out. Drawn pulled apart.",
                "written inside out",
                plates,
            ),
        ]
    } else if !c.exact.sides.is_empty() {
        vec![noted(
            "solid",
            "Each probe is a point on the surface and, where the surface has a normal, points 0.01 mm inside and outside it, drawn spread apart; the kernel must say which side each is on.",
            vec![solid("main", a, None)],
        )]
    } else if let Some(f) = c.exact.fixture.as_ref().and_then(|x| x.feature.as_ref()) {
        // A solid read and then blended: the blend is the case's result, the solid read before it.
        extra["points"] = json!(f.points);
        vec![
            own(
                "after",
                "The kernel's blend of the solid it read; dots mark the edges the act names.",
                b,
            ),
            own("before", "The solid the kernel read from the file.", a),
        ]
    } else if c.step {
        vec![own("read", "The solid the kernel read from the file.", a)]
    } else if c.exact.sew.is_some() {
        vec![own("sewn", "The solid the kernel sewed the faces into.", a)]
    } else if a == b {
        vec![view("solid", vec![solid("main", a, None)])]
    } else {
        let mut v = booleans(a, b, c.test.starts_with("constructions/"));
        v.extend(boolean_derived(c));
        v
    };
    finish_views(c, extra, v)
}

/// The plane a boolean case's drawing is best cut at to show what its outside hides, as a point
/// and a normal: through the middle of the operand whose box lies inside the other's, across the
/// other's own axis, so the cut meets a void however the case is turned. None where neither box
/// holds the other.
pub fn section(c: &Case) -> Option<(Vec3, Vec3)> {
    if !c.test.starts_with("booleans/")
        || c.feature.is_some()
        || c.exact.chain.is_some()
        || c.a == c.b
    {
        return None;
    }
    let (Shape::Prim(a), Shape::Prim(b)) = (&c.a, &c.b) else {
        return None;
    };
    let (ba, bb) = (oracle::bounds(&c.a)?, oracle::bounds(&c.b)?);
    // A tool that touches the skin fills the box to within rounding.
    let holds = |o: oracle::Bounds, i: oracle::Bounds| {
        let slack = 1e-9 * (0..3).map(|k| o.1[k] - o.0[k]).fold(0.0, f64::max);
        (0..3).all(|k| o.0[k] - slack <= i.0[k] && i.1[k] <= o.1[k] + slack)
    };
    let (outer, inner) = if holds(ba, bb) {
        (a, bb)
    } else if holds(bb, ba) {
        (b, ba)
    } else {
        return None;
    };
    let middle = [0, 1, 2].map(|k| 0.5 * (inner.0[k] + inner.1[k]));
    Some((middle, outer.frame().z))
}

/// Tests whose blends lie on the floor of a pocket open to `+z`, which the viewer's usual view,
/// from about 30° above, hides behind the pocket's near wall.
const POCKET_FLOORS: &[&str] = &["fillets/pocket-floor-loop"];

/// The direction a case is best seen from, toward the eye, where the usual one hides what it is
/// about: for a pocket's floor, from 85° above, turned as the usual view is. The near wall then
/// hides a band of the floor a twelfth of the pocket's depth wide, under 0.9 mm in pockets at
/// most 10 deep, narrower than any round on their floors.
fn look_into(c: &Case) -> Option<Vec3> {
    if !POCKET_FLOORS.contains(&c.test) {
        return None;
    }
    // The viewer's usual turn about `z`, as its home view has it.
    let yaw = -std::f64::consts::FRAC_PI_4 - 0.35;
    let pitch = 85f64.to_radians();
    Some([
        pitch.cos() * yaw.cos(),
        pitch.cos() * yaw.sin(),
        pitch.sin(),
    ])
}

fn finish_views(c: &Case, mut extra: Value, v: Vec<Value>) -> Value {
    // The answers a point query is checked against, laid over whichever view the case draws.
    let e = &c.exact;
    if !e.closest.is_empty() {
        let at = |(p, d, foot): &(Vec3, f64, Option<Vec3>)| json!({"at": p, "distance": d, "foot": foot});
        extra["closest"] = e.closest.iter().map(at).collect();
    }
    if !e.sides.is_empty() {
        let at = |(p, side): &(Vec3, crate::model::Side)| json!({"at": p, "side": side.word()});
        extra["sides"] = e.sides.iter().map(at).collect();
    }
    if let Some(n) = &e.normals {
        let at = |(p, normal): &(Vec3, Option<Vec3>)| json!({"at": p, "n": normal});
        extra["normals"] = n.points.iter().map(at).collect();
    }
    if extra["look"].is_null()
        && let Some(look) = look_into(c)
    {
        extra["look"] = json!(look);
    }
    extra["cell"] = json!(cell(&c.a, &c.b, c));
    extra["views"] = Value::Array(v);
    extra["shapes"] =
        TABLE.with(|t| Value::Array(t.borrow_mut().drain(..).map(|(_, v)| v).collect()));
    extra
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_lay_over_every_query_answer_the_case_holds() {
        let mut seen = [0; 4];
        for c in crate::generate::cases(1) {
            let spec = views(&c);
            let e = &c.exact;
            if !e.closest.is_empty() {
                seen[0] += 1;
                let got = spec["closest"].as_array().expect(&c.id);
                assert_eq!(got.len(), e.closest.len(), "{}", c.id);
                for (g, (at, d, foot)) in got.iter().zip(&e.closest) {
                    assert_eq!(g["at"], json!(at), "{}", c.id);
                    assert_eq!(g["distance"], json!(d), "{}", c.id);
                    assert_eq!(g["foot"], json!(foot), "{}", c.id);
                }
            }
            if !e.sides.is_empty() {
                seen[1] += 1;
                let got = spec["sides"].as_array().expect(&c.id);
                assert_eq!(got.len(), e.sides.len(), "{}", c.id);
                for (g, (at, side)) in got.iter().zip(&e.sides) {
                    assert_eq!(g["at"], json!(at), "{}", c.id);
                    assert_eq!(g["side"], side.word(), "{}", c.id);
                }
            }
            if let Some(n) = &e.normals {
                seen[2] += 1;
                let got = spec["normals"].as_array().expect(&c.id);
                assert_eq!(got.len(), n.points.len(), "{}", c.id);
                for (g, (at, normal)) in got.iter().zip(&n.points) {
                    assert_eq!(g["at"], json!(at), "{}", c.id);
                    assert_eq!(g["n"], json!(normal), "{}", c.id);
                }
            }
            if let Some(asm) = &e.assembly {
                seen[3] += 1;
                let pairs: Vec<[usize; 2]> = asm.clashes.iter().map(|x| [x.i, x.j]).collect();
                assert_eq!(spec["clashes"], json!(pairs), "{}", c.id);
                // Only a part that clashes with another is drawn in the second tone.
                let parts = spec["views"][0]["solids"].as_array().unwrap();
                for (k, s) in parts.iter().enumerate() {
                    let clashes = pairs.iter().any(|p| p.contains(&k));
                    assert_eq!(
                        s["role"],
                        if clashes { "alt" } else { "main" },
                        "{} {k}",
                        c.id
                    );
                }
            }
        }
        assert!(seen.iter().all(|&n| n > 0), "{seen:?}");
    }

    #[test]
    fn every_view_drawn_in_two_tones_names_its_second() {
        let mut seen = std::collections::BTreeSet::new();
        for c in crate::generate::cases(1) {
            let spec = views(&c);
            for v in spec["views"].as_array().unwrap() {
                let solids = v["solids"].as_array().unwrap();
                let two = solids.iter().any(|s| s["role"] == "alt");
                let alt = v["alt"].as_str();
                assert_eq!(two, alt.is_some(), "{} {}", c.id, v["name"]);
                if let Some(a) = alt {
                    assert!(!a.is_empty(), "{}", c.id);
                    seen.insert(a.to_string());
                }
            }
        }
        // Loose faces, an assembly's clashing parts, a split, a mirror, and a pattern's tools.
        assert_eq!(seen.len(), 5, "{seen:?}");
    }

    #[test]
    fn a_case_whose_runner_makes_a_solid_opens_on_the_kernel_s_own_result() {
        // Where no one shape is right, or the suite's shape is only what the result should match,
        // the drawing is what the kernel made: never a shape of the suite's standing in for it.
        let mut seen: std::collections::BTreeMap<&str, usize> = Default::default();
        for c in crate::generate::cases(1) {
            let spec = views(&c);
            let v = spec["views"].as_array().unwrap();
            let e = &c.exact;
            let kind = if c.refuse {
                None
            } else if e.sound.is_some() && c.feature.is_some() {
                Some(("open", "result"))
            } else if e.loft.is_some() {
                Some(("loft", "result"))
            } else if e.mirror.is_some() {
                Some(("mirror", "result"))
            } else if e.sew.is_some() {
                Some(("sew", "sewn"))
            } else if c
                .exact
                .fixture
                .as_ref()
                .is_some_and(|f| f.feature.is_some())
            {
                Some(("blend of a read", "after"))
            } else if c.step {
                Some(("step", "read"))
            } else {
                None
            };
            let Some((kind, name)) = kind else {
                // Elsewhere a view's shape is the suite's, built by the kernel where its runner
                // kept nothing of its own.
                assert!(v.iter().all(|x| x.get("own").is_none()), "{}", c.id);
                continue;
            };
            *seen.entry(kind).or_default() += 1;
            assert_eq!(v[0]["name"], name, "{}", c.id);
            assert_eq!(v[0]["own"], true, "{}", c.id);
            // A blend of a solid read shows that solid, as the kernel read it, before it.
            let before = usize::from(kind == "blend of a read");
            assert!(
                v[1 + before..].iter().all(|x| x.get("own").is_none()),
                "{}",
                c.id
            );
        }
        assert_eq!(seen.len(), 6, "{seen:?}");
        let few = seen.iter().filter(|(k, _)| **k != "blend of a read");
        assert!(few.into_iter().all(|(_, &n)| n >= 10), "{seen:?}");
        assert!(seen["blend of a read"] > 0, "{seen:?}");
    }

    #[test]
    fn a_part_is_one_view_of_the_finished_part_and_other_chains_keep_before_and_after() {
        let (mut parts, mut chains) = (0, 0);
        for c in crate::generate::cases(1) {
            if c.exact.chain.is_none() {
                continue;
            }
            let spec = views(&c);
            let v = spec["views"].as_array().unwrap();
            let names: Vec<&str> = v.iter().map(|x| x["name"].as_str().unwrap()).collect();
            if c.test.starts_with("parts/") {
                parts += 1;
                assert_eq!(names, ["part"], "{}", c.id);
                let solids = v[0]["solids"].as_array().unwrap();
                assert_eq!(solids.len(), 1, "{}", c.id);
                assert_eq!(solids[0]["role"], "main", "{}", c.id);
            } else {
                chains += 1;
                assert_eq!(names, ["after", "before"], "{}", c.id);
            }
        }
        assert!(parts > 0 && chains > 0, "{parts} {chains}");
    }

    #[test]
    fn a_void_is_cut_through_the_operand_inside_across_the_other_s_axis() {
        let mut seen = 0;
        for c in crate::generate::cases(1) {
            // A ball in a ring's tube is cut across the ring's axis through the ball's centre.
            let in_tube = c.test == "booleans/touching/ball-in-a-ring-tube-along-a-meridian"
                && matches!(&c.b, Shape::Prim(Primitive::Sphere { radius, .. }) if *radius > 1.5);
            if c.test != "booleans/touching/void-touching-the-skin" && !in_tube {
                continue;
            }
            seen += 1;
            let (o, n) = section(&c).expect(&c.id);
            let inner = oracle::bounds(&c.b).unwrap();
            for (k, x) in o.iter().enumerate() {
                assert!(
                    (x - 0.5 * (inner.0[k] + inner.1[k])).abs() < 1e-12,
                    "{}",
                    c.id
                );
            }
            let Shape::Prim(a) = &c.a else { panic!() };
            assert_eq!(n, a.frame().z, "{}", c.id);
            assert!(
                oracle::contains(&c.a, o),
                "{}: the cut misses the solid",
                c.id
            );
        }
        assert!(seen > 0);
    }

    #[test]
    fn a_boolean_case_shows_each_result_a_check_built_again_and_moves_the_moved_one_back() {
        let mut seen = 0;
        for c in crate::generate::cases(1) {
            let spec = views(&c);
            let v = spec["views"].as_array().unwrap();
            let Some(moved) = v.iter().find(|x| x["name"] == "moved a ∩ moved b") else {
                continue;
            };
            seen += 1;
            assert_eq!(moved["derived"], json!(["B6", "B12"]), "{}", c.id);
            // The motion back undoes the case's motion at any point.
            let m: [[f64; 4]; 3] = serde_json::from_value(moved["unmove"].clone()).unwrap();
            let p = c.motion.point([1.0, -2.0, 3.5]);
            let back = [0, 1, 2].map(|i| (0..3).map(|j| m[i][j] * p[j]).sum::<f64>() + m[i][3]);
            for (b, w) in back.iter().zip([1.0, -2.0, 3.5]) {
                assert!((b - w).abs() < 1e-9, "{}: {back:?}", c.id);
            }
            let derived: Vec<&Value> = v.iter().filter(|x| x["derived"].is_array()).collect();
            let names: Vec<&str> = derived
                .iter()
                .map(|x| x["name"].as_str().unwrap())
                .collect();
            assert_eq!(
                names,
                [
                    "moved a ∩ moved b",
                    "a ∪ b from STEP",
                    "a ∖ b from STEP",
                    "b ∖ a from STEP",
                    "a ∩ b again"
                ],
                "{}",
                c.id
            );
            // They come after the case's own views, so a drawing never opens on one.
            assert!(v[0]["derived"].is_null(), "{}", c.id);
        }
        assert!(seen > 100, "{seen}");
    }

    /// A round base's feature case shows the act on the base turned about its axis, for B43,
    /// where the result lies as the first does, so nothing moves it back.
    #[test]
    fn a_round_base_s_feature_case_shows_the_act_on_its_base_turned() {
        let (mut round, mut square) = (0, 0);
        for c in crate::generate::cases(1) {
            let (Some(f), Shape::Prim(base)) = (&c.feature, &c.a) else {
                continue;
            };
            if c.refuse || c.exact.sound.is_some() {
                continue;
            }
            let spec = views(&c);
            let turned: Vec<&Value> = spec["views"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| v["derived"] == json!(["B43"]))
                .collect();
            let spins = crate::run::seam_spins(base, f);
            if f.act == crate::generate::Act::FilletVariable || spins.is_empty() {
                assert!(turned.is_empty(), "{}", c.id);
                square += 1;
                continue;
            }
            round += 1;
            let names: Vec<String> = spins
                .iter()
                .map(|(what, _)| format!("after, turned {what}"))
                .collect();
            let got: Vec<&str> = turned.iter().map(|v| v["name"].as_str().unwrap()).collect();
            assert_eq!(got, names, "{}", c.id);
            assert!(turned.iter().all(|v| v["unmove"].is_null()), "{}", c.id);
        }
        assert!(round > 20 && square > 20, "{round} {square}");
    }

    /// A pocket's floor is seen from high above, so the near wall does not hide the rounds on it:
    /// beside each named floor edge, the floor 1 mm out from its wall, under the narrowest round,
    /// has a clear way toward the eye.
    #[test]
    fn a_pocket_floor_case_is_seen_from_above_into_the_pocket() {
        let mut seen = 0;
        for c in crate::generate::cases(1) {
            if !POCKET_FLOORS.contains(&c.test) {
                assert!(look_into(&c).is_none());
                continue;
            }
            seen += 1;
            let spec = views(&c);
            let look: Vec3 = serde_json::from_value(spec["look"].clone()).unwrap();
            assert!(look[2] > 0.99, "{}: {look:?}", c.id);
            let named: Vec<Vec3> = match (&c.feature, &c.exact.chain) {
                (Some(f), _) => f.points.clone(),
                (None, Some(steps)) => steps
                    .iter()
                    .flat_map(|s| match s {
                        crate::generate::Step::Act(f) => f.points.clone(),
                        _ => Vec::new(),
                    })
                    .collect(),
                _ => Vec::new(),
            };
            let Some((lo, hi)) = oracle::bounds(&c.a) else {
                continue;
            };
            let far = (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt();
            let seen_from = |q: Vec3| {
                (0..=400).all(|i| {
                    let t = far * i as f64 / 400.0;
                    !oracle::contains(&c.a, [0, 1, 2].map(|k| q[k] + t * look[k]))
                })
            };
            assert!(!named.is_empty(), "{}", c.id);
            for p in &named {
                // The floor 1 mm out from the wall, on whichever side of the edge the pocket is.
                let open: Vec<Vec3> = [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]]
                    .iter()
                    .map(|d| [p[0] + d[0], p[1] + d[1], p[2] + 1e-3])
                    .filter(|&q| !oracle::contains(&c.a, q))
                    .collect();
                assert!(
                    open.iter().any(|&q| seen_from(q)),
                    "{}: the floor beside {p:?} is hidden",
                    c.id
                );
            }
        }
        assert!(seen > 0);
    }

    #[test]
    fn a_curvature_case_lays_over_each_point_its_foot_normal_and_principal_direction() {
        let mut seen = 0;
        for c in crate::generate::cases(1) {
            let Some(cv) = &c.exact.curvature else {
                continue;
            };
            seen += 1;
            let got = views(&c)["curvature"].as_array().expect(&c.id).clone();
            assert_eq!(got.len(), cv.points.len(), "{}", c.id);
            for (g, k) in got.iter().zip(&cv.want) {
                let v = |key: &str| -> Vec3 {
                    let a = g[key].as_array().unwrap();
                    [0, 1, 2].map(|i| a[i].as_f64().unwrap())
                };
                let (n, d) = (v("n"), v("d1"));
                let dot = n[0] * d[0] + n[1] * d[1] + n[2] * d[2];
                let len = |x: Vec3| (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
                assert!(
                    (len(n) - 1.0).abs() < 1e-9 && (len(d) - 1.0).abs() < 1e-9,
                    "{}",
                    c.id
                );
                assert!(dot.abs() < 1e-9, "{}: d1 not square to n", c.id);
                assert_eq!(g["k"], json!(k), "{}", c.id);
            }
        }
        assert!(seen > 0);
    }
}
