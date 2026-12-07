//! SQLite intake.
//!
//! A puzzle is stored only when its solution is a completed grid, the givens
//! agree with that solution, and DLX finds that solution alone. The primary
//! key is the SHA-256 of the min-lex automorphism key. A later image of the
//! same puzzle is a duplicate, not a new row.
//!
//! Phase 1 leaves `skills_used`, `solvability`, and `trace_catalog_rev` null.
//! The `steps` table is ready for facts, reasons, highlights, and candidate
//! snapshots. There is no difficulty, band, or score column.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{named_params, params, Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::exact_cover::solve;
use crate::symmetry::canonical_key;
use crate::trace::Step;
use crate::{Error, Puzzle};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InsertResult {
    Stored { puzzle_id: String, clue_count: u8 },
    Duplicate { puzzle_id: String, clue_count: u8 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PuzzleRecord {
    pub puzzle_id: String,
    pub givens: String,
    pub solution: String,
    pub canonical_key: String,
    pub clue_count: u8,
    pub created_at: String,
    pub trace_catalog_rev: Option<String>,
    pub skills_used: Option<String>,
    pub solvability: Option<String>,
    pub hardest_technique: Option<String>,
}

/// Default SQLite path used by the CLI and the local web UI.
pub const DEFAULT_DATABASE: &str = "puzzles.sqlite";

const DEFAULT_PAGE: u32 = 24;
const MAX_PAGE: u32 = 100;

/// How a nullable text column is filtered.
///
/// `Contains` is a case-insensitive substring match. It is how a later solver
/// can store several skill ids in one text value and still match one of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldFilter {
    Any,
    Unset,
    Equals(String),
    Contains(String),
}

/// Filters for [`Bank::list_puzzles`]. Results are newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PuzzleQuery {
    pub clue_min: u8,
    pub clue_max: u8,
    pub created_after: Option<String>,
    pub created_before: Option<String>,
    pub skills_used: FieldFilter,
    pub solvability: FieldFilter,
    pub hardest_technique: FieldFilter,
    pub limit: u32,
    pub offset: u32,
}

impl Default for PuzzleQuery {
    fn default() -> Self {
        Self {
            clue_min: 0,
            clue_max: 81,
            created_after: None,
            created_before: None,
            skills_used: FieldFilter::Any,
            solvability: FieldFilter::Any,
            hardest_technique: FieldFilter::Any,
            limit: DEFAULT_PAGE,
            offset: 0,
        }
    }
}

/// One row in a puzzle list. The solution and the step bodies stay on the detail read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PuzzleSummary {
    pub puzzle_id: String,
    pub givens: String,
    pub clue_count: u8,
    pub created_at: String,
    pub skills_used: Option<String>,
    pub solvability: Option<String>,
    pub hardest_technique: Option<String>,
    pub step_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PuzzlePage {
    pub puzzles: Vec<PuzzleSummary>,
    pub total: i64,
    pub limit: u32,
    pub offset: u32,
}

/// How many puzzles sit in one hardest-skill bucket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TechniqueCount {
    pub skill_id: String,
    pub count: i64,
}

/// Bank-wide counts by the hardest game skill that finishes a puzzle.
///
/// A puzzle is in exactly one place: a catalog skill when `solvability` is
/// `game` and `hardest_technique` is that skill, `unsolved_by_skills` when
/// `solvability` is `engine_only`, or `not_stored` otherwise. An `engine_only`
/// puzzle is not also counted under a skill that ran before the fallback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TechniqueStats {
    pub total: i64,
    pub techniques: Vec<TechniqueCount>,
    pub unsolved_by_skills: i64,
    pub not_stored: i64,
}

/// A puzzle found while resolving a short id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IdHit {
    pub puzzle_id: String,
    pub clue_count: u8,
    pub created_at: String,
}

/// Result of looking up a full id or a hexadecimal prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdLookup {
    One(String),
    None,
    Many { total: i64, hits: Vec<IdHit> },
}

pub struct Bank {
    conn: Connection,
}

