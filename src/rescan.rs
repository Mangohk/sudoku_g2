//! Re-solve puzzles that are already stored.
//!
//! Givens and the unique solution are not rewritten. A run records its cursor
//! after every puzzle, so a stop or a restart can continue. Live counts are
//! updated, still unfinished by the 32 game skills, skipped, and errors.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rusqlite::{params, OptionalExtension};

use crate::bank::Bank;
use crate::grid::Grid;
use crate::solver::{EnabledSet, SkillSolver};
use crate::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RescanTarget {
    /// Puzzles with no trace, or traces the game skills did not finish.
    Missing,
    All,
    Solvability(String),
    Puzzle(String),
}

impl RescanTarget {
    fn code(&self) -> String {
        match self {
            RescanTarget::Missing => "missing".into(),
            RescanTarget::All => "all".into(),
            RescanTarget::Solvability(value) => format!("solvability:{value}"),
            RescanTarget::Puzzle(id) => format!("id:{id}"),
        }
    }

    fn parse(code: &str) -> Result<Self, Error> {
        if code == "missing" {
            Ok(RescanTarget::Missing)
        } else if code == "all" {
            Ok(RescanTarget::All)
        } else if let Some(value) = code.strip_prefix("solvability:") {
            Ok(RescanTarget::Solvability(value.to_string()))
        } else if let Some(id) = code.strip_prefix("id:") {
            Ok(RescanTarget::Puzzle(id.to_string()))
        } else {
            Err(Error::InvalidQuery(format!("unknown rescan target {code}")))
        }
    }

    fn sql(&self) -> Result<String, Error> {
        let predicate = match self {
            RescanTarget::Missing => {
                "(solvability IS NULL OR solvability = 'engine_only' OR NOT EXISTS (SELECT 1 FROM steps s WHERE s.puzzle_id = puzzles.puzzle_id))"
            }
            RescanTarget::All => "1 = 1",
            RescanTarget::Solvability(value) => match value.as_str() {
                "game" | "appendix" | "engine_only" => "solvability = ?2",
                _ => {
                    return Err(Error::InvalidQuery(
                        "solvability must be game, appendix, or engine_only".into(),
                    ))
                }
            },
            RescanTarget::Puzzle(_) => "puzzle_id = ?2",
        };
        Ok(format!(
            "SELECT rowid, puzzle_id, givens, solution, trace_catalog_rev,
                    (SELECT COUNT(*) FROM steps s WHERE s.puzzle_id = puzzles.puzzle_id)
             FROM puzzles
             WHERE rowid > ?1 AND {predicate}
             ORDER BY rowid
             LIMIT 1"
        ))
    }
}

#[derive(Debug, Clone)]
pub struct RescanRequest {
    pub target: RescanTarget,
    pub force: bool,
    pub enabled: EnabledSet,
}

