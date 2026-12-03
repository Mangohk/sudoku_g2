//! The 32 game skills, in catalog order.
//!
//! Each finder returns at most one move: the first match in house, cell, and
//! digit order. A move names the pattern, the placements or eliminations, and
//! the observation, deduction, and action. It does not change the board.

use serde_json::{json, Value};

use crate::board::{
    box_index, cell_index, digit_list, for_each_combo, has_digit, house_cells, house_name, label,
    sees, Board,
};
use crate::trace::PatternCell;

#[derive(Clone)]
pub struct Move {
    pub skill_id: &'static str,
    pub template_id: &'static str,
    pub facts: Value,
    pub pattern: Vec<PatternCell>,
    pub placements: Vec<(usize, u8)>,
    pub eliminations: Vec<(usize, u8)>,
    pub short: String,
    pub detailed: String,
    pub observation: String,
    pub deduction: String,
    pub action: String,
}

pub fn find(skill: &str, board: &Board) -> Option<Move> {
    match skill {
        "full_house" => full_house(board),
        "naked_single" => naked_single(board),
        "hidden_single" => hidden_single(board),
        "pointing" => pointing(board),
        "claiming" => claiming(board),
        "naked_pair" => naked_subset(board, 2),
        "hidden_pair" => hidden_subset(board, 2),
        "naked_triple" => naked_subset(board, 3),
        "hidden_triple" => hidden_subset(board, 3),
        "xy_wing" => xy_wing(board),
        "xyz_wing" => xyz_wing(board),
        "naked_quad" => naked_subset(board, 4),
        "hidden_quad" => hidden_subset(board, 4),
        "x_wing" => basic_fish(board, 2),
        "w_wing" => w_wing(board),
        "skyscraper" => skyscraper(board),
        "two_string_kite" => two_string_kite(board),
        "turbot_fish" => turbot_fish(board),
        "empty_rectangle" => empty_rectangle(board),
        "wxyz_wing" => wxyz_wing(board),
        "finned_x_wing" => finned_fish(board, 2),
        "swordfish" => basic_fish(board, 3),
        "remote_pairs" => remote_pairs(board),
        "unique_rectangle" => unique_rectangle(board, 1..=6),
        "finned_swordfish" => finned_fish(board, 3),
        "jellyfish" => basic_fish(board, 4),
        "hidden_avoidable_rectangle" => hidden_avoidable(board),
        "bug_plus_one" => bug_plus_one(board),
        "simple_colors" => simple_colors(board),
        "multi_colors" => multi_colors(board),
        "x_chain" => x_chain(board),
        "xy_chain" => xy_chain(board),
        _ => None,
    }
}

