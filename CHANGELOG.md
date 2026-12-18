# Changelog

Every release of the suite, newest first. [doc/versioning.md](doc/versioning.md) says what each
number promises and what an entry records.

## 3.1.0 (2026-12-17)

The default seed draws 5,184 cases before NIST, up from 5,136. Totals differ from 3.0.2.
Rerun the tests named below: in particular, a mitered corner that failed on 3.0.2 can now
pass, and a swept corner that passed can now fail.

### Scoring

Contract 3.1.0. Where two fillets of one convexity meet across a sharp edge of the other,
the default is a miter: the fillets run on and trim each other along a crease (#224). This
affects nine tests under `fillets/`: `l-prism-convex-edges`, `after-a-union`,
`sharp-chain-mixed-corners`, `pocket-rim-over-corner-rounds`, `two-calls-at-a-sharp-corner`,
`slight-chain-kinks`, `spline-walls-at-a-sharp-corner`, `pocket-floor-loop` and `posts-on-a-ball`.
The refusal cases for hole rims in a ball now draw radii past the winding limit.

The rules for `offset_faces` and `move_faces` say how a moved face trims a face it reaches:
moving an end into a hole opens a notch, and moving it past the hole removes the hole (#227).

### Tests added

- Seven tests add 44 cases where an operation reaches partway into an existing feature (#222):
  `fillets/across-part-of-a-holes-mouth`, `chamfers/across-part-of-a-holes-mouth`,
  `modify/move-a-face-into-a-hole`, `modify/move-a-flat-on-a-curved-neighbour`,
  `modify/shell-round-an-inside-corner`, `booleans/coincident/post-in-a-corner-round` and
  `booleans/coincident/bore-cut-again`.
- `chamfers/convexity-flips-along-an-edge` adds four cases. The bevel keeps its setbacks as
  it changes from removing material to adding it. `fillets/convexity-flips-along-an-edge`
  now draws four different saddles instead of four picks on one saddle. Both tests pick the
  edge separately on each side of the change and check both results against the same solid,
  including points bracketing the blend near the change (#229).

### Tests fixed

- `fillets/analytic-pairs-off-axis`: the round on the blind cone in a bar reached beyond the
  cone's floor. R0.3 keeps both the contacts and the sampled section on the supported side of
  the floor, so a kernel need not extend the cone to build the round (#225).
- `fillets/down-the-crease-of-two-earlier-rounds`: the wider concave cases subtracted the
  rounded box from a block already missing the unrounded box. The Q4 and Q5 reference volumes
  rise by 4,000 mm³ (#226).

### Reporting

The 16 unblended cases in `fillets/posts-on-a-ball` move to `booleans/overlap/post-on-a-ball`
with the same ids and verdicts (#228). The fillet views for the change of convexity show both
picks and draw the shallow arcs to a finer chord tolerance (#229).

## 3.0.2 (2026-12-13)

Verdicts and scores on 3.0.1 stand, except on the two tests whose refusal the contract no longer
requires, and on the five tests below: one whose truth no longer depends on which worker ran a case,
one whose expected contacts now follow from the contract, one where two rounds' expected volumes
were 6e-3 high, one whose hidden lines missed a change of visibility at a seam, and one that drew
slots its closed form does not describe. Contract 3.0.2 says where `fillet_variable`'s ball stands,
that a round wider than the earlier ones its chain runs on to is built, and corrects a rule's
wording. A case page shows more of what a kernel did, and a pass by refusal records how long the
refused call took.

### Scoring

Contract 3.0.2. [api.md](doc/api.md#fillet_variable) now says where `fillet_variable`'s ball
stands: the ball whose radius a chain point sets has its centre in the plane square to the chain at
that point. Before, the contract fixed the radius along the chain and where each ball touches the
faces, but not which ball a chain point sets, so a variable round on curved faces had no one place
to meet them.

[api.md](doc/api.md#fillet) now decides whether a fillet's ball fits on the named edges alone: a
chain that runs on, at a larger radius, along or across earlier smaller fillets fits, and an edge it
only runs on to never makes the ball too large. Where it runs on along an edge no ball of its radius
can follow, the path of centres ends at the last ball that fits, and the corner is open within the
existing limits about it. Two cases were required refusals on that row and are now sound cases that
must be built, with new family names and ids (#217):

- `fillets/down-the-crease-of-two-earlier-rounds`: `fillet-down-the-crease-too-big` is now
  `fillet-down-the-crease-wider`, the upright's round a hair over the two top rounds' radius or 1.1
  to 1.25 times it, in a box and a room.
- `fillets/crowned-bar-on-a-hub`: `fillet-crowned-bar-side-rounds-too-big` is now
  `fillet-crowned-bar-side-rounds-wider`, the side rounds a hair over the end's or 1.1 to 1.4 times
  it.

A kernel that refused them scored a pass on 3.0.1 and now fails; one that built a result within the
limits failed and now passes.

Rule 2 of [What an adapter may do](doc/contract.md#what-an-adapter-may-do) now says
that where a point lies on several edges that run one along another, they are one edge of the solid:
the adapter passes the nearest, and the kernel answers. Its exception for a point on several faces
does not reach them. This restates what rule 2 already required, so no check and no case changes;
an adapter that refused `*/edge-where-the-solid-touches-itself` itself scored a refusal its kernel
never made.

### Tests fixed

- `constructions/spline-prism-of-degree-one-and-two`: the oracle kept a spline's pieces by its
  control points alone, though its degree and knots shape them too. The family draws profiles with
  the same control points over other knots, so on one worker thread a later profile could be judged
  by an earlier one's pieces. B9 of `spline-prisms-low-degree-f9e46b17` then failed now and then
  under load, on three points within 1 µm of a side. The oracle now matches each kept spline on the
  whole spline, and each kept sweep along a path on its profile too. The verdict there no longer
  depends on the run; a kernel that answered the exact polygon test now passes on every run.
- `fillets/dies-out-where-its-faces-touch`: the variable round's Q6 contacts stood each ball at the
  same angle about the cylinder as the edge point setting its radius, a pairing these two cylinders
  allow and the contract did not ask. A ball standing abreast of its chain point, as the contract
  now says, met the faces up to 0.07 mm from them and failed Q6. The contacts now follow from that
  rule, still in closed form. The constant-radius cases, the limits and the volume bounds are
  unchanged, and case ids are kept.
- `fillets/analytic-pairs-off-axis`: each round's section was cut off 3 times its radius from the
  ball's centre, in its volume and in its truth, but off curved faces the region a round takes can
  reach farther. The bore through the ball reaches 3.17 times, and its expected volume was 6.2e-3
  high (`fillet-analytic-pairs-off-axis-ef76a5477a77f65a`, 3668.809553, now 3668.803370); the cone
  bored into the bar reaches 4.06 times, and was 6.3e-3 high
  (`fillet-analytic-pairs-off-axis-17cb8f6279510014`, 5922.471155, now 5922.477442). Each round now
  reaches a quarter past its farthest point, found case by case. Results move from failed to passed
  for a kernel that built either round exactly; case ids are kept (#205).
- `queries/hidden-lines-of-a-drilled-box`: the reference drawing sampled each curve's visibility at
  the middles of 512 steps, so a change within half a step of a curve's end was lost. On one drilled
  box the bottom rim turns visible through the bore just before its seam, and the stretch from there
  to the seam was drawn hidden: seen and hidden lengths were 0.005 off. Each curve is now also
  sampled just inside each end. That case's drawing changes, and so its id
  (`projections-dffe236fa9e46f7a` is now `projections-6197805224e36d63`); the family's other cases
  keep theirs (#206).
- `fillets/pocket-floor-loop`: the sharp pocket's slot could stand closer to a pocket corner than
  the round, leaving a stub shorter than its radius, or, where the slot's floor edges were named
  too, be narrower than the ball, so that the closed form counted the two slot fills' overlap
  twice. Such a slot is no longer cut, and the loop is closed instead. Four cases change, and so
  their ids: `fillet-pocket-floor-loop-sharp-92a06710e61523ea` is now `…-0f239fdbcb4b6d76`,
  `…-303e443e0910dd6d` is now `…-72d88732f0f6d68d`, `…-fcc0fe8cda785132` is now
  `…-c3532ac02c034fae`, and `…-78dc6e14a57c47c6` is now `…-4d2c784fc102022d`; the family's other
  cases keep theirs (#208).

### Reporting

- A feature case on a round base whose result moved when the base was turned about its own axis
  (B43) shows each result on the turned base, as a `derived` view: `after, turned by the golden
  angle` and `after, turned to bring the seam beside the edge`.
- `fillets/pocket-floor-loop`'s cases open looking from 85° above, not 29°, so the near wall no
  longer hides the rounds on the pocket's floor.
- `ASSET_GENERATOR` is 11, as the GLB files hold these views (#209).
- Where a kernel drew nothing for a case, the flat report's `exports` carries why: up to four of
  the case's export errors, each cut to 300 characters. The case page says it beside "has no
  drawing", where another kernel's drawing stands in, and in the kernel list (#213).

### Timing

- A pass by refusal keeps the refused call in its `ops`, with its `ms`, wherever the refusal comes
  from: a boolean's operand, an act, a STEP read, a sewing or a loft. Its `time_ms` is that call's
  time, where it was 0, and the text report's timing table gains `make a` and `make a, b` rows. The
  time counts toward no speed, so no kernel time or test median moves (#207).

## 3.0.1 (2026-12-10)

Results on 3.0.0 stand except on the tests named below. Contract 3.0.1 settles four inputs that the
review of the 3.0.0 results found judged wrongly; small results are now held to their own size;
mixed tests are split, which adds 22 tests and 32 cases (5136 in all); and 135 tests draw new cases.
A pass by refusal is no longer a precision tier and no longer counts in a kernel's time, so kernel
times do not compare with 3.0.0's.

### Contract

Contract 3.0.1. [api.md](doc/api.md) changes what a kernel must do with four inputs:

- **A fillet or chamfer on the edge where a solid touches itself** must be refused. Four faces meet
  there and no two are the edge's. Before, a refusal or any valid solid passed, so the solid
  returned unchanged did. `chamfers/edge-where-the-solid-touches-itself` and
  `fillets/edge-where-the-solid-touches-itself`: a build on the shared edge now fails.
- **A chamfer distance wider than a face it cuts** must be refused. A cut whose line leaves its face
  along only part of the edge may still be refused, or cut as if the face ran on.
  `chamfers/distance-running-off-its-faces`, `chamfers/two-distance-cut-running-off-a-face` and
  `chamfers/one-of-several-distances-running-off-its-faces`: a build now fails.
- **A solid that touches itself is not at a limit.** A profile whose loops touch at isolated points,
  a profile touching the axis it turns about, and a torus whose ring is as wide as its tube are
  built. `constructions/curved-profile-touching-itself`, `constructions/horn-torus-by-revolve` and
  `constructions/revolve-tangent-to-axis`: a refusal there is scored refused, no longer a pass.
- **A round run on across an earlier, narrower round** fits: its chain turns there more tightly than
  the ball, and the corner is open within limits. `fillets/two-calls-at-a-sharp-corner`: the cases
  whose second round is wider than the first are judged as `fillets/crossing-an-earlier-round` is,
  sound, with a refusal passing only at the hair within `10·ε`. They were required refusals, which
  every kernel failed. New case ids.

[contract.md](doc/contract.md)'s B18 gives the margin of a required refusal as `10·ε` measured in
the geometry, as api.md does, in place of `100·ε`.

### Tests fixed

- `booleans/degenerate/conic-meridian-cut-near-its-pole`: an empty intersection passed. The tip 1e-2
  and 1e-4 high is held to its own size, as one piece, with points inside it and at its apex.
  Results move down only for a kernel that drops the tip.
- `booleans/degenerate/rod-crossing-a-wider-rod-touching-it-inside`: the outer twins at ±1e-6 lay
  within `10·ε` of touching. They are now ±1e-5, where one lens with a point inside it, or nothing,
  is required. New case ids.
- `booleans/tolerance/box-a-hair-past-a-cylinder-top`: a dropped strip went unseen. B41 asks points
  on the strip from 2·ε wide.
- `booleans/spheroids`, `booleans/tolerance/spheres-overlapping-by-a-hair`,
  `booleans/tolerance/sphere-shaved-by-a-hair`, `booleans/tolerance/coaxial-cylinders-a-hair-apart`,
  `booleans/tolerance/box-faces-a-hair-apart`, `booleans/tolerance/thin-walls`,
  `booleans/tolerance/crossing-cylinders-overlapping-by-a-hair`,
  `booleans/degenerate/cylinder-shaved-at-its-seam`, `booleans/touching/sphere-in-a-cylinder`,
  `booleans/touching/torus-around-a-cylinder` and `booleans/overlap/ball-and-rod-off-axis`: a result
  or part more than `40·ε` thick but under the operands' bounds could be dropped. Points midway
  through it, and its pieces where known, are now asked. Results move down only for a kernel that
  drops it.
- `booleans/tolerance/key-in-its-own-pocket` could not fail on its sliver. The two-slab variant is
  dropped, and moves of `20·ε` and `500·ε`, past the band, are asked by points of the sliver and at
  `500·ε` by its own volume bound. New case ids.
- `constructions/loft-through-sections-with-holes`: Q3 expected no tunnel. It expects one per hole,
  so results move up.
- `constructions/loft-through-sections-with-holes`,
  `constructions/loft-through-ellipses-and-rounded-rectangles`,
  `constructions/smooth-loft-through-sections` and
  `constructions/smooth-loft-through-equal-sections`: each built loft is cut with a box and held to
  B3, B4, B12, B17 and B20. Results can move down.
- `fillets/down-the-crease-of-two-earlier-rounds`: the second round 2e-6 under `r` lies outside the
  `10·ε` margin and must be built; a refusal there no longer passes.
- `fillets/rides-a-rim-along-its-edge`: the ledge a millionth of `r` short, 1.5e-6 to 3e-6, must be
  built.
- `fillets/corner-radius-equals-round`, `fillets/rim-blend-takes-the-whole-end` and
  `fillets/rib-radius-just-under-half-width`: a hair is at the limit only within `10·ε`.
- `fillets/elliptic-and-spline-rims`: the chamfer hair under `b²/a` is at the limit within `10·ε`,
  so a refusal there passes.
- `fillets/crowned-bar-on-a-hub`: the required refusal 8e-7 over lay within the margin. It is now
  8e-6 over. New case ids.
- `chamfers/eave-askew-over-a-rounded-rim` draws only the two houses whose wall stands clear of the
  rim, so a refusal no longer passes there. New case ids.
- `queries/interference-inside-the-box-but-clear` never called `interference`. It does now, held by
  B27 to the intersection's closed form and the distance, and its oversize pin shares a volume past
  the operands' bound. New case ids.
- Seventeen `fillets/` tests drew chamfers in some cases, and
  `chamfers/edge-ending-at-an-inner-corner` drew fillets. Each is now a fillet test and a chamfer
  test of the same name. A kernel's fillet and chamfer scores move apart.
- `fillets/rides-a-hole-rim` held its mirror, a solid rod through the wall: those cases are
  `fillets/rides-a-rod-root`. `queries/section-in-a-face` held a cylinder cut through its axis: that
  case is `queries/section-through-a-cylinders-axis`.
- `step/blend-a-read-solid`'s plain read is in `step/read-each-kind-of-spline-surface`, its id kept.
- Small tests drew their kinds at random, so a kind could go missing. Every family whose choice of
  kind could leave one out now takes its kinds in turn, case by case, and draws only sizes and
  placement at random.

Renamed, with case ids and verdicts kept: `constructions/rejects-sweep-tighter-than-its-profile` is
`constructions/sweep-round-a-bend-at-its-limit`, and `fillets/runs-on-past-a-narrow-chamfer` is
`fillets/ends-against-a-narrow-corner-chamfer`.

New tests, from the splits above:

- `constructions/`: `sweep-round-a-bend-at-its-limit`.
- `fillets/`: `edge-ending-at-an-inner-corner`, `ends-against-a-narrow-corner-chamfer`,
  `rides-a-rod-root`.
- `chamfers/`: `across-a-repeated-knot`, `analytic-pairs-off-axis`,
  `curved-slab-top-with-boss-and-hole`, `edge-of-a-slab-top`, `elliptic-and-spline-rims`,
  `ends-on-a-spline-face`, `hole-rims-after-a-cut`, `knife-edge-at-zero-degrees`,
  `loft-and-sweep-caps`, `posts-on-a-ball`, `removes-a-hole-in-its-wedge`,
  `rim-blend-takes-the-whole-end`, `spline-against-spline`, `spline-walls-at-a-sharp-corner`,
  `surface-pair-matrix`, `turned-rim-on-a-sphere-spheroid-or-torus`, `turned-spline-rim`.
- `queries/`: `section-through-a-cylinders-axis`.

Tests whose case ids change, so that their results on 3.0.0 do not compare case by case:

- `booleans/`: `degenerate/cone-cut-through-its-apex`,
  `degenerate/conic-meridian-cut-near-its-pole`, `degenerate/cylinder-cut-along-its-seam`,
  `degenerate/cylinder-shaved-at-its-seam`,
  `degenerate/rod-crossing-a-wider-rod-touching-it-inside`, `degenerate/rod-through-a-cone-apex`,
  `degenerate/rod-through-sphere-poles`, `degenerate/sphere-cut-along-its-seam`,
  `degenerate/sphere-cut-beside-or-through-a-pole`, `degenerate/torus-cut-across-its-seam`,
  `degenerate/torus-cut-along-its-seam`, `degenerate/torus-cut-parallel-to-its-axis`,
  `overlap/ball-and-rod-off-axis`, `overlap/cones-sharing-an-apex`,
  `patterns/hole-grid-one-at-a-time`, `scale/far-from-origin-boxes`,
  `scale/far-from-origin-cone-and-cylinder`, `scale/far-from-origin-crossing-cylinders`,
  `scale/far-from-origin-equal-cylinders`, `scale/far-from-origin-spheres`, `spheroids`,
  `tolerance/box-a-hair-past-a-cylinder-top`,
  `tolerance/crossing-rods-whose-radii-differ-by-a-hair`,
  `tolerance/hole-a-hair-from-breaking-through`, `tolerance/key-in-its-own-pocket`,
  `tolerance/shaft-a-hair-off-its-bore-axis`, `touching/ball-in-a-ring-tube-along-a-meridian`,
  `touching/void-touching-the-skin`.
- `constructions/`: `cone`, `loft-through-ellipses-and-rounded-rectangles`,
  `loft-through-sections-with-holes`, `parabola-and-hyperbola-profiles`,
  `rejects-cone-with-no-radius`, `rejects-hole-outside-profile`, `rejects-revolve-across-its-axis`,
  `rejects-screw-whose-turns-collide`, `rejects-self-crossing-curved-profile`,
  `rejects-self-crossing-profile`, `rejects-size-below-zero`, `rejects-size-of-zero`,
  `rejects-torus-tube-across-its-axis`, `revolve-tangent-to-axis`,
  `spline-prism-of-degree-one-and-two`, `sweep-heavily-twisted`.
- `fillets/`: `across-a-repeated-knot`, `analytic-pairs-off-axis`, `corner-radius-equals-round`,
  `crowned-bar-on-a-hub`, `curved-slab-top-with-boss-and-hole`, `dies-out-where-its-faces-touch`,
  `down-the-crease-of-two-earlier-rounds`, `eave-askew-over-a-rounded-rim`, `edge-of-a-slab-top`,
  `edge-turning-convex-to-concave-on-one-line`, `edge-where-the-solid-touches-itself`,
  `elliptic-and-spline-rims`, `ends-on-a-spline-face`, `every-edge-of-a-convex-polyhedron`,
  `every-edge-of-a-curved-solid`, `foot-across-a-flat-onto-a-deck`, `foot-through-a-valley-round`,
  `hole-rims-after-a-cut`, `knife-edge-at-zero-degrees`, `leaning-cylinder-foot`,
  `loft-and-sweep-caps`, `onto-an-earlier-round/prism`, `onto-an-earlier-round/turned`,
  `pipe-tee-junction`, `plate-all-edges-at-half-thickness`, `pocket-floor-loop`,
  `pocket-rim-over-corner-rounds`, `post-hole-in-a-leaning-wall`, `post-sunk-into-a-leaning-wall`,
  `posts-on-a-ball`, `rejects-one-of-several-radii-too-big`,
  `rejects-variable-radius-ball-that-cannot-fit`, `removes-a-hole-in-its-wedge`, `rides-a-hole-rim`,
  `rides-a-rim-along-its-edge`, `rim-after-a-concave-round`, `rim-blend-takes-the-whole-end`,
  `rim-of-a-bore-across-a-tangent-edge`, `sharp-chain-mixed-corners`, `slight-chain-kinks`,
  `sloped-rims`, `spline-against-spline`, `spline-walls-at-a-sharp-corner`, `surface-pair-matrix`,
  `turned-rim-on-a-sphere-spheroid-or-torus`, `turned-spline-rim`, `two-calls-at-a-sharp-corner`,
  `variable-radius-along-an-arc`, `variable-radius-on-a-closed-chain`.
- `chamfers/`: `beside-a-fillet-at-a-sharp-corner`, `distances-on-curved-faces`,
  `eave-askew-over-a-rounded-rim`, `edge-ending-at-an-inner-corner`,
  `edge-where-the-solid-touches-itself`, `one-of-several-distances-running-off-its-faces`,
  `pipe-tee-junction`, `top-loop-of-a-rounded-prism`, `two-distance-cut-running-off-a-face`.
- `modify/`: `delete-faces-closing-past-their-edges`, `offset-convex-polyhedron`,
  `offset-faces-past-a-closing`, `rejects-face-pushed-through-the-part`,
  `rejects-step-raised-past-the-one-above`, `shell-open-at-two-faces`,
  `shrink-convex-polyhedron-face-closes`, `thicken-bores-and-faces-sharing-an-edge`.
- `queries/`: `curvature-in-holes`, `curvature-on-box-faces`, `curvature-on-cones`,
  `curvature-on-cylinders`, `curvature-on-spheres`, `curvature-on-tori`, `display-of-a-box`,
  `display-of-a-cone`, `display-of-a-cylinder`, `display-of-a-drilled-box`,
  `display-of-a-filleted-box`, `display-of-a-sphere`, `display-of-a-split-box`,
  `distance-across-a-clearance-and-skew-rods`, `hidden-lines-of-a-box`,
  `hidden-lines-of-a-box-behind-a-box`, `hidden-lines-of-a-cylinder`,
  `hidden-lines-of-a-drilled-box`, `hidden-lines-of-a-sphere`,
  `interference-inside-the-box-but-clear`, `normals-and-creases`, `section-in-a-face`,
  `section-near-a-crest-or-touching`.
- `step/`: `blend-a-read-solid`, `read-each-kind-of-spline-surface`.

### Reporting

- A pass by refusal has its own result, `refused-as-required` or `refused-as-allowed`, in place of
  the tier `1e-7`. It still counts in the pass rate, so no pass rate moves.
- A case's reason names B1 first, then the first failed check of the worst tier. It named the last.
- A scan (Q11 to Q13) that a kernel cannot be asked, as one with no `raycast`, is recorded as not
  run, with why, and the case page lists it.
- The results file and flat report carry each failed check's misplaced points and wrong normals, up
  to 32, and a case's request, `at_limit` and section plane. The case page marks them, says what a
  case asks and what the kernel did, draws a refused input as a ghost, draws only what the kernel
  made, shows the results a failed check built again, and marks open, overused and folded edges.
  `ASSET_GENERATOR` is 10.

### Timing

- A kernel's time and a test's median leave out passes by refusal, which ran nothing. 3.0.0 counted
  them at the 1 µs floor, so its kernel times were low by about a third and do not compare.

## 3.0.0 (2026-12-09)

Results on 2.0.2 do not compare with results on 3.0.0: the scoring changes, 121 tests are added, and
a kernel's time is a different statistic. Every case that 2.0.2 ran keeps its id.

### Scoring

- Contract 3.0.0. [api.md](doc/api.md) settles what several functions must give where it was open or
  loose, and the tests judge those results:
  - `fillet`'s corners are a rule: a round ending at one named edge runs on and is cut by the face
    at its end; rounds of one convexity roll round a sharp edge of the other and are trimmed against
    one of the same convexity.
  - The ball rides the edge where a face it touches ends, where it can reach that edge from its own
    side; otherwise the round runs straight on and is cut. The fit rule allows this, and says when a
    ball does not fit beside a narrow face.
  - A blend's chain runs on through a vertex where the next edge leaves within `chain_angle` (5°) of
    the direction the last edge arrived, with the same convexity.
  - `fillet_g2` off planes, chamfers off planes and turned circles, `loft_through` with holes,
    `thicken`, `shell`, `offset_faces`, `section`, `normal`, `raycast`, `transform` and solids that
    touch themselves are stated where they were open.
  - Each convention on which kernels differ is named as a setting where its default is stated. Every
    kernel is scored at the defaults.
- A refusal is required only where a function's construction breaks. A limit is a band: an input
  within `10·ε` of it may be built or refused, and a build there is judged against the shape as sent
  or at the limit, whichever it meets at the tighter tier.
- New clauses B43 (a round base gives the same result wherever its seam lies), B44 (the same act on
  a solid made afresh gives the same result, to the bit) and B45 (edges apart, blended one at a time
  or in another order, give the one call's solid).
- Normals (B30, B31, Q6) and principal curvatures (B37) are judged at every tier, at 10 rad, and 10
  relative, per mm of the tolerance. At 1e-7 mm the bounds are as before; a value a little off now
  counts at a looser tier instead of failing.
- A point of the exact boundary (B41) holds at a tier when the kernel calls it on, or calls the
  points that far to either side in and out. Feature results ask B41 at up to 64 points of their
  exact boundary.
- A sample point within `10·ε` of the exact boundary is excused in B9, B15, B22, B25, B32, B34 and
  B36, since `classify` may call it on.
- B15 also asks at 4096 points about a blend, where a uniform sample rarely falls.
- Ten blend tests that checked only volume now check an exact area too.

### Tests added

121 tests and 1557 cases, 5104 cases in all:

| Directory        | Tests | Cases |
| ---------------- | ----: | ----: |
| `fillets/`       |    56 |   865 |
| `booleans/`      |    18 |   215 |
| `modify/`        |    13 |   212 |
| `constructions/` |    12 |   141 |
| `chamfers/`      |     8 |    69 |
| `queries/`       |     5 |    39 |
| `step/`          |     9 |    16 |

The blend tests take a ball onto, across and down earlier rounds, ride rims over curved and bowed
faces, end rounds where their faces touch, cut across a spline's repeated knot, run rounds and
chamfers on past slight kinks and stop them at real corners, and require a second round wider than
the one it runs across to be refused.

Six refusal tests are replaced so that every input the suite must see refused lies `100·ε` or more
past its limit: `chamfers/rejects-distance-of-zero-or-less`,
`chamfers/rejects-distance-too-big-for-its-faces`,
`chamfers/rejects-one-of-several-distances-too-big`,
`chamfers/rejects-two-distance-cut-deeper-than-a-face`, `fillets/rejects-radius-of-zero-or-less` and
`modify/rejects-shell-as-thick-as-the-part`.

### Timing

- A kernel's time is the geometric mean of the times of its cases that pass at 1e-7, each counted as
  at least 1 µs, in place of their median: a few slow cases no longer hide the rest, and every case
  weighs the same. The flat report's summary gives it as `time_geomean_ms`, beside `time_median_ms`.
  A test's time stays the median of its cases. The site shows reports from earlier versions with
  their median.
- The runner sends each request to the adapter in one write. It wrote the request into the adapter's
  unbuffered input pipe as it formatted it, a system call for each number, comma and bracket, inside
  the call's timed span. A call carrying thousands of points spent most of its time there: B9's
  classification of 4096 points took about 50 ms where the kernel's answer took under 1 ms. Every
  case is timed lower, most of all those that send many points.

### Reporting

- A crash is drawn apart from a failure, on the site and on the report page: its own mark, its own
  band and key, and its own list of cases.
- The report page ranks kernels by pass rate at 1e-7, then by time, then by name, as the site does,
  and gives each kernel's time on its card. A case's time there leaves out the STEP round trip, as
  the contract says.

## 2.0.2 (2026-11-25)

Verdicts and scores on 2.0.1 stand, except on the three tests below, where a case can only move from
failed to passed.

### Tests fixed

- `queries/hidden-lines-of-a-cylinder`, `queries/hidden-lines-of-a-drilled-box` and
  `queries/hidden-lines-of-a-sphere`: B38 could measure a drawing's vertex just short of a whole
  circle's seam by its distance round the circle to the seam, about `r·2π·(1 − t)`, instead of 0. An
  exact drawing with a vertex there failed. The search for the nearest point now runs across the
  seam. Results move from failed to passed only.

## 2.0.1 (2026-11-22)

Verdicts and scores on 2.0.0 stand. Case times do not compare with 2.0.0's.

### Timing

- A case's `time_ms` leaves out the B17 round trip through STEP, which only kernels that read and
  write STEP run, so every kernel is timed on the same work; its time is the case's new `step_ms`,
  null where none ran. The site shows the median of `step_ms` beside the median case time. No
  verdict changes.

### Reporting

- With `--bench DIR --run ID`, the flat report records the Benchmark workflow's run (`run.id`),
  whether the pass ran every test (`run.complete`), the suite's and the adapter's commits, and the
  machine (`environment.machine`). Without the options these fields are null or absent. No verdict
  changes.

## 2.0.0 (2026-11-22)

Results on 1.0.0 do not compare with results on 2.0.0: every case has a new id, and two checks score
a refused blend differently.

### Protocol

- Protocol 1.1.0. [`display`](doc/api.md#display) gains four fields: `edge_faces`, the faces each
  edge bounds; `edge_turns`, the least and greatest signed angle between those faces' normals along
  it; `edge_split`, which flags an edge between two faces on one surface; and `seams`, a list of
  their own. Split edges, left out before, now come in `edges`, flagged. Adapters written to 1.0.0
  run on this release, and a client reads the fields they omit as not known.
- The Rust crate's `Display` holds its edges as `DisplayEdge` and has `seams`. The C++ binding's
  `Display` changes the same way, which makes that binding 2.0.0.
- [`display`](doc/api.md#display) now says what a vertex's normal is where the surface has no one
  normal, as at a cone's apex: each triangle that meets there has its own vertex there, with a
  normal that the surface has along that triangle. It also says that `edges` holds every edge
  between two faces, including an edge where two faces meet smoothly, and it leaves to the viewer
  which of them count as creases.
- [`shell`](doc/api.md#shell) is defined by faces moved inward instead of by distance to the
  boundary. A wall ends flush with each opening, and the cavity is sharp inside each concave edge.

### Scoring

- Contract 2.0.0. B42 adds a cone to the solids it displays. A vertex at the cone's apex must have,
  in each triangle that uses it, one of the normals that the cone has across that triangle, to
  within 1e-3.
- B42 has a fourth check, of what each edge says: the faces it names, the turn between them against
  its closed form to within 1e-3, and the flag on an edge a split made. Each of these is judged only
  where the display gives it, and seams are not scored. A display that gives none of them, as from
  an adapter written to protocol 1.0.0, passes this check as not reported. B42 also displays a box
  with its upright edges rounded, where faces meet smoothly, and a box with one side in two faces.
- B31 and B39 no longer run when the kernel refused the blend. Before, a kernel that offers `normal`
  or curvatures at probes got a failed case for a refused blend. Now the case is a refusal, as
  every other check of a blend case already scored it.
- Case ids changed for every case of the default seed. A case id now hashes its key rounded to nine
  significant digits, with any magnitude below a picometre as zero, and the generator uses the same
  maths on every platform. So the same seed draws the same cases and ids on every platform. The
  cases themselves are the same as before to within their last bits, and no verdict changes.

### Reporting

- The results file records when the run started (`started_unix`), how long it took (`wall_ms`) and
  the time limit of one call (`time_limit_ms`). Each case records its steps (`ops`) and whether a
  newly started kernel answered it (`cold`), so that its time includes that kernel's first calls.
  The flat report carries the same fields. No verdict changes.

### Tests added

- 3617 cases in 250 tests for the default seed: 130 cases in 12 tests more than 1.0.0.
- `queries/display-of-a-cone`, `queries/display-of-a-filleted-box` and
  `queries/display-of-a-split-box`: the cone, the rounded box and the box with a split side in B42.
- Edits against curved faces: `modify/delete-faces-of-turned-parts`,
  `modify/delete-faces-taking-material-away`, `modify/offset-boss-with-a-root-round`,
  `modify/offset-cone-to-its-apex`, `modify/offset-torus`, `modify/shell-ball-or-cone`,
  `modify/shell-frustum`, `modify/shell-l-prism-open-at-its-step` and `modify/shell-rounded-puck`.
- `step/read-nist`: one case for each of NIST's STEP files, with `--nist DIR`. These cases are not
  in the default seed, and the Benchmark workflow runs them by default.

### Tests fixed

- Every test with a blend whose kernel refused the blend, in B31 and B39, as **Scoring** says.
  Results move from failed to refused.

## 1.0.0 (2026-11-18)

The first public release, and the version every later entry is measured against.

### Protocol

- Protocol 1.0.0, as [doc/api.md](doc/api.md) defines it.

### Scoring

- Contract 1.0.0, as [doc/contract.md](doc/contract.md) defines it. A case passes when every check
  holds at the suite's tolerance of 1e-7 mm, and every case counts once in one total, whether it is
  exact, sound or a rejection.

### Tests added

- 3487 cases in 238 tests for the default seed, under `booleans/`, `constructions/`, `fillets/`,
  `chamfers/`, `modify/`, `queries/`, `step/` and `parts/`.
