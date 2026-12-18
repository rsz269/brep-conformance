//! The runner: each case's operations through a kernel adapter, the contract's checks on what
//! came back, and the run's results as JSON.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::time::Instant;

use serde_json::{Value, json};

pub use brep_protocol::{Kernel, Kind, Measure, Op, Refusal, Remote, TimedOut};

use std::collections::BTreeMap;

use crate::generate::{
    Act, Assembly, Case, Clash, Feature, LoftThrough, Many, Mirror, Normals, Sound,
};
use crate::model::{Primitive, Shape, Vec3};
use crate::{mass, oracle};

mod export;

pub use export::{EXPORT_TOLERANCE, Exports};

/// The suite's release and the contract version its checks implement.
pub const SUITE_VERSION: &str = "3.1.0";
pub const CONTRACT_VERSION: &str = "3.1.0";
/// The version of the results file and of the flat report, as
/// [doc/formats.md](../../doc/formats.md) gives them: raised when a field is removed or changes
/// what it means, and not when one is added.
pub const RESULTS_FORMAT: u32 = 1;

/// Families whose features can be thinner than the ray march sees, or touch: B26 skips them.
const THIN: [&str; 26] = [
    "touching",
    "line-contact",
    "thin-solids",
    "nearly",
    "shaved",
    "near-coincident",
    "inscribed",
    "parallel-cylinders",
    "spline-prisms",
    "scaled",
    // Gaps, slivers and caps a millionth across, and solids touching at a point or along a curve.
    "pole-cuts",
    "apex-cuts",
    "millionth",
    "near-breaking",
    "past-cylinder-top",
    "ring-tube",
    "touching-skin",
    "rod-nodes",
    "hair-apart",
    "beside-rod",
    "parallel-cuts",
    "off-bore",
    "spheroids",
    "lemons-and-apples",
    "paraboloid-tips",
    "key-in-pocket",
];

/// How near two answers of a kernel lie and are one: two meetings of a ray with the faces at an
/// edge, or the ends of two pieces of a section where they join, mm.
pub const SAME: f64 = 10.0 * TOLERANCE;

/// A ray's crossings from what [`Kernel::raycast`] lists: in order, meetings within [`SAME`] of
/// each other one crossing, each as a multiple of the direction's length.
pub fn crossings(mut hits: Vec<f64>, direction: Vec3) -> Vec<f64> {
    let len = direction.iter().map(|x| x * x).sum::<f64>().sqrt();
    hits.sort_by(f64::total_cmp);
    hits.dedup_by(|later, kept| *later - *kept <= SAME);
    hits.into_iter().map(|t| t / len).collect()
}

/// A section's pieces joined end to end into closed curves, each without its last point's
/// return to the first. An end that no other end lies within [`SAME`] of is an error.
pub fn chained(pieces: Vec<Vec<Vec3>>) -> Result<Vec<Vec<Vec3>>, String> {
    let near = |p: Vec3, q: Vec3| (0..3).map(|i| (p[i] - q[i]).powi(2)).sum::<f64>().sqrt() <= SAME;
    if let Some(p) = pieces.iter().find(|p| p.len() < 2) {
        return Err(format!("a piece of {} points", p.len()));
    }
    let mut left: Vec<Vec<Vec3>> = pieces;
    let mut loops = Vec::new();
    while let Some(mut run) = left.pop() {
        while !(run.len() > 2 && near(run[0], run[run.len() - 1])) {
            let end = run[run.len() - 1];
            let Some(i) = left
                .iter()
                .position(|p| near(p[0], end) || near(p[p.len() - 1], end))
            else {
                return Err(format!("a piece ends at {end:?}, where no other begins"));
            };
            let mut next = left.swap_remove(i);
            if !near(next[0], end) {
                next.reverse();
            }
            run.extend(next.into_iter().skip(1));
        }
        run.pop();
        loops.push(run);
    }
    Ok(loops)
}

fn apply(m: &[[f64; 4]; 3], p: Vec3) -> Vec3 {
    [0, 1, 2].map(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3])
}

/// The chord tolerance a mesh is asked for, mm.
const MESH_TOLERANCE: f64 = 0.01;

/// Whether a mesh is closed with every edge used once each way round (so its triangles face
/// consistently), and the volume it bounds.
pub(crate) fn mesh_check(m: &brep_protocol::Mesh) -> (bool, f64) {
    let m = &welded(m);
    let mut edges: std::collections::HashMap<(u32, u32), i32> = std::collections::HashMap::new();
    let mut volume = 0.0;
    // About a point of the mesh: about the origin each term of a part far from it is the small
    // difference of products of its coordinates, and rounding swamps the volume.
    let o = m.positions.first().copied().unwrap_or([0.0; 3]);
    for t in &m.triangles {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
        let [p, q, r] = t.map(|i| {
            let x = m.positions[i as usize];
            [x[0] - o[0], x[1] - o[1], x[2] - o[2]]
        });
        volume += (p[0] * (q[1] * r[2] - q[2] * r[1]) - p[1] * (q[0] * r[2] - q[2] * r[0])
            + p[2] * (q[0] * r[1] - q[1] * r[0]))
            / 6.0;
    }
    let mut count: std::collections::HashMap<(u32, u32), usize> = std::collections::HashMap::new();
    for t in &m.triangles {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            *count.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    let closed = edges.values().all(|&n| n == 0) && count.values().all(|&n| n % 2 == 0);
    (closed, volume)
}

/// The mesh with positions within [`SAME`] of each other made one vertex, and the triangles that
/// leaves with two corners at one vertex taken out: a kernel may mesh each face on its own.
fn welded(m: &brep_protocol::Mesh) -> brep_protocol::Mesh {
    let cell = |p: Vec3| p.map(|x| (x / (4.0 * SAME)).floor() as i64);
    let mut grid: std::collections::HashMap<[i64; 3], Vec<u32>> = std::collections::HashMap::new();
    let mut positions: Vec<Vec3> = Vec::new();
    let mut to = Vec::with_capacity(m.positions.len());
    for &p in &m.positions {
        let c = cell(p);
        let mut found = None;
        'near: for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let key = [c[0] + dx, c[1] + dy, c[2] + dz];
                    for &i in grid.get(&key).into_iter().flatten() {
                        let q = positions[i as usize];
                        if (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f64>().sqrt() <= SAME {
                            found = Some(i);
                            break 'near;
                        }
                    }
                }
            }
        }
        to.push(found.unwrap_or_else(|| {
            positions.push(p);
            let i = positions.len() as u32 - 1;
            grid.entry(c).or_default().push(i);
            i
        }));
    }
    let triangles = m
        .triangles
        .iter()
        .map(|t| t.map(|i| to[i as usize]))
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0])
        .collect();
    brep_protocol::Mesh::new(positions, triangles)
}

/// Sample points a case's intersection is estimated and classified on.
const SAMPLES: usize = 4096;

/// How an operation that did not complete ended.
#[derive(Clone, Debug)]
enum Ran {
    Refused(Refusal),
    TimedOut(String),
    Crashed(String),
}

impl Ran {
    fn outcome(&self) -> Outcome {
        match self {
            // A kernel that cannot do what is asked is not judged on it.
            Ran::Refused(r) if r.kind == Kind::Unsupported => Outcome::Unsupported,
            Ran::Refused(_) => Outcome::Refused,
            Ran::TimedOut(_) => Outcome::Timeout,
            Ran::Crashed(_) => Outcome::Crash,
        }
    }

    /// What the kernel said: a refusal's kind, then its reason.
    fn message(&self) -> String {
        match self {
            Ran::Refused(r) => r.to_string(),
            Ran::TimedOut(m) | Ran::Crashed(m) => m.clone(),
        }
    }
}

/// Worst last: a refusal declines, a timeout never answers, a failed check misleads, and a crash
/// takes the operation down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    Pass,
    /// The kernel does not offer a function the case needs: no judgement either way.
    Unsupported,
    Refused,
    Timeout,
    Fail,
    Crash,
}

impl Outcome {
    pub fn word(self) -> &'static str {
        match self {
            Outcome::Pass => "pass",
            Outcome::Unsupported => "unsupported",
            Outcome::Refused => "refused",
            Outcome::Timeout => "timeout",
            Outcome::Fail => "fail",
            Outcome::Crash => "crash",
        }
    }
}

/// [`attempt`], with how long the call took, in ms. A refusal is timed as a build is, so a case
/// passed by refusing records the time of the call it refused.
fn clocked<T>(f: impl FnOnce() -> Result<T, Refusal>) -> (Result<T, Ran>, f64) {
    let t = Instant::now();
    let r = attempt(f);
    (r, t.elapsed().as_secs_f64() * 1e3)
}

fn attempt<T>(f: impl FnOnce() -> Result<T, Refusal>) -> Result<T, Ran> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(Ran::Refused(e)),
        Err(p) => {
            if let Some(t) = p.downcast_ref::<TimedOut>() {
                return Err(Ran::TimedOut(t.0.clone()));
            }
            let msg = p
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "panic".into());
            Err(Ran::Crashed(msg))
        }
    }
}

/// Whether `s` holds each point, by the kernel's classifier. `None` where the kernel has no
/// classifier for them, which leaves a check out. The reason where it has one that gave no answer:
/// a membership the kernel could not give is a check failed, not a check passed over.
fn placed<K: Kernel>(k: &mut K, s: &K::Solid, pts: &[Vec3]) -> Option<Result<Vec<bool>, String>> {
    match attempt(|| k.holds(s, pts)) {
        Ok(got) => Some(Ok(got)),
        Err(e) if e.outcome() == Outcome::Unsupported => None,
        Err(e) => Some(Err(unplaced(&e.message()))),
    }
}

/// How far from the exact boundary a sample point's answer is excused: `classify` may answer "on"
/// out to this distance, and "on" folds to in, so either answer there is allowed (#150).
const EXCUSED: f64 = 10.0 * TOLERANCE;

/// Points the kernel placed: how many it placed otherwise than `truth`, the exact solid `holds`
/// does, leaving out the points within [`EXCUSED`] of its boundary; and how many it placed
/// otherwise there, excused. B9, B15, B22, B25, B32, B34 and B36 count this way. The first
/// [`MARKED`] points placed wrongly, those excused left out, go with the next check recorded.
fn misplaced(
    pts: &[Vec3],
    got: &[bool],
    truth: &[bool],
    holds: impl Fn(Vec3) -> bool,
) -> (usize, usize) {
    let (mut off, mut excused) = (0, 0);
    let mut wrong = Vec::new();
    for ((&p, &g), &t) in pts.iter().zip(got).zip(truth) {
        if g != t {
            if oracle::near_boundary(&holds, p, EXCUSED) {
                excused += 1;
            } else {
                off += 1;
                if wrong.len() < MARKED {
                    wrong.push(json!({"p": p, "got": g, "want": t}));
                }
            }
        }
    }
    PLACES.with(|m| m.borrow_mut().points = wrong);
    (off, excused)
}

/// The words a count of points placed differently ends with: how many of them were excused.
fn excused_words(excused: usize) -> String {
    if excused == 0 {
        String::new()
    } else {
        format!(", {excused} more within 10ε of the boundary excused")
    }
}

/// The point `m` maps to `x`: the suite asks the kernel at mapped points, and holds them to the
/// exact solid at their preimage. `None` for a singular matrix.
fn unapply(m: &[[f64; 4]; 3], x: Vec3) -> Option<Vec3> {
    let a = |i: usize, j: usize| m[i][j];
    let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1))
        - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
        + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let b = [0, 1, 2].map(|i| x[i] - m[i][3]);
    // Cramer's rule: each coordinate is the determinant with its column replaced by `b`.
    Some([0, 1, 2].map(|j| {
        let c = |i: usize, k: usize| if k == j { b[i] } else { a(i, k) };
        (c(0, 0) * (c(1, 1) * c(2, 2) - c(1, 2) * c(2, 1))
            - c(0, 1) * (c(1, 0) * c(2, 2) - c(1, 2) * c(2, 0))
            + c(0, 2) * (c(1, 0) * c(2, 1) - c(1, 1) * c(2, 0)))
            / det
    }))
}

fn unplaced(why: &str) -> String {
    format!("classify gave no answer: {why}")
}

/// What the suite sends in a primitive's place: its extrusion or revolution, when the kernel lists
/// the primitive's constructor as unsupported and offers the other.
fn stand_in(unsupported: &[String], p: &Primitive) -> Option<Primitive> {
    let lacks = |q: &Primitive| unsupported.iter().any(|u| u == q.kind());
    if !lacks(p) {
        return None;
    }
    p.stand_in().filter(|q| !lacks(q))
}

/// Whether the kernel can make the primitive, by its constructor or by its stand-in.
fn makes(unsupported: &[String], p: &Primitive) -> bool {
    !unsupported.iter().any(|u| u == p.kind()) || stand_in(unsupported, p).is_some()
}

/// The image of the primitive `p`, made as `a`, in the mirror `m`: by the kernel's `transform`,
/// or, where the kernel says it has no mirror, the mirrored primitive made in its place. A case
/// about a boolean or a fillet across a mirror does not turn on whether the kernel can mirror.
fn mirror_image<K: Kernel>(
    k: &mut K,
    p: &Primitive,
    a: &K::Solid,
    m: [[f64; 4]; 3],
) -> Result<K::Solid, Refusal> {
    match k.transform(a, m) {
        Err(r) if r.kind == Kind::Unsupported => match p.mirrored(&m) {
            Some(q) => construct(k, &q),
            None => Err(r),
        },
        made => made,
    }
}

/// Whether the kernel can make every primitive of the shape.
fn makes_all(unsupported: &[String], s: &Shape) -> bool {
    match s {
        Shape::Prim(p) => makes(unsupported, p),
        Shape::Bool(_, a, b) => makes_all(unsupported, a) && makes_all(unsupported, b),
    }
}

/// The functions of the protocol the kernel does not offer: every one its `supports` leaves out.
fn lacks<K: Kernel + ?Sized>(k: &K) -> Vec<String> {
    let offered = k.supports();
    brep_protocol::FUNCTIONS
        .iter()
        .filter(|&&f| !offered.iter().any(|s| s == f))
        .map(|&f| f.to_string())
        .collect()
}

/// Makes a primitive as an operand: a case about a boolean or a fillet does not turn on whether the
/// kernel has a constructor for the solid it starts from.
fn construct<K: Kernel>(k: &mut K, p: &Primitive) -> Result<K::Solid, Refusal> {
    match stand_in(&lacks(k), p) {
        Some(q) => k.make(&q),
        None => k.make(p),
    }
}

/// The constructors this kernel lacks and what the suite sends instead, for the results.
fn stand_ins(unsupported: &[String]) -> Value {
    let f = crate::model::Frame::at([0.0; 3]);
    let each = [
        Primitive::Box {
            frame: f,
            size: [1.0; 3],
        },
        Primitive::Cylinder {
            frame: f,
            radius: 1.0,
            height: 1.0,
        },
        Primitive::Sphere {
            frame: f,
            radius: 1.0,
        },
        Primitive::Torus {
            frame: f,
            major: 2.0,
            minor: 1.0,
        },
        Primitive::Cone {
            frame: f,
            bottom: 1.0,
            top: 0.0,
            height: 1.0,
        },
    ];
    let pairs = each.iter().filter_map(|p| {
        Some((
            p.kind().to_string(),
            json!(stand_in(unsupported, p)?.kind()),
        ))
    });
    Value::Object(pairs.collect())
}

/// Builds an operand with the kernel: a primitive by its constructor, a boolean from its operands.
fn build<K: Kernel>(k: &mut K, s: &Shape) -> Result<K::Solid, Refusal> {
    match s {
        Shape::Prim(p) => construct(k, p),
        Shape::Bool(op, a, b) => {
            let (a, b) = (build(k, a)?, build(k, b)?);
            k.boolean(*op, &a, &b)
        }
    }
}

/// The suite's estimate of how much of `bx` the predicate holds, sampled at `SAMPLES` points:
/// the estimate, the sampling allowance, and the points with their truth.
fn sampled(bx: oracle::Bounds, inside: impl Fn(Vec3) -> bool) -> (f64, f64, Vec<Vec3>, Vec<bool>) {
    sampled_n(bx, SAMPLES, inside)
}

fn sampled_n(
    bx: oracle::Bounds,
    n: usize,
    inside: impl Fn(Vec3) -> bool,
) -> (f64, f64, Vec<Vec3>, Vec<bool>) {
    let pts = oracle::samples(bx, n);
    let truth: Vec<bool> = pts.iter().map(|&p| inside(p)).collect();
    let n = pts.len() as f64;
    let f = truth.iter().filter(|&&t| t).count() as f64 / n;
    let bv = oracle::volume(bx);
    (f * bv, sample_allowance(bv, n, f), pts, truth)
}

/// What a sample of `n` points in a box of volume `bv` may be off by in a volume whose share of
/// the box is `f`. Five standard errors of a random sample bound the even one's, with a floor of
/// two points' share for shapes the sample barely meets.
fn sample_allowance(bv: f64, n: f64, f: f64) -> f64 {
    let f = f.clamp(0.0, 1.0);
    5.0 * bv * (f * (1.0 - f) / n).sqrt() + 2.0 * bv / n
}

/// [`sampled`]'s allowance for a shape whose volume the case states: the larger of the sample's
/// own and the stated share's. A sample that meets a small piece seldom or never has seen too
/// little of it to know its own error; the stated volume says how much there is to miss.
fn stated_allowance(bx: oracle::Bounds, n: usize, own: f64, stated: Option<f64>) -> f64 {
    let bv = oracle::volume(bx);
    stated.map_or(own, |v| own.max(sample_allowance(bv, n as f64, v / bv)))
}

/// What the runner keeps of a result: its measure, and its moments or why the kernel refused them.
struct Got {
    m: Measure,
    mass: Result<mass::Moments, Refusal>,
    /// The kernel offers centroid and inertia and still gave no moments: that refuses the case.
    mass_refused: bool,
}

impl std::ops::Deref for Got {
    type Target = Measure;
    fn deref(&self) -> &Measure {
        &self.m
    }
}

fn got<K: Kernel>(k: &mut K, s: &K::Solid) -> Got {
    let m = k.measure(s);
    let mass = (|| {
        let (c, j) = (k.centroid(s)?, k.inertia(s)?);
        Ok(mass::Moments::from_mass(m.volume, c, j))
    })();
    let offered = !lacks(k).iter().any(|u| u == "centroid" || u == "inertia");
    Got {
        m,
        mass_refused: offered && mass.is_err(),
        mass,
    }
}

#[derive(Clone)]
struct Check {
    clause: &'static str,
    ok: bool,
    detail: String,
    tier: &'static str,
    measures: Value,
    counts: Value,
    places: Places,
}

impl Check {
    /// A check of `clause` with verdict `ok`, taking what was weighed, counted and found wrong
    /// since the last.
    fn taken(clause: &'static str, ok: bool, note: &str) -> Check {
        let tier = tier_of(ok);
        let (measures, counts, detail) = weighed(note);
        Check {
            clause,
            ok,
            detail,
            tier,
            measures,
            counts,
            places: Places::taken(),
        }
    }

    fn to_json(&self) -> Value {
        self.places.clone().onto(
            json!({"clause": self.clause, "ok": self.ok, "tier": self.tier,
                   "measures": self.measures, "counts": self.counts, "detail": self.detail}),
        )
    }
}

/// The bound a measured volume must meet: geometry within the tolerance moves volume by at most the
/// tolerance times the surface area, with a factor for measuring and a relative floor for rounding.
/// The suite's linear tolerance, mm: every kernel is judged against it, whatever it declares.
pub const TOLERANCE: f64 = 1e-7;

/// The tolerances a case is judged at, tightest first, mm. A case's tier is the first at which
/// every one of its checks holds.
pub const TIERS: [f64; 4] = [TOLERANCE, 1e-6, 1e-5, 1e-3];

thread_local! {
    /// The worst error the current case has shown, as a multiple of its bound.
    static WORST: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    /// The tolerance bounds are read at: the suite's, except inside [`tiers`].
    static EPS: std::cell::Cell<f64> = const { std::cell::Cell::new(TOLERANCE) };
    /// What the last [`tiers`] found, until the check it feeds is recorded.
    static JUDGED: std::cell::Cell<Option<[bool; 4]>> = const { std::cell::Cell::new(None) };
    /// What the current check has weighed at the suite's tolerance.
    static MEASURES: std::cell::RefCell<Vec<Weighed>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// What the current check has counted.
    static COUNTS: std::cell::RefCell<Vec<Counted>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// Where the current check found the kernel wrong.
    static PLACES: std::cell::RefCell<Places> =
        const { std::cell::RefCell::new(Places { points: Vec::new(), normals: Vec::new() }) };
}

/// The most places a check records where the kernel was wrong.
const MARKED: usize = 32;

/// Where a check found the kernel wrong, for a reader to see: each sample point it placed on the
/// wrong side, as `p`, the kernel's `got` and the exact `want` (inside or not), and each place its
/// normal is off, as `p` and the `want` and `got` normals, null for none.
#[derive(Clone, Debug, Default)]
struct Places {
    points: Vec<Value>,
    normals: Vec<Value>,
}

impl Places {
    fn taken() -> Places {
        PLACES.with(|m| std::mem::take(&mut *m.borrow_mut()))
    }

    /// `check` with the places it found, where it found any.
    fn onto(self, mut check: Value) -> Value {
        if !self.points.is_empty() {
            check["points"] = Value::Array(self.points);
        }
        if !self.normals.is_empty() {
            check["normals"] = Value::Array(self.normals);
        }
        check
    }
}

/// A quantity a check weighs: its name and its unit.
type Quantity = (&'static str, &'static str);
const VOLUME: Quantity = ("volume", "mm³");
const AREA: Quantity = ("area", "mm²");
const LENGTH: Quantity = ("distance", "mm");
const FIRST: Quantity = ("first moment", "mm⁴");
const SECOND: Quantity = ("second moment", "mm⁵");

/// One measure a check weighed: the error in a quantity against its bound, with the value the
/// kernel gave and the one it should have where the check has both.
#[derive(Clone, Copy, Debug)]
struct Weighed {
    quantity: Quantity,
    ends: Option<(f64, f64)>,
    error: f64,
    bound: f64,
}

impl Weighed {
    fn to_json(self) -> Value {
        let mut v = json!({"measure": self.quantity.0, "unit": self.quantity.1,
                           "error": self.error, "bound": self.bound});
        if let Some((got, want)) = self.ends {
            v["got"] = json!(got);
            v["want"] = json!(want);
        }
        v
    }

    fn sentence(self) -> String {
        let (name, unit) = self.quantity;
        let off = format!(
            "off by {:.3e} of {:.3e} {unit} allowed",
            self.error, self.bound
        );
        match self.ends {
            Some((got, want)) => format!("{name} {got:.9} against {want:.9}, {off}"),
            None => format!("{name} {off}"),
        }
    }
}

/// One count a check took: how many of something there were, and the most there may be, or,
/// where `exact`, how many there must be.
#[derive(Clone, Copy, Debug)]
struct Counted {
    what: &'static str,
    got: usize,
    most: usize,
    exact: bool,
}

impl Counted {
    fn to_json(self) -> Value {
        let limit = if self.exact { "want" } else { "most" };
        json!({"count": self.what, "got": self.got, limit: self.most})
    }

    fn sentence(self) -> String {
        match self.exact {
            true => format!("{} {}, {} expected", self.got, self.what, self.most),
            false => format!("{} {}, {} allowed", self.got, self.what, self.most),
        }
    }
}

/// A bound on an error that grows with the tolerance: `slope · ε + floor`.
#[derive(Clone, Copy, Debug)]
struct Bound {
    slope: f64,
    floor: f64,
}

impl Bound {
    /// A bound of `slope · ε + floor`.
    fn linear(slope: f64, floor: f64) -> Bound {
        Bound { slope, floor }
    }

    /// The bound at the tolerance now in force.
    fn now(self) -> f64 {
        self.slope * EPS.with(|e| e.get()) + self.floor
    }
}

impl From<f64> for Bound {
    fn from(floor: f64) -> Bound {
        Bound { slope: 0.0, floor }
    }
}

impl std::ops::Mul<f64> for Bound {
    type Output = Bound;
    fn mul(self, k: f64) -> Bound {
        Bound {
            slope: self.slope * k,
            floor: self.floor * k,
        }
    }
}

impl<B: Into<Bound>> std::ops::Add<B> for Bound {
    type Output = Bound;
    fn add(self, other: B) -> Bound {
        let other = other.into();
        Bound {
            slope: self.slope + other.slope,
            floor: self.floor + other.floor,
        }
    }
}

/// Whether `got` meets `want` within `bound`, both recorded with the error.
fn meets(quantity: Quantity, got: f64, want: f64, bound: impl Into<Bound>) -> bool {
    let ok = within(quantity, got - want, bound);
    if EPS.with(|e| e.get()) == TOLERANCE {
        MEASURES.with(|m| {
            if let Some(last) = m.borrow_mut().last_mut() {
                last.ends = Some((got, want));
            }
        });
    }
    ok
}

/// Whether there are at most `most` of `what`, the count recorded. A count is not a measure: a
/// check that fails on one judged the shape, not a number.
fn tally(what: &'static str, got: usize, most: usize) -> bool {
    if EPS.with(|e| e.get()) == TOLERANCE {
        COUNTS.with(|c| {
            c.borrow_mut().push(Counted {
                what,
                got,
                most,
                exact: false,
            })
        });
    }
    got <= most
}

/// Whether there are exactly `want` of `what`, the count recorded.
fn same(what: &'static str, got: usize, want: usize) -> bool {
    if EPS.with(|e| e.get()) == TOLERANCE {
        COUNTS.with(|c| {
            c.borrow_mut().push(Counted {
                what,
                got,
                most: want,
                exact: true,
            })
        });
    }
    got == want
}

/// Whether a solid's Betti numbers are the ones expected: its pieces, tunnels and voids, each
/// count recorded.
fn betti_same(got: [u64; 3], want: [u64; 3]) -> bool {
    let each = ["pieces", "tunnels", "voids"];
    // Every count is recorded, so none is skipped once one differs.
    let mut ok = true;
    for i in 0..3 {
        ok &= same(each[i], got[i] as usize, want[i] as usize);
    }
    ok
}

/// Whether Betti numbers `got` are the closed set's, `want`, or, for a solid that pinches, its
/// interior's; and a note of which were met.
fn betti_either(got: [u64; 3], want: [u64; 3], interior: Option<[u64; 3]>) -> (bool, String) {
    match interior {
        Some(i) if got == i => (true, ", its interior's".to_string()),
        Some(i) => (
            betti_same(got, want),
            format!(", the closed set's; its interior's are {i:?}"),
        ),
        None => (betti_same(got, want), String::new()),
    }
}

/// Whether the kernel's checker found nothing wrong, the number of its issues recorded.
fn valid(issues: &[String]) -> bool {
    tally("checker issues", issues.len(), 0)
}

/// Whether `error` in `quantity` is within `bound`, noting how far over it the case has gone.
fn within(quantity: Quantity, error: f64, bound: impl Into<Bound>) -> bool {
    let bound = bound.into().now();
    if EPS.with(|e| e.get()) == TOLERANCE {
        let ratio = error.abs() / bound;
        WORST.with(|w| {
            w.set(
                w.get()
                    .max(if ratio.is_nan() { f64::INFINITY } else { ratio }),
            )
        });
        MEASURES.with(|m| {
            m.borrow_mut().push(Weighed {
                quantity,
                ends: None,
                error,
                bound,
            })
        });
    }
    error.abs() <= bound
}

/// A check's verdict at each of [`TIERS`], and its verdict at the suite's tolerance as the value.
/// The check recorded next takes its tier from this; `ok` must read its bounds through [`within`]
/// and call no kernel.
fn tiers(ok: impl Fn() -> bool) -> bool {
    let mut at = [false; 4];
    for (i, eps) in TIERS.iter().enumerate().rev() {
        EPS.with(|e| e.set(*eps));
        at[i] = ok();
    }
    judged(at)
}

/// A check's verdict at each of [`TIERS`], judged where [`tiers`] cannot be because it asks the
/// kernel again at each, and its verdict at the suite's tolerance as the value. The check
/// recorded next takes its tier from this, as from [`tiers`].
fn judged(at: [bool; 4]) -> bool {
    JUDGED.with(|j| {
        let before = j.get().unwrap_or([true; 4]);
        j.set(Some(std::array::from_fn(|i| before[i] && at[i])));
    });
    at[0]
}

/// The tier of the check being recorded with verdict `ok`: the tightest tolerance it holds at.
fn tier_of(ok: bool) -> &'static str {
    let at = JUDGED.with(|j| j.take()).unwrap_or([ok; 4]);
    // A verdict the tolerance did not decide holds at every tier or at none.
    let at = if at[0] == ok { at } else { [ok; 4] };
    match at.iter().position(|&held| held) {
        Some(0) => "1e-7",
        Some(1) => "1e-6",
        Some(2) => "1e-5",
        Some(3) => "1e-3",
        _ => "fail",
    }
}

/// What was weighed and counted since the last check, as its record carries them, and the
/// check's sentence: `note`, which says what the check was of, then every measure and count.
fn weighed(note: &str) -> (Value, Value, String) {
    let measures = MEASURES.with(|m| std::mem::take(&mut *m.borrow_mut()));
    let counts = COUNTS.with(|c| std::mem::take(&mut *c.borrow_mut()));
    let said = measures
        .iter()
        .map(|w| w.sentence())
        .chain(counts.iter().map(|c| c.sentence()));
    let note = note.trim_end_matches([' ', ':', ';']);
    let detail = std::iter::once(note.to_string())
        .filter(|n| !n.is_empty())
        .chain(said)
        .collect::<Vec<_>>()
        .join("; ");
    (
        measures.iter().map(|w| w.to_json()).collect(),
        counts.iter().map(|c| c.to_json()).collect(),
        detail,
    )
}

/// One check's record: its clause, verdict, tier, the measures it weighed, a sentence, and where
/// it found the kernel wrong.
fn record(clause: &str, ok: bool, note: impl Into<String>) -> Value {
    let tier = tier_of(ok);
    let (measures, counts, detail) = weighed(&note.into());
    Places::taken().onto(
        json!({"clause": clause, "ok": ok, "tier": tier, "measures": measures, "counts": counts,
               "detail": detail}),
    )
}

fn volume_bound(area: f64, volume: f64) -> Bound {
    Bound::linear(10.0 * area, 1e-9 * volume.abs())
}

fn area_bound(area: f64) -> f64 {
    1e-6 * area.abs() + 1e-9
}

/// [`area_bound`] of a solid of `volume` whose geometry may lie the tolerance off: moved out by
/// `ε` a convex body gains at most `(2/3)·A²/V·ε` of area (Minkowski's `A² ≥ 3V∫H dA`), which on
/// a part microns across is far above the relative bound.
fn area_bound_of(area: f64, volume: f64) -> Bound {
    let slope = if volume > 0.0 {
        10.0 * area * area / volume
    } else {
        0.0
    };
    Bound::linear(slope, area_bound(area))
}

fn b0_primitive(
    check: &mut impl FnMut(&'static str, bool, String),
    name: &str,
    got: &Measure,
    want: &Primitive,
    vb: Bound,
) {
    let (dv, da) = (got.volume - want.volume(), got.area - want.area());
    check(
        "B0",
        tiers(|| within(VOLUME, dv, vb) && within(AREA, da, area_bound(want.area()))),
        name.to_string(),
    );
}

/// Runs one feature case: the blend of `c.a`'s edges, judged against the solid `c.b` it must give.
/// Runs a sound case: the act's result is open within limits, so it is checked against those
/// (Q1–Q5) and not against one answer.
fn run_sound<K: Kernel<Solid: Clone + 'static>>(
    k: &mut K,
    c: &Case,
    f: &Feature,
    sound: &Sound,
) -> Value {
    let mut ops: Vec<Value> = Vec::new();
    let header = |outcome: Outcome, ops: Vec<Value>, checks: Vec<Value>| {
        json!({"id": c.id, "family": c.family, "outcome": outcome.word(), "sound": true,
               "a": c.a.to_json(), "b": c.b.to_json(), "feature": f.to_json(),
               "checks": checks, "ops": ops})
    };
    // A chain's steps before its last, the sound act, make the solid it acts on.
    let before = match &c.exact.chain {
        Some(steps) => &steps[..steps.len().saturating_sub(1)],
        None => &[],
    };
    let unsupported = lacks(k);
    if unsupported.iter().any(|u| u == f.act.word())
        || step_words(before)
            .iter()
            .any(|w| unsupported.iter().any(|u| u == w))
        || (c.exact.chain.is_some() && !makes_all(&unsupported, &c.a))
    {
        return header(Outcome::Unsupported, ops, vec![]);
    }
    let mut checks: Vec<Value> = Vec::new();
    let mut check = |clause: &str, ok: bool, detail: String| {
        checks.push(record(clause, ok, detail));
    };
    let t = Instant::now();
    let made = attempt(|| {
        let mut a = build(k, &c.a)?;
        for st in before {
            a = apply_step(k, &a, st)?;
        }
        act(k, &a, f)
    });
    let ms = t.elapsed().as_secs_f64() * 1e3;
    // Q1: the kernel completes the act.
    let s = match made {
        Ok(s) => s,
        Err(e) => {
            ops.push(
                json!({"op": f.act.word(), "ms": ms, "outcome": e.outcome().word(),
                            "error": e.message()}),
            );
            check("Q1", false, e.message().to_string());
            return header(e.outcome(), ops, checks);
        }
    };
    export::keep("result", "main", &s);
    let m = k.measure(&s);
    ops.push(
        json!({"op": f.act.word(), "ms": ms, "outcome": "done", "volume": m.volume,
                    "area": m.area}),
    );
    check("Q1", true, String::new());
    // A base that is no primitive has no closed-form area: the result's stands in for it.
    let vb = match &c.a {
        Shape::Prim(base) => volume_bound(base.area() + m.area, base.volume()),
        _ => volume_bound(2.0 * m.area, sound.most),
    };
    // Q2: its own checker finds the result valid.
    check("Q2", valid(&m.issues), m.issues.join("; "));
    // Q3: the result has the pieces, tunnels and voids it must.
    if !lacks(k).iter().any(|u| u == "betti") {
        match attempt(|| k.betti(&s)) {
            Ok(b) => check("Q3", betti_same(b, sound.betti), String::new()),
            // A query the kernel has not built for these points leaves its check out.
            Err(e) if e.outcome() == Outcome::Unsupported => {}
            Err(e) => check("Q3", false, e.message().to_string()),
        }
    }
    // Q4: outside the corner, each edge is as a fillet of its own radius makes it.
    if let Some(zone) = &sound.zone {
        // A zone that is a union is taken away a part at a time, so no part need be joined to
        // another it may not touch.
        let outside = attempt(|| {
            let mut outside = s.clone();
            for part in united(zone) {
                let part = build(k, part)?;
                outside = k.difference(&outside, &part)?;
            }
            k.volume(&outside)
        });
        match outside {
            Ok(v) => check(
                "Q4",
                tiers(|| meets(VOLUME, v, sound.outside, vb)),
                format!("outside the corner {v:.9} against {:.9}", sound.outside),
            ),
            // A query the kernel has not built for these points leaves its check out.
            Err(e) if e.outcome() == Outcome::Unsupported => {}
            Err(e) => check("Q4", false, e.message().to_string()),
        }
    }
    // Q6: the blend meets its faces tangentially where it must touch them.
    if !sound.contacts.is_empty() && !lacks(k).iter().any(|u| u == "normal") {
        let pts: Vec<Vec3> = sound.contacts.iter().map(|c| c.0).collect();
        let want: Vec<(Vec3, Option<Vec3>)> =
            sound.contacts.iter().map(|&(p, n)| (p, Some(n))).collect();
        match attempt(|| k.normal(&s, &pts)) {
            Ok(got) => {
                let (ok, off) = normals_judged(&got, &want);
                check(
                    "Q6",
                    ok,
                    format!(
                        "{} of {} contacts off: {}",
                        off.len(),
                        pts.len(),
                        off.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
                    ),
                );
            }
            // A query the kernel has not built for these points leaves its check out.
            Err(e) if e.outcome() == Outcome::Unsupported => {}
            Err(e) => check("Q6", false, e.message().to_string()),
        }
    }
    // Q8: by its seams the blend bends as what it meets does.
    if !sound.probes.is_empty()
        && let Some((ok, detail)) = probes_check(k, &s, &sound.probes)
    {
        check("Q8", ok, detail);
    }
    // Q9: the result holds none of the points it must leave.
    if !sound.away.is_empty() {
        match placed(k, &s, &sound.away) {
            Some(Ok(placed)) => {
                let held = placed.iter().filter(|&&b| b).count();
                check(
                    "Q9",
                    tally("points held that must not be", held, 0),
                    format!("{held} of {} points held", sound.away.len()),
                );
            }
            Some(Err(why)) => check("Q9", false, why),
            None => {}
        }
    }
    // Q10: point for point, the result holds what every acceptable one does and no more than
    // any does.
    if let Some(limits) = &sound.limits {
        let within = sound
            .zone
            .as_ref()
            .and_then(oracle::bounds)
            .or_else(|| oracle::bounds(&c.a));
        match within.map(|bx| attempt(|| crate::sound::between(k, &s, limits, bx))) {
            Some(Ok((ok, detail))) => check("Q10", ok, detail),
            Some(Err(e)) if e.outcome() == Outcome::Unsupported => {}
            Some(Err(e)) => check("Q10", false, e.message().to_string()),
            None => {}
        }
    }
    // Q11 to Q13: across the blend the boundary has no crease; its curvature carries on, where
    // the blend is to carry it; and it is unchanged by what leaves the case unchanged.
    let mut unasked = Vec::new();
    match scans_run(k, &s, &sound.scans) {
        Ok(found) => {
            for (clause, ok, detail) in found {
                check(clause, ok, detail);
            }
        }
        Err(not_run) => unasked = not_run,
    }
    // Q5: the result lies between the fillets at the corner's largest radius and its smallest.
    check(
        "Q5",
        tiers(|| m.volume >= sound.least - vb.now() && m.volume <= sound.most + vb.now()),
        format!(
            "volume {:.9} against [{:.9}, {:.9}]",
            m.volume, sound.least, sound.most
        ),
    );
    checks.extend(unasked);
    let ok = !checks.iter().any(|c| c["ok"] == json!(false));
    header(if ok { Outcome::Pass } else { Outcome::Fail }, ops, checks)
}

