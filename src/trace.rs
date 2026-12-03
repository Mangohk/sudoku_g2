//! Solving-trace types stored for a later replay UI.
//!
//! Phase 1 does not produce these steps. Intake already accepts them, and it
//! rejects a skill step whose reason is missing a part. Candidate masks use one
//! byte per cell: bit 0 is digit 1, bit 8 is digit 9.

use serde::{Deserialize, Serialize};

/// Ordered steps that are enough to replay a solve without running it again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trace {
    pub catalog_rev: String,
    /// Skill ids that were enabled when this trace was produced, in catalog order.
    #[serde(default)]
    pub enabled: Vec<String>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub index: u32,
    pub skill_id: String,
    pub template_id: String,
    pub facts: serde_json::Value,
    pub pattern: Vec<PatternCell>,
    pub placements: Vec<Placement>,
    pub eliminations: Vec<Placement>,
    pub reason: Reason,
    /// 81 cells. Bit `(digit - 1)` is set when that digit is still a candidate.
    /// Digit 9 is bit 8, so each cell is a `u16` even though only nine bits are used.
    pub candidates_after: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatternCell {
    pub r: u8,
    pub c: u8,
    pub role: String,
    pub notes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub r: u8,
    pub c: u8,
    pub d: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reason {
    pub short: String,
    pub detailed: String,
    pub observation: String,
    pub deduction: String,
    pub action: String,
}

/// Reject a step the UI would be unable to replay.
pub fn validate_step(step: &Step) -> Result<(), crate::Error> {
    use crate::Error;
    if step.skill_id.trim().is_empty() {
        return Err(Error::InvalidStep("skill_id is empty".into()));
    }
    if step.template_id.trim().is_empty() {
        return Err(Error::InvalidStep("template_id is empty".into()));
    }
    if step.candidates_after.len() != 81 {
        return Err(Error::InvalidStep(
            "candidates_after must hold 81 cells".into(),
        ));
    }
    if step.candidates_after.iter().any(|mask| mask & !0x1FF != 0) {
        return Err(Error::InvalidStep(
            "candidates_after uses bits outside digits 1-9".into(),
        ));
    }
    for (name, text) in [
        ("short", step.reason.short.as_str()),
        ("detailed", step.reason.detailed.as_str()),
        ("observation", step.reason.observation.as_str()),
        ("deduction", step.reason.deduction.as_str()),
        ("action", step.reason.action.as_str()),
    ] {
        if text.trim().is_empty() {
            return Err(Error::InvalidStep(format!("reason.{name} is empty")));
        }
    }
    if step.pattern.is_empty() {
        return Err(Error::InvalidStep(
            "pattern is empty, so the move cannot be highlighted".into(),
        ));
    }
    for cell in &step.pattern {
        if cell.r > 8 || cell.c > 8 || cell.role.trim().is_empty() {
            return Err(Error::InvalidStep(
                "pattern cell is missing a role or is off the board".into(),
            ));
        }
    }
    if step.placements.is_empty() && step.eliminations.is_empty() {
        return Err(Error::InvalidStep(
            "step neither places nor eliminates a candidate".into(),
        ));
    }
    for item in step.placements.iter().chain(step.eliminations.iter()) {
        if item.r > 8 || item.c > 8 || !(1..=9).contains(&item.d) {
            return Err(Error::InvalidStep(
                "placement or elimination is off the board".into(),
            ));
        }
    }
    Ok(())
}
