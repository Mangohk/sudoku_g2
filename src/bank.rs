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

use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, TransactionBehavior};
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
    /// Statistics bucket. `None` leaves the list unfiltered by class.
    /// A game skill id is `solvability = game` with that hardest technique.
    /// `unsolved_by_skills` is `engine_only`. `not_stored` is every other row.
    pub classification: Option<String>,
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
            classification: None,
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
        let tx = self.conn.transaction()?;
        tx.execute(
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
        // No solvability yet, so the new row is the not-stored bucket.
        add_stat(&tx, None, None)?;
        tx.commit()?;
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
        add_stat(
            &tx,
            Some(solved.solvability),
            solved.hardest_technique.as_deref(),
        )?;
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
        let (old_solvability, old_hardest): (Option<String>, Option<String>) = tx.query_row(
            "SELECT solvability, hardest_technique FROM puzzles WHERE puzzle_id = ?1",
            params![puzzle_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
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
        move_stat(
            &tx,
            old_solvability.as_deref(),
            old_hardest.as_deref(),
            Some(solved.solvability),
            solved.hardest_technique.as_deref(),
        )?;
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

    /// List one page of stored puzzles, newest first.
    ///
    /// `hardest_technique`, `skills_used`, and `solvability` match the stored
    /// text. A null value is included only for [`FieldFilter::Any`] or
    /// [`FieldFilter::Unset`].
    ///
    /// The page statement does not count steps. A correlated `COUNT(*)` on
    /// `steps` in the select list is evaluated before `LIMIT`, and the default
    /// clue range `0..=81` sends SQLite through `idx_puzzles_clue_count` and a
    /// sort of the whole bank. Vacuous filters are omitted so the default page
    /// is a short walk of `idx_puzzles_created_at`. Step totals are read
    /// afterwards, and only for the rows on this page. The pager total is a
    /// separate `COUNT(*)` on `puzzles`.
    ///
    /// [`PuzzleQuery::classification`] uses the same buckets as
    /// [`Self::technique_stats`]: a catalog skill is game solvability with that
    /// hardest technique, `unsolved_by_skills` is `engine_only`, and
    /// `not_stored` is every other row. The class predicate is applied in SQL
    /// before `LIMIT`. It does not walk the bank in Rust and it does not count
    /// steps for the class.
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
        let (where_clause, args) = puzzle_where(query)?;
        let total: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM puzzles{where_clause}"),
            params_from_iter(args.iter()),
            |row| row.get(0),
        )?;

        let mut page_args = args;
        page_args.push(Value::Integer(i64::from(limit)));
        page_args.push(Value::Integer(i64::from(query.offset)));
        let mut stmt = self.conn.prepare(&list_page_sql(&where_clause))?;
        let rows = stmt.query_map(params_from_iter(page_args.iter()), |row| {
            Ok(PuzzleSummary {
                puzzle_id: row.get(0)?,
                givens: row.get(1)?,
                clue_count: row.get::<_, i64>(2)? as u8,
                created_at: row.get(3)?,
                skills_used: row.get(4)?,
                solvability: row.get(5)?,
                hardest_technique: row.get(6)?,
                step_count: 0,
            })
        })?;
        let mut puzzles = rows.collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let counts = step_counts(
            &self.conn,
            &puzzles
                .iter()
                .map(|puzzle| puzzle.puzzle_id.clone())
                .collect::<Vec<_>>(),
        )?;
        for puzzle in &mut puzzles {
            if let Some(count) = counts.get(&puzzle.puzzle_id) {
                puzzle.step_count = *count;
            }
        }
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
    /// Reads the stored `puzzle_stats` rows. Those rows are updated in the
    /// same transaction as intake and as any later change to `solvability` or
    /// `hardest_technique`, and they are filled from the puzzles already in
    /// the file the first time an older database is opened.
    ///
    /// `techniques` is the 32 game skills in catalog order, including zeros.
    /// `dlx_csp` is not a skill bucket. `engine_only` rows are counted only in
    /// `unsolved_by_skills`, even when `hardest_technique` names a game skill
    /// that ran before the fallback.
    pub fn technique_stats(&self) -> Result<TechniqueStats, Error> {
        let mut stmt = self
            .conn
            .prepare("SELECT bucket, count FROM puzzle_stats")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        let mut stored = HashMap::new();
        for row in rows {
            let (bucket, count) = row?;
            stored.insert(bucket, count);
        }
        let techniques = crate::catalog::GAME
            .iter()
            .map(|tech| TechniqueCount {
                skill_id: tech.id.to_string(),
                count: stored.get(tech.id).copied().unwrap_or(0),
            })
            .collect::<Vec<_>>();
        let unsolved_by_skills = stored.get(STATS_UNSOLVED).copied().unwrap_or(0);
        let not_stored = stored.get(STATS_NOT_STORED).copied().unwrap_or(0);
        let total =
            techniques.iter().map(|row| row.count).sum::<i64>() + unsolved_by_skills + not_stored;
        Ok(TechniqueStats {
            total,
            techniques,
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
        self.ensure_puzzle_stats()?;
        Ok(())
    }

    /// Create `puzzle_stats` and, the first time, fill it from `puzzles`.
    ///
    /// Later opens only check the marker. Rebuilding on every open would scan
    /// the bank again on each `/api/stats` request, because the server opens
    /// the database per request.
    fn ensure_puzzle_stats(&self) -> Result<(), Error> {
        self.conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS puzzle_stats (
                bucket TEXT PRIMARY KEY,
                count INTEGER NOT NULL CHECK (count >= 0)
            );
            ",
        )?;
        if self.stats_ready()? {
            return Ok(());
        }
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        if stats_ready_on(&tx)? {
            tx.commit()?;
            return Ok(());
        }
        rebuild_puzzle_stats(&tx)?;
        tx.commit()?;
        Ok(())
    }

    fn stats_ready(&self) -> Result<bool, Error> {
        stats_ready_on(&self.conn)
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

const STATS_READY_KEY: &str = "puzzle_stats";
const STATS_UNSOLVED: &str = "unsolved_by_skills";
const STATS_NOT_STORED: &str = "not_stored";

/// `WHERE` fragment, including the leading space, or empty when every puzzle matches.
///
/// A clue range of 0 through 81 is omitted. It matches the column check, but
/// SQLite still picks `idx_puzzles_clue_count` and then sorts. The same is
/// true of `(:param IS NULL OR column ...)` predicates: the planner cannot
/// see that the bound value makes them vacuous.
fn puzzle_where(query: &PuzzleQuery) -> Result<(String, Vec<Value>), Error> {
    let mut preds = Vec::new();
    let mut args = Vec::new();
    if query.clue_min > 0 || query.clue_max < 81 {
        preds.push("clue_count >= ? AND clue_count <= ?".to_string());
        args.push(Value::Integer(i64::from(query.clue_min)));
        args.push(Value::Integer(i64::from(query.clue_max)));
    }
    if let Some(after) = &query.created_after {
        preds.push("created_at >= ?".to_string());
        args.push(Value::Text(after.clone()));
    }
    if let Some(before) = &query.created_before {
        preds.push("created_at <= ?".to_string());
        args.push(Value::Text(before.clone()));
    }
    push_text_filter(&mut preds, &mut args, "skills_used", &query.skills_used);
    push_text_filter(&mut preds, &mut args, "solvability", &query.solvability);
    push_text_filter(
        &mut preds,
        &mut args,
        "hardest_technique",
        &query.hardest_technique,
    );
    if let Some(class) = &query.classification {
        let class = canonical_classification(class)
            .ok_or_else(|| Error::InvalidQuery(CLASSIFICATION_ERROR.into()))?;
        push_classification(&mut preds, &mut args, class);
    }
    if preds.is_empty() {
        Ok((String::new(), args))
    } else {
        Ok((format!(" WHERE {}", preds.join(" AND ")), args))
    }
}

/// Same bucket names the statistics table uses. A game skill id must match the
/// catalog exactly after trimming. `dlx_csp` is not a class.
pub(crate) fn canonical_classification(value: &str) -> Option<&'static str> {
    let value = value.trim();
    if value == STATS_UNSOLVED {
        return Some(STATS_UNSOLVED);
    }
    if value == STATS_NOT_STORED {
        return Some(STATS_NOT_STORED);
    }
    crate::catalog::GAME
        .iter()
        .find(|tech| tech.id == value)
        .map(|tech| tech.id)
}

pub(crate) const CLASSIFICATION_ERROR: &str =
    "classification must be a game skill, unsolved_by_skills, or not_stored";

fn push_classification(preds: &mut Vec<String>, args: &mut Vec<Value>, class: &str) {
    match class {
        STATS_UNSOLVED => preds.push("solvability = 'engine_only'".to_string()),
        STATS_NOT_STORED => {
            let marks = vec!["?"; crate::catalog::GAME.len()].join(", ");
            preds.push(format!(
                "(solvability IS NULL \
                 OR solvability = 'appendix' \
                 OR (solvability = 'game' AND (hardest_technique IS NULL \
                     OR hardest_technique NOT IN ({marks}))) \
                 OR (solvability IS NOT NULL \
                     AND solvability NOT IN ('game', 'appendix', 'engine_only')))"
            ));
            for tech in crate::catalog::GAME {
                args.push(Value::Text(tech.id.to_string()));
            }
        }
        skill => {
            preds.push("solvability = 'game' AND hardest_technique = ?".to_string());
            args.push(Value::Text(skill.to_string()));
        }
    }
}

fn push_text_filter(
    preds: &mut Vec<String>,
    args: &mut Vec<Value>,
    column: &str,
    filter: &FieldFilter,
) {
    match filter {
        FieldFilter::Any => {}
        FieldFilter::Unset => preds.push(format!("{column} IS NULL")),
        FieldFilter::Equals(value) if value.is_empty() => {}
        FieldFilter::Equals(value) => {
            preds.push(format!("{column} = ?"));
            args.push(Value::Text(value.clone()));
        }
        FieldFilter::Contains(value) if value.is_empty() => {}
        FieldFilter::Contains(value) => {
            preds.push(format!("{column} LIKE ? ESCAPE '\\'"));
            args.push(Value::Text(like_contains(value)));
        }
    }
}

fn list_page_sql(where_clause: &str) -> String {
    format!(
        "SELECT puzzle_id, givens, clue_count, created_at, skills_used, solvability,
                hardest_technique
         FROM puzzles{where_clause}
         ORDER BY created_at DESC, rowid DESC
         LIMIT ? OFFSET ?"
    )
}

fn step_counts(conn: &Connection, ids: &[String]) -> Result<HashMap<String, u64>, Error> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut sql = String::from("SELECT puzzle_id, COUNT(*) FROM steps WHERE puzzle_id IN (");
    for (index, _) in ids.iter().enumerate() {
        if index > 0 {
            sql.push(',');
        }
        sql.push('?');
    }
    sql.push_str(") GROUP BY puzzle_id");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(ids.iter()), |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64))
    })?;
    let mut counts = HashMap::new();
    for row in rows {
        let (id, count) = row?;
        counts.insert(id, count);
    }
    Ok(counts)
}