/// The parts a shape joins by union, in order: the shape itself where it is no union.
fn united(s: &Shape) -> Vec<&Shape> {
    match s {
        Shape::Bool(Op::Union, a, b) => {
            let mut parts = united(a);
            parts.extend(united(b));
            parts
        }
        _ => vec![s],
    }
}

/// A check the case asks for and the kernel cannot be asked: recorded with why, with no verdict
/// and no tier, so a case does not read as checked there.
fn not_run(clause: &str, why: &str) -> Value {
    json!({"clause": clause, "ok": null, "ran": false, "tier": null, "measures": [],
           "counts": [], "detail": format!("not run: {why}")})
}

/// [`scan_checks`] where the kernel can be asked; where it cannot, the clauses the scans ask for,
/// each recorded as not run.
fn scans_run<K: Kernel>(
    k: &mut K,
    s: &K::Solid,
    scans: &[crate::generate::Scan],
) -> Result<Vec<(&'static str, bool, String)>, Vec<Value>> {
    if scans.is_empty() {
        return Ok(Vec::new());
    }
    let lacking: Vec<&str> = ["raycast", "normal"]
        .into_iter()
        .filter(|f| !offers(k, &[f], &[]))
        .collect();
    let why = if lacking.is_empty() {
        match scan_checks(k, s, scans) {
            Ok(found) => return Ok(found),
            Err(why) => why,
        }
    } else {
        format!("the kernel has no {}", lacking.join(" and no "))
    };
    let mut clauses = vec!["Q11"];
    if scans.iter().any(|sc| sc.curvature) {
        clauses.push("Q12");
    }
    if scans.iter().any(|sc| !sc.same.is_empty()) {
        clauses.push("Q13");
    }
    Err(clauses.into_iter().map(|c| not_run(c, &why)).collect())
}

/// What the scans across a result's blend find: Q11, no crease; Q12, where a scan asks, no jump
/// in curvature; Q13, where a scan names motions, no difference under them. Where the kernel's
/// queries do not reach a scan, as a normal on an edge, why.
fn scan_checks<K: Kernel>(
    k: &mut K,
    s: &K::Solid,
    scans: &[crate::generate::Scan],
) -> Result<Vec<(&'static str, bool, String)>, String> {
    let mut all = crate::sound::Found::default();
    for scan in scans {
        match attempt(|| crate::sound::scan(k, s, scan)) {
            Ok(f) => {
                all.creases.extend(f.creases);
                all.jumps.extend(f.jumps);
                all.lopsided += f.lopsided;
                all.compared += f.compared;
                all.rays += f.rays;
                all.blind += f.blind;
                all.seen += f.seen;
            }
            Err(e) if e.outcome() == Outcome::Unsupported => {
                return Err(format!(
                    "the kernel's queries do not reach it: {}",
                    e.message()
                ));
            }
            Err(e) => return Ok(vec![("Q11", false, e.message().to_string())]),
        }
    }
    let at = |p: &[Vec3]| p.first().map_or(String::new(), |p| format!(" at {p:?}"));
    // A ray seldom lands on an edge, where a kernel may have no answer: one that has none at
    // more than a fiftieth of the points cannot show its blend smooth.
    let shown = 50 * all.blind <= all.seen;
    let mut out = vec![(
        "Q11",
        all.creases.is_empty() && shown,
        format!(
            "{} creases{} by {} rays, {} of {} points without an answer",
            all.creases.len(),
            at(&all.creases),
            all.rays,
            all.blind,
            all.seen
        ),
    )];
    if scans.iter().any(|sc| sc.curvature) {
        out.push((
            "Q12",
            all.jumps.is_empty(),
            format!("{} jumps in curvature{}", all.jumps.len(), at(&all.jumps)),
        ));
    }
    if all.compared > 0 {
        out.push((
            "Q13",
            all.lopsided == 0,
            format!(
                "{} of {} rays stop elsewhere once moved",
                all.lopsided, all.compared
            ),
        ));
    }
    Ok(out)
}

/// One act on a solid, as the feature it names asks.
fn act<K: Kernel>(k: &mut K, s: &K::Solid, f: &Feature) -> Result<K::Solid, Refusal> {
    match f.act {
        Act::Fillet => k.fillet(s, &f.points, f.size),
        Act::OffsetFaces => k.offset_faces(s, &f.points, f.size),
        Act::DeleteFaces => k.delete_faces(s, &f.points),
        Act::MoveFaces => {
            let m = f.matrix.ok_or("a face move needs its motion")?;
            k.move_faces(s, &f.points, m)
        }
        Act::Thicken => k.thicken(s, &f.points, f.size),
        Act::FilletRadii => k.fillet_radii(s, &f.points, &f.radii),
        Act::ChamferDistances => k.chamfer_distances(s, &f.points, &f.radii),
        Act::FilletVariable => {
            let (&[edge, from], &[r_to]) = (f.points.as_slice(), f.radii.as_slice()) else {
                return Err(Refusal::invalid(
                    "a variable fillet names an edge and its starting end",
                ));
            };
            k.fillet_variable(s, edge, from, f.size, r_to)
        }
        Act::ChamferTwo => {
            let (&[edge, face], &[d2]) = (f.points.as_slice(), f.radii.as_slice()) else {
                return Err(Refusal::invalid(
                    "a chamfer of two distances names an edge and a face",
                ));
            };
            k.chamfer_two(s, edge, face, f.size, d2)
        }
        Act::Chamfer => k.chamfer(s, &f.points, f.size),
        Act::FilletG2 => {
            let &[center] = f.radii.as_slice() else {
                return Err(Refusal::invalid("a G2 fillet names its center radius"));
            };
            k.fillet_g2(s, &f.points, f.size, center)
        }
        Act::FilletSetbackG2 => {
            let &[setback] = f.radii.as_slice() else {
                return Err(Refusal::invalid("a set-back fillet names its setback"));
            };
            k.fillet_setback_g2(s, &f.points, f.size, setback)
        }
        Act::FilletConic => {
            let &[rho] = f.radii.as_slice() else {
                return Err(Refusal::invalid("a conic fillet names its rho"));
            };
            k.fillet_conic(s, &f.points, f.size, rho)
        }
        Act::FilletSetback => {
            let &[setback] = f.radii.as_slice() else {
                return Err(Refusal::invalid("a set-back fillet names its setback"));
            };
            k.fillet_setback(s, &f.points, f.size, setback)
        }
        Act::FilletFaces => {
            let &[a, b] = f.points.as_slice() else {
                return Err(Refusal::invalid("a face fillet names two faces"));
            };
            k.fillet_faces(s, a, b, f.size)
        }
        Act::FullRound => {
            let &[a, m, b] = f.points.as_slice() else {
                return Err(Refusal::invalid(
                    "a full round names a side, the middle face and a side",
                ));
            };
            k.full_round(s, a, m, b)
        }
        Act::Offset => k.offset(s, f.size),
        Act::Shell => k.shell(s, &f.points, f.size),
        Act::Draft => {
            let (o, d) = f.pull.ok_or("a draft needs its neutral plane")?;
            k.draft(s, &f.points, o, d, f.size)
        }
    }
}

/// A box round the solid a case must give: its `truth` where it has one, else `b`.
fn want_bounds(c: &Case) -> Option<oracle::Bounds> {
    match &c.exact.truth {
        Some(t) => t.bounds(),
        None => oracle::bounds(&c.b),
    }
}

/// Whether the solid a case must give holds `p`: by its `truth` where it has one, else by `b`.
fn want_holds(c: &Case, p: Vec3) -> bool {
    match &c.exact.truth {
        Some(t) => t.contains(p),
        None => oracle::contains(&c.b, p),
    }
}

/// How far from the first named point B43 brings the seam: 10⁴·ε, well clear of where a point
/// names an edge, and near enough that the seam runs under the act.
const SEAM_CLEAR: f64 = 1e-3;

/// The turns B43 gives a round base about its own axis: the golden angle, and the angle that
/// brings the seam, where the frame's x axis meets the side, round to within
/// [`SEAM_CLEAR`] of the first named point.
/// None for a base that is not round about its axis.
pub(crate) fn seam_spins(base: &Primitive, f: &Feature) -> Vec<(&'static str, f64)> {
    let round = match base {
        Primitive::Cylinder { .. }
        | Primitive::Cone { .. }
        | Primitive::Sphere { .. }
        | Primitive::Torus { .. } => true,
        Primitive::Revolve { angle, .. } => *angle >= std::f64::consts::TAU,
        _ => false,
    };
    let Some(&p) = f.points.first().filter(|_| round) else {
        return Vec::new();
    };
    let fr = base.frame();
    let d = [0, 1, 2].map(|i| p[i] - fr.origin[i]);
    let along = |a: Vec3| a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
    let golden = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    // The seam is brought to within SEAM_CLEAR of the point, along its circle about the axis, and
    // not onto it: a point on a seam lies on an edge where a kernel that splits a closed face has
    // two faces, and naming there is a question the point does not settle.
    let (x, y) = (along(fr.x), along(fr.y));
    let reach = x.hypot(y);
    let clear = if reach > 0.0 {
        (SEAM_CLEAR / reach).min(0.05)
    } else {
        0.0
    };
    vec![
        ("by the golden angle", golden),
        ("to bring the seam beside the edge", y.atan2(x) + clear),
    ]
}

/// How many sample points the result places otherwise than the blended solid holds them, past
/// those excused, of how many: as B15 counts. `None` where the kernel has no classifier, or the
/// case no box.
fn placed_against<K: Kernel>(
    k: &mut K,
    s: &K::Solid,
    c: &Case,
    bx: Option<(oracle::Bounds, oracle::Bounds)>,
) -> Option<Result<(usize, usize, usize), String>> {
    let (x, y) = bx?;
    let lo = [0, 1, 2].map(|i| x.0[i].min(y.0[i]));
    let hi = [0, 1, 2].map(|i| x.1[i].max(y.1[i]));
    let pts = oracle::samples((lo, hi), SAMPLES);
    let holds = |p: Vec3| want_holds(c, p);
    let truth: Vec<bool> = pts.iter().map(|&p| holds(p)).collect();
    Some(placed(k, s, &pts)?.map(|got| {
        let (off, excused) = misplaced(&pts, &got, &truth, holds);
        (off, pts.len(), excused)
    }))
}

/// Whether the suite's membership of `s` is exact to rounding: boxes, cylinders, balls, rings and
/// cones, and prisms and revolutions of lines and arcs, combined. A spline outline is tested from
/// a polygon, and a slab or a swept path by iteration, so their boundary is not known that finely.
fn exactly_held(s: &Shape) -> bool {
    use crate::profile::Seg;
    match s {
        Shape::Bool(_, x, y) => exactly_held(x) && exactly_held(y),
        Shape::Prim(p) => match p {
            Primitive::Box { .. }
            | Primitive::Cylinder { .. }
            | Primitive::Sphere { .. }
            | Primitive::Torus { .. }
            | Primitive::Cone { .. } => true,
            Primitive::Extrude { profile, .. } | Primitive::Revolve { profile, .. } => profile
                .loops
                .iter()
                .flatten()
                .all(|g| matches!(g, Seg::Line { .. } | Seg::Arc { .. })),
            _ => false,
        },
    }
}

/// How many points of the boundary B41 asks about in a feature's result.
const BOUNDARY_POINTS: usize = 64;

/// Points of the exact boundary of the solid `holds` describes: for each pair of consecutive
/// sample points it places on either side, the segment between them halved 60 times, to well
/// under a picometre, and its end inside kept. Up to [`BOUNDARY_POINTS`] of them, each with the
/// segment's direction from its inside end to its outside one, a unit vector across the boundary
/// there for B41's probes.
fn boundary_points(
    pts: &[Vec3],
    truth: &[bool],
    holds: impl Fn(Vec3) -> bool,
) -> Vec<(Vec3, Option<Vec3>)> {
    pts.windows(2)
        .zip(truth.windows(2))
        .filter(|(_, t)| t[0] != t[1])
        .take(BOUNDARY_POINTS)
        .map(|(p, t)| {
            let (mut inside, mut outside) = if t[0] { (p[0], p[1]) } else { (p[1], p[0]) };
            let d = [0, 1, 2].map(|i| outside[i] - inside[i]);
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let across = (len > 0.0).then(|| d.map(|x| x / len));
            for _ in 0..60 {
                let mid = [0, 1, 2].map(|i| 0.5 * (inside[i] + outside[i]));
                if holds(mid) {
                    inside = mid;
                } else {
                    outside = mid;
                }
            }
            (inside, across)
        })
        .collect()
}

/// For each point `p` of the exact boundary, with a unit direction `u` across the boundary there,
/// the index in [`TIERS`] of the tightest tolerance at which the kernel holds it, `None` where it
/// holds at none. `sides` are the kernel's answers for the points. A point it places on the
/// boundary holds at every tier. One it places otherwise holds at tier `t` when it places `p − t·u`
/// and `p + t·u` as the exact solid, `holds`, holds them, or on the boundary: the points that far
/// to either side of it, across the boundary. One classification per tier asks about every point
/// not yet held, tightest first. A point with no direction holds only where it is placed on the
/// boundary.
fn boundary_tiers<K: Kernel>(
    k: &mut K,
    s: &K::Solid,
    on: &[(Vec3, Option<Vec3>)],
    sides: &[crate::model::Side],
    holds: impl Fn(Vec3) -> bool,
) -> Result<Vec<Option<usize>>, Ran> {
    use crate::model::Side;
    let mut tier: Vec<Option<usize>> = sides
        .iter()
        .map(|side| (*side == Side::On).then_some(0))
        .collect();
    for (i, t) in TIERS.iter().enumerate() {
        let open: Vec<(usize, Vec3, Vec3)> = on
            .iter()
            .enumerate()
            .filter(|(j, _)| tier[*j].is_none())
            .filter_map(|(j, (p, u))| u.map(|u| (j, *p, u)))
            .collect();
        if open.is_empty() {
            break;
        }
        let probes: Vec<Vec3> = open
            .iter()
            .flat_map(|(_, p, u)| [-1.0, 1.0].map(|sign| [0, 1, 2].map(|k| p[k] + sign * t * u[k])))
            .collect();
        let got = attempt(|| k.classify(s, &probes))?;
        if got.len() != probes.len() {
            return Err(Ran::Refused(Refusal::new(
                Kind::Failed,
                format!("{} answers for {} points", got.len(), probes.len()),
            )));
        }
        for (n, (j, _, _)) in open.iter().enumerate() {
            let right = |m: usize| got[m] == Side::On || (got[m] == Side::In) == holds(probes[m]);
            if right(2 * n) && right(2 * n + 1) {
                tier[*j] = Some(i);
            }
        }
    }
    Ok(tier)
}

/// Whether every point holds at each of [`TIERS`], from each point's tightest tier: a check of
/// points takes the loosest of its points' tiers, and fails where one holds at none.
fn every_point_at(tiers: &[Option<usize>]) -> [bool; 4] {
    std::array::from_fn(|i| tiers.iter().all(|t| t.is_some_and(|t| t <= i)))
}

/// How many faces, edges and vertices a STEP file holds: its `ADVANCED_FACE`, `EDGE_CURVE` and
/// `VERTEX_POINT` instances. Two writes of one solid by one kernel hold as many of each.
fn step_topology(text: &str) -> [usize; 3] {
    let count = |name: &str| {
        text.match_indices(name)
            .filter(|(i, _)| {
                let after = text[i + name.len()..].trim_start();
                let before = text[..*i].trim_end();
                after.starts_with('(') && before.ends_with('=')
            })
            .count()
    };
    [
        count("ADVANCED_FACE"),
        count("EDGE_CURVE"),
        count("VERTEX_POINT"),
    ]
}

/// What a feature case's result is held to: the shape the act must give, one primitive or a
/// built shape with its closed forms stated, and the bounds they set.
struct Wanted<'c> {
    prim: Option<&'c Primitive>,
    volume: f64,
    /// A case whose result has no closed-form area checks its volume alone.
    area: Option<f64>,
    vb: Bound,
    bx: Option<(oracle::Bounds, oracle::Bounds)>,
    /// How far the base and the result reach from the origin, at most.
    reach: f64,
    case: &'c Case,
}

impl<'c> Wanted<'c> {
    fn of(c: &'c Case, base: &Primitive) -> Wanted<'c> {
        // Where the case has a swept truth, that and the stated figures are the shape, whatever
        // `b` is.
        let prim = match &c.b {
            Shape::Prim(p) if c.exact.truth.is_none() => Some(p),
            _ => None,
        };
        let volume = prim.map_or(c.exact.result_volume.unwrap_or(f64::NAN), |p| p.volume());
        let area = prim.map(|p| p.area()).or(c.exact.result_area);
        // Without one, the base's area stands in for the result's in the volume bound: a blend
        // changes it by little.
        let both = base.area() + area.unwrap_or(base.area());
        let vb = volume_bound(both, base.volume() + volume);
        let bx = oracle::bounds(&c.a).zip(want_bounds(c));
        let reach = bx
            .map(|(x, y)| {
                [x.0, x.1, y.0, y.1]
                    .iter()
                    .map(|p| (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt())
                    .fold(0.0, f64::max)
            })
            .unwrap_or(0.0)
            * 3f64.sqrt();
        Wanted {
            prim,
            volume,
            area,
            vb,
            bx,
            reach,
            case: c,
        }
    }
}

/// A case within `10·ε` of a limit and not on it, as the case it would be with its expected
/// shape the one the definition gives at the limit. None for any other case.
fn limit_view(c: &Case) -> Option<Case> {
    let l = c.exact.limit_shape.as_ref()?;
    let mut v = c.clone();
    v.b = l.b.clone();
    v.exact.result_volume = l.result_volume;
    v.exact.result_area = l.result_area;
    v.exact.truth = None;
    v.exact.limit_shape = None;
    Some(v)
}

/// Checks that compare a result with the shape it must be, taken by `judge` against `drawn`, the
/// shape for the input as sent, and, where the case is within the band of a limit, against
/// `limit`, the shape at the limit; `judge`'s second argument says which it is given. The contract
/// passes a build there that meets either. Each clause is held to the shape it holds at the
/// tightest tier against, the drawn shape where the two tie; where it holds against neither, it
/// fails against the drawn shape. Its detail says which.
fn either_shape(
    drawn: &Case,
    limit: Option<&Case>,
    mut judge: impl FnMut(&Case, bool) -> Vec<Check>,
) -> Vec<Check> {
    let Some(limit) = limit else {
        return judge(drawn, false);
    };
    // The worst measure a failed case reports is the one of the shape it was held to.
    let before = WORST.with(|w| w.replace(0.0));
    let first = judge(drawn, false);
    let worst_drawn = WORST.with(|w| w.replace(0.0));
    let second = judge(limit, true);
    let worst_limit = WORST.with(|w| w.replace(0.0));
    let mut clauses: Vec<&'static str> = Vec::new();
    for ch in first.iter().chain(&second) {
        if !clauses.contains(&ch.clause) {
            clauses.push(ch.clause);
        }
    }
    let mut worst = before;
    let mut out = Vec::new();
    for clause in clauses {
        let of = |cs: &[Check]| -> Vec<Check> {
            cs.iter().filter(|x| x.clause == clause).cloned().collect()
        };
        let (a, b) = (of(&first), of(&second));
        // The tier a clause holds at against one shape: the loosest of its records', as an index
        // into [`TIERS`], or `None` where it holds at no tier or has no record there.
        let at = |cs: &[Check]| -> Option<usize> {
            if cs.is_empty() {
                return None;
            }
            cs.iter()
                .map(|x| {
                    ["1e-7", "1e-6", "1e-5", "1e-3"]
                        .iter()
                        .position(|t| *t == x.tier)
                })
                .try_fold(0, |worst, t| t.map(|t| worst.max(t)))
        };
        let (kept, words) = match (at(&a), at(&b)) {
            (Some(i), Some(j)) if j < i => (b, "against the shape at the limit"),
            (Some(_), _) => (a, "against the shape for the input as sent"),
            (None, Some(_)) => (b, "against the shape at the limit"),
            (None, None) if !a.is_empty() => {
                worst = worst.max(worst_drawn);
                (
                    a,
                    "meets neither the shape for the input as sent nor the shape at the limit; \
                     against the first",
                )
            }
            (None, None) => {
                worst = worst.max(worst_limit);
                (b, "against the shape at the limit")
            }
        };
        out.extend(kept.into_iter().map(|mut x| {
            x.detail = if x.detail.is_empty() {
                words.to_string()
            } else {
                format!("{words}: {}", x.detail)
            };
            x
        }));
    }
    WORST.with(|w| w.set(worst));
    out
}

/// Sample points about a blend: of a dense draw over `bx`, the points `sharp`, the solid before
/// its blends, and the blended solid place differently, each moved by up to `r`, the blends'
/// largest size, along each axis; at most [`SAMPLES`] of them.
fn blend_points(
    sharp: &Shape,
    r: f64,
    bx: oracle::Bounds,
    holds: &impl Fn(Vec3) -> bool,
) -> Vec<Vec3> {
    if r <= 0.0 || !r.is_finite() {
        return Vec::new();
    }
    let changed: Vec<Vec3> = oracle::samples(bx, 16 * SAMPLES)
        .into_iter()
        .filter(|&p| oracle::contains(sharp, p) != holds(p))
        .collect();
    if changed.is_empty() {
        return Vec::new();
    }
    oracle::samples(([-r; 3], [r; 3]), SAMPLES)
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let p = changed[(i * 7919) % changed.len()];
            [p[0] + d[0], p[1] + d[1], p[2] + d[2]]
        })
        .collect()
}

/// The largest size of a blend's act.
fn act_size(f: &Feature) -> f64 {
    f.radii.iter().fold(f.size.abs(), |m, x| m.max(x.abs()))
}

/// A chain's solid with its cuts and joins and none of its blends, and its blends' largest size;
/// `None` for a chain that moves or mirrors the solid, or has no blend.
fn chain_sharp(c: &Case, steps: &[crate::generate::Step]) -> Option<(Shape, f64)> {
    let mut sharp = c.a.clone();
    let mut r = 0.0_f64;
    for st in steps {
        match st {
            crate::generate::Step::Act(f) => r = r.max(act_size(f)),
            crate::generate::Step::Cut(t) => sharp = Shape::bool(Op::Difference, sharp, t.clone()),
            crate::generate::Step::Join(t) => sharp = Shape::bool(Op::Union, sharp, t.clone()),
            crate::generate::Step::StepRoundTrip => {}
            _ => return None,
        }
    }
    (r > 0.0).then_some((sharp, r))
}

/// B15 near the blend: the solid `s` places sample points drawn about the blend as the exact
/// solid holds them.
fn b15_near<K: Kernel>(
    k: &mut K,
    s: &K::Solid,
    near: &[Vec3],
    holds: &impl Fn(Vec3) -> bool,
) -> Option<(bool, String)> {
    if near.is_empty() {
        return None;
    }
    let truth: Vec<bool> = near.iter().map(|&p| holds(p)).collect();
    match placed(k, s, near)? {
        Ok(gotten) => {
            let (off, excused) = misplaced(near, &gotten, &truth, holds);
            Some((
                tally("sample points placed wrongly", off, 1),
                format!(
                    "near the blend: {off} of {} sample points placed differently{}",
                    near.len(),
                    excused_words(excused)
                ),
            ))
        }
        Err(why) => Some((false, why)),
    }
}

/// B14, B15, and B41 where the shape's membership is exact: the act's result `g` against `w`.
fn against_shape<K: Kernel<Solid: Clone + 'static>>(
    k: &mut K,
    a: &K::Solid,
    f: &Feature,
    w: &Wanted,
    g: &Got,
) -> Vec<Check> {
    let mut checks: Vec<Check> = Vec::new();
    let mut check = |clause: &'static str, ok: bool, note: String| {
        checks.push(Check::taken(clause, ok, &note));
    };
    let (c, vb, reach) = (w.case, w.vb, w.reach);
    // B14: the result is the blended solid.
    let dv = g.volume - w.volume;
    check(
        "B14",
        tiers(|| {
            within(VOLUME, dv, vb)
                && w.area
                    .is_none_or(|a| within(AREA, g.area - a, area_bound(a)))
        }),
        String::new(),
    );
    if let (Ok(m), Some(want)) = (&g.mass, w.prim) {
        let (d1, d2) = m.gap(&mass::of(want));
        check(
            "B14",
            tiers(|| within(FIRST, d1, vb * reach) && within(SECOND, d2, vb * reach * reach)),
            "moments".to_string(),
        );
    }
    // B15: the kernel places sample points as the blended solid holds them.
    let Some((x, y)) = w.bx else {
        return checks;
    };
    let lo = [0, 1, 2].map(|i| x.0[i].min(y.0[i]));
    let hi = [0, 1, 2].map(|i| x.1[i].max(y.1[i]));
    let pts = oracle::samples((lo, hi), SAMPLES);
    let holds = |p: Vec3| want_holds(c, p);
    let truth: Vec<bool> = pts.iter().map(|&p| holds(p)).collect();
    let blended = attempt(|| act(k, a, f)).ok();
    match blended.as_ref().and_then(|s| placed(k, s, &pts)) {
        Some(Ok(gotten)) => {
            let (off, excused) = misplaced(&pts, &gotten, &truth, holds);
            check(
                "B15",
                tally("sample points placed wrongly", off, 1),
                format!(
                    "{off} of {} sample points against the blended solid{}",
                    pts.len(),
                    excused_words(excused)
                ),
            );
        }
        Some(Err(why)) => check("B15", false, why),
        None => {}
    }
    // B15 near the blend: the same, at points drawn where the base and the blended solid differ,
    // each moved by up to the feature's size, so that the points fall about the blend's faces.
    let near = blend_points(&c.a, act_size(f), (lo, hi), &holds);
    if let Some((ok, note)) = blended.as_ref().and_then(|s| b15_near(k, s, &near, &holds)) {
        check("B15", ok, note);
    }
    // B41 over the result: points of its exact boundary are "on" it, or at a tier `t` the points
    // `t` to either side of each, across the boundary, are in and out as the exact solid holds
    // them. They are found by halving the segment between sample points the exact solid places
    // on either side, where its membership is exact: primitives of lines and arcs, no swept
    // truth. The segment's direction is the one across the boundary.
    if c.exact.truth.is_none() && exactly_held(&c.b) {
        let on = boundary_points(&pts, &truth, holds);
        if let (Some(s), false) = (&blended, on.is_empty()) {
            let asked: Vec<Vec3> = on.iter().map(|x| x.0).collect();
            match attempt(|| k.classify(s, &asked)) {
                Ok(sides) if sides.len() == on.len() => {
                    match boundary_tiers(k, s, &on, &sides, holds) {
                        Ok(at) => {
                            let (ok, detail) = boundary_judged(&on, &sides, &at);
                            check("B41", ok, detail);
                        }
                        Err(e) => check("B41", false, unplaced(&e.message())),
                    }
                }
                Ok(sides) => check(
                    "B41",
                    false,
                    format!("{} answers for {} points", sides.len(), on.len()),
                ),
                Err(e) if e.outcome() == Outcome::Unsupported => {}
                Err(e) => check("B41", false, unplaced(&e.message())),
            }
        }
    }
    checks
}

/// B41's verdict over points of the boundary, from the kernel's `sides` for them and each one's
/// tier from [`boundary_tiers`], set for the check recorded next to take its tier from, and the
/// check's sentence.
fn boundary_judged(
    on: &[(Vec3, Option<Vec3>)],
    sides: &[crate::model::Side],
    at: &[Option<usize>],
) -> (bool, String) {
    let off = sides
        .iter()
        .filter(|s| **s != crate::model::Side::On)
        .count();
    let lost: Vec<&Vec3> = on
        .iter()
        .zip(at)
        .filter(|(_, t)| t.is_none())
        .map(|(p, _)| &p.0)
        .collect();
    tally("boundary points held at no tier", lost.len(), 0);
    let ok = judged(every_point_at(at));
    let detail = format!(
        "{off} of {} points of the boundary not on it, {} of them held at no tier{}",
        on.len(),
        lost.len(),
        lost.first().map_or(String::new(), |p| format!(": {p:?}"))
    );
    (ok, detail)
}

/// B31 at `joints`, the places where the expected shape's blend meets a face: smooth where a
/// fillet meets one, its normal the face's, and a crease where a chamfer or an unblended corner
/// does. None where the shape has no joints, or the kernel has not built the query for them.
fn joints_against<K: Kernel<Solid: Clone + 'static>>(
    k: &mut K,
    a: &K::Solid,
    f: &Feature,
    joints: &[(Vec3, Option<Vec3>)],
) -> Vec<Check> {
    if joints.is_empty() {
        return vec![];
    }
    let pts: Vec<Vec3> = joints.iter().map(|j| j.0).collect();
    match attempt(|| {
        let s = act(k, a, f)?;
        k.normal(&s, &pts)
    }) {
        Ok(got) => {
            let (ok, off) = normals_judged(&got, joints);
            vec![Check::taken(
                "B31",
                ok,
                &format!(
                    "{} of {} joints off: {}",
                    off.len(),
                    pts.len(),
                    off.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
                ),
            )]
        }
        // A query the kernel has not built for these points leaves its check out.
        Err(e) if e.outcome() == Outcome::Unsupported => vec![],
        Err(e) => vec![Check::taken("B31", false, &e.message())],
    }
}

/// Records a check of `clause` with verdict `ok`.
fn take(checks: &mut Vec<Check>, clause: &'static str, ok: bool, note: String) {
    checks.push(Check::taken(clause, ok, &note));
}

fn run_feature<K: Kernel<Solid: Clone + 'static>>(k: &mut K, c: &Case, f: &Feature) -> Value {
    if let Some(sound) = &c.exact.sound {
        return run_sound(k, c, f, sound);
    }
    let mut ops: Vec<Value> = Vec::new();
    let mut worst = Outcome::Pass;
    let header = |outcome: Outcome, ops: Vec<Value>, checks: Vec<Value>| {
        json!({"id": c.id, "family": c.family, "outcome": outcome.word(),
               "a": c.a.to_json(), "b": c.b.to_json(), "feature": f.to_json(),
               "checks": checks, "ops": ops})
    };
    let Shape::Prim(base) = &c.a else {
        return header(Outcome::Crash, ops, vec![]);
    };
    if lacks(k).iter().any(|u| u == f.act.word()) {
        return header(Outcome::Unsupported, ops, vec![]);
    }
    let a = match attempt(|| construct(k, base)) {
        Ok(a) => a,
        Err(e) => {
            let mut v = header(e.outcome(), ops, vec![]);
            v["error"] = json!(format!("making the base: {}", e.message()));
            return v;
        }
    };
    // At a limit the kernel may refuse the act, and a build is judged by the case's closed forms.
    if c.exact.at_limit.is_some() {
        let t = Instant::now();
        let r = attempt(|| {
            act(k, &a, f).map(|s| {
                export::keep("after", "main", &s);
                got(k, &s)
            })
        });
        let ms = t.elapsed().as_secs_f64() * 1e3;
        if let Err(e) = &r
            && let Some(note) = refused_at_limit(c, e)
        {
            let op = json!({"op": f.act.word(), "outcome": "refused", "ms": ms});
            return header(Outcome::Pass, vec![op], vec![note]);
        }
    }
    if c.refuse {
        // B18: an act the input does not allow must be refused.
        let (r, ms) = clocked(|| act(k, &a, f).map(|_| ()));
        let said = if r.is_ok() { "done" } else { "refused" };
        ops.push(json!({"op": f.act.word(), "outcome": said, "ms": ms}));
        let (outcome, detail) = match &r {
            Ok(()) => (
                Outcome::Fail,
                "accepted an act the input does not allow".to_string(),
            ),
            // A kernel that says it cannot do this has not judged the input.
            Err(Ran::Refused(e)) if e.kind != Kind::Unsupported => {
                (Outcome::Pass, format!("refused, {e}"))
            }
            Err(e) => (e.outcome(), e.message()),
        };
        let checks = vec![record("B18", outcome == Outcome::Pass, detail)];
        return header(outcome, ops, checks);
    }
    // The shape the act must give, and within the band of a limit the shape at the limit, which
    // a build may meet instead.
    let limit = limit_view(c);
    let drawn = Wanted::of(c, base);
    let mut record = |name: &str, r: Result<Got, Ran>, ms: f64| -> Option<Got> {
        let mut o = json!({"op": name, "ms": ms});
        let out = match r {
            Ok(g) => {
                o["outcome"] = json!("done");
                o["volume"] = json!(g.volume);
                o["area"] = json!(g.area);
                if !g.issues.is_empty() {
                    o["issues"] = json!(g.issues);
                }
                if let Err(e) = &g.mass {
                    o["mass_error"] = json!(e.to_string());
                }
                if g.mass_refused {
                    worst = worst.max(Outcome::Refused);
                }
                Some(g)
            }
            Err(r) => {
                o["outcome"] = json!(r.outcome().word());
                o["error"] = json!(r.message());
                // The round trip through STEP is a check on the side: a kernel that cannot read
                // this file back is left out of that check, and judged on the rest.
                let aside = is_round_trip(name) && r.outcome() == Outcome::Unsupported;
                if !aside {
                    worst = worst.max(r.outcome());
                }
                None
            }
        };
        ops.push(o);
        out
    };
    let t = Instant::now();
    export::keep("before", "main", &a);
    let r = attempt(|| {
        act(k, &a, f).map(|s| {
            export::keep("after", "main", &s);
            got(k, &s)
        })
    });
    let res = record(f.act.word(), r, t.elapsed().as_secs_f64() * 1e3);
    let t = Instant::now();
    let r = attempt(|| {
        let moved = construct(k, &base.moved(&c.motion))?;
        act(k, &moved, &f.moved(&c.motion)).map(|s| {
            export::keep("after, moved", "main", &s);
            got(k, &s)
        })
    });
    let moved = record("moved", r, t.elapsed().as_secs_f64() * 1e3);
    let step = !lacks(k)
        .iter()
        .any(|u| u == "write_step" || u == "read_step");
    // The result's STEP file, kept for B44 to count its faces, edges and vertices.
    let mut written: Option<String> = None;
    let through = step
        .then(|| {
            let t = Instant::now();
            let r = attempt(|| {
                let s = act(k, &a, f)?;
                let text = k.write_step(&s)?;
                written = Some(text.clone());
                let read = k.read_step(&text)?;
                export::keep("after, from STEP", "main", &read);
                Ok(got(k, &read))
            });
            record("through STEP", r, t.elapsed().as_secs_f64() * 1e3)
        })
        .flatten();
    let after = attempt(|| Ok(k.measure(&a)));

    let mut checks: Vec<Check> = Vec::new();
    let (vb, bx, reach) = (drawn.vb, drawn.bx, drawn.reach);
    if let Some(g) = &res {
        take(&mut checks, "B1", valid(&g.issues), g.issues.join("; "));
        // B14, B15 and B41: the result is the blended solid.
        let held = either_shape(c, limit.as_ref(), |w, _| {
            against_shape(k, &a, f, &Wanted::of(w, base), g)
        });
        checks.extend(held);
        // B16: blending the moved solid at the moved points gives the result moved.
        if let (Some(mg), Ok(m)) = (&moved, &g.mass) {
            take(
                &mut checks,
                "B16",
                tiers(|| meets(VOLUME, mg.volume, g.volume, vb)),
                "moved".to_string(),
            );
            if let Ok(mm) = &mg.mass {
                let t = c.motion.t;
                let far = reach + (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
                let (d1, d2) = mm.gap(&m.moved(&c.motion));
                take(
                    &mut checks,
                    "B16",
                    tiers(|| within(FIRST, d1, vb * far) && within(SECOND, d2, vb * far * far)),
                    "moved moments".to_string(),
                );
            }
        }
    }
    // B17: the result written as STEP and read back is the same valid solid.
    if let (Some(g), Some(r)) = (&res, &through) {
        let (dv, da) = (r.volume - g.volume, r.area - g.area);
        let ok = tiers(|| {
            valid(&r.issues) && within(VOLUME, dv, vb) && within(AREA, da, area_bound(g.area))
        });
        take(&mut checks, "B17", ok, "through STEP: ".to_string());
    }
    // B31: where a fillet meets a face the boundary is smooth, its normal the face's; where a
    // chamfer or an unblended corner meets one it is a crease, with none. A blend the kernel
    // refused has no boundary to read: its refusal is scored once, as the act's.
    let built = res.is_some();
    let blend = built
        && matches!(
            f.act,
            Act::Fillet
                | Act::Chamfer
                | Act::ChamferTwo
                | Act::FilletConic
                | Act::FilletFaces
                | Act::FullRound
        );
    if blend && !lacks(k).iter().any(|u| u == "normal") {
        let held = either_shape(c, limit.as_ref(), |w, _| {
            let joints = Wanted::of(w, base)
                .prim
                .map(oracle::joints)
                .unwrap_or_default();
            joints_against(k, &a, f, &joints)
        });
        checks.extend(held);
    }
    // B39: by its seams the blend bends as what it meets does.
    if built && !c.exact.probes.is_empty() {
        match attempt(|| act(k, &a, f)) {
            Ok(s) => {
                if let Some((ok, detail)) = probes_check(k, &s, &c.exact.probes) {
                    take(&mut checks, "B39", ok, detail);
                }
            }
            // A query the kernel has not built for these points leaves its check out.
            Err(e) if e.outcome() == Outcome::Unsupported => {}
            Err(e) => take(&mut checks, "B39", false, e.message().to_string()),
        }
    }
    if let Some(g) = &res {
        // B43: the round base turned about its own axis, by the golden angle and by the angle that
        // brings its seam to the first named point, is the same solid, and the act gives the same.
        if f.act != Act::FilletVariable {
            for (what, angle) in seam_spins(base, f) {
                let spun = base.moved(&crate::model::Rigid::about(
                    base.frame().origin,
                    base.frame().z,
                    angle,
                ));
                let r = attempt(|| {
                    let b = construct(k, &spun)?;
                    let s = act(k, &b, f)?;
                    // The base is the same solid turned, so the result lies where the first does.
                    export::keep(&format!("after, turned {what}"), "main", &s);
                    let m = k.measure(&s);
                    let pl = placed_against(k, &s, c, bx);
                    let at = limit
                        .as_ref()
                        .map(|l| placed_against(k, &s, l, Wanted::of(l, base).bx));
                    Ok((m, pl, at))
                });
                match r {
                    Ok((m, pl, at)) => {
                        let (dv, da) = (m.volume - g.volume, m.area - g.area);
                        take(
                            &mut checks,
                            "B43",
                            tiers(|| {
                                within(VOLUME, dv, vb) && within(AREA, da, area_bound(g.area))
                            }),
                            format!("turned {what}"),
                        );
                        // The placement is held to the shape, or to the shape at the limit.
                        let held = either_shape(c, limit.as_ref(), |_, at_limit| {
                            let pl = if at_limit {
                                at.as_ref().and_then(|x| x.clone())
                            } else {
                                pl.clone()
                            };
                            match pl {
                                Some(Ok((off, n, excused))) => vec![Check::taken(
                                    "B43",
                                    tally("sample points placed wrongly", off, 1),
                                    &format!(
                                        "turned {what}: {off} of {n} sample points against the \
                                         blended solid{}",
                                        excused_words(excused)
                                    ),
                                )],
                                Some(Err(why)) => vec![Check::taken("B43", false, &why)],
                                None => vec![],
                            }
                        });
                        checks.extend(held);
                    }
                    Err(e) => take(
                        &mut checks,
                        "B43",
                        false,
                        format!("turned {what}: {}", e.message()),
                    ),
                }
            }
        }
        // B44: the same act again, on a solid made afresh after the calls on the first, gives
        // the same result: its volume and area to the last bit, and in STEP as many faces, edges
        // and vertices.
        let r = attempt(|| {
            let fresh = construct(k, base)?;
            let s = act(k, &fresh, f)?;
            export::keep("after, afresh", "main", &s);
            let m = k.measure(&s);
            let text = if written.is_some() {
                Some(k.write_step(&s)?)
            } else {
                None
            };
            Ok((m, text))
        });
        match r {
            Ok((m, text)) => {
                let same = m.volume.to_bits() == g.volume.to_bits()
                    && m.area.to_bits() == g.area.to_bits();
                take(
                    &mut checks,
                    "B44",
                    same,
                    format!(
                        "on a fresh solid: volumes {} and {}, areas {} and {}",
                        g.volume, m.volume, g.area, m.area
                    ),
                );
                if let (Some(x), Some(y)) = (&written, &text) {
                    let (cx, cy) = (step_topology(x), step_topology(y));
                    take(
                        &mut checks,
                        "B44",
                        cx == cy,
                        format!("faces, edges and vertices in STEP: {cx:?} and {cy:?}"),
                    );
                }
            }
            Err(e) => take(
                &mut checks,
                "B44",
                false,
                format!("on a fresh solid: {}", e.message()),
            ),
        }
        // B45: edges that share no vertex, blended one call at a time and in one call with their
        // order reversed, give the one call's solid.
        if c.exact.separate && f.points.len() > 1 {
            let mut reversed = f.clone();
            reversed.points.reverse();
            let r = attempt(|| {
                let mut s = act(k, &a, &reversed)?;
                let backward = k.measure(&s);
                s = a.clone();
                for &p in &f.points {
                    let one = Feature {
                        points: vec![p],
                        ..f.clone()
                    };
                    s = act(k, &s, &one)?;
                }
                Ok((backward, k.measure(&s)))
            });
            match r {
                Ok((backward, apart)) => {
                    for (what, m) in [("in reverse order", backward), ("one at a time", apart)] {
                        let (dv, da) = (m.volume - g.volume, m.area - g.area);
                        take(
                            &mut checks,
                            "B45",
                            tiers(|| {
                                valid(&m.issues)
                                    && within(VOLUME, dv, vb)
                                    && within(AREA, da, area_bound(g.area))
                            }),
                            format!("{what}: ; {}", m.issues.join("; ")),
                        );
                    }
                }
                Err(e) => take(&mut checks, "B45", false, e.message().to_string()),
            }
        }
    }
    // B7: the blend leaves its operand as it was.
    if let Ok(m) = &after {
        let ok = tiers(|| meets(VOLUME, m.volume, base.volume(), vb));
        take(
            &mut checks,
            "B7",
            ok,
            "the base's volume after the blend".into(),
        );
    }
    if checks.iter().any(|c| !c.ok) {
        worst = worst.max(Outcome::Fail);
    }
    let checks = checks.iter().map(Check::to_json).collect();
    header(worst, ops, checks)
}