impl Bank {
    pub fn open(path: &Path) -> Result<Self, Error> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA foreign_keys=ON;
             PRAGMA busy_timeout=5000;",
        )?;
        let _: String = conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
        let bank = Bank { conn };
        bank.migrate()?;
        Ok(bank)
    }

    pub fn insert_puzzle(&mut self, puzzle: &Puzzle) -> Result<InsertResult, Error> {
        let Some(ready) = self.prepare_intake(puzzle)? else {
            let key = canonical_key(&puzzle.givens);
            return Ok(InsertResult::Duplicate {
                puzzle_id: puzzle_id(&key),
                clue_count: puzzle.givens.clue_count(),
            });
        };
        let created_at = utc_now();
        self.conn.execute(
            "INSERT INTO puzzles (
                puzzle_id, givens, solution, canonical_key, clue_count, created_at,
                trace_catalog_rev, skills_used, solvability, hardest_technique
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL, NULL, NULL)",
            params![
                ready.puzzle_id,
                puzzle.givens.to_line(),
                puzzle.solution.to_line(),
                ready.key,
                i64::from(ready.clue_count),
                created_at,
            ],
        )?;
        Ok(InsertResult::Stored {
            puzzle_id: ready.puzzle_id,
            clue_count: ready.clue_count,
        })
    }

    /// Store a generated puzzle together with a replayable trace.
    ///
    /// A duplicate canonical form is skipped and its existing trace is left as it is.
    pub fn insert_puzzle_with_trace(
        &mut self,
        puzzle: &Puzzle,
        solved: &crate::solver::Solved,
    ) -> Result<InsertResult, Error> {
        let Some(ready) = self.prepare_intake(puzzle)? else {
            let key = canonical_key(&puzzle.givens);
            return Ok(InsertResult::Duplicate {
                puzzle_id: puzzle_id(&key),
                clue_count: puzzle.givens.clue_count(),
            });
        };
        crate::solver::trace::check_replay(&puzzle.givens, &puzzle.solution, &solved.trace)?;
        let created_at = utc_now();
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO puzzles (
                puzzle_id, givens, solution, canonical_key, clue_count, created_at,
                trace_catalog_rev, skills_used, solvability, hardest_technique
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                ready.puzzle_id,
                puzzle.givens.to_line(),
                puzzle.solution.to_line(),
                ready.key,
                i64::from(ready.clue_count),
                created_at,
                solved.trace.catalog_rev,
                solved.skills_used,
                solved.solvability,
                solved.hardest_technique,
            ],
        )?;
        for step in &solved.trace.steps {
            write_step(&tx, &ready.puzzle_id, step)?;
        }
        tx.commit()?;
        Ok(InsertResult::Stored {
            puzzle_id: ready.puzzle_id,
            clue_count: ready.clue_count,
        })
    }

    /// Replace the trace and derived filter fields. Givens and the solution stay put.
    pub fn replace_trace(
        &mut self,
        puzzle_id: &str,
        solved: &crate::solver::Solved,
    ) -> Result<(), Error> {
        let record = self
            .get(puzzle_id)?
            .ok_or_else(|| Error::InvalidStep(format!("unknown puzzle {puzzle_id}")))?;
        let givens = crate::grid::Grid::parse(&record.givens)?;
        let solution = crate::grid::Grid::parse(&record.solution)?;
        crate::solver::trace::check_replay(&givens, &solution, &solved.trace)?;
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM steps WHERE puzzle_id = ?1", params![puzzle_id])?;
        for step in &solved.trace.steps {
            write_step(&tx, puzzle_id, step)?;
        }
        let changed = tx.execute(
            "UPDATE puzzles
             SET trace_catalog_rev = ?2, skills_used = ?3, solvability = ?4, hardest_technique = ?5
             WHERE puzzle_id = ?1",
            params![
                puzzle_id,
                solved.trace.catalog_rev,
                solved.skills_used,
                solved.solvability,
                solved.hardest_technique,
            ],
        )?;
        if changed != 1 {
            return Err(Error::InvalidStep(format!("unknown puzzle {puzzle_id}")));
        }
        tx.commit()?;
        let after = self.get(puzzle_id)?.expect("puzzle remains");
        if after.givens != record.givens || after.solution != record.solution {
            return Err(Error::InvalidPuzzle(
                "rescan changed the givens or the solution",
            ));
        }
        Ok(())
    }

    fn prepare_intake(&self, puzzle: &Puzzle) -> Result<Option<ReadyPuzzle>, Error> {
        if !puzzle.solution.is_complete() {
            return Err(Error::InvalidPuzzle("solution is not a completed Sudoku"));
        }
        for index in 0..81 {
            let given = puzzle.givens.cells()[index];
            if given != 0 && given != puzzle.solution.cells()[index] {
                return Err(Error::InvalidPuzzle("givens disagree with the solution"));
            }
        }
        let key = canonical_key(&puzzle.givens);
        let id = puzzle_id(&key);
        let clue_count = puzzle.givens.clue_count();
        if self.canonical_exists(&key)? {
            return Ok(None);
        }
        let solved = solve(&puzzle.givens, 2);
        if solved.found != 1 {
            return Err(Error::NotUnique {
                found: solved.found,
            });
        }
        if solved.grids[0] != puzzle.solution {
            return Err(Error::SolutionMismatch);
        }
        Ok(Some(ReadyPuzzle {
            puzzle_id: id,
            key,
            clue_count,
        }))
    }

    /// List stored puzzles, newest first.
    ///
    /// `hardest_technique`, `skills_used`, and `solvability` match the stored
    /// text. A null value is included only for [`FieldFilter::Any`] or
    /// [`FieldFilter::Unset`].
    pub fn list_puzzles(&self, query: &PuzzleQuery) -> Result<PuzzlePage, Error> {
        if query.clue_min > query.clue_max || query.clue_max > 81 {
            return Err(Error::InvalidQuery(
                "clue_min and clue_max must satisfy 0 <= clue_min <= clue_max <= 81".into(),
            ));
        }
        let limit = if query.limit == 0 {
            DEFAULT_PAGE
        } else {
            query.limit.min(MAX_PAGE)
        };
        let skills_mode = filter_mode(&query.skills_used);
        let skills_value = filter_value(&query.skills_used);
        let skills_like = filter_like(&query.skills_used);
        let solv_mode = filter_mode(&query.solvability);
        let solv_value = filter_value(&query.solvability);
        let solv_like = filter_like(&query.solvability);
        let hard_mode = filter_mode(&query.hardest_technique);
        let hard_value = filter_value(&query.hardest_technique);
        let hard_like = filter_like(&query.hardest_technique);
        let created_after = query.created_after.as_deref();
        let created_before = query.created_before.as_deref();
        let clue_min = i64::from(query.clue_min);
        let clue_max = i64::from(query.clue_max);
        let limit_param = i64::from(limit);
        let offset_param = i64::from(query.offset);

        let total: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM puzzles WHERE {PUZZLE_FILTER}"),
            named_params! {
                ":clue_min": clue_min,
                ":clue_max": clue_max,
                ":created_after": created_after,
                ":created_before": created_before,
                ":skills_mode": skills_mode,
                ":skills_value": skills_value,
                ":skills_like": skills_like,
                ":solv_mode": solv_mode,
                ":solv_value": solv_value,
                ":solv_like": solv_like,
                ":hard_mode": hard_mode,
                ":hard_value": hard_value,
                ":hard_like": hard_like,
            },
            |row| row.get(0),
        )?;

        let mut stmt = self.conn.prepare(&format!(
            "SELECT puzzle_id, givens, clue_count, created_at, skills_used, solvability,
                    hardest_technique,
                    (SELECT COUNT(*) FROM steps s WHERE s.puzzle_id = puzzles.puzzle_id) AS step_count
             FROM puzzles
             WHERE {PUZZLE_FILTER}
             ORDER BY created_at DESC, rowid DESC
             LIMIT :limit OFFSET :offset"
        ))?;
        let rows = stmt.query_map(
            named_params! {
                ":clue_min": clue_min,
                ":clue_max": clue_max,
                ":created_after": created_after,
                ":created_before": created_before,
                ":skills_mode": skills_mode,
                ":skills_value": skills_value,
                ":skills_like": skills_like,
                ":solv_mode": solv_mode,
                ":solv_value": solv_value,
                ":solv_like": solv_like,
                ":hard_mode": hard_mode,
                ":hard_value": hard_value,
                ":hard_like": hard_like,
                ":limit": limit_param,
                ":offset": offset_param,
            },
            |row| {
                Ok(PuzzleSummary {
                    puzzle_id: row.get(0)?,
                    givens: row.get(1)?,
                    clue_count: row.get::<_, i64>(2)? as u8,
                    created_at: row.get(3)?,
                    skills_used: row.get(4)?,
                    solvability: row.get(5)?,
                    hardest_technique: row.get(6)?,
                    step_count: row.get::<_, i64>(7)? as u64,
                })
            },
        )?;
        let puzzles = rows.collect::<Result<Vec<_>, _>>()?;
        Ok(PuzzlePage {
            puzzles,
            total,
            limit,
            offset: query.offset,
        })
    }

    pub fn puzzle_count(&self) -> Result<i64, Error> {
        let count = self
            .conn
            .query_row("SELECT COUNT(*) FROM puzzles", [], |row| row.get(0))?;
        Ok(count)
    }

    /// Count every puzzle once, by hardest game skill or the unsolved bucket.
    ///
    /// `techniques` is the 32 game skills in catalog order, including zeros.
    /// `dlx_csp` is not a skill bucket. `engine_only` rows are counted only in
    /// `unsolved_by_skills`, even when `hardest_technique` names a game skill
    /// that ran before the fallback.
    pub fn technique_stats(&self) -> Result<TechniqueStats, Error> {
        let mut counts = vec![0_i64; crate::catalog::GAME.len()];
        let mut stmt = self.conn.prepare(
            "SELECT solvability, hardest_technique, COUNT(*)
             FROM puzzles
             GROUP BY solvability, hardest_technique",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        let mut unsolved_by_skills = 0_i64;
        let mut not_stored = 0_i64;
        let mut total = 0_i64;
        for row in rows {
            let (solvability, hardest, count) = row?;
            total += count;
            match solvability.as_deref() {
                Some("engine_only") => unsolved_by_skills += count,
                Some("game") => match game_skill_index(hardest.as_deref()) {
                    Some(index) => counts[index] += count,
                    None => not_stored += count,
                },
                _ => not_stored += count,
            }
        }
        Ok(TechniqueStats {
            total,
            techniques: crate::catalog::GAME
                .iter()
                .zip(counts)
                .map(|(tech, count)| TechniqueCount {
                    skill_id: tech.id.to_string(),
                    count,
                })
                .collect(),
            unsolved_by_skills,
            not_stored,
        })
    }

    pub fn get(&self, puzzle_id: &str) -> Result<Option<PuzzleRecord>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT puzzle_id, givens, solution, canonical_key, clue_count, created_at,
                    trace_catalog_rev, skills_used, solvability, hardest_technique
             FROM puzzles WHERE puzzle_id = ?1",
        )?;
        let mut rows = stmt.query(params![puzzle_id])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        Ok(Some(PuzzleRecord {
            puzzle_id: row.get(0)?,
            givens: row.get(1)?,
            solution: row.get(2)?,
            canonical_key: row.get(3)?,
            clue_count: row.get::<_, i64>(4)? as u8,
            created_at: row.get(5)?,
            trace_catalog_rev: row.get(6)?,
            skills_used: row.get(7)?,
            solvability: row.get(8)?,
            hardest_technique: row.get(9)?,
        }))
    }

    /// Store one trace step. Phase 1 does not call this from the generator.
    ///
    /// A step with an empty observation, deduction, or action is rejected so a
    /// later solver cannot write a reason the UI would be unable to show.
    pub fn insert_step(&mut self, puzzle_id: &str, step: &Step) -> Result<(), Error> {
        validate_step(step)?;
        let exists: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM puzzles WHERE puzzle_id = ?1",
            params![puzzle_id],
            |row| row.get(0),
        )?;
        if exists == 0 {
            return Err(Error::InvalidStep(format!("unknown puzzle {puzzle_id}")));
        }
        write_step(&self.conn, puzzle_id, step)
    }

    pub fn steps(&self, puzzle_id: &str) -> Result<Vec<Step>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT step_index, skill_id, template_id, facts_json, pattern_json,
                    placements_json, eliminations_json, reason_short, reason_detailed,
                    reason_observation, reason_deduction, reason_action, candidates_after
             FROM steps WHERE puzzle_id = ?1 ORDER BY step_index",
        )?;
        let rows = stmt.query_map(params![puzzle_id], |row| {
            let facts: String = row.get(3)?;
            let pattern: String = row.get(4)?;
            let placements: String = row.get(5)?;
            let eliminations: String = row.get(6)?;
            let candidates: Vec<u8> = row.get(12)?;
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                facts,
                pattern,
                placements,
                eliminations,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, String>(11)?,
                candidates,
            ))
        })?;
        let mut steps = Vec::new();
        for row in rows {
            let (
                index,
                skill_id,
                template_id,
                facts,
                pattern,
                placements,
                eliminations,
                short,
                detailed,
                observation,
                deduction,
                action,
                candidates_after,
            ) = row?;
            steps.push(Step {
                index: index as u32,
                skill_id,
                template_id,
                facts: serde_json::from_str(&facts)?,
                pattern: serde_json::from_str(&pattern)?,
                placements: serde_json::from_str(&placements)?,
                eliminations: serde_json::from_str(&eliminations)?,
                reason: crate::trace::Reason {
                    short,
                    detailed,
                    observation,
                    deduction,
                    action,
                },
                candidates_after: unpack_candidates(&candidates_after)?,
            });
        }
        Ok(steps)
    }

    /// Resolve a full id or a hexadecimal prefix.
    ///
    /// A 64-character id matches one row or none. A shorter prefix matches
    /// every id that starts with it. More than one match is [`IdLookup::Many`]
    /// so the caller can ask for more of the id.
    pub fn lookup_id(&self, id: &str) -> Result<IdLookup, Error> {
        if id.len() == 64 {
            return Ok(if self.get(id)?.is_some() {
                IdLookup::One(id.to_string())
            } else {
                IdLookup::None
            });
        }
        let pattern = format!("{id}%");
        let total: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM puzzles WHERE puzzle_id LIKE ?1",
            params![pattern],
            |row| row.get(0),
        )?;
        if total == 0 {
            return Ok(IdLookup::None);
        }
        if total == 1 {
            let puzzle_id: String = self.conn.query_row(
                "SELECT puzzle_id FROM puzzles WHERE puzzle_id LIKE ?1",
                params![pattern],
                |row| row.get(0),
            )?;
            return Ok(IdLookup::One(puzzle_id));
        }
        let mut stmt = self.conn.prepare(
            "SELECT puzzle_id, clue_count, created_at FROM puzzles
             WHERE puzzle_id LIKE ?1
             ORDER BY created_at DESC, rowid DESC
             LIMIT 8",
        )?;
        let rows = stmt.query_map(params![pattern], |row| {
            Ok(IdHit {
                puzzle_id: row.get(0)?,
                clue_count: row.get::<_, i64>(1)? as u8,
                created_at: row.get(2)?,
            })
        })?;
        let hits = rows.collect::<Result<Vec<_>, _>>()?;
        Ok(IdLookup::Many { total, hits })
    }

    pub(crate) fn connection(&self) -> &Connection {
        &self.conn
    }

    fn canonical_exists(&self, key: &str) -> Result<bool, Error> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM puzzles WHERE canonical_key = ?1",
            params![key],
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }

    fn migrate(&self) -> Result<(), Error> {
        self.conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS schema_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            -- One row per distinct puzzle shape. solvability is a later derived
            -- filter (game, appendix, engine_only), not a difficulty score.
            CREATE TABLE IF NOT EXISTS puzzles (
                puzzle_id TEXT PRIMARY KEY,
                givens TEXT NOT NULL CHECK (length(givens) = 81),
                solution TEXT NOT NULL CHECK (length(solution) = 81),
                canonical_key TEXT NOT NULL UNIQUE,
                clue_count INTEGER NOT NULL CHECK (clue_count BETWEEN 0 AND 81),
                created_at TEXT NOT NULL,
                trace_catalog_rev TEXT,
                skills_used TEXT,
                solvability TEXT CHECK (
                    solvability IS NULL
                    OR solvability IN ('game', 'appendix', 'engine_only')
                ),
                hardest_technique TEXT
            );

            CREATE TABLE IF NOT EXISTS steps (
                puzzle_id TEXT NOT NULL REFERENCES puzzles(puzzle_id) ON DELETE CASCADE,
                step_index INTEGER NOT NULL CHECK (step_index >= 0),
                skill_id TEXT NOT NULL,
                template_id TEXT,
                facts_json TEXT NOT NULL,
                pattern_json TEXT NOT NULL,
                placements_json TEXT NOT NULL,
                eliminations_json TEXT NOT NULL,
                reason_short TEXT NOT NULL,
                reason_detailed TEXT NOT NULL,
                reason_observation TEXT NOT NULL,
                reason_deduction TEXT NOT NULL,
                reason_action TEXT NOT NULL,
                candidates_after BLOB NOT NULL CHECK (length(candidates_after) = 162),
                PRIMARY KEY (puzzle_id, step_index)
            );

            CREATE INDEX IF NOT EXISTS idx_puzzles_created_at ON puzzles(created_at);
            CREATE INDEX IF NOT EXISTS idx_puzzles_clue_count ON puzzles(clue_count);
            CREATE INDEX IF NOT EXISTS idx_puzzles_solvability ON puzzles(solvability);
            CREATE INDEX IF NOT EXISTS idx_puzzles_hardest ON puzzles(hardest_technique);

            CREATE TABLE IF NOT EXISTS rescan_runs (
                run_id INTEGER PRIMARY KEY CHECK (run_id = 1),
                status TEXT NOT NULL,
                pause_requested INTEGER NOT NULL DEFAULT 0,
                catalog_stamp TEXT NOT NULL,
                target TEXT NOT NULL,
                force INTEGER NOT NULL DEFAULT 0,
                cursor_rowid INTEGER NOT NULL DEFAULT 0,
                updated INTEGER NOT NULL DEFAULT 0,
                unfinished INTEGER NOT NULL DEFAULT 0,
                skipped INTEGER NOT NULL DEFAULT 0,
                errors INTEGER NOT NULL DEFAULT 0,
                last_error TEXT,
                last_error_puzzle_id TEXT,
                updated_at TEXT NOT NULL
            );
            ",
        )?;
        self.conn.execute(
            "INSERT INTO schema_meta (key, value) VALUES ('version', '1')
             ON CONFLICT(key) DO UPDATE SET value = '2'",
            [],
        )?;
        self.migrate_candidate_bytes()?;
        self.ensure_hardest_column()?;
        self.ensure_rescan_error_puzzle()?;
        Ok(())
    }

    fn ensure_rescan_error_puzzle(&self) -> Result<(), Error> {
        let mut stmt = self.conn.prepare("PRAGMA table_info(rescan_runs)")?;
        let names: Vec<String> = stmt
            .query_map([], |row| row.get(1))?
            .collect::<Result<Vec<_>, _>>()?;
        if !names.is_empty() && !names.iter().any(|name| name == "last_error_puzzle_id") {
            self.conn.execute(
                "ALTER TABLE rescan_runs ADD COLUMN last_error_puzzle_id TEXT",
                [],
            )?;
        }
        Ok(())
    }

    fn ensure_hardest_column(&self) -> Result<(), Error> {
        let mut stmt = self.conn.prepare("PRAGMA table_info(puzzles)")?;
        let names: Vec<String> = stmt
            .query_map([], |row| row.get(1))?
            .collect::<Result<Vec<_>, _>>()?;
        if !names.iter().any(|name| name == "hardest_technique") {
            self.conn
                .execute("ALTER TABLE puzzles ADD COLUMN hardest_technique TEXT", [])?;
        }
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_puzzles_hardest ON puzzles(hardest_technique)",
            [],
        )?;
        Ok(())
    }

    /// Phase 1 stored 81 candidate bytes, which cannot hold digit 9 (bit 8).
    /// Expand each stored byte into a little-endian u16 so a snapshot has 162 bytes.
    fn migrate_candidate_bytes(&self) -> Result<(), Error> {
        let sql: Option<String> = self
            .conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'steps'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let Some(sql) = sql else {
            return Ok(());
        };
        if !sql.contains("length(candidates_after) = 81") {
            return Ok(());
        }
        self.conn.execute_batch(
            "
            CREATE TABLE steps_v2 (
                puzzle_id TEXT NOT NULL REFERENCES puzzles(puzzle_id) ON DELETE CASCADE,
                step_index INTEGER NOT NULL CHECK (step_index >= 0),
                skill_id TEXT NOT NULL,
                template_id TEXT,
                facts_json TEXT NOT NULL,
                pattern_json TEXT NOT NULL,
                placements_json TEXT NOT NULL,
                eliminations_json TEXT NOT NULL,
                reason_short TEXT NOT NULL,
                reason_detailed TEXT NOT NULL,
                reason_observation TEXT NOT NULL,
                reason_deduction TEXT NOT NULL,
                reason_action TEXT NOT NULL,
                candidates_after BLOB NOT NULL CHECK (length(candidates_after) = 162),
                PRIMARY KEY (puzzle_id, step_index)
            );
            ",
        )?;
        let mut select = self.conn.prepare(
            "SELECT puzzle_id, step_index, skill_id, template_id, facts_json, pattern_json,
                    placements_json, eliminations_json, reason_short, reason_detailed,
                    reason_observation, reason_deduction, reason_action, candidates_after
             FROM steps",
        )?;
        let rows = select.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, String>(11)?,
                row.get::<_, String>(12)?,
                row.get::<_, Vec<u8>>(13)?,
            ))
        })?;
        let mut pending = Vec::new();
        for row in rows {
            pending.push(row?);
        }
        drop(select);
        for (
            puzzle_id,
            step_index,
            skill_id,
            template_id,
            facts,
            pattern,
            placements,
            eliminations,
            short,
            detailed,
            observation,
            deduction,
            action,
            candidates,
        ) in pending
        {
            let packed = if candidates.len() == 162 {
                candidates
            } else {
                pack_candidates(&unpack_candidates(&candidates)?)
            };
            self.conn.execute(
                "INSERT INTO steps_v2 (
                    puzzle_id, step_index, skill_id, template_id, facts_json, pattern_json,
                    placements_json, eliminations_json, reason_short, reason_detailed,
                    reason_observation, reason_deduction, reason_action, candidates_after
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    puzzle_id,
                    step_index,
                    skill_id,
                    template_id,
                    facts,
                    pattern,
                    placements,
                    eliminations,
                    short,
                    detailed,
                    observation,
                    deduction,
                    action,
                    packed,
                ],
            )?;
        }
        self.conn.execute_batch(
            "
            DROP TABLE steps;
            ALTER TABLE steps_v2 RENAME TO steps;
            ",
        )?;
        Ok(())
    }
}

