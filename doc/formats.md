# Formats

This document describes the files a run writes and reads, and how cases are named.

## Tests and case ids

Every case belongs to a test. A test is named by a path: a directory for the feature it exercises
and a name for the situation, such as `booleans/touching/sphere-in-a-cone` or
`fillets/rejects-radius-past-half-width`. The top-level directories are `booleans`, `constructions`,
`fillets`, `chamfers`, `modify`, `queries`, `step` and `parts`. `parts` holds whole parts built step
by step, such as gears. Only `booleans` has a second level, which says how its two solids meet. A
test whose name starts with `rejects-` passes only when the kernel refuses its input, and it sits
with the feature it refuses.

Cases are drawn by families. A family is a generator, and it may feed several tests. A case id is
its family's name followed by a hash of what the family drew, for example
`box-box-1a2b3c4d5e6f7a8b`. An id is opaque: it names one case of one suite release, and nothing
outside the suite can work out an id from a case's parameters. The same seed draws the same cases on
every platform. A family that changes what it draws for a seed bumps its version, which gives its
cases new ids. A change that keeps the draws keeps the ids, and moving a case to another test
changes neither.

Where a family chooses among a few kinds, such as shapes, situations or listed sizes, and a random
draw could leave one out, it takes them in turn: its case k has kind k mod n, so that every kind is
drawn in proportion whatever the seed. Only the sizes and placement are drawn at random.

## Results

A results file is one JSON object per run. This is format 1, which the object gives as `format`.
Adding a field later does not change the number, so a reader ignores fields it does not know.
Removing a field, or changing a field's meaning, raises the number.

The run's fields:

| Field            | Value                                                                                |
| ---------------- | ------------------------------------------------------------------------------------ |
| `format`         | The version of this format, an integer                                               |
| `suite`          | The suite's release, numbered as [versioning.md](versioning.md) says                 |
| `contract`       | The version of [contract.md](contract.md) its checks implement                       |
| `tolerance`      | The suite's linear tolerance in mm, which every check is judged to                   |
| `kernel`         | `name`, `version`, declared `tolerance` and `configuration`, as `hello` gave them    |
| `adapter`        | On an official run (`--kernel`): the adapter's `repo` and the `commit` it ran        |
| `unsupported`    | The functions of the suite's protocol version that the kernel's `hello` leaves out   |
| `stand_ins`      | For each primitive the kernel has no constructor for, the function sent in its place |
| `environment`    | The machine's `os`, `arch` and `cores`, and the run's `threads`                      |
| `started_unix`   | When the run started, in seconds since 1970                                          |
| `unix`           | When the run ended, in seconds since 1970                                            |
| `wall_ms`        | How long the run took, from start to end, calibration included                       |
| `calibration_ms` | The time of the calibration workload on this kernel and machine                      |
| `time_limit_ms`  | The longest one call of the kernel may take before it is a timeout (`--timeout`)     |
| `cases`          | One object per case, in generation order                                             |

A kernel's `version` is a release number, or a digest of the source it was built from. The name
and the version each name a folder of the kernel's files on the CDN and a page of the site, so each
is letters, digits, `.`, `_` and `-` after a letter or digit, with no character a URL encodes:
`0.2.9`, not `0.2.9 (bb09c367)` or `0.2.9+bb09c367`. The suite refuses a `kernels.json` entry that
breaks this when it reads the file. `stand_ins` looks like `{"sphere": "revolve"}`, and [contract.md](contract.md) gives the solids sent.

A case's fields:

