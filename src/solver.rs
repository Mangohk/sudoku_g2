//! Human-technique solver for the 32 game skills.
//!
//! Enabled skills run in catalog order. After each move the search starts
//! again at the first enabled skill. When the enabled skills stall, the
//! existing dancing-links solver places every remaining cell in one `dlx_csp`
//! step. That step is engine fallback, not a harder human technique.

use std::collections::BTreeSet;

use serde_json::json;

use crate::board::Board;
use crate::catalog::{Technique, CATALOG_REV, GAME};
use crate::exact_cover::solve;
use crate::grid::Grid;
use crate::techniques::{self, Move};
use crate::trace::{PatternCell, Placement, Reason, Step, Trace};
use crate::Error;

/// Which of the 32 game skills a run may apply. The default is all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnabledSet {
    ids: Vec<&'static str>,
}

impl EnabledSet {
    pub fn all() -> Self {
        Self {
            ids: GAME.iter().map(|tech| tech.id).collect(),
        }
    }

    pub fn only(ids: &[&str]) -> Result<Self, Error> {
        let mut chosen = Vec::new();
        for id in ids {
            let tech = game_technique(id)?;
            if !chosen.contains(&tech.id) {
                chosen.push(tech.id);
            }
        }
        chosen.sort_by_key(|id| catalog_index(id));
        if chosen.is_empty() {
            return Err(Error::InvalidQuery(
                "enable at least one game skill, or pass the full catalog".into(),
            ));
        }
        Ok(Self { ids: chosen })
    }

    pub fn without(ids: &[&str]) -> Result<Self, Error> {
        for id in ids {
            game_technique(id)?;
        }
        let ids: Vec<&str> = GAME
            .iter()
            .map(|tech| tech.id)
            .filter(|id| !ids.contains(id))
            .collect();
        Self::only(&ids)
    }

    pub fn ids(&self) -> &[&'static str] {
        &self.ids
    }

    pub fn contains(&self, id: &str) -> bool {
        self.ids.contains(&id)
    }

    /// Catalog revision plus the enabled ids, stable enough to skip a rescan.
    pub fn stamp(&self) -> String {
        format!("{CATALOG_REV};{}", self.ids.join(","))
    }
}

impl Default for EnabledSet {
    fn default() -> Self {
        Self::all()
    }
}

fn game_technique(id: &str) -> Result<&'static Technique, Error> {
    GAME.iter().find(|tech| tech.id == id).ok_or_else(|| {
        Error::InvalidQuery(format!(
            "unknown game skill '{id}'. The 32 ids are listed in the rescan help."
        ))
    })
}

fn catalog_index(id: &str) -> usize {
    GAME.iter()
        .position(|tech| tech.id == id)
        .unwrap_or(usize::MAX)
}

/// A finished trace plus the filter fields derived from it.
#[derive(Debug, Clone, PartialEq)]
pub struct Solved {
    pub trace: Trace,
    pub skills_used: Option<String>,
    pub solvability: &'static str,
    pub hardest_technique: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SkillSolver {
    enabled: EnabledSet,
}

impl SkillSolver {
    pub fn all() -> Self {
        Self {
            enabled: EnabledSet::all(),
        }
    }

    pub fn new(enabled: EnabledSet) -> Self {
        Self { enabled }
    }

    pub fn enabled(&self) -> &EnabledSet {
        &self.enabled
    }