/// Runs one case and returns its result object.
/// The constructor names a shape calls.
fn kinds(s: &Shape) -> Vec<String> {
    match s {
        Shape::Prim(p) => vec![p.to_json()["kind"].as_str().unwrap_or("?").to_string()],
        Shape::Bool(_, a, b) => [kinds(a), kinds(b)].concat(),
    }
}

/// Runs one STEP-corpus case: the suite's file for `c.a`, read by the kernel, must be `c.a`.
fn run_step<K: Kernel<Solid: Clone + 'static>>(k: &mut K, c: &Case) -> Value {
    let Shape::Prim(p) = &c.a else {
        return json!({"id": c.id, "family": c.family, "outcome": "crash", "checks": [], "ops": []});
    };
    let schema = match c.exact.step_as {
        None => "AP214",
        Some(crate::generate::StepAs::Schema(crate::step::Schema::Ap203)) => "AP203",
        Some(crate::generate::StepAs::Schema(crate::step::Schema::Ap242)) => "AP242",
        Some(crate::generate::StepAs::Tessellated) => "AP242 tessellated",
    };
    let header = |outcome: Outcome, ops: Vec<Value>, checks: Vec<Value>| {
        json!({"id": c.id, "family": c.family, "outcome": outcome.word(), "a": c.a.to_json(),
               "b": c.b.to_json(), "checks": checks, "ops": ops, "schema": schema})
    };
    if lacks(k).iter().any(|u| u == "read_step") {
        return header(Outcome::Unsupported, vec![], vec![]);
    }
    let text = match c.exact.step_as {
        None => crate::step::write(p),
        Some(crate::generate::StepAs::Schema(s)) => crate::step::write(p).map(|t| s.apply(&t)),
        Some(crate::generate::StepAs::Tessellated) => crate::step::tessellated(p),
    };
    let Some(text) = text else {
        return header(Outcome::Crash, vec![], vec![]);
    };
    let t = Instant::now();
    let read = attempt(|| k.read_step(&text));
    let ms = t.elapsed().as_secs_f64() * 1e3;
    let s = match read {
        Ok(s) => s,
        Err(e) => {
            let op = json!({"op": "read_step", "outcome": e.outcome().word(), "ms": ms,
                            "error": e.message()});
            return header(e.outcome(), vec![op], vec![]);
        }
    };
    export::keep("read", "main", &s);
    let g = got(k, &s);
    let ops = vec![
        json!({"op": "read_step", "outcome": "done", "ms": ms, "volume": g.volume,
                          "area": g.area}),
    ];
    let vb = volume_bound(p.area(), p.volume());
    let (dv, da) = (g.volume - p.volume(), g.area - p.area());
    let mut checks = vec![record(
        "B22",
        tiers(|| {
            valid(&g.issues) && within(VOLUME, dv, vb) && within(AREA, da, area_bound(p.area()))
        }),
        format!("read: ; {}", g.issues.join("; ")),
    )];
    if let Some(bx) = oracle::bounds(&c.a) {
        let pts = oracle::samples(bx, SAMPLES);
        match placed(k, &s, &pts) {
            Some(Ok(placed)) => {
                let holds = |q: Vec3| oracle::contains(&c.a, q);
                let truth: Vec<bool> = pts.iter().map(|&q| holds(q)).collect();
                let (off, excused) = misplaced(&pts, &placed, &truth, holds);
                checks.push(record(
                    "B22",
                    tally("sample points placed wrongly", off, 1),
                    format!(
                        "{off} sample points placed differently{}",
                        excused_words(excused)
                    ),
                ));
            }
            Some(Err(why)) => checks.push(record("B22", false, why)),
            None => {}
        }
    }
    let outcome = if checks.iter().all(|c| c["ok"] == json!(true)) {
        Outcome::Pass
    } else {
        Outcome::Fail
    };
    header(outcome, ops, checks)
}

/// Runs a case whose input is a STEP file written by hand. The solid the kernel reads, or sews
/// from the file's loose faces, must be valid, meet the file's closed forms through the tiers and
/// place the sample points as `a` holds them (B22, B36 for a sew), with its Betti numbers where the
/// case knows them (B19). An act on it is then judged as a feature's result is (B1, B14, B15),
/// against `result_volume`, `result_area` and `b`. A file the reader must not take is refused
/// (B18), or, where it may be taken, found invalid by the kernel's checker.
fn run_fixture<K: Kernel<Solid: Clone + 'static>>(
    k: &mut K,
    c: &Case,
    fx: &crate::generate::Fixture,
) -> Value {
    use crate::generate::ReadAs;
    let call = match fx.read {
        ReadAs::Sewn(_) | ReadAs::Unsewn(_) => "sew",
        _ => "read_step",
    };
    let lacking = lacks(k);
    let act_lacking = fx
        .feature
        .as_ref()
        .is_some_and(|f| lacking.iter().any(|u| u == f.act.word()));
    if lacking.iter().any(|u| u == call) || act_lacking {
        return finish(c, Outcome::Unsupported, vec![], vec![]);
    }
    match fx.read {
        ReadAs::Refused => {
            return refusal(c, call, clocked(|| k.read_step(fx.text).map(|_| ())));
        }
        ReadAs::Unsewn(t) => {
            return refusal(c, call, clocked(|| k.sew(fx.text, t).map(|_| ())));
        }
        ReadAs::Flagged => {
            let (r, ms) = clocked(|| {
                let s = k.read_step(fx.text)?;
                export::keep("read", "main", &s);
                k.check(&s)
            });
            let (outcome, detail) = match &r {
                Ok(issues) if !issues.is_empty() => (
                    Outcome::Pass,
                    format!("read and found invalid: {}", issues.join("; ")),
                ),
                Ok(_) => (Outcome::Fail, "read and found valid".to_string()),
                // A kernel that says it cannot do this has not judged the file.
                Err(Ran::Refused(e)) if e.kind != Kind::Unsupported => {
                    (Outcome::Pass, format!("refused, {e}"))
                }
                Err(e) => (e.outcome(), e.message()),
            };
            let said = if r.is_ok() { "done" } else { "refused" };
            let ops = vec![json!({"op": call, "outcome": said, "ms": ms})];
            let checks = vec![record("B18", outcome == Outcome::Pass, detail)];
            // The outcome stands as found, as in `refusal`: a refusal as `unsupported` is no
            // judgement, though its B18 is not met.
            let mut v = finish(c, outcome, ops, checks);
            v["outcome"] = json!(outcome.word());
            return v;
        }
        ReadAs::HeldOrRefused => {
            // A refusal, or a read the kernel's checker finds invalid, is a right answer; a read
            // it finds valid is judged below as the solid the file defensibly describes.
            let (r, ms) = clocked(|| {
                let s = k.read_step(fx.text)?;
                k.check(&s)
            });
            let said = match &r {
                Err(Ran::Refused(e)) if e.kind != Kind::Unsupported => {
                    Some(("refused", format!("refused, {e}")))
                }
                Ok(issues) if !issues.is_empty() => Some((
                    "done",
                    format!("read and found invalid: {}", issues.join("; ")),
                )),
                _ => None,
            };
            if let Some((how, detail)) = said {
                let ops = vec![json!({"op": call, "outcome": how, "ms": ms})];
                let checks = vec![record("B18", true, detail)];
                return finish(c, Outcome::Pass, ops, checks);
            }
        }
        ReadAs::Solid | ReadAs::Sewn(_) => {}
    }
    let (s, op) = match timed(c, call, || match fx.read {
        ReadAs::Sewn(t) => k.sew(fx.text, t),
        _ => k.read_step(fx.text),
    }) {
        Ok(x) => x,
        Err(v) => return v,
    };
    export::keep("read", "main", &s);
    let mut ops = vec![op];
    let g = got(k, &s);
    let clause = if call == "sew" { "B36" } else { "B22" };
    let vb = volume_bound(fx.area, fx.volume);
    let (dv, da) = (g.volume - fx.volume, g.area - fx.area);
    let mut checks = vec![record(
        clause,
        tiers(|| {
            valid(&g.issues) && within(VOLUME, dv, vb) && within(AREA, da, area_bound(fx.area))
        }),
        format!("read: ; {}", g.issues.join("; ")),
    )];
    // Sample points against a shape: the kernel's placing of them, against `holds`.
    let sampled = |k: &mut K, s: &K::Solid, bx: oracle::Bounds, holds: &dyn Fn(Vec3) -> bool| {
        let pts = oracle::samples(bx, SAMPLES);
        placed(k, s, &pts).map(|r| {
            r.map(|placed| {
                let wrong: Vec<Value> = pts
                    .iter()
                    .zip(&placed)
                    .filter(|(q, g)| holds(**q) != **g)
                    .map(|(q, &g)| json!({"p": q, "got": g, "want": !g}))
                    .collect();
                let off = wrong.len();
                PLACES.with(|m| m.borrow_mut().points = wrong.into_iter().take(MARKED).collect());
                (off, pts.len())
            })
        })
    };
    let note = |r: Option<Result<(usize, usize), String>>, clause: &str, what: &str| match r {
        Some(Ok((off, n))) => Some(record(
            clause,
            tally("sample points placed wrongly", off, 1),
            format!("{off} of {n} sample points against {what}"),
        )),
        Some(Err(why)) => Some(record(clause, false, why)),
        None => None,
    };
    if let Some(bx) = oracle::bounds(&c.a) {
        let r = sampled(k, &s, bx, &|q| oracle::contains(&c.a, q));
        checks.extend(note(r, clause, "the solid the file describes"));
    }
    if let Some(want) = fx.betti
        && let Ok(got) = attempt(|| k.betti(&s))
    {
        checks.push(record("B19", betti_same(got, want), "the solid read"));
    }
    if let Some(f) = &fx.feature {
        let (r, op) = match timed(c, f.act.word(), || act(k, &s, f)) {
            Ok(x) => x,
            Err(mut v) => {
                // The read's checks stand beside the act's failure.
                let mut all = checks;
                all.extend(v["checks"].as_array().cloned().unwrap_or_default());
                v["checks"] = json!(all);
                let mut o = ops;
                o.extend(v["ops"].as_array().cloned().unwrap_or_default());
                v["ops"] = json!(o);
                return v;
            }
        };
        export::keep("after", "main", &r);
        export::keep("before", "main", &s);
        ops.push(op);
        let h = got(k, &r);
        let want_volume = c.exact.result_volume.unwrap_or(f64::NAN);
        let want_area = c.exact.result_area.unwrap_or(f64::NAN);
        checks.push(record("B1", valid(&h.issues), h.issues.join("; ")));
        let vb = volume_bound(fx.area + want_area, fx.volume + want_volume);
        let (dv, da) = (h.volume - want_volume, h.area - want_area);
        checks.push(record(
            "B14",
            tiers(|| within(VOLUME, dv, vb) && within(AREA, da, area_bound(want_area))),
            String::new(),
        ));
        let bx = oracle::bounds(&c.a).zip(want_bounds(c)).map(|(x, y)| {
            (
                [0, 1, 2].map(|i| x.0[i].min(y.0[i])),
                [0, 1, 2].map(|i| x.1[i].max(y.1[i])),
            )
        });
        if let Some(bx) = bx {
            let r = sampled(k, &r, bx, &|q| want_holds(c, q));
            checks.extend(note(r, "B15", "the blended solid"));
        }
    }
    let ok = checks.iter().all(|c| c["ok"] == json!(true));
    finish(
        c,
        if ok { Outcome::Pass } else { Outcome::Fail },
        ops,
        checks,
    )
}

/// Runs one transform case (B25): `c.a` moved by `m` holds the moved sample points, with its volume
/// and area scaled.
fn run_transform<K: Kernel<Solid: Clone + 'static>>(
    k: &mut K,
    c: &Case,
    m: [[f64; 4]; 3],
) -> Value {
    let header = |outcome: Outcome, ops: Vec<Value>, checks: Vec<Value>| {
        json!({"id": c.id, "family": c.family, "outcome": outcome.word(), "a": c.a.to_json(),
               "matrix": m, "checks": checks, "ops": ops})
    };
    let Shape::Prim(p) = &c.a else {
        return header(Outcome::Crash, vec![], vec![]);
    };
    if lacks(k).iter().any(|u| u == "transform") {
        return header(Outcome::Unsupported, vec![], vec![]);
    }
    let factor = (m[0][0] * m[0][0] + m[1][0] * m[1][0] + m[2][0] * m[2][0]).sqrt();
    let pts = oracle::bounds(&c.a).map(|bx| oracle::samples(bx, 1024));
    let t = Instant::now();
    let r = attempt(|| {
        let a = construct(k, p)?;
        let s = k.transform(&a, m)?;
        export::keep("moved", "main", &s);
        let placed = pts.as_ref().map(|pts| {
            let qs: Vec<Vec3> = pts.iter().map(|&q| apply(&m, q)).collect();
            k.holds(&s, &qs)
        });
        Ok((k.measure(&s), placed))
    });
    let ms = t.elapsed().as_secs_f64() * 1e3;
    let (got, placed) = match r {
        Ok(x) => x,
        Err(e) => {
            let op = json!({"op": "transform", "outcome": e.outcome().word(), "ms": ms,
                            "error": e.message()});
            return header(e.outcome(), vec![op], vec![]);
        }
    };
    let ops = vec![
        json!({"op": "transform", "outcome": "done", "ms": ms, "volume": got.volume,
                          "area": got.area}),
    ];
    let f3 = factor.powi(3);
    let vb = volume_bound(p.area(), p.volume()) * f3.max(1.0);
    let (dv, da) = (
        got.volume - f3 * p.volume(),
        got.area - factor * factor * p.area(),
    );
    let mut checks = vec![record(
        "B25",
        tiers(|| {
            valid(&got.issues)
                && within(VOLUME, dv, vb)
                && within(AREA, da, area_bound(factor * factor * p.area()))
        }),
        format!("×{factor}: ; {}", got.issues.join("; ")),
    )];
    match (placed, &pts) {
        (Some(Ok(placed)), Some(pts)) => {
            // The band is the mapped solid's, so the points are probed where the kernel was
            // asked, and each probe is held to the exact solid at its preimage.
            let qs: Vec<Vec3> = pts.iter().map(|&q| apply(&m, q)).collect();
            let truth: Vec<bool> = pts.iter().map(|&q| oracle::contains(&c.a, q)).collect();
            let holds = |x: Vec3| unapply(&m, x).is_some_and(|q| oracle::contains(&c.a, q));
            let (off, excused) = misplaced(&qs, &placed, &truth, holds);
            checks.push(record(
                "B25",
                tally("sample points placed wrongly", off, 1),
                format!(
                    "{off} of {} moved points placed differently{}",
                    pts.len(),
                    excused_words(excused)
                ),
            ));
        }
        (Some(Err(e)), _) if e.kind != Kind::Unsupported => {
            checks.push(record("B25", false, unplaced(&e.to_string())));
        }
        _ => {}
    }
    let outcome = if checks.iter().all(|c| c["ok"] == json!(true)) {
        Outcome::Pass
    } else {
        Outcome::Fail
    };
    header(outcome, ops, checks)
}

/// The singular values of `m`'s linear part, largest first: the square roots of `MᵀM`'s
/// eigenvalues, found by Jacobi rotations.
fn singular_values(m: &[[f64; 4]; 3]) -> [f64; 3] {
    let mut a = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            a[i][j] = (0..3).map(|k| m[k][i] * m[k][j]).sum();
        }
    }
    for _ in 0..50 {
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if a[p][q] == 0.0 {
                continue;
            }
            let theta = 0.5 * (2.0 * a[p][q]).atan2(a[q][q] - a[p][p]);
            let (c, s) = (theta.cos(), theta.sin());
            let mut g = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            g[p][p] = c;
            g[q][q] = c;
            g[p][q] = s;
            g[q][p] = -s;
            let mut ga = [[0.0; 3]; 3];
            for i in 0..3 {
                for j in 0..3 {
                    ga[i][j] = (0..3).map(|k| g[k][i] * a[k][j]).sum();
                }
            }
            for i in 0..3 {
                for j in 0..3 {
                    a[i][j] = (0..3).map(|k| ga[i][k] * g[k][j]).sum();
                }
            }
        }
    }
    let mut e = [0, 1, 2].map(|i| a[i][i].max(0.0).sqrt());
    e.sort_by(|x, y| y.total_cmp(x));
    e
}

/// Runs one affine case (B32): `c.a` mapped by a stretch or shear `m` holds the mapped sample
/// points, with its volume and moments mapped exactly and its area between σ₂σ₃ and σ₁σ₂ times the
/// solid's, the least and most any surface element can grow by. `call` names the function asked,
/// `affine`, or `transform` for a matrix past what it takes for a similarity, which it may map as
/// `affine` does or refuse; `clause` is the clause the checks are scored under.
fn run_affine<K: Kernel<Solid: Clone + 'static>>(
    k: &mut K,
    c: &Case,
    m: [[f64; 4]; 3],
    call: &'static str,
    clause: &'static str,
) -> Value {
    let header = |outcome: Outcome, ops: Vec<Value>, checks: Vec<Value>| {
        json!({"id": c.id, "family": c.family, "outcome": outcome.word(), "a": c.a.to_json(),
               "matrix": m, "checks": checks, "ops": ops})
    };
    let Shape::Prim(p) = &c.a else {
        return header(Outcome::Crash, vec![], vec![]);
    };
    if lacks(k).iter().any(|u| u == call) {
        return header(Outcome::Unsupported, vec![], vec![]);
    }
    let [s1, s2, s3] = singular_values(&m);
    let det = s1 * s2 * s3;
    let bx = oracle::bounds(&c.a);
    let pts = bx.map(|bx| oracle::samples(bx, 1024));
    let t = Instant::now();
    let r = attempt(|| {
        let a = construct(k, p)?;
        let s = if call == "affine" {
            k.affine(&a, m)?
        } else {
            k.transform(&a, m)?
        };
        export::keep("moved", "main", &s);
        let placed = pts.as_ref().map(|pts| {
            let qs: Vec<Vec3> = pts.iter().map(|&q| apply(&m, q)).collect();
            k.holds(&s, &qs)
        });
        Ok((got(k, &s), placed))
    });
    let ms = t.elapsed().as_secs_f64() * 1e3;
    let (g, placed) = match r {
        Ok(x) => x,
        Err(e) => {
            if let Some(note) = refused_at_limit(c, &e) {
                let op = json!({"op": call, "outcome": "refused", "ms": ms});
                return header(Outcome::Pass, vec![op], vec![note]);
            }
            let op = json!({"op": call, "outcome": e.outcome().word(), "ms": ms,
                            "error": e.message()});
            return header(e.outcome(), vec![op], vec![]);
        }
    };
    let ops = vec![
        json!({"op": call, "outcome": "done", "ms": ms, "volume": g.volume,
                          "area": g.area}),
    ];
    let (area, volume) = (p.area(), p.volume());
    let vb = volume_bound(s1 * s2 * area, det * volume);
    let dv = g.volume - det * volume;
    let (lo, hi) = (s2 * s3 * area, s1 * s2 * area);
    let slack = area_bound(hi);
    let mut checks = vec![record(
        clause,
        tiers(|| valid(&g.issues) && within(VOLUME, dv, vb))
            && g.area >= lo - slack
            && g.area <= hi + slack,
        format!(
            "σ {s1:.3}, {s2:.3}, {s3:.3}: volume off by {dv:.3e}, area {:.6} \
                           against {lo:.6} to {hi:.6}; {}",
            g.area,
            g.issues.join("; ")
        ),
    )];
    if let (Ok(got_m), Some((lo, hi))) = (&g.mass, bx) {
        // The mapped box's corners bound how far the solid reaches from the origin.
        let reach = (0..8)
            .map(|n| {
                let q = [0, 1, 2].map(|i| if n >> i & 1 == 1 { hi[i] } else { lo[i] });
                let p = apply(&m, q);
                (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt()
            })
            .fold(0.0, f64::max);
        let (d1, d2) = got_m.gap(&mass::of(p).mapped(&m));
        checks.push(record(
            clause,
            tiers(|| within(FIRST, d1, vb * reach) && within(SECOND, d2, vb * reach * reach)),
            "moments".to_string(),
        ));
    } else if g.mass_refused {
        checks.push(record(
            clause,
            false,
            "offers centroid and inertia but gave none",
        ));
    }
    match (placed, &pts) {
        (Some(Ok(placed)), Some(pts)) => {
            // The band is the mapped solid's, so the points are probed where the kernel was
            // asked, and each probe is held to the exact solid at its preimage.
            let qs: Vec<Vec3> = pts.iter().map(|&q| apply(&m, q)).collect();
            let truth: Vec<bool> = pts.iter().map(|&q| oracle::contains(&c.a, q)).collect();
            let holds = |x: Vec3| unapply(&m, x).is_some_and(|q| oracle::contains(&c.a, q));
            let (off, excused) = misplaced(&qs, &placed, &truth, holds);
            checks.push(record(
                clause,
                tally("sample points placed wrongly", off, 1),
                format!(
                    "{off} of {} mapped points placed differently{}",
                    pts.len(),
                    excused_words(excused)
                ),
            ));
        }
        (Some(Err(e)), _) if e.kind != Kind::Unsupported => {
            checks.push(record(clause, false, unplaced(&e.to_string())));
        }
        _ => {}
    }
    let outcome = if checks.iter().all(|c| c["ok"] == json!(true)) {
        Outcome::Pass
    } else {
        Outcome::Fail
    };
    header(outcome, ops, checks)
}

/// Makes `c.a`, or reports why it could not, after checking the kernel offers `function`.
fn made<K: Kernel>(k: &mut K, c: &Case, function: &str) -> Result<K::Solid, Value> {
    if lacks(k).iter().any(|u| u == function) {
        return Err(finish(c, Outcome::Unsupported, vec![], vec![]));
    }
    attempt(|| build(k, &c.a)).map_err(|e| {
        let mut v = finish(c, e.outcome(), vec![], vec![]);
        v["error"] = json!(format!("making the solid: {}", e.message()));
        v
    })
}

/// One op's record, and the case's result when it failed.
fn timed<T>(
    c: &Case,
    name: &str,
    f: impl FnOnce() -> Result<T, Refusal>,
) -> Result<(T, Value), Value> {
    let t = Instant::now();
    let r = attempt(f);
    let ms = t.elapsed().as_secs_f64() * 1e3;
    match r {
        Ok(x) => Ok((x, json!({"op": name, "outcome": "done", "ms": ms}))),
        Err(e) => {
            let op = json!({"op": name, "outcome": e.outcome().word(), "ms": ms,
                            "error": e.message()});
            Err(finish(c, e.outcome(), vec![op], vec![]))
        }
    }
}

/// B24: a solid with itself. Its union and intersection are itself, its difference empty. The
/// one handle is both operands of each call.
fn run_itself<K: Kernel>(k: &mut K, c: &Case) -> Value {
    let a = match made(k, c, "union") {
        Ok(a) => a,
        Err(v) => return v,
    };
    let (whole, op) = match timed(c, "a", || Ok(k.measure(&a))) {
        Ok(x) => x,
        Err(v) => return v,
    };
    let volume = match &c.a {
        Shape::Prim(p) => p.volume(),
        Shape::Bool(..) => whole.volume,
    };
    let vb = volume_bound(2.0 * whole.area, 2.0 * volume);
    let (mut ops, mut checks) = (vec![op], Vec::new());
    for (name, o, want) in [
        ("a ∪ a", Op::Union, volume),
        ("a ∩ a", Op::Intersection, volume),
        ("a ∖ a", Op::Difference, 0.0),
    ] {
        match timed(c, name, || k.boolean(o, &a, &a).map(|s| k.measure(&s))) {
            Ok((m, op)) => {
                ops.push(op);
                let dv = m.volume - want;
                checks.push(record(
                    "B24",
                    tiers(|| valid(&m.issues) && within(VOLUME, dv, vb)),
                    format!("{name}: volume off by {dv:.3e}; {}", m.issues.join("; ")),
                ));
            }
            Err(mut v) => {
                ops.extend(v["ops"].as_array().cloned().unwrap_or_default());
                v["ops"] = json!(ops);
                return v;
            }
        }
    }
    finish(c, Outcome::Pass, ops, checks)
}

/// B33: the box the kernel gives is the least round the solid, to within the tolerance.
fn run_bbox<K: Kernel>(k: &mut K, c: &Case, want: [Vec3; 2]) -> Value {
    let s = match made(k, c, "bounding_box") {
        Ok(s) => s,
        Err(v) => return v,
    };
    let (got, op) = match timed(c, "bounding_box", || k.bounding_box(&s)) {
        Ok(x) => x,
        Err(v) => return v,
    };
    let off = (0..2)
        .flat_map(|j| (0..3).map(move |i| (j, i)))
        .map(|(j, i)| (got[j][i] - want[j][i]).abs())
        .fold(0.0, f64::max);
    let ok = tiers(|| within(LENGTH, off, Bound::linear(10.0, 0.0)));
    let checks = vec![record(
        "B33",
        ok,
        format!("{got:?} against {want:?}: off by {off:.3e}"),
    )];
    finish(
        c,
        if ok { Outcome::Pass } else { Outcome::Fail },
        vec![op],
        checks,
    )
}

/// B40: the point of the solid the kernel gives as nearest each point is as far from it as the
/// closed form says, and is a point of the solid: the one nearest point where there is only one.
fn run_closest<K: Kernel>(k: &mut K, c: &Case) -> Value {
    let s = match made(k, c, "closest") {
        Ok(s) => s,
        Err(v) => return v,
    };
    let asked: Vec<Vec3> = c.exact.closest.iter().map(|x| x.0).collect();
    let (got, op) = match timed(c, "closest", || k.closest(&s, &asked)) {
        Ok(x) => x,
        Err(v) => return v,
    };
    if got.len() != asked.len() {
        let detail = format!("{} points for {} asked", got.len(), asked.len());
        return finish(
            c,
            Outcome::Fail,
            vec![op],
            vec![record("B40", false, detail)],
        );
    }
    let apart = |a: Vec3, b: Vec3| {
        let d = [0, 1, 2].map(|i| a[i] - b[i]);
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
    };
    // The worst of: a distance off the closed form's, and a point off the solid or off the one
    // nearest point.
    let mut worst = (0.0f64, String::new());
    for (&(q, d, only), &g) in c.exact.closest.iter().zip(&got) {
        let off_distance = (apart(q, g) - d).abs();
        let off_solid = match (only, &c.a) {
            (Some(e), _) => apart(g, e),
            (None, Shape::Prim(p)) => oracle::solid_distance(p, g).unwrap_or(f64::INFINITY),
            (None, _) => 0.0,
        };
        let off = off_distance.max(off_solid);
        if off >= worst.0 {
            worst = (
                off,
                format!("from {q:?}: {g:?}, {:.9} away against {d:.9}", apart(q, g)),
            );
        }
    }
    let ok = tiers(|| within(LENGTH, worst.0, Bound::linear(10.0, 0.0)));
    let detail = format!(
        "{} points, the worst off by {:.3e}: {}",
        got.len(),
        worst.0,
        worst.1
    );
    finish(
        c,
        if ok { Outcome::Pass } else { Outcome::Fail },
        vec![op],
        vec![record("B40", ok, detail)],
    )
}

/// B41: a point of the boundary is on it, and a point clear of the boundary is in or out as the
/// solid holds it. A point of the boundary the kernel places otherwise holds at a tier `t` when
/// the points `t` to either side of it, across the boundary, are placed as the solid holds them;
/// a point clear of it placed otherwise holds at none.
fn run_sides<K: Kernel>(k: &mut K, c: &Case) -> Value {
    use crate::model::Side;
    let s = match made(k, c, "classify") {
        Ok(s) => s,
        Err(v) => return v,
    };
    let asked: Vec<Vec3> = c.exact.sides.iter().map(|x| x.0).collect();
    let (got, op) = match timed(c, "classify", || k.classify(&s, &asked)) {
        Ok(x) => x,
        Err(v) => return v,
    };
    let wrong: Vec<String> = c
        .exact
        .sides
        .iter()
        .zip(&got)
        .filter(|((_, want), got)| want != *got)
        .map(|((q, want), got)| format!("{q:?} is {}, not {}", want.word(), got.word()))
        .collect();
    let detail = format!(
        "{} of {} points placed otherwise; {}",
        wrong.len(),
        asked.len(),
        wrong.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
    );
    // Each point's tightest tier: a point clear of the boundary at every tier where placed as the
    // solid holds it and at none where not, and a point of the boundary as its probes find.
    let mut at: Vec<Option<usize>> = Vec::new();
    let mut on: Vec<(Vec3, Option<Vec3>)> = Vec::new();
    let mut on_sides: Vec<Side> = Vec::new();
    for (i, ((q, want), g)) in c.exact.sides.iter().zip(&got).enumerate() {
        if *want == Side::On {
            on.push((*q, c.exact.across.get(i).copied().flatten()));
            on_sides.push(*g);
        } else {
            at.push((want == g).then_some(0));
        }
    }
    let held = if got.len() != asked.len() {
        Err(format!("{} answers for {} points", got.len(), asked.len()))
    } else {
        boundary_tiers(k, &s, &on, &on_sides, |q| oracle::contains(&c.a, q))
            .map_err(|e| unplaced(&e.message()))
    };
    let (ok, detail) = match held {
        Ok(t) => {
            at.extend(t);
            (judged(every_point_at(&at)), detail)
        }
        Err(why) => (false, format!("{detail}; {why}")),
    };
    finish(
        c,
        if ok { Outcome::Pass } else { Outcome::Fail },
        vec![op],
        vec![record("B41", ok, detail)],
    )
}

/// B34: the pieces of a split are valid, their volumes add up to the solid's, and each holds the
/// sample points of the solid on its side of the plane and no others.
fn run_split<K: Kernel<Solid: Clone + 'static>>(k: &mut K, c: &Case, o: Vec3, n: Vec3) -> Value {
    let s = match made(k, c, "split") {
        Ok(s) => s,
        Err(v) => return v,
    };
    let ((up, down), op) = match timed(c, "split", || k.split(&s, o, n)) {
        Ok(x) => x,
        Err(v) => return v,
    };
    export::keep("pieces", "main", &up);
    export::keep("pieces", "alt", &down);
    let (whole, gu, gd) = (k.measure(&s), k.measure(&up), k.measure(&down));
    let mut checks = Vec::new();
    let issues: Vec<String> = gu.issues.iter().chain(&gd.issues).cloned().collect();
    let vb = volume_bound(whole.area, whole.volume);
    let dv = gu.volume + gd.volume - whole.volume;
    checks.push(record(
        "B34",
        tiers(|| issues.is_empty() && within(VOLUME, dv, vb)),
        format!(
            "pieces {:.9} and {:.9} of {:.9}: off by {dv:.3e}; {}",
            gu.volume,
            gd.volume,
            whole.volume,
            issues.join("; ")
        ),
    ));
    if let Some(bx) = oracle::bounds(&c.a) {
        let pts = oracle::samples(bx, SAMPLES);
        let side = |p: &Vec3| (0..3).map(|i| (p[i] - o[i]) * n[i]).sum::<f64>() > 0.0;
        for (piece, above, name) in [
            (&up, true, "the normal's side"),
            (&down, false, "the other"),
        ] {
            match placed(k, piece, &pts) {
                Some(Ok(placed)) => {
                    let holds = |p: Vec3| oracle::contains(&c.a, p) && side(&p) == above;
                    let truth: Vec<bool> = pts.iter().map(|&p| holds(p)).collect();
                    let (off, excused) = misplaced(&pts, &placed, &truth, holds);
                    checks.push(record(
                        "B34",
                        tally("sample points placed wrongly", off, 1),
                        format!(
                            "{off} of {} points placed differently on {name}{}",
                            pts.len(),
                            excused_words(excused)
                        ),
                    ));
                }
                Some(Err(why)) => checks.push(record("B34", false, format!("{name}: {why}"))),
                None => {}
            }
        }
    }
    let ok = checks.iter().all(|c| c["ok"] == json!(true));
    finish(
        c,
        if ok { Outcome::Pass } else { Outcome::Fail },
        vec![op],
        checks,
    )
}

