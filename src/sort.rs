use crate::engine::Sheet;
use crate::model::{CellRef, Style, Value};
use crate::undo::UndoStack;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

enum Key {
    Number(f64),
    Text(String),
    Bool(bool),
    Date(i64),
    Blank,
    Error,
}

impl Key {
    fn of(value: &Value) -> Self {
        match value {
            Value::Number(n) => Self::Number(*n),
            Value::Text(s) if s.is_empty() => Self::Blank,
            Value::Text(s) => Self::Text(s.to_lowercase()),
            Value::Bool(b) => Self::Bool(*b),
            Value::Date(d) => Self::Date(*d),
            Value::Empty => Self::Blank,
            Value::Error(_) => Self::Error,
        }
    }

    fn rank(&self) -> u8 {
        match self {
            Self::Number(_) => 0,
            Self::Text(_) => 1,
            Self::Bool(_) => 2,
            Self::Date(_) => 3,
            Self::Blank => 4,
            Self::Error => 5,
        }
    }

    fn compare(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => {
                a.partial_cmp(b).unwrap_or_else(|| a.total_cmp(b))
            }
            (Self::Text(a), Self::Text(b)) => a.cmp(b),
            (Self::Bool(a), Self::Bool(b)) => a.cmp(b),
            (Self::Date(a), Self::Date(b)) => a.cmp(b),
            _ => self.rank().cmp(&other.rank()),
        }
    }
}

pub fn sort_range(
    sheet: &mut Sheet,
    undo: &mut UndoStack,
    range: (u32, u32, u32, u32),
    key_offset: u32,
    descending: bool,
) -> bool {
    sort_range_cancel(
        sheet,
        undo,
        range,
        key_offset,
        descending,
        &AtomicBool::new(false),
    )
}

/// `cancel` lets a worker abort a huge sort: the flag is polled while
/// collecting cells and while applying edits — false returns leave the
/// (cloned) sheet partially processed, which the job then discards.
pub fn sort_range_cancel(
    sheet: &mut Sheet,
    undo: &mut UndoStack,
    range: (u32, u32, u32, u32),
    key_offset: u32,
    descending: bool,
    cancel: &AtomicBool,
) -> bool {
    let (a, b, x, y) = range;
    let (c0, c1, r0, r1) = (a.min(b), a.max(b), x.min(y), x.max(y));
    if key_offset > c1 - c0 || r0 == r1 {
        return false;
    }
    let mut order: Vec<_> = (r0..=r1)
        .map(|row| {
            let key = Key::of(sheet.value(&CellRef {
                col: c0 + key_offset,
                row,
            }));
            (row, key)
        })
        .collect();
    order.sort_by(|(_, a), (_, b)| {
        let cmp = a.compare(b);
        if descending { cmp.reverse() } else { cmp }
    });
    if order
        .iter()
        .enumerate()
        .all(|(i, (row, _))| *row == r0 + i as u32)
    {
        return false;
    }
    type CellData = (String, Option<Style>);
    let mut rows: BTreeMap<u32, Vec<(u32, CellData)>> = BTreeMap::new();
    let mut edits: BTreeMap<(u32, u32), CellData> = BTreeMap::new();
    for (r, cell) in sheet.iter_cells() {
        if cancel.load(AtomicOrdering::Relaxed) {
            return false;
        }
        if (c0..=c1).contains(&r.col) && (r0..=r1).contains(&r.row) {
            rows.entry(r.row).or_default().push((
                r.col,
                (cell.raw.to_string(), cell.style.as_deref().copied()),
            ));
            edits.insert((r.row, r.col), (String::new(), None));
        }
    }
    for (i, (source, _)) in order.iter().enumerate() {
        if let Some(cells) = rows.get(source) {
            for (col, data) in cells {
                edits.insert((r0 + i as u32, *col), data.clone());
            }
        }
    }
    let mut changed = false;
    undo.begin_batch();
    let mut n = 0u64;
    for ((row, col), (raw, style)) in edits {
        n += 1;
        if n % 8192 == 0 && cancel.load(AtomicOrdering::Relaxed) {
            undo.end_batch();
            return false;
        }
        let cell = CellRef { col, row };
        changed |= undo.record(sheet, &cell, &raw);
        changed |= undo.record_style(sheet, &cell, style);
    }
    undo.end_batch();
    changed
}
