# Sudoku Generator 2

Desktop generator for uniquely solvable 9×9 Sudoku puzzles. A Rust engine fills a
grid, proves uniqueness with dancing links, digs clues, and stores one row per
puzzle shape in SQLite. A local web page can start and stop that same loop and
browse the bank.

The generator does not write a difficulty score. It stores a replayable trace
from the 32 game skills, then derives `skills_used`, `solvability`, and
`hardest_technique` from that trace. It does not store rotations, reflections,
band or stack swaps, or digit relabelings as extra puzzles. Those transforms
are used only to recognize the same puzzle.

The 14 appendix human methods are not implemented. When the 32 game skills
stall, dancing links completes the answer in labelled `dlx_csp` steps. The
page replays stored steps and does not solve a puzzle to invent a trace.

## Build and test

```bash
cargo test
cargo run -- --count 3 --seed 42
cargo run -- --count 3 --seed 42
```

The first run creates `puzzles.sqlite` and stores 3 puzzles. The second run
generates the same puzzles and skips them because their canonical forms are
already in the bank.

`cargo test` covers DLX uniqueness, the 32 game skills, rescan pause and
resume, automorphism dedup, generate-and-store, and the local web API.

## Local web UI

```bash
cargo run -- serve
```

Then open <http://127.0.0.1:8876>. The process listens on `127.0.0.1` only.

```bash
cargo run -- serve --port 8876 --database puzzles.sqlite
cargo run -- serve --clues 36
cargo run -- serve --minimal
```

| Flag | Meaning |
| --- | --- |
| `--port` | Loopback port. Default `8876`. |
| `--database` / `-d` | SQLite path. Default `puzzles.sqlite`. |
| `--clues` | Clue target filled into the Start form. Default `36`. |
| `--minimal` | Fill the Start form with minimal digging. |

Start runs the same generator and intake as the one-shot command. **This run**
is how many attempts to make (default 10). There is no maximum. `0` keeps
generating until Stop. A positive number stops the run after that many
attempts, counting a puzzle that was stored, skipped as a duplicate, or
failed. A puzzle is stored only when DLX finds one solution, and a canonical
duplicate is skipped. Stop is noticed between clue removals and still ends
the run early, including when This run is 0. The attempt in progress is
dropped, so the bank never keeps a partial puzzle. Counts on the page are
for the current run: attempts, stored, and skipped, plus the number of rows
in the bank.

The one-shot command is unchanged. `generate` is optional when you pass flags:

```bash
cargo run -- --count 5 --seed 42
cargo run -- generate --count 5 --seed 42 --minimal
```

The page has two tabs. **Puzzles** is the generator, rescan, filters, and list.
**Statistics** counts every puzzle in the current database once. The counts
live in a `puzzle_stats` table. Storing a puzzle updates that table in the
same transaction, and so does a later write that changes solvability or the
hardest technique, including rescan. A duplicate or a rejected puzzle does
not change the counts. The first time an older database is opened, the table
is filled from the puzzles already stored. `GET /api/stats` reads the table.
A puzzle the 32 game skills finish is counted under its hardest technique, in
catalog order, including skills with a count of 0. A puzzle they do not finish
(`solvability` `engine_only`) is counted only as Existing skills cannot
finish, not also under a skill from the steps before dancing links.
`dlx_csp` is not a hardest-technique row. Not stored is a puzzle with no
solvability yet, or a game puzzle with no catalog hardest skill. The rows add
up to the bank. Opening the tab loads the counts again, and they update after
a generate or rescan changes the bank.

**List** on a statistics row opens the puzzles in that class. A game-skill row
is puzzles with game solvability and that hardest technique. Existing skills
cannot finish is `engine_only`. Not stored is the same residual as the count.
The list uses `GET /api/puzzles` with `classification` set to the skill id,
`unsolved_by_skills`, or `not_stored`. Each request is one page of at most 100
puzzles, newest first. Previous and Next move through a larger class. A row
whose count is 0 still opens, and the list says there are no puzzles in that
class. Choosing a card opens that puzzle on the Puzzles tab. Step totals are
read only for the puzzles on the page.

The puzzle list is newest first. Each request returns one page, 24 puzzles by
default and at most 100. The page query does not count steps for the rest of
the bank. `classification` selects one statistics class on that same list.
Each card shows a short id. Open by id accepts
that short id or the full id; a bad id, a prefix that matches nothing, and a
prefix that matches several puzzles each get a clear message.

Filter by clue count and creation date. A date is an inclusive Hong Kong
calendar day (`YYYY-MM-DD`, UTC+8), the same day shown on the cards. Skill,
solvability, and hardest-technique filters read stored text. Not stored keeps
rows whose value is empty.