/// How far `q` lies from the boundary of a ball, cylinder side, box or ring.
fn boundary_gap(p: &Primitive, q: Vec3) -> f64 {
    let f = p.frame();
    let d = [q[0] - f.origin[0], q[1] - f.origin[1], q[2] - f.origin[2]];
    let dot = |a: Vec3| a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
    let l = [dot(f.x), dot(f.y), dot(f.z)];
    match p {
        Primitive::Sphere { radius, .. } => {
            ((l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt() - radius).abs()
        }
        // The side and both caps: a plane through the axis cuts the caps along a diameter.
        Primitive::Cylinder { radius, height, .. } => {
            let (dr, dz) = (l[0].hypot(l[1]) - radius, (-l[2]).max(l[2] - height));
            (dr.max(dz).min(0.0) + dr.max(0.0).hypot(dz.max(0.0))).abs()
        }
        Primitive::Torus { major, minor, .. } => {
            ((l[0].hypot(l[1]) - major).hypot(l[2]) - minor).abs()
        }
        Primitive::Box { size, .. } => {
            let outside = (0..3)
                .map(|i| (-l[i]).max(l[i] - size[i]).max(0.0))
                .fold(0.0, f64::max);
            let inside = (0..3)
                .map(|i| l[i].abs().min((l[i] - size[i]).abs()))
                .fold(f64::INFINITY, f64::min);
            outside.max(inside)
        }
        _ => f64::NAN,
    }
}

/// The chord tolerance a section is asked for, mm.
const SECTION_TOLERANCE: f64 = 0.01;

/// B35: a plane section gives as many closed curves as the closed form, every point on the plane
/// and the solid's boundary, and a total length short of the curves' by no more than chords within
/// the tolerance can lose, s/(3ρ) of each arc where s is the sagitta.
fn run_section<K: Kernel>(k: &mut K, c: &Case, sec: &crate::generate::Section) -> Value {
    let s = match made(k, c, "section") {
        Ok(s) => s,
        Err(v) => return v,
    };
    let Shape::Prim(p) = &c.a else {
        return finish(c, Outcome::Crash, vec![], vec![]);
    };
    let (pieces, op) = match timed(c, "section", || {
        k.section(&s, sec.origin, sec.normal, SECTION_TOLERANCE)
    }) {
        Ok(x) => x,
        Err(v) => return v,
    };
    let loops = match chained(pieces) {
        Ok(l) => l,
        Err(e) => {
            let checks = vec![record(
                "B35",
                false,
                format!("the pieces do not close: {e}"),
            )];
            return finish(c, Outcome::Fail, vec![op], checks);
        }
    };
    let on = 10.0 * TOLERANCE.max(1e-7);
    let mut worst_plane = 0.0f64;
    let mut worst_gap = 0.0f64;
    let mut length = 0.0;
    for lp in &loops {
        for (i, q) in lp.iter().enumerate() {
            let h = (0..3)
                .map(|j| (q[j] - sec.origin[j]) * sec.normal[j])
                .sum::<f64>();
            worst_plane = worst_plane.max(h.abs());
            worst_gap = worst_gap.max(boundary_gap(p, *q));
            let next = lp[(i + 1) % lp.len()];
            length +=
                ((q[0] - next[0]).powi(2) + (q[1] - next[1]).powi(2) + (q[2] - next[2]).powi(2))
                    .sqrt();
        }
    }
    let short = sec.length * SECTION_TOLERANCE / sec.rho + 10.0 * on;
    let long = 1e-7 * sec.length + 10.0 * on;
    let dl = length - sec.length;
    let checks = vec![
        record(
            "B35",
            same("closed curves", loops.len(), sec.loops),
            String::new(),
        ),
        record(
            "B35",
            worst_plane <= on && worst_gap <= on,
            format!(
                "points off the plane by up to {worst_plane:.3e}, off the \
                                  boundary by {worst_gap:.3e}"
            ),
        ),
        record(
            "B35",
            dl >= -short && dl <= long,
            format!(
                "length {length:.9} against {:.9}: off by {dl:.3e}",
                sec.length
            ),
        ),
    ];
    let ok = checks.iter().all(|c| c["ok"] == json!(true));
    finish(
        c,
        if ok { Outcome::Pass } else { Outcome::Fail },
        vec![op],
        checks,
    )
}

/// Whether the boundary nearest each probe bends as the probe says: the kernel's curvature query
/// at every point, each principal curvature within the probe's tolerance. A kernel without the
/// query cannot show a curvature-continuous blend, and fails.
fn probes_check<K: Kernel>(
    k: &mut K,
    s: &K::Solid,
    probes: &[crate::generate::Probe],
) -> Option<(bool, String)> {
    let pts: Vec<Vec3> = probes.iter().map(|p| p.point).collect();
    Some(match attempt(|| k.curvature(s, &pts)) {
        Ok(got) if got.len() == probes.len() => {
            let mut off = Vec::new();
            for (i, (g, p)) in got.iter().zip(probes).enumerate() {
                match g {
                    Some(g) if (0..2).all(|j| (g[j] - p.want[j]).abs() <= p.tol) => {}
                    Some(g) => off.push(format!(
                        "probe {i}: [{:.4}, {:.4}] against [{:.4}, {:.4}] ± {:.4}",
                        g[0], g[1], p.want[0], p.want[1], p.tol
                    )),
                    None => off.push(format!("probe {i}: a crease")),
                }
            }
            let detail = format!(
                "{} of {} probes off: {}",
                off.len(),
                probes.len(),
                off.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
            );
            (off.is_empty(), detail)
        }
        Ok(got) => (
            false,
            format!("{} answers for {} probes", got.len(), probes.len()),
        ),
        // A query the kernel has not built for these points leaves the check out.
        Err(e) if e.outcome() == Outcome::Unsupported => return None,
        Err(e) => (
            false,
            format!("the curvature query shows the blend: {}", e.message()),
        ),
    })
}

/// The functions a chain's steps call, for telling which a kernel does not offer.
fn step_words(steps: &[crate::generate::Step]) -> Vec<&'static str> {
    use crate::generate::Step;
    steps
        .iter()
        .flat_map(|st| match st {
            Step::Act(f) => vec![f.act.word()],
            Step::Cut(_) => vec!["difference"],
            Step::Join(_) => vec!["union"],
            Step::Move(_) | Step::MirrorJoin(_) => vec!["transform"],
            Step::StepRoundTrip => vec!["write_step", "read_step"],
        })
        .collect()
}

fn apply_step<K: Kernel>(
    k: &mut K,
    s: &K::Solid,
    st: &crate::generate::Step,
) -> Result<K::Solid, Refusal> {
    use crate::generate::Step;
    match st {
        Step::Act(f) => act(k, s, f),
        Step::Cut(tool) => {
            let tool = build(k, tool)?;
            k.difference(s, &tool)
        }
        Step::Join(tool) => {
            let tool = build(k, tool)?;
            k.union(s, &tool)
        }
        Step::Move(m) => k.transform(s, *m),
        Step::MirrorJoin(m) => {
            let image = k.transform(s, *m)?;
            k.union(s, &image)
        }
        Step::StepRoundTrip => {
            let text = k.write_step(s)?;
            k.read_step(&text)
        }
    }
}

/// A chain or a part: `c.a` built, then each step applied in turn to what the last gave. The
/// result must be valid (B1), meet the closed form's volume and area (B14), and hold the sample
/// points as the expected shape `c.b` does (B15), and have the exact normals at the case's points
/// (B31). Each step's time and outcome is recorded, so a failure says which step broke.
fn run_chain<K: Kernel<Solid: Clone + 'static>>(
    k: &mut K,
    c: &Case,
    steps: &[crate::generate::Step],
) -> Value {
    if let (Some(sound), Some(crate::generate::Step::Act(f))) = (&c.exact.sound, steps.last()) {
        return run_sound(k, c, f, sound);
    }
    let unsupported = lacks(k);
    if step_words(steps)
        .iter()
        .any(|w| unsupported.iter().any(|u| u == w))
        || !makes_all(&unsupported, &c.a)
    {
        return finish(c, Outcome::Unsupported, vec![], vec![]);
    }
    let mut ops = Vec::new();
    let t = Instant::now();
    let mut s = match attempt(|| build(k, &c.a)) {
        Ok(s) => s,
        Err(e) => {
            let mut v = finish(c, e.outcome(), vec![], vec![]);
            v["error"] = json!(format!("making the base: {}", e.message()));
            return v;
        }
    };
    ops.push(json!({"op": "base", "outcome": "done", "ms": t.elapsed().as_secs_f64() * 1e3}));
    let mut original = c.exact.other_pick.map(|point| (s.clone(), point));
    for (i, st) in steps.iter().enumerate() {
        let name = format!(
            "{} {}",
            i + 1,
            step_words(std::slice::from_ref(st)).join("+")
        );
        let t = Instant::now();
        if c.refuse && i + 1 == steps.len() {
            // B18: the last act, which the solid so far does not allow, must be refused.
            let r = attempt(|| apply_step(k, &s, st).map(|_| ()));
            let ms = t.elapsed().as_secs_f64() * 1e3;
            let (outcome, detail) = match &r {
                Ok(()) => (
                    Outcome::Fail,
                    "accepted an act the input does not allow".to_string(),
                ),
                // A kernel that says it cannot do this has not judged the input.
                Err(Ran::Refused(e)) if e.kind != Kind::Unsupported => {
                    (Outcome::Pass, format!("refused, {e}"))
                }
                Err(e) => (e.outcome(), e.message()),
            };
            ops.push(
                json!({"op": name, "outcome": if r.is_ok() { "done" } else { "refused" },
                            "ms": ms}),
            );
            let checks = vec![record("B18", outcome == Outcome::Pass, detail)];
            // The outcome stands as found, as in `refusal`: a refusal as `unsupported` is no
            // judgement, though its B18 is not met.
            let mut v = finish(c, outcome, ops, checks);
            v["outcome"] = json!(outcome.word());
            return v;
        }
        let r = attempt(|| match (i, st, &c.a) {
            // The base itself joined to its mirror image: the image may be a stand-in.
            (0, crate::generate::Step::MirrorJoin(m), Shape::Prim(p)) => {
                let image = mirror_image(k, p, &s, *m)?;
                k.union(&s, &image)
            }
            _ => apply_step(k, &s, st),
        });
        let ms = t.elapsed().as_secs_f64() * 1e3;
        match r {
            Ok(next) => {
                ops.push(json!({"op": name, "outcome": "done", "ms": ms}));
                // What the kernel made so far is drawn, should a later step stop it.
                export::keep("after", "main", &next);
                s = next;
            }
            Err(e) => {
                ops.push(json!({"op": name, "outcome": e.outcome().word(), "ms": ms,
                                "error": e.message()}));
                // The last act, at a limit, may be refused.
                let last = i + 1 == steps.len() && matches!(st, crate::generate::Step::Act(_));
                if let Some(note) = refused_at_limit(c, &e).filter(|_| last) {
                    return finish(c, Outcome::Pass, ops, vec![note]);
                }
                return finish(c, e.outcome(), ops, vec![]);
            }
        }
    }
    let mut checks = Vec::new();
    loop {
        match chain_checks(k, c, steps, &s) {
            Ok(mut more) => {
                if !checks.is_empty() {
                    for check in &mut more {
                        check["detail"] = json!(format!(
                            "second pick: {}",
                            check["detail"].as_str().unwrap_or_default()
                        ));
                    }
                }
                checks.extend(more);
            }
            Err(e) => {
                ops.push(json!({"op": "measure", "outcome": e.outcome().word(), "ms": 0.0, "error": e.message()}));
                return finish(c, e.outcome(), ops, checks);
            }
        }
        // Repeat from the original solid, keeping the first result for export.
        let Some((base, point)) = original.take() else {
            break;
        };
        let [crate::generate::Step::Act(f)] = steps else {
            unreachable!("an alternate pick names a single blend")
        };
        let mut other = f.clone();
        other.points = vec![point];
        let name = format!("{} at second pick", f.act.word());
        let t = Instant::now();
        let result = attempt(|| act(k, &base, &other));
        let ms = t.elapsed().as_secs_f64() * 1e3;
        match result {
            Ok(next) => {
                ops.push(json!({"op": name, "outcome": "done", "ms": ms}));
                s = next;
            }
            Err(e) => {
                ops.push(json!({"op": name, "outcome": e.outcome().word(), "ms": ms, "error": e.message()}));
                return finish(c, e.outcome(), ops, checks);
            }
        }
    }
    let mut v = finish(c, Outcome::Pass, ops, checks);
    v["steps"] = json!(steps.len());
    v
}

fn chain_checks<K: Kernel>(
    k: &mut K,
    c: &Case,
    steps: &[crate::generate::Step],
    s: &K::Solid,
) -> Result<Vec<Value>, Ran> {
    let g = attempt(|| Ok(got(k, s)))?;
    let mut checks = vec![record("B1", valid(&g.issues), g.issues.join("; "))];
    if let Some(v) = c.exact.result_volume {
        let area = c.exact.result_area.unwrap_or(g.area);
        let (dv, vb) = (g.volume - v, volume_bound(area, v));
        let mut ok = tiers(|| within(VOLUME, dv, vb));
        let mut detail = format!("volume {:.9} against {v:.9}: off by {dv:.3e}", g.volume);
        if let Some(a) = c.exact.result_area {
            let da = g.area - a;
            ok &= tiers(|| within(AREA, da, area_bound(a)));
            detail += &format!("; area {:.9} against {a:.9}: off by {da:.3e}", g.area);
        }
        checks.push(record("B14", ok, detail));
    }
    if let Some(bx) = want_bounds(c) {
        let pts = oracle::samples(bx, SAMPLES);
        match placed(k, s, &pts) {
            Some(Ok(placed)) => {
                let holds = |q: Vec3| want_holds(c, q);
                let truth: Vec<bool> = pts.iter().map(|&q| holds(q)).collect();
                let (off, excused) = misplaced(&pts, &placed, &truth, holds);
                checks.push(record(
                    "B15",
                    tally("sample points placed wrongly", off, 1),
                    format!(
                        "{off} of {} sample points placed differently{}",
                        pts.len(),
                        excused_words(excused)
                    ),
                ));
            }
            Some(Err(why)) => checks.push(record("B15", false, why)),
            None => {}
        }
        if let Some((sharp, r)) = chain_sharp(c, steps) {
            let holds = |q: Vec3| want_holds(c, q);
            let near = blend_points(&sharp, r, bx, &holds);
            if let Some((ok, note)) = b15_near(k, s, &near, &holds) {
                checks.push(record("B15", ok, note));
            }
            if let Some((ok, note)) = b15_near(k, s, &c.exact.blend_samples, &holds) {
                checks.push(record(
                    "B15",
                    ok,
                    format!("bracketing the transition: {note}"),
                ));
            }
        }
    }
    // B31: at the case's points of the result the normal is the exact one, or none at a crease,
    // so points either side of a seam a fillet should cross smoothly must agree. The points are
    // on the chain's result; their `op` is not read. A kernel without the query, or one that has
    // not built it for these points, leaves the check out.
    if let Some(n) = &c.exact.normals
        && !lacks(k).iter().any(|u| u == "normal")
    {
        let pts: Vec<Vec3> = n.points.iter().map(|x| x.0).collect();
        match attempt(|| k.normal(s, &pts)) {
            Ok(got) => {
                let (ok, off) = normals_judged(&got, &n.points);
                checks.push(record(
                    "B31",
                    ok,
                    format!(
                        "{} of {} places off: {}",
                        off.len(),
                        pts.len(),
                        off.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
                    ),
                ));
            }
            Err(e) if e.outcome() == Outcome::Unsupported => {}
            Err(e) => checks.push(record("B31", false, e.message().to_string())),
        }
    }
    Ok(checks)
}

/// The diagonal of the box round a shape, the length its tolerances scale with.
fn diagonal(s: &Shape) -> f64 {
    oracle::bounds(s).map_or(1.0, |(lo, hi)| {
        (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt()
    })
}

/// How much a curvature's bound grows per mm of the tolerance, relative to the larger of the
/// curvature and the reciprocal of the solid's size: a millionth at the suite's tolerance.
const CURVATURE_PER_MM: f64 = 10.0;

/// The points whose principal curvatures are off at the current tier, each with a sentence.
fn curvatures_off(got: &[Option<[f64; 2]>], want: &[[f64; 2]], floor: f64) -> Vec<String> {
    let per = CURVATURE_PER_MM * EPS.with(|e| e.get());
    let mut off = Vec::new();
    if got.len() != want.len() {
        off.push(format!("{} answers for {} points", got.len(), want.len()));
    }
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        let tol = per * (w[0].abs().max(w[1].abs()) + floor);
        match g {
            Some(g) if (g[0] - w[0]).abs() <= tol && (g[1] - w[1]).abs() <= tol => {}
            Some(g) => off.push(format!(
                "point {i}: [{:.9}, {:.9}] against [{:.9}, {:.9}]",
                g[0], g[1], w[0], w[1]
            )),
            None => off.push(format!(
                "point {i}: a crease, against [{:.9}, {:.9}]",
                w[0], w[1]
            )),
        }
    }
    off
}

/// B37: the principal curvatures at the boundary point nearest each point, within
/// [`CURVATURE_PER_MM`] times the tier of the larger of their size and the reciprocal of the
/// solid's size.
fn run_curvature<K: Kernel>(k: &mut K, c: &Case, cv: &crate::generate::Curvatures) -> Value {
    let s = match made(k, c, "curvature") {
        Ok(s) => s,
        Err(v) => return v,
    };
    let (got, op) = match timed(c, "curvature", || k.curvature(&s, &cv.points)) {
        Ok(x) => x,
        Err(v) => return v,
    };
    let floor = 1.0 / diagonal(&c.a);
    let ok = tiers(|| tally("places off", curvatures_off(&got, &cv.want, floor).len(), 0));
    let off = curvatures_off(&got, &cv.want, floor);
    let checks = vec![record(
        "B37",
        ok,
        format!(
            "{} of {} off: {}",
            off.len(),
            cv.points.len(),
            off.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
        ),
    )];
    finish(c, Outcome::Pass, vec![op], checks)
}

/// The chord tolerance a projection is asked for, mm.
const PROJECTION_TOLERANCE: f64 = 0.01;

fn gap2(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// How far `q` lies from the segment from `a` to `b`.
fn to_segment(q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (ab, aq) = ([b[0] - a[0], b[1] - a[1]], [q[0] - a[0], q[1] - a[1]]);
    let len = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if len == 0.0 {
        0.0
    } else {
        ((aq[0] * ab[0] + aq[1] * ab[1]) / len).clamp(0.0, 1.0)
    };
    gap2(q, [a[0] + t * ab[0], a[1] + t * ab[1]])
}

/// How far `q` lies from a piece of the drawing in the view plane: exact for a straight run, and
/// for an arc the nearest of 128 samples refined by a ternary search between its neighbours.
fn to_piece(q: [f64; 2], p: &crate::generate::Piece, flat: &dyn Fn(Vec3) -> [f64; 2]) -> f64 {
    use crate::generate::Curve3;
    let at = |t: f64| flat(p.curve.at(t));
    if let Curve3::Line { .. } = p.curve {
        return to_segment(q, at(p.t0), at(p.t1));
    }
    let n = 128;
    let t = |j: usize| p.t0 + (p.t1 - p.t0) * j as f64 / n as f64;
    let whole = matches!(p.curve, Curve3::Circle { .. }) && (p.t1 - p.t0).abs() >= 1.0;
    let best = (0..if whole { n } else { n + 1 })
        .min_by(|&i, &j| gap2(q, at(t(i))).total_cmp(&gap2(q, at(t(j)))))
        .unwrap_or(0);
    // A whole circle is periodic: its bracket runs past the seam instead of stopping at it.
    let (mut lo, mut hi) = if whole {
        let h = (p.t1 - p.t0) / n as f64;
        (t(best) - h, t(best) + h)
    } else {
        (t(best.saturating_sub(1)), t((best + 1).min(n)))
    };
    for _ in 0..60 {
        let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
        if gap2(q, at(m1)) < gap2(q, at(m2)) {
            hi = m2;
        } else {
            lo = m1;
        }
    }
    gap2(q, at((lo + hi) / 2.0))
}

/// B38: a hidden-line projection draws, seen and hidden apart, every vertex on a curve of its kind,
/// every chord within the tolerance of one, every stretch of those curves within the tolerance of
/// its chords, and no more length than the curves have.
fn run_projection<K: Kernel>(k: &mut K, c: &Case, dr: &crate::generate::Drawing) -> Value {
    let s = match made(k, c, "project") {
        Ok(s) => s,
        Err(v) => return v,
    };
    let (drawn, op) = match timed(c, "project", || {
        k.project(&s, dr.direction, PROJECTION_TOLERANCE)
    }) {
        Ok(x) => x,
        Err(v) => return v,
    };
    let (u, v) = brep_protocol::view_axes(dr.direction);
    let flat = |p: Vec3| {
        [
            p[0] * u[0] + p[1] * u[1] + p[2] * u[2],
            p[0] * v[0] + p[1] * v[1] + p[2] * v[2],
        ]
    };
    let scale = diagonal(&c.a);
    let on = 1e-6 * scale.max(1.0);
    let tol = PROJECTION_TOLERANCE + on;
    let mut checks = Vec::new();
    for (seen, lines, name) in [
        (true, &drawn.visible, "seen"),
        (false, &drawn.hidden, "hidden"),
    ] {
        let pieces: Vec<_> = dr
            .pieces
            .iter()
            .filter(|p| p.visible == seen && p.t1 > p.t0)
            .collect();
        let near = |q: [f64; 2]| {
            pieces
                .iter()
                .map(|p| to_piece(q, p, &flat))
                .fold(f64::INFINITY, f64::min)
        };
        let (mut vertex, mut chord, mut length) = (0.0f64, 0.0f64, 0.0);
        let mut worst = [0.0; 2];
        for line in lines {
            for (i, &q) in line.iter().enumerate() {
                let gap = near(q);
                if gap > vertex {
                    (vertex, worst) = (gap, q);
                }
                if let Some(&next) = line.get(i + 1) {
                    chord = chord.max(near([(q[0] + next[0]) / 2.0, (q[1] + next[1]) / 2.0]));
                    length += gap2(q, next);
                }
            }
        }
        let mut cover = 0.0f64;
        let mut want = 0.0;
        for p in &pieces {
            let n = 64;
            let at = |j: usize| flat(p.curve.at(p.t0 + (p.t1 - p.t0) * j as f64 / n as f64));
            for j in 0..=n {
                let q = at(j);
                let gap = lines
                    .iter()
                    .flat_map(|l| l.windows(2).map(|w| to_segment(q, w[0], w[1])))
                    .fold(f64::INFINITY, f64::min);
                cover = cover.max(gap);
            }
            let fine = 2048;
            let at = |j: usize| flat(p.curve.at(p.t0 + (p.t1 - p.t0) * j as f64 / fine as f64));
            want += (0..fine).map(|j| gap2(at(j), at(j + 1))).sum::<f64>();
        }
        let ok = vertex <= on && chord <= tol && cover <= tol && length <= want + on;
        checks.push(record(
            "B38",
            ok,
            format!(
                "{name}: vertices off by up to {vertex:.3e} (at [{:.6}, {:.6}]), \
                               chords {chord:.3e}, curves uncovered by {cover:.3e}; length \
                               {length:.6} of {want:.6}",
                worst[0], worst[1]
            ),
        ));
    }
    let mut v = finish(c, Outcome::Pass, vec![op], checks);
    v["direction"] = json!(dr.direction);
    v
}

/// The chord tolerance a display is asked for, mm.
pub const DISPLAY_TOLERANCE: f64 = 0.01;

/// B42: a display's faces close the solid and bound its volume, its normals are units pointing out,
/// its edges are those between the solid's surfaces, and each says what it bounds.
fn run_display<K: Kernel>(k: &mut K, c: &Case, want: &crate::generate::DisplayExact) -> Value {
    let s = match made(k, c, "display") {
        Ok(s) => s,
        Err(v) => return v,
    };
    let (d, op) = match timed(c, "display", || k.display(&s, DISPLAY_TOLERANCE)) {
        Ok(x) => x,
        Err(v) => return v,
    };
    let checks = crate::display::checks(&d, want, DISPLAY_TOLERANCE, diagonal(&c.a), mesh_check)
        .into_iter()
        .map(|(ok, note)| record("B42", ok, note))
        .collect();
    finish(c, Outcome::Pass, vec![op], checks)
}

/// B36: a prism's loose faces, shifted apart by up to `SEW_GAP` and some inside out, sew into a
/// valid solid holding the prism's volume and area to what the shifts allow, and its points.
fn run_sew<K: Kernel<Solid: Clone + 'static>>(
    k: &mut K,
    c: &Case,
    sew: &crate::generate::Sew,
) -> Value {
    use crate::generate::{SEW_GAP, SEW_TOLERANCE};
    let Shape::Prim(p) = &c.a else {
        return finish(c, Outcome::Crash, vec![], vec![]);
    };
    if lacks(k).iter().any(|u| u == "sew") {
        return finish(c, Outcome::Unsupported, vec![], vec![]);
    }
    let Some(text) = crate::step::loose(p, &sew.gaps, &sew.flipped) else {
        return finish(c, Outcome::Crash, vec![], vec![]);
    };
    let (s, op) = match timed(c, "sew", || k.sew(&text, SEW_TOLERANCE)) {
        Ok(x) => x,
        Err(v) => return v,
    };
    export::keep("sewn", "main", &s);
    let g = got(k, &s);
    let (area, volume) = (p.area(), p.volume());
    // Each face shifted by at most the gap moves the volume by at most gap·area; an edge's two
    // faces meet within a few gaps of it, so the area moves by at most that times the edges.
    let edges = match p {
        Primitive::Extrude {
            profile, height, ..
        } => 2.0 * profile.perimeter() + profile.loops[0].len() as f64 * height,
        _ => 0.0,
    };
    let vb = volume_bound(area, volume) + SEW_GAP * area;
    let ab = area_bound(area) + 4.0 * SEW_GAP * edges;
    let (dv, da) = (g.volume - volume, g.area - area);
    let mut checks = vec![record(
        "B36",
        tiers(|| valid(&g.issues) && within(VOLUME, dv, vb) && within(AREA, da, ab)),
        format!("sewn: ; {}", g.issues.join("; ")),
    )];
    if let Some(bx) = oracle::bounds(&c.a) {
        let pts = oracle::samples(bx, SAMPLES);
        match placed(k, &s, &pts) {
            Some(Ok(placed)) => {
                let holds = |q: Vec3| oracle::contains(&c.a, q);
                let truth: Vec<bool> = pts.iter().map(|&q| holds(q)).collect();
                let (off, excused) = misplaced(&pts, &placed, &truth, holds);
                checks.push(record(
                    "B36",
                    tally("sample points placed wrongly", off, 1),
                    format!(
                        "{off} of {} points placed differently{}",
                        pts.len(),
                        excused_words(excused)
                    ),
                ));
            }
            Some(Err(why)) => checks.push(record("B36", false, why)),
            None => {}
        }
    }
    let ok = checks.iter().all(|c| c["ok"] == json!(true));
    finish(
        c,
        if ok { Outcome::Pass } else { Outcome::Fail },
        vec![op],
        checks,
    )
}

/// B18 for a call that must be refused: a refusal passes, an answer fails.
/// For a case at a limit, a refusal as `invalid` or `failed`: a pass, B18 noting it. Any other
/// end, as a refusal that does not judge the input, is for the caller to score.
fn refused_at_limit(c: &Case, r: &Ran) -> Option<Value> {
    match r {
        Ran::Refused(e) if c.exact.at_limit.is_some() && e.kind != Kind::Unsupported => {
            Some(record(
                "B18",
                true,
                format!("refused at a limit, where either answer passes: {e}"),
            ))
        }
        _ => None,
    }
}

/// Judges a call that must be refused, `r` as [`clocked`] gives it.
fn refusal(c: &Case, name: &str, (r, ms): (Result<(), Ran>, f64)) -> Value {
    let (outcome, detail) = match &r {
        Ok(()) => (
            Outcome::Fail,
            "accepted an input it must refuse".to_string(),
        ),
        // A kernel that says it cannot do this has not judged the input.
        Err(Ran::Refused(e)) if e.kind != Kind::Unsupported => {
            (Outcome::Pass, format!("refused, {e}"))
        }
        Err(e) => (e.outcome(), e.message()),
    };
    let said = if r.is_ok() { "done" } else { "refused" };
    let ops = vec![json!({"op": name, "outcome": said, "ms": ms})];
    let checks = vec![record("B18", outcome == Outcome::Pass, detail)];
    // B18 records what the kernel said; the outcome is the answer's own, so a kernel that says
    // it cannot do this is unsupported, not failed, as api.md's table of refusals scores it.
    let mut v = finish(c, outcome, ops, checks);
    v["outcome"] = json!(outcome.word());
    v
}

/// The result object of a case that checks one call's answer under one clause.
fn finish(c: &Case, outcome: Outcome, ops: Vec<Value>, checks: Vec<Value>) -> Value {
    let worst = if checks.iter().any(|ch| ch["ok"] == json!(false)) {
        outcome.max(Outcome::Fail)
    } else {
        outcome
    };
    json!({"id": c.id, "family": c.family, "outcome": worst.word(),
           "a": c.a.to_json(), "b": c.b.to_json(), "checks": checks, "ops": ops})
}

/// Whether the kernel offers every function named, and every constructor the primitives call.
fn offers<K: Kernel>(k: &mut K, functions: &[&str], prims: &[&Primitive]) -> bool {
    let unsupported = lacks(k);
    !functions.iter().any(|f| unsupported.iter().any(|u| u == f))
        && prims.iter().all(|p| makes(&unsupported, p))
}

/// Runs an assembly case: B27, the pairs that interfere, with their shared volumes and gaps. The
/// suite makes each part where it stands and asks the kernel about one pair at a time, leaving out
/// the pairs whose bounding balls are farther apart than the clearance.
fn run_assembly<K: Kernel>(k: &mut K, c: &Case, a: &Assembly) -> Value {
    let prims: Vec<&Primitive> = a.shapes.iter().collect();
    if !offers(k, &["interference"], &prims) {
        return finish(c, Outcome::Unsupported, vec![], vec![]);
    }
    // Each part is its shape made on its frame moved by the placement, so that a case about
    // interference does not turn on whether the kernel can move a solid.
    let made = attempt(|| {
        a.parts
            .iter()
            .map(|&(i, m)| {
                let motion = crate::model::Rigid {
                    r: [0, 1, 2].map(|j| [m[j][0], m[j][1], m[j][2]]),
                    t: [m[0][3], m[1][3], m[2][3]],
                };
                construct(k, &a.shapes[i].moved(&motion))
            })
            .collect::<Result<Vec<_>, _>>()
    });
    let placed = match made {
        Ok(s) => s,
        Err(e) => {
            let ops = vec![
                json!({"op": "making the parts", "outcome": e.outcome().word(),
                                  "error": e.message()}),
            ];
            return finish(c, e.outcome(), ops, vec![]);
        }
    };
    // A ball round each placed part: its shape's box turns with the part, the ball does not.
    let balls: Vec<(Vec3, f64)> = a
        .parts
        .iter()
        .map(|&(i, m)| {
            let (lo, hi) =
                oracle::bounds(&Shape::Prim(a.shapes[i].clone())).expect("a primitive has a box");
            let mid = [0, 1, 2].map(|j| 0.5 * (lo[j] + hi[j]));
            let r = 0.5 * (0..3).map(|j| (hi[j] - lo[j]).powi(2)).sum::<f64>().sqrt();
            (apply(&m, mid), r)
        })
        .collect();
    // Timed by size class, so assemblies of about one size share a row of the report.
    let class = match placed.len() {
        0..=15 => 10,
        16..=45 => 30,
        _ => 100,
    };
    let name = format!("interference ≈{class} parts");
    let t = Instant::now();
    let r = attempt(|| {
        let mut got = Vec::new();
        for i in 0..placed.len() {
            for j in i + 1..placed.len() {
                let apart = (0..3)
                    .map(|x| (balls[i].0[x] - balls[j].0[x]).powi(2))
                    .sum::<f64>()
                    .sqrt();
                if apart - balls[i].1 - balls[j].1 > a.clearance {
                    continue;
                }
                let m = k.interference(&placed[i], &placed[j])?;
                if m.volume > 0.0 || m.gap < a.clearance {
                    got.push(Clash {
                        i,
                        j,
                        volume: m.volume,
                        gap: m.gap,
                    });
                }
            }
        }
        Ok(got)
    });
    let ms = t.elapsed().as_secs_f64() * 1e3;
    let got = match r {
        Ok(g) => g,
        Err(e) => {
            let ops = vec![json!({"op": name, "ms": ms, "outcome": e.outcome().word(),
                                  "error": e.message()})];
            return finish(c, e.outcome(), ops, vec![]);
        }
    };
    let ops = vec![json!({"op": name, "ms": ms, "outcome": "done", "clashes": got.len()})];
    let key = |x: &Clash| (x.i.min(x.j), x.i.max(x.j));
    let found: BTreeMap<(usize, usize), &Clash> = got.iter().map(|x| (key(x), x)).collect();
    let want: BTreeMap<(usize, usize), &Clash> = a.clashes.iter().map(|x| (key(x), x)).collect();
    let missed: Vec<_> = want.keys().filter(|p| !found.contains_key(p)).collect();
    let extra: Vec<_> = found.keys().filter(|p| !want.contains_key(p)).collect();
    let mut checks = vec![record(
        "B27",
        missed.is_empty() && extra.is_empty(),
        format!(
            "{} pairs missed {:?}, {} pairs extra {:?}",
            missed.len(),
            missed.iter().take(4).collect::<Vec<_>>(),
            extra.len(),
            extra.iter().take(4).collect::<Vec<_>>()
        ),
    )];
    let off = || {
        let mut off = Vec::new();
        for (p, w) in &want {
            let Some(g) = found.get(p) else { continue };
            let (si, sj) = (a.parts[p.0].0, a.parts[p.1].0);
            let area = a.shapes[si].area() + a.shapes[sj].area();
            let vb = volume_bound(area, w.volume);
            let gb = Bound::linear(10.0, 1e-9 * 1e3);
            if !meets(VOLUME, g.volume, w.volume, vb) || !meets(LENGTH, g.gap, w.gap, gb) {
                off.push(format!(
                    "{p:?}: volume {:.3e} against {:.3e}, gap {:.3e} against {:.3e}",
                    g.volume, w.volume, g.gap, w.gap
                ));
            }
        }
        off
    };
    checks.push(record(
        "B27",
        tiers(|| off().is_empty()),
        off().iter().take(4).cloned().collect::<Vec<_>>().join("; "),
    ));
    finish(c, Outcome::Pass, ops, checks)
}

/// Runs a pattern case: B28, a boolean of many solids in one call, against its closed form and
/// against the same booleans one at a time.
fn run_many<K: Kernel<Solid: Clone + 'static>>(k: &mut K, c: &Case, m: &Many) -> Value {
    let function = if m.target.is_some() {
        "difference_all"
    } else {
        "union_all"
    };
    let prims: Vec<&Primitive> = m.target.iter().chain(&m.tools).collect();
    if !offers(k, &[function], &prims) {
        return finish(c, Outcome::Unsupported, vec![], vec![]);
    }
    let made = attempt(|| {
        let target = m.target.as_ref().map(|t| construct(k, t)).transpose()?;
        let tools = m
            .tools
            .iter()
            .map(|t| construct(k, t))
            .collect::<Result<Vec<_>, _>>()?;
        Ok((target, tools))
    });
    let (target, tools) = match made {
        Ok(x) => x,
        Err(e) => {
            let ops = vec![
                json!({"op": "making the solids", "outcome": e.outcome().word(),
                                  "error": e.message()}),
            ];
            return finish(c, e.outcome(), ops, vec![]);
        }
    };
    let refs: Vec<&K::Solid> = tools.iter().collect();
    let n = refs.len();
    let mut ops = Vec::new();
    let mut worst = Outcome::Pass;
    let mut timed = |k: &mut K, name: String, f: &dyn Fn(&mut K) -> Result<K::Solid, Refusal>| {
        let t = Instant::now();
        let r = attempt(|| {
            f(k).map(|s| {
                if name.starts_with("all at once") {
                    export::keep("result", "main", &s);
                }
                k.measure(&s)
            })
        });
        let ms = t.elapsed().as_secs_f64() * 1e3;
        match r {
            Ok(g) => {
                ops.push(
                    json!({"op": name, "ms": ms, "outcome": "done", "volume": g.volume,
                                "area": g.area}),
                );
                Some(g)
            }
            Err(e) => {
                ops.push(json!({"op": name, "ms": ms, "outcome": e.outcome().word(),
                                "error": e.message()}));
                worst = worst.max(e.outcome());
                None
            }
        }
    };
    let all = timed(k, format!("all at once ×{n}"), &|k| match &target {
        Some(t) => k.difference_all(t, &refs),
        None => k.union_all(&refs),
    });
    let each = timed(k, format!("one at a time ×{n}"), &|k| {
        let (mut acc, rest) = match &target {
            Some(t) => (k.difference(t, refs[0])?, &refs[1..]),
            None => (k.union(refs[0], refs[1])?, &refs[2..]),
        };
        for s in rest {
            acc = if target.is_some() {
                k.difference(&acc, s)?
            } else {
                k.union(&acc, s)?
            };
        }
        Ok(acc)
    });
    let vb = volume_bound(m.area, m.volume);
    let mut checks = Vec::new();
    if let Some(g) = &all {
        checks.push(record("B1", valid(&g.issues), g.issues.join("; ")));
        let (dv, da) = (g.volume - m.volume, g.area - m.area);
        checks.push(record(
            "B28",
            tiers(|| within(VOLUME, dv, vb) && within(AREA, da, area_bound(m.area))),
            String::new(),
        ));
        if let Some(e) = &each {
            let d = e.volume - g.volume;
            checks.push(record(
                "B28",
                tiers(|| within(VOLUME, d, vb)),
                format!("one at a time off by {d:.3e}"),
            ));
        }
    }
    finish(c, worst, ops, checks)
}