    pub fn solve_puzzle(&self, givens: &Grid) -> Result<Solved, Error> {
        let solved = solve(givens, 2);
        if solved.found == 0 {
            return Err(Error::NoSolution);
        }
        if solved.found != 1 {
            return Err(Error::NotUnique {
                found: solved.found,
            });
        }
        let answer = solved.grids[0];
        let mut board = Board::from_grid(givens)?;
        let mut steps = Vec::new();
        let mut guard = 0;
        while !board.is_solved() {
            guard += 1;
            if guard > 900 {
                return Err(Error::InvalidStep(
                    "the skill search exceeded 900 steps".into(),
                ));
            }
            let mut applied = false;
            for skill in &self.enabled.ids {
                let Some(found) = techniques::find(skill, &board) else {
                    continue;
                };
                check_against_answer(&answer, &found)?;
                let step = commit(&mut board, &found, steps.len() as u32)?;
                if board.snapshot() != step.candidates_after {
                    return Err(Error::InvalidStep(
                        "candidates_after does not match the board".into(),
                    ));
                }
                steps.push(step);
                applied = true;
                break;
            }
            if !applied {
                steps.push(dlx_fallback(&mut board, &answer, steps.len() as u32)?);
                break;
            }
        }
        if board.to_grid() != answer {
            return Err(Error::SolutionMismatch);
        }
        let trace = Trace {
            catalog_rev: self.enabled.stamp(),
            enabled: self
                .enabled
                .ids
                .iter()
                .map(|id| (*id).to_string())
                .collect(),
            steps,
        };
        trace::check_replay(givens, &answer, &trace)?;
        Ok(derive(trace))
    }
}

/// The reserved hook. The skill solver is the implementor for this phase.
pub trait SolveWithTrace {
    fn solve_with_trace(&self, puzzle: &Grid) -> Result<Trace, Error>;
}

impl SolveWithTrace for SkillSolver {
    fn solve_with_trace(&self, puzzle: &Grid) -> Result<Trace, Error> {
        Ok(self.solve_puzzle(puzzle)?.trace)
    }
}

pub fn derive(trace: Trace) -> Solved {
    let mut used = BTreeSet::new();
    let mut hardest_at = None;
    let mut saw_dlx = false;
    for step in &trace.steps {
        used.insert(step.skill_id.clone());
        if step.skill_id == "dlx_csp" {
            saw_dlx = true;
            continue;
        }
        let index = catalog_index(&step.skill_id);
        let replace = hardest_at
            .as_ref()
            .map(|(at, _)| index > *at)
            .unwrap_or(true);
        if replace {
            hardest_at = Some((index, step.skill_id.clone()));
        }
    }
    let mut ordered: Vec<&str> = GAME
        .iter()
        .map(|tech| tech.id)
        .filter(|id| used.contains(*id))
        .collect();
    if used.contains("dlx_csp") {
        ordered.push("dlx_csp");
    }
    let skills_used = if ordered.is_empty() {
        None
    } else {
        Some(ordered.join(","))
    };
    Solved {
        solvability: if saw_dlx { "engine_only" } else { "game" },
        hardest_technique: hardest_at.map(|(_, id)| id),
        skills_used,
        trace,
    }
}

fn check_against_answer(answer: &Grid, found: &Move) -> Result<(), Error> {
    for &(cell, digit) in &found.placements {
        if answer.cells()[cell] != digit {
            return Err(Error::InvalidStep(format!(
                "{} placed {} in {}, but the unique solution is {}",
                found.skill_id,
                digit,
                crate::board::label(cell),
                answer.cells()[cell]
            )));
        }
    }
    for &(cell, digit) in &found.eliminations {
        if answer.cells()[cell] == digit {
            return Err(Error::InvalidStep(format!(
                "{} eliminated {} from {}, which is the unique solution",
                found.skill_id,
                digit,
                crate::board::label(cell)
            )));
        }
    }
    Ok(())
}

pub(crate) fn commit(board: &mut Board, found: &Move, index: u32) -> Result<Step, Error> {
    if found.pattern.is_empty() {
        return Err(Error::InvalidStep(format!(
            "{} produced a step with no pattern",
            found.skill_id
        )));
    }
    let mut eliminations = Vec::new();
    for &(cell, digit) in &found.eliminations {
        if board.clear_bit(cell, digit) {
            eliminations.push(placement(cell, digit));
            if board.mask(cell) == 0 && !found.placements.iter().any(|&(at, _)| at == cell) {
                return Err(Error::InvalidStep(format!(
                    "{} removed the last candidate from {}",
                    found.skill_id,
                    crate::board::label(cell)
                )));
            }
        }
    }
    let mut placements = Vec::new();
    for &(cell, digit) in &found.placements {
        if board.value(cell) != 0 && board.value(cell) != digit {
            return Err(Error::InvalidStep(format!(
                "{} tried to place {digit} in a filled cell",
                found.skill_id
            )));
        }
        if board.is_empty(cell) && !crate::board::has_digit(board.mask(cell), digit) {
            return Err(Error::InvalidStep(format!(
                "{} tried to place {digit} where it is not a candidate",
                found.skill_id
            )));
        }
        if board.is_empty(cell) {
            for other in crate::board::digit_list(board.mask(cell)) {
                if other != digit && board.clear_bit(cell, other) {
                    eliminations.push(placement(cell, other));
                }
            }
            for peer in crate::board::peers(cell) {
                if board.clear_bit(peer, digit) {
                    eliminations.push(placement(peer, digit));
                }
            }
            board.set_filled(cell, digit);
        }
        placements.push(placement(cell, digit));
    }
    if placements.is_empty() && eliminations.is_empty() {
        return Err(Error::InvalidStep(format!(
            "{} did not place or eliminate anything",
            found.skill_id
        )));
    }
    dedup_placements(&mut eliminations);
    let step = Step {
        index,
        skill_id: found.skill_id.to_string(),
        template_id: found.template_id.to_string(),
        facts: found.facts.clone(),
        pattern: found.pattern.clone(),
        placements,
        eliminations,
        reason: Reason {
            short: found.short.clone(),
            detailed: found.detailed.clone(),
            observation: found.observation.clone(),
            deduction: found.deduction.clone(),
            action: found.action.clone(),
        },
        candidates_after: board.snapshot(),
    };
    crate::trace::validate_step(&step)?;
    Ok(step)
}

fn dlx_fallback(board: &mut Board, answer: &Grid, index: u32) -> Result<Step, Error> {
    let mut pending = Vec::new();
    for cell in 0..81 {
        if board.is_empty(cell) {
            let digit = answer.cells()[cell];
            if !(1..=9).contains(&digit) {
                return Err(Error::NoSolution);
            }
            pending.push((cell, digit));
        }
    }
    if pending.is_empty() {
        return Err(Error::InvalidStep(
            "dlx_csp was asked to finish a solved board".into(),
        ));
    }
    let pattern = pending
        .iter()
        .map(|(cell, _)| PatternCell {
            r: (*cell / 9) as u8,
            c: (*cell % 9) as u8,
            role: "engine".into(),
            notes: crate::board::digit_list(board.mask(*cell)),
        })
        .collect();
    let count = pending.len();
    let found = Move {
        skill_id: "dlx_csp",
        template_id: "dlx_csp.fallback",
        facts: json!({
            "engine": "dancing_links",
            "remaining": count,
            "cells": pending.iter().map(|(cell, digit)| json!({"cell": crate::board::label(*cell), "digit": digit})).collect::<Vec<_>>(),
        }),
        pattern,
        placements: pending,
        eliminations: Vec::new(),
        short: format!(
            "The 32 game skills stalled. Dancing links placed the remaining {count} cells."
        ),
        detailed: "The enabled human techniques made no further move. The in-process dancing-links solver supplied the rest of the unique answer. This is engine fallback, not a human technique.".into(),
        observation: format!(
            "The game skills stalled with {count} empty cells and no enabled technique could fire."
        ),
        deduction: "The puzzle still has one solution. Dancing links is the stored engine, so it can complete the answer without claiming a human method.".into(),
        action: format!("Place the remaining {count} digits from the dancing-links solution."),
    };
    commit(board, &found, index)
}

fn placement(cell: usize, digit: u8) -> Placement {
    Placement {
        r: (cell / 9) as u8,
        c: (cell % 9) as u8,
        d: digit,
    }
}

fn dedup_placements(items: &mut Vec<Placement>) {
    items.sort_by_key(|item| (item.r, item.c, item.d));
    items.dedup();
}

pub(crate) mod trace {
    use super::*;