Open a puzzle to see the givens, the stored unique solution, the clue count,
and the other stored fields. If `steps` has rows, the page replays that trace:
the board, pattern and placement highlights, candidate notes, and the stored
reason. If there are no steps, the page says so. It does not solve the puzzle
to invent a trace.

The page talks to:

- `GET /api/status`
- `POST /api/generate/start`
- `POST /api/generate/stop`
- `GET /api/rescan/status`
- `POST /api/rescan/start`
- `POST /api/rescan/pause`
- `POST /api/rescan/resume`
- `GET /api/puzzles`
- `GET /api/puzzles/:id`
- `GET /api/stats`

## Rescan

Puzzles already in the bank can be solved again without changing their givens
or unique solution. The new trace is written only when it is complete enough
to replay: every step has observation, deduction, action, a highlight pattern,
and the candidate snapshot.

The default pass is puzzles with no trace and puzzles the 32 game skills did
not finish. That is the pass to use on a bank that was stored before traces
existed. `--all` walks every row. `--force` rewrites a trace even when it was
produced by the same enabled set.

```bash
cargo run -- rescan start --database puzzles.sqlite
cargo run -- rescan start --all --database puzzles.sqlite
cargo run -- rescan pause --database puzzles.sqlite
cargo run -- rescan resume --database puzzles.sqlite
cargo run -- rescan status --database puzzles.sqlite
```

Ctrl-C pauses after the current puzzle. `rescan resume` continues from the
saved row, so a 50,000 puzzle bank can be stopped and started again. Each
line prints live counts: updated, unfinished (still completed by dancing
links rather than the 32 skills), skipped, and errors.

`--techniques full_house,naked_single` or `--disable xy_chain` selects the
enabled set. The default is all 32. The trace records the catalog revision
and that set. The same flags work on `generate`.

The local page has Start, Pause, and Resume for the same rescan. Whole bank
matches `--all`.

## Command line

```bash
cargo run -- --count 5 --seed 42 --database puzzles.sqlite --clues 36
cargo run -- --count 1 --seed 7 --minimal
```

| Flag | Meaning |
| --- | --- |
| `--count` | How many puzzles to attempt. Default 5. No maximum. `0` attempts nothing. The web **This run** field is separate: there, `0` keeps going until Stop. |
| `--database` / `-d` | SQLite path. Default `puzzles.sqlite`. |
| `--seed` | Deterministic seed. Omit it for a time-based seed. |
| `--clues` | Stop digging once this many clues remain. Default 36. |
| `--minimal` | Keep removing clues while the solution stays unique. Slower than `--clues`. |

A puzzle is stored only when the answer grid is complete and DLX finds that
answer and no other. `--clues` is a ceiling the digger tries to reach. It will
not remove a clue that would create a second solution, so a removal order can
finish a little above the target. Reaching 36 clues can take a while because
each removal is its own uniqueness search. The web page stays on "Generating
an attempt" until that search finishes.

## What is stored

Each accepted row keeps the original givens, the unique solution, the clue
count, the time of intake, and the min-lex canonical key. `puzzle_id` is the
SHA-256 of that key. New puzzles also store `trace_catalog_rev`,
`skills_used`, `solvability` (`game` or `engine_only`), and
`hardest_technique` (the latest human skill in catalog order that appears;
`dlx_csp` does not count). There is no score column. A rescan updates only
those derived fields, the steps, and the stored statistics counts.

`steps` is ready for the later trace: skill id, template id, facts, pattern
roles, placements, eliminations, the short and detailed reason, observation,
deduction, action, and an 81-byte candidate snapshot. A step with an empty
reason part is rejected. The web page reads these fields and does not write
them.

The canonical key is the lexicographically least 81-character image of the
givens. Empty cells are `.`. The search applies transpose, every
band-preserving row permutation, every stack-preserving column permutation,
and the digit relabeling that makes each image smallest. Rotations,
reflections, band and stack swaps, and in-band row or column swaps are inside
that group.

## Layout

```
src/grid.rs           9×9 grid
src/exact_cover.rs    dancing-links exact cover (uniqueness and completion)
src/generate.rs       randomized fill and clue digging
src/symmetry.rs       automorphism group and min-lex key
src/bank.rs           SQLite schema, intake, and puzzle list
src/trace.rs          step, reason, highlight, and snapshot types
src/catalog.rs        32 game skill ids and 15 appendix ids
src/board.rs          candidate masks for the human techniques
src/solver.rs         32-skill solver, DLX fallback, derived fields
src/techniques.rs     the 32 game skills, in catalog order
src/rescan.rs         pausable, resumable trace rescan
src/web.rs            loopback API, generate and rescan control
src/main.rs           generate, serve, and rescan commands
web/                  static page served by the same process
```

Uniqueness stays in `exact_cover`. The web page replays steps that were
stored. It does not run the solver when you open a puzzle.