/// Runs a mirror case: B29, the part joined to its image in a mirror.
fn run_mirror<K: Kernel<Solid: Clone + 'static>>(k: &mut K, c: &Case, m: &Mirror) -> Value {
    let Shape::Prim(p) = &c.a else {
        return finish(c, Outcome::Crash, vec![], vec![]);
    };
    if !offers(k, &["transform"], &[p]) {
        return finish(c, Outcome::Unsupported, vec![], vec![]);
    }
    let t = Instant::now();
    let r = attempt(|| {
        let a = construct(k, p)?;
        let image = mirror_image(k, p, &a, m.matrix)?;
        let joined = k.union(&a, &image)?;
        export::keep("result", "main", &joined);
        Ok(k.measure(&joined))
    });
    let ms = t.elapsed().as_secs_f64() * 1e3;
    let g = match r {
        Ok(g) => g,
        Err(e) => {
            let ops = vec![json!({"op": "a ∪ mirrored a", "ms": ms,
                                  "outcome": e.outcome().word(), "error": e.message()})];
            return finish(c, e.outcome(), ops, vec![]);
        }
    };
    let ops = vec![json!({"op": "a ∪ mirrored a", "ms": ms, "outcome": "done",
                          "volume": g.volume, "area": g.area})];
    let vb = volume_bound(m.area, m.volume);
    let (dv, da) = (g.volume - m.volume, g.area - m.area);
    let checks = vec![
        record("B1", valid(&g.issues), g.issues.join("; ")),
        record(
            "B29",
            tiers(|| within(VOLUME, dv, vb) && within(AREA, da, area_bound(m.area))),
            String::new(),
        ),
    ];
    finish(c, Outcome::Pass, ops, checks)
}

/// How far a normal may turn from the exact one, per mm of the tier: 1e-6 rad at 1e-7 mm, 1e-5 at
/// 1e-6, 1e-4 at 1e-5 and 1e-2 at 1e-3. The same for every kernel, as every tiered bound is.
const NORMAL_PER_MM: f64 = 10.0;

/// How the kernel's normals at points meet the expected at the tier being judged: a unit normal
/// within [`NORMAL_PER_MM`] times the tier of each expected one, and none where none is expected.
/// A normal where none is expected, or none where one is, is off at every tier. Returns the
/// mismatches.
fn normals_off(got: &[Option<Vec3>], want: &[(Vec3, Option<Vec3>)]) -> Vec<String> {
    let mut off: Vec<String> = normals_missed(got, want)
        .into_iter()
        .map(|i| {
            let (g, (p, w)) = (&got[i], &want[i]);
            format!("point {i} {p:?}: {g:?} against {w:?}")
        })
        .collect();
    if got.len() != want.len() {
        off.push(format!("{} answers for {} points", got.len(), want.len()));
    }
    off
}

/// The indices of the places whose normal is off at the tier being judged, as [`normals_off`]
/// judges them.
fn normals_missed(got: &[Option<Vec3>], want: &[(Vec3, Option<Vec3>)]) -> Vec<usize> {
    let bound = NORMAL_PER_MM * EPS.with(|e| e.get());
    let ok = |g: &Option<Vec3>, w: &Option<Vec3>| match (g, w) {
        (Some(g), Some(w)) => (0..3).map(|k| (g[k] - w[k]).powi(2)).sum::<f64>().sqrt() <= bound,
        (None, None) => true,
        _ => false,
    };
    got.iter()
        .zip(want)
        .enumerate()
        .filter(|(_, (g, (_, w)))| !ok(g, w))
        .map(|(i, _)| i)
        .collect()
}

/// Whether the kernel's normals meet the expected, judged at each tier, the count of places off
/// at the suite's tolerance recorded; and those places, for the check's note. The first
/// [`MARKED`] places off go with the next check recorded.
fn normals_judged(got: &[Option<Vec3>], want: &[(Vec3, Option<Vec3>)]) -> (bool, Vec<String>) {
    let ok = tiers(|| tally("places off", normals_off(got, want).len(), 0));
    let places = normals_missed(got, want)
        .into_iter()
        .take(MARKED)
        .map(|i| json!({"p": want[i].0, "want": want[i].1, "got": got[i]}))
        .collect();
    PLACES.with(|m| m.borrow_mut().normals = places);
    (ok, normals_off(got, want))
}

/// Runs a normals case: B30, the outward normals at points of a solid's boundary.
fn run_normals<K: Kernel>(k: &mut K, c: &Case, n: &Normals) -> Value {
    let prims: Vec<&Primitive> = [&c.a, &c.b]
        .into_iter()
        .filter_map(|s| match s {
            Shape::Prim(p) => Some(p),
            Shape::Bool(..) => None,
        })
        .collect();
    if !offers(k, &["normal"], &prims) {
        return finish(c, Outcome::Unsupported, vec![], vec![]);
    }
    let pts: Vec<Vec3> = n.points.iter().map(|x| x.0).collect();
    let t = Instant::now();
    let r = attempt(|| {
        let a = build(k, &c.a)?;
        let s = match n.op {
            None => a,
            Some(op) => {
                let b = build(k, &c.b)?;
                k.boolean(op, &a, &b)?
            }
        };
        k.normal(&s, &pts)
    });
    let ms = t.elapsed().as_secs_f64() * 1e3;
    match r {
        Ok(got) => {
            let (ok, off) = normals_judged(&got, &n.points);
            let ops = vec![json!({"op": "normal", "ms": ms, "outcome": "done"})];
            let checks = vec![record(
                "B30",
                ok,
                format!(
                    "{} of {} off: {}",
                    off.len(),
                    pts.len(),
                    off.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
                ),
            )];
            finish(c, Outcome::Pass, ops, checks)
        }
        Err(e) => {
            let ops = vec![
                json!({"op": "normal", "ms": ms, "outcome": e.outcome().word(),
                                  "error": e.message()}),
            ];
            finish(c, e.outcome(), ops, vec![])
        }
    }
}

/// Runs a smooth loft: sound, Q1–Q3, and Q7, that it passes through its inner sections.
fn run_loft<K: Kernel<Solid: Clone + 'static>>(k: &mut K, c: &Case, l: &LoftThrough) -> Value {
    if !offers(k, &["loft_through"], &[]) {
        let mut v = finish(c, Outcome::Unsupported, vec![], vec![]);
        v["sound"] = json!(true);
        return v;
    }
    if c.refuse {
        let r = clocked(|| {
            k.loft_through(&l.frame, &l.profiles, &l.heights)
                .map(|_| ())
        });
        return refusal(c, "loft_through", r);
    }
    let mut checks = Vec::new();
    let t = Instant::now();
    let made = attempt(|| k.loft_through(&l.frame, &l.profiles, &l.heights));
    let ms = t.elapsed().as_secs_f64() * 1e3;
    let s = match made {
        Ok(s) => s,
        Err(e) => {
            let ops = vec![json!({"op": "loft_through", "ms": ms,
                                  "outcome": e.outcome().word(), "error": e.message()})];
            checks.push(record("Q1", false, e.message()));
            let mut v = finish(c, e.outcome(), ops, checks);
            // A loft the kernel declines is scored as the refusal it is, as a sound act's is:
            // Q1 records it, and does not make it a failure.
            v["outcome"] = json!(e.outcome().word());
            v["sound"] = json!(true);
            return v;
        }
    };
    export::keep("result", "main", &s);
    let m = k.measure(&s);
    let ops = vec![json!({"op": "loft_through", "ms": ms, "outcome": "done",
                          "volume": m.volume, "area": m.area})];
    let mut ops = ops;
    checks.push(record("Q1", true, ""));
    checks.push(record("Q2", valid(&m.issues), m.issues.join("; ")));
    if offers(k, &["betti"], &[]) {
        let b = attempt(|| k.betti(&s));
        checks.push(record(
            "Q3",
            b.as_ref().is_ok_and(|&b| betti_same(b, loft_betti(l))),
            b.err().map(|e| e.message()).unwrap_or_default(),
        ));
    }
    let mut worst = Outcome::Pass;
    checks.extend(loft_crossed(k, c, l, &s, &mut ops, &mut worst));
    // Q7: each inner section's outline lies on the loft's boundary, and its cut is the profile.
    if offers(k, &["normal"], &[]) {
        let on = attempt(|| k.normal(&s, &l.outline));
        let off = match &on {
            Ok(got) => Some(got.iter().filter(|n| n.is_none()).count()),
            Err(e) if e.outcome() == Outcome::Unsupported => None,
            Err(_) => Some(l.outline.len()),
        };
        if let Some(off) = off {
            checks.push(record(
                "Q7",
                tally("outline points off the boundary", off, 0),
                String::new(),
            ));
        }
    }
    if offers(k, &["section_area"], &[]) {
        for (p, &h) in l.profiles.iter().zip(&l.heights).skip(1) {
            if h >= *l.heights.last().unwrap_or(&0.0) {
                continue;
            }
            let o = [0, 1, 2].map(|j| l.frame.origin[j] + l.frame.z[j] * h);
            let want = p.area();
            let got = attempt(|| k.section_area(&s, o, l.frame.z));
            let ok = tiers(|| matches!(got, Ok(a) if meets(AREA, a, want, area_bound(want))));
            checks.push(record(
                "Q7",
                ok,
                format!(
                    "section at {h:.3}: {:?} against {want:.9}",
                    got.map_err(|e| e.message().to_string())
                ),
            ));
        }
    }
    match scans_run(k, &s, &c.exact.scans) {
        Ok(found) => {
            for (clause, ok, detail) in found {
                checks.push(record(clause, ok, detail));
            }
        }
        Err(not_run) => checks.extend(not_run),
    }
    // B0: where the sections leave one answer, the loft is that solid.
    if let (true, Shape::Prim(p)) = (c.exact.loft_is_b, &c.b) {
        let vb = volume_bound(p.area(), p.volume());
        let (dv, da) = (m.volume - p.volume(), m.area - p.area());
        checks.push(record(
            "B0",
            tiers(|| within(VOLUME, dv, vb) && within(AREA, da, area_bound(p.area()))),
            "the loft against the prism of its sections",
        ));
        if let Some(bx) = oracle::bounds(&c.b) {
            let pts = oracle::samples(bx, SAMPLES);
            match placed(k, &s, &pts) {
                Some(Ok(placed)) => {
                    let off = pts
                        .iter()
                        .zip(&placed)
                        .filter(|(q, g)| oracle::contains(&c.b, **q) != **g)
                        .count();
                    checks.push(record(
                        "B0",
                        tally("sample points placed wrongly", off, 1),
                        format!("{off} of {} points placed differently", pts.len()),
                    ));
                }
                Some(Err(why)) => checks.push(record("B0", false, why)),
                None => {}
            }
        }
    }
    let mut v = finish(c, worst, ops, checks);
    v["sound"] = json!(true);
    v
}

/// A loft's pieces, tunnels and voids: one piece, with a tunnel through each hole every section
/// has.
fn loft_betti(l: &LoftThrough) -> [u64; 3] {
    let holes = l
        .profiles
        .first()
        .map_or(0, |p| p.loops.len().saturating_sub(1));
    [1, holes as u64, 0]
}

/// The checks of a loft that need no exact answer, as a pair case's: the loft crossed with a box
/// through its axis up to half its height, B3 and B4 on the four booleans, B12 on the crossing
/// moved, B17 on the union through STEP, and B20 on the crossing asked for twice. A step that does
/// not finish sets `worst` and leaves out the checks that need it.
fn loft_crossed<K: Kernel<Solid: Clone + 'static>>(
    k: &mut K,
    c: &Case,
    l: &LoftThrough,
    a: &K::Solid,
    ops: &mut Vec<Value>,
    worst: &mut Outcome,
) -> Vec<Value> {
    let top = l.heights.last().copied().unwrap_or(0.0);
    // Past every section the suite lofts through, which reach 12 from the axis.
    let reach = 20.0;
    let f = l.frame;
    let corner = [0, 1, 2].map(|j| f.origin[j] - f.y[j] * reach - f.z[j]);
    let cut = Primitive::Box {
        frame: crate::model::Frame {
            origin: corner,
            ..f
        },
        size: [reach, 2.0 * reach, top / 2.0 + 1.0],
    };
    let unsupported = lacks(k);
    if !makes(&unsupported, &cut)
        || ["union", "intersection", "difference"]
            .iter()
            .any(|w| unsupported.iter().any(|u| u == w))
    {
        return Vec::new();
    }
    let mut ran = |name: &str, f: &mut dyn FnMut() -> Result<Got, Refusal>| -> Option<Got> {
        let t = Instant::now();
        let r = attempt(f);
        let mut o = json!({"op": name, "ms": t.elapsed().as_secs_f64() * 1e3});
        match r {
            Ok(g) => {
                o["outcome"] = json!("done");
                o["volume"] = json!(g.volume);
                o["area"] = json!(g.area);
                ops.push(o);
                Some(g)
            }
            Err(e) => {
                o["outcome"] = json!(e.outcome().word());
                o["error"] = json!(e.message());
                if !(is_round_trip(name) && e.outcome() == Outcome::Unsupported) {
                    *worst = (*worst).max(e.outcome());
                }
                ops.push(o);
                None
            }
        }
    };
    let Some(b) = attempt(|| construct(k, &cut)).ok() else {
        return Vec::new();
    };
    let ma = ran("loft", &mut || Ok(got(k, a)));
    let mb = ran("box", &mut || Ok(got(k, &b)));
    let mut op = |name: &str, o: Op, x: &K::Solid, y: &K::Solid| {
        ran(name, &mut || k.boolean(o, x, y).map(|s| got(k, &s)))
    };
    let u = op("loft ∪ box", Op::Union, a, &b);
    let i = op("loft ∩ box", Op::Intersection, a, &b);
    let dab = op("loft ∖ box", Op::Difference, a, &b);
    let dba = op("box ∖ loft", Op::Difference, &b, a);
    let again = op("loft ∩ box again", Op::Intersection, a, &b);
    let moved = ran("moved loft ∩ moved box", &mut || {
        let x = k.loft_through(&f.moved(&c.motion), &l.profiles, &l.heights)?;
        let y = construct(k, &cut.moved(&c.motion))?;
        k.intersection(&x, &y).map(|s| got(k, &s))
    });
    let step = !unsupported
        .iter()
        .any(|u| u == "write_step" || u == "read_step");
    let rt = if step {
        ran("loft ∪ box through STEP", &mut || {
            let s = k.union(a, &b)?;
            let text = k.write_step(&s)?;
            let read = k.read_step(&text)?;
            Ok(got(k, &read))
        })
    } else {
        None
    };
    let mut checks = Vec::new();
    let (Some(ma), Some(mb)) = (ma, mb) else {
        return checks;
    };
    let vb = volume_bound(ma.area + mb.area, ma.volume + mb.volume);
    if let (Some(u), Some(i)) = (&u, &i) {
        let d = u.volume + i.volume - ma.volume - mb.volume;
        checks.push(record(
            "B3",
            tiers(|| within(VOLUME, d, vb)),
            format!("|loft ∪ box| + |loft ∩ box| − |loft| − |box| = {d:.3e}"),
        ));
    }
    if let (Some(d1), Some(d2), Some(i)) = (&dab, &dba, &i) {
        let e1 = d1.volume + i.volume - ma.volume;
        let e2 = d2.volume + i.volume - mb.volume;
        checks.push(record(
            "B4",
            tiers(|| within(VOLUME, e1, vb)),
            format!("|loft ∖ box| + |loft ∩ box| − |loft| = {e1:.3e}"),
        ));
        checks.push(record(
            "B4",
            tiers(|| within(VOLUME, e2, vb)),
            format!("|box ∖ loft| + |loft ∩ box| − |box| = {e2:.3e}"),
        ));
    }
    // Moments are taken about the world origin, so their bounds grow with the farthest point.
    let far = (0..3).map(|j| f.origin[j].powi(2)).sum::<f64>().sqrt()
        + (reach * reach * 2.0 + (top + 1.0).powi(2)).sqrt()
        + (0..3).map(|j| c.motion.t[j].powi(2)).sum::<f64>().sqrt();
    let moments = |g: &Option<Got>| g.as_ref().and_then(|g| g.mass.as_ref().ok().copied());
    if let (Some(mi), Some(mm)) = (moments(&i), moments(&moved)) {
        let (d1, d2) = mm.gap(&mi.moved(&c.motion));
        checks.push(record(
            "B12",
            tiers(|| within(FIRST, d1, vb * far) && within(SECOND, d2, vb * far * far)),
            "moved loft ∩ moved box against loft ∩ box moved",
        ));
    }
    if let (Some(u), Some(r)) = (&u, &rt)
        && u.issues.is_empty()
    {
        let (dv, da) = (r.volume - u.volume, r.area - u.area);
        let mut ok = tiers(|| {
            r.issues.is_empty()
                && within(VOLUME, dv, vb)
                && within(AREA, da, area_bound_of(u.area, u.volume))
        });
        if let (Ok(mu), Ok(mr)) = (&u.mass, &r.mass) {
            let (d1, d2) = mr.gap(mu);
            ok &= tiers(|| within(FIRST, d1, vb * far) && within(SECOND, d2, vb * far * far));
        }
        checks.push(record(
            "B17",
            ok,
            format!("loft ∪ box through STEP: {}", r.issues.join("; ")),
        ));
    }
    if let (Some(x), Some(y)) = (&i, &again) {
        let same = x.volume.to_bits() == y.volume.to_bits() && x.area.to_bits() == y.area.to_bits();
        checks.push(record(
            "B20",
            same,
            format!(
                "loft ∩ box twice: volumes {} and {}, areas {} and {}",
                x.volume, y.volume, x.area, y.area
            ),
        ));
    }
    checks
}

fn run_case<K: Kernel<Solid: Clone + 'static>>(
    k: &mut K,
    c: &Case,
    peer: Option<&mut Remote>,
) -> Value {
    if let Some(fx) = &c.exact.fixture {
        return run_fixture(k, c, fx);
    }
    if c.exact.itself {
        return run_itself(k, c);
    }
    if let Some(bx) = c.exact.bbox {
        return run_bbox(k, c, bx);
    }
    if !c.exact.closest.is_empty() {
        return run_closest(k, c);
    }
    if !c.exact.sides.is_empty() {
        return run_sides(k, c);
    }
    if let Some((o, n)) = c.exact.split {
        return run_split(k, c, o, n);
    }
    if let Some(s) = &c.exact.section {
        return run_section(k, c, s);
    }
    if let Some(s) = &c.exact.sew {
        return run_sew(k, c, s);
    }
    if let Some(cv) = &c.exact.curvature {
        return run_curvature(k, c, cv);
    }
    if let Some(d) = &c.exact.drawing {
        return run_projection(k, c, d);
    }
    if let Some(d) = &c.exact.display {
        return run_display(k, c, d);
    }
    if let Some(steps) = &c.exact.chain {
        return run_chain(k, c, steps);
    }
    if let Some(f) = &c.feature {
        return run_feature(k, c, f);
    }
    if let Some(a) = &c.exact.assembly {
        return run_assembly(k, c, a);
    }
    if let Some(m) = &c.exact.many {
        return run_many(k, c, m);
    }
    if let Some(m) = &c.exact.mirror {
        return run_mirror(k, c, m);
    }
    if let Some(n) = &c.exact.normals {
        return run_normals(k, c, n);
    }
    if let Some(l) = &c.exact.loft {
        return run_loft(k, c, l);
    }
    if let Some(f) = &c.nist {
        return run_nist(k, c, f);
    }
    if c.step {
        return run_step(k, c);
    }
    if let Some(m) = c.matrix {
        if c.family == "stretches" {
            return run_affine(k, c, m, "affine", "B32");
        }
        // A matrix further off a similarity than `transform` allows, which a kernel may refuse
        // or map as `affine` does.
        if c.exact.at_limit.is_some() {
            return run_affine(k, c, m, "transform", "B25");
        }
        return run_transform(k, c, m);
    }
    let unsupported = lacks(k);
    let short = |outcome: Outcome, ops: Vec<Value>, checks: Vec<Value>| {
        json!({"id": c.id, "family": c.family, "outcome": outcome.word(),
               "a": c.a.to_json(), "b": c.b.to_json(), "checks": checks, "ops": ops})
    };
    // A constructor's own test asks for the constructor, to make its solid or to refuse a bad
    // one; every other case takes its stand-in.
    let direct = (c.refuse || crate::generate::CONSTRUCTORS.contains(&c.family))
        && kinds(&c.a).iter().any(|kd| unsupported.contains(kd));
    if direct || !makes_all(&unsupported, &c.a) || !makes_all(&unsupported, &c.b) {
        return short(Outcome::Unsupported, vec![], vec![]);
    }
    if c.refuse {
        // B18: an invalid input must be refused.
        let (r, ms) = clocked(|| build(k, &c.a).map(|_| ()));
        let said = if r.is_ok() { "done" } else { "refused" };
        let ops = vec![json!({"op": "make a", "outcome": said, "ms": ms})];
        let (outcome, detail) = match &r {
            Ok(()) => (Outcome::Fail, "accepted an invalid input".to_string()),
            // A kernel that says it cannot do this has not judged the input.
            Err(Ran::Refused(e)) if e.kind != Kind::Unsupported => {
                (Outcome::Pass, format!("refused, {e}"))
            }
            Err(e) => (e.outcome(), e.message()),
        };
        let ok = outcome == Outcome::Pass;
        return short(outcome, ops, vec![record("B18", ok, detail)]);
    }
    let supports = |f: &str| !unsupported.iter().any(|u| u == f);
    let mut ops: Vec<Value> = Vec::new();
    let mut worst = Outcome::Pass;
    // Runs and measures one operation, records it, and gives back its measure if it completed.
    let mut ran = |name: &str, f: &mut dyn FnMut() -> Result<Got, Refusal>| -> Option<Got> {
        let t = Instant::now();
        let r = attempt(f);
        let mut o = json!({"op": name, "ms": t.elapsed().as_secs_f64() * 1e3});
        let out = match r {
            Ok(m) => {
                o["outcome"] = json!("done");
                o["volume"] = json!(m.volume);
                o["area"] = json!(m.area);
                if !m.issues.is_empty() {
                    o["issues"] = json!(m.issues);
                }
                match &m.mass {
                    Ok(mm) if mm.v.abs() > 0.0 => {
                        o["centroid"] = json!(mm.f.map(|x| x / mm.v));
                    }
                    Ok(_) => {}
                    Err(e) => o["mass_error"] = json!(e.to_string()),
                }
                // A refused query refuses the case, as a refused operation does.
                if m.mass_refused {
                    worst = worst.max(Outcome::Refused);
                }
                Some(m)
            }
            Err(r) => {
                o["outcome"] = json!(r.outcome().word());
                o["error"] = json!(r.message());
                // The round trip through STEP is a check on the side: a kernel that cannot read
                // this file back is left out of that check, and judged on the rest.
                let aside = is_round_trip(name) && r.outcome() == Outcome::Unsupported;
                if !aside {
                    worst = worst.max(r.outcome());
                }
                None
            }
        };
        ops.push(o);
        out
    };

    let ((ra, ma), (rb, mb)) = (clocked(|| build(k, &c.a)), clocked(|| build(k, &c.b)));
    let (a, b) = match (ra, rb) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) => {
            // An operand at a limit, as a horn torus, may be refused. The time is that of making
            // both operands, the one refused among them.
            if let Some(note) = refused_at_limit(c, &e) {
                let op = json!({"op": "make a, b", "outcome": "refused", "ms": ma + mb});
                return short(Outcome::Pass, vec![op], vec![note]);
            }
            let (outcome, msg) = (e.outcome(), e.message().to_string());
            return json!({"id": c.id, "family": c.family, "outcome": outcome.word(),
                          "a": c.a.to_json(), "b": c.b.to_json(),
                          "error": format!("making an operand: {msg}"), "checks": [], "ops": []});
        }
    };
    let op = |k: &mut K, name: &str, o: Op, x: &K::Solid, y: &K::Solid| {
        k.boolean(o, x, y).map(|s| {
            export::keep(name, "main", &s);
            got(k, &s)
        })
    };
    export::keep("a", "main", &a);
    export::keep("b", "main", &b);
    let ma = ran("a", &mut || Ok(got(k, &a)));
    let mb = ran("b", &mut || Ok(got(k, &b)));
    let u = ran("a ∪ b", &mut || op(k, "a ∪ b", Op::Union, &a, &b));
    let i = ran("a ∩ b", &mut || op(k, "a ∩ b", Op::Intersection, &a, &b));
    let ib = ran("b ∩ a", &mut || op(k, "b ∩ a", Op::Intersection, &b, &a));
    let dab = ran("a ∖ b", &mut || op(k, "a ∖ b", Op::Difference, &a, &b));
    let dba = ran("b ∖ a", &mut || op(k, "b ∖ a", Op::Difference, &b, &a));
    let (am, bm) = (c.a.moved(&c.motion), c.b.moved(&c.motion));
    let im = ran("moved a ∩ moved b", &mut || {
        let (x, y) = (build(k, &am)?, build(k, &bm)?);
        op(k, "moved a ∩ moved b", Op::Intersection, &x, &y)
    });
    let step = supports("write_step") && supports("read_step");
    let text = step
        .then(|| {
            attempt(|| {
                let u = k.union(&a, &b)?;
                k.write_step(&u)
            })
            .ok()
        })
        .flatten();
    let rt = step
        .then(|| {
            ran("a ∪ b through STEP", &mut || {
                let text = text.as_ref().ok_or("writing a ∪ b as STEP failed")?;
                let read = k.read_step(text)?;
                export::keep("a ∪ b from STEP", "main", &read);
                Ok(got(k, &read))
            })
        })
        .flatten();
    // In the families whose operands touch, a ∖ b goes through STEP too: there a void or a notch
    // meets the skin at points or along lines, which a writer must keep apart as it does a union's.
    // Where `a` lies wholly in `b`, as one sphere touching another from inside, `a ∖ b` is empty;
    // `b ∖ a`, a void touching the skin, is the solid to send. The case's closed forms say which.
    let a_in_b = match (&c.a, c.exact.intersection_volume) {
        (Shape::Prim(p), Some(i)) => p.volume() - i <= 1e-9 * p.volume(),
        _ => false,
    };
    let (first, second, through) = if a_in_b {
        (&b, &a, "b ∖ a through STEP")
    } else {
        (&a, &b, "a ∖ b through STEP")
    };
    let rt_difference = (step && TOUCHING.contains(&c.family))
        .then(|| {
            ran(through, &mut || {
                let d = k.difference(first, second)?;
                let text = k.write_step(&d)?;
                let read = k.read_step(&text)?;
                export::keep(&through.replace("through", "from"), "main", &read);
                Ok(got(k, &read))
            })
        })
        .flatten();
    // The same file read by another kernel: what one writes, the other must read.
    let exchanged = match (peer, &text) {
        (Some(p), Some(t)) => Some(attempt(|| {
            let s = p.read_step(t)?;
            Ok(p.measure(&s))
        })),
        _ => None,
    };
    // B20 asks for the intersection again: the same input must give the same answer.
    let again = ran("a ∩ b again", &mut || {
        op(k, "a ∩ b again", Op::Intersection, &a, &b)
    });
    // B26: a ray through a ∪ b, from outside its box, toward a point near its middle.
    let union_shape = Shape::bool(Op::Union, c.a.clone(), c.b.clone());
    let ray = oracle::bounds(&union_shape).map(|(lo, hi)| {
        let mid = [0, 1, 2].map(|i| 0.5 * (lo[i] + hi[i]));
        let half = (0..3).map(|i| (hi[i] - lo[i]).powi(2)).sum::<f64>().sqrt();
        let d = c.motion.r[1];
        let aside = c.motion.r[2].map(|x| x * 0.1 * half);
        let o = [0, 1, 2].map(|i| mid[i] + aside[i] - d[i] * 1.5 * half);
        (o, d, 3.0 * half)
    });
    let ray_hits = match (ray, supports("raycast")) {
        (Some((o, d, _)), true) => Some(attempt(|| {
            let u = k.union(&a, &b)?;
            Ok(crossings(k.raycast(&u, o, d)?, d))
        })),
        _ => None,
    };
    // The Betti numbers of the operands and results whose ones are known.
    let topo = |k: &mut K, x: &K::Solid| attempt(|| k.betti(x)).ok();
    let betti_a = c.exact.betti_a.and(topo(k, &a));
    let betti_b = c.exact.betti_b.and(topo(k, &b));
    let betti_u = c
        .exact
        .betti_union
        .and_then(|_| attempt(|| k.union(&a, &b)).ok())
        .and_then(|s| topo(k, &s));
    let betti_d = c
        .exact
        .betti_difference
        .and_then(|_| attempt(|| k.difference(&a, &b)).ok())
        .and_then(|s| topo(k, &s));
    let betti_i = c
        .exact
        .betti_intersection
        .and_then(|_| attempt(|| k.intersection(&a, &b)).ok())
        .and_then(|s| topo(k, &s));
    let marked = marked_checks(k, c, &a, &b);
    // The intersection's section by a plane through its sample box, square to a direction drawn
    // from the case's motion, and its mesh.
    let inter = attempt(|| k.intersection(&a, &b)).ok();
    let plane =
        oracle::bounds(&Shape::bool(Op::Intersection, c.a.clone(), c.b.clone())).map(|(lo, hi)| {
            let mid = [0, 1, 2].map(|i| 0.5 * (lo[i] + hi[i]));
            (mid, c.motion.r[0])
        });
    let section = match (&inter, plane, supports("section_area")) {
        (Some(s), Some((o, n)), true) => Some(attempt(|| k.section_area(s, o, n))),
        _ => None,
    };
    let meshed = match (&inter, supports("mesh")) {
        (Some(s), true) => Some(attempt(|| k.mesh(s, MESH_TOLERANCE))),
        _ => None,
    };
    let after = (attempt(|| Ok(k.measure(&a))), attempt(|| Ok(k.measure(&b))));
    // Distances: both ways round, and after the rigid motion.
    let mut far = |name: &str, f: &mut dyn FnMut() -> Result<f64, Refusal>| -> Option<f64> {
        let t = Instant::now();
        let r = attempt(f);
        let mut o = json!({"op": name, "ms": t.elapsed().as_secs_f64() * 1e3});
        let out = match r {
            Ok(d) => {
                o["outcome"] = json!("done");
                o["distance"] = json!(d);
                Some(d)
            }
            Err(r) => {
                o["outcome"] = json!(r.outcome().word());
                o["error"] = json!(r.message());
                // The round trip through STEP is a check on the side: a kernel that cannot read
                // this file back is left out of that check, and judged on the rest.
                let aside = is_round_trip(name) && r.outcome() == Outcome::Unsupported;
                if !aside {
                    worst = worst.max(r.outcome());
                }
                None
            }
        };
        ops.push(o);
        out
    };
    // Distance to an empty solid is undefined, so a built operand that came out empty is not asked.
    let empty = |g: &Option<Got>| g.as_ref().is_some_and(|g| g.volume.abs() < 1e-12);
    let (d_ab, d_ba, d_moved) = if empty(&ma) || empty(&mb) || !supports("distance") {
        (None, None, None)
    } else {
        (
            far("distance a b", &mut || k.distance(&a, &b)),
            far("distance b a", &mut || k.distance(&b, &a)),
            far("distance moved a b", &mut || {
                let (x, y) = (build(k, &am)?, build(k, &bm)?);
                k.distance(&x, &y)
            }),
        )
    };
    let meeting = if c.exact.interference && !empty(&ma) && !empty(&mb) && supports("interference")
    {
        let t = Instant::now();
        let r = attempt(|| k.interference(&a, &b));
        let mut o = json!({"op": "interference a b", "ms": t.elapsed().as_secs_f64() * 1e3});
        match r {
            Ok(m) => {
                o["outcome"] = json!("done");
                o["volume"] = json!(m.volume);
                o["gap"] = json!(m.gap);
                ops.push(o);
                Some(m)
            }
            Err(e) => {
                o["outcome"] = json!(e.outcome().word());
                o["error"] = json!(e.message());
                worst = worst.max(e.outcome());
                ops.push(o);
                None
            }
        }
    } else {
        None
    };

    let mut interop: Option<Value> = None;
    if let Some(Err(e)) = &exchanged {
        interop = Some(json!({"agrees": false, "error": e.message()}));
    }
    for (name, r) in [
        ("section", section.as_ref().map(|r| r.as_ref().map(|_| ()))),
        ("mesh", meshed.as_ref().map(|r| r.as_ref().map(|_| ()))),
        ("raycast", ray_hits.as_ref().map(|r| r.as_ref().map(|_| ()))),
    ] {
        if let Some(Err(e)) = r {
            ops.push(json!({"op": name, "outcome": e.outcome().word(), "error": e.message()}));
            worst = worst.max(e.outcome());
        }
    }
    let mut checks: Vec<Check> = Vec::new();
    let mut check = |clause: &'static str, ok: bool, note: String| {
        checks.push(Check::taken(clause, ok, &note));
    };
    // B1: every result is valid, built operands among them.
    for (name, r) in [
        ("a", &ma),
        ("b", &mb),
        ("a ∪ b", &u),
        ("a ∩ b", &i),
        ("b ∩ a", &ib),
        ("a ∖ b", &dab),
        ("b ∖ a", &dba),
    ] {
        if let Some(r) = r {
            check(
                "B1",
                valid(&r.issues),
                format!("{name}: {}", r.issues.join("; ")),
            );
        }
    }
    if let (Some(ma), Some(mb)) = (&ma, &mb) {
        let area = ma.area + mb.area;
        let vb = volume_bound(area, ma.volume + mb.volume);
        // B0: the operands are the shapes asked for: a primitive by its closed forms, a built
        // one by the suite's sampled estimate of its volume.
        for (name, got, want) in [("a", ma, &c.a), ("b", mb, &c.b)] {
            match want {
                Shape::Prim(p) => b0_primitive(&mut check, name, got, p, vb),
                Shape::Bool(..) => {
                    let Some(bx) = oracle::bounds(want) else {
                        continue;
                    };
                    let (est, allow, _, _) = sampled(bx, |p| oracle::contains(want, p));
                    check(
                        "B0",
                        tiers(|| meets(VOLUME, got.volume, est, vb + allow)),
                        format!(
                            "{name}: volume {:.6} against a sampled {est:.6} ± {:.2e}",
                            got.volume,
                            (vb + allow).now()
                        ),
                    );
                }
            }
        }
        // B2: closed forms. An intersection far smaller than its operands is held to its own
        // area, since the operands' bound would pass it missing.
        if let (Some(i), Some(want)) = (&i, c.exact.intersection_volume) {
            let own = match (c.exact.small_intersection, c.exact.intersection_area) {
                (true, Some(area)) => volume_bound(area, want),
                _ => vb,
            };
            let ok = tiers(|| meets(VOLUME, i.volume, want, own));
            check(
                "B2",
                ok,
                format!("a ∩ b volume {:.9} against {want:.9}", i.volume),
            );
        }
        if let (Some(i), Some(want)) = (&i, c.exact.intersection_area) {
            let v = c.exact.intersection_volume.unwrap_or(i.volume);
            let ok = tiers(|| meets(AREA, i.area, want, area_bound_of(want, v)));
            check(
                "B2",
                ok,
                format!("a ∩ b area {:.9} against {want:.9}", i.area),
            );
        }
        // B3: inclusion–exclusion.
        if let (Some(u), Some(i)) = (&u, &i) {
            let d = u.volume + i.volume - ma.volume - mb.volume;
            check(
                "B3",
                tiers(|| within(VOLUME, d, vb)),
                format!("|a∪b| + |a∩b| − |a| − |b| = {d:.3e}"),
            );
        }
        // B4: each operand is its difference and the intersection.
        if let (Some(d1), Some(d2), Some(i)) = (&dab, &dba, &i) {
            let (e1, e2) = (
                d1.volume + i.volume - ma.volume,
                d2.volume + i.volume - mb.volume,
            );
            check(
                "B4",
                tiers(|| within(VOLUME, e1, vb)),
                format!("|a∖b| + |a∩b| − |a| = {e1:.3e}"),
            );
            check(
                "B4",
                tiers(|| within(VOLUME, e2, vb)),
                format!("|b∖a| + |a∩b| − |b| = {e2:.3e}"),
            );
        }
        // B5: intersection is symmetric.
        if let (Some(i), Some(ib)) = (&i, &ib) {
            let d = i.volume - ib.volume;
            check(
                "B5",
                tiers(|| within(VOLUME, d, vb)),
                format!("|a∩b| − |b∩a| = {d:.3e}"),
            );
        }
        // B6: moving both operands rigidly changes nothing.
        if let (Some(i), Some(im)) = (&i, &im) {
            let d = im.volume - i.volume;
            check(
                "B6",
                tiers(|| within(VOLUME, d, vb)),
                format!("|a∩b| moved − unmoved = {d:.3e}"),
            );
        }
        // B7: the operations leave their inputs as they were.
        if let (Ok(a2), Ok(b2)) = &after {
            let same = a2.volume == ma.volume && b2.volume == mb.volume;
            check("B7", same, "operand volumes after the operations".into());
        }
        // Moments are taken about the world origin, so their bounds scale with the farthest a
        // point of either operand lies from it.
        let reach = [&c.a, &c.b]
            .iter()
            .filter_map(|s| oracle::bounds(s))
            .flat_map(|(lo, hi)| {
                (0..8).map(move |i| {
                    let p = [0, 1, 2].map(|k| if i & (1 << k) == 0 { lo[k] } else { hi[k] });
                    (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt()
                })
            })
            .fold(0.0, f64::max);
        let (fb, sb) = (vb * reach, vb * reach * reach);
        let moments = |g: &Option<Got>| g.as_ref().and_then(|g| g.mass.as_ref().ok().copied());
        let mut shared = false;
        // B8 and B9: the suite's own sample of the intersection, from the exact operands.
        let both = Shape::bool(Op::Intersection, c.a.clone(), c.b.clone());
        if let Some(bx) = oracle::bounds(&both) {
            let (est, own, pts, truth) = sampled(bx, |p| oracle::contains(&both, p));
            shared = truth.iter().any(|&t| t);
            let n = pts.len();
            let allow = vb + stated_allowance(bx, n, own, c.exact.intersection_volume);
            if let Some(i) = &i {
                check(
                    "B8",
                    tiers(|| meets(VOLUME, i.volume, est, allow)),
                    format!(
                        "|a∩b| {:.6} against a sampled {est:.6} ± {:.2e}",
                        i.volume,
                        allow.now()
                    ),
                );
            }
            // B12: the intersection's moments against the sample's.
            if let Some(mi) = moments(&i) {
                let (est, tol) = mass::sampled(oracle::volume(bx), &pts, &truth);
                let worst_off = || {
                    (0..3)
                        .map(|a| (mi.f[a] - est.f[a]).abs() / (tol.f[a] + fb.now()))
                        .chain((0..9).map(|x| {
                            let (a, b) = (x / 3, x % 3);
                            (mi.s[a][b] - est.s[a][b]).abs() / (tol.s[a][b] + sb.now())
                        }))
                        .fold(0.0, f64::max)
                };
                check(
                    "B12",
                    tiers(|| worst_off() <= 1.0),
                    format!(
                        "a∩b moments against the sample's: {:.2} of the allowance",
                        worst_off()
                    ),
                );
            }
            let t = Instant::now();
            let classified = attempt(|| {
                let s = k.boolean(Op::Intersection, &a, &b)?;
                Ok(k.holds(&s, &pts))
            });
            let ms = t.elapsed().as_secs_f64() * 1e3;
            match classified {
                Ok(Ok(got)) => {
                    let holds = |p: Vec3| oracle::contains(&both, p);
                    let (off, excused) = misplaced(&pts, &got, &truth, holds);
                    // The first points placed wrongly, those excused near the boundary left out.
                    let shown: Vec<Value> = pts
                        .iter()
                        .zip(got.iter().zip(&truth))
                        .filter(|(p, (g, t))| g != t && !oracle::near_boundary(holds, **p, EXCUSED))
                        .take(5)
                        .map(|(p, (_, t))| json!({"point": p, "inside": t}))
                        .collect();
                    check(
                        "B9",
                        tally("sample points placed wrongly", off, 1),
                        format!(
                            "{off} of {n} sample points classified against the operands{}",
                            excused_words(excused)
                        ),
                    );
                    ops.push(json!({"op": "classify a ∩ b", "outcome": "done", "ms": ms,
                                    "mismatched": off, "excused": excused, "first": shown}));
                }
                Ok(Err(e)) if e.kind == Kind::Unsupported => {}
                Ok(Err(e)) => {
                    check("B9", false, unplaced(&e.to_string()));
                    ops.push(
                        json!({"op": "classify a ∩ b", "outcome": "refused", "ms": ms,
                                    "error": e.to_string()}),
                    );
                }
                Err(r) => {
                    // An intersection that declines is judged by its own checks, not here.
                    if !matches!(r, Ran::Refused(_)) {
                        worst = worst.max(r.outcome());
                    }
                    ops.push(
                        json!({"op": "classify a ∩ b", "outcome": r.outcome().word(),
                                    "ms": ms, "error": r.message()}),
                    );
                }
            }
        }
        let fits = |x: mass::Moments, y: mass::Moments, fb: Bound, sb: Bound| {
            let (d1, d2) = x.gap(&y);
            (
                tiers(|| within(FIRST, d1, fb) && within(SECOND, d2, sb)),
                String::new(),
            )
        };
        // B10: each primitive operand's moments meet their closed forms.
        let own = |g: &Got| g.mass.as_ref().ok().copied();
        for (name, g, want) in [("a", ma, &c.a), ("b", mb, &c.b)] {
            if let (Some(m), Shape::Prim(p)) = (own(g), want) {
                let (ok, how) = fits(m, mass::of(p), fb, sb);
                check("B10", ok, format!("{name} moments: {how}"));
            }
        }
        // B11: moments add up as volumes do.
        if let (Some(ma), Some(mb)) = (own(ma), own(mb)) {
            if let (Some(mu), Some(mi)) = (moments(&u), moments(&i)) {
                let (ok, how) = fits(mu.plus(&mi, 1.0), ma.plus(&mb, 1.0), fb, sb);
                check("B11", ok, format!("a∪b + a∩b against a + b: {how}"));
            }
            for (name, d, whole) in [("a∖b", &dab, ma), ("b∖a", &dba, mb)] {
                if let (Some(md), Some(mi)) = (moments(d), moments(&i)) {
                    let (ok, how) = fits(md.plus(&mi, 1.0), whole, fb, sb);
                    check(
                        "B11",
                        ok,
                        format!("{name} + a∩b against its operand: {how}"),
                    );
                }
            }
        }
        // B12: moving both operands moves the intersection's moments with them.
        if let (Some(mi), Some(mim)) = (moments(&i), moments(&im)) {
            let t = c.motion.t;
            let far_reach = reach + (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
            let (fb, sb) = (vb * far_reach, vb * far_reach * far_reach);
            let (ok, how) = fits(mim, mi.moved(&c.motion), fb, sb);
            check("B12", ok, format!("moved a∩b against a∩b moved: {how}"));
        }
        // B19: the Betti numbers known for operands and results.
        for (name, want, gotten) in [
            ("a", c.exact.betti_a, betti_a),
            ("b", c.exact.betti_b, betti_b),
            ("a ∪ b", c.exact.betti_union, betti_u),
            ("a ∖ b", c.exact.betti_difference, betti_d),
            ("a ∩ b", c.exact.betti_intersection, betti_i),
        ] {
            if let (Some(w), Some(g)) = (want, gotten) {
                // Where `a` pinches, its interior's numbers are as right as the closed set's.
                let inner = c.exact.betti_a_interior.filter(|_| name == "a");
                let (ok, note) = betti_either(g, w, inner);
                check("B19", ok, format!("{name}{note}"));
            }
        }
        // B20: the intersection asked for twice is the same to the last bit.
        if let (Some(x), Some(y)) = (&i, &again) {
            let same =
                x.volume.to_bits() == y.volume.to_bits() && x.area.to_bits() == y.area.to_bits();
            check(
                "B20",
                same,
                format!(
                    "a ∩ b twice: volumes {} and {}, areas {} and {}",
                    x.volume, y.volume, x.area, y.area
                ),
            );
        }
        // B21: the section's area against the suite's sample of the plane.
        if let (Some(Ok(area)), Some((o, n))) = (&section, plane) {
            let (est, allow) = oracle::section_area(
                &Shape::bool(Op::Intersection, c.a.clone(), c.b.clone()),
                o,
                n,
                SAMPLES,
            );
            let tol = Bound::linear(10.0 * reach, allow + 1e-9 * est.abs());
            check(
                "B21",
                tiers(|| meets(AREA, *area, est, tol)),
                format!(
                    "section area {area:.6} against a sampled {est:.6} ± {:.2e}",
                    tol.now()
                ),
            );
        }
        // Interop, not conformance: a ∪ b written by this kernel and read by the peer, recorded
        // as agreeing when the peer's solid is valid with the volume the suite's sample gives.
        // It scores neither kernel, since a mismatch may be either's.
        let both = Shape::bool(Op::Union, c.a.clone(), c.b.clone());
        if let (Some(Ok(m)), Some(bx)) = (&exchanged, oracle::bounds(&both)) {
            let (est, allow, _, _) = sampled(bx, |p| oracle::contains(&both, p));
            let agrees = m.issues.is_empty() && (m.volume - est).abs() <= allow + vb.now();
            interop = Some(json!({"agrees": agrees, "volume": m.volume, "sampled": est,
                                  "issues": m.issues}));
        }
        // B23: the intersection's mesh is closed, faces outward, and holds its volume.
        if let (Some(Ok(mesh)), Some(i)) = (&meshed, &i)
            && i.volume > vb.now()
        {
            let (closed, volume) = mesh_check(mesh);
            let tol = vb + 2.0 * MESH_TOLERANCE * i.area;
            check(
                "B23",
                closed && tiers(|| meets(VOLUME, volume, i.volume, tol)),
                format!(
                    "mesh {}, volume {volume:.6} against {:.6} ± {:.2e}",
                    if closed { "closed" } else { "open" },
                    i.volume,
                    tol.now()
                ),
            );
        }
        // B26: the ray's crossings, where the suite's march along it can see every feature.
        if let (Some(Ok(hits)), Some((o, d, far))) = (&ray_hits, ray) {
            let steps = 8192;
            let (want, gap) = oracle::crossings(&union_shape, o, d, far, steps);
            if gap > 4.0 * far / steps as f64 && !THIN.iter().any(|t| c.family.contains(t)) {
                let tol = Bound::linear(10.0, 1e-9 * far);
                let worst = if hits.len() == want.len() {
                    hits.iter()
                        .zip(&want)
                        .map(|(g, w)| (g - w).abs())
                        .fold(0.0, f64::max)
                } else {
                    f64::INFINITY
                };
                check(
                    "B26",
                    tiers(|| within(LENGTH, worst, tol)),
                    format!(
                        "{} crossings against {}, off by up to {worst:.3e}, along {o:?} + t {d:?}",
                        hits.len(),
                        want.len()
                    ),
                );
            }
        }
        // B17: a ∪ b written as STEP and read back is the same valid solid. A union that is not
        // valid itself fails B1; what a reader makes of it is no measure of the round trip.
        if let (Some(u), Some(r)) = (&u, &rt)
            && u.issues.is_empty()
        {
            let (dv, da) = (r.volume - u.volume, r.area - u.area);
            let mut ok = tiers(|| {
                r.issues.is_empty()
                    && within(VOLUME, dv, vb)
                    && within(AREA, da, area_bound_of(u.area, u.volume))
            });
            let mut how = String::new();
            if let (Ok(mu), Ok(mr)) = (&u.mass, &r.mass) {
                let (fits_, moved) = fits(*mr, *mu, fb, sb);
                ok &= fits_;
                how += &format!("; moments {moved}");
            }
            if !r.issues.is_empty() {
                how += &format!("; {}", r.issues.join("; "));
            }
            check("B17", ok, format!("a ∪ b through STEP: {how}"));
        }
        let sent = if a_in_b { &dba } else { &dab };
        if let (Some(d), Some(r)) = (sent, &rt_difference)
            && d.issues.is_empty()
        {
            let (dv, da) = (r.volume - d.volume, r.area - d.area);
            let ok = tiers(|| {
                r.issues.is_empty()
                    && within(VOLUME, dv, vb)
                    && within(AREA, da, area_bound_of(d.area, d.volume))
            });
            check("B17", ok, format!("{through}: {}", r.issues.join("; ")));
        }
        // B13: the distance meets its exact value, is the same both ways, survives a motion, and is
        // zero where the sample found a shared point.
        let db = Bound::linear(10.0, 1e-9 * reach);
        if let (Some(want), Some(d)) = (c.exact.distance, d_ab) {
            check(
                "B13",
                tiers(|| meets(LENGTH, d, want, db)),
                format!("distance {d:.9} against {want:.9}"),
            );
        }
        if let (Some(x), Some(y)) = (d_ab, d_ba) {
            check(
                "B13",
                tiers(|| meets(LENGTH, x, y, db)),
                format!("distance a b {x:.9}, b a {y:.9}"),
            );
        }
        if let (Some(x), Some(y)) = (d_ab, d_moved) {
            check(
                "B13",
                tiers(|| meets(LENGTH, x, y, db)),
                format!("distance {x:.9}, moved {y:.9}"),
            );
        }
        if let (true, Some(d)) = (shared, d_ab) {
            check(
                "B13",
                tiers(|| within(LENGTH, d, db)),
                format!("distance {d:.3e} where the sample found a shared point"),
            );
        }
        // B27: where the case asks, the two's interference as they stand shares the volume and
        // keeps the gap that the intersection and the distance are held to.
        if let Some(m) = &meeting {
            if let Some(want) = c.exact.intersection_volume {
                check(
                    "B27",
                    tiers(|| meets(VOLUME, m.volume, want, vb)),
                    format!("interference volume {:.9} against {want:.9}", m.volume),
                );
            }
            if let Some(want) = c.exact.distance {
                check(
                    "B27",
                    tiers(|| meets(LENGTH, m.gap, want, db)),
                    format!("interference gap {:.9} against {want:.9}", m.gap),
                );
            }
        }
    }
    checks.extend(marked);
    if checks.iter().any(|c| !c.ok) {
        worst = worst.max(Outcome::Fail);
    }
    let checks: Vec<Value> = checks.iter().map(Check::to_json).collect();
    json!({
        "id": c.id, "family": c.family, "outcome": worst.word(),
        "a": c.a.to_json(), "b": c.b.to_json(), "checks": checks, "ops": ops, "interop": interop,
    })
}

/// B9 and B41 at a case's marked points, each against the result of its operation: a point clear
/// of the boundary placed as the exact result holds it, and a point of the boundary on it, or at a
/// tier with the points that far to either side placed as the exact result holds them. A result
/// the kernel does not finish is judged by the case's other checks.
fn marked_checks<K: Kernel>(k: &mut K, c: &Case, a: &K::Solid, b: &K::Solid) -> Vec<Check> {
    let mut checks = Vec::new();
    let mut ops: Vec<(Op, bool)> = Vec::new();
    for m in &c.exact.marked {
        if !ops.contains(&(m.op, m.swap)) {
            ops.push((m.op, m.swap));
        }
    }
    for (op, swap) in ops {
        let name = match (op, swap) {
            (Op::Union, _) => "a ∪ b",
            (Op::Intersection, _) => "a ∩ b",
            (Op::Difference, false) => "a ∖ b",
            (Op::Difference, true) => "b ∖ a",
        };
        let (x, y, ex, ey) = if swap {
            (b, a, &c.b, &c.a)
        } else {
            (a, b, &c.a, &c.b)
        };
        let Ok(s) = attempt(|| k.boolean(op, x, y)) else {
            continue;
        };
        let exact = Shape::bool(op, ex.clone(), ey.clone());
        let holds = |p: Vec3| oracle::contains(&exact, p);
        let marks: Vec<&crate::generate::Marked> = c
            .exact
            .marked
            .iter()
            .filter(|m| m.op == op && m.swap == swap)
            .collect();
        let clear: Vec<Vec3> = marks
            .iter()
            .filter(|m| m.across.is_none())
            .map(|m| m.at)
            .collect();
        if !clear.is_empty() {
            match placed(k, &s, &clear) {
                Some(Ok(got)) => {
                    let wrong: Vec<&Vec3> = clear
                        .iter()
                        .zip(&got)
                        .filter(|(p, g)| holds(**p) != **g)
                        .map(|(p, _)| p)
                        .collect();
                    checks.push(Check::taken(
                        "B9",
                        tally("marked points placed wrongly", wrong.len(), 0),
                        &format!(
                            "{name}: {} of {} marked points placed differently{}",
                            wrong.len(),
                            clear.len(),
                            wrong.first().map_or(String::new(), |p| format!(": {p:?}"))
                        ),
                    ));
                }
                Some(Err(why)) => checks.push(Check::taken("B9", false, &why)),
                None => {}
            }
        }
        let on: Vec<(Vec3, Option<Vec3>)> = marks
            .iter()
            .filter(|m| m.across.is_some())
            .map(|m| (m.at, m.across))
            .collect();
        if on.is_empty() {
            continue;
        }
        let asked: Vec<Vec3> = on.iter().map(|x| x.0).collect();
        match attempt(|| k.classify(&s, &asked)) {
            Ok(sides) if sides.len() == on.len() => {
                match boundary_tiers(k, &s, &on, &sides, holds) {
                    Ok(at) => {
                        let (ok, detail) = boundary_judged(&on, &sides, &at);
                        checks.push(Check::taken("B41", ok, &format!("{name}: {detail}")));
                    }
                    Err(e) => checks.push(Check::taken("B41", false, &unplaced(&e.message()))),
                }
            }
            Ok(sides) => checks.push(Check::taken(
                "B41",
                false,
                &format!("{} answers for {} points", sides.len(), on.len()),
            )),
            Err(e) if e.outcome() == Outcome::Unsupported => {}
            Err(e) => checks.push(Check::taken("B41", false, &unplaced(&e.message()))),
        }
    }
    checks
}

/// Runs `cases` on `threads` threads, in case order.
/// How far a file's measure may be from what its exporter states: exporters round them.
const STATED_REL: f64 = 1e-3;

/// Runs one of NIST's STEP files (Q1, Q2): the kernel must read it and find what it read valid. The
/// volume and area its exporter states are set beside the kernel's own, for the reader, and no check
/// weighs them: they are another program's numbers, not the suite's.
fn run_nist<K: Kernel<Solid: Clone + 'static>>(
    k: &mut K,
    c: &Case,
    f: &crate::generate::NistFile,
) -> Value {
    let header = |outcome: Outcome, ops: Vec<Value>, checks: Vec<Value>| {
        json!({"id": c.id, "family": c.family, "outcome": outcome.word(), "file": f.name,
               "checks": checks, "ops": ops})
    };
    if lacks(k).iter().any(|u| u == "read_step") {
        return header(Outcome::Unsupported, vec![], vec![]);
    }
    let text = match std::fs::read_to_string(&f.path) {
        Ok(t) => t,
        Err(e) => {
            let mut v = header(Outcome::Crash, vec![], vec![]);
            v["error"] = json!(format!("{}: {e}", f.path.display()));
            return v;
        }
    };
    let t = Instant::now();
    let read = attempt(|| {
        let s = k.read_step(&text)?;
        export::keep("read", "main", &s);
        Ok(k.measure(&s))
    });
    let ms = t.elapsed().as_secs_f64() * 1e3;
    let m = match read {
        Ok(m) => m,
        Err(e) => {
            let op = json!({"op": "read_step", "outcome": e.outcome().word(), "ms": ms,
                            "error": e.message()});
            return header(e.outcome(), vec![op], vec![]);
        }
    };
    let near =
        |stated: Option<f64>, got: f64| stated.map(|w| (got - w).abs() <= STATED_REL * w.abs());
    let judged: Vec<bool> = [near(f.stated_volume, m.volume), near(f.stated_area, m.area)]
        .into_iter()
        .flatten()
        .collect();
    let mut op = json!({"op": "read_step", "outcome": "done", "ms": ms, "volume": m.volume,
                        "area": m.area, "stated_volume": f.stated_volume,
                        "stated_area": f.stated_area});
    if !judged.is_empty() {
        op["agrees"] = json!(judged.iter().all(|&a| a));
    }
    let checks = vec![
        record("Q1", true, "read the file"),
        record("Q2", valid(&m.issues), m.issues.join("; ")),
    ];
    let outcome = if valid(&m.issues) {
        Outcome::Pass
    } else {
        Outcome::Fail
    };
    header(outcome, vec![op], checks)
}