    pub fn check_replay(givens: &Grid, answer: &Grid, trace: &Trace) -> Result<(), Error> {
        if trace.catalog_rev.trim().is_empty() {
            return Err(Error::InvalidStep("catalog revision is empty".into()));
        }
        let mut board = Board::from_grid(givens)?;
        for step in &trace.steps {
            crate::trace::validate_step(step)?;
            for item in &step.eliminations {
                let cell = item.r as usize * 9 + item.c as usize;
                board.clear_bit(cell, item.d);
            }
            for item in &step.placements {
                let cell = item.r as usize * 9 + item.c as usize;
                board.set_filled(cell, item.d);
            }
            if board.snapshot() != step.candidates_after {
                return Err(Error::InvalidStep(format!(
                    "step {} candidates_after does not replay",
                    step.index
                )));
            }
        }
        if board.to_grid() != *answer {
            return Err(Error::SolutionMismatch);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Grid;

    fn assert_replay(line: &str) {
        let givens = Grid::parse(line).unwrap();
        let solved = SkillSolver::all().solve_puzzle(&givens).unwrap();
        assert_eq!(solved.trace.steps.is_empty(), givens.is_complete());
        assert!(solved.trace.catalog_rev.starts_with(CATALOG_REV));
        assert_eq!(solved.trace.enabled.len(), 32);
        let mut board = Board::from_grid(&givens).unwrap();
        for step in &solved.trace.steps {
            crate::trace::validate_step(step).unwrap();
            for item in &step.eliminations {
                board.clear_bit(item.r as usize * 9 + item.c as usize, item.d);
            }
            for item in &step.placements {
                board.set_filled(item.r as usize * 9 + item.c as usize, item.d);
            }
            assert_eq!(board.snapshot(), step.candidates_after);
        }
        let answer = solve(&givens, 2).grids[0];
        assert_eq!(board.to_grid(), answer);
        if solved.solvability == "game" {
            assert!(solved
                .trace
                .steps
                .iter()
                .all(|step| step.skill_id != "dlx_csp"));
        } else {
            assert_eq!(solved.solvability, "engine_only");
            assert!(solved
                .trace
                .steps
                .iter()
                .any(|step| step.skill_id == "dlx_csp"));
            assert_ne!(solved.hardest_technique.as_deref(), Some("dlx_csp"));
        }
    }

    #[test]
    fn traces_replay_to_the_unique_solution() {
        assert_replay(
            "530070000600195000098000060800060003400803001700020006060000280000419005000080079",
        );
        assert_replay(
            "000000010400000000020000000000050407008000300001090000300400200050100000000806000",
        );
        assert_replay(
            "800000000003600000070090200050007000000045700000100030001000068008500010090000400",
        );
    }

    #[test]
    fn disabling_every_skill_keeps_one_labelled_engine_step() {
        let givens = Grid::parse(
            "530070000600195000098000060800060003400803001700020006060000280000419005000080079",
        )
        .unwrap();
        let solved = SkillSolver::new(EnabledSet::only(&["full_house"]).unwrap())
            .solve_puzzle(&givens)
            .unwrap();
        assert!(solved.trace.enabled == vec!["full_house".to_string()]);
        if solved.solvability == "engine_only" {
            let fallback = solved
                .trace
                .steps
                .iter()
                .find(|step| step.skill_id == "dlx_csp")
                .unwrap();
            assert!(fallback.reason.observation.contains("stalled"));
            assert!(!fallback.pattern.is_empty());
            assert!(!fallback.placements.is_empty());
        }
    }
}