const PUZZLE_FILTER: &str = "
clue_count >= :clue_min AND clue_count <= :clue_max
AND (:created_after IS NULL OR created_at >= :created_after)
AND (:created_before IS NULL OR created_at <= :created_before)
AND (
    :skills_mode = 'any'
    OR (:skills_mode = 'unset' AND skills_used IS NULL)
    OR (:skills_mode = 'equals' AND skills_used = :skills_value)
    OR (:skills_mode = 'contains' AND skills_used LIKE :skills_like ESCAPE '\\')
)
AND (
    :solv_mode = 'any'
    OR (:solv_mode = 'unset' AND solvability IS NULL)
    OR (:solv_mode = 'equals' AND solvability = :solv_value)
    OR (:solv_mode = 'contains' AND solvability LIKE :solv_like ESCAPE '\\')
)
AND (
    :hard_mode = 'any'
    OR (:hard_mode = 'unset' AND hardest_technique IS NULL)
    OR (:hard_mode = 'equals' AND hardest_technique = :hard_value)
    OR (:hard_mode = 'contains' AND hardest_technique LIKE :hard_like ESCAPE '\\')
)
";

fn filter_mode(filter: &FieldFilter) -> &'static str {
    match filter {
        FieldFilter::Any => "any",
        FieldFilter::Unset => "unset",
        FieldFilter::Equals(value) if value.is_empty() => "any",
        FieldFilter::Equals(_) => "equals",
        FieldFilter::Contains(value) if value.is_empty() => "any",
        FieldFilter::Contains(_) => "contains",
    }
}