/// Runs `cases` on `threads` threads, each thread on a kernel of its own from `make`, reset after
/// each case. `peer`, when given, makes each thread a second kernel, which reads the STEP files the
/// first writes. `limit` is the longest one call of the kernel may take, which the results record.
pub fn run<K: Kernel<Solid: Clone + 'static>>(
    make: impl Fn() -> Result<K, String> + Sync,
    cases: &[Case],
    threads: usize,
    peer: Option<&(dyn Fn() -> Result<Remote, String> + Sync)>,
    exports: &Exports,
    limit: Option<std::time::Duration>,
) -> Result<Value, String> {
    let started = (std::time::SystemTime::now(), Instant::now());
    // The header's kernel first, gone before the threads start theirs, so a run never holds more
    // kernels than threads.
    let (kernel, unsupported, calibration) = {
        let mut k = make()?;
        let kernel = json!({"name": k.name(), "version": k.version(), "tolerance": k.tolerance(),
                            "configuration": k.configuration()});
        let unsupported = lacks(&k);
        (kernel, unsupported, calibrate(&mut k))
    };
    let next = Mutex::new(0usize);
    let out: Mutex<Vec<(usize, Value)>> = Mutex::new(Vec::new());
    let quiet = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| {
                let (mut k, mut p): (Option<K>, Option<Remote>) = (None, None);
                loop {
                    let i = {
                        let mut n = next.lock().unwrap();
                        *n += 1;
                        *n - 1
                    };
                    let Some(c) = cases.get(i) else { break };
                    WORST.with(|w| w.set(0.0));
                    PLACES.with(|p| p.take());
                    if exports.any() {
                        export::begin();
                    }
                    // A kernel that cannot start refuses the case it was to run, and the next case
                    // starts another. A peer that cannot start leaves the case without interop.
                    let fresh = k.is_none();
                    let mut made = match k.take() {
                        Some(k) => Ok(k),
                        None => make(),
                    };
                    if p.is_none() {
                        p = peer.and_then(|make| {
                            make()
                                .map_err(|e| eprintln!("the peer did not start: {e}"))
                                .ok()
                        });
                    }
                    let mut v = match &mut made {
                        Ok(k) => run_case(k, c, p.as_mut()),
                        Err(e) => {
                            let mut v = finish(c, Outcome::Refused, vec![], vec![]);
                            v["error"] = json!(format!("starting the kernel: {e}"));
                            v
                        }
                    };
                    v["test"] = json!(c.test);
                    // The first case on a kernel the runner started for it pays that kernel's first
                    // calls, which a reader may leave out of a time. A kernel that did not start ran
                    // nothing. A worker the client replaces inside a kernel is not seen here.
                    if made.is_ok() {
                        v["cold"] = json!(fresh);
                    }
                    judge(&mut v, c);
                    v["asset_step"] = json!(!crate::assets::of_case(c).step.is_empty());
                    if exports.any()
                        && let Ok(k) = &mut made
                    {
                        export::export_case(k, c, exports, &mut v);
                    }
                    // How far over the suite's tolerance its worst measure went, for a case that failed.
                    let worst = WORST.with(|w| w.get());
                    if v["outcome"] == "fail" && worst > 1.0 {
                        v["over"] = json!(if worst.is_finite() { worst } else { f64::MAX });
                    }
                    // A run keeps no solid past its case.
                    let _ = catch_unwind(AssertUnwindSafe(|| {
                        if let Ok(k) = &mut made {
                            k.reset();
                        }
                        if let Some(p) = &mut p {
                            p.reset();
                        }
                    }));
                    k = made.ok();
                    out.lock().unwrap().push((i, v));
                }
            });
        }
    });
    std::panic::set_hook(quiet);
    let mut out = out.into_inner().unwrap();
    out.sort_by_key(|x| x.0);
    Ok(json!({
        "format": RESULTS_FORMAT,
        "suite": SUITE_VERSION,
        "contract": CONTRACT_VERSION,
        "tolerance": TOLERANCE,
        "kernel": kernel,
        "stand_ins": stand_ins(&unsupported),
        "unsupported": unsupported,
        "environment": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "cores": std::thread::available_parallelism().map_or(0, |n| n.get()),
            "threads": threads.max(1),
        },
        "started_unix": started
            .0
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        "unix": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        "wall_ms": started.1.elapsed().as_secs_f64() * 1e3,
        "time_limit_ms": limit.map(|l| l.as_secs_f64() * 1e3),
        "calibration_ms": calibration,
        "cases": out.into_iter().map(|x| x.1).collect::<Vec<_>>(),
    }))
}

/// The words a check's or a case's tier takes, tightest first.
pub const TIER_WORDS: [&str; 5] = ["1e-7", "1e-6", "1e-5", "1e-3", "fail"];

/// The results of a case passed by a refusal, which measured nothing and so has no tier: of an
/// input that must be refused, and of one where a refusal is allowed, as at a limit.
pub const REFUSED_PASSES: [&str; 2] = ["refused-as-required", "refused-as-allowed"];

/// Whether a case's result counts as passed: at the suite's tolerance, or by a due refusal.
pub fn passed(result: &Value) -> bool {
    *result == TIER_WORDS[0] || REFUSED_PASSES.iter().any(|r| result == r)
}

/// The version of what draws a test's shape files: part of each file's name, so a change here
/// names new files. springrep-adapter's tests fail when springrep's `display` changes until it does.
pub const ASSET_GENERATOR: &str = "11";

/// Adds a case's verdict to its result: its `kind`; its `result`, the loosest tier among its
/// checks or how it ended without an answer; for one that is not a pass at the suite's tolerance,
/// `why` and whether the `failure` is of geometry or of measurement; its time; and the name of its
/// shape files.
/// The families whose operands touch without sharing volume, where B17 sends a ∖ b through STEP
/// as well as a ∪ b.
const TOUCHING: [&str; 7] = [
    "boxes-touching",
    "spheres-touching",
    "cones-touching",
    "line-contact",
    "flush-bores",
    "flush-pockets",
    "circle-contact",
];

/// Whether a step is the B17 round trip: the case's operation again, written as STEP and read back.
fn is_round_trip(op: &str) -> bool {
    op.ends_with("through STEP")
}