fn stats_ready_on(conn: &Connection) -> Result<bool, Error> {
    let value: Option<String> = conn
        .query_row(
            "SELECT value FROM schema_meta WHERE key = ?1",
            params![STATS_READY_KEY],
            |row| row.get(0),
        )
        .optional()?;
    Ok(value.as_deref() == Some("ready"))
}

fn stats_buckets() -> Vec<&'static str> {
    let mut buckets: Vec<&str> = crate::catalog::GAME.iter().map(|tech| tech.id).collect();
    buckets.push(STATS_UNSOLVED);
    buckets.push(STATS_NOT_STORED);
    buckets
}

/// One bucket per puzzle. `engine_only` is never also a game skill, and
/// `dlx_csp` is never a hardest-technique bucket.
fn stats_bucket(solvability: Option<&str>, hardest: Option<&str>) -> &'static str {
    match solvability {
        Some("engine_only") => STATS_UNSOLVED,
        Some("game") => match game_skill_index(hardest) {
            Some(index) => crate::catalog::GAME[index].id,
            None => STATS_NOT_STORED,
        },
        _ => STATS_NOT_STORED,
    }
}

fn add_stat(
    conn: &Connection,
    solvability: Option<&str>,
    hardest: Option<&str>,
) -> Result<(), Error> {
    adjust_stat(conn, stats_bucket(solvability, hardest), 1)
}

