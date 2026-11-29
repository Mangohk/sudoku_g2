# Sudoku Generator 2

Desktop generator for uniquely solvable 9×9 Sudoku puzzles. A Rust engine fills a
grid, proves uniqueness with dancing links, digs clues, and stores one row per
puzzle shape in SQLite. A local web page can start and stop that same loop and
browse the bank.

The generator does not classify puzzles by skill, difficulty, or score. It also
does not store rotations, reflections, band or stack swaps, or digit relabelings
as extra puzzles. Those transforms are used only to recognize the same puzzle.

The 32 game skills and the 15 appendix methods are not implemented. The database
already has a place for a full solving trace, and the web page will show one
when it is stored.

## Build and test

```bash
cargo test
cargo run -- --count 3 --seed 42
cargo run -- --count 3 --seed 42
```

The first run creates `puzzles.sqlite` and stores 3 puzzles. The second run
generates the same puzzles and skips them because their canonical forms are
already in the bank.

`cargo test` covers DLX uniqueness, automorphism dedup, generate-and-store, and
the local web API.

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

Start runs the same generator and intake as the one-shot command, for at most
the number in **This run** (default 10, at most 1000). A puzzle is stored only
when DLX finds one solution, and a canonical duplicate is skipped. Stop is
noticed between clue removals and still ends the run early. The attempt in
progress is dropped, so the bank never keeps a partial puzzle. Counts on the
page are for the current run: attempts, stored, and skipped, plus the number
of rows in the bank.

The one-shot command is unchanged. `generate` is optional when you pass flags:

```bash
cargo run -- --count 5 --seed 42
cargo run -- generate --count 5 --seed 42 --minimal
```

The puzzle list is newest first. Each card shows a short id. Open by id accepts
that short id or the full id; a bad id, a prefix that matches nothing, and a
prefix that matches several puzzles each get a clear message.

Filter by clue count and creation date. A date is an inclusive Hong Kong
calendar day (`YYYY-MM-DD`, UTC+8), the same day shown on the cards. Skill and
solvability filters read stored text. Not stored keeps rows whose value is
empty. There is no hardest-technique column yet, so naming a technique matches
nothing and the list says why.

Open a puzzle to see the givens, the stored unique solution, the clue count,
and the other stored fields. If `steps` has rows, the page replays that trace:
the board, pattern and placement highlights, candidate notes, and the stored
reason. If there are no steps, the page says so. It does not solve the puzzle
to invent a trace.

The page talks to:

- `GET /api/status`
- `POST /api/generate/start`
- `POST /api/generate/stop`
- `GET /api/puzzles`
- `GET /api/puzzles/:id`

## Command line

```bash
cargo run -- --count 5 --seed 42 --database puzzles.sqlite --clues 36
cargo run -- --count 1 --seed 7 --minimal
```

| Flag | Meaning |
| --- | --- |
| `--count` | How many puzzles to attempt. Default 5. |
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
SHA-256 of that key. `skills_used`, `solvability`, and `trace_catalog_rev` are
present and left null until a solver writes them. There is no score column.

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
src/solver.rs         SolveWithTrace, the trait the skill solver will implement
src/web.rs            loopback API and generate start/stop
src/main.rs           one-shot generate and the serve command
web/                  static page served by the same process
```

A later phase can implement `SolveWithTrace` against `catalog` and write
`trace::Step` values through `Bank::insert_step` without moving the grid, DLX,
or intake types. Uniqueness stays in `exact_cover`. The web page already
replays steps that `insert_step` stored.