fn filter_value(filter: &FieldFilter) -> String {
    match filter {
        FieldFilter::Equals(value) | FieldFilter::Contains(value) => value.clone(),
        FieldFilter::Any | FieldFilter::Unset => String::new(),
    }
}

fn filter_like(filter: &FieldFilter) -> String {
    match filter {
        FieldFilter::Contains(value) if !value.is_empty() => like_contains(value),
        _ => "%".to_string(),
    }
}

fn like_contains(value: &str) -> String {
    let mut pattern = String::from('%');
    for ch in value.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(ch);
    }
    pattern.push('%');
    pattern
}

struct ReadyPuzzle {
    puzzle_id: String,
    key: String,
    clue_count: u8,
}

fn validate_step(step: &Step) -> Result<(), Error> {
    crate::trace::validate_step(step)
}

fn write_step(conn: &Connection, puzzle_id: &str, step: &Step) -> Result<(), Error> {
    validate_step(step)?;
    let facts = serde_json::to_string(&step.facts)?;
    let pattern = serde_json::to_string(&step.pattern)?;
    let placements = serde_json::to_string(&step.placements)?;
    let eliminations = serde_json::to_string(&step.eliminations)?;
    conn.execute(
        "INSERT INTO steps (
            puzzle_id, step_index, skill_id, template_id, facts_json, pattern_json,
            placements_json, eliminations_json, reason_short, reason_detailed,
            reason_observation, reason_deduction, reason_action, candidates_after
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            puzzle_id,
            i64::from(step.index),
            &step.skill_id,
            &step.template_id,
            facts,
            pattern,
            placements,
            eliminations,
            &step.reason.short,
            &step.reason.detailed,
            &step.reason.observation,
            &step.reason.deduction,
            &step.reason.action,
            pack_candidates(&step.candidates_after),
        ],
    )?;
    Ok(())
}

