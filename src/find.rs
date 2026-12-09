use crate::engine::Sheet;
use crate::model::CellRef;
use crate::undo::UndoStack;
use std::ops::Range;

pub struct Search {
    needle: String,
}

impl Search {
    pub fn new(text: &str) -> Self {
        Self {
            needle: text.chars().flat_map(char::to_lowercase).collect(),
        }
    }

    fn ranges(&self, raw: &str) -> Vec<Range<usize>> {
        if self.needle.is_empty() {
            return Vec::new();
        }
        let mut folded = String::new();
        let mut boundaries = vec![Some(0)];
        for (start, ch) in raw.char_indices() {
            folded.extend(ch.to_lowercase());
            boundaries.resize(folded.len() + 1, None);
            boundaries[folded.len()] = Some(start + ch.len_utf8());
        }
        let mut ranges = Vec::new();
        let mut cursor = 0;
        while let Some(offset) = folded[cursor..].find(&self.needle) {
            let start = cursor + offset;
            let end = start + self.needle.len();
            if let (Some(a), Some(b)) = (boundaries[start], boundaries[end]) {
                ranges.push(a..b);
                cursor = end;
            } else {
                cursor = start + folded[start..].chars().next().unwrap().len_utf8();
            }
        }
        ranges
    }

    pub fn find_cells(&self, sheet: &Sheet) -> Vec<CellRef> {
        if self.needle.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<_> = sheet
            .iter_cells()
            .filter(|(_, cell)| !self.ranges(&cell.raw).is_empty())
            .map(|(r, _)| *r)
            .collect();
        hits.sort_unstable_by_key(|r| (r.row, r.col));
        hits
    }

    pub fn replace_raw(&self, raw: &str, replacement: &str) -> String {
        let mut result = String::new();
        let mut cursor = 0;
        for range in self.ranges(raw) {
            result.push_str(&raw[cursor..range.start]);
            result.push_str(replacement);
            cursor = range.end;
        }
        result.push_str(&raw[cursor..]);
        result
    }

    pub fn replace_cells(
        &self,
        sheet: &mut Sheet,
        undo: &mut UndoStack,
        cells: &[CellRef],
        replacement: &str,
    ) -> usize {
        let mut changed = 0;
        undo.begin_batch();
        for cell in cells {
            let raw = self.replace_raw(sheet.raw(cell), replacement);
            if undo.record(sheet, cell, &raw) {
                changed += 1;
            }
        }
        undo.end_batch();
        changed
    }
}

pub fn next_hit(hits: &[CellRef], selected: CellRef, backwards: bool) -> Option<CellRef> {
    if hits.is_empty() {
        return None;
    }
    let index = match hits.binary_search_by_key(&(selected.row, selected.col), |r| (r.row, r.col)) {
        Ok(i) if backwards => (i + hits.len() - 1) % hits.len(),
        Ok(i) => (i + 1) % hits.len(),
        Err(i) if backwards => (i + hits.len() - 1) % hits.len(),
        Err(i) => i % hits.len(),
    };
    Some(hits[index])
}