fn judge(v: &mut Value, c: &Case) {
    let kind = if c.refuse {
        "rejection"
    } else if c.exact.sound.is_some() || c.nist.is_some() {
        "sound"
    } else {
        "exact"
    };
    let outcome = v["outcome"].as_str().unwrap_or("crash").to_string();
    let checks = v["checks"].as_array().cloned().unwrap_or_default();
    let rank = |ch: &Value| {
        TIER_WORDS
            .iter()
            .position(|t| ch["tier"] == *t)
            .unwrap_or(4)
    };
    // A check the kernel could not be asked has no tier, and does not loosen the case's.
    let loosest = checks
        .iter()
        .filter(|ch| ch["ran"] != false)
        .map(rank)
        .max();
    // A refusal that passes measured nothing, so it has a result of its own and no tier.
    let by_refusal = !checks.is_empty()
        && checks.iter().all(|ch| {
            ch["clause"] == "B18"
                && ch["ok"] == true
                && ch["detail"]
                    .as_str()
                    .is_some_and(|d| d.starts_with("refused"))
        });
    let result = match (outcome.as_str(), loosest) {
        ("pass", _) if by_refusal && c.refuse => REFUSED_PASSES[0],
        ("pass", _) if by_refusal => REFUSED_PASSES[1],
        ("pass", _) => TIER_WORDS[0],
        ("fail", Some(r)) if r > 0 => TIER_WORDS[r],
        ("fail", _) => "fail",
        (other, _) => other,
    };
    if result != TIER_WORDS[0] && !REFUSED_PASSES.contains(&result) {
        let failed: Vec<&Value> = checks.iter().filter(|ch| ch["ok"] == false).collect();
        // Every other check of an invalid solid follows from its invalidity, so B1 is named
        // first; then the first failed check of the worst tier.
        let worst = failed.iter().map(|ch| rank(ch)).max();
        let first = failed
            .iter()
            .find(|ch| ch["clause"] == "B1")
            .or_else(|| failed.iter().find(|ch| Some(rank(ch)) == worst));
        let why = match first {
            Some(ch) if matches!(outcome.as_str(), "pass" | "fail") => format!(
                "{}: {}",
                ch["clause"].as_str().unwrap_or("?"),
                ch["detail"].as_str().unwrap_or("")
            ),
            _ => v["error"].as_str().map(String::from).unwrap_or_else(|| {
                v["ops"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find_map(|o| {
                        let e = o["error"].as_str()?;
                        Some(format!("{}: {e}", o["op"].as_str().unwrap_or("?")))
                    })
                    .unwrap_or_default()
            }),
        };
        v["why"] = json!(why);
        // A check that weighed no measure judged the shape itself: points, validity, topology.
        if !failed.is_empty() {
            let shape = failed
                .iter()
                .any(|ch| ch["measures"].as_array().is_none_or(|m| m.is_empty()));
            v["failure"] = json!(if shape { "geometry" } else { "measurement" });
        }
    }
    // The B17 round trip checks interchange, not modelling, and only kernels that read and write
    // STEP run it, so its time is kept apart from the case's.
    let (mut ms, mut step_ms, mut round_trip) = (0.0, 0.0, false);
    for o in v["ops"].as_array().into_iter().flatten() {
        let Some(t) = o["ms"].as_f64() else { continue };
        if is_round_trip(o["op"].as_str().unwrap_or("")) {
            step_ms += t;
            round_trip = true;
        } else {
            ms += t;
        }
    }
    v["kind"] = json!(kind);
    // A case at a limit may be built or refused; how a build there is judged.
    if let Some(at) = c.exact.at_limit {
        v["at_limit"] = json!(match at {
            crate::generate::AtLimit::Formed => "formed",
        });
    }
    if let Some((origin, normal)) = crate::views::section(c) {
        v["section"] = json!({"origin": origin, "normal": normal});
    }
    v["result"] = json!(result);
    v["time_ms"] = json!(ms);
    v["step_ms"] = if round_trip {
        json!(step_ms)
    } else {
        Value::Null
    };
    v["asset"] = json!(crate::assets::hash(c));
}

/// The time of a reference workload on this kernel and machine, ms: the median of 15 rounds of
/// two crossing cylinders, their intersection and its volume. Reports divide times by it, so they
/// compare across machines as multiples of one kernel doing one simple thing.
pub fn calibrate<K: Kernel>(k: &mut K) -> f64 {
    let mut round = || {
        let t = Instant::now();
        let a = construct(
            k,
            &Primitive::Cylinder {
                frame: crate::model::Frame::at([0.0, 0.0, -5.0]),
                radius: 2.0,
                height: 10.0,
            },
        )?;
        let b = construct(
            k,
            &Primitive::Cylinder {
                frame: crate::model::Frame::along([-5.0, 0.5, 0.0], [1.0, 0.0, 0.0]),
                radius: 1.5,
                height: 10.0,
            },
        )?;
        let i = k.intersection(&a, &b)?;
        k.volume(&i)?;
        Ok::<f64, Refusal>(t.elapsed().as_secs_f64() * 1e3)
    };
    let mut times: Vec<f64> = (0..15).filter_map(|_| round().ok()).collect();
    times.sort_by(f64::total_cmp);
    times.get(times.len() / 2).copied().unwrap_or(f64::NAN)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::{AtLimit, cases};
    use crate::profile::Seg;

    /// A point on a whole circle just short of its seam (t in (127.5/128, 1)) lies on the piece. Its
    /// nearest samples are 0 and 128, the same point to the last bit or so; when rounding keeps
    /// sample 0, the search must still look on the side of the seam the point is on. Circles in many
    /// frames, so the rounding falls both ways.
    #[test]
    fn a_point_just_short_of_a_whole_circle_s_seam_lies_on_it() {
        use crate::generate::{Curve3, Piece};
        let flat = |p: Vec3| [p[0], p[1]];
        let mut worst = (0.0_f64, 0usize, 0.0_f64);
        for k in 0..64 {
            let (a, b) = (0.37 + 0.731 * k as f64, 0.11 + 0.293 * k as f64);
            let (sa, ca) = a.sin_cos();
            let (sb, cb) = b.sin_cos();
            // an orthonormal frame turned about z by a and tilted about x by b
            let x = [ca, sa * cb, sa * sb];
            let y = [-sa, ca * cb, ca * sb];
            let curve = Curve3::Circle {
                c: [0.3 * k as f64, -1.7, 2.0],
                x,
                y,
                r: 1.547,
            };
            let piece = Piece {
                curve,
                t0: 0.0,
                t1: 1.0,
                visible: true,
            };
            for t in [0.99630, 0.9975, 0.999, 0.9999] {
                let d = to_piece(flat(curve.at(t)), &piece, &flat);
                if d > worst.0 {
                    worst = (d, k, t);
                }
            }
        }
        assert!(
            worst.0 < 1e-9,
            "frame {} at t = {}: a point on the circle reads {:e} from it",
            worst.1,
            worst.2,
            worst.0
        );
    }

    #[test]
    fn a_mirrored_primitive_holds_the_mirror_image_of_every_point() {
        // The mirror in the plane x + y = 3, and each kind on a tilted frame: a point is in the
        // primitive exactly when its image is in the mirrored one.
        let s = 0.5f64.sqrt();
        let n = [s, s, 0.0];
        let d = 3.0 * s;
        let m: [[f64; 4]; 3] = std::array::from_fn(|i| {
            std::array::from_fn(|j| match j {
                3 => 2.0 * d * n[i],
                _ => f64::from(u8::from(i == j)) - 2.0 * n[i] * n[j],
            })
        });
        let frame = crate::model::Frame::along([1.0, -2.0, 0.5], [0.6, 0.0, 0.8]);
        let ell = [
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 1.0],
            [1.0, 1.0],
            [1.0, 3.0],
            [0.0, 3.0],
        ];
        let lines = (0..6).map(|i| Seg::Line {
            a: ell[i],
            b: ell[(i + 1) % 6],
        });
        let kinds = [
            Primitive::Box {
                frame,
                size: [4.0, 3.0, 2.0],
            },
            Primitive::Cone {
                frame,
                bottom: 2.0,
                top: 1.0,
                height: 3.0,
            },
            Primitive::Extrude {
                frame,
                profile: crate::profile::Profile {
                    loops: vec![lines.collect()],
                },
                height: 2.0,
            },
        ];
        for p in kinds {
            let q = p.mirrored(&m).expect("the kind has a mirror image");
            let (lo, hi) = oracle::bounds(&Shape::Prim(p.clone())).expect("a box");
            let pts = oracle::samples((lo, hi), 2000);
            let inside = pts
                .iter()
                .filter(|&&x| oracle::contains(&Shape::Prim(p.clone()), x));
            assert!(inside.count() > 200, "too few points inside {p:?}");
            for x in pts {
                let was = oracle::contains(&Shape::Prim(p.clone()), x);
                let is = oracle::contains(&Shape::Prim(q.clone()), apply(&m, x));
                assert_eq!(was, is, "{x:?} of {p:?}");
            }
        }
    }

    fn five_primitives() -> Vec<Primitive> {
        let f = crate::model::Frame::along([1.0, -2.0, 0.5], [0.3, -0.5, 0.8]);
        vec![
            Primitive::Box {
                frame: f,
                size: [3.0, 2.0, 4.0],
            },
            Primitive::Cylinder {
                frame: f,
                radius: 1.5,
                height: 4.0,
            },
            Primitive::Sphere {
                frame: f,
                radius: 2.0,
            },
            Primitive::Torus {
                frame: f,
                major: 3.0,
                minor: 0.75,
            },
            Primitive::Cone {
                frame: f,
                bottom: 2.0,
                top: 0.5,
                height: 3.0,
            },
            Primitive::Cone {
                frame: f,
                bottom: 2.0,
                top: 0.0,
                height: 3.0,
            },
            Primitive::Cone {
                frame: f,
                bottom: 0.0,
                top: 1.5,
                height: 3.0,
            },
        ]
    }

    #[test]
    fn a_stand_in_is_the_same_solid_as_its_primitive() {
        for p in five_primitives() {
            let q = p.stand_in().expect("each of the five has one");
            let (m, n) = (mass::of(&p), mass::of(&q));
            let (dv, df) = m.gap(&n);
            assert!(dv < 1e-9 && df < 1e-9, "{}: {dv} {df}", p.kind());
            let (sp, sq): (Shape, Shape) = (p.clone().into(), q.into());
            let pts = oracle::samples(oracle::bounds(&sp).unwrap(), 4000);
            let differ = pts
                .iter()
                .filter(|&&x| oracle::contains(&sp, x) != oracle::contains(&sq, x))
                .count();
            assert_eq!(differ, 0, "{}", p.kind());
        }
    }

    #[test]
    fn a_stand_in_is_sent_only_for_a_constructor_the_kernel_lacks() {
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let sphere = &five_primitives()[2];
        assert!(stand_in(&words(&[]), sphere).is_none());
        assert!(makes(&words(&[]), sphere));
        let sent = stand_in(&words(&["sphere"]), sphere).unwrap();
        assert_eq!(sent.kind(), "revolve");
        assert!(makes(&words(&["sphere"]), sphere));
        // With no revolution either, there is nothing to send.
        assert!(stand_in(&words(&["sphere", "revolve"]), sphere).is_none());
        assert!(!makes(&words(&["sphere", "revolve"]), sphere));
        assert_eq!(
            stand_ins(&words(&["sphere", "box"])),
            json!({"box": "extrude", "sphere": "revolve"})
        );
    }

    #[test]
    fn a_check_takes_the_tightest_tier_its_bound_holds_at() {
        // A volume off by 3e-5 against a bound of 10·ε·1 passes from ε = 1e-5 on.
        let bound = volume_bound(1.0, 0.0);
        assert!(!tiers(|| within(LENGTH, 3e-5, bound)));
        assert_eq!(tier_of(false), "1e-5");
        assert!(tiers(|| within(LENGTH, 3e-7, bound)));
        assert_eq!(tier_of(true), "1e-7");
        assert!(!tiers(|| within(LENGTH, 1.0, bound)));
        assert_eq!(tier_of(false), "fail");
        // A verdict no tolerance decides holds at every tier or at none.
        assert_eq!(tier_of(true), "1e-7");
        assert_eq!(tier_of(false), "fail");
        assert!(tiers(|| within(LENGTH, 3e-7, bound)));
        assert_eq!(tier_of(false), "fail");
        MEASURES.with(|m| m.borrow_mut().clear());
    }

    #[test]
    fn a_case_is_judged_by_its_loosest_check_or_by_how_it_ended() {
        let c = cases(1)
            .into_iter()
            .find(|c| !c.refuse && c.exact.sound.is_none())
            .unwrap();
        let check = |tier: &str, measured: bool| {
            json!({"clause": "B2", "ok": tier == "1e-7", "tier": tier, "detail": "off",
                   "measures": if measured { json!([{"error": 1.0, "bound": 0.5}]) } else { json!([]) }})
        };
        let mut loose = json!({"outcome": "fail", "ops": [{"ms": 2.0}, {"ms": 3.0}],
                               "checks": [check("1e-7", true), check("1e-5", true)]});
        judge(&mut loose, &c);
        assert_eq!(loose["result"], "1e-5");
        assert_eq!(loose["failure"], "measurement");
        assert_eq!(loose["why"], "B2: off");
        assert_eq!(loose["time_ms"], 5.0);
        assert_eq!(loose["kind"], "exact");

        let mut wrong = json!({"outcome": "fail", "ops": [],
                               "checks": [check("fail", false), check("1e-5", true)]});
        judge(&mut wrong, &c);
        assert_eq!(wrong["result"], "fail");
        assert_eq!(wrong["failure"], "geometry");

        let mut refused = json!({"outcome": "refused", "checks": [],
                                 "ops": [{"op": "a ∪ b", "error": "no"}]});
        judge(&mut refused, &c);
        assert_eq!(refused["result"], "refused");
        assert_eq!(refused["why"], "a ∪ b: no");

        let mut pass = json!({"outcome": "pass", "ops": [], "checks": [check("1e-7", true)]});
        judge(&mut pass, &c);
        assert_eq!(pass["result"], "1e-7");
        assert!(pass["why"].is_null());

        // A check that could not run neither passes nor loosens the case.
        let unasked = json!({"clause": "Q11", "ok": null, "ran": false, "detail": "not run"});
        let mut loose = json!({"outcome": "fail", "ops": [],
                               "checks": [check("1e-5", true), unasked]});
        judge(&mut loose, &c);
        assert_eq!(loose["result"], "1e-5");
    }

    #[test]
    fn a_cases_reason_names_validity_first_then_its_first_worst_check() {
        let c = cases(1)
            .into_iter()
            .find(|c| !c.refuse && c.exact.sound.is_none())
            .unwrap();
        let check = |clause: &str, tier: &str| json!({"clause": clause, "ok": false, "tier": tier, "detail": "off", "measures": []});
        let mut v = json!({"outcome": "fail", "ops": [], "checks": [
            check("B2", "1e-5"), check("B9", "fail"), check("B23", "fail")]});
        judge(&mut v, &c);
        assert_eq!(v["why"], "B9: off");
        let mut v = json!({"outcome": "fail", "ops": [], "checks": [
            check("B2", "fail"), check("B1", "fail"), check("B23", "fail")]});
        judge(&mut v, &c);
        assert_eq!(v["why"], "B1: off");
    }

    #[test]
    fn a_pass_by_refusal_has_a_result_of_its_own_and_no_tier() {
        let all = cases(1);
        let refused = |detail: &str| {
            json!({"outcome": "pass", "ops": [], "checks": [
                {"clause": "B18", "ok": true, "tier": "1e-7", "detail": detail}]})
        };
        let rejection = all.iter().find(|c| c.refuse).unwrap();
        let mut v = refused("refused, invalid: crosses itself");
        judge(&mut v, rejection);
        assert_eq!(v["result"], "refused-as-required");
        assert!(v["why"].is_null());
        let limit = all.iter().find(|c| c.exact.at_limit.is_some()).unwrap();
        let mut v = refused("refused at a limit, where either answer passes: failed: no");
        judge(&mut v, limit);
        assert_eq!(v["result"], "refused-as-allowed");
        assert!(passed(&v["result"]));
        // A rejection the kernel read and flagged invalid measured what it read.
        let mut v = refused("read and found invalid: open shell");
        judge(&mut v, rejection);
        assert_eq!(v["result"], "1e-7");
    }

    #[test]
    fn a_cases_time_leaves_out_its_round_trip_through_step_which_is_kept_apart() {
        let c = cases(1)
            .into_iter()
            .find(|c| !c.refuse && c.exact.sound.is_none())
            .unwrap();
        let pass = json!([{"clause": "B1", "ok": true, "tier": "1e-7", "detail": "",
                           "measures": [], "counts": []}]);
        let mut boolean = json!({"outcome": "pass", "checks": pass.clone(), "ops": [
            {"op": "a", "ms": 1.0}, {"op": "a ∪ b", "ms": 2.0},
            {"op": "a ∪ b through STEP", "ms": 40.0}, {"op": "classify a ∩ b", "ms": 4.0}]});
        judge(&mut boolean, &c);
        assert_eq!(boolean["time_ms"], 7.0);
        assert_eq!(boolean["step_ms"], 40.0);

        let mut blend = json!({"outcome": "pass", "checks": pass.clone(), "ops": [
            {"op": "fillet", "ms": 3.0}, {"op": "moved", "ms": 5.0},
            {"op": "through STEP", "ms": 20.0}]});
        judge(&mut blend, &c);
        assert_eq!(blend["time_ms"], 8.0);
        assert_eq!(blend["step_ms"], 20.0);

        // A kernel that does not read or write STEP runs no round trip: there is no STEP time.
        let mut none = json!({"outcome": "pass", "checks": pass.clone(), "ops": [
            {"op": "fillet", "ms": 3.0}, {"op": "moved", "ms": 5.0}]});
        judge(&mut none, &c);
        assert_eq!(none["time_ms"], 8.0);
        assert!(none["step_ms"].is_null());

        // A test of reading and writing STEP is timed in full: its STEP step is the operation.
        let mut step = json!({"outcome": "pass", "checks": pass, "ops": [
            {"op": "base", "ms": 1.0}, {"op": "2 write_step+read_step", "ms": 9.0}]});
        judge(&mut step, &c);
        assert_eq!(step["time_ms"], 10.0);
        assert!(step["step_ms"].is_null());
    }

    /// A kernel whose STEP reader runs past the time limit on a file named slow, and which, as a
    /// lost worker does, ends every later call the same way until it is reset.
    struct Sticky(std::cell::Cell<bool>);

    impl Kernel for Sticky {
        type Solid = ();
        fn supports(&self) -> Vec<String> {
            brep_protocol::FUNCTIONS
                .iter()
                .map(|&f| f.to_string())
                .collect()
        }
        fn name(&self) -> String {
            "sticky".into()
        }
        fn version(&self) -> String {
            "0".into()
        }
        fn tolerance(&self) -> f64 {
            TOLERANCE
        }
        fn make(&mut self, _p: &Primitive) -> Result<(), Refusal> {
            Ok(())
        }
        fn union(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn intersection(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn difference(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn volume(&mut self, _s: &()) -> Result<f64, Refusal> {
            Ok(1.0)
        }
        fn area(&mut self, _s: &()) -> Result<f64, Refusal> {
            Ok(6.0)
        }
        fn check(&mut self, _s: &()) -> Result<Vec<String>, Refusal> {
            Ok(Vec::new())
        }
        fn transform(&mut self, _s: &(), _m: [[f64; 4]; 3]) -> Result<(), Refusal> {
            Ok(())
        }
        fn read_step(&mut self, text: &str) -> Result<(), Refusal> {
            if text.contains("slow") || self.0.get() {
                self.0.set(true);
                std::panic::panic_any(brep_protocol::TimedOut("read_step".into()));
            }
            Ok(())
        }
        fn reset(&mut self) {
            self.0.set(false);
        }
        fn display(&mut self, _s: &(), _tolerance: f64) -> Result<brep_protocol::Display, Refusal> {
            Ok(brep_protocol::Display::new(
                vec![brep_protocol::DisplayFace::new(
                    vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                    vec![[0.0, 0.0, 1.0]; 3],
                    vec![[0, 1, 2]],
                )],
                Vec::new(),
                Vec::new(),
            ))
        }
    }

    #[test]
    fn a_kernel_that_cannot_start_refuses_its_case_and_the_next_case_starts_another() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let starts = AtomicUsize::new(0);
        // The header's kernel starts, the first case's does not, and the second case's does.
        let make = || match starts.fetch_add(1, Ordering::SeqCst) {
            1 => Err("no free core".to_string()),
            _ => Ok(Sticky(Default::default())),
        };
        let cases: Vec<Case> = crate::generate::cases(1)
            .into_iter()
            .filter(|c| c.test.starts_with("booleans/overlap/boxes"))
            .take(2)
            .collect();
        let r = run(make, &cases, 1, None, &Exports::default(), None).unwrap();
        assert_eq!(r["cases"][0]["outcome"], "refused");
        assert_eq!(r["cases"][0]["error"], "starting the kernel: no free core");
        // A kernel that did not start ran nothing, so the case says nothing of a start.
        assert!(r["cases"][0].get("cold").is_none());
        assert_eq!(r["cases"][1]["cold"], true);
        assert_ne!(r["cases"][1]["outcome"], "refused", "{}", r["cases"][1]);
        assert_eq!(starts.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn a_case_is_cold_on_a_kernel_started_for_it_and_records_the_time_limit() {
        let cases: Vec<Case> = crate::generate::cases(1)
            .into_iter()
            .filter(|c| c.test.starts_with("booleans/overlap/boxes"))
            .take(4)
            .collect();
        let cold = |r: &Value| -> Vec<Value> {
            r["cases"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["cold"].clone())
                .collect()
        };
        let r = run(
            || Ok::<_, String>(Sticky(Default::default())),
            &cases,
            1,
            None,
            &Exports::default(),
            Some(std::time::Duration::from_secs(9)),
        )
        .unwrap();
        assert_eq!(
            cold(&r),
            [json!(true), json!(false), json!(false), json!(false)]
        );
        assert_eq!(r["time_limit_ms"], 9000.0);
        assert!(r["wall_ms"].as_f64().unwrap() >= 0.0);
        let r = run(
            || Ok::<_, String>(Sticky(Default::default())),
            &cases,
            1,
            None,
            &Exports::default(),
            None,
        )
        .unwrap();
        assert_eq!(r["time_limit_ms"], Value::Null);
    }

    /// Two NIST files in a folder of their own, the first one the test kernel hangs on.
    fn nist_folder(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("nist-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("ap203")).unwrap();
        std::fs::write(
            dir.join("validation.json"),
            r#"{"ap203/a.stp": {}, "ap203/b.stp": {"volume": 1.0, "area": 7.0}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("ap203/a.stp"), "slow").unwrap();
        std::fs::write(dir.join("ap203/b.stp"), "quick").unwrap();
        dir
    }

    #[test]
    fn a_nist_case_is_sound_and_passes_when_the_kernel_reads_a_valid_solid() {
        let dir = nist_folder("read");
        let cases = crate::generate::nist_cases(&dir).unwrap();
        let r = run(
            || Ok::<_, String>(Sticky(Default::default())),
            &cases,
            1,
            None,
            &Exports::default(),
            None,
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let read = &r["cases"][1];
        assert_eq!(read["test"], "step/read-nist");
        assert_eq!(read["kind"], "sound");
        assert_eq!(read["result"], "1e-7", "{read}");
        let clauses: Vec<&str> = read["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["clause"].as_str().unwrap())
            .collect();
        assert_eq!(clauses, ["Q1", "Q2"]);
        // What the file states is shown beside what the kernel measured, and judged by no check.
        let op = &read["ops"][0];
        assert_eq!(op["op"], "read_step");
        assert_eq!(
            (op["volume"].as_f64(), op["stated_volume"].as_f64()),
            (Some(1.0), Some(1.0))
        );
        assert_eq!(op["agrees"], false);
        assert_eq!(read["file"], "ap203/b.stp");
    }

    #[test]
    fn a_nist_case_draws_the_solid_the_kernel_read_and_nothing_when_it_read_none() {
        let dir = nist_folder("drawn");
        let out = dir.join("files");
        let cases = crate::generate::nist_cases(&dir).unwrap();
        let ex = Exports {
            glb: Some(out.clone()),
            step: None,
        };
        let r = run(
            || Ok::<_, String>(Sticky(Default::default())),
            &cases,
            1,
            None,
            &ex,
            None,
        )
        .unwrap();
        let read = &r["cases"][1]["exports"];
        let key = read["glb"].as_str().unwrap_or_default().to_string();
        let bytes = std::fs::read(out.join(&key)).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(key.starts_with("step/read-nist/"), "{read}");
        let n = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let gltf: Value = serde_json::from_slice(&bytes[20..20 + n]).unwrap();
        let scenes: Vec<&str> = gltf["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["name"].as_str().unwrap())
            .collect();
        assert_eq!(scenes, ["read"]);
        let roles: Vec<&Value> = gltf["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|n| n["extras"].get("role"))
            .collect();
        assert_eq!(roles, [&json!("main")]);
        // The file the kernel hung on has nothing of the kernel's to draw.
        assert!(
            r["cases"][0]["exports"]["glb"].is_null(),
            "{}",
            r["cases"][0]["exports"]
        );
    }

    #[test]
    fn a_nist_file_that_times_out_is_not_charged_to_the_files_after_it() {
        let dir = nist_folder("slow");
        let cases = crate::generate::nist_cases(&dir).unwrap();
        let r = run(
            || Ok::<_, String>(Sticky(Default::default())),
            &cases,
            1,
            None,
            &Exports::default(),
            None,
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(r["cases"][0]["result"], "timeout");
        assert_eq!(r["cases"][1]["result"], "1e-7", "{}", r["cases"][1]);
    }

    /// A kernel that makes and moves anything, and declines to place points in the way given.
    struct Declines(Kind);

    impl Kernel for Declines {
        type Solid = ();
        fn supports(&self) -> Vec<String> {
            brep_protocol::FUNCTIONS
                .iter()
                .map(|&f| f.to_string())
                .collect()
        }
        fn name(&self) -> String {
            "declines".into()
        }
        fn version(&self) -> String {
            "0".into()
        }
        fn tolerance(&self) -> f64 {
            TOLERANCE
        }
        fn make(&mut self, _p: &Primitive) -> Result<(), Refusal> {
            Ok(())
        }
        fn union(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn intersection(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn difference(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn volume(&mut self, _s: &()) -> Result<f64, Refusal> {
            Ok(0.0)
        }
        fn area(&mut self, _s: &()) -> Result<f64, Refusal> {
            Ok(0.0)
        }
        fn check(&mut self, _s: &()) -> Result<Vec<String>, Refusal> {
            Ok(Vec::new())
        }
        fn transform(&mut self, _s: &(), _m: [[f64; 4]; 3]) -> Result<(), Refusal> {
            Ok(())
        }
        fn fillet(&mut self, _s: &(), _edges: &[Vec3], _radius: f64) -> Result<(), Refusal> {
            Ok(())
        }
        fn chamfer(&mut self, _s: &(), _edges: &[Vec3], _distance: f64) -> Result<(), Refusal> {
            Ok(())
        }
        fn classify(
            &mut self,
            _s: &(),
            _points: &[Vec3],
        ) -> Result<Vec<crate::model::Side>, Refusal> {
            Err(Refusal::new(self.0, "could not place the points"))
        }
        fn loft_through(
            &mut self,
            _frame: &crate::model::Frame,
            _profiles: &[crate::profile::Profile],
            _heights: &[f64],
        ) -> Result<(), Refusal> {
            Err(Refusal::new(self.0, "could not loft"))
        }
    }

    /// A kernel that offers every function but casting a ray.
    struct NoRays(Declines);

    impl Kernel for NoRays {
        type Solid = ();
        fn supports(&self) -> Vec<String> {
            let mut all = self.0.supports();
            all.retain(|f| f != "raycast");
            all
        }
        fn name(&self) -> String {
            "no-rays".into()
        }
        fn version(&self) -> String {
            "0".into()
        }
        fn tolerance(&self) -> f64 {
            TOLERANCE
        }
        fn make(&mut self, p: &Primitive) -> Result<(), Refusal> {
            self.0.make(p)
        }
        fn union(&mut self, a: &(), b: &()) -> Result<(), Refusal> {
            self.0.union(a, b)
        }
        fn intersection(&mut self, a: &(), b: &()) -> Result<(), Refusal> {
            self.0.intersection(a, b)
        }
        fn difference(&mut self, a: &(), b: &()) -> Result<(), Refusal> {
            self.0.difference(a, b)
        }
        fn volume(&mut self, s: &()) -> Result<f64, Refusal> {
            self.0.volume(s)
        }
        fn area(&mut self, s: &()) -> Result<f64, Refusal> {
            self.0.area(s)
        }
        fn check(&mut self, s: &()) -> Result<Vec<String>, Refusal> {
            self.0.check(s)
        }
        fn transform(&mut self, s: &(), m: [[f64; 4]; 3]) -> Result<(), Refusal> {
            self.0.transform(s, m)
        }
        fn fillet(&mut self, s: &(), edges: &[Vec3], radius: f64) -> Result<(), Refusal> {
            self.0.fillet(s, edges, radius)
        }
        fn chamfer(&mut self, s: &(), edges: &[Vec3], distance: f64) -> Result<(), Refusal> {
            self.0.chamfer(s, edges, distance)
        }
    }

    #[test]
    fn a_scan_the_kernel_cannot_be_asked_is_recorded_as_not_run() {
        let scans = cases(1)
            .into_iter()
            .filter_map(|c| c.exact.sound)
            .find(|s| s.scans.iter().any(|sc| sc.curvature))
            .unwrap()
            .scans;
        let mut k = NoRays(Declines(Kind::Failed));
        let Err(not_run) = scans_run(&mut k, &(), &scans) else {
            panic!("a kernel with no raycast was scanned");
        };
        let clauses: Vec<&Value> = not_run.iter().map(|v| &v["clause"]).collect();
        assert_eq!(clauses[..2], [&json!("Q11"), &json!("Q12")]);
        for v in &not_run {
            assert_eq!(v["ran"], false);
            assert!(v["ok"].is_null());
            assert_eq!(v["detail"], "not run: the kernel has no raycast");
        }
        assert_eq!(scans_run(&mut k, &(), &[]).ok(), Some(Vec::new()));
    }

    #[test]
    fn every_marked_point_lies_where_its_case_says() {
        let mut seen = [0; 2];
        for c in cases(1) {
            for m in &c.exact.marked {
                let exact = if m.swap {
                    Shape::bool(m.op, c.b.clone(), c.a.clone())
                } else {
                    Shape::bool(m.op, c.a.clone(), c.b.clone())
                };
                let holds = |p: Vec3| oracle::contains(&exact, p);
                match m.across {
                    None => {
                        assert!(!oracle::near_boundary(holds, m.at, EXCUSED), "{}", c.id);
                        seen[0] += 1;
                    }
                    Some(u) => {
                        let off = |t: f64| [0, 1, 2].map(|k| m.at[k] + t * u[k]);
                        assert!(holds(off(-TOLERANCE)) && !holds(off(TOLERANCE)), "{}", c.id);
                        seen[1] += 1;
                    }
                }
            }
        }
        assert!(seen[0] > 0 && seen[1] > 0, "{seen:?}");
    }

    #[test]
    fn a_small_intersection_is_held_to_a_bound_that_tells_it_from_nothing() {
        let mut seen = 0;
        for c in cases(1).into_iter().filter(|c| c.exact.small_intersection) {
            let (v, a) = (
                c.exact.intersection_volume.unwrap(),
                c.exact.intersection_area.unwrap(),
            );
            assert!(
                v > 10.0 * volume_bound(a, v).now(),
                "{}: {v} against {a}",
                c.id
            );
            assert_eq!(c.exact.betti_intersection, Some([1, 0, 0]), "{}", c.id);
            seen += 1;
        }
        assert!(seen > 0);
    }

    #[test]
    fn a_loft_through_holed_sections_has_a_tunnel_through_each_hole() {
        let mut seen = Vec::new();
        for c in cases(1) {
            if c.family != "lofts-equal-holed-sections" {
                continue;
            }
            let l = c.exact.loft.as_ref().unwrap();
            let holes = l.profiles[0].loops.len() as u64 - 1;
            assert!(holes > 0, "{}", c.id);
            assert_eq!(loft_betti(l), [1, holes, 0], "{}", c.id);
            seen.push(holes);
        }
        assert!(!seen.is_empty());
        let smooth = cases(1)
            .into_iter()
            .find(|c| c.family == "lofts-smooth")
            .unwrap();
        assert_eq!(loft_betti(smooth.exact.loft.as_ref().unwrap()), [1, 0, 0]);
    }

    #[test]
    fn every_stated_intersection_volume_lies_within_b8s_allowance_of_the_sample() {
        // A small cap the even sample misses altogether was a false alarm under the sample's own
        // allowance, which for no point in is two points' share.
        for c in cases(1) {
            let Some(v) = c.exact.intersection_volume else {
                continue;
            };
            let both = Shape::bool(Op::Intersection, c.a.clone(), c.b.clone());
            let Some(bx) = oracle::bounds(&both) else {
                continue;
            };
            let (est, own, pts, _) = sampled(bx, |p| oracle::contains(&both, p));
            let allow = stated_allowance(bx, pts.len(), own, Some(v));
            assert!(allow >= own, "{}", c.id);
            assert!(
                (est - v).abs() <= allow,
                "{}: {est} against {v} ± {allow}",
                c.id
            );
        }
    }

    /// A kernel that declines every sewing with one kind of refusal.
    struct DeclinesSewing(Kind);

    impl Kernel for DeclinesSewing {
        type Solid = ();
        fn supports(&self) -> Vec<String> {
            brep_protocol::FUNCTIONS
                .iter()
                .map(|&f| f.to_string())
                .collect()
        }
        fn name(&self) -> String {
            "declines-sewing".into()
        }
        fn version(&self) -> String {
            "0".into()
        }
        fn tolerance(&self) -> f64 {
            TOLERANCE
        }
        fn make(&mut self, _p: &Primitive) -> Result<(), Refusal> {
            Ok(())
        }
        fn union(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn intersection(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn difference(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn volume(&mut self, _s: &()) -> Result<f64, Refusal> {
            Ok(0.0)
        }
        fn area(&mut self, _s: &()) -> Result<f64, Refusal> {
            Ok(0.0)
        }
        fn check(&mut self, _s: &()) -> Result<Vec<String>, Refusal> {
            Ok(Vec::new())
        }
        fn transform(&mut self, _s: &(), _m: [[f64; 4]; 3]) -> Result<(), Refusal> {
            Ok(())
        }
        fn sew(&mut self, _text: &str, _tolerance: f64) -> Result<(), Refusal> {
            Err(Refusal::new(self.0, "the sheets do not close"))
        }
    }

    #[test]
    fn a_must_refuse_sewing_declined_as_unsupported_is_unsupported_and_otherwise_passes() {
        let all = cases(1);
        let c = all
            .iter()
            .find(|c| c.family == "fixture-sew-two-squares")
            .unwrap();
        let fx = c.exact.fixture.as_ref().unwrap();
        for (kind, word, ok) in [
            (Kind::Unsupported, "unsupported", false),
            (Kind::Failed, "pass", true),
            (Kind::Invalid, "pass", true),
        ] {
            let v = run_fixture(&mut DeclinesSewing(kind), c, fx);
            assert_eq!(v["outcome"], word, "{v}");
            assert_eq!(v["checks"][0]["clause"], "B18", "{v}");
            assert_eq!(v["checks"][0]["ok"], ok, "{v}");
        }
    }

    #[test]
    fn a_sound_loft_declined_is_scored_unsupported_or_refused_and_not_failed() {
        let all = cases(1);
        let c = all
            .iter()
            .find(|c| c.family == "lofts-equal-holed-sections" && !c.refuse)
            .unwrap();
        let l = c.exact.loft.as_ref().unwrap();
        for (kind, word) in [
            (Kind::Unsupported, "unsupported"),
            (Kind::Failed, "refused"),
            (Kind::Invalid, "refused"),
        ] {
            let v = run_loft(&mut Declines(kind), c, l);
            assert_eq!(v["outcome"], word, "{v}");
            assert_eq!(v["checks"][0]["clause"], "Q1", "{v}");
            assert_eq!(v["checks"][0]["ok"], false, "{v}");
        }
    }

    #[test]
    fn a_classifier_that_fails_fails_the_membership_check_and_one_not_offered_leaves_it_out() {
        let all = cases(1);
        let c = all
            .iter()
            .find(|c| c.family == "transforms" && oracle::bounds(&c.a).is_some())
            .unwrap();
        let placing = |kind: Kind| -> Vec<Value> {
            let v = run_transform(&mut Declines(kind), c, c.matrix.unwrap());
            let checks = v["checks"].as_array().unwrap();
            let of_points = |ch: &&Value| ch["detail"].as_str().unwrap_or("").contains("classify");
            checks.iter().filter(of_points).cloned().collect()
        };
        for kind in [Kind::Failed, Kind::Invalid] {
            let found = placing(kind);
            assert_eq!(found.len(), 1, "{kind:?}");
            assert_eq!(found[0]["ok"], false);
            assert_eq!(found[0]["clause"], "B25");
        }
        assert!(placing(Kind::Unsupported).is_empty());
    }

    /// A kernel that makes anything, answers normals, and refuses every fillet.
    struct RefusesBlends;

    impl Kernel for RefusesBlends {
        type Solid = ();
        fn supports(&self) -> Vec<String> {
            brep_protocol::FUNCTIONS
                .iter()
                .map(|&f| f.to_string())
                .collect()
        }
        fn name(&self) -> String {
            "refuses-blends".into()
        }
        fn version(&self) -> String {
            "0".into()
        }
        fn tolerance(&self) -> f64 {
            TOLERANCE
        }
        fn make(&mut self, _p: &Primitive) -> Result<(), Refusal> {
            Ok(())
        }
        fn union(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn intersection(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn difference(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn volume(&mut self, _s: &()) -> Result<f64, Refusal> {
            Ok(0.0)
        }
        fn area(&mut self, _s: &()) -> Result<f64, Refusal> {
            Ok(0.0)
        }
        fn check(&mut self, _s: &()) -> Result<Vec<String>, Refusal> {
            Ok(Vec::new())
        }
        fn transform(&mut self, _s: &(), _m: [[f64; 4]; 3]) -> Result<(), Refusal> {
            Ok(())
        }
        fn normal(&mut self, _s: &(), points: &[Vec3]) -> Result<Vec<Option<Vec3>>, Refusal> {
            Ok(vec![None; points.len()])
        }
        fn fillet(&mut self, _s: &(), _edges: &[Vec3], _radius: f64) -> Result<(), Refusal> {
            Err(Refusal::failed("the ball is larger than its face can hold"))
        }
    }

    /// A kernel that refuses to make any solid, or to loft, as invalid input.
    struct RefusesToMake;

    impl Kernel for RefusesToMake {
        type Solid = ();
        fn supports(&self) -> Vec<String> {
            brep_protocol::FUNCTIONS
                .iter()
                .map(|&f| f.to_string())
                .collect()
        }
        fn name(&self) -> String {
            "refuses-to-make".into()
        }
        fn version(&self) -> String {
            "0".into()
        }
        fn tolerance(&self) -> f64 {
            TOLERANCE
        }
        fn make(&mut self, _p: &Primitive) -> Result<(), Refusal> {
            Err(Refusal::new(Kind::Invalid, "not a solid"))
        }
        fn union(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn intersection(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn difference(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn volume(&mut self, _s: &()) -> Result<f64, Refusal> {
            Ok(0.0)
        }
        fn area(&mut self, _s: &()) -> Result<f64, Refusal> {
            Ok(0.0)
        }
        fn check(&mut self, _s: &()) -> Result<Vec<String>, Refusal> {
            Ok(Vec::new())
        }
        fn transform(&mut self, _s: &(), _m: [[f64; 4]; 3]) -> Result<(), Refusal> {
            Ok(())
        }
        fn loft_through(
            &mut self,
            _frame: &crate::model::Frame,
            _profiles: &[crate::profile::Profile],
            _heights: &[f64],
        ) -> Result<(), Refusal> {
            Err(Refusal::new(Kind::Invalid, "the sections do not match"))
        }
    }

    /// A case passed by refusing records the refused call and its time, wherever the refusal
    /// comes: an operand, an act, a loft.
    #[test]
    fn a_pass_by_refusal_records_the_time_of_the_call_refused() {
        let mut seen = std::collections::BTreeSet::new();
        let mut passes = 0;
        for c in cases(1) {
            for v in [
                run_case(&mut RefusesToMake, &c, None),
                run_case(&mut RefusesBlends, &c, None),
            ] {
                let checks = v["checks"].as_array().unwrap();
                let refused = v["outcome"] == "pass"
                    && checks.len() == 1
                    && checks[0]["clause"] == "B18"
                    && checks[0]["detail"]
                        .as_str()
                        .is_some_and(|d| d.starts_with("refused"));
                if !refused {
                    continue;
                }
                passes += 1;
                let ops = v["ops"].as_array().unwrap();
                assert!(!ops.is_empty(), "{}: no call recorded: {v}", c.id);
                for o in ops {
                    assert!(o["ms"].as_f64().is_some(), "{}: untimed: {o}", c.id);
                    seen.insert(o["op"].as_str().unwrap().to_string());
                }
            }
        }
        assert!(passes > 0);
        for op in ["make a", "loft_through", "fillet"] {
            assert!(seen.contains(op), "no pass by refusing {op}: {seen:?}");
        }
    }

    /// [`RefusesBlends`], refusing every fillet as the kind given.
    struct RefusesBlendsAs(Kind);

    impl Kernel for RefusesBlendsAs {
        type Solid = ();
        fn supports(&self) -> Vec<String> {
            RefusesBlends.supports()
        }
        fn name(&self) -> String {
            "refuses-blends-as".into()
        }
        fn version(&self) -> String {
            "0".into()
        }
        fn tolerance(&self) -> f64 {
            TOLERANCE
        }
        fn make(&mut self, _p: &Primitive) -> Result<(), Refusal> {
            Ok(())
        }
        fn union(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn intersection(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn difference(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn volume(&mut self, _s: &()) -> Result<f64, Refusal> {
            Ok(0.0)
        }
        fn area(&mut self, _s: &()) -> Result<f64, Refusal> {
            Ok(0.0)
        }
        fn check(&mut self, _s: &()) -> Result<Vec<String>, Refusal> {
            Ok(Vec::new())
        }
        fn transform(&mut self, _s: &(), _m: [[f64; 4]; 3]) -> Result<(), Refusal> {
            Ok(())
        }
        fn fillet(&mut self, _s: &(), _edges: &[Vec3], _radius: f64) -> Result<(), Refusal> {
            Err(Refusal::new(self.0, "not this fillet"))
        }
    }

    /// A kernel whose solids are the suite's own shapes: a blend gives the shape it was set to
    /// give, with the volume and area stated for it, and points are placed by the suite's own
    /// membership, those within a hair of the boundary on it.
    struct Gives {
        shape: Shape,
        volume: f64,
        area: f64,
    }

    impl Kernel for Gives {
        type Solid = Shape;
        fn supports(&self) -> Vec<String> {
            let not = ["write_step", "read_step", "centroid", "inertia", "normal"];
            brep_protocol::FUNCTIONS
                .iter()
                .filter(|f| !not.contains(f))
                .map(|&f| f.to_string())
                .collect()
        }
        fn name(&self) -> String {
            "gives".into()
        }
        fn version(&self) -> String {
            "0".into()
        }
        fn tolerance(&self) -> f64 {
            TOLERANCE
        }
        fn make(&mut self, p: &Primitive) -> Result<Shape, Refusal> {
            Ok(p.clone().into())
        }
        fn union(&mut self, a: &Shape, b: &Shape) -> Result<Shape, Refusal> {
            Ok(Shape::bool(crate::model::Op::Union, a.clone(), b.clone()))
        }
        fn intersection(&mut self, a: &Shape, b: &Shape) -> Result<Shape, Refusal> {
            Ok(Shape::bool(
                crate::model::Op::Intersection,
                a.clone(),
                b.clone(),
            ))
        }
        fn difference(&mut self, a: &Shape, b: &Shape) -> Result<Shape, Refusal> {
            Ok(Shape::bool(
                crate::model::Op::Difference,
                a.clone(),
                b.clone(),
            ))
        }
        fn volume(&mut self, s: &Shape) -> Result<f64, Refusal> {
            match s {
                _ if *s == self.shape => Ok(self.volume),
                Shape::Prim(p) => Ok(p.volume()),
                _ => Err(Refusal::failed("no volume")),
            }
        }
        fn area(&mut self, s: &Shape) -> Result<f64, Refusal> {
            match s {
                _ if *s == self.shape => Ok(self.area),
                Shape::Prim(p) => Ok(p.area()),
                _ => Err(Refusal::failed("no area")),
            }
        }
        fn check(&mut self, _s: &Shape) -> Result<Vec<String>, Refusal> {
            Ok(Vec::new())
        }
        fn transform(&mut self, s: &Shape, _m: [[f64; 4]; 3]) -> Result<Shape, Refusal> {
            Ok(s.clone())
        }
        fn classify(
            &mut self,
            s: &Shape,
            points: &[Vec3],
        ) -> Result<Vec<crate::model::Side>, Refusal> {
            use crate::model::Side;
            let hair = 3e-8;
            Ok(points
                .iter()
                .map(|&p| {
                    let inside = oracle::contains(s, p);
                    let near = (0..6).any(|i| {
                        let mut q = p;
                        q[i / 2] += if i % 2 == 0 { hair } else { -hair };
                        oracle::contains(s, q) != inside
                    });
                    match (near, inside) {
                        (true, _) => Side::On,
                        (false, true) => Side::In,
                        (false, false) => Side::Out,
                    }
                })
                .collect())
        }
        fn fillet(&mut self, _s: &Shape, _edges: &[Vec3], _radius: f64) -> Result<Shape, Refusal> {
            Ok(self.shape.clone())
        }
    }

    /// Even with the right measures, leaving the edge sharp misses the
    /// samples on both sides of the change of convexity, for each pick.
    #[test]
    fn both_edge_picks_are_checked_across_the_change_of_convexity() {
        let c = cases(1)
            .into_iter()
            .find(|c| c.family == "fillet-convexity-flips-along-an-edge")
            .unwrap();
        let mut kernel = Gives {
            shape: c.a.clone(),
            volume: c.exact.result_volume.unwrap(),
            area: c.exact.result_area.unwrap(),
        };
        let result = run_case(&mut kernel, &c, None);
        let checks = shape_checks(&result);
        assert_eq!(
            checks
                .iter()
                .filter(|(clause, ok, _)| clause == "B14" && *ok)
                .count(),
            2
        );
        assert_eq!(
            checks
                .iter()
                .filter(|(clause, ok, detail)| clause == "B15"
                    && !ok
                    && detail.contains("bracketing the transition"))
                .count(),
            2
        );
        assert_eq!(result["outcome"], "fail");
    }

    /// The plate filleted a millionth under half its thickness, the farthest inside the band.
    fn plate_in_the_band() -> Case {
        cases(1)
            .into_iter()
            .find(|c| {
                c.family == "fillet-plate-all-edges-at-half-thickness"
                    && c.feature.as_ref().is_some_and(|f| f.size == 2.999999)
            })
            .unwrap()
    }

    /// The checks of a run that compare the result with the expected shape, by clause and detail.
    fn shape_checks(v: &Value) -> Vec<(String, bool, String)> {
        v["checks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|ch| ["B14", "B15", "B41"].contains(&ch["clause"].as_str().unwrap()))
            .map(|ch| {
                let s = |k: &str| ch[k].as_str().unwrap().to_string();
                (s("clause"), ch["ok"] == true, s("detail"))
            })
            .collect()
    }

    #[test]
    fn a_build_near_a_limit_that_meets_the_shape_as_sent_passes() {
        let c = plate_in_the_band();
        let mut k = Gives {
            shape: c.b.clone(),
            volume: c.exact.result_volume.unwrap(),
            area: c.exact.result_area.unwrap(),
        };
        let v = run_feature(&mut k, &c, c.feature.as_ref().unwrap());
        assert_eq!(v["outcome"], "pass", "{v}");
        let held = shape_checks(&v);
        assert!(held.iter().any(|h| h.0 == "B41"), "{v}");
        for (clause, ok, detail) in held {
            assert!(ok, "{clause}: {detail}");
            assert!(
                detail.starts_with("against the shape for the input as sent"),
                "{detail}"
            );
        }
    }

    #[test]
    fn a_build_near_a_limit_that_meets_the_shape_at_the_limit_passes() {
        let c = plate_in_the_band();
        let l = c.exact.limit_shape.clone().unwrap();
        let mut k = Gives {
            shape: l.b,
            volume: l.result_volume.unwrap(),
            area: l.result_area.unwrap(),
        };
        let v = run_feature(&mut k, &c, c.feature.as_ref().unwrap());
        assert_eq!(v["outcome"], "pass", "{v}");
        let held = shape_checks(&v);
        for (clause, ok, detail) in &held {
            assert!(ok, "{clause}: {detail}");
            assert!(detail.starts_with("against the shape"), "{detail}");
        }
        // Within the band the volumes differ by less than their bound, but the boundaries lie
        // apart by more than a point on one may be from the other: B41 is met at the limit alone.
        let (_, _, detail) = held.iter().find(|h| h.0 == "B41").unwrap();
        assert!(
            detail.starts_with("against the shape at the limit"),
            "{detail}"
        );
        // Judged against the shape as sent alone, the same build fails.
        let mut alone = c.clone();
        alone.exact.limit_shape = None;
        let v = run_feature(&mut k, &alone, c.feature.as_ref().unwrap());
        assert_eq!(v["outcome"], "fail", "{v}");
    }

    #[test]
    fn a_build_near_a_limit_that_meets_neither_shape_fails() {
        let c = plate_in_the_band();
        let Shape::Prim(base) = &c.a else {
            unreachable!()
        };
        // The plate left as it was: no round at all.
        let mut k = Gives {
            shape: c.a.clone(),
            volume: base.volume(),
            area: base.area(),
        };
        let v = run_feature(&mut k, &c, c.feature.as_ref().unwrap());
        assert_eq!(v["outcome"], "fail", "{v}");
        let (_, ok, detail) = shape_checks(&v).into_iter().find(|h| h.0 == "B14").unwrap();
        assert!(!ok);
        assert!(detail.starts_with("meets neither"), "{detail}");
    }

    /// The families whose draws lie inside the band of a limit carry the shape at the limit
    /// there, and only there.
    #[test]
    fn the_shape_at_a_limit_is_stated_for_draws_inside_the_band() {
        let mut by: BTreeMap<&str, usize> = BTreeMap::new();
        for c in cases(1) {
            if c.exact.limit_shape.is_some() {
                assert_eq!(c.exact.at_limit, Some(AtLimit::Formed), "{}", c.id);
                *by.entry(c.family).or_default() += 1;
            }
        }
        let want = [
            ("fillet-limits", 7),
            ("fillet-plate-all-edges-at-half-thickness", 16),
            ("fillet-rim-takes-the-whole-end", 3),
        ];
        assert_eq!(by.into_iter().collect::<Vec<_>>(), want);
    }

    #[test]
    fn a_refused_fillet_leaves_its_smoothness_unchecked() {
        let all = cases(1);
        let c = all
            .iter()
            .find(|c| {
                matches!(&c.feature, Some(f) if f.act == Act::Fillet)
                    && c.exact.chain.is_none()
                    && c.exact.at_limit.is_none()
                    && matches!(&c.b, Shape::Prim(p) if !oracle::joints(p).is_empty())
            })
            .unwrap();
        let v = run_feature(&mut RefusesBlends, c, c.feature.as_ref().unwrap());
        assert_eq!(v["ops"][0]["outcome"], "refused", "{v}");
        let checks = v["checks"].as_array().unwrap();
        assert!(
            !checks
                .iter()
                .any(|ch| ch["clause"] == "B31" || ch["clause"] == "B39"),
            "{v}"
        );
    }

    #[test]
    fn a_fillet_at_a_limit_refused_passes_whichever_way_a_build_would_be_judged() {
        let all = cases(1);
        let mut seen = Vec::new();
        for c in all.iter().filter(|c| {
            matches!(&c.feature, Some(f) if f.act == Act::Fillet) && c.exact.at_limit.is_some()
        }) {
            assert!(!c.refuse, "{}", c.id);
            let v = run_feature(&mut RefusesBlends, c, c.feature.as_ref().unwrap());
            assert_eq!(v["outcome"], "pass", "{v}");
            assert_eq!(v["checks"][0]["clause"], "B18", "{v}");
            assert_eq!(v["checks"][0]["ok"], true, "{v}");
            seen.push(c.exact.at_limit.unwrap());
        }
        assert!(seen.contains(&AtLimit::Formed));
    }

    #[test]
    fn a_chain_whose_last_fillet_is_at_a_limit_passes_refused_and_one_clear_of_it_does_not() {
        let all = cases(1);
        let chained = |at: bool| {
            all.iter()
                .find(|c| c.family == "fillet-rides-a-rim" && c.exact.at_limit.is_some() == at)
                .unwrap()
        };
        let at = chained(true);
        assert!(!at.refuse);
        let v = run_chain(&mut RefusesBlends, at, at.exact.chain.as_ref().unwrap());
        assert_eq!(v["outcome"], "pass", "{v}");
        assert_eq!(v["checks"][0]["clause"], "B18", "{v}");
        let clear = chained(false);
        let v = run_chain(
            &mut RefusesBlends,
            clear,
            clear.exact.chain.as_ref().unwrap(),
        );
        assert_eq!(v["outcome"], "refused", "{v}");
    }

    #[test]
    fn a_chain_whose_last_fillet_must_be_refused_passes_refused_and_fails_built() {
        let all = cases(1);
        let c = all
            .iter()
            .find(|c| c.family == "fillet-hole-rims-in-a-ball-past-their-limit")
            .unwrap();
        assert!(c.refuse);
        let steps = c.exact.chain.as_ref().unwrap();
        let v = run_chain(&mut RefusesBlends, c, steps);
        assert_eq!(v["outcome"], "pass", "{v}");
        assert_eq!(v["checks"][0]["clause"], "B18", "{v}");
        // The test kernel builds every fillet.
        let v = run_chain(&mut Declines(Kind::Unsupported), c, steps);
        assert_eq!(v["outcome"], "fail", "{v}");
        // A refusal as unsupported is no judgement either way (api.md, Refusals).
        let v = run_chain(&mut RefusesBlendsAs(Kind::Unsupported), c, steps);
        assert_eq!(v["outcome"], "unsupported", "{v}");
        let v = run_chain(&mut RefusesBlendsAs(Kind::Invalid), c, steps);
        assert_eq!(v["outcome"], "pass", "{v}");
    }

    #[test]
    fn a_blend_on_a_self_touching_edge_must_be_refused_and_one_at_a_limit_meets_its_closed_forms() {
        let all = cases(1);
        let c = all
            .iter()
            .find(|c| {
                c.family == "blend-on-a-self-touching-edge"
                    && matches!(&c.feature, Some(f) if f.act == Act::Fillet)
            })
            .unwrap();
        assert!(c.refuse && c.exact.at_limit.is_none(), "{}", c.id);
        // The test kernel builds every fillet and chamfer as a valid solid: a build of any kind
        // fails, as the solid returned unchanged would.
        let f = c.feature.as_ref().unwrap();
        let v = run_feature(&mut Declines(Kind::Unsupported), c, f);
        assert_eq!(v["outcome"], "fail", "{v}");
        assert_eq!(v["checks"][0]["clause"], "B18", "{v}");
        let v = run_feature(&mut RefusesBlendsAs(Kind::Invalid), c, f);
        assert_eq!(v["outcome"], "pass", "{v}");
        // A case at a limit judged by its closed forms is held to them.
        let formed = all
            .iter()
            .find(|c| {
                c.exact.at_limit == Some(AtLimit::Formed)
                    && matches!(&c.feature, Some(f) if f.act == Act::Fillet)
            })
            .unwrap();
        let v = run_feature(
            &mut Declines(Kind::Unsupported),
            formed,
            formed.feature.as_ref().unwrap(),
        );
        assert_eq!(v["outcome"], "fail", "{v}");
    }

    #[test]
    fn a_blend_with_no_closed_form_area_is_bounded_by_its_base_area_and_judged_on_volume() {
        let all = cases(1);
        // A blend whose result is no one primitive, its stated area taken away.
        let mut c = all
            .iter()
            .find(|c| c.family == "fillet-rim-after-a-concave-round-at-once")
            .unwrap()
            .clone();
        c.exact.result_area = None;
        let c = &c;
        assert!(matches!(c.b, Shape::Bool(..)) && c.exact.truth.is_none());
        // The test kernel builds the blend as a solid of no volume: B14 fails on its volume, by a
        // bound that is a number.
        let v = run_feature(
            &mut Declines(Kind::Unsupported),
            c,
            c.feature.as_ref().unwrap(),
        );
        let b14 = v["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|ch| ch["clause"] == "B14")
            .unwrap();
        assert_eq!(b14["ok"], false, "{v}");
        assert!(!v.to_string().contains("NaN"), "{v}");
        let bound = b14["measures"][0]["bound"].as_f64().unwrap();
        assert!(bound > 0.0 && bound.is_finite(), "{v}");
    }

    #[test]
    fn a_horn_torus_may_have_the_tunnel_of_its_interior_or_none_as_its_closed_set() {
        let (closed, open) = ([1, 0, 0], [1, 1, 0]);
        assert!(betti_either(closed, closed, Some(open)).0);
        assert!(betti_either(open, closed, Some(open)).0);
        assert!(!betti_either([1, 2, 0], closed, Some(open)).0);
        assert!(!betti_either(open, closed, None).0);
    }

    #[test]
    fn a_normal_is_judged_at_each_tier() {
        // 1e-6 rad per 1e-7 mm of tier: a normal turned by 3e-6 rad holds at 1e-6 mm, one turned
        // by 5e-7 at 1e-7 mm, and a null where a normal is due holds at none.
        let tier_at = |turn: f64, got: Option<Vec3>| {
            let want = vec![([0.0; 3], Some([0.0, 0.0, 1.0]))];
            let got = vec![got.or(Some([turn.sin(), 0.0, turn.cos()]))];
            let (ok, _) = normals_judged(&got, &want);
            Check::taken("B30", ok, "").tier
        };
        assert_eq!(tier_at(5e-7, None), "1e-7");
        assert_eq!(tier_at(3e-6, None), "1e-6");
        assert_eq!(tier_at(5e-5, None), "1e-5");
        assert_eq!(tier_at(5e-3, None), "1e-3");
        assert_eq!(tier_at(0.1, None), "fail");
        let want = vec![([0.0; 3], Some([0.0, 0.0, 1.0]))];
        let (ok, _) = normals_judged(&[None], &want);
        assert_eq!(Check::taken("B30", ok, "").tier, "fail");
    }

    #[test]
    fn b15_draws_its_second_points_about_the_blend() {
        // Over the whole part few sample points fall where a round changes the solid; drawn about
        // the blend, many do, and every point lies within the round's size of one that does.
        let all = cases(1);
        let mut seen = 0;
        for c in all.iter().filter(|c| {
            c.exact.truth.is_none()
                && c.feature.as_ref().is_some_and(|f| f.act == Act::Fillet)
                && matches!(c.b, Shape::Prim(_))
        }) {
            let f = c.feature.as_ref().unwrap();
            let Some(bx) = want_bounds(c) else { continue };
            let holds = |p: Vec3| want_holds(c, p);
            let differ = |p: &Vec3| oracle::contains(&c.a, *p) != holds(*p);
            let near = blend_points(&c.a, act_size(f), bx, &holds);
            if near.is_empty() {
                continue;
            }
            let spread = oracle::samples(bx, SAMPLES);
            let share =
                |ps: &[Vec3]| ps.iter().filter(|p| differ(p)).count() as f64 / ps.len() as f64;
            assert!(near.len() <= SAMPLES);
            assert!(
                share(&near) > 5.0 * share(&spread),
                "{}: {} about the blend against {} over the part",
                c.id,
                share(&near),
                share(&spread)
            );
            seen += 1;
            if seen == 8 {
                break;
            }
        }
        assert!(seen > 0, "no plain fillet case");
    }

    #[test]
    fn a_chain_that_moves_its_solid_draws_no_points_about_its_blends() {
        use crate::generate::Step;
        let c = cases(1).into_iter().next().unwrap();
        let f = Feature {
            act: Act::Fillet,
            points: vec![[0.0; 3]],
            size: 1.5,
            pull: None,
            radii: vec![],
            matrix: None,
        };
        let id = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let cut = Step::Cut(c.b.clone());
        let (sharp, r) = chain_sharp(&c, &[cut.clone(), Step::Act(f.clone())]).unwrap();
        assert_eq!(r, 1.5);
        assert_eq!(sharp, Shape::bool(Op::Difference, c.a.clone(), c.b.clone()));
        assert!(chain_sharp(&c, &[Step::Move(id), Step::Act(f)]).is_none());
        assert!(chain_sharp(&c, &[cut]).is_none());
    }

    #[test]
    fn a_curvature_is_judged_at_each_tier() {
        // A millionth of the curvature at 1e-7 mm, ten times more at each looser tier; a crease
        // where a curvature is due holds at none.
        let want = vec![[1.0, 0.5]];
        let tier_at = |got: Option<[f64; 2]>| {
            let ok = tiers(|| tally("places off", curvatures_off(&[got], &want, 0.0).len(), 0));
            Check::taken("B37", ok, "").tier
        };
        assert_eq!(tier_at(Some([1.0 + 5e-7, 0.5])), "1e-7");
        assert_eq!(tier_at(Some([1.0, 0.5 + 5e-6])), "1e-6");
        assert_eq!(tier_at(Some([1.0 + 5e-5, 0.5])), "1e-5");
        assert_eq!(tier_at(Some([1.0 + 5e-3, 0.5])), "1e-3");
        assert_eq!(tier_at(Some([1.1, 0.5])), "fail");
        assert_eq!(tier_at(None), "fail");
    }

    #[test]
    fn a_clause_near_a_limit_is_held_to_the_shape_it_meets_at_the_tightest_tier() {
        let c = cases(1).into_iter().next().unwrap();
        let check = |tier: &'static str| Check {
            clause: "B14",
            ok: tier == "1e-7",
            detail: String::new(),
            tier,
            measures: Value::Null,
            counts: Value::Null,
            places: Places::default(),
        };
        let held = |drawn: &'static str, limit: &'static str| {
            let out = either_shape(&c, Some(&c), |_, at_limit| {
                vec![check(if at_limit { limit } else { drawn })]
            });
            (
                out[0].tier,
                out[0].detail.starts_with("against the shape at the limit"),
            )
        };
        assert_eq!(held("1e-3", "1e-6"), ("1e-6", true));
        assert_eq!(held("1e-5", "1e-5"), ("1e-5", false));
        assert_eq!(held("1e-7", "1e-7"), ("1e-7", false));
        assert_eq!(held("fail", "1e-3"), ("1e-3", true));
        assert_eq!(held("1e-6", "fail"), ("1e-6", false));
        assert_eq!(held("fail", "fail"), ("fail", false));
    }

    #[test]
    fn a_chain_checks_the_normals_at_its_points() {
        // A chain the stand-in kernel can run, which answers every normal as a crease: points
        // with no normal pass, and a point with one is off.
        let all = cases(1);
        let c = all
            .iter()
            .find(|c| {
                c.exact.chain.as_ref().is_some_and(|steps| {
                    steps
                        .iter()
                        .all(|st| matches!(st, crate::generate::Step::Join(_)))
                })
            })
            .unwrap();
        let b31 = |points: Vec<(Vec3, Option<Vec3>)>| {
            let mut c = c.clone();
            c.exact.normals = Some(Normals { op: None, points });
            let v = run_chain(&mut RefusesBlends, &c, c.exact.chain.as_ref().unwrap());
            let checks = v["checks"].as_array().unwrap().clone();
            checks
                .into_iter()
                .filter(|ch| ch["clause"] == "B31")
                .map(|ch| ch["ok"].as_bool().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(b31(vec![([0.0; 3], None), ([1.0; 3], None)]), [true]);
        assert_eq!(
            b31(vec![([0.0; 3], None), ([1.0; 3], Some([0.0, 0.0, 1.0]))]),
            [false]
        );
    }

    #[test]
    fn singular_values_of_a_turned_stretch_and_a_shear() {
        // A stretch by 3, 2, 1 turned a quarter about x; the shear x ↦ x + y has the golden ratio
        // φ and 1/φ, and keeps z.
        let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-12);
        let turned = [
            [3.0, 0.0, 0.0, 5.0],
            [0.0, 0.0, 2.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
        ];
        assert!(near(singular_values(&turned), [3.0, 2.0, 1.0]));
        let phi = (1.0 + 5f64.sqrt()) / 2.0;
        let shear = [
            [1.0, 1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        assert!(near(singular_values(&shear), [phi, 1.0, 1.0 / phi]));
    }

    #[test]
    fn every_closed_form_meets_the_suites_own_sample() {
        // The families' formulas and the oracle share no code, so each checks the other: every
        // primitive's volume and every stated intersection volume must meet the sampled estimate.
        let mut bad = Vec::new();
        // Spline outlines' membership is slow to sample and their area has its own test.
        let spline = |s: &Shape| {
            matches!(s, Shape::Prim(Primitive::Extrude { profile, .. })
                if profile.loops.iter().flatten().any(|g| matches!(g, Seg::Spline(_))))
        };
        for c in cases(1)
            .into_iter()
            .filter(|c| !c.refuse && !spline(&c.a) && !spline(&c.b))
        {
            for (name, s) in [("a", &c.a), ("b", &c.b)] {
                if let (Shape::Prim(p), Some(bx)) = (s, oracle::bounds(s)) {
                    let (est, allow, pts, truth) = sampled_n(bx, 1024, |q| oracle::contains(s, q));
                    if (est - p.volume()).abs() > allow {
                        let v = p.volume();
                        bad.push(format!("{} {name}: {v} against {est} ± {allow}", c.id));
                    }
                    // Its exact moments, against the sample's.
                    let exact = crate::mass::of(p);
                    let (m, tol) = crate::mass::sampled(oracle::volume(bx), &pts, &truth);
                    for i in 0..3 {
                        let off = (exact.f[i] - m.f[i]).abs();
                        if off > tol.f[i] + 1e-9 * exact.f[i].abs() {
                            bad.push(format!("{} {name}: first moment {i} off by {off}", c.id));
                        }
                        for j in 0..3 {
                            let off = (exact.s[i][j] - m.s[i][j]).abs();
                            if off > tol.s[i][j] + 1e-9 * exact.s[i][j].abs() {
                                let id = &c.id;
                                bad.push(format!("{id} {name}: second moment {i}{j} off by {off}"));
                            }
                        }
                    }
                }
            }
            // A feature's stated result volume, against the sample of the shape it names.
            if let (Some(want), Some(bx)) = (c.exact.result_volume, want_bounds(&c)) {
                let (est, allow, _, _) = sampled_n(bx, 4096, |q| want_holds(&c, q));
                if (est - want).abs() > allow + 1e-9 * want {
                    bad.push(format!("{} result: {want} against {est} ± {allow}", c.id));
                }
            }
            let both = Shape::bool(Op::Intersection, c.a.clone(), c.b.clone());
            if let Some(want) = c.exact.intersection_volume {
                let (est, allow) = oracle::bounds(&both)
                    .map(|bx| sampled_n(bx, 1024, |q| oracle::contains(&both, q)))
                    .map_or((0.0, 0.0), |(e, a, _, _)| (e, a));
                if (est - want).abs() > allow + 1e-9 * want {
                    bad.push(format!("{} a ∩ b: {want} against {est} ± {allow}", c.id));
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    /// #150: a classifier that answers "on" for every point within 10ε of a ball, folded to in,
    /// is excused for the points just outside; a point it places wrongly farther out still counts.
    #[test]
    fn an_answer_within_ten_tolerances_of_the_boundary_is_excused_and_one_farther_out_is_not() {
        let ball = Primitive::Sphere {
            frame: crate::model::Frame::at([1.0, 2.0, 3.0]),
            radius: 2.0,
        };
        let holds = |p: Vec3| oracle::contains(&Shape::Prim(ball.clone()), p);
        let dir = |k: usize| {
            let (a, b) = (0.37 + 0.731 * k as f64, 0.11 + 0.293 * k as f64);
            [a.cos() * b.sin(), a.sin() * b.sin(), b.cos()]
        };
        let at = |k: usize, gap: f64| {
            let u = dir(k);
            [0, 1, 2].map(|i| [1.0, 2.0, 3.0][i] + (2.0 + gap) * u[i])
        };
        let mut pts: Vec<Vec3> = (0..40).map(|k| at(k, 0.95 * EXCUSED)).collect();
        pts.extend((0..3).map(|k| at(40 + k, 3.0 * EXCUSED)));
        let truth: Vec<bool> = pts.iter().map(|&p| holds(p)).collect();
        assert!(truth.iter().all(|t| !t));
        let got = vec![true; pts.len()];
        assert_eq!(misplaced(&pts, &got, &truth, holds), (3, 40));
        // The check recorded next lists the points placed wrongly, and none of those excused.
        let check = record("B9", false, "");
        let listed = check["points"].as_array().unwrap();
        assert_eq!(listed.len(), 3);
        for (l, p) in listed.iter().zip(&pts[40..]) {
            assert_eq!(*l, json!({"p": p, "got": true, "want": false}));
        }
        assert!(record("B9", true, "").get("points").is_none());
    }

    #[test]
    fn a_check_lists_at_most_its_share_of_the_points_placed_wrongly() {
        let pts: Vec<Vec3> = (0..100).map(|k| [10.0 + k as f64, 0.0, 0.0]).collect();
        let truth = vec![false; pts.len()];
        let got = vec![true; pts.len()];
        let far = |_: Vec3| false;
        assert_eq!(misplaced(&pts, &got, &truth, far), (100, 0));
        let check = Check::taken("B15", false, "").to_json();
        assert_eq!(check["points"].as_array().unwrap().len(), MARKED);
        assert_eq!(check["points"][0]["p"], json!([10.0, 0.0, 0.0]));
    }

    #[test]
    fn a_normal_check_lists_each_place_off_with_the_normal_wanted_and_the_one_given() {
        let want = [
            ([0.0, 0.0, 1.0], Some([0.0, 0.0, 1.0])),
            ([1.0, 0.0, 0.0], Some([1.0, 0.0, 0.0])),
            ([2.0, 0.0, 0.0], None),
        ];
        let got = [Some([0.0, 0.0, 1.0]), None, Some([0.0, 1.0, 0.0])];
        let (ok, off) = normals_judged(&got, &want);
        assert!(!ok);
        assert_eq!(off.len(), 2);
        let check = record("B31", ok, "");
        assert_eq!(
            check["normals"],
            json!([{"p": [1.0, 0.0, 0.0], "want": [1.0, 0.0, 0.0], "got": null},
                   {"p": [2.0, 0.0, 0.0], "want": null, "got": [0.0, 1.0, 0.0]}])
        );
        MEASURES.with(|m| m.borrow_mut().clear());
        COUNTS.with(|c| c.borrow_mut().clear());
    }

    #[test]
    fn a_mapped_point_is_brought_back_to_the_point_it_came_from() {
        let m = [
            [0.0, -2.0, 0.0, 1.0],
            [1.5, 0.0, 0.3, -2.0],
            [0.0, 0.1, 3.0, 0.5],
        ];
        for q in [[1.0, 2.0, 3.0], [-0.7, 0.0, 12.5], [0.0; 3]] {
            let back = unapply(&m, apply(&m, q)).unwrap();
            assert!(
                (0..3).all(|i| (back[i] - q[i]).abs() < 1e-12),
                "{back:?} {q:?}"
            );
        }
        assert!(
            unapply(
                &[
                    [1.0, 0.0, 0.0, 0.0],
                    [2.0, 0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0]
                ],
                [0.0; 3]
            )
            .is_none()
        );
    }

    /// A matrix past what `transform` allows must be refused: a kernel that moves the solid by it
    /// fails B18, and one inside the limit is judged as any other transform.
    #[test]
    fn a_matrix_past_the_limit_is_judged_as_affine_maps_it_and_one_inside_it_as_a_transform() {
        let all = cases(1);
        let past = all
            .iter()
            .find(|c| c.family == "transform-limits" && c.exact.at_limit.is_some())
            .unwrap();
        assert!(!past.refuse);
        // Built, it is held to what `affine` gives: B25, with the map's singular values.
        let v = run_case(&mut Declines(Kind::Unsupported), past, None);
        assert_eq!(v["checks"][0]["clause"], "B25", "{v}");
        assert!(
            v["checks"][0]["detail"].as_str().unwrap().contains('σ'),
            "{v}"
        );
        // Refused as invalid or failed, it passes; refused as unsupported, it was not judged.
        for (kind, passes) in [
            (Kind::Invalid, true),
            (Kind::Failed, true),
            (Kind::Unsupported, false),
        ] {
            let r = Ran::Refused(Refusal::new(kind, "off a similarity"));
            assert_eq!(refused_at_limit(past, &r).is_some(), passes, "{kind:?}");
        }
        let inside = all
            .iter()
            .find(|c| c.family == "transform-limits" && c.exact.at_limit.is_none())
            .unwrap();
        let r = Ran::Refused(Refusal::new(Kind::Invalid, "off a similarity"));
        assert!(refused_at_limit(inside, &r).is_none());
        let v = run_transform(
            &mut Declines(Kind::Unsupported),
            inside,
            inside.matrix.unwrap(),
        );
        assert_eq!(v["checks"][0]["clause"], "B25", "{v}");
        assert!(
            !v["checks"][0]["detail"].as_str().unwrap().contains('σ'),
            "{v}"
        );
    }

    #[test]
    fn a_round_base_is_turned_to_bring_its_seam_beside_the_named_point_and_a_box_is_not_turned() {
        let frame = crate::model::Frame::along([1.0, -2.0, 0.5], [0.6, 0.0, 0.8]);
        let cyl = Primitive::Cylinder {
            frame,
            radius: 3.0,
            height: 4.0,
        };
        let theta = 2.2_f64;
        let p = [0, 1, 2].map(|i| {
            frame.origin[i]
                + 3.0 * (theta.cos() * frame.x[i] + theta.sin() * frame.y[i])
                + 4.0 * frame.z[i]
        });
        let f = Feature {
            act: Act::Fillet,
            points: vec![p],
            size: 0.5,
            pull: None,
            radii: Vec::new(),
            matrix: None,
        };
        let spins = seam_spins(&cyl, &f);
        assert_eq!(spins.len(), 2);
        // The seam lands SEAM_CLEAR along the rim from the point, of radius 3.
        assert!(
            (spins[1].1 - theta - SEAM_CLEAR / 3.0).abs() < 1e-12,
            "{spins:?}"
        );
        // Turned by it, the frame's x axis points just past the named point.
        let turned = cyl.moved(&crate::model::Rigid::about(
            frame.origin,
            frame.z,
            spins[1].1,
        ));
        let x = turned.frame().x;
        let d = [0, 1, 2].map(|i| p[i] - frame.origin[i] - 4.0 * frame.z[i]);
        let cos = (0..3).map(|i| x[i] * d[i]).sum::<f64>() / 3.0;
        assert!((cos - (SEAM_CLEAR / 3.0).cos()).abs() < 1e-12, "{cos}");
        let block = Primitive::Box {
            frame,
            size: [1.0; 3],
        };
        assert!(seam_spins(&block, &f).is_empty());
    }

    #[test]
    fn a_step_file_s_faces_edges_and_vertices_are_its_instances_of_them() {
        let text = "DATA;\n#1=ADVANCED_FACE('',(#2),#3,.T.);\n#4 = EDGE_CURVE('',#5,#5,#6,.T.);\n\
                    #5=VERTEX_POINT('',#7);\n#8=ORIENTED_EDGE('',*,*,#4,.T.);\n\
                    #9=( GEOMETRIC_REPRESENTATION_CONTEXT(3) );\n\
                    #10=ADVANCED_FACE ('',(#2),#3,.F.);\nENDSEC;";
        assert_eq!(step_topology(text), [2, 1, 1]);
    }

    #[test]
    fn halving_between_sample_points_finds_points_of_a_ball_s_boundary() {
        let ball: Shape = Primitive::Sphere {
            frame: crate::model::Frame::at([0.5, -1.0, 2.0]),
            radius: 1.7,
        }
        .into();
        let pts = oracle::samples(oracle::bounds(&ball).unwrap(), 512);
        let holds = |p: Vec3| oracle::contains(&ball, p);
        let truth: Vec<bool> = pts.iter().map(|&p| holds(p)).collect();
        let on = boundary_points(&pts, &truth, holds);
        assert_eq!(on.len(), BOUNDARY_POINTS);
        for (p, u) in on {
            let r = ((p[0] - 0.5).powi(2) + (p[1] + 1.0).powi(2) + (p[2] - 2.0).powi(2)).sqrt();
            assert!(
                (r - 1.7).abs() < 1e-12,
                "{p:?} lies {} from the sphere",
                r - 1.7
            );
            // The direction runs from inside to outside, across the boundary.
            let u = u.unwrap();
            let at = |t: f64| [0, 1, 2].map(|k| p[k] + t * u[k]);
            assert!(holds(at(-1e-6)) && !holds(at(1e-6)), "{p:?} along {u:?}");
        }
        assert!(exactly_held(&ball));
    }

    /// A kernel whose solids are the suite's primitives grown by `by`: it places a point within
    /// `by` of the solid inside it, and never on the boundary.
    struct Grown {
        by: f64,
    }

    impl Kernel for Grown {
        type Solid = Primitive;
        fn supports(&self) -> Vec<String> {
            vec!["make".into(), "classify".into()]
        }
        fn name(&self) -> String {
            "grown".into()
        }
        fn version(&self) -> String {
            "0".into()
        }
        fn tolerance(&self) -> f64 {
            TOLERANCE
        }
        fn make(&mut self, p: &Primitive) -> Result<Primitive, Refusal> {
            Ok(p.clone())
        }
        fn union(&mut self, _a: &Primitive, _b: &Primitive) -> Result<Primitive, Refusal> {
            Err(Refusal::unsupported("no booleans"))
        }
        fn intersection(&mut self, _a: &Primitive, _b: &Primitive) -> Result<Primitive, Refusal> {
            Err(Refusal::unsupported("no booleans"))
        }
        fn difference(&mut self, _a: &Primitive, _b: &Primitive) -> Result<Primitive, Refusal> {
            Err(Refusal::unsupported("no booleans"))
        }
        fn volume(&mut self, s: &Primitive) -> Result<f64, Refusal> {
            Ok(s.volume())
        }
        fn area(&mut self, s: &Primitive) -> Result<f64, Refusal> {
            Ok(s.area())
        }
        fn check(&mut self, _s: &Primitive) -> Result<Vec<String>, Refusal> {
            Ok(Vec::new())
        }
        fn classify(
            &mut self,
            s: &Primitive,
            points: &[Vec3],
        ) -> Result<Vec<crate::model::Side>, Refusal> {
            use crate::model::Side;
            Ok(points
                .iter()
                .map(|&p| match oracle::solid_distance(s, p) {
                    Some(d) if d <= self.by => Side::In,
                    _ => Side::Out,
                })
                .collect())
        }
    }

    #[test]
    fn a_point_of_the_boundary_holds_at_the_tightest_tier_whose_probes_straddle_it() {
        // A ball grown by 3e-6: a point of the exact sphere is placed inside, as is the point 1e-6
        // out from it, but the point 1e-5 out is placed outside: it holds at 1e-5 mm.
        let ball = Primitive::Sphere {
            frame: crate::model::Frame::at([0.5, -1.0, 2.0]),
            radius: 1.7,
        };
        let on: Vec<(Vec3, Option<Vec3>)> = [[1.0, 0.0, 0.0], [0.0, 0.6, 0.8]]
            .iter()
            .map(|u| {
                (
                    [0, 1, 2].map(|k| [0.5, -1.0, 2.0][k] + 1.7 * u[k]),
                    Some(*u),
                )
            })
            .collect();
        let holds = |q: Vec3| oracle::solid_distance(&ball, q) == Some(0.0);
        let tier_at = |by: f64, on: &[(Vec3, Option<Vec3>)]| {
            let mut k = Grown { by };
            let pts: Vec<Vec3> = on.iter().map(|x| x.0).collect();
            let sides = k.classify(&ball, &pts).unwrap();
            let at = boundary_tiers(&mut k, &ball, on, &sides, holds).unwrap();
            let (ok, _) = boundary_judged(on, &sides, &at);
            (at, Check::taken("B41", ok, "").tier)
        };
        assert_eq!(tier_at(3e-6, &on), (vec![Some(2), Some(2)], "1e-5"));
        assert_eq!(tier_at(5e-8, &on), (vec![Some(0), Some(0)], "1e-7"));
        assert_eq!(tier_at(5e-7, &on), (vec![Some(1), Some(1)], "1e-6"));
        assert_eq!(tier_at(1e-4, &on), (vec![Some(3), Some(3)], "1e-3"));
        assert_eq!(tier_at(0.1, &on), (vec![None, None], "fail"));
        // A point with no direction across holds only where it is placed on the boundary.
        let blind = vec![(on[0].0, None), on[1]];
        assert_eq!(tier_at(3e-6, &blind), (vec![None, Some(2)], "fail"));
        // The check takes its loosest point's tier.
        assert_eq!(
            every_point_at(&[Some(0), Some(2)]),
            [false, false, true, true]
        );
    }

    #[test]
    fn a_classify_case_takes_the_tier_its_boundary_points_hold_at() {
        // Every boundary-points case, against a kernel whose solid is grown: by 5e-8 every point
        // holds at 1e-7 mm, by 3e-6 at 1e-5, and by 0.02 the points 0.01 outside are placed in.
        let all = cases(1);
        let drawn: Vec<&Case> = all
            .iter()
            .filter(|c| c.family == "boundary-points")
            .collect();
        assert!(!drawn.is_empty());
        for c in drawn {
            assert_eq!(c.exact.across.len(), c.exact.sides.len(), "{}", c.id);
            for (by, want) in [(5e-8, "1e-7"), (3e-6, "1e-5"), (0.02, "fail")] {
                let v = run_sides(&mut Grown { by }, c);
                let b41 = &v["checks"][0];
                assert_eq!(b41["tier"], want, "{} grown by {by}: {v}", c.id);
            }
        }
    }

    /// A kernel whose every solid has the one volume and area given, which reads any file, or
    /// refuses every file, and whose checker reports what it is given.
    struct Reads {
        volume: f64,
        area: f64,
        refuses: bool,
        issues: Vec<String>,
    }

    impl Kernel for Reads {
        type Solid = ();
        fn supports(&self) -> Vec<String> {
            brep_protocol::FUNCTIONS
                .iter()
                .map(|&f| f.to_string())
                .collect()
        }
        fn name(&self) -> String {
            "reads".into()
        }
        fn version(&self) -> String {
            "0".into()
        }
        fn tolerance(&self) -> f64 {
            TOLERANCE
        }
        fn make(&mut self, _p: &Primitive) -> Result<(), Refusal> {
            Ok(())
        }
        fn union(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn intersection(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn difference(&mut self, _a: &(), _b: &()) -> Result<(), Refusal> {
            Ok(())
        }
        fn volume(&mut self, _s: &()) -> Result<f64, Refusal> {
            Ok(self.volume)
        }
        fn area(&mut self, _s: &()) -> Result<f64, Refusal> {
            Ok(self.area)
        }
        fn check(&mut self, _s: &()) -> Result<Vec<String>, Refusal> {
            Ok(self.issues.clone())
        }
        fn read_step(&mut self, _text: &str) -> Result<(), Refusal> {
            if self.refuses {
                return Err(Refusal::invalid("the file names a part it does not hold"));
            }
            Ok(())
        }
    }

    #[test]
    fn a_file_whose_void_lies_outside_its_shell_is_refused_or_found_invalid() {
        // Its shells bound no solid: a reading as the box, valid, with the box's measures fails.
        let c = cases(1)
            .into_iter()
            .find(|c| c.family == "fixture-void-outside")
            .unwrap();
        let run = |refuses: bool, issues: &[&str]| {
            let mut k = Reads {
                volume: 6000.0,
                area: 2200.0,
                refuses,
                issues: issues.iter().map(|s| s.to_string()).collect(),
            };
            run_case(&mut k, &c, None)["outcome"].clone()
        };
        assert_eq!(run(true, &[]), "pass");
        assert_eq!(run(false, &["a void outside its shell"]), "pass");
        assert_eq!(run(false, &[]), "fail");
    }

    #[test]
    fn a_fixture_is_read_and_judged_by_its_own_closed_forms_or_refused() {
        use crate::generate::{Fixture, ReadAs};
        let mut c = cases(1)
            .into_iter()
            .find(|c| c.family == "step-corpus")
            .unwrap();
        c.exact.fixture = Some(Fixture {
            name: "made-up.stp",
            text: "ISO-10303-21;",
            read: ReadAs::Solid,
            volume: 2600.0,
            area: 1322.0,
            betti: None,
            feature: None,
        });
        let kernel = |volume: f64, refuses: bool, issues: &[&str]| Reads {
            volume,
            area: 1322.0,
            refuses,
            issues: issues.iter().map(|s| s.to_string()).collect(),
        };
        let run = |c: &Case, mut k: Reads| run_case(&mut k, c, None);
        let v = run(&c, kernel(2600.0, false, &[]));
        assert_eq!(v["outcome"], "pass", "{v}");
        assert_eq!(v["checks"][0]["clause"], "B22");
        assert_eq!(run(&c, kernel(2601.0, false, &[]))["outcome"], "fail");
        assert_eq!(run(&c, kernel(2600.0, true, &[]))["outcome"], "refused");
        for (how, refuses, issues, outcome) in [
            (ReadAs::Refused, true, &[][..], "pass"),
            (ReadAs::Refused, false, &[], "fail"),
            (ReadAs::Flagged, true, &[], "pass"),
            (
                ReadAs::Flagged,
                false,
                &["a void outside its shell"],
                "pass",
            ),
            (ReadAs::Flagged, false, &[], "fail"),
            (ReadAs::HeldOrRefused, true, &[], "pass"),
            (ReadAs::HeldOrRefused, false, &[], "pass"),
            (
                ReadAs::HeldOrRefused,
                false,
                &["a void outside its shell"],
                "pass",
            ),
        ] {
            c.exact.fixture.as_mut().unwrap().read = how;
            let v = run(&c, kernel(2600.0, refuses, issues));
            assert_eq!(v["outcome"], outcome, "{how:?} {refuses} {v}");
            let clause = if how == ReadAs::HeldOrRefused && !refuses && issues.is_empty() {
                "B22"
            } else {
                "B18"
            };
            assert_eq!(v["checks"][0]["clause"], clause);
        }
    }

    /// A cylinder's boundary is its side and both caps: the section through its axis runs along
    /// each cap's diameter, so a point there lies on the boundary. Against the distances by hand:
    /// the centre is min(r, h/2) from it, a point past the rim's corner is the hypotenuse to it.
    #[test]
    fn a_cylinder_s_boundary_holds_its_caps() {
        let p = Primitive::Cylinder {
            frame: crate::model::Frame::at([1.0, 2.0, 3.0]),
            radius: 5.0,
            height: 10.0,
        };
        let at = |l: Vec3| [l[0] + 1.0, l[1] + 2.0, l[2] + 3.0];
        let near = |a: f64, b: f64| (a - b).abs() < 1e-12;
        for (l, want) in [
            ([0.0, 0.0, 0.0], 0.0),
            ([2.5, 0.0, 10.0], 0.0),
            ([0.0, -5.0, 4.0], 0.0),
            ([0.0, 0.0, 5.0], 5.0),
            ([0.0, 4.0, 5.0], 1.0),
            ([0.0, 0.0, 0.5], 0.5),
            ([8.0, 0.0, 14.0], 5.0),
            ([0.0, 7.0, 5.0], 2.0),
        ] {
            let got = boundary_gap(&p, at(l));
            assert!(near(got, want), "{l:?}: {got} against {want}");
        }
    }
}