impl Default for RescanRequest {
    fn default() -> Self {
        Self {
            target: RescanTarget::Missing,
            force: false,
            enabled: EnabledSet::all(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RescanStatus {
    pub status: String,
    pub updated: u64,
    pub unfinished: u64,
    pub skipped: u64,
    pub errors: u64,
    pub cursor_rowid: i64,
    pub last_error: Option<String>,
    /// Full id of the puzzle named by `last_error`, when the failure was on one puzzle.
    pub last_error_puzzle_id: Option<String>,
    pub target: String,
    pub catalog_stamp: String,
}

#[derive(Clone)]
pub struct RescanControl {
    pause: Arc<AtomicBool>,
}

impl RescanControl {
    pub fn new() -> Self {
        Self {
            pause: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn request_pause(&self) {
        self.pause.store(true, Ordering::SeqCst);
    }

    pub fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.pause)
    }
}

impl Default for RescanControl {
    fn default() -> Self {
        Self::new()
    }
}

/// Start a rescan. A paused run must be resumed instead of started again.
pub fn start_rescan(
    path: &Path,
    request: &RescanRequest,
    control: &RescanControl,
    restart: bool,
    mut on_progress: impl FnMut(&RescanStatus),
) -> Result<RescanStatus, Error> {
    let bank = Bank::open(path)?;
    let existing = load_status(&bank)?;
    if let Some(existing) = existing {
        if existing.status == "running" {
            return Err(Error::InvalidQuery(
                "a rescan is already running; pause it or wait for it to finish".into(),
            ));
        }
        if existing.status == "paused" && !restart {
            return Err(Error::InvalidQuery(
                "a rescan is paused; resume it, or pass --restart to start over".into(),
            ));
        }
    }
    let now = stamp_now();
    bank.connection().execute(
        "INSERT INTO rescan_runs (
            run_id, status, pause_requested, catalog_stamp, target, force, cursor_rowid,
            updated, unfinished, skipped, errors, last_error, updated_at
         ) VALUES (1, 'running', 0, ?1, ?2, ?3, 0, 0, 0, 0, 0, NULL, ?4)
         ON CONFLICT(run_id) DO UPDATE SET
            status = 'running', pause_requested = 0, catalog_stamp = ?1, target = ?2,
            force = ?3, cursor_rowid = 0, updated = 0, unfinished = 0, skipped = 0,
            errors = 0, last_error = NULL, last_error_puzzle_id = NULL, updated_at = ?4",
        params![
            request.enabled.stamp(),
            request.target.code(),
            if request.force { 1 } else { 0 },
            now,
        ],
    )?;
    drop(bank);
    drive(path, control, &mut on_progress)
}

/// Continue the paused run from its saved puzzle.
pub fn resume_rescan(
    path: &Path,
    control: &RescanControl,
    mut on_progress: impl FnMut(&RescanStatus),
) -> Result<RescanStatus, Error> {
    let bank = Bank::open(path)?;
    let status = load_status(&bank)?
        .ok_or_else(|| Error::InvalidQuery("there is no paused rescan to resume".into()))?;
    if status.status != "paused" {
        return Err(Error::InvalidQuery(format!(
            "rescan is {}, not paused",
            status.status
        )));
    }
    bank.connection().execute(
        "UPDATE rescan_runs SET status = 'running', pause_requested = 0, updated_at = ?1 WHERE run_id = 1",
        params![stamp_now()],
    )?;
    drop(bank);
    drive(path, control, &mut on_progress)
}

/// Ask the running rescan to pause after the puzzle it is on.
pub fn request_pause(path: &Path) -> Result<(), Error> {
    let bank = Bank::open(path)?;
    let changed = bank.connection().execute(
        "UPDATE rescan_runs SET pause_requested = 1, updated_at = ?1 WHERE run_id = 1 AND status = 'running'",
        params![stamp_now()],
    )?;
    if changed == 0 {
        return Err(Error::InvalidQuery(
            "no rescan is running, so there is nothing to pause".into(),
        ));
    }
    Ok(())
}

/// Clear the stored rescan error. Counts and the saved cursor stay as they are.
pub fn dismiss_rescan_error(path: &Path) -> Result<Option<RescanStatus>, Error> {
    let bank = Bank::open(path)?;
    bank.connection().execute(
        "UPDATE rescan_runs SET last_error = NULL, last_error_puzzle_id = NULL, updated_at = ?1 WHERE run_id = 1",
        params![stamp_now()],
    )?;
    load_status(&bank)
}

pub fn rescan_status(path: &Path) -> Result<Option<RescanStatus>, Error> {
    let bank = Bank::open(path)?;
    load_status(&bank)
}

fn drive(
    path: &Path,
    control: &RescanControl,
    on_progress: &mut impl FnMut(&RescanStatus),
) -> Result<RescanStatus, Error> {
    let (target, force, solver) = {
        let bank = Bank::open(path)?;
        let status = load_status(&bank)?.expect("rescan row");
        let force = bank.connection().query_row(
            "SELECT force FROM rescan_runs WHERE run_id = 1",
            [],
            |row| row.get::<_, i64>(0),
        )? == 1;
        let solver = SkillSolver::new(enabled_from_stamp(&status.catalog_stamp)?);
        (RescanTarget::parse(&status.target)?, force, solver)
    };
    loop {
        if pause_requested(path, control)? {
            return mark_paused(path, on_progress);
        }
        let bank = Bank::open(path)?;
        let status = load_status(&bank)?.expect("rescan row");
        let sql = target.sql()?;
        let filter_value = match &target {
            RescanTarget::Solvability(value) => Some(value.clone()),
            RescanTarget::Puzzle(id) => Some(id.clone()),
            RescanTarget::Missing | RescanTarget::All => None,
        };
        let row = if let Some(filter_value) = filter_value {
            bank.connection()
                .query_row(&sql, params![status.cursor_rowid, filter_value], row_map)
        } else {
            bank.connection()
                .query_row(&sql, params![status.cursor_rowid], row_map)
        };
        let row = match row {
            Ok(row) => row,
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                drop(bank);
                return mark_complete(path, on_progress);
            }
            Err(err) => return Err(err.into()),
        };
        drop(bank);
        let (rowid, puzzle_id, givens, solution, catalog_rev, step_count) = row;
        let stamp = solver.enabled().stamp();
        let outcome = if !force && catalog_rev.as_deref() == Some(stamp.as_str()) && step_count > 0
        {
            Outcome::Skipped
        } else {
            match rescan_one(path, &puzzle_id, &givens, &solution, &solver) {
                Ok(unfinished) => Outcome::Updated { unfinished },
                Err(err) => Outcome::Failed {
                    puzzle_id: puzzle_id.clone(),
                    message: err.to_string(),
                },
            }
        };
        record_outcome(path, rowid, outcome)?;
        let bank = Bank::open(path)?;
        let status = load_status(&bank)?.expect("rescan row");
        drop(bank);
        on_progress(&status);
    }
}

enum Outcome {
    Updated { unfinished: bool },
    Skipped,
    Failed { puzzle_id: String, message: String },
}

fn rescan_one(
    path: &Path,
    puzzle_id: &str,
    givens: &str,
    solution: &str,
    solver: &SkillSolver,
) -> Result<bool, Error> {
    let before_givens = givens.to_string();
    let before_solution = solution.to_string();
    let grid = Grid::parse(givens)?;
    let solved = solver.solve_puzzle(&grid)?;
    let mut bank = Bank::open(path)?;
    bank.replace_trace(puzzle_id, &solved)?;
    let record = bank.get(puzzle_id)?.expect("rescanned puzzle");
    if record.givens != before_givens || record.solution != before_solution {
        return Err(Error::InvalidPuzzle(
            "rescan changed the givens or the solution",
        ));
    }
    Ok(solved.solvability == "engine_only")
}

fn record_outcome(path: &Path, rowid: i64, outcome: Outcome) -> Result<(), Error> {
    let bank = Bank::open(path)?;
    let (updated, unfinished, skipped, errors, last_error, error_id) = match outcome {
        Outcome::Updated { unfinished } => (1, i64::from(unfinished), 0, 0, None, None),
        Outcome::Skipped => (0, 0, 1, 0, None, None),
        Outcome::Failed { puzzle_id, message } => {
            let short = &puzzle_id[..puzzle_id.len().min(12)];
            (
                0,
                0,
                0,
                1,
                Some(format!("puzzle {short}: {message}")),
                Some(puzzle_id),
            )
        }
    };
    bank.connection().execute(
        "UPDATE rescan_runs SET
            cursor_rowid = ?1,
            updated = updated + ?2,
            unfinished = unfinished + ?3,
            skipped = skipped + ?4,
            errors = errors + ?5,
            last_error = COALESCE(?6, last_error),
            last_error_puzzle_id = COALESCE(?7, last_error_puzzle_id),
            updated_at = ?8
         WHERE run_id = 1",
        params![
            rowid,
            updated,
            unfinished,
            skipped,
            errors,
            last_error,
            error_id,
            stamp_now()
        ],
    )?;
    Ok(())
}

fn pause_requested(path: &Path, control: &RescanControl) -> Result<bool, Error> {
    if control.pause.load(Ordering::SeqCst) {
        return Ok(true);
    }
    let bank = Bank::open(path)?;
    let flagged: i64 = bank.connection().query_row(
        "SELECT pause_requested FROM rescan_runs WHERE run_id = 1",
        [],
        |row| row.get(0),
    )?;
    Ok(flagged != 0)
}

fn mark_paused(
    path: &Path,
    on_progress: &mut impl FnMut(&RescanStatus),
) -> Result<RescanStatus, Error> {
    let bank = Bank::open(path)?;
    bank.connection().execute(
        "UPDATE rescan_runs SET status = 'paused', pause_requested = 0, updated_at = ?1 WHERE run_id = 1",
        params![stamp_now()],
    )?;
    let status = load_status(&bank)?.expect("rescan row");
    on_progress(&status);
    Ok(status)
}

fn mark_complete(
    path: &Path,
    on_progress: &mut impl FnMut(&RescanStatus),
) -> Result<RescanStatus, Error> {
    let bank = Bank::open(path)?;
    bank.connection().execute(
        "UPDATE rescan_runs SET status = 'complete', pause_requested = 0, updated_at = ?1 WHERE run_id = 1",
        params![stamp_now()],
    )?;
    let status = load_status(&bank)?.expect("rescan row");
    on_progress(&status);
    Ok(status)
}

fn load_status(bank: &Bank) -> Result<Option<RescanStatus>, Error> {
    let row = bank
        .connection()
        .query_row(
            "SELECT status, updated, unfinished, skipped, errors, cursor_rowid, last_error,
                    last_error_puzzle_id, target, catalog_stamp
             FROM rescan_runs WHERE run_id = 1",
            [],
            |row| {
                Ok(RescanStatus {
                    status: row.get(0)?,
                    updated: row.get::<_, i64>(1)? as u64,
                    unfinished: row.get::<_, i64>(2)? as u64,
                    skipped: row.get::<_, i64>(3)? as u64,
                    errors: row.get::<_, i64>(4)? as u64,
                    cursor_rowid: row.get(5)?,
                    last_error: row.get(6)?,
                    last_error_puzzle_id: row.get(7)?,
                    target: row.get(8)?,
                    catalog_stamp: row.get(9)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

fn enabled_from_stamp(stamp: &str) -> Result<EnabledSet, Error> {
    let Some((_, ids)) = stamp.split_once(';') else {
        return Ok(EnabledSet::all());
    };
    if ids.is_empty() {
        return Err(Error::InvalidQuery(
            "rescan stamp has no enabled skills".into(),
        ));
    }
    let list: Vec<&str> = ids.split(',').collect();
    EnabledSet::only(&list)
}

fn row_map(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<(i64, String, String, String, Option<String>, i64)> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
    ))
}

fn stamp_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::{fill_grid, Puzzle};
    use crate::grid::Grid;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    fn temp_db() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "sudoku-rescan-{}-{}.sqlite",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn pause_and_resume_rewrites_traces_without_touching_the_grid() {
        let path = temp_db();
        let mut bank = Bank::open(&path).unwrap();
        let mut rng = StdRng::seed_from_u64(9);
        let mut originals = Vec::new();
        for index in 0..3 {
            let solution = fill_grid(&mut rng).unwrap();
            let mut givens = solution;
            if index == 0 {
                for cell in 0..12 {
                    givens.clear_index(cell);
                }
            }
            let puzzle = Puzzle { givens, solution };
            originals.push((puzzle.givens.to_line(), puzzle.solution.to_line()));
            bank.insert_puzzle(&puzzle).unwrap();
        }
        drop(bank);

        let control = RescanControl::new();
        let pause = control.clone();
        let status = start_rescan(
            &path,
            &RescanRequest {
                target: RescanTarget::All,
                force: false,
                enabled: EnabledSet::only(&["full_house"]).unwrap(),
            },
            &control,
            false,
            |_| pause.request_pause(),
        )
        .unwrap();
        assert_eq!(status.status, "paused");
        assert_eq!(status.updated, 1);
        assert_eq!(status.errors, 0);

        let resumed = resume_rescan(&path, &RescanControl::new(), |_| {}).unwrap();
        assert_eq!(resumed.status, "complete");
        assert_eq!(resumed.updated, 3);
        assert!(resumed.unfinished >= 1);
        assert_eq!(resumed.errors, 0);

        let bank = Bank::open(&path).unwrap();
        let mut seen = 0;
        for (givens, solution) in &originals {
            let _ = Grid::parse(givens).unwrap();
            let found: String = bank
                .connection()
                .query_row(
                    "SELECT puzzle_id FROM puzzles WHERE givens = ?1",
                    params![givens],
                    |row| row.get(0),
                )
                .unwrap();
            let record = bank.get(&found).unwrap().unwrap();
            assert_eq!(record.givens, *givens);
            assert_eq!(record.solution, *solution);
            assert!(record.trace_catalog_rev.unwrap().contains("full_house"));
            assert!(record.solvability.is_some());
            let steps = bank.steps(&found).unwrap();
            if givens.contains('.') {
                assert!(steps.iter().any(|step| step.skill_id == "dlx_csp"));
                assert!(steps.iter().all(|step| {
                    !step.reason.observation.trim().is_empty()
                        && !step.reason.deduction.trim().is_empty()
                        && !step.reason.action.trim().is_empty()
                        && !step.pattern.is_empty()
                        && step.candidates_after.len() == 81
                }));
            }
            seen += 1;
        }
        assert_eq!(seen, 3);
        assert!(request_pause(&path).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rescan_error_names_the_puzzle_and_can_be_dismissed() {
        let path = temp_db();
        let mut bank = Bank::open(&path).unwrap();
        let mut rng = StdRng::seed_from_u64(4);
        let solution = fill_grid(&mut rng).unwrap();
        let puzzle = Puzzle {
            givens: solution,
            solution,
        };
        let givens = puzzle.givens.to_line();
        bank.insert_puzzle(&puzzle).unwrap();
        let puzzle_id: String = bank
            .connection()
            .query_row(
                "SELECT puzzle_id FROM puzzles WHERE givens = ?1",
                params![givens],
                |row| row.get(0),
            )
            .unwrap();
        let mut wrong = solution.to_line();
        let flip = if wrong.starts_with('1') { '2' } else { '1' };
        wrong.replace_range(0..1, &flip.to_string());
        bank.connection()
            .execute(
                "UPDATE puzzles SET solution = ?1 WHERE puzzle_id = ?2",
                params![wrong, puzzle_id],
            )
            .unwrap();
        drop(bank);

        let status = start_rescan(
            &path,
            &RescanRequest {
                target: RescanTarget::All,
                force: true,
                enabled: EnabledSet::all(),
            },
            &RescanControl::new(),
            true,
            |_| {},
        )
        .unwrap();
        assert_eq!(status.errors, 1);
        assert_eq!(status.updated, 0);
        let short = &puzzle_id[..12];
        let message = status.last_error.unwrap();
        assert!(message.contains(short), "{message}");
        assert_eq!(
            status.last_error_puzzle_id.as_deref(),
            Some(puzzle_id.as_str())
        );

        let bank = Bank::open(&path).unwrap();
        let record = bank.get(&puzzle_id).unwrap().unwrap();
        assert_eq!(record.givens, givens);
        assert_eq!(record.solution, wrong);
        drop(bank);

        let cleared = dismiss_rescan_error(&path).unwrap().unwrap();
        assert!(cleared.last_error.is_none());
        assert!(cleared.last_error_puzzle_id.is_none());
        assert_eq!(cleared.errors, 1);
        let _ = std::fs::remove_file(&path);
    }
}