fn pack_candidates(values: &[u16]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(values.len() * 2);
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn unpack_candidates(bytes: &[u8]) -> Result<Vec<u16>, Error> {
    if bytes.len() == 81 {
        return Ok(bytes.iter().map(|byte| u16::from(*byte)).collect());
    }
    if bytes.len() != 162 {
        return Err(Error::InvalidStep(
            "candidates_after must be 81 cells".into(),
        ));
    }
    Ok(bytes
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect())
}

fn puzzle_id(canonical: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(canonical.as_bytes());
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push(HEX[(byte >> 4) as usize] as char);
        hex.push(HEX[(byte & 0x0f) as usize] as char);
    }
    hex
}

fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    format_unix_utc(secs)
}

fn game_skill_index(hardest: Option<&str>) -> Option<usize> {
    let id = hardest?.trim();
    if id.is_empty() {
        return None;
    }
    crate::catalog::GAME.iter().position(|tech| tech.id == id)
}

fn format_unix_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let tod = secs % 86_400;
    let hour = tod / 3_600;
    let minute = (tod % 3_600) / 60;
    let second = tod % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant's `civil_from_days`, days relative to 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    (year, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::fill_grid;
    use crate::grid::{sample_solution, Grid};
    use crate::symmetry::{relabel, transpose};
    use crate::trace::{PatternCell, Placement, Reason};
    use crate::Puzzle;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    fn temp_db(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "sudoku-bank-{name}-{}-{}.sqlite",
            std::process::id(),
            name.len()
        ))
    }

    fn cleanup(path: &Path) {
        let text = path.to_string_lossy().to_string();
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(format!("{text}-wal"));
        let _ = std::fs::remove_file(format!("{text}-shm"));
    }

    fn complete_puzzle() -> Puzzle {
        let solution = sample_solution();
        Puzzle {
            givens: solution,
            solution,
        }
    }

    #[test]
    fn epoch_formats_as_utc() {
        assert_eq!(format_unix_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_unix_utc(86_400), "1970-01-02T00:00:00Z");
    }

    #[test]
    fn stores_without_skill_or_score_and_skips_an_isomorphic_copy() {
        let path = temp_db("dedup");
        let mut bank = Bank::open(&path).unwrap();
        let puzzle = complete_puzzle();
        let stored = bank.insert_puzzle(&puzzle).unwrap();
        let InsertResult::Stored {
            puzzle_id,
            clue_count,
        } = stored
        else {
            panic!("expected a new row");
        };
        assert_eq!(clue_count, 81);

        let record = bank.get(&puzzle_id).unwrap().unwrap();
        assert!(record.solvability.is_none());
        assert!(record.skills_used.is_none());
        assert!(record.trace_catalog_rev.is_none());
        assert_eq!(record.givens, puzzle.givens.to_line());
        assert_eq!(record.solution, puzzle.solution.to_line());
        assert_eq!(record.clue_count, 81);

        let mut map = [0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9];
        map[1] = 2;
        map[2] = 1;
        let twisted_grid = relabel(&transpose(&puzzle.solution), &map).unwrap();
        assert_ne!(twisted_grid.to_line(), puzzle.solution.to_line());
        let twisted = Puzzle {
            givens: twisted_grid,
            solution: twisted_grid,
        };
        let duplicate = bank.insert_puzzle(&twisted).unwrap();
        assert_eq!(
            duplicate,
            InsertResult::Duplicate {
                puzzle_id: puzzle_id.clone(),
                clue_count: 81,
            }
        );
        assert_eq!(bank.puzzle_count().unwrap(), 1);

        let names = column_names(&bank, "puzzles");
        assert_eq!(
            names,
            vec![
                "puzzle_id",
                "givens",
                "solution",
                "canonical_key",
                "clue_count",
                "created_at",
                "trace_catalog_rev",
                "skills_used",
                "solvability",
                "hardest_technique",
            ]
        );
        for banned in ["score", "difficulty", "hardest", "band", "technique"] {
            assert!(!names.iter().any(|name| name == banned));
        }
        let bad = bank.conn.execute(
            "UPDATE puzzles SET solvability = 'hard' WHERE puzzle_id = ?1",
            params![puzzle_id],
        );
        assert!(bad.is_err());

        drop(bank);
        cleanup(&path);
    }

    #[test]
    fn rejects_a_puzzle_that_is_not_unique() {
        let path = temp_db("ambiguous");
        let mut bank = Bank::open(&path).unwrap();
        let mut rng = StdRng::seed_from_u64(1);
        let first = fill_grid(&mut rng).unwrap();
        let second = fill_grid(&mut rng).unwrap();
        assert_ne!(first, second);
        let mut givens = Grid::empty();
        for index in 0..81 {
            if first.cells()[index] == second.cells()[index] {
                givens.set_index(index, first.cells()[index]);
            }
        }
        let err = bank
            .insert_puzzle(&Puzzle {
                givens,
                solution: first,
            })
            .unwrap_err();
        assert!(matches!(err, Error::NotUnique { found: 2 }));
        assert_eq!(bank.puzzle_count().unwrap(), 0);
        drop(bank);
        cleanup(&path);
    }

    #[test]
    fn rejects_a_solution_that_disagrees_with_the_givens() {
        let path = temp_db("mismatch");
        let mut bank = Bank::open(&path).unwrap();
        let solution = sample_solution();
        let mut givens = solution;
        let digit = givens.cell(0, 0);
        givens.set(0, 0, if digit == 1 { 2 } else { 1 });
        let err = bank
            .insert_puzzle(&Puzzle { givens, solution })
            .unwrap_err();
        assert!(matches!(err, Error::InvalidPuzzle(_)));
        drop(bank);
        cleanup(&path);
    }

    #[test]
    fn trace_step_roundtrip_requires_a_complete_reason() {
        let path = temp_db("trace");
        let mut bank = Bank::open(&path).unwrap();
        let InsertResult::Stored { puzzle_id, .. } =
            bank.insert_puzzle(&complete_puzzle()).unwrap()
        else {
            panic!("expected insert");
        };

        let mut candidates = vec![0u16; 81];
        candidates[0] = 1 << 4;
        let step = Step {
            index: 0,
            skill_id: "naked_single".into(),
            template_id: "naked_single.standard".into(),
            facts: serde_json::json!({"cell": "R1C1", "digit": 5}),
            pattern: vec![PatternCell {
                r: 0,
                c: 0,
                role: "placement".into(),
                notes: vec![5],
            }],
            placements: vec![Placement { r: 0, c: 0, d: 5 }],
            eliminations: vec![],
            reason: Reason {
                short: "R1C1 can only be 5.".into(),
                detailed: "Every other digit is already used in the row, column, or box.".into(),
                observation: "R1C1 has only 5 left in its notes.".into(),
                deduction: "A cell with one candidate must be that digit.".into(),
                action: "Place 5 in R1C1.".into(),
            },
            candidates_after: candidates,
        };
        bank.insert_step(&puzzle_id, &step).unwrap();
        assert_eq!(bank.steps(&puzzle_id).unwrap(), vec![step.clone()]);

        let mut empty_reason = step.clone();
        empty_reason.index = 1;
        empty_reason.reason.observation.clear();
        assert!(matches!(
            bank.insert_step(&puzzle_id, &empty_reason),
            Err(Error::InvalidStep(_))
        ));
        assert_eq!(bank.steps(&puzzle_id).unwrap().len(), 1);

        let step_names = column_names(&bank, "steps");
        assert!(step_names.contains(&"facts_json".to_string()));
        assert!(step_names.contains(&"reason_observation".to_string()));
        assert!(step_names.contains(&"candidates_after".to_string()));
        assert!(step_names.contains(&"pattern_json".to_string()));

        drop(bank);
        cleanup(&path);
    }

    #[test]
    fn list_filters_by_clues_time_and_stored_text_newest_first() {
        let path = temp_db("list");
        let mut bank = Bank::open(&path).unwrap();
        let InsertResult::Stored {
            puzzle_id: older, ..
        } = bank.insert_puzzle(&complete_puzzle()).unwrap()
        else {
            panic!("expected the full puzzle to be stored");
        };
        let mut rng = StdRng::seed_from_u64(2);
        let solution = fill_grid(&mut rng).unwrap();
        let mut givens = solution;
        givens.clear_index(0);
        let InsertResult::Stored {
            puzzle_id: newer, ..
        } = bank.insert_puzzle(&Puzzle { givens, solution }).unwrap()
        else {
            panic!("expected the 80-clue puzzle to be stored");
        };
        bank.conn
            .execute(
                "UPDATE puzzles SET created_at = '2020-01-01T00:00:00Z' WHERE puzzle_id = ?1",
                params![older],
            )
            .unwrap();
        bank.conn
            .execute(
                "UPDATE puzzles SET created_at = '2024-06-01T00:00:00Z', skills_used = '100%', solvability = 'game' WHERE puzzle_id = ?1",
                params![newer],
            )
            .unwrap();

        let page = bank.list_puzzles(&PuzzleQuery::default()).unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.puzzles[0].puzzle_id, newer);
        assert_eq!(page.puzzles[1].puzzle_id, older);
        assert_eq!(page.puzzles[0].clue_count, 80);
        assert_eq!(page.puzzles[0].step_count, 0);

        let mut clues = PuzzleQuery::default();
        clues.clue_min = 81;
        assert_eq!(
            bank.list_puzzles(&clues).unwrap().puzzles[0].puzzle_id,
            older
        );

        let mut dated = PuzzleQuery::default();
        dated.created_after = Some("2024-01-01T00:00:00Z".into());
        assert_eq!(
            bank.list_puzzles(&dated).unwrap().puzzles[0].puzzle_id,
            newer
        );

        let mut skills = PuzzleQuery::default();
        skills.skills_used = FieldFilter::Contains("100%".into());
        assert_eq!(bank.list_puzzles(&skills).unwrap().total, 1);
        skills.skills_used = FieldFilter::Contains("100".into());
        assert_eq!(bank.list_puzzles(&skills).unwrap().total, 1);
        skills.skills_used = FieldFilter::Unset;
        let unset = bank.list_puzzles(&skills).unwrap();
        assert_eq!(unset.total, 1);
        assert_eq!(unset.puzzles[0].puzzle_id, older);

        let mut solvability = PuzzleQuery::default();
        solvability.solvability = FieldFilter::Equals("game".into());
        assert_eq!(bank.list_puzzles(&solvability).unwrap().total, 1);
        solvability.solvability = FieldFilter::Equals("appendix".into());
        assert_eq!(bank.list_puzzles(&solvability).unwrap().total, 0);

        let mut technique = PuzzleQuery::default();
        technique.hardest_technique = FieldFilter::Contains("naked_single".into());
        assert_eq!(bank.list_puzzles(&technique).unwrap().total, 0);
        technique.hardest_technique = FieldFilter::Unset;
        assert_eq!(bank.list_puzzles(&technique).unwrap().total, 2);

        let mut wide = PuzzleQuery::default();
        wide.limit = 500;
        assert_eq!(bank.list_puzzles(&wide).unwrap().limit, 100);
        wide.limit = 0;
        assert_eq!(bank.list_puzzles(&wide).unwrap().limit, 24);

        let mut backwards = PuzzleQuery::default();
        backwards.clue_min = 40;
        backwards.clue_max = 10;
        assert!(matches!(
            bank.list_puzzles(&backwards),
            Err(Error::InvalidQuery(_))
        ));

        assert_eq!(like_contains("100%"), "%100\\%%");
        assert_eq!(like_contains("a_b"), "%a\\_b%");

        drop(bank);
        cleanup(&path);
    }

    #[test]
    fn technique_stats_counts_each_puzzle_in_exactly_one_bucket() {
        let path = temp_db("stats");
        let mut bank = Bank::open(&path).unwrap();
        let mut ids = Vec::new();
        for seed in [11_u64, 22, 33, 44, 55, 66, 77, 88, 99] {
            let mut rng = StdRng::seed_from_u64(seed);
            let solution = fill_grid(&mut rng).unwrap();
            let InsertResult::Stored { puzzle_id, .. } = bank
                .insert_puzzle(&Puzzle {
                    givens: solution,
                    solution,
                })
                .unwrap()
            else {
                panic!("seed {seed} was not a new puzzle");
            };
            ids.push(puzzle_id);
        }
        let labels = [
            ("game", Some("naked_single")),
            ("game", Some("naked_single")),
            ("game", Some("xy_chain")),
            ("engine_only", Some("naked_single")),
            ("engine_only", Some("dlx_csp")),
            ("game", Some("dlx_csp")),
            ("game", None),
            ("appendix", Some("xy_chain")),
        ];
        for (id, (solvability, technique)) in ids.iter().zip(labels) {
            bank.conn
                .execute(
                    "UPDATE puzzles SET solvability = ?2, hardest_technique = ?3 WHERE puzzle_id = ?1",
                    params![id, solvability, technique],
                )
                .unwrap();
        }

        let stats = bank.technique_stats().unwrap();
        assert_eq!(stats.total, 9);
        assert_eq!(stats.techniques.len(), crate::catalog::GAME.len());
        assert_eq!(
            stats
                .techniques
                .iter()
                .map(|row| row.skill_id.as_str())
                .collect::<Vec<_>>(),
            crate::catalog::GAME
                .iter()
                .map(|tech| tech.id)
                .collect::<Vec<_>>()
        );
        assert!(stats.techniques.iter().all(|row| row.skill_id != "dlx_csp"));
        let count = |id: &str| {
            stats
                .techniques
                .iter()
                .find(|row| row.skill_id == id)
                .unwrap()
                .count
        };
        assert_eq!(count("naked_single"), 2);
        assert_eq!(count("xy_chain"), 1);
        assert_eq!(count("full_house"), 0);
        assert_eq!(stats.unsolved_by_skills, 2);
        assert_eq!(stats.not_stored, 4);
        let summed = stats.techniques.iter().map(|row| row.count).sum::<i64>()
            + stats.unsolved_by_skills
            + stats.not_stored;
        assert_eq!(summed, stats.total);

        drop(bank);
        cleanup(&path);
    }

    fn column_names(bank: &Bank, table: &str) -> Vec<String> {
        let sql = format!("PRAGMA table_info({table})");
        let mut stmt = bank.conn.prepare(&sql).unwrap();
        stmt.query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    }
}