/// Unique Rectangle of one type, still stored under the `unique_rectangle` id.
#[cfg_attr(not(test), allow(dead_code))]
pub fn unique_rectangle_type(board: &Board, kind: u8) -> Option<Move> {
    unique_rectangle(board, kind..=kind)
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn avoidable_rectangle(board: &Board) -> Option<Move> {
    avoidable(board)
}

fn pattern(board: &Board, cells: &[(usize, &str)]) -> Vec<PatternCell> {
    cells
        .iter()
        .map(|(cell, role)| {
            let notes = if board.value(*cell) != 0 {
                vec![board.value(*cell)]
            } else {
                digit_list(board.mask(*cell))
            };
            PatternCell {
                r: (*cell / 9) as u8,
                c: (*cell % 9) as u8,
                role: (*role).to_string(),
                notes,
            }
        })
        .collect()
}

fn join_labels(cells: &[usize]) -> String {
    cells
        .iter()
        .map(|cell| label(*cell))
        .collect::<Vec<_>>()
        .join(", ")
}

fn digit_text(digits: &[u8]) -> String {
    digits
        .iter()
        .map(|digit| digit.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn make(
    skill_id: &'static str,
    template_id: &'static str,
    facts: Value,
    pattern: Vec<PatternCell>,
    placements: Vec<(usize, u8)>,
    eliminations: Vec<(usize, u8)>,
    short: String,
    detailed: String,
    observation: String,
    deduction: String,
    action: String,
) -> Move {
    Move {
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
    }
}

fn full_house(board: &Board) -> Option<Move> {
    for house in 0..27 {
        let cells = house_cells(house);
        let mut empty = None;
        let mut seen = 0u16;
        let mut filled = 0;
        for cell in cells {
            if let Some(digit) = non_zero(board.value(cell)) {
                seen |= 1 << (digit - 1);
                filled += 1;
            } else if empty.is_some() {
                empty = Some(usize::MAX);
            } else {
                empty = Some(cell);
            }
        }
        if filled != 8 {
            continue;
        }
        let Some(cell) = empty else { continue };
        if cell == usize::MAX {
            continue;
        }
        let digit = (1..=9).find(|digit| seen & (1 << (digit - 1)) == 0)?;
        if !board.has(cell, digit) && board.mask(cell) & (1 << (digit - 1)) == 0 {
            continue;
        }
        let name = house_name(house);
        let where_cell = label(cell);
        return Some(make(
            "full_house",
            "full_house.standard",
            json!({"house": name, "cell": where_cell, "digit": digit}),
            pattern(board, &[(cell, "placement")]),
            vec![(cell, digit)],
            vec![],
            format!("{where_cell} is the last empty cell in {name}, so it is {digit}."),
            format!(
                "{name} already holds eight digits. {where_cell} is the only cell left, and {digit} is the only digit still missing."
            ),
            format!("{name} has eight filled cells. {where_cell} is empty, and {digit} does not appear in the house."),
            format!("A house must contain each digit once, so the last empty cell is the missing digit."),
            format!("Place {digit} in {where_cell}."),
        ));
    }
    None
}

fn non_zero(digit: u8) -> Option<u8> {
    if digit == 0 {
        None
    } else {
        Some(digit)
    }
}

fn naked_single(board: &Board) -> Option<Move> {
    for cell in 0..81 {
        if board.value(cell) != 0 || board.mask(cell).count_ones() != 1 {
            continue;
        }
        let digit = digit_list(board.mask(cell))[0];
        let where_cell = label(cell);
        return Some(make(
            "naked_single",
            "naked_single.standard",
            json!({"cell": where_cell, "digit": digit}),
            pattern(board, &[(cell, "single")]),
            vec![(cell, digit)],
            vec![],
            format!("{where_cell} has only {digit} left."),
            format!(
                "Every other digit has been removed from {where_cell}, so the cell is {digit}."
            ),
            format!("{where_cell} has one candidate left: {digit}."),
            "A cell with one candidate must be that digit.".into(),
            format!("Place {digit} in {where_cell}."),
        ));
    }
    None
}

fn hidden_single(board: &Board) -> Option<Move> {
    for house in 0..27 {
        let cells = house_cells(house);
        for digit in 1..=9 {
            let hits: Vec<usize> = cells
                .into_iter()
                .filter(|&cell| board.has(cell, digit))
                .collect();
            if hits.len() != 1 {
                continue;
            }
            let cell = hits[0];
            if board.mask(cell).count_ones() <= 1 {
                continue;
            }
            let name = house_name(house);
            let where_cell = label(cell);
            return Some(make(
                "hidden_single",
                "hidden_single.standard",
                json!({"house": name, "cell": where_cell, "digit": digit}),
                pattern(board, &[(cell, "hidden")]),
                vec![(cell, digit)],
                vec![],
                format!("{digit} can go only in {where_cell} inside {name}."),
                format!(
                    "In {name}, {digit} is a candidate in {where_cell} and nowhere else, so that cell is {digit}."
                ),
                format!(
                    "{name} has {digit} in only one cell, {where_cell}, which still has other notes."
                ),
                format!(
                    "A digit that fits only one cell of a house must occupy that cell."
                ),
                format!("Place {digit} in {where_cell}."),
            ));
        }
    }
    None
}

fn pointing(board: &Board) -> Option<Move> {
    for box_id in 0..9 {
        let cells = house_cells(18 + box_id);
        for digit in 1..=9 {
            let hits: Vec<usize> = cells
                .into_iter()
                .filter(|&cell| board.has(cell, digit))
                .collect();
            if hits.len() < 2 {
                continue;
            }
            let row = hits[0] / 9;
            let col = hits[0] % 9;
            if hits.iter().all(|cell| cell / 9 == row) {
                let targets = eliminate_line(board, digit, true, row, &hits);
                if !targets.is_empty() {
                    return Some(pointing_move(
                        board,
                        digit,
                        box_id,
                        &hits,
                        &targets,
                        &format!("row {}", row + 1),
                        "pointing.row",
                    ));
                }
            }
            if hits.iter().all(|cell| cell % 9 == col) {
                let targets = eliminate_line(board, digit, false, col, &hits);
                if !targets.is_empty() {
                    return Some(pointing_move(
                        board,
                        digit,
                        box_id,
                        &hits,
                        &targets,
                        &format!("column {}", col + 1),
                        "pointing.column",
                    ));
                }
            }
        }
    }
    None
}

fn eliminate_line(
    board: &Board,
    digit: u8,
    along_row: bool,
    line: usize,
    keep: &[usize],
) -> Vec<usize> {
    let mut targets = Vec::new();
    for cross in 0..9 {
        let cell = if along_row {
            cell_index(line, cross)
        } else {
            cell_index(cross, line)
        };
        if keep.contains(&cell) {
            continue;
        }
        if board.has(cell, digit) {
            targets.push(cell);
        }
    }
    targets
}

fn pointing_move(
    board: &Board,
    digit: u8,
    box_id: usize,
    hits: &[usize],
    targets: &[usize],
    line: &str,
    template: &'static str,
) -> Move {
    let roles = hits
        .iter()
        .map(|cell| (*cell, "locked"))
        .collect::<Vec<_>>();
    make(
        "pointing",
        template,
        json!({
            "digit": digit,
            "box": box_id + 1,
            "line": line,
            "locked": hits.iter().map(|cell| label(*cell)).collect::<Vec<_>>(),
            "targets": targets.iter().map(|cell| label(*cell)).collect::<Vec<_>>(),
        }),
        pattern(board, &roles),
        vec![],
        targets.iter().map(|cell| (*cell, digit)).collect(),
        format!(
            "Pointing {digit} in box {} removes {digit} from {line} outside that box.",
            box_id + 1
        ),
        format!(
            "{digit} in box {} occupies only {line} ({}). It is removed from {}.",
            box_id + 1,
            join_labels(hits),
            join_labels(targets)
        ),
        format!(
            "Box {} has {digit} only in {line}, at {}.",
            box_id + 1,
            join_labels(hits)
        ),
        "A digit confined to one line of a box cannot appear elsewhere in that line.".into(),
        format!("Eliminate {digit} from {}.", join_labels(targets)),
    )
}

fn claiming(board: &Board) -> Option<Move> {
    for line in 0..9 {
        for digit in 1..=9 {
            for along_row in [true, false] {
                let hits: Vec<usize> = (0..9)
                    .map(|cross| {
                        if along_row {
                            cell_index(line, cross)
                        } else {
                            cell_index(cross, line)
                        }
                    })
                    .filter(|&cell| board.has(cell, digit))
                    .collect();
                if hits.len() < 2 {
                    continue;
                }
                let box_id = box_index(hits[0]);
                if !hits.iter().all(|cell| box_index(*cell) == box_id) {
                    continue;
                }
                let box_cells = house_cells(18 + box_id);
                let targets: Vec<usize> = box_cells
                    .into_iter()
                    .filter(|cell| !hits.contains(cell) && board.has(*cell, digit))
                    .collect();
                if targets.is_empty() {
                    continue;
                }
                let line_name = if along_row {
                    format!("row {}", line + 1)
                } else {
                    format!("column {}", line + 1)
                };
                let mut roles = Vec::new();
                for cell in &hits {
                    roles.push((*cell, "claim"));
                }
                return Some(make(
                    "claiming",
                    if along_row {
                        "claiming.row"
                    } else {
                        "claiming.column"
                    },
                    json!({
                        "digit": digit,
                        "line": line_name,
                        "box": box_id + 1,
                        "claimed": hits.iter().map(|cell| label(*cell)).collect::<Vec<_>>(),
                        "targets": targets.iter().map(|cell| label(*cell)).collect::<Vec<_>>(),
                    }),
                    pattern(board, &roles),
                    vec![],
                    targets.iter().map(|cell| (*cell, digit)).collect(),
                    format!(
                        "{digit} in {line_name} is claimed by box {}, so the rest of the box loses {digit}.",
                        box_id + 1
                    ),
                    format!(
                        "In {line_name}, {digit} appears only in box {} ({}). It is removed from the other cells of that box: {}.",
                        box_id + 1,
                        join_labels(&hits),
                        join_labels(&targets)
                    ),
                    format!(
                        "{line_name} has {digit} only in box {}, at {}.",
                        box_id + 1,
                        join_labels(&hits)
                    ),
                    "A digit confined to one box of a line cannot appear elsewhere in that box."
                        .into(),
                    format!("Eliminate {digit} from {}.", join_labels(&targets)),
                ));
            }
        }
    }
    None
}

fn naked_subset(board: &Board, size: usize) -> Option<Move> {
    let (skill, template) = match size {
        2 => ("naked_pair", "naked_pair.standard"),
        3 => ("naked_triple", "naked_triple.standard"),
        _ => ("naked_quad", "naked_quad.standard"),
    };
    for house in 0..27 {
        let cells = house_cells(house);
        let empty: Vec<usize> = cells
            .into_iter()
            .filter(|&cell| board.is_empty(cell) && board.mask(cell).count_ones() >= 2)
            .collect();
        if empty.len() <= size {
            continue;
        }
        let mut found = None;
        for_each_combo(empty.len(), size, |combo| {
            let group: Vec<usize> = combo.iter().map(|&index| empty[index]).collect();
            let union = group
                .iter()
                .fold(0u16, |mask, &cell| mask | board.mask(cell));
            if union.count_ones() as usize != size {
                return false;
            }
            if group.iter().any(|&cell| {
                let count = board.mask(cell).count_ones() as usize;
                count < 2 || count > size || board.mask(cell) & !union != 0
            }) {
                return false;
            }
            let digits = digit_list(union);
            let mut eliminations = Vec::new();
            for cell in cells {
                if group.contains(&cell) || !board.is_empty(cell) {
                    continue;
                }
                for digit in &digits {
                    if board.has(cell, *digit) {
                        eliminations.push((cell, *digit));
                    }
                }
            }
            if eliminations.is_empty() {
                return false;
            }
            let roles = group
                .iter()
                .map(|cell| (*cell, "subset"))
                .collect::<Vec<_>>();
            let name = house_name(house);
            let digit_s = digit_text(&digits);
            let cell_s = join_labels(&group);
            let target_s = elimination_labels(&eliminations);
            found = Some(make(
                skill,
                template,
                json!({"house": name, "cells": group.iter().map(|cell| label(*cell)).collect::<Vec<_>>(), "digits": digits}),
                pattern(board, &roles),
                vec![],
                eliminations,
                format!("A naked {size}-set on {digit_s} in {name} removes those digits elsewhere in the house."),
                format!(
                    "{cell_s} in {name} use only {digit_s}. Those digits are removed from the other cells of {name}: {target_s}."
                ),
                format!("{cell_s} in {name} contain only {digit_s} between them."),
                format!(
                    "{size} cells that use exactly {size} digits lock those digits inside the cells."
                ),
                format!("Eliminate {digit_s} from {target_s}."),
            ));
            true
        });
        if found.is_some() {
            return found;
        }
    }
    None
}

fn hidden_subset(board: &Board, size: usize) -> Option<Move> {
    let (skill, template) = match size {
        2 => ("hidden_pair", "hidden_pair.standard"),
        3 => ("hidden_triple", "hidden_triple.standard"),
        _ => ("hidden_quad", "hidden_quad.standard"),
    };
    for house in 0..27 {
        let cells = house_cells(house);
        let mut found = None;
        for_each_combo(9, size, |combo| {
            let digits: Vec<u8> = combo.iter().map(|&index| (index + 1) as u8).collect();
            let mut owners = Vec::new();
            for cell in cells {
                if board.is_empty(cell) && digits.iter().any(|digit| board.has(cell, *digit)) {
                    owners.push(cell);
                }
            }
            if owners.len() != size {
                return false;
            }
            if digits
                .iter()
                .any(|digit| !owners.iter().any(|&cell| board.has(cell, *digit)))
            {
                return false;
            }
            let mut eliminations = Vec::new();
            for &cell in &owners {
                for digit in digit_list(board.mask(cell)) {
                    if !digits.contains(&digit) {
                        eliminations.push((cell, digit));
                    }
                }
            }
            if eliminations.is_empty() {
                return false;
            }
            let roles = owners
                .iter()
                .map(|cell| (*cell, "hidden"))
                .collect::<Vec<_>>();
            let name = house_name(house);
            let digit_s = digit_text(&digits);
            let cell_s = join_labels(&owners);
            found = Some(make(
                skill,
                template,
                json!({"house": name, "cells": owners.iter().map(|cell| label(*cell)).collect::<Vec<_>>(), "digits": digits}),
                pattern(board, &roles),
                vec![],
                eliminations.clone(),
                format!("A hidden {size}-set on {digit_s} in {name} strips other notes from {cell_s}."),
                format!(
                    "In {name}, {digit_s} appear only in {cell_s}. Every other candidate is removed from those cells."
                ),
                format!("In {name}, {digit_s} are candidates only in {cell_s}."),
                format!(
                    "{size} digits confined to {size} cells must occupy those cells, so the cells' other notes are idle."
                ),
                format!(
                    "Eliminate {} from the hidden set.",
                    elimination_labels(&eliminations)
                ),
            ));
            true
        });
        if found.is_some() {
            return found;
        }
    }
    None
}

fn elimination_labels(eliminations: &[(usize, u8)]) -> String {
    let mut cells = Vec::new();
    for (cell, _) in eliminations {
        if !cells.contains(cell) {
            cells.push(*cell);
        }
    }
    join_labels(&cells)
}

fn xy_wing(board: &Board) -> Option<Move> {
    let bivalue: Vec<usize> = (0..81)
        .filter(|&cell| board.is_empty(cell) && board.mask(cell).count_ones() == 2)
        .collect();
    for &pivot in &bivalue {
        let pivot_digits = digit_list(board.mask(pivot));
        let (x, y) = (pivot_digits[0], pivot_digits[1]);
        for &left in &bivalue {
            if left == pivot || !sees(pivot, left) {
                continue;
            }
            let left_digits = digit_list(board.mask(left));
            if !left_digits.contains(&x) || left_digits.contains(&y) {
                continue;
            }
            let z = other_digit(&left_digits, x);
            for &right in &bivalue {
                if right == pivot || right == left || !sees(pivot, right) {
                    continue;
                }
                let right_digits = digit_list(board.mask(right));
                if right_digits != vec![y.min(z), y.max(z)]
                    && digit_list(board.mask(right)) != vec_sorted(&[y, z])
                {
                    continue;
                }
                if !has_digit(board.mask(right), y) || !has_digit(board.mask(right), z) {
                    continue;
                }
                let targets = common_seen(board, z, &[left, right], &[pivot, left, right]);
                if targets.is_empty() {
                    continue;
                }
                return Some(make(
                    "xy_wing",
                    "xy_wing.standard",
                    json!({
                        "pivot": label(pivot),
                        "pincers": [label(left), label(right)],
                        "digits": {"x": x, "y": y, "z": z},
                        "targets": targets.iter().map(|cell| label(*cell)).collect::<Vec<_>>(),
                    }),
                    pattern(board, &[(pivot, "pivot"), (left, "pincer"), (right, "pincer")]),
                    vec![],
                    targets.iter().map(|cell| (*cell, z)).collect(),
                    format!(
                        "An XY-Wing on {x}, {y} and {z} removes {z} from cells that see both pincers."
                    ),
                    format!(
                        "{} is {{ {x}, {y} }}. {} is {{ {x}, {z} }} and {} is {{ {y}, {z} }}. Both pincers see {}, so {z} is removed there.",
                        label(pivot),
                        label(left),
                        label(right),
                        join_labels(&targets)
                    ),
                    format!(
                        "{} is the pivot {{ {x}, {y} }}. {} is {{ {x}, {z} }} and {} is {{ {y}, {z} }}.",
                        label(pivot),
                        label(left),
                        label(right)
                    ),
                    "Whatever the pivot is, one pincer is the shared digit, and both pincers see the target cells.".into(),
                    format!("Eliminate {z} from {}.", join_labels(&targets)),
                ));
            }
        }
    }
    None
}

fn vec_sorted(digits: &[u8]) -> Vec<u8> {
    let mut digits = digits.to_vec();
    digits.sort_unstable();
    digits
}

fn other_digit(digits: &[u8], known: u8) -> u8 {
    digits
        .iter()
        .copied()
        .find(|digit| *digit != known)
        .unwrap()
}

fn common_seen(board: &Board, digit: u8, sources: &[usize], skip: &[usize]) -> Vec<usize> {
    let mut targets = Vec::new();
    for cell in 0..81 {
        if skip.contains(&cell) || !board.has(cell, digit) {
            continue;
        }
        if sources.iter().all(|source| sees(cell, *source)) {
            targets.push(cell);
        }
    }
    targets
}

fn xyz_wing(board: &Board) -> Option<Move> {
    for pivot in 0..81 {
        if !board.is_empty(pivot) || board.mask(pivot).count_ones() != 3 {
            continue;
        }
        let pivot_digits = digit_list(board.mask(pivot));
        let bivalue: Vec<usize> = (0..81)
            .filter(|&cell| {
                cell != pivot
                    && sees(pivot, cell)
                    && board.is_empty(cell)
                    && board.mask(cell).count_ones() == 2
                    && board.mask(cell) & !board.mask(pivot) == 0
            })
            .collect();
        let mut found = None;
        for_each_combo(bivalue.len(), 2, |combo| {
            let left = bivalue[combo[0]];
            let right = bivalue[combo[1]];
            let union = board.mask(left) | board.mask(right) | board.mask(pivot);
            if union != board.mask(pivot) {
                return false;
            }
            let shared: Vec<u8> = pivot_digits
                .iter()
                .copied()
                .filter(|digit| {
                    has_digit(board.mask(left), *digit) && has_digit(board.mask(right), *digit)
                })
                .collect();
            if shared.len() != 1 {
                return false;
            }
            let z = shared[0];
            if board.mask(left) == board.mask(right) {
                return false;
            }
            let targets = common_seen(board, z, &[pivot, left, right], &[pivot, left, right]);
            if targets.is_empty() {
                return false;
            }
            let roles = [(pivot, "pivot"), (left, "pincer"), (right, "pincer")];
            found = Some(make(
                "xyz_wing",
                "xyz_wing.standard",
                json!({
                    "pivot": label(pivot),
                    "pincers": [label(left), label(right)],
                    "digit": z,
                    "targets": targets.iter().map(|cell| label(*cell)).collect::<Vec<_>>(),
                }),
                pattern(board, &roles),
                vec![],
                targets.iter().map(|cell| (*cell, z)).collect(),
                format!("An XYZ-Wing removes {z} from cells that see the pivot and both pincers."),
                format!(
                    "{} is {{ {} }}. {} and {} are the pincers. {z} is removed from {}.",
                    label(pivot),
                    digit_text(&pivot_digits),
                    label(left),
                    label(right),
                    join_labels(&targets)
                ),
                format!(
                    "Pivot {} holds {}. {} and {} each share {z} with the pivot and see it.",
                    label(pivot),
                    digit_text(&pivot_digits),
                    label(left),
                    label(right)
                ),
                format!(
                    "If a cell seeing all three were {z}, every pattern cell would lose {z} and the pivot would have no consistent partner."
                ),
                format!("Eliminate {z} from {}.", join_labels(&targets)),
            ));
            true
        });
        if found.is_some() {
            return found;
        }
    }
    None
}

fn basic_fish(board: &Board, size: usize) -> Option<Move> {
    let (skill, template) = match size {
        2 => ("x_wing", "x_wing.standard"),
        3 => ("swordfish", "swordfish.standard"),
        _ => ("jellyfish", "jellyfish.standard"),
    };
    for digit in 1..=9 {
        for rows_are_base in [true, false] {
            if let Some(found) =
                fish_cover(board, digit, size, rows_are_base, false, skill, template)
            {
                return Some(found);
            }
        }
    }
    None
}

fn fish_lines(board: &Board, digit: u8, rows_are_base: bool) -> [u16; 9] {
    let mut lines = [0u16; 9];
    for line in 0..9 {
        for cross in 0..9 {
            let cell = oriented_cell(rows_are_base, line, cross);
            if board.has(cell, digit) {
                lines[line] |= 1 << cross;
            }
        }
    }
    lines
}

fn oriented_cell(rows_are_base: bool, line: usize, cross: usize) -> usize {
    if rows_are_base {
        cell_index(line, cross)
    } else {
        cell_index(cross, line)
    }
}

fn fish_cover(
    board: &Board,
    digit: u8,
    size: usize,
    rows_are_base: bool,
    finned: bool,
    skill: &'static str,
    template: &'static str,
) -> Option<Move> {
    let lines = fish_lines(board, digit, rows_are_base);
    let mut found = None;
    for_each_combo(9, size, |base| {
        if base.iter().any(|&line| lines[line] == 0) {
            return false;
        }
        let union = base.iter().fold(0u16, |mask, &line| mask | lines[line]);
        let union_count = union.count_ones() as usize;
        if finned {
            if union_count <= size {
                return false;
            }
            return finned_on_base(
                board,
                digit,
                size,
                rows_are_base,
                base,
                &lines,
                union,
                skill,
                template,
                &mut found,
            );
        }
        if union_count != size {
            return false;
        }
        if base.iter().any(|&line| {
            let count = lines[line].count_ones();
            !(2..=size as u32).contains(&count)
        }) {
            return false;
        }
        let cover = bits_of(union);
        let mut targets = Vec::new();
        for cross in &cover {
            for line in 0..9 {
                if base.contains(&line) {
                    continue;
                }
                let cell = oriented_cell(rows_are_base, line, *cross);
                if board.has(cell, digit) {
                    targets.push(cell);
                }
            }
        }
        if targets.is_empty() {
            return false;
        }
        let base_cells = fish_base_cells(board, digit, rows_are_base, base, &lines);
        found = Some(fish_move(
            board,
            skill,
            template,
            digit,
            rows_are_base,
            base,
            &cover,
            &base_cells,
            &[],
            &targets,
        ));
        true
    });
    found
}

fn bits_of(mask: u16) -> Vec<usize> {
    (0..9).filter(|&bit| mask & (1 << bit) != 0).collect()
}

fn fish_base_cells(
    board: &Board,
    digit: u8,
    rows_are_base: bool,
    base: &[usize],
    lines: &[u16; 9],
) -> Vec<usize> {
    let mut cells = Vec::new();
    for &line in base {
        for cross in bits_of(lines[line]) {
            let cell = oriented_cell(rows_are_base, line, cross);
            if board.has(cell, digit) {
                cells.push(cell);
            }
        }
    }
    cells
}

fn finned_on_base(
    board: &Board,
    digit: u8,
    size: usize,
    rows_are_base: bool,
    base: &[usize],
    lines: &[u16; 9],
    union: u16,
    skill: &'static str,
    template: &'static str,
    found: &mut Option<Move>,
) -> bool {
    let crosses = bits_of(union);
    let mut hit = false;
    for_each_combo(crosses.len(), size, |cover_index| {
        let cover: Vec<usize> = cover_index.iter().map(|&index| crosses[index]).collect();
        let cover_mask = cover.iter().fold(0u16, |mask, &cross| mask | (1 << cross));
        if cover
            .iter()
            .any(|&cross| !base.iter().any(|&line| lines[line] & (1 << cross) != 0))
        {
            return false;
        }
        let mut fins = Vec::new();
        for &line in base {
            let fin_bits = lines[line] & !cover_mask;
            let body = lines[line] & cover_mask;
            if body == 0 && fin_bits == 0 {
                return false;
            }
            for cross in bits_of(fin_bits) {
                fins.push(oriented_cell(rows_are_base, line, cross));
            }
        }
        if fins.is_empty() {
            return false;
        }
        let fin_box = box_index(fins[0]);
        if fins.iter().any(|cell| box_index(*cell) != fin_box) {
            return false;
        }
        let fin_cover: Vec<usize> = cover
            .iter()
            .copied()
            .filter(|&cross| {
                let sample_line = if rows_are_base {
                    fins[0] / 9
                } else {
                    fins[0] % 9
                };
                box_index(oriented_cell(rows_are_base, sample_line, cross)) == fin_box
            })
            .collect();
        if fin_cover.is_empty() {
            return false;
        }
        let mut targets = Vec::new();
        for cross in &fin_cover {
            for line in 0..9 {
                if base.contains(&line) {
                    continue;
                }
                let cell = oriented_cell(rows_are_base, line, *cross);
                if box_index(cell) == fin_box && board.has(cell, digit) {
                    targets.push(cell);
                }
            }
        }
        if targets.is_empty() {
            return false;
        }
        let base_cells = fish_base_cells(board, digit, rows_are_base, base, lines);
        *found = Some(fish_move(
            board,
            skill,
            template,
            digit,
            rows_are_base,
            base,
            &cover,
            &base_cells,
            &fins,
            &targets,
        ));
        hit = true;
        true
    });
    hit
}

fn fish_move(
    board: &Board,
    skill: &'static str,
    template: &'static str,
    digit: u8,
    rows_are_base: bool,
    base: &[usize],
    cover: &[usize],
    base_cells: &[usize],
    fins: &[usize],
    targets: &[usize],
) -> Move {
    let mut roles = Vec::new();
    for cell in base_cells {
        let role = if fins.contains(cell) { "fin" } else { "base" };
        roles.push((*cell, role));
    }
    let base_name = if rows_are_base { "rows" } else { "columns" };
    let cover_name = if rows_are_base { "columns" } else { "rows" };
    let base_s: Vec<usize> = base.iter().map(|line| line + 1).collect();
    let cover_s: Vec<usize> = cover.iter().map(|line| line + 1).collect();
    let fin_s = if fins.is_empty() {
        String::new()
    } else {
        format!(" Fins: {}.", join_labels(fins))
    };
    make(
        skill,
        template,
        json!({
            "digit": digit,
            "base": base_name,
            "base_lines": base_s,
            "cover": cover_name,
            "cover_lines": cover_s,
            "fins": fins.iter().map(|cell| label(*cell)).collect::<Vec<_>>(),
            "targets": targets.iter().map(|cell| label(*cell)).collect::<Vec<_>>(),
        }),
        pattern(board, &roles),
        vec![],
        targets.iter().map(|cell| (*cell, digit)).collect(),
        format!(
            "{skill_label} on {digit} removes {digit} from {}.",
            join_labels(targets),
            skill_label = skill_title(skill)
        ),
        format!(
            "{digit} in {base_name} {base_s:?} is covered by {cover_name} {cover_s:?}.{fin_s} {digit} is removed from {}.",
            join_labels(targets)
        ),
        format!(
            "{digit} uses {base_name} {base_s:?} and {cover_name} {cover_s:?}.{fin_s}"
        ),
        fish_deduction(digit, rows_are_base, &base_s, &cover_s),
        format!("Eliminate {digit} from {}.", join_labels(targets)),
    )
}

fn fish_deduction(digit: u8, rows_are_base: bool, base: &[usize], cover: &[usize]) -> String {
    if rows_are_base {
        format!(
            "The only cells still open for {digit} in columns {cover:?} are in rows {base:?}, so {digit} cannot go in the other cells of those columns."
        )
    } else {
        format!(
            "The only cells still open for {digit} in rows {cover:?} are in columns {base:?}, so {digit} cannot go in the other cells of those rows."
        )
    }
}

fn skill_title(skill: &str) -> &'static str {
    match skill {
        "x_wing" => "An X-Wing",
        "swordfish" => "A Swordfish",
        "jellyfish" => "A Jellyfish",
        "finned_x_wing" => "A finned X-Wing",
        "finned_swordfish" => "A finned Swordfish",
        _ => "A fish",
    }
}

fn finned_fish(board: &Board, size: usize) -> Option<Move> {
    let (skill, template) = if size == 2 {
        ("finned_x_wing", "finned_x_wing.standard")
    } else {
        ("finned_swordfish", "finned_swordfish.standard")
    };
    for digit in 1..=9 {
        for rows_are_base in [true, false] {
            if let Some(found) =
                fish_cover(board, digit, size, rows_are_base, true, skill, template)
            {
                return Some(found);
            }
        }
    }
    None
}

fn skyscraper(board: &Board) -> Option<Move> {
    for digit in 1..=9 {
        for rows_are_base in [true, false] {
            let lines = fish_lines(board, digit, rows_are_base);
            let pairs: Vec<(usize, usize, usize)> = (0..9)
                .filter_map(|line| {
                    let bits = bits_of(lines[line]);
                    if bits.len() == 2 {
                        Some((line, bits[0], bits[1]))
                    } else {
                        None
                    }
                })
                .collect();
            for left in 0..pairs.len() {
                for right in (left + 1)..pairs.len() {
                    let (line_a, a1, a2) = pairs[left];
                    let (line_b, b1, b2) = pairs[right];
                    let shared = [a1, a2]
                        .into_iter()
                        .filter(|cross| *cross == b1 || *cross == b2)
                        .count();
                    if shared != 1 {
                        continue;
                    }
                    let top_a = if b1 == a1 || b2 == a1 { a2 } else { a1 };
                    let top_b = if a1 == b1 || a2 == b1 { b2 } else { b1 };
                    let cell_a = oriented_cell(rows_are_base, line_a, top_a);
                    let cell_b = oriented_cell(rows_are_base, line_b, top_b);
                    let targets = common_seen(board, digit, &[cell_a, cell_b], &[cell_a, cell_b]);
                    if targets.is_empty() {
                        continue;
                    }
                    let base_a =
                        oriented_cell(rows_are_base, line_a, if top_a == a1 { a2 } else { a1 });
                    let base_b =
                        oriented_cell(rows_are_base, line_b, if top_b == b1 { b2 } else { b1 });
                    return Some(chain_elim(
                        board,
                        "skyscraper",
                        "skyscraper.standard",
                        digit,
                        &[
                            (base_a, "base"),
                            (cell_a, "top"),
                            (base_b, "base"),
                            (cell_b, "top"),
                        ],
                        &targets,
                        json!({"digit": digit, "tops": [label(cell_a), label(cell_b)]}),
                        format!(
                            "A skyscraper on {digit} removes {digit} from cells that see both tops."
                        ),
                        format!(
                            "The tops are {} and {}. Any cell seeing both cannot be {digit}: {}.",
                            label(cell_a),
                            label(cell_b),
                            join_labels(&targets)
                        ),
                        format!(
                            "{digit} has two strong links, and the unaligned ends are {} and {}.",
                            label(cell_a),
                            label(cell_b)
                        ),
                        "One of the two tops is true, so a cell seeing both is false.".into(),
                        format!("Eliminate {digit} from {}.", join_labels(&targets)),
                    ));
                }
            }
        }
    }
    None
}

fn chain_elim(
    board: &Board,
    skill: &'static str,
    template: &'static str,
    digit: u8,
    roles: &[(usize, &str)],
    targets: &[usize],
    facts: Value,
    short: String,
    detailed: String,
    observation: String,
    deduction: String,
    action: String,
) -> Move {
    make(
        skill,
        template,
        facts,
        pattern(board, roles),
        vec![],
        targets.iter().map(|cell| (*cell, digit)).collect(),
        short,
        detailed,
        observation,
        deduction,
        action,
    )
}

fn two_string_kite(board: &Board) -> Option<Move> {
    for digit in 1..=9 {
        let row_links = strong_in(board, digit, true);
        let col_links = strong_in(board, digit, false);
        for &(r1, r2) in &row_links {
            for &(c1, c2) in &col_links {
                let ends = [
                    (r1, c1, r2, c2),
                    (r1, c2, r2, c1),
                    (r2, c1, r1, c2),
                    (r2, c2, r1, c1),
                ];
                for (box_a, box_b, tail_a, tail_b) in ends {
                    if box_a == box_b || sees_line(box_a, box_b) {
                        continue;
                    }
                    if box_index(box_a) != box_index(box_b) {
                        continue;
                    }
                    let targets = common_seen(board, digit, &[tail_a, tail_b], &[r1, r2, c1, c2]);
                    if targets.is_empty() {
                        continue;
                    }
                    return Some(chain_elim(
                        board,
                        "two_string_kite",
                        "two_string_kite.standard",
                        digit,
                        &[
                            (box_a, "kite"),
                            (box_b, "kite"),
                            (tail_a, "tail"),
                            (tail_b, "tail"),
                        ],
                        &targets,
                        json!({"digit": digit, "tails": [label(tail_a), label(tail_b)]}),
                        format!(
                            "A 2-string kite on {digit} removes {digit} from cells that see both tails."
                        ),
                        format!(
                            "A row link and a column link meet in one box. The far cells are {} and {}, so {digit} is removed from {}.",
                            label(tail_a),
                            label(tail_b),
                            join_labels(&targets)
                        ),
                        format!(
                            "{digit} has a strong link in a row and a strong link in a column, joined in a box at {} and {}.",
                            label(box_a),
                            label(box_b)
                        ),
                        "One of the two tails is true, so a cell seeing both tails is not the digit."
                            .into(),
                        format!("Eliminate {digit} from {}.", join_labels(&targets)),
                    ));
                }
            }
        }
    }
    None
}

fn sees_line(left: usize, right: usize) -> bool {
    left / 9 == right / 9 || left % 9 == right % 9
}

fn strong_in(board: &Board, digit: u8, rows: bool) -> Vec<(usize, usize)> {
    let mut links = Vec::new();
    for line in 0..9 {
        let hits: Vec<usize> = (0..9)
            .filter(|&cross| board.has(oriented_cell(rows, line, cross), digit))
            .map(|cross| oriented_cell(rows, line, cross))
            .collect();
        if hits.len() == 2 {
            links.push((hits[0], hits[1]));
        }
    }
    links
}

fn turbot_fish(board: &Board) -> Option<Move> {
    for digit in 1..=9 {
        let pairs = conjugate_pairs(board, digit);
        for left in 0..pairs.len() {
            for right in (left + 1)..pairs.len() {
                let (a, b) = pairs[left];
                let (c, d) = pairs[right];
                // Two strong links that share a cell put the far ends on the same colour:
                // both true, or both false. A cell that sees both ends is not forced off
                // the digit. Only a strong-weak-strong chain of four distinct cells is a turbot.
                if a == c || a == d || b == c || b == d {
                    continue;
                }
                let bridges = [(a, c, b, d), (a, d, b, c), (b, c, a, d), (b, d, a, c)];
                for (near_a, near_b, far_a, far_b) in bridges {
                    if !sees(near_a, near_b) {
                        continue;
                    }
                    if skyscraper_shape(a, b, c, d) || kite_shape(a, b, c, d) {
                        continue;
                    }
                    let targets = common_seen(board, digit, &[far_a, far_b], &[a, b, c, d]);
                    if targets.is_empty() {
                        continue;
                    }
                    return Some(turbot_move(
                        board,
                        digit,
                        &[far_a, near_a, near_b, far_b],
                        &targets,
                    ));
                }
            }
        }
    }
    None
}

fn skyscraper_shape(a: usize, b: usize, c: usize, d: usize) -> bool {
    let same_rows = a / 9 == b / 9 && c / 9 == d / 9 && a / 9 != c / 9;
    let same_cols = a % 9 == b % 9 && c % 9 == d % 9 && a % 9 != c % 9;
    if same_rows {
        let cols = [a % 9, b % 9, c % 9, d % 9];
        return cols.iter().filter(|col| cols.contains(col)).count() >= 3
            && [a % 9, b % 9]
                .into_iter()
                .filter(|col| *col == c % 9 || *col == d % 9)
                .count()
                == 1;
    }
    if same_cols {
        return [a / 9, b / 9]
            .into_iter()
            .filter(|row| *row == c / 9 || *row == d / 9)
            .count()
            == 1;
    }
    false
}

fn kite_shape(a: usize, b: usize, c: usize, d: usize) -> bool {
    let row_link = a / 9 == b / 9;
    let col_link = c % 9 == d % 9;
    let row_link_2 = c / 9 == d / 9;
    let col_link_2 = a % 9 == b % 9;
    (row_link && col_link && !row_link_2 && !col_link_2)
        || (row_link_2 && col_link_2 && !row_link && !col_link)
}

fn turbot_move(board: &Board, digit: u8, chain: &[usize], targets: &[usize]) -> Move {
    let roles = chain
        .iter()
        .enumerate()
        .map(|(index, cell)| {
            let role = if index == 0 || index + 1 == chain.len() {
                "end"
            } else {
                "link"
            };
            (*cell, role)
        })
        .collect::<Vec<_>>();
    chain_elim(
        board,
        "turbot_fish",
        "turbot_fish.standard",
        digit,
        &roles,
        targets,
        json!({
            "digit": digit,
            "chain": chain.iter().map(|cell| label(*cell)).collect::<Vec<_>>(),
        }),
        format!("A turbot fish on {digit} removes {digit} from cells that see both ends."),
        format!(
            "Strong links on {digit} run through {}. Cells seeing both ends lose {digit}: {}.",
            join_labels(chain),
            join_labels(targets)
        ),
        format!("The turbot chain on {digit} is {}.", join_labels(chain)),
        "The chain starts and ends on strong links, so one end is true and any cell seeing both ends is false.".into(),
        format!("Eliminate {digit} from {}.", join_labels(targets)),
    )
}

fn conjugate_pairs(board: &Board, digit: u8) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    for house in 0..27 {
        let hits: Vec<usize> = house_cells(house)
            .into_iter()
            .filter(|&cell| board.has(cell, digit))
            .collect();
        if hits.len() == 2 {
            let pair = (hits[0].min(hits[1]), hits[0].max(hits[1]));
            if !pairs.contains(&pair) {
                pairs.push(pair);
            }
        }
    }
    pairs
}

fn empty_rectangle(board: &Board) -> Option<Move> {
    for box_id in 0..9 {
        let inside_cells = house_cells(18 + box_id);
        for digit in 1..=9 {
            let inside: Vec<usize> = inside_cells
                .into_iter()
                .filter(|&cell| board.has(cell, digit))
                .collect();
            if inside.len() < 2 {
                continue;
            }
            let mut rows = Vec::new();
            let mut cols = Vec::new();
            for cell in &inside {
                let row = cell / 9;
                let col = cell % 9;
                if !rows.contains(&row) {
                    rows.push(row);
                }
                if !cols.contains(&col) {
                    cols.push(col);
                }
            }
            if rows.len() > 2 || cols.len() > 2 {
                continue;
            }
            for &row in &rows {
                for &col in &cols {
                    if !inside.iter().all(|cell| cell / 9 == row || cell % 9 == col) {
                        continue;
                    }
                    if !inside.iter().any(|cell| cell / 9 == row && cell % 9 != col) {
                        continue;
                    }
                    if !inside.iter().any(|cell| cell % 9 == col && cell / 9 != row) {
                        continue;
                    }
                    for other_row in 0..9 {
                        if other_row == row {
                            continue;
                        }
                        let cols_here: Vec<usize> = (0..9)
                            .filter(|&cross| board.has(cell_index(other_row, cross), digit))
                            .collect();
                        if cols_here.len() != 2 || !cols_here.contains(&col) {
                            continue;
                        }
                        let other_col = cols_here.into_iter().find(|cross| *cross != col).unwrap();
                        let link = cell_index(other_row, col);
                        if box_index(link) == box_id {
                            continue;
                        }
                        let target = cell_index(row, other_col);
                        if box_index(target) == box_id || !board.has(target, digit) {
                            continue;
                        }
                        return Some(er_move(board, digit, &inside, link, target, row, col));
                    }
                    for other_col in 0..9 {
                        if other_col == col {
                            continue;
                        }
                        let rows_here: Vec<usize> = (0..9)
                            .filter(|&cross| board.has(cell_index(cross, other_col), digit))
                            .collect();
                        if rows_here.len() != 2 || !rows_here.contains(&row) {
                            continue;
                        }
                        let other_row = rows_here.into_iter().find(|cross| *cross != row).unwrap();
                        let link = cell_index(row, other_col);
                        if box_index(link) == box_id {
                            continue;
                        }
                        let target = cell_index(other_row, col);
                        if box_index(target) == box_id || !board.has(target, digit) {
                            continue;
                        }
                        return Some(er_move(board, digit, &inside, link, target, row, col));
                    }
                }
            }
        }
    }
    None
}

fn er_move(
    board: &Board,
    digit: u8,
    inside: &[usize],
    link: usize,
    target: usize,
    row: usize,
    col: usize,
) -> Move {
    let mut roles: Vec<(usize, &str)> = inside.iter().map(|cell| (*cell, "rectangle")).collect();
    roles.push((link, "link"));
    chain_elim(
        board,
        "empty_rectangle",
        "empty_rectangle.standard",
        digit,
        &roles,
        &[target],
        json!({
            "digit": digit,
            "row": row + 1,
            "column": col + 1,
            "link": label(link),
            "target": label(target),
        }),
        format!("An empty rectangle on {digit} removes {digit} from {}.", label(target)),
        format!(
            "{digit} in the box is confined to row {} and column {}. The strong link at {} removes {digit} from {}.",
            row + 1,
            col + 1,
            label(link),
            label(target)
        ),
        format!(
            "{digit} forms an empty rectangle on row {} and column {}, with a strong link through {}.",
            row + 1,
            col + 1,
            label(link)
        ),
        "If the target were the digit, the strong link would force the rectangle to close into a contradiction.".into(),
        format!("Eliminate {digit} from {}.", label(target)),
    )
}

fn w_wing(board: &Board) -> Option<Move> {
    let bivalue: Vec<(usize, u8, u8)> = (0..81)
        .filter(|&cell| board.is_empty(cell) && board.mask(cell).count_ones() == 2)
        .map(|cell| {
            let digits = digit_list(board.mask(cell));
            (cell, digits[0], digits[1])
        })
        .collect();
    for left in 0..bivalue.len() {
        for right in (left + 1)..bivalue.len() {
            let (wing_a, a1, a2) = bivalue[left];
            let (wing_b, b1, b2) = bivalue[right];
            if (a1, a2) != (b1, b2) {
                continue;
            }
            for connector in [a1, a2] {
                let eliminated = if connector == a1 { a2 } else { a1 };
                let pairs = conjugate_pairs(board, connector);
                for (link_a, link_b) in pairs {
                    if [link_a, link_b].contains(&wing_a) || [link_a, link_b].contains(&wing_b) {
                        continue;
                    }
                    let matched = sees(link_a, wing_a) && sees(link_b, wing_b)
                        || sees(link_a, wing_b) && sees(link_b, wing_a);
                    if !matched {
                        continue;
                    }
                    let targets = common_seen(
                        board,
                        eliminated,
                        &[wing_a, wing_b],
                        &[wing_a, wing_b, link_a, link_b],
                    );
                    if targets.is_empty() {
                        continue;
                    }
                    return Some(chain_elim(
                        board,
                        "w_wing",
                        "w_wing.standard",
                        eliminated,
                        &[
                            (wing_a, "wing"),
                            (wing_b, "wing"),
                            (link_a, "link"),
                            (link_b, "link"),
                        ],
                        &targets,
                        json!({
                            "wings": [label(wing_a), label(wing_b)],
                            "connector": connector,
                            "eliminated": eliminated,
                        }),
                        format!(
                            "A W-Wing on {a1} and {a2} removes {eliminated} from cells that see both wings."
                        ),
                        format!(
                            "{} and {} are {{ {a1}, {a2} }}, connected by a strong link on {connector}. {eliminated} is removed from {}.",
                            label(wing_a),
                            label(wing_b),
                            join_labels(&targets)
                        ),
                        format!(
                            "Both wings are {{ {a1}, {a2} }}. {} and {} are a conjugate pair on {connector}.",
                            label(link_a),
                            label(link_b)
                        ),
                        format!(
                            "One end of the strong link is {connector}, so the wing it sees is {eliminated}. A cell seeing both wings sees that {eliminated}."
                        ),
                        format!("Eliminate {eliminated} from {}.", join_labels(&targets)),
                    ));
                }
            }
        }
    }
    None
}

fn wxyz_wing(board: &Board) -> Option<Move> {
    let bivalue: Vec<usize> = (0..81)
        .filter(|&cell| board.is_empty(cell) && board.mask(cell).count_ones() == 2)
        .collect();
    for pivot in 0..81 {
        let pivot_count = board.mask(pivot).count_ones();
        if !board.is_empty(pivot) || !(3..=4).contains(&pivot_count) {
            continue;
        }
        let wings: Vec<usize> = bivalue
            .iter()
            .copied()
            .filter(|&cell| sees(pivot, cell))
            .collect();
        let mut found = None;
        for_each_combo(wings.len(), 3, |combo| {
            let group = [wings[combo[0]], wings[combo[1]], wings[combo[2]]];
            let union = group
                .iter()
                .fold(board.mask(pivot), |mask, &cell| mask | board.mask(cell));
            if union.count_ones() != 4 {
                return false;
            }
            let z = (1..=9).find(|&digit| {
                has_digit(board.mask(pivot), digit)
                    && group.iter().all(|&cell| has_digit(board.mask(cell), digit))
                    && group.iter().all(|&cell| {
                        let other = digit_list(board.mask(cell));
                        other.len() == 2 && other.contains(&digit)
                    })
            });
            let Some(z) = z else { return false };
            let wing_others: Vec<u8> = group
                .iter()
                .map(|&cell| other_digit(&digit_list(board.mask(cell)), z))
                .collect();
            if wing_others
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != 3
            {
                return false;
            }
            let pivot_extra = digit_list(board.mask(pivot))
                .into_iter()
                .filter(|digit| *digit != z)
                .collect::<Vec<_>>();
            if pivot_extra.iter().any(|digit| !wing_others.contains(digit)) {
                return false;
            }
            let mut skip = group.to_vec();
            skip.push(pivot);
            let targets = common_seen(board, z, &skip, &skip);
            if targets.is_empty() {
                return false;
            }
            let mut roles = vec![(pivot, "pivot")];
            for cell in group {
                roles.push((cell, "wing"));
            }
            found = Some(make(
                "wxyz_wing",
                "wxyz_wing.standard",
                json!({
                    "pivot": label(pivot),
                    "wings": group.iter().map(|cell| label(*cell)).collect::<Vec<_>>(),
                    "digit": z,
                    "targets": targets.iter().map(|cell| label(*cell)).collect::<Vec<_>>(),
                }),
                pattern(board, &roles),
                vec![],
                targets.iter().map(|cell| (*cell, z)).collect(),
                format!("A WXYZ-Wing removes {z} from cells that see the pivot and every wing."),
                format!(
                    "Pivot {} and wings {} cover four digits and all contain {z}. {z} is removed from {}.",
                    label(pivot),
                    join_labels(&group),
                    join_labels(&targets)
                ),
                format!(
                    "{} is the pivot. {} are bivalue wings that see it, and {z} is in every cell of the pattern.",
                    label(pivot),
                    join_labels(&group)
                ),
                format!(
                    "If a cell seeing the whole pattern were {z}, the pivot and a matching wing would both need the same remaining digit."
                ),
                format!("Eliminate {z} from {}.", join_labels(&targets)),
            ));
            true
        });
        if found.is_some() {
            return found;
        }
    }
    None
}

fn remote_pairs(board: &Board) -> Option<Move> {
    let mut groups: Vec<(u16, Vec<usize>)> = Vec::new();
    for cell in 0..81 {
        if board.is_empty(cell) && board.mask(cell).count_ones() == 2 {
            let mask = board.mask(cell);
            if let Some(group) = groups.iter_mut().find(|(known, _)| *known == mask) {
                group.1.push(cell);
            } else {
                groups.push((mask, vec![cell]));
            }
        }
    }
    for (mask, cells) in groups {
        let digits = digit_list(mask);
        let mut path = Vec::new();
        let mut used = [false; 81];
        if let Some((start, end)) = find_remote(&cells, &mut path, &mut used) {
            let targets: Vec<usize> = (0..81)
                .filter(|&cell| {
                    !path.contains(&cell)
                        && sees(cell, start)
                        && sees(cell, end)
                        && digits.iter().any(|digit| board.has(cell, *digit))
                })
                .collect();
            if targets.is_empty() {
                continue;
            }
            let mut eliminations = Vec::new();
            for cell in &targets {
                for digit in &digits {
                    if board.has(*cell, *digit) {
                        eliminations.push((*cell, *digit));
                    }
                }
            }
            let roles = path.iter().map(|cell| (*cell, "pair")).collect::<Vec<_>>();
            return Some(make(
                "remote_pairs",
                "remote_pairs.standard",
                json!({
                    "digits": digits,
                    "chain": path.iter().map(|cell| label(*cell)).collect::<Vec<_>>(),
                }),
                pattern(board, &roles),
                vec![],
                eliminations,
                format!(
                    "Remote pairs on {} remove both digits from cells that see both ends.",
                    digit_text(&digits)
                ),
                format!(
                    "{} is a chain of identical pairs. Cells seeing both {} and {} lose {}.",
                    join_labels(&path),
                    label(start),
                    label(end),
                    digit_text(&digits)
                ),
                format!(
                    "Each cell in {} is {{ {} }}, and each step sees the previous cell.",
                    join_labels(&path),
                    digit_text(&digits)
                ),
                "An even-length chain of one pair puts the same digit at both ends, so a cell seeing both ends can be neither digit.".into(),
                format!(
                    "Eliminate {} from {}.",
                    digit_text(&digits),
                    join_labels(&targets)
                ),
            ));
        }
    }
    None
}

fn find_remote(
    cells: &[usize],
    path: &mut Vec<usize>,
    used: &mut [bool; 81],
) -> Option<(usize, usize)> {
    fn walk(
        cells: &[usize],
        path: &mut Vec<usize>,
        used: &mut [bool; 81],
    ) -> Option<(usize, usize)> {
        if path.len() >= 4 && path.len() % 2 == 0 && path.len() <= 8 {
            let start = path[0];
            let end = *path.last().unwrap();
            if (0..81).any(|cell| !path.contains(&cell) && sees(cell, start) && sees(cell, end)) {
                return Some((start, end));
            }
        }
        if path.len() >= 8 {
            return None;
        }
        let current = *path.last().unwrap();
        for &next in cells {
            if used[next] || !sees(current, next) {
                continue;
            }
            used[next] = true;
            path.push(next);
            if let Some(found) = walk(cells, path, used) {
                return Some(found);
            }
            path.pop();
            used[next] = false;
        }
        None
    }
    for &start in cells {
        path.clear();
        used.fill(false);
        used[start] = true;
        path.push(start);
        if let Some(found) = walk(cells, path, used) {
            return Some(found);
        }
    }
    None
}

fn unique_rectangle(board: &Board, kinds: std::ops::RangeInclusive<u8>) -> Option<Move> {
    for row_a in 0..9 {
        for row_b in (row_a + 1)..9 {
            for col_a in 0..9 {
                for col_b in (col_a + 1)..9 {
                    let corners = [
                        cell_index(row_a, col_a),
                        cell_index(row_a, col_b),
                        cell_index(row_b, col_a),
                        cell_index(row_b, col_b),
                    ];
                    if !two_boxes(&corners) {
                        continue;
                    }
                    if corners.iter().any(|cell| !board.is_empty(*cell)) {
                        continue;
                    }
                    if let Some(found) = rectangle_types(board, &corners, kinds.clone()) {
                        return Some(found);
                    }
                }
            }
        }
    }
    None
}

fn two_boxes(corners: &[usize; 4]) -> bool {
    let mut boxes = Vec::new();
    for cell in corners {
        let box_id = box_index(*cell);
        if !boxes.contains(&box_id) {
            boxes.push(box_id);
        }
    }
    boxes.len() == 2
}

fn rectangle_types(
    board: &Board,
    corners: &[usize; 4],
    kinds: std::ops::RangeInclusive<u8>,
) -> Option<Move> {
    for digit_a in 1..=8 {
        for digit_b in (digit_a + 1)..=9 {
            let pair = (1 << (digit_a - 1)) | (1 << (digit_b - 1));
            if corners.iter().any(|&cell| board.mask(cell) & pair != pair) {
                continue;
            }
            for kind in kinds.clone() {
                if let Some(found) = match kind {
                    1 => ur_type1(board, corners, digit_a, digit_b, pair),
                    2 => ur_type2(board, corners, digit_a, digit_b, pair),
                    3 => ur_type3(board, corners, digit_a, digit_b, pair),
                    4 => ur_type4(board, corners, digit_a, digit_b, pair),
                    5 => ur_type5(board, corners, digit_a, digit_b, pair),
                    6 => ur_type6(board, corners, digit_a, digit_b, pair),
                    _ => None,
                } {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn ur_roles(corners: &[usize; 4], focus: &[usize]) -> Vec<(usize, &'static str)> {
    corners
        .iter()
        .map(|cell| {
            (
                *cell,
                if focus.contains(cell) {
                    "guardian"
                } else {
                    "rectangle"
                },
            )
        })
        .collect()
}

fn ur_type1(
    board: &Board,
    corners: &[usize; 4],
    digit_a: u8,
    digit_b: u8,
    pair: u16,
) -> Option<Move> {
    let extras: Vec<usize> = corners
        .iter()
        .copied()
        .filter(|&cell| board.mask(cell) != pair)
        .collect();
    if extras.len() != 1 {
        return None;
    }
    let cell = extras[0];
    if corners
        .iter()
        .any(|&other| other != cell && board.mask(other) != pair)
    {
        return None;
    }
    let eliminations = digit_list(pair)
        .into_iter()
        .filter(|digit| board.has(cell, *digit))
        .map(|digit| (cell, digit))
        .collect::<Vec<_>>();
    if eliminations.is_empty() {
        return None;
    }
    Some(ur_move(
        board,
        1,
        corners,
        &[cell],
        digit_a,
        digit_b,
        vec![],
        eliminations,
        format!(
            "Unique rectangle type 1 removes {digit_a} and {digit_b} from {}.",
            label(cell)
        ),
        format!(
            "Three corners are exactly {{ {digit_a}, {digit_b} }}. {} still has extra notes, so {digit_a} and {digit_b} are removed there.",
            label(cell)
        ),
        format!(
            "{} is the only corner of the {digit_a}/{digit_b} rectangle with extra candidates.",
            label(cell)
        ),
        "If those two digits stayed in the fourth cell, the rectangle would have two solutions."
            .into(),
        format!("Eliminate {digit_a} and {digit_b} from {}.", label(cell)),
    ))
}

fn ur_move(
    board: &Board,
    kind: u8,
    corners: &[usize; 4],
    focus: &[usize],
    digit_a: u8,
    digit_b: u8,
    placements: Vec<(usize, u8)>,
    eliminations: Vec<(usize, u8)>,
    short: String,
    detailed: String,
    observation: String,
    deduction: String,
    action: String,
) -> Move {
    make(
        "unique_rectangle",
        match kind {
            1 => "unique_rectangle.type1",
            2 => "unique_rectangle.type2",
            3 => "unique_rectangle.type3",
            4 => "unique_rectangle.type4",
            5 => "unique_rectangle.type5",
            _ => "unique_rectangle.type6",
        },
        json!({
            "type": kind,
            "digits": [digit_a, digit_b],
            "cells": corners.iter().map(|cell| label(*cell)).collect::<Vec<_>>(),
        }),
        pattern(board, &ur_roles(corners, focus)),
        placements,
        eliminations,
        short,
        detailed,
        observation,
        deduction,
        action,
    )
}

fn ur_type2(
    board: &Board,
    corners: &[usize; 4],
    digit_a: u8,
    digit_b: u8,
    pair: u16,
) -> Option<Move> {
    let extras: Vec<usize> = corners
        .iter()
        .copied()
        .filter(|&cell| board.mask(cell) != pair)
        .collect();
    if extras.len() != 2 || !sees(extras[0], extras[1]) {
        return None;
    }
    let extra_mask = (board.mask(extras[0]) | board.mask(extras[1])) & !pair;
    if extra_mask.count_ones() != 1 {
        return None;
    }
    if board.mask(extras[0]) & !pair != extra_mask || board.mask(extras[1]) & !pair != extra_mask {
        return None;
    }
    let digit = digit_list(extra_mask)[0];
    let targets = common_seen(board, digit, &extras, corners);
    if targets.is_empty() {
        return None;
    }
    Some(ur_move(
        board,
        2,
        corners,
        &extras,
        digit_a,
        digit_b,
        vec![],
        targets.iter().map(|cell| (*cell, digit)).collect(),
        format!("Unique rectangle type 2 removes {digit} from cells that see both guardians."),
        format!(
            "{} and {} carry the extra {digit} on a {digit_a}/{digit_b} rectangle. {digit} is removed from {}.",
            label(extras[0]),
            label(extras[1]),
            join_labels(&targets)
        ),
        format!(
            "The rectangle on {digit_a} and {digit_b} has extra {digit} in {} and {}.",
            label(extras[0]),
            label(extras[1])
        ),
        format!("One of those two cells is {digit}, so a cell seeing both cannot be {digit}."),
        format!("Eliminate {digit} from {}.", join_labels(&targets)),
    ))
}

fn ur_type3(
    board: &Board,
    corners: &[usize; 4],
    digit_a: u8,
    digit_b: u8,
    pair: u16,
) -> Option<Move> {
    let lines = [
        (corners[0], corners[1]),
        (corners[2], corners[3]),
        (corners[0], corners[2]),
        (corners[1], corners[3]),
    ];
    for (left, right) in lines {
        if board.mask(left) == pair || board.mask(right) == pair {
            continue;
        }
        let floor: Vec<usize> = corners
            .iter()
            .copied()
            .filter(|&cell| cell != left && cell != right)
            .collect();
        if floor.iter().any(|&cell| board.mask(cell) != pair) {
            continue;
        }
        let extra = (board.mask(left) | board.mask(right)) & !pair;
        let extra_digits = digit_list(extra);
        let width = extra_digits.len();
        if width < 2 {
            continue;
        }
        let houses = shared_houses(left, right);
        for house in houses {
            let cells = house_cells(house);
            let helpers: Vec<usize> = cells
                .into_iter()
                .filter(|&cell| {
                    cell != left
                        && cell != right
                        && board.is_empty(cell)
                        && board.mask(cell) != 0
                        && board.mask(cell) & !extra == 0
                })
                .collect();
            if helpers.len() < width - 1 {
                continue;
            }
            let mut found = None;
            for_each_combo(helpers.len(), width - 1, |combo| {
                let chosen: Vec<usize> = combo.iter().map(|&index| helpers[index]).collect();
                let mut eliminations = Vec::new();
                for cell in cells {
                    if cell == left
                        || cell == right
                        || chosen.contains(&cell)
                        || !board.is_empty(cell)
                    {
                        continue;
                    }
                    for digit in &extra_digits {
                        if board.has(cell, *digit) {
                            eliminations.push((cell, *digit));
                        }
                    }
                }
                if eliminations.is_empty() {
                    return false;
                }
                found = Some(ur_move(
                    board,
                    3,
                    corners,
                    &[left, right],
                    digit_a,
                    digit_b,
                    vec![],
                    eliminations.clone(),
                    format!(
                        "Unique rectangle type 3 removes {} from the rest of {}.",
                        digit_text(&extra_digits),
                        house_name(house)
                    ),
                    format!(
                        "The guardians {} act as a locked set on {} with {}. Those digits are removed from {}.",
                        join_labels(&[left, right]),
                        digit_text(&extra_digits),
                        join_labels(&chosen),
                        elimination_labels(&eliminations)
                    ),
                    format!(
                        "A {digit_a}/{digit_b} rectangle has extra candidates {} in {}.",
                        digit_text(&extra_digits),
                        join_labels(&[left, right])
                    ),
                    "The extra digits plus the helper cells form a naked set, so they are locked in that house.".into(),
                    format!(
                        "Eliminate {} from {}.",
                        digit_text(&extra_digits),
                        elimination_labels(&eliminations)
                    ),
                ));
                true
            });
            if found.is_some() {
                return found;
            }
        }
    }
    None
}

fn shared_houses(left: usize, right: usize) -> Vec<usize> {
    let mut houses = Vec::new();
    if left / 9 == right / 9 {
        houses.push(left / 9);
    }
    if left % 9 == right % 9 {
        houses.push(9 + left % 9);
    }
    if box_index(left) == box_index(right) {
        houses.push(18 + box_index(left));
    }
    houses
}

fn ur_type4(
    board: &Board,
    corners: &[usize; 4],
    digit_a: u8,
    digit_b: u8,
    pair: u16,
) -> Option<Move> {
    let lines = [
        (corners[0], corners[1], corners[2], corners[3]),
        (corners[2], corners[3], corners[0], corners[1]),
        (corners[0], corners[2], corners[1], corners[3]),
        (corners[1], corners[3], corners[0], corners[2]),
    ];
    for (roof_a, roof_b, floor_a, floor_b) in lines {
        if board.mask(floor_a) != pair || board.mask(floor_b) != pair {
            continue;
        }
        for locked in [digit_a, digit_b] {
            let other = if locked == digit_a { digit_b } else { digit_a };
            if !conjugate_on(board, locked, roof_a, roof_b) {
                continue;
            }
            if !board.has(roof_a, other) && !board.has(roof_b, other) {
                continue;
            }
            let eliminations = [roof_a, roof_b]
                .into_iter()
                .filter(|&cell| board.has(cell, other))
                .map(|cell| (cell, other))
                .collect::<Vec<_>>();
            if eliminations.is_empty() {
                continue;
            }
            return Some(ur_move(
                board,
                4,
                corners,
                &[roof_a, roof_b],
                digit_a,
                digit_b,
                vec![],
                eliminations,
                format!(
                    "Unique rectangle type 4 removes {other} from {} and {}.",
                    label(roof_a),
                    label(roof_b)
                ),
                format!(
                    "{locked} is locked in {} and {}. Keeping {other} there would complete a {digit_a}/{digit_b} deadly rectangle.",
                    label(roof_a),
                    label(roof_b)
                ),
                format!(
                    "{locked} appears only in {} and {} inside their shared house, on a {digit_a}/{digit_b} rectangle.",
                    label(roof_a),
                    label(roof_b)
                ),
                format!(
                    "One of those cells is {locked}, so neither can be {other} without forming two solutions."
                ),
                format!("Eliminate {other} from {} and {}.", label(roof_a), label(roof_b)),
            ));
        }
    }
    None
}

fn conjugate_on(board: &Board, digit: u8, left: usize, right: usize) -> bool {
    shared_houses(left, right).into_iter().any(|house| {
        let hits: Vec<usize> = house_cells(house)
            .into_iter()
            .filter(|&cell| board.has(cell, digit) || board.value(cell) == digit)
            .collect();
        hits.len() == 2 && hits.contains(&left) && hits.contains(&right)
    })
}

fn diagonal_pairs(corners: &[usize; 4]) -> [([usize; 2], [usize; 2]); 2] {
    [
        ([corners[0], corners[3]], [corners[1], corners[2]]),
        ([corners[1], corners[2]], [corners[0], corners[3]]),
    ]
}

fn confined_to_rectangle(board: &Board, digit: u8, corners: &[usize; 4]) -> bool {
    let rows = [corners[0] / 9, corners[2] / 9];
    let cols = [corners[0] % 9, corners[1] % 9];
    for row in rows {
        for col in 0..9 {
            let cell = cell_index(row, col);
            if board.has(cell, digit) && !corners.contains(&cell) {
                return false;
            }
        }
    }
    for col in cols {
        for row in 0..9 {
            let cell = cell_index(row, col);
            if board.has(cell, digit) && !corners.contains(&cell) {
                return false;
            }
        }
    }
    true
}

fn ur_type5(
    board: &Board,
    corners: &[usize; 4],
    digit_a: u8,
    digit_b: u8,
    pair: u16,
) -> Option<Move> {
    for (bi, extra) in diagonal_pairs(corners) {
        if board.mask(bi[0]) != pair || board.mask(bi[1]) != pair {
            continue;
        }
        if extra.iter().all(|&cell| board.mask(cell) == pair) {
            continue;
        }
        for locked in [digit_a, digit_b] {
            if !confined_to_rectangle(board, locked, corners) {
                continue;
            }
            let weak = if locked == digit_a { digit_b } else { digit_a };
            let eliminations = bi
                .into_iter()
                .filter(|&cell| board.has(cell, weak))
                .map(|cell| (cell, weak))
                .collect::<Vec<_>>();
            if eliminations.is_empty() {
                continue;
            }
            return Some(ur_move(
                board,
                5,
                corners,
                &bi,
                digit_a,
                digit_b,
                vec![],
                eliminations,
                format!(
                    "Unique rectangle type 5 removes {weak} from the bivalue diagonal."
                ),
                format!(
                    "{locked} is confined to the rectangle, so the bivalue cells {} cannot be {weak}.",
                    join_labels(&bi)
                ),
                format!(
                    "{} are exactly {{ {digit_a}, {digit_b} }}, and {locked} has no candidate outside the rectangle in these rows and columns.",
                    join_labels(&bi)
                ),
                format!(
                    "If either bivalue cell were {weak}, {locked} would finish a deadly rectangle on the other diagonal."
                ),
                format!("Eliminate {weak} from {}.", join_labels(&bi)),
            ));
        }
    }
    None
}

fn ur_type6(
    board: &Board,
    corners: &[usize; 4],
    digit_a: u8,
    digit_b: u8,
    pair: u16,
) -> Option<Move> {
    for (bi, extra) in diagonal_pairs(corners) {
        if board.mask(bi[0]) != pair || board.mask(bi[1]) != pair {
            continue;
        }
        if extra.iter().any(|&cell| board.mask(cell) == pair) {
            continue;
        }
        for locked in [digit_a, digit_b] {
            if !confined_to_rectangle(board, locked, corners) {
                continue;
            }
            let eliminations = extra
                .into_iter()
                .filter(|&cell| board.has(cell, locked))
                .map(|cell| (cell, locked))
                .collect::<Vec<_>>();
            if eliminations.is_empty() {
                continue;
            }
            return Some(ur_move(
                board,
                6,
                corners,
                &extra,
                digit_a,
                digit_b,
                vec![],
                eliminations,
                format!(
                    "Unique rectangle type 6 removes {locked} from the cells with extra candidates."
                ),
                format!(
                    "{locked} is confined to the rectangle, so it cannot sit in {}.",
                    join_labels(&extra)
                ),
                format!(
                    "The opposite diagonal {} is exactly {{ {digit_a}, {digit_b} }}, and {locked} forms an X-Wing on the rectangle.",
                    join_labels(&bi)
                ),
                format!(
                    "Placing {locked} in an extra cell would force the bivalue diagonal to finish a deadly rectangle."
                ),
                format!("Eliminate {locked} from {}.", join_labels(&extra)),
            ));
        }
    }
    None
}

fn hidden_avoidable(board: &Board) -> Option<Move> {
    hidden_ur(board).or_else(|| avoidable(board))
}

fn hidden_ur(board: &Board) -> Option<Move> {
    for row_a in 0..9 {
        for row_b in (row_a + 1)..9 {
            for col_a in 0..9 {
                for col_b in (col_a + 1)..9 {
                    let corners = [
                        cell_index(row_a, col_a),
                        cell_index(row_a, col_b),
                        cell_index(row_b, col_a),
                        cell_index(row_b, col_b),
                    ];
                    if !two_boxes(&corners) || corners.iter().any(|cell| !board.is_empty(*cell)) {
                        continue;
                    }
                    for digit_a in 1..=8 {
                        for digit_b in (digit_a + 1)..=9 {
                            let pair = (1 << (digit_a - 1)) | (1 << (digit_b - 1));
                            if corners.iter().any(|&cell| board.mask(cell) & pair != pair) {
                                continue;
                            }
                            let bivalue: Vec<usize> = corners
                                .iter()
                                .copied()
                                .filter(|&cell| board.mask(cell) == pair)
                                .collect();
                            if bivalue.len() != 1 {
                                continue;
                            }
                            let pivot = bivalue[0];
                            let opposite = corners
                                .iter()
                                .copied()
                                .find(|cell| cell / 9 != pivot / 9 && cell % 9 != pivot % 9)
                                .unwrap();
                            for locked in [digit_a, digit_b] {
                                if !strong_row_and_col(board, locked, opposite, &corners) {
                                    continue;
                                }
                                let weak = if locked == digit_a { digit_b } else { digit_a };
                                if !board.has(opposite, weak) {
                                    continue;
                                }
                                return Some(make(
                                    "hidden_avoidable_rectangle",
                                    "hidden_rectangle.type1",
                                    json!({
                                        "kind": "hidden",
                                        "digits": [digit_a, digit_b],
                                        "locked": locked,
                                        "cell": label(opposite),
                                    }),
                                    pattern(
                                        board,
                                        &corners
                                            .iter()
                                            .map(|cell| {
                                                (
                                                    *cell,
                                                    if *cell == opposite {
                                                        "target"
                                                    } else if *cell == pivot {
                                                        "bivalue"
                                                    } else {
                                                        "rectangle"
                                                    },
                                                )
                                            })
                                            .collect::<Vec<_>>(),
                                    ),
                                    vec![],
                                    vec![(opposite, weak)],
                                    format!(
                                        "A hidden rectangle removes {weak} from {}.",
                                        label(opposite)
                                    ),
                                    format!(
                                        "{locked} is strongly linked through {} in both its row and column. {weak} is removed from that cell.",
                                        label(opposite)
                                    ),
                                    format!(
                                        "{} is the bivalue corner {{ {digit_a}, {digit_b} }}. {} sees strong links on {locked}.",
                                        label(pivot),
                                        label(opposite)
                                    ),
                                    format!(
                                        "If {} were {weak}, {locked} would close a deadly rectangle.",
                                        label(opposite)
                                    ),
                                    format!("Eliminate {weak} from {}.", label(opposite)),
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

fn strong_row_and_col(board: &Board, digit: u8, cell: usize, corners: &[usize; 4]) -> bool {
    let row_hits: Vec<usize> = (0..9)
        .filter(|&col| board.has(cell_index(cell / 9, col), digit))
        .collect();
    let col_hits: Vec<usize> = (0..9)
        .filter(|&row| board.has(cell_index(row, cell % 9), digit))
        .collect();
    if row_hits.len() != 2 || col_hits.len() != 2 {
        return false;
    }
    let row_cells = [
        cell_index(cell / 9, row_hits[0]),
        cell_index(cell / 9, row_hits[1]),
    ];
    let col_cells = [
        cell_index(col_hits[0], cell % 9),
        cell_index(col_hits[1], cell % 9),
    ];
    row_cells.iter().all(|hit| corners.contains(hit))
        && col_cells.iter().all(|hit| corners.contains(hit))
}

fn avoidable(board: &Board) -> Option<Move> {
    for row_a in 0..9 {
        for row_b in (row_a + 1)..9 {
            for col_a in 0..9 {
                for col_b in (col_a + 1)..9 {
                    let corners = [
                        cell_index(row_a, col_a),
                        cell_index(row_a, col_b),
                        cell_index(row_b, col_a),
                        cell_index(row_b, col_b),
                    ];
                    if !two_boxes(&corners) {
                        continue;
                    }
                    let empty: Vec<usize> = corners
                        .iter()
                        .copied()
                        .filter(|&cell| board.is_empty(cell))
                        .collect();
                    if empty.len() != 1 {
                        continue;
                    }
                    let open = empty[0];
                    let filled: Vec<usize> = corners
                        .iter()
                        .copied()
                        .filter(|&cell| cell != open)
                        .collect();
                    if filled
                        .iter()
                        .any(|&cell| board.is_given(cell) || board.value(cell) == 0)
                    {
                        continue;
                    }
                    let (a, b, c) = rectangle_values(&corners, open, board);
                    if a == 0 || b == 0 || c == 0 || a == b || a != c || b == a {
                        continue;
                    }
                    // a and c are the same diagonal value only when the geometry matches.
                    // `rectangle_values` returns the two neighbours and the opposite.
                    if !board.has(open, a) {
                        continue;
                    }
                    return Some(make(
                        "hidden_avoidable_rectangle",
                        "avoidable_rectangle.type1",
                        json!({
                            "kind": "avoidable",
                            "digits": [a, b],
                            "cell": label(open),
                        }),
                        pattern(
                            board,
                            &corners
                                .iter()
                                .map(|cell| (*cell, if *cell == open { "target" } else { "placed" }))
                                .collect::<Vec<_>>(),
                        ),
                        vec![],
                        vec![(open, a)],
                        format!(
                            "An avoidable rectangle removes {a} from {}.",
                            label(open)
                        ),
                        format!(
                            "Three solved cells that are not givens already show {a} and {b}. {} cannot be {a}, or the four cells could be swapped.",
                            label(open)
                        ),
                        format!(
                            "{} , {} and {} are solved with {a}/{b} and none of them is a given. {} still has {a}.",
                            label(filled[0]),
                            label(filled[1]),
                            label(filled[2]),
                            label(open)
                        ),
                        "A rectangle of two digits with no given would have two solutions, so the remaining cell cannot complete it.".into(),
                        format!("Eliminate {a} from {}.", label(open)),
                    ));
                }
            }
        }
    }
    None
}

fn rectangle_values(corners: &[usize; 4], open: usize, board: &Board) -> (u8, u8, u8) {
    let neighbours: Vec<usize> = corners
        .iter()
        .copied()
        .filter(|&cell| cell != open && sees(cell, open))
        .collect();
    let opposite = corners
        .iter()
        .copied()
        .find(|cell| *cell != open && !sees(*cell, open))
        .unwrap();
    if neighbours.len() != 2 {
        return (0, 0, 0);
    }
    let left = board.value(neighbours[0]);
    let right = board.value(neighbours[1]);
    let far = board.value(opposite);
    if left == 0 || right == 0 || far == 0 {
        return (0, 0, 0);
    }
    if left == right && far != left {
        (far, left, far)
    } else {
        (0, 0, 0)
    }
}

fn bug_plus_one(board: &Board) -> Option<Move> {
    let mut triple = None;
    let mut counts = [[0u8; 10]; 27];
    for cell in 0..81 {
        if !board.is_empty(cell) {
            continue;
        }
        let count = board.mask(cell).count_ones();
        if count == 3 && triple.is_none() {
            triple = Some(cell);
        } else if count != 2 {
            return None;
        }
        for digit in digit_list(board.mask(cell)) {
            counts[cell / 9][digit as usize] += 1;
            counts[9 + cell % 9][digit as usize] += 1;
            counts[18 + box_index(cell)][digit as usize] += 1;
        }
    }
    let triple = triple?;
    let mut extra = None;
    for house in 0..27 {
        if !house_cells(house).contains(&triple) {
            continue;
        }
        for digit in digit_list(board.mask(triple)) {
            let count = counts[house][digit as usize];
            if count == 3 && extra.is_none() {
                extra = Some(digit);
            } else if count != 0 && count != 2 && !(count == 3 && extra == Some(digit)) {
                return None;
            }
        }
    }
    for house in 0..27 {
        for digit in 1..=9 {
            let count = counts[house][digit as usize];
            if count == 0 || count == 2 {
                continue;
            }
            if count == 3 && extra == Some(digit) && house_cells(house).contains(&triple) {
                continue;
            }
            return None;
        }
    }
    let digit = extra?;
    if board.mask(triple).count_ones() != 3 || !board.has(triple, digit) {
        return None;
    }
    Some(make(
        "bug_plus_one",
        "bug_plus_one.standard",
        json!({"cell": label(triple), "digit": digit}),
        pattern(board, &[(triple, "triple")]),
        vec![(triple, digit)],
        vec![],
        format!(
            "BUG+1 places {digit} in {}.",
            label(triple)
        ),
        format!(
            "Every unsolved cell has two candidates except {} which has three. {digit} is the candidate that appears three times in a house, so the cell is {digit}.",
            label(triple)
        ),
        format!(
            "{} is the only cell with three candidates, and {digit} is the extra occurrence.",
            label(triple)
        ),
        "In a binary universal grave the extra candidate that appears three times is the true digit.".into(),
        format!("Place {digit} in {}.", label(triple)),
    ))
}

fn simple_colors(board: &Board) -> Option<Move> {
    for digit in 1..=9 {
        let components = color_components(board, digit);
        for component in components {
            if component.len() < 2 {
                continue;
            }
            let colors = color_map(&component);
            if let Some(cell) = same_color_conflict(&colors) {
                let false_color = colors
                    .iter()
                    .find(|(node, _)| *node == cell)
                    .map(|(_, color)| *color)?;
                let targets: Vec<usize> = colors
                    .iter()
                    .filter(|(_, color)| *color == false_color)
                    .map(|(cell, _)| *cell)
                    .filter(|cell| board.has(*cell, digit))
                    .collect();
                if targets.is_empty() {
                    continue;
                }
                return Some(color_move(
                    board,
                    "simple_colors",
                    "simple_colors.contradiction",
                    digit,
                    &colors,
                    &targets,
                    format!("Simple colours find that one colour of {digit} sees itself."),
                    format!(
                        "Two cells of the same colour on {digit} see each other, so that colour is false and {digit} is removed from {}.",
                        join_labels(&targets)
                    ),
                ));
            }
            let colored: Vec<usize> = colors.iter().map(|(cell, _)| *cell).collect();
            for cell in 0..81 {
                if colored.contains(&cell) || !board.has(cell, digit) {
                    continue;
                }
                let sees_true = colors
                    .iter()
                    .any(|(node, color)| *color && sees(cell, *node));
                let sees_false = colors
                    .iter()
                    .any(|(node, color)| !*color && sees(cell, *node));
                if sees_true && sees_false {
                    return Some(color_move(
                        board,
                        "simple_colors",
                        "simple_colors.seen",
                        digit,
                        &colors,
                        &[cell],
                        format!("Simple colours remove {digit} from a cell that sees both colours."),
                        format!(
                            "{} sees both colours of the {digit} conjugate chain, so it cannot be {digit}.",
                            label(cell)
                        ),
                    ));
                }
            }
        }
    }
    None
}

fn color_move(
    board: &Board,
    skill: &'static str,
    template: &'static str,
    digit: u8,
    colors: &[(usize, bool)],
    targets: &[usize],
    short: String,
    observation: String,
) -> Move {
    let roles = colors
        .iter()
        .map(|(cell, color)| (*cell, if *color { "color_a" } else { "color_b" }))
        .collect::<Vec<_>>();
    chain_elim(
        board,
        skill,
        template,
        digit,
        &roles,
        targets,
        json!({
            "digit": digit,
            "colors": colors.iter().map(|(cell, color)| json!({"cell": label(*cell), "color": if *color { "a" } else { "b" }})).collect::<Vec<_>>(),
        }),
        short.clone(),
        observation.clone(),
        observation,
        "Conjugate chains give each linked cell the opposite truth of its partner.".into(),
        format!("Eliminate {digit} from {}.", join_labels(targets)),
    )
}

fn color_components(board: &Board, digit: u8) -> Vec<Vec<(usize, usize)>> {
    let pairs = conjugate_pairs(board, digit);
    let mut seen = [false; 81];
    let mut components = Vec::new();
    let mut nodes: Vec<usize> = pairs
        .iter()
        .flat_map(|(left, right)| [*left, *right])
        .collect();
    nodes.sort_unstable();
    nodes.dedup();
    for start in nodes {
        if seen[start] {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        let mut edges = Vec::new();
        while let Some(cell) = stack.pop() {
            for &(left, right) in &pairs {
                let other = if left == cell {
                    Some(right)
                } else if right == cell {
                    Some(left)
                } else {
                    None
                };
                if let Some(other) = other {
                    edges.push((cell.min(other), cell.max(other)));
                    if !seen[other] {
                        seen[other] = true;
                        stack.push(other);
                    }
                }
            }
        }
        edges.sort_unstable();
        edges.dedup();
        if !edges.is_empty() {
            components.push(edges);
        }
    }
    components
}

fn color_map(edges: &[(usize, usize)]) -> Vec<(usize, bool)> {
    let mut color = [None; 81];
    let start = edges[0].0;
    let mut stack = vec![start];
    color[start] = Some(true);
    while let Some(cell) = stack.pop() {
        for &(left, right) in edges {
            let other = if left == cell {
                Some(right)
            } else if right == cell {
                Some(left)
            } else {
                None
            };
            if let Some(other) = other {
                let next = !color[cell].unwrap();
                if color[other].is_none() {
                    color[other] = Some(next);
                    stack.push(other);
                }
            }
        }
    }
    let mut cells = Vec::new();
    for cell in 0..81 {
        if let Some(bit) = color[cell] {
            cells.push((cell, bit));
        }
    }
    cells
}

fn same_color_conflict(colors: &[(usize, bool)]) -> Option<usize> {
    for left in 0..colors.len() {
        for right in (left + 1)..colors.len() {
            if colors[left].1 == colors[right].1 && sees(colors[left].0, colors[right].0) {
                return Some(colors[left].0);
            }
        }
    }
    None
}

fn multi_colors(board: &Board) -> Option<Move> {
    for digit in 1..=9 {
        let components: Vec<Vec<(usize, bool)>> = color_components(board, digit)
            .into_iter()
            .map(|edges| color_map(&edges))
            .filter(|colors| same_color_conflict(colors).is_none() && colors.len() >= 2)
            .collect();
        for left in 0..components.len() {
            for right in (left + 1)..components.len() {
                for flip in [false, true] {
                    let a = |cell_color: bool| cell_color ^ false;
                    let b = |cell_color: bool| cell_color ^ flip;
                    let sees_pair = components[left].iter().any(|(cell_a, color_a)| {
                        components[right].iter().any(|(cell_b, color_b)| {
                            a(*color_a) && b(*color_b) && sees(*cell_a, *cell_b)
                        })
                    });
                    if !sees_pair {
                        continue;
                    }
                    let mut targets = Vec::new();
                    for cell in 0..81 {
                        if components[left].iter().any(|(node, _)| *node == cell)
                            || components[right].iter().any(|(node, _)| *node == cell)
                            || !board.has(cell, digit)
                        {
                            continue;
                        }
                        let sees_a = components[left]
                            .iter()
                            .any(|(node, color)| !a(*color) && sees(cell, *node));
                        let sees_b = components[right]
                            .iter()
                            .any(|(node, color)| !b(*color) && sees(cell, *node));
                        if sees_a && sees_b {
                            targets.push(cell);
                        }
                    }
                    if targets.is_empty() {
                        continue;
                    }
                    let mut colors = components[left].clone();
                    colors.extend(components[right].iter().copied());
                    return Some(color_move(
                        board,
                        "multi_colors",
                        "multi_colors.standard",
                        digit,
                        &colors,
                        &targets,
                        format!("Multi-colours remove {digit} from cells that see the opposite colours."),
                        format!(
                            "Two conjugate chains on {digit} meet, so a cell seeing both opposite colours loses {digit}: {}.",
                            join_labels(&targets)
                        ),
                    ));
                }
            }
        }
    }
    None
}

fn x_chain(board: &Board) -> Option<Move> {
    const BUDGET: u32 = 40_000;
    for digit in 1..=9 {
        let nodes: Vec<usize> = (0..81).filter(|&cell| board.has(cell, digit)).collect();
        let pairs = conjugate_pairs(board, digit);
        let mut budget = BUDGET;
        for &start in &nodes {
            let mut path = vec![start];
            if let Some(found) = x_walk(board, digit, &nodes, &pairs, &mut path, true, &mut budget)
            {
                return Some(found);
            }
            if budget == 0 {
                return None;
            }
        }
    }
    None
}

fn x_walk(
    board: &Board,
    digit: u8,
    nodes: &[usize],
    pairs: &[(usize, usize)],
    path: &mut Vec<usize>,
    want_strong: bool,
    budget: &mut u32,
) -> Option<Move> {
    if *budget == 0 {
        return None;
    }
    *budget -= 1;
    if path.len() >= 4 && !want_strong {
        let start = path[0];
        let end = *path.last().unwrap();
        let skip = path.clone();
        let targets = common_seen(board, digit, &[start, end], &skip);
        if !targets.is_empty() {
            let roles = path
                .iter()
                .enumerate()
                .map(|(index, cell)| {
                    (
                        *cell,
                        if index == 0 || index + 1 == path.len() {
                            "end"
                        } else {
                            "link"
                        },
                    )
                })
                .collect::<Vec<_>>();
            return Some(chain_elim(
                board,
                "x_chain",
                "x_chain.standard",
                digit,
                &roles,
                &targets,
                json!({"digit": digit, "chain": path.iter().map(|cell| label(*cell)).collect::<Vec<_>>()}),
                format!("An X-chain on {digit} removes {digit} from cells that see both ends."),
                format!(
                    "The chain {} starts and ends on strong links. {digit} is removed from {}.",
                    join_labels(path),
                    join_labels(&targets)
                ),
                format!("The X-chain on {digit} is {}.", join_labels(path)),
                "Alternating strong and weak links make one of the two ends true.".into(),
                format!("Eliminate {digit} from {}.", join_labels(&targets)),
            ));
        }
    }
    if path.len() >= 8 {
        return None;
    }
    let current = *path.last().unwrap();
    for &next in nodes {
        if path.contains(&next) || !sees(current, next) {
            continue;
        }
        let strong = pairs.iter().any(|&(left, right)| {
            (left == current && right == next) || (right == current && left == next)
        });
        if strong != want_strong {
            continue;
        }
        path.push(next);
        if let Some(found) = x_walk(board, digit, nodes, pairs, path, !want_strong, budget) {
            return Some(found);
        }
        path.pop();
        if *budget == 0 {
            return None;
        }
    }
    None
}

fn xy_chain(board: &Board) -> Option<Move> {
    let cells: Vec<usize> = (0..81)
        .filter(|&cell| board.is_empty(cell) && board.mask(cell).count_ones() == 2)
        .collect();
    const BUDGET: u32 = 40_000;
    let mut budget = BUDGET;
    for &start in &cells {
        let digits = digit_list(board.mask(start));
        for &out in &digits {
            let target_digit = other_digit(&digits, out);
            let mut path = vec![start];
            if let Some(found) = xy_walk(board, &cells, &mut path, out, target_digit, &mut budget) {
                return Some(found);
            }
            if budget == 0 {
                return None;
            }
        }
    }
    None
}

fn xy_walk(
    board: &Board,
    cells: &[usize],
    path: &mut Vec<usize>,
    entered_on: u8,
    target_digit: u8,
    budget: &mut u32,
) -> Option<Move> {
    if *budget == 0 {
        return None;
    }
    *budget -= 1;
    let current = *path.last().unwrap();
    let digits = digit_list(board.mask(current));
    let exit_digit = if path.len() == 1 {
        entered_on
    } else {
        other_digit(&digits, entered_on)
    };
    if path.len() >= 4 && exit_digit == target_digit {
        let start = path[0];
        let end = current;
        let targets = common_seen(board, target_digit, &[start, end], path);
        if !targets.is_empty() {
            let roles = path
                .iter()
                .enumerate()
                .map(|(index, cell)| {
                    (
                        *cell,
                        if index == 0 || index + 1 == path.len() {
                            "end"
                        } else {
                            "link"
                        },
                    )
                })
                .collect::<Vec<_>>();
            return Some(chain_elim(
                board,
                "xy_chain",
                "xy_chain.standard",
                target_digit,
                &roles,
                &targets,
                json!({
                    "digit": target_digit,
                    "chain": path.iter().map(|cell| label(*cell)).collect::<Vec<_>>(),
                }),
                format!(
                    "An XY-chain removes {target_digit} from cells that see both ends."
                ),
                format!(
                    "The bivalue chain {} starts and ends on {target_digit}. It is removed from {}.",
                    join_labels(path),
                    join_labels(&targets)
                ),
                format!(
                    "Each link is a shared candidate between bivalue cells: {}.",
                    join_labels(path)
                ),
                format!(
                    "One of the two end cells is {target_digit}, so a cell seeing both ends is not."
                ),
                format!("Eliminate {target_digit} from {}.", join_labels(&targets)),
            ));
        }
    }
    if path.len() >= 8 {
        return None;
    }
    for &next in cells {
        if path.contains(&next) || !sees(current, next) || !board.has(next, exit_digit) {
            continue;
        }
        path.push(next);
        if let Some(found) = xy_walk(board, cells, path, exit_digit, target_digit, budget) {
            return Some(found);
        }
        path.pop();
        if *budget == 0 {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod skill_tests {
    use super::*;
    use crate::board::{bit, cell_index, Board};
    use crate::grid::sample_solution;
    use crate::solver::commit;
    use crate::trace::validate_step;

    fn bits(digits: &[u8]) -> u16 {
        digits.iter().fold(0, |mask, digit| mask | bit(*digit))
    }

    fn filled() -> Board {
        let solution = sample_solution();
        let mut board = Board::from_masks([0; 81]);
        for cell in 0..81 {
            board.set_filled(cell, solution.cells()[cell]);
        }
        board
    }

    fn open(board: &mut Board, row: usize, col: usize, digits: &[u8]) {
        board.set_candidates(cell_index(row, col), bits(digits));
    }

    fn fires(board: &Board, skill: &str) -> crate::trace::Step {
        let found = find(skill, board).unwrap_or_else(|| panic!("{skill} did not fire"));
        assert_eq!(found.skill_id, skill, "{skill} returned {}", found.skill_id);
        let mut working = board.clone();
        let step = commit(&mut working, &found, 3).unwrap_or_else(|err| panic!("{skill}: {err}"));
        validate_step(&step).unwrap();
        assert_eq!(step.index, 3);
        assert!(!step.template_id.is_empty());
        assert!(!step.pattern.is_empty(), "{skill} has no pattern");
        assert!(step.pattern.iter().all(|cell| !cell.role.is_empty()));
        for text in [
            step.reason.short.as_str(),
            step.reason.detailed.as_str(),
            step.reason.observation.as_str(),
            step.reason.deduction.as_str(),
            step.reason.action.as_str(),
        ] {
            assert!(!text.trim().is_empty(), "{skill} reason is incomplete");
        }
        assert_eq!(step.candidates_after.len(), 81);
        assert!(!step.placements.is_empty() || !step.eliminations.is_empty());
        step
    }

    fn has_elim(step: &crate::trace::Step, row: usize, col: usize, digit: u8) -> bool {
        step.eliminations
            .iter()
            .any(|item| item.r == row as u8 && item.c == col as u8 && item.d == digit)
    }

    fn has_place(step: &crate::trace::Step, row: usize, col: usize, digit: u8) -> bool {
        step.placements
            .iter()
            .any(|item| item.r == row as u8 && item.c == col as u8 && item.d == digit)
    }

    #[test]
    fn full_house_places_the_missing_digit() {
        let mut board = filled();
        open(&mut board, 0, 8, &[8, 9]);
        let step = fires(&board, "full_house");
        assert!(has_place(&step, 0, 8, 9));
        assert_eq!(step.candidates_after[8] & bit(9), bit(9));
    }

    #[test]
    fn naked_single_places_the_only_candidate() {
        let mut board = filled();
        open(&mut board, 0, 1, &[4]);
        open(&mut board, 0, 2, &[4, 5]);
        let step = fires(&board, "naked_single");
        assert!(has_place(&step, 0, 1, 4));
    }

    #[test]
    fn hidden_single_places_the_only_cell_for_a_digit() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 2]);
        open(&mut board, 0, 1, &[2, 3]);
        let step = fires(&board, "hidden_single");
        assert!(has_place(&step, 0, 0, 1));
    }

    #[test]
    fn pointing_clears_the_digit_outside_the_box() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 4]);
        open(&mut board, 0, 1, &[1, 5]);
        open(&mut board, 0, 5, &[1, 6]);
        let step = fires(&board, "pointing");
        assert!(has_elim(&step, 0, 5, 1));
    }

    #[test]
    fn claiming_clears_the_digit_in_the_rest_of_the_box() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 4]);
        open(&mut board, 0, 1, &[1, 5]);
        open(&mut board, 1, 0, &[1, 6]);
        let step = fires(&board, "claiming");
        assert!(has_elim(&step, 1, 0, 1));
    }

    #[test]
    fn naked_pair_removes_its_digits_from_the_house() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 2]);
        open(&mut board, 0, 1, &[1, 2]);
        open(&mut board, 0, 2, &[1, 3]);
        let step = fires(&board, "naked_pair");
        assert!(has_elim(&step, 0, 2, 1));
    }

    #[test]
    fn hidden_pair_strips_other_candidates() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 2, 3]);
        open(&mut board, 0, 1, &[1, 2, 4]);
        let step = fires(&board, "hidden_pair");
        assert!(has_elim(&step, 0, 0, 3));
        assert!(has_elim(&step, 0, 1, 4));
    }

    #[test]
    fn naked_triple_locks_three_digits() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 2]);
        open(&mut board, 0, 1, &[1, 3]);
        open(&mut board, 0, 2, &[2, 3]);
        open(&mut board, 0, 3, &[1, 4]);
        let step = fires(&board, "naked_triple");
        assert!(has_elim(&step, 0, 3, 1));
    }

    #[test]
    fn hidden_triple_strips_the_three_cells() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 2, 3, 4]);
        open(&mut board, 0, 1, &[1, 2, 3, 5]);
        open(&mut board, 0, 2, &[1, 2, 3, 6]);
        let step = fires(&board, "hidden_triple");
        assert!(has_elim(&step, 0, 0, 4));
    }

    #[test]
    fn xy_wing_removes_the_common_pincer_digit() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 2]);
        open(&mut board, 0, 1, &[1, 3]);
        open(&mut board, 1, 0, &[2, 3]);
        open(&mut board, 1, 1, &[3, 4]);
        let step = fires(&board, "xy_wing");
        assert!(has_elim(&step, 1, 1, 3));
    }

    #[test]
    fn xyz_wing_removes_the_digit_seen_by_all_three() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 2, 3]);
        open(&mut board, 0, 1, &[1, 3]);
        open(&mut board, 1, 0, &[2, 3]);
        open(&mut board, 1, 1, &[3, 4]);
        let step = fires(&board, "xyz_wing");
        assert!(has_elim(&step, 1, 1, 3));
    }

    #[test]
    fn naked_quad_locks_four_digits() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 2]);
        open(&mut board, 0, 1, &[1, 3]);
        open(&mut board, 0, 2, &[1, 4]);
        open(&mut board, 0, 3, &[2, 3, 4]);
        open(&mut board, 0, 4, &[1, 5]);
        let step = fires(&board, "naked_quad");
        assert!(has_elim(&step, 0, 4, 1));
    }

    #[test]
    fn hidden_quad_strips_other_notes() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 2, 3, 4, 5]);
        open(&mut board, 0, 1, &[1, 2, 3, 4, 6]);
        open(&mut board, 0, 2, &[1, 2, 3, 4, 7]);
        open(&mut board, 0, 3, &[1, 2, 3, 4, 8]);
        let step = fires(&board, "hidden_quad");
        assert!(has_elim(&step, 0, 0, 5));
    }

    #[test]
    fn x_wing_covers_two_columns() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 4]);
        open(&mut board, 0, 1, &[1, 5]);
        open(&mut board, 1, 0, &[1, 6]);
        open(&mut board, 1, 1, &[1, 7]);
        open(&mut board, 2, 0, &[1, 8]);
        let step = fires(&board, "x_wing");
        assert!(has_elim(&step, 2, 0, 1));
        let deduction = step.reason.deduction.to_lowercase();
        assert!(!deduction.contains("fish"), "{}", step.reason.deduction);
        assert!(!deduction.contains("cover"), "{}", step.reason.deduction);
        assert!(deduction.contains("cannot go"), "{}", step.reason.deduction);
    }

    #[test]
    fn w_wing_links_two_equal_pairs() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 2]);
        open(&mut board, 4, 4, &[1, 2]);
        open(&mut board, 0, 8, &[1, 3]);
        open(&mut board, 4, 8, &[1, 3]);
        open(&mut board, 0, 4, &[2, 5]);
        let step = fires(&board, "w_wing");
        assert!(has_elim(&step, 0, 4, 2), "{:?}", step.eliminations);
    }

    #[test]
    fn skyscraper_removes_the_digit_from_cells_seeing_both_tops() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 4]);
        open(&mut board, 0, 1, &[1, 5]);
        open(&mut board, 1, 0, &[1, 6]);
        open(&mut board, 1, 2, &[1, 7]);
        open(&mut board, 2, 1, &[1, 8]);
        let step = fires(&board, "skyscraper");
        assert!(has_elim(&step, 2, 1, 1), "{:?}", step.eliminations);
    }

    #[test]
    fn two_string_kite_joins_a_row_and_a_column() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 4]);
        open(&mut board, 0, 3, &[1, 5]);
        open(&mut board, 1, 4, &[1, 6]);
        open(&mut board, 4, 4, &[1, 7]);
        open(&mut board, 4, 0, &[1, 8]);
        let step = fires(&board, "two_string_kite");
        assert!(has_elim(&step, 4, 0, 1), "{:?}", step.eliminations);
    }

    #[test]
    fn turbot_fish_does_not_delete_the_solution_when_strong_links_share_a_cell() {
        // R7C6 is 2 in the sample solution. Two conjugate pairs share R1C1, so
        // the far cells are the same colour. The old rule deleted 2 from R7C6.
        let mut board = filled();
        open(&mut board, 0, 0, &[2, 5]);
        open(&mut board, 0, 5, &[2, 6]);
        open(&mut board, 6, 0, &[2, 7]);
        open(&mut board, 6, 5, &[2, 4]);
        assert_eq!(board.value(cell_index(6, 5)), 0);
        let found = find("turbot_fish", &board);
        if let Some(found) = found {
            assert!(
                !found
                    .eliminations
                    .iter()
                    .any(|&(cell, digit)| cell == cell_index(6, 5) && digit == 2),
                "turbot removed 2 from R7C6: {:?}",
                found.eliminations
            );
        }
    }

    #[test]
    fn turbot_fish_uses_a_box_link_between_strong_links() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 4]);
        open(&mut board, 0, 7, &[1, 5]);
        open(&mut board, 2, 1, &[1, 6]);
        open(&mut board, 2, 8, &[1, 7]);
        open(&mut board, 1, 6, &[1, 8]);
        let step = fires(&board, "turbot_fish");
        assert!(has_elim(&step, 1, 6, 1), "{:?}", step.eliminations);
    }

    #[test]
    fn empty_rectangle_uses_the_external_strong_link() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 4]);
        open(&mut board, 0, 1, &[1, 5]);
        open(&mut board, 2, 1, &[1, 6]);
        open(&mut board, 4, 1, &[1, 7]);
        open(&mut board, 4, 6, &[1, 8]);
        open(&mut board, 0, 6, &[1, 9]);
        let step = fires(&board, "empty_rectangle");
        assert!(has_elim(&step, 0, 6, 1), "{:?}", step.eliminations);
    }

    #[test]
    fn wxyz_wing_removes_the_shared_digit() {
        let mut board = filled();
        open(&mut board, 4, 4, &[1, 2, 3, 4]);
        open(&mut board, 4, 5, &[1, 4]);
        open(&mut board, 5, 4, &[2, 4]);
        open(&mut board, 5, 5, &[3, 4]);
        open(&mut board, 5, 3, &[4, 6]);
        let step = fires(&board, "wxyz_wing");
        assert!(has_elim(&step, 5, 3, 4), "{:?}", step.eliminations);
    }

    #[test]
    fn finned_x_wing_includes_the_fin_box() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 4]);
        open(&mut board, 0, 3, &[1, 5]);
        open(&mut board, 1, 0, &[1, 6]);
        open(&mut board, 1, 4, &[1, 7]);
        open(&mut board, 2, 3, &[1, 8]);
        let step = fires(&board, "finned_x_wing");
        assert!(has_elim(&step, 2, 3, 1), "{:?}", step.eliminations);
    }

    #[test]
    fn swordfish_covers_three_lines() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 4]);
        open(&mut board, 0, 1, &[1, 5]);
        open(&mut board, 1, 0, &[1, 6]);
        open(&mut board, 1, 2, &[1, 7]);
        open(&mut board, 2, 1, &[1, 8]);
        open(&mut board, 2, 2, &[1, 9]);
        open(&mut board, 3, 0, &[1, 3]);
        let step = fires(&board, "swordfish");
        assert!(has_elim(&step, 3, 0, 1), "{:?}", step.eliminations);
    }

    #[test]
    fn remote_pairs_clear_both_digits_from_cells_seeing_the_ends() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 2]);
        open(&mut board, 0, 1, &[1, 2]);
        open(&mut board, 1, 1, &[1, 2]);
        open(&mut board, 1, 2, &[1, 2]);
        open(&mut board, 0, 2, &[1, 3]);
        let step = fires(&board, "remote_pairs");
        assert!(has_elim(&step, 0, 2, 1), "{:?}", step.eliminations);
    }

    #[test]
    fn unique_rectangle_types_one_to_six_each_fire() {
        let mut type1 = filled();
        open(&mut type1, 0, 0, &[1, 2]);
        open(&mut type1, 0, 3, &[1, 2]);
        open(&mut type1, 1, 0, &[1, 2]);
        open(&mut type1, 1, 3, &[1, 2, 3]);
        let step = fires(&type1, "unique_rectangle");
        assert_eq!(step.template_id, "unique_rectangle.type1");
        assert!(has_elim(&step, 1, 3, 1) && has_elim(&step, 1, 3, 2));

        let mut type2 = filled();
        open(&mut type2, 0, 0, &[1, 2, 3]);
        open(&mut type2, 0, 3, &[1, 2, 3]);
        open(&mut type2, 1, 0, &[1, 2]);
        open(&mut type2, 1, 3, &[1, 2]);
        open(&mut type2, 0, 6, &[3, 4]);
        let found = unique_rectangle_type(&type2, 2).expect("type 2");
        let step = commit(&mut type2, &found, 0).unwrap();
        validate_step(&step).unwrap();
        assert_eq!(step.template_id, "unique_rectangle.type2");
        assert!(has_elim(&step, 0, 6, 3), "{:?}", step.eliminations);

        let mut type3 = filled();
        open(&mut type3, 0, 0, &[1, 2, 4]);
        open(&mut type3, 0, 3, &[1, 2, 5]);
        open(&mut type3, 1, 0, &[1, 2]);
        open(&mut type3, 1, 3, &[1, 2]);
        open(&mut type3, 0, 6, &[4, 5]);
        open(&mut type3, 0, 7, &[4, 8]);
        let found = unique_rectangle_type(&type3, 3).expect("type 3");
        let step = commit(&mut type3, &found, 0).unwrap();
        validate_step(&step).unwrap();
        assert_eq!(step.template_id, "unique_rectangle.type3");
        assert!(has_elim(&step, 0, 7, 4), "{:?}", step.eliminations);

        let mut type4 = filled();
        open(&mut type4, 0, 0, &[1, 2, 3]);
        open(&mut type4, 0, 3, &[1, 2, 4]);
        open(&mut type4, 1, 0, &[1, 2]);
        open(&mut type4, 1, 3, &[1, 2]);
        let found = unique_rectangle_type(&type4, 4).expect("type 4");
        let step = commit(&mut type4, &found, 0).unwrap();
        validate_step(&step).unwrap();
        assert_eq!(step.template_id, "unique_rectangle.type4");
        assert!(has_elim(&step, 0, 0, 2), "{:?}", step.eliminations);

        let mut type5 = filled();
        open(&mut type5, 0, 0, &[1, 2]);
        open(&mut type5, 1, 3, &[1, 2]);
        open(&mut type5, 0, 3, &[1, 2, 3]);
        open(&mut type5, 1, 0, &[1, 2, 4]);
        let found = unique_rectangle_type(&type5, 5).expect("type 5");
        let step = commit(&mut type5, &found, 0).unwrap();
        validate_step(&step).unwrap();
        assert_eq!(step.template_id, "unique_rectangle.type5");
        assert!(has_elim(&step, 0, 0, 2), "{:?}", step.eliminations);

        let mut type6 = filled();
        open(&mut type6, 0, 0, &[1, 2]);
        open(&mut type6, 1, 3, &[1, 2]);
        open(&mut type6, 0, 3, &[1, 2, 3]);
        open(&mut type6, 1, 0, &[1, 2, 4]);
        let found = unique_rectangle_type(&type6, 6).expect("type 6");
        let step = commit(&mut type6, &found, 0).unwrap();
        validate_step(&step).unwrap();
        assert_eq!(step.template_id, "unique_rectangle.type6");
        assert!(has_elim(&step, 0, 3, 1), "{:?}", step.eliminations);
    }

    #[test]
    fn finned_swordfish_keeps_the_fin_in_one_box() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 4]);
        open(&mut board, 0, 1, &[1, 5]);
        open(&mut board, 1, 0, &[1, 6]);
        open(&mut board, 1, 2, &[1, 7]);
        open(&mut board, 2, 1, &[1, 8]);
        open(&mut board, 2, 2, &[1, 9]);
        open(&mut board, 2, 3, &[1, 3]);
        open(&mut board, 3, 2, &[1, 4]);
        let step = fires(&board, "finned_swordfish");
        assert!(!step.eliminations.is_empty(), "{:?}", step.eliminations);
    }

    #[test]
    fn jellyfish_covers_four_lines() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 5]);
        open(&mut board, 0, 1, &[1, 6]);
        open(&mut board, 1, 0, &[1, 7]);
        open(&mut board, 1, 2, &[1, 8]);
        open(&mut board, 2, 1, &[1, 9]);
        open(&mut board, 2, 3, &[1, 4]);
        open(&mut board, 3, 2, &[1, 5]);
        open(&mut board, 3, 3, &[1, 6]);
        open(&mut board, 4, 0, &[1, 7]);
        let step = fires(&board, "jellyfish");
        assert!(has_elim(&step, 4, 0, 1), "{:?}", step.eliminations);
    }

    #[test]
    fn hidden_rectangle_and_avoidable_rectangle_both_fire() {
        let mut hidden = filled();
        open(&mut hidden, 0, 0, &[1, 2]);
        open(&mut hidden, 0, 3, &[1, 2, 3]);
        open(&mut hidden, 1, 0, &[1, 2, 4]);
        open(&mut hidden, 1, 3, &[1, 2, 5]);
        let step = fires(&hidden, "hidden_avoidable_rectangle");
        assert_eq!(step.template_id, "hidden_rectangle.type1");
        assert!(has_elim(&step, 1, 3, 2), "{:?}", step.eliminations);

        let mut avoid = filled();
        avoid.set_filled(cell_index(0, 0), 1);
        avoid.set_given(cell_index(0, 0), false);
        avoid.set_filled(cell_index(0, 3), 2);
        avoid.set_given(cell_index(0, 3), false);
        avoid.set_filled(cell_index(1, 0), 2);
        avoid.set_given(cell_index(1, 0), false);
        open(&mut avoid, 1, 3, &[1, 3]);
        let found = avoidable_rectangle(&avoid).expect("avoidable rectangle");
        let step = commit(&mut avoid, &found, 0).unwrap();
        validate_step(&step).unwrap();
        assert_eq!(step.skill_id, "hidden_avoidable_rectangle");
        assert_eq!(step.template_id, "avoidable_rectangle.type1");
        assert!(has_elim(&step, 1, 3, 1), "{:?}", step.eliminations);
    }

    #[test]
    fn bug_plus_one_places_the_extra_candidate() {
        let mut board = Board::from_masks([0; 81]);
        let rows = [
            "1 4 56 7 8 23 26 356 9",
            "2 8 69 4 5 39 1 36 7",
            "3 7 59 6 1 29 24 45 8",
            "9 5 3 8 7 1 46 46 2",
            "7 2 4 9 6 5 8 1 3",
            "8 6 1 3 2 4 9 7 5",
            "6 1 8 2 3 7 5 9 4",
            "5 9 7 1 4 8 3 2 6",
            "4 3 2 5 9 6 7 8 1",
        ];
        for (row, line) in rows.iter().enumerate() {
            for (col, notes) in line.split_whitespace().enumerate() {
                let digits: Vec<u8> = notes.bytes().map(|byte| byte - b'0').collect();
                if digits.len() == 1 {
                    board.set_filled(cell_index(row, col), digits[0]);
                } else {
                    open(&mut board, row, col, &digits);
                }
            }
        }
        let step = fires(&board, "bug_plus_one");
        assert!(has_place(&step, 0, 7, 6), "{:?}", step.placements);
    }

    #[test]
    fn simple_colors_remove_a_cell_that_sees_both_colours() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 4]);
        open(&mut board, 0, 8, &[1, 5]);
        open(&mut board, 8, 8, &[1, 6]);
        open(&mut board, 8, 0, &[1, 7]);
        open(&mut board, 4, 0, &[1, 8]);
        let step = fires(&board, "simple_colors");
        assert!(has_elim(&step, 4, 0, 1), "{:?}", step.eliminations);
    }

    #[test]
    fn multi_colors_use_two_conjugate_chains() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 4]);
        open(&mut board, 0, 2, &[1, 5]);
        open(&mut board, 1, 0, &[1, 6]);
        open(&mut board, 1, 2, &[1, 7]);
        open(&mut board, 8, 0, &[1, 8]);
        open(&mut board, 4, 2, &[1, 9]);
        let step = fires(&board, "multi_colors");
        assert!(has_elim(&step, 4, 2, 1), "{:?}", step.eliminations);
    }

    #[test]
    fn x_chain_alternates_strong_and_weak_links() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 4]);
        open(&mut board, 0, 8, &[1, 5]);
        open(&mut board, 1, 6, &[1, 6]);
        open(&mut board, 2, 7, &[1, 7]);
        open(&mut board, 2, 0, &[1, 8]);
        open(&mut board, 4, 0, &[1, 9]);
        let step = fires(&board, "x_chain");
        assert!(has_elim(&step, 4, 0, 1), "{:?}", step.eliminations);
    }

    #[test]
    fn xy_chain_links_bivalue_cells() {
        let mut board = filled();
        open(&mut board, 0, 0, &[1, 2]);
        open(&mut board, 0, 3, &[2, 3]);
        open(&mut board, 3, 3, &[3, 4]);
        open(&mut board, 3, 8, &[4, 1]);
        open(&mut board, 0, 8, &[1, 5]);
        let step = fires(&board, "xy_chain");
        assert!(has_elim(&step, 0, 8, 1), "{:?}", step.eliminations);
    }
}