| Field        | Value                                                                                                                                                                                                         |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `id`         | The case's id                                                                                                                                                                                                 |
| `test`       | The path of the test it belongs to                                                                                                                                                                            |
| `family`     | The family that drew it                                                                                                                                                                                       |
| `kind`       | `exact`, `sound` or `rejection`: how it is judged, as [process.md](process.md) describes                                                                                                                      |
| `at_limit`   | On a case within `10·ε` of a limit, where a refusal passes: `formed`, a build judged by the closed forms                                                                                                      |
| `section`    | On a boolean case where one operand's box holds the other's: the plane its drawing is best cut at to show a void, as `origin` and `normal`                                                                    |
| `outcome`    | `pass`, `fail`, `unsupported`, `refused`, `timeout` or `crash`                                                                                                                                                |
| `result`     | The tier it passes at, `1e-7`, `1e-6`, `1e-5` or `1e-3`; for a pass by refusal, `refused-as-required` or `refused-as-allowed` ([below](#passes-by-refusal)); else its outcome                                 |
| `why`        | Where the result is no pass: the failed clause and its detail, B1 first, else the first of the loosest tier; or the error                                                                                     |
| `failure`    | Where a check failed: `geometry`, or `measurement` when every failed check weighed one                                                                                                                        |
| `over`       | On a failed case: its worst measure's error as a multiple of its bound                                                                                                                                        |
| `a`, `b`     | The operands, as [Operands](#operands) writes them                                                                                                                                                            |
| `feature`    | On a blend or an edit: the `act`, the `points` naming edges or faces, the `size`                                                                                                                              |
| `checks`     | The checks made, below                                                                                                                                                                                        |
| `ops`        | The steps run, below                                                                                                                                                                                          |
| `error`      | Where the case's own solids could not be made: the kernel's reason                                                                                                                                            |
| `interop`    | With `--peer`: whether the second kernel read this one's STEP file as the same solid                                                                                                                          |
| `time_ms`    | The sum of its steps' times, the B17 round trip through STEP left out                                                                                                                                         |
| `step_ms`    | The B17 round trip's time: the operation again, written as STEP and read back; null where none ran                                                                                                            |
| `cold`       | Whether the runner started a kernel for this case, so its time includes that kernel's first calls; absent where no kernel started. A worker the client replaces after a lost case is not marked               |
| `asset`      | The name of its shape files                                                                                                                                                                                   |
| `sound`      | `true` on a case judged as sound                                                                                                                                                                              |
| `asset_step` | `true` when the case has STEP files ([Assets](#assets))                                                                                                                                                       |
| `exports`    | With `--glb` or `--step`: the keys written as `glb` and `step`, what could not be drawn or written as `errors`, and as `skipped` a ghost the kernel could not cut or a refused case's input it would not make |

In a feature, `b` is the shape the act must give, and a draft also has its `pull`. A case that must
be refused passes only when it is refused.

A step is one entry of `ops`. Its fields:

| Field     | Value                                                                       |
| --------- | --------------------------------------------------------------------------- |
| `op`      | The step's label, for a reader: a function's name, or words such as `a ∪ b` |
| `outcome` | `done`, `refused`, `unsupported`, `timeout` or `crash`                      |
| `ms`      | Its time                                                                    |
| `error`   | Where it did not finish: for a refusal its kind, then the kernel's reason   |

A step may time several calls, such as a boolean and the measures taken of its result. `op` is
therefore a label and not always one function's name, and no reader should parse it. A step that
finished may also give what it found: the result's `volume`, `area`, `centroid` and checker
`issues`, a `distance`, or the number of `clashes` in an assembly. For `classify a ∩ b` it gives, as
`mismatched`, the number of sample points the kernel placed differently from the exact operands,
`excused`, how many more it placed differently within `10·ε` of their boundary, where either answer
is allowed ([contract.md](contract.md#clauses)), and the `first` few it placed wrongly, each with its
`point` and whether it is `inside`.

A check has a `clause`, whether it held as `ok`, the `tier` it holds at, and what it weighed and
counted:

- `measures`: each entry has a `measure` (`volume`, `area`, `distance`, `first moment` or
  `second moment`) in its `unit`, the `error`, and the `bound` the error had to stay within. Where
  the check compares two values, the entry also has the kernel's value as `got` and the expected
  value as `want`.
- `counts`: each entry has a `count` of something (`checker issues`, `sample points placed wrongly`,
  `pieces`, `closed curves`) and how many there were as `got`. It also has either the `most` there
  may be, or the number there must be as `want`.
- `detail`: a few words saying what the check was of, followed by a sentence made from those
  numbers. A check that is only a yes or no, such as whether an input was refused, has the sentence
  only.
- `points`: where a check of sample points (B9, B15, B22, B25, B32, B34, B36, B43) found the kernel
  placing them wrongly, the first 32 of them, those excused near the boundary left out: each with
  its `p`, where the kernel was asked, the kernel's answer as `got` and the exact one as `want`,
  `true` for inside. Absent where it placed none wrongly.
- `normals`: where a check of normals (B30, B31, Q6) found the kernel's normal off, the first 32
  places: each with its `p`, the normal expected as `want` and the kernel's as `got`, either null
  for none, as at a crease. Absent where none is off.

A check the case asks for and the kernel cannot be asked, as Q11 to Q13 of a kernel with no
`raycast` or no `normal`, has `ran` false, `ok` and `tier` null, no measures or counts, and a
`detail` that starts `not run:` and says why, such as `not run: the kernel has no raycast`. It
neither holds nor fails, and does not loosen the case's tier. Every other check has no `ran`.

### Passes by refusal

A case passed by a refusal measured nothing, so its `result` is no tier:

| `result`              | The case                                                                         |
| --------------------- | -------------------------------------------------------------------------------- |
| `refused-as-required` | Its input must be refused, and the kernel refused it (`kind` is `rejection`)     |
| `refused-as-allowed`  | A refusal is one of the right answers, as at a limit, and the kernel refused it  |

Its `outcome` is `pass`, it has no `why`, and its one check is B18, whose `detail` starts
`refused`. Each counts as passed toward the headline as a `1e-7` does, and neither is a tier: a
reader shows it as passed by refusal, not as a precision. A refused input that the kernel instead
read and found invalid, where that is allowed, was measured and keeps the tier `1e-7`. Results
written before 3.0.1 give `1e-7` for both.

Its `ops` hold the call it refused, with that call's `ms`, so a case page can say how long the
kernel took to refuse. The time counts toward no kernel's speed. Results written by 3.0.1 or earlier may
give no step for a refused operand, and no `ms` for a refused read, sewing, loft or act.

## Reports

A run's `--html FILE` option, and the command `brep-conformance-report RESULTS.json... --out FILE`,
each write a report page for reading on the machine that ran it. The page is one HTML file that
holds its results, its styles and its scripts, and it asks the network for nothing. It is a view of
the results file, not a format to read back.

`brep-conformance-report RESULTS.json --flat report.json` writes one run in the form the results
site reads. It holds `format` (the same number as the results file's), `kernel`, `adapter`, `assets`
(the URL of the folder its files are published in, where it wrote any), `suite`, `run` (`unix`, and
`verified` when the suite's own benchmark machine ran it), `environment`, `unsupported`,
`stand_ins`, a `summary` (the number of `cases`, the headline `pass_1e7`, the share that pass at
1e-7 or by refusal, the count of each result, and the kernel's time over its cases that pass at
1e-7, a pass by refusal left out as it ran nothing to time: `time_geomean_ms`, their geometric
mean with each time counted as at least 1 µs, and `time_median_ms`, their median; both null where
no such case has a time, and absent from reports written before 3.0.0) and `cases`. `run` also carries the results file's timings: `started_unix`, `wall_ms`,
`calibration_ms` and `time_limit_ms`. `cases` has one row per case, with `id`, `test`, `operation`,
`kind`, `result`, `why`, `failure`, `time_ms`, `step_ms` (null for a results file written before
it was recorded), `ops` (each step's `op`, `outcome` and `ms`, as the results file has them),
`cold` (null for a results file written before it was recorded), `asset`, its test's
`group_median_ms` (over every answered case of the test, cold ones included),
`group_low_confidence`, and, where files were drawn, `exports`: the `glb` key and the list of `step`
keys, below the kernel's folder of [Assets](#assets). Where the kernel drew nothing and the export
recorded why, `exports` also carries the first four of its `errors`, each cut to 300 characters,
such as `a main: display timeout: "display" took longer than 120s`. From suite 3.0.1 a row may also carry, each
absent where it does not apply and from earlier reports: `at_limit` and `section`, as the results
file has them; `feature`, the request of a blend or an edit (its `act`, the `points` naming edges or
faces, its `size`, and `radii` where it has several); and `checks`, the checks that failed or did
not run, each with its `clause`, `tier`, `detail`, `measures` and `counts`, `ran: false` where it
did not run, and its `points` and `normals` where it has them, as the results file has them.

With `--bench DIR --run ID`, where `DIR` is the folder a benchmark session left beside the results
([bench/README.md](../bench/README.md)) and `ID` its workflow run and attempt, the report also
records what the session did. `run.id` is that run, such as `44984300614-1`. `run.complete` says
whether the pass ran every test: no suite arguments, NIST's files where the suite version had them,
and a clean exit. `suite.commit` is the suite's commit, `adapter` holds the `repo` and `commit` of
the pass's adapter, and `environment.machine` holds the machine's settings as `environment.txt`
gives them. Without the options, these fields are null or absent.

### Published runs

The results site shows only runs listed in `reports.json` at the repository's root. Each listed
report is on the CDN at `brep-conformance/reports/<run>/<kernel>-<hash>.json`, where `<hash>` is the
first 16 hex digits of the file's SHA-256. A file is never replaced with other contents, so its name
pins it, and the site's build refuses a file that does not hash to its name.

```json
{
  "runs": [
    {
      "run": "44984300614-1",
      "suite": "2.0.0",
      "scope": "all",
      "reports": {
        "alpha": {
          "file": "alpha-0123456789abcdef.json",
          "complete": true,
          "seconds": 176
        }
      }
    }
  ],
  "leaderboard": { "2.0.0": { "run": "44984300614-1", "kernels": {} } }
}
```

- `runs` lists every run the site shows. `scope` is what the run was asked to cover: `all`, every
  kernel `kernels.json` listed at its commit, or `named`, the kernels the workflow's form named.
  Each report's `complete` and `seconds` repeat its pass's.
- `leaderboard` names, per suite version, the run its rows come from. A row comes from that run for
  every kernel whose report is complete there, and `kernels` moves a kernel's row to another listed
  run of the same suite. Every row's report must be complete, and a row from another run must share
  the board run's instance type, image and kernel (`environment.machine`).
- The home page shows the newest suite version with a `leaderboard` entry.

The Benchmark workflow proposes each run by its scope, never by comparing it with `kernels.json`
as it stands later:

| Run     | The suite has a leaderboard                       | The suite has none yet                |
| ------- | ------------------------------------------------- | ------------------------------------- |
| `all`   | Replaces it, and clears `kernels`                 | Starts it                             |
| `named` | Sets the rows of its kernels that ran every test  | Listed with its pages; no leaderboard |

A kernel that did not run every test in an `all` run is left off the leaderboard it starts or
replaces, and keeps no row from an earlier run. A run with no complete report is proposed nowhere.

A kernel that leaves `kernels.json` keeps its published reports and pages, marked as no longer
registered. It leaves the current suite's leaderboard, and stays on older suites', which record
those versions.

On the site, a kernel's page in a suite's report is at three addresses: `<kernel>` is its row on the
leaderboard and never moves; `<kernel>@<version>` is that release's own page, the leaderboard's run
of it where there is one and its newest run otherwise; `<kernel>@<version>~<run>` is one run, for
good.

## Operands

Each operand is a constructor call written as data: the request
[api.md](api.md#requests-and-replies) sends for it, with the constructor's name as `kind` in place
of `cmd`, for example `{"kind": "extrude", "frame": …, "profile": …, "height": …}`. Its fields are
the function's parameters in [api.md](api.md).

An operand may instead be built from other operands. A built operand has kind `boolean`, an `op` of
`union`, `intersection` or `difference`, and operands `a` and `b`, each of which is a primitive or
another boolean. The runner builds it with the kernel under test, innermost first, so a case feeds
results into the next operation as modelling does. Its id hashes the operation round its operands'
parameters.

## Assets

A run with `--glb DIR` or `--step DIR` writes each case's shape files there, as the kernel under
test draws them. Failed cases' files are included ([`export.rs`](../suite/src/run/export.rs)):

| Key                               | Holds                                                   |
| --------------------------------- | ------------------------------------------------------- |
| `<test>/<id>.<asset>.glb`         | The case's views                                        |
| `<test>/<id>.<asset>.step`        | The one solid of its first view, as the kernel made it  |
| `<test>/<id>.<asset>.<role>.step` | Each of the two solids of its first view, named by role |

STEP files are written for the subjects of a case's first view, not counting ghosts: a boolean's
intersection, a feature's result, a queried solid, a mirror join's joined part, or the solid a
sewing or a STEP read made. Each is the kernel's own result, for exact and sound cases alike, so on
a failed case it may be wrong. A case that must be refused has none, and nor has a view of more than
two solids, such as an assembly of a hundred parts, which its GLB shows. A kernel whose adapter does
not offer [`display`](api.md#display) draws nothing, so its cases have no GLB, and one without
[`write_step`](api.md#write_step) has no STEP files. `asset` is a 64-bit FNV-1a of the case id and
`ASSET_GENERATOR` in [`run.rs`](../suite/src/run.rs). `ASSET_GENERATOR` changes when what draws the
files changes. A test in springrep's adapter pins it to a fingerprint of what springrep's `display`
draws, and fails when that drifts.

A view's subject is the kernel's own result where the case's runner kept one. A feature's or a
chain's `after` view, and a blend of a solid read, show only what the kernel made: a chain stopped
part way shows what it made before the step it stopped at, and a kernel that made nothing leaves the
view empty. A view marked `derived` shows a result a check builds and then judges beside the
case's own, and is written only where one of the clauses it lists failed: the intersection of the
moved operands (B6, B12) or the act on the moved solid (B16), each moved back by the kernel's
[`transform`](api.md#transform) by the view's `unmove`; a result read back from STEP (B17); and
the intersection asked for again (B20) or the act on a solid made afresh (B44); and the act on a
round base turned about its own axis (B43), one view for each turn, which needs no `unmove`: the
base is the same solid, so its result lies where the first does. The runner keeps a
boolean's four results and operands, a feature's or chain's result, a moved solid, a split's pieces,
a boolean of many, a mirror join, a sewn solid, the solid a STEP file was read as, a smooth loft,
and a blend that no one shape is right for. A case of those last kinds opens on a view of the
kernel's result alone, marked `own`: where the kernel made nothing, that view stays empty, for no
shape of the suite's is the answer. Any other solid the view names is built by the kernel from the
case's shapes and moved by the kernel's [`transform`](api.md#transform), or by its
[`affine`](api.md#affine) where `transform` refuses. A ghost is the part of an operand that lies
outside the view's subject. It is the kernel's difference of the two, less each face and each edge
whose middle the kernel [classifies](api.md#classify) as on the subject's boundary. Subjects are
drawn first and ghosts last. An operand's ghost behind a union of that operand is empty, so it is
not cut. Each solid is drawn with [`display`](api.md#display) within `DRAWN` (5e-4) of its diagonal,
and each STEP file is written with [`write_step`](api.md#write_step). For the result of
`fillets/convexity-flips-along-an-edge`, the display tolerance is also capped at 0.001 mm so
the shallow arcs show as curves.

The GLB holds one scene per view, named as the view. A scene's `extras` carry the view's `note`, the
line saying what it shows, and, where the view draws solids in the second tone, `alt`, what that
tone marks, such as `written inside out`. Each scene has one node per solid. A node is named by its
role (`main`, `alt`, `ghost`, `ghost2`) and also carries the role as `extras.role`. Its mesh has the
display's faces as one primitive of triangles and its edges as primitives of lines. A line
primitive's `extras.lines` says which lines it holds: `edges`, the edges between faces, or `seams`,
the seams and the edges a split made, which mark no change in the shape and have a material of their
own, `seam`, faint, so that a viewer that draws every primitive barely shows them and can hide them.
Each triangle vertex carries its face's index as `_FACE`, and each line vertex its edge's as
`_EDGE`, both `UNSIGNED_SHORT`; a mesh with more faces or edges than that type holds has none. The
mesh's `extras.edges` is a table with one row for each edge of the display, in its order, which
`_EDGE` indexes: `{"faces": [0, 3], "turn": [1.5708, 1.5708], "split": false}`, as
[`display`](api.md#display) gives them, `turn` being `null` where it gives none. A seam is no edge,
and its vertices carry the index one past the table's last row. Whether an edge is tangent is left
to the viewer, which compares `turn` with a threshold of its own. Positions are in the suite's
millimetres with z up, under a root node that scales them to glTF's metres and turns z to glTF's y,
which every glTF viewer takes as up. The file's `extras` carry the case's `id`, `test` and `hash`,
the `kernel` that drew it, the case's `outcome` and `result`, and the views' `points`, `box` and
`plane`. The file requires `KHR_mesh_quantization`, which three.js, Blender and `<model-viewer>`
read. Positions are `SHORT` over the solid's box, and the node's `translation` and uniform `scale`
take them back to millimetres. Normals are normalized `SHORT`, fine enough for reflection stripes to
show where faces meet. Both primitives are indexed, with `UNSIGNED_SHORT` where the vertices fit.

Each registered kernel's files are published under `<base>/<suite>/<kernel>/<version>/<key>`, the
folder its report has on the results site. The base is compiled in from
`BREP_CONFORMANCE_ASSET_BASE`, `https://cdn.springcraft.ai/brep-conformance` by default;
[`assets.rs`](../suite/src/assets.rs) gives a file's URL. They are the files of the official
benchmark pass itself: each kernel's pass runs with both exports, so its report and its shapes come
from one run. The suite draws a case after judging it, outside every timed call. The
[Benchmark workflow](../bench/README.md)'s `publish` job then uploads each pass's files the bucket
lacks, with each file's type and an immutable cache lifetime. A file is never rewritten: a change to
what it shows, or to what draws it, gives it a new name.