fn move_stat(
    conn: &Connection,
    from_solvability: Option<&str>,
    from_hardest: Option<&str>,
    to_solvability: Option<&str>,
    to_hardest: Option<&str>,
) -> Result<(), Error> {
    let from = stats_bucket(from_solvability, from_hardest);
    let to = stats_bucket(to_solvability, to_hardest);
    if from == to {
        return Ok(());
    }
    adjust_stat(conn, from, -1)?;
    adjust_stat(conn, to, 1)?;
    Ok(())
}

fn adjust_stat(conn: &Connection, bucket: &str, delta: i64) -> Result<(), Error> {
    if delta == 0 {
        return Ok(());
    }
    let changed = conn.execute(
        "UPDATE puzzle_stats SET count = count + ?1 WHERE bucket = ?2",
        params![delta, bucket],
    )?;
    if changed != 1 {
        return Err(Error::InvalidQuery(format!(
            "statistics bucket {bucket} is missing"
        )));
    }
    Ok(())
}

fn rebuild_puzzle_stats(conn: &Connection) -> Result<(), Error> {
    let mut grouped = Vec::new();
    {
        let mut stmt = conn.prepare(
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
        for row in rows {
            grouped.push(row?);
        }
    }
    let mut counts: HashMap<&str, i64> = stats_buckets()
        .into_iter()
        .map(|bucket| (bucket, 0))
        .collect();
    for (solvability, hardest, count) in grouped {
        let bucket = stats_bucket(solvability.as_deref(), hardest.as_deref());
        let Some(slot) = counts.get_mut(bucket) else {
            return Err(Error::InvalidQuery(format!(
                "statistics bucket {bucket} is missing"
            )));
        };
        *slot += count;
    }
    conn.execute("DELETE FROM puzzle_stats", [])?;
    for (bucket, count) in counts {
        conn.execute(
            "INSERT INTO puzzle_stats (bucket, count) VALUES (?1, ?2)",
            params![bucket, count],
        )?;
    }
    conn.execute(
        "INSERT INTO schema_meta (key, value) VALUES (?1, 'ready')
         ON CONFLICT(key) DO UPDATE SET value = 'ready'",
        params![STATS_READY_KEY],
    )?;
    Ok(())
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
    fn list_page_is_capped_and_reads_only_that_page() {
        let path = temp_db("page");
        let mut bank = Bank::open(&path).unwrap();
        let mut ids = Vec::new();
        for (index, seed) in [3_u64, 4, 5, 6, 7].into_iter().enumerate() {
            let mut rng = StdRng::seed_from_u64(seed);
            let solution = fill_grid(&mut rng).unwrap();
            let mut givens = solution;
            if index % 2 == 1 {
                givens.clear_index(0);
            }
            let InsertResult::Stored { puzzle_id, .. } =
                bank.insert_puzzle(&Puzzle { givens, solution }).unwrap()
            else {
                panic!("seed {seed} was already stored");
            };
            bank.conn
                .execute(
                    "UPDATE puzzles SET created_at = ?1 WHERE puzzle_id = ?2",
                    params![format!("2024-01-0{}T00:00:00Z", index + 1), puzzle_id],
                )
                .unwrap();
            let steps = [0_u32, 2, 0, 1, 3][index];
            for step_index in 0..steps {
                let mut step = listed_step();
                step.index = step_index;
                bank.insert_step(&puzzle_id, &step).unwrap();
            }
            ids.push(puzzle_id);
        }
        // Newest first: ids[4], ids[3], ids[2], ids[1], ids[0].
        let (clause, args) = puzzle_where(&PuzzleQuery::default()).unwrap();
        assert!(clause.is_empty(), "{clause}");
        let plan = explain_page(bank.connection(), &clause, &args);
        assert!(
            plan.contains("idx_puzzles_created_at"),
            "default page should walk the created_at index:\n{plan}"
        );
        assert!(
            !plan.to_ascii_lowercase().contains("steps"),
            "default page should not count steps:\n{plan}"
        );
        assert!(
            !plan.contains("TEMP B-TREE"),
            "default page should not sort the bank:\n{plan}"
        );

        let mut wide = PuzzleQuery::default();
        wide.limit = 100;
        assert_eq!(bank.list_puzzles(&wide).unwrap().limit, 100);
        wide.limit = 101;
        assert_eq!(bank.list_puzzles(&wide).unwrap().limit, 100);
        wide.limit = 500;
        let capped = bank.list_puzzles(&wide).unwrap();
        assert_eq!(capped.limit, 100);
        assert_eq!(capped.puzzles.len(), 5);
        assert_eq!(capped.puzzles[0].puzzle_id, ids[4]);
        assert_eq!(capped.puzzles[0].step_count, 3);

        let mut page = PuzzleQuery::default();
        page.limit = 2;
        page.offset = 2;
        let middle = bank.list_puzzles(&page).unwrap();
        assert_eq!(middle.total, 5);
        assert_eq!(middle.limit, 2);
        assert_eq!(middle.offset, 2);
        assert_eq!(middle.puzzles.len(), 2);
        assert_eq!(middle.puzzles[0].puzzle_id, ids[2]);
        assert_eq!(middle.puzzles[0].clue_count, 81);
        assert_eq!(middle.puzzles[0].step_count, 0);
        assert_eq!(middle.puzzles[1].puzzle_id, ids[1]);
        assert_eq!(middle.puzzles[1].clue_count, 80);
        assert_eq!(middle.puzzles[1].step_count, 2);

        page.offset = 10;
        let past = bank.list_puzzles(&page).unwrap();
        assert!(past.puzzles.is_empty());
        assert_eq!(past.total, 5);
        assert_eq!(past.offset, 10);

        let mut clues = PuzzleQuery::default();
        clues.clue_min = 80;
        clues.clue_max = 80;
        clues.limit = 1;
        clues.offset = 1;
        let (clue_clause, clue_args) = puzzle_where(&clues).unwrap();
        assert!(clue_clause.contains("clue_count"), "{clue_clause}");
        assert!(!list_page_sql(&clue_clause)
            .to_ascii_lowercase()
            .contains("steps"));
        let clue_plan = explain_page(bank.connection(), &clue_clause, &clue_args);
        assert!(
            !clue_plan.to_ascii_lowercase().contains("steps"),
            "filtered page should not count steps:\n{clue_plan}"
        );
        let only_sparse = bank.list_puzzles(&clues).unwrap();
        assert_eq!(only_sparse.total, 2);
        assert_eq!(only_sparse.puzzles.len(), 1);
        assert_eq!(only_sparse.puzzles[0].puzzle_id, ids[1]);
        assert_eq!(only_sparse.puzzles[0].step_count, 2);

        let mut dated = PuzzleQuery::default();
        dated.created_after = Some("2024-01-03T00:00:00Z".into());
        dated.limit = 1;
        dated.offset = 2;
        let third = bank.list_puzzles(&dated).unwrap();
        assert_eq!(third.total, 3);
        assert_eq!(third.puzzles.len(), 1);
        assert_eq!(third.puzzles[0].puzzle_id, ids[2]);
        assert_eq!(third.puzzles[0].step_count, 0);

        drop(bank);
        cleanup(&path);
    }

    #[test]
    fn list_classification_matches_stats_buckets_and_stays_on_one_page() {
        let path = temp_db("class-list");
        let mut bank = Bank::open(&path).unwrap();
        let mut ids = Vec::new();
        for seed in [31_u64, 32, 33, 34, 35, 36, 37, 38, 39, 40] {
            let mut rng = StdRng::seed_from_u64(seed);
            let solution = fill_grid(&mut rng).unwrap();
            let InsertResult::Stored { puzzle_id, .. } = bank
                .insert_puzzle(&Puzzle {
                    givens: solution,
                    solution,
                })
                .unwrap()
            else {
                panic!("seed {seed} was already stored");
            };
            ids.push(puzzle_id);
        }
        let game_naked = &ids[0];
        let game_chain = &ids[1];
        let engine_naked = &ids[2];
        let engine_dlx = &ids[3];
        let game_blank = &ids[4];
        let game_dlx = &ids[5];
        let plain = &ids[6];
        let appendix_naked = &ids[7];
        let engine_blank = &ids[8];
        let game_empty = &ids[9];
        bank.insert_step(game_naked, &listed_step()).unwrap();
        let rows: [(&str, &str, Option<&str>, Option<&str>); 10] = [
            (
                game_naked,
                "2024-01-02T00:00:00Z",
                Some("game"),
                Some("naked_single"),
            ),
            (
                game_chain,
                "2024-01-03T00:00:00Z",
                Some("game"),
                Some("xy_chain"),
            ),
            (
                engine_naked,
                "2024-01-04T00:00:00Z",
                Some("engine_only"),
                Some("naked_single"),
            ),
            (
                engine_dlx,
                "2024-01-05T00:00:00Z",
                Some("engine_only"),
                Some("dlx_csp"),
            ),
            (game_blank, "2024-01-06T00:00:00Z", Some("game"), None),
            (
                game_dlx,
                "2024-01-07T00:00:00Z",
                Some("game"),
                Some("dlx_csp"),
            ),
            (plain, "2024-01-01T00:00:00Z", None, None),
            (
                appendix_naked,
                "2024-01-08T00:00:00Z",
                Some("appendix"),
                Some("naked_single"),
            ),
            (
                engine_blank,
                "2024-01-09T00:00:00Z",
                Some("engine_only"),
                None,
            ),
            (game_empty, "2024-01-10T00:00:00Z", Some("game"), Some("")),
        ];
        for (id, created, solvability, hardest) in rows {
            bank.connection()
                .execute(
                    "UPDATE puzzles
                     SET created_at = ?2, solvability = ?3, hardest_technique = ?4
                     WHERE puzzle_id = ?1",
                    params![id, created, solvability, hardest],
                )
                .unwrap();
        }
        bank.connection()
            .execute("DELETE FROM schema_meta WHERE key = 'puzzle_stats'", [])
            .unwrap();
        drop(bank);
        let bank = Bank::open(&path).unwrap();
        let stats = bank.technique_stats().unwrap();
        assert_eq!(skill_count(&stats, "naked_single"), 1);
        assert_eq!(skill_count(&stats, "xy_chain"), 1);
        assert_eq!(skill_count(&stats, "full_house"), 0);
        assert_eq!(stats.unsolved_by_skills, 3);
        assert_eq!(stats.not_stored, 5);
        assert_eq!(stats.total, 10);

        let mut listed = 0_i64;
        for tech in crate::catalog::GAME {
            let page = list_class(&bank, tech.id, 100, 0);
            listed += page.total;
            assert_eq!(page.total, skill_count(&stats, tech.id));
            assert_eq!(page.puzzles.len() as i64, page.total);
            if tech.id == "naked_single" {
                assert_eq!(page.puzzles[0].puzzle_id, *game_naked);
                assert_eq!(page.puzzles[0].step_count, 1);
                assert!(page
                    .puzzles
                    .iter()
                    .all(|row| row.puzzle_id != *engine_naked));
                assert!(page
                    .puzzles
                    .iter()
                    .all(|row| row.puzzle_id != *appendix_naked));
            }
            if tech.id == "full_house" {
                assert!(page.puzzles.is_empty());
            }
        }
        let unsolved = list_class(&bank, "unsolved_by_skills", 100, 0);
        assert_eq!(unsolved.total, stats.unsolved_by_skills);
        assert_eq!(
            unsolved
                .puzzles
                .iter()
                .map(|row| row.puzzle_id.as_str())
                .collect::<Vec<_>>(),
            vec![
                engine_blank.as_str(),
                engine_dlx.as_str(),
                engine_naked.as_str()
            ]
        );
        assert!(unsolved.puzzles.iter().all(|row| row.step_count == 0));
        listed += unsolved.total;

        let not_stored = list_class(&bank, "not_stored", 100, 0);
        assert_eq!(not_stored.total, stats.not_stored);
        assert_eq!(
            not_stored
                .puzzles
                .iter()
                .map(|row| row.puzzle_id.as_str())
                .collect::<Vec<_>>(),
            vec![
                game_empty.as_str(),
                appendix_naked.as_str(),
                game_dlx.as_str(),
                game_blank.as_str(),
                plain.as_str(),
            ]
        );
        listed += not_stored.total;
        assert_eq!(listed, stats.total);

        let mut wide = class_query("naked_single");
        wide.limit = 500;
        assert_eq!(bank.list_puzzles(&wide).unwrap().limit, 100);

        let first = list_class(&bank, "unsolved_by_skills", 1, 0);
        assert_eq!(first.limit, 1);
        assert_eq!(first.total, 3);
        assert_eq!(first.puzzles.len(), 1);
        assert_eq!(first.puzzles[0].puzzle_id, *engine_blank);
        let second = list_class(&bank, "unsolved_by_skills", 1, 1);
        assert_eq!(second.offset, 1);
        assert_eq!(second.puzzles.len(), 1);
        assert_eq!(second.puzzles[0].puzzle_id, *engine_dlx);

        let (clause, args) = puzzle_where(&class_query("not_stored")).unwrap();
        assert!(!clause.to_ascii_lowercase().contains("steps"), "{clause}");
        assert!(!list_page_sql(&clause)
            .to_ascii_lowercase()
            .contains("steps"));
        let plan = explain_page(bank.connection(), &clause, &args);
        assert!(
            !plan.to_ascii_lowercase().contains("steps"),
            "a class page must not count steps before LIMIT:\n{plan}"
        );
        let (skill_clause, skill_args) = puzzle_where(&class_query("naked_single")).unwrap();
        let skill_plan = explain_page(bank.connection(), &skill_clause, &skill_args);
        assert!(
            !skill_plan.to_ascii_lowercase().contains("steps"),
            "a skill page must not count steps before LIMIT:\n{skill_plan}"
        );

        let mut unknown = class_query("dlx_csp");
        assert!(matches!(
            bank.list_puzzles(&unknown),
            Err(Error::InvalidQuery(_))
        ));
        unknown.classification = Some("nope".into());
        assert!(matches!(
            bank.list_puzzles(&unknown),
            Err(Error::InvalidQuery(_))
        ));

        drop(bank);
        cleanup(&path);
    }

    fn class_query(classification: &str) -> PuzzleQuery {
        let mut query = PuzzleQuery::default();
        query.classification = Some(classification.to_string());
        query
    }

    fn list_class(bank: &Bank, classification: &str, limit: u32, offset: u32) -> PuzzlePage {
        let mut query = class_query(classification);
        query.limit = limit;
        query.offset = offset;
        bank.list_puzzles(&query).unwrap()
    }

    #[test]
    fn stats_table_matches_classification_after_inserts_skips_and_changes() {
        let path = temp_db("stats-live");
        let mut bank = Bank::open(&path).unwrap();

        let mut rng = StdRng::seed_from_u64(4);
        let solution = fill_grid(&mut rng).unwrap();
        let mut partial_givens = solution;
        for index in [0_usize, 1, 9, 10, 80] {
            partial_givens.clear_index(index);
        }
        let partial = Puzzle {
            givens: partial_givens,
            solution,
        };
        let limited = crate::solver::SkillSolver::new(
            crate::solver::EnabledSet::only(&["full_house"]).unwrap(),
        );
        let limited_solved = limited.solve_puzzle(&partial.givens).unwrap();
        assert_eq!(limited_solved.solvability, "engine_only");
        assert_eq!(
            limited_solved.hardest_technique.as_deref(),
            Some("full_house")
        );
        let InsertResult::Stored {
            puzzle_id: partial_id,
            ..
        } = bank
            .insert_puzzle_with_trace(&partial, &limited_solved)
            .unwrap()
        else {
            panic!("expected the partial puzzle to be stored");
        };
        let after_engine = bank.technique_stats().unwrap();
        assert_eq!(after_engine, classified_from_rows(&bank));
        assert_eq!(after_engine.total, 1);
        assert_eq!(after_engine.unsolved_by_skills, 1);
        assert_eq!(skill_count(&after_engine, "full_house"), 0);
        assert_eq!(stats_total(&bank), 1);

        let duplicate = bank
            .insert_puzzle_with_trace(&partial, &limited_solved)
            .unwrap();
        assert!(matches!(duplicate, InsertResult::Duplicate { .. }));
        assert_eq!(bank.puzzle_count().unwrap(), 1);
        assert_eq!(bank.technique_stats().unwrap(), after_engine);

        let mut first_rng = StdRng::seed_from_u64(1);
        let mut second_rng = StdRng::seed_from_u64(2);
        let first = fill_grid(&mut first_rng).unwrap();
        let second = fill_grid(&mut second_rng).unwrap();
        let mut ambiguous = Grid::empty();
        for index in 0..81 {
            if first.cells()[index] == second.cells()[index] {
                ambiguous.set_index(index, first.cells()[index]);
            }
        }
        let rejected = bank.insert_puzzle(&Puzzle {
            givens: ambiguous,
            solution: first,
        });
        assert!(matches!(rejected, Err(Error::NotUnique { .. })));
        assert_eq!(bank.puzzle_count().unwrap(), 1);
        assert_eq!(bank.technique_stats().unwrap(), after_engine);

        let mut plain_rng = StdRng::seed_from_u64(8);
        let plain = fill_grid(&mut plain_rng).unwrap();
        bank.insert_puzzle(&Puzzle {
            givens: plain,
            solution: plain,
        })
        .unwrap();

        let mut game_rng = StdRng::seed_from_u64(9);
        let game_solution = fill_grid(&mut game_rng).unwrap();
        let mut game_givens = game_solution;
        game_givens.clear_index(0);
        let game = Puzzle {
            givens: game_givens,
            solution: game_solution,
        };
        let solver = crate::solver::SkillSolver::all();
        let game_solved = solver.solve_puzzle(&game.givens).unwrap();
        assert_eq!(game_solved.solvability, "game");
        let game_skill = game_solved
            .hardest_technique
            .clone()
            .expect("one empty cell finishes on a game skill");
        let InsertResult::Stored { .. } =
            bank.insert_puzzle_with_trace(&game, &game_solved).unwrap()
        else {
            panic!("expected the one-cell puzzle to be stored");
        };
        let skipped = bank.insert_puzzle(&game).unwrap();
        assert!(matches!(skipped, InsertResult::Duplicate { .. }));

        let before_rescan = bank.technique_stats().unwrap();
        assert_eq!(before_rescan, classified_from_rows(&bank));
        assert_eq!(before_rescan.total, 3);
        assert_eq!(before_rescan.unsolved_by_skills, 1);
        assert_eq!(before_rescan.not_stored, 1);
        assert_eq!(skill_count(&before_rescan, &game_skill), 1);
        assert_eq!(
            skill_count(&before_rescan, "full_house"),
            i64::from(game_skill == "full_house")
        );

        let rescanned = solver.solve_puzzle(&partial.givens).unwrap();
        assert_eq!(rescanned.solvability, "game");
        assert_eq!(rescanned.hardest_technique.as_deref(), Some("naked_single"));
        bank.replace_trace(&partial_id, &rescanned).unwrap();
        let after = bank.technique_stats().unwrap();
        assert_eq!(after, classified_from_rows(&bank));
        assert_eq!(after.total, 3);
        assert_eq!(after.unsolved_by_skills, 0);
        assert_eq!(after.not_stored, 1);
        assert_eq!(
            skill_count(&after, "naked_single"),
            1 + i64::from(game_skill == "naked_single")
        );
        assert_eq!(
            skill_count(&after, "full_house"),
            i64::from(game_skill == "full_house")
        );
        assert!(after.techniques.iter().all(|row| row.skill_id != "dlx_csp"));
        assert_eq!(after.techniques.len(), crate::catalog::GAME.len());
        assert_eq!(stats_total(&bank), after.total);
        assert_eq!(stats_total(&bank), bank.puzzle_count().unwrap());

        bank.replace_trace(&partial_id, &rescanned).unwrap();
        assert_eq!(bank.technique_stats().unwrap(), after);

        drop(bank);
        cleanup(&path);
    }

    #[test]
    fn backfill_stats_match_an_existing_bank_and_are_not_rebuilt() {
        let path = temp_db("stats-backfill");
        let labels = [
            (Some("game"), Some("naked_single")),
            (Some("game"), Some("naked_single")),
            (Some("game"), Some("xy_chain")),
            (Some("engine_only"), Some("naked_single")),
            (Some("engine_only"), Some("dlx_csp")),
            (Some("game"), Some("dlx_csp")),
            (Some("game"), None),
            (Some("appendix"), Some("xy_chain")),
            (None, None),
        ];
        write_legacy_bank(&path, &labels);

        let bank = Bank::open(&path).unwrap();
        let stats = bank.technique_stats().unwrap();
        assert_stats_shape(&stats);
        assert_eq!(stats, classified_from_rows(&bank));
        assert_eq!(skill_count(&stats, "naked_single"), 2);
        assert_eq!(skill_count(&stats, "xy_chain"), 1);
        assert_eq!(skill_count(&stats, "full_house"), 0);
        assert_eq!(stats.unsolved_by_skills, 2);
        assert_eq!(stats.not_stored, 4);
        assert_eq!(stats.total, 9);
        drop(bank);

        let bank = Bank::open(&path).unwrap();
        assert_eq!(bank.technique_stats().unwrap().total, 9);
        bank.connection()
            .execute(
                "UPDATE puzzle_stats SET count = count + 3 WHERE bucket = 'not_stored'",
                [],
            )
            .unwrap();
        drop(bank);

        let bank = Bank::open(&path).unwrap();
        let poisoned = bank.technique_stats().unwrap();
        assert_eq!(
            poisoned.not_stored, 7,
            "a later open must read puzzle_stats instead of scanning puzzles"
        );
        assert_eq!(poisoned.unsolved_by_skills, 2);
        assert_eq!(skill_count(&poisoned, "naked_single"), 2);
        assert_eq!(poisoned.total, 12);

        drop(bank);
        cleanup(&path);
    }

    fn listed_step() -> Step {
        let mut candidates = vec![0_u16; 81];
        candidates[0] = 1 << 4;
        Step {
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
        }
    }

    fn explain_page(
        conn: &Connection,
        where_clause: &str,
        args: &[rusqlite::types::Value],
    ) -> String {
        let sql = list_page_sql(where_clause);
        let mut bound = args.to_vec();
        bound.push(rusqlite::types::Value::Integer(24));
        bound.push(rusqlite::types::Value::Integer(0));
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        stmt.query_map(params_from_iter(bound.iter()), |row| {
            row.get::<_, String>(3)
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
        .join("\n")
    }

    fn skill_count(stats: &TechniqueStats, id: &str) -> i64 {
        stats
            .techniques
            .iter()
            .find(|row| row.skill_id == id)
            .unwrap()
            .count
    }

    fn stats_total(bank: &Bank) -> i64 {
        bank.connection()
            .query_row(
                "SELECT COALESCE(SUM(count), 0) FROM puzzle_stats",
                [],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn assert_stats_shape(stats: &TechniqueStats) {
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
        let summed = stats.techniques.iter().map(|row| row.count).sum::<i64>()
            + stats.unsolved_by_skills
            + stats.not_stored;
        assert_eq!(summed, stats.total);
    }

    /// Classify stored rows the way the statistics tab does, without reading
    /// `puzzle_stats`. This is the independent check for the stored counts.
    fn classified_from_rows(bank: &Bank) -> TechniqueStats {
        let mut counts = vec![0_i64; crate::catalog::GAME.len()];
        let mut unsolved_by_skills = 0_i64;
        let mut not_stored = 0_i64;
        let mut total = 0_i64;
        let mut stmt = bank
            .connection()
            .prepare("SELECT solvability, hardest_technique FROM puzzles")
            .unwrap();
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                ))
            })
            .unwrap();
        for row in rows {
            let (solvability, hardest) = row.unwrap();
            total += 1;
            match solvability.as_deref() {
                Some("engine_only") => unsolved_by_skills += 1,
                Some("game") => match game_skill_index(hardest.as_deref()) {
                    Some(index) => counts[index] += 1,
                    None => not_stored += 1,
                },
                _ => not_stored += 1,
            }
        }
        let stats = TechniqueStats {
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
        };
        assert_stats_shape(&stats);
        stats
    }

    fn write_legacy_bank(path: &Path, rows: &[(Option<&str>, Option<&str>)]) {
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.execute_batch(
            "
            CREATE TABLE puzzles (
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
            ",
        )
        .unwrap();
        let line = "1".repeat(81);
        for (index, (solvability, technique)) in rows.iter().enumerate() {
            conn.execute(
                "INSERT INTO puzzles (
                    puzzle_id, givens, solution, canonical_key, clue_count, created_at,
                    trace_catalog_rev, skills_used, solvability, hardest_technique
                 ) VALUES (?1, ?2, ?2, ?3, 81, '2020-01-01T00:00:00Z', NULL, NULL, ?4, ?5)",
                params![
                    format!("legacy{index:02}"),
                    line,
                    format!("legacy-key-{index:02}"),
                    solvability,
                    technique,
                ],
            )
            .unwrap();
        }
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
