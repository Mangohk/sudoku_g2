//! Candidate board for the human-technique solver.
//!
//! Empty cells keep a bit per remaining digit. A filled cell keeps only its
//! digit. Bit 0 is digit 1. Snapshots stored on a step use the same bits.

use crate::grid::Grid;
use crate::Error;

pub const ALL_DIGITS: u16 = 0x1FF;

pub fn bit(digit: u8) -> u16 {
    debug_assert!((1..=9).contains(&digit));
    1u16 << (digit - 1)
}

pub fn has_digit(mask: u16, digit: u8) -> bool {
    mask & bit(digit) != 0
}

pub fn digit_list(mask: u16) -> Vec<u8> {
    (1..=9).filter(|&digit| has_digit(mask, digit)).collect()
}

pub fn cell_index(row: usize, col: usize) -> usize {
    row * 9 + col
}

pub fn label(cell: usize) -> String {
    format!("R{}C{}", cell / 9 + 1, cell % 9 + 1)
}

pub fn box_index(cell: usize) -> usize {
    let row = cell / 9;
    let col = cell % 9;
    (row / 3) * 3 + col / 3
}

pub fn sees(left: usize, right: usize) -> bool {
    if left == right {
        return false;
    }
    let (left_row, left_col) = (left / 9, left % 9);
    let (right_row, right_col) = (right / 9, right % 9);
    left_row == right_row
        || left_col == right_col
        || (left_row / 3 == right_row / 3 && left_col / 3 == right_col / 3)
}

/// 27 houses: rows 0..9, columns 9..18, boxes 18..27.
pub fn house_cells(house: usize) -> [usize; 9] {
    if house < 9 {
        std::array::from_fn(|col| house * 9 + col)
    } else if house < 18 {
        let col = house - 9;
        std::array::from_fn(|row| row * 9 + col)
    } else {
        let box_id = house - 18;
        let origin_row = (box_id / 3) * 3;
        let origin_col = (box_id % 3) * 3;
        std::array::from_fn(|offset| (origin_row + offset / 3) * 9 + origin_col + offset % 3)
    }
}

pub fn house_name(house: usize) -> String {
    if house < 9 {
        format!("row {}", house + 1)
    } else if house < 18 {
        format!("column {}", house - 8)
    } else {
        format!("box {}", house - 17)
    }
}

pub fn peers(cell: usize) -> impl Iterator<Item = usize> {
    (0..81).filter(move |&other| sees(cell, other))
}

#[derive(Clone)]
pub struct Board {
    mask: [u16; 81],
    value: [u8; 81],
    given: [bool; 81],
}

impl Board {
    pub fn from_grid(grid: &Grid) -> Result<Self, Error> {
        if !grid.is_consistent() {
            return Err(Error::InvalidGrid(
                "givens repeat a digit in a house".into(),
            ));
        }
        let mut board = Board {
            mask: [ALL_DIGITS; 81],
            value: [0; 81],
            given: [false; 81],
        };
        for cell in 0..81 {
            let digit = grid.cells()[cell];
            if digit != 0 {
                board.given[cell] = true;
                if !board.place_given(cell, digit) {
                    return Err(Error::InvalidGrid(
                        "givens leave a cell with no candidate".into(),
                    ));
                }
            }
        }
        Ok(board)
    }

    /// Build a board from raw candidate masks. Single-bit masks stay unsolved.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn from_masks(masks: [u16; 81]) -> Self {
        let mut board = Board {
            mask: [0; 81],
            value: [0; 81],
            given: [false; 81],
        };
        for cell in 0..81 {
            board.mask[cell] = masks[cell] & ALL_DIGITS;
        }
        board
    }

    /// Replace a cell with unsolved candidates. A one-digit mask stays unsolved
    /// so a naked single can still be found.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn set_candidates(&mut self, cell: usize, mask: u16) {
        self.value[cell] = 0;
        self.given[cell] = false;
        self.mask[cell] = mask & ALL_DIGITS;
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn set_given(&mut self, cell: usize, given: bool) {
        self.given[cell] = given;
    }

    pub fn is_given(&self, cell: usize) -> bool {
        self.given[cell]
    }

    pub fn mask(&self, cell: usize) -> u16 {
        self.mask[cell]
    }

    pub fn value(&self, cell: usize) -> u8 {
        self.value[cell]
    }

    pub fn is_empty(&self, cell: usize) -> bool {
        self.value[cell] == 0
    }

    pub fn has(&self, cell: usize, digit: u8) -> bool {
        self.value[cell] == 0 && has_digit(self.mask[cell], digit)
    }

    pub fn is_solved(&self) -> bool {
        self.value.iter().all(|&digit| (1..=9).contains(&digit))
    }

    pub fn snapshot(&self) -> Vec<u16> {
        self.mask.to_vec()
    }

    pub fn to_grid(&self) -> Grid {
        let mut cells = [0u8; 81];
        cells.copy_from_slice(&self.value);
        Grid::from_cells(cells)
    }

    /// Drop one candidate. Returns whether the mask changed.
    pub fn clear_bit(&mut self, cell: usize, digit: u8) -> bool {
        if self.value[cell] != 0 || !has_digit(self.mask[cell], digit) {
            return false;
        }
        self.mask[cell] &= !bit(digit);
        true
    }

    pub fn set_filled(&mut self, cell: usize, digit: u8) {
        self.value[cell] = digit;
        self.mask[cell] = bit(digit);
    }

    fn place_given(&mut self, cell: usize, digit: u8) -> bool {
        if !has_digit(self.mask[cell], digit) {
            return false;
        }
        self.set_filled(cell, digit);
        for peer in peers(cell) {
            if self.value[peer] == digit {
                return false;
            }
            if self.value[peer] == 0 {
                self.mask[peer] &= !bit(digit);
                if self.mask[peer] == 0 {
                    return false;
                }
            }
        }
        true
    }
}

/// Walk combinations of `k` indexes from `0..n` in lexicographic order.
/// Stop early when the callback returns true.
pub fn for_each_combo(n: usize, k: usize, mut visit: impl FnMut(&[usize]) -> bool) -> bool {
    let mut chosen = Vec::with_capacity(k);
    fn walk(
        start: usize,
        n: usize,
        k: usize,
        chosen: &mut Vec<usize>,
        visit: &mut impl FnMut(&[usize]) -> bool,
    ) -> bool {
        if chosen.len() == k {
            return visit(chosen);
        }
        for index in start..n {
            chosen.push(index);
            if walk(index + 1, n, k, chosen, visit) {
                return true;
            }
            chosen.pop();
        }
        false
    }
    if k == 0 || k > n {
        return false;
    }
    walk(0, n, k, &mut chosen, &mut visit)
}
