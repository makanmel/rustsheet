use crate::model::{CellRef, days_from_civil};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// A cell ref with per-axis anchoring. `$` locks that axis during
/// copy/fill (`Expr::shifted`); structural insert/delete still moves it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ref {
    pub cell: CellRef,
    pub abs_col: bool,
    pub abs_row: bool,
}

impl Ref {
    /// Plain relative ref (no `$`).
    pub fn rel(cell: CellRef) -> Ref {
        Ref {
            cell,
            abs_col: false,
            abs_row: false,
        }
    }
}

impl std::fmt::Display for Ref {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.abs_col {
            write!(f, "$")?;
        }
        write!(f, "{}", CellRef::col_name(self.cell.col))?;
        if self.abs_row {
            write!(f, "$")?;
        }
        write!(f, "{}", self.cell.row + 1)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(f64),
    Str(String),
    Bool(bool),
    /// days since epoch
    DateLit(i64),
    Cell(Ref),
    /// `Sheet2!A1` — the name is stored as typed; lookups compare
    /// case-insensitively (Excel)
    SheetCell(String, Ref),
    Range(Ref, Ref),
    ColumnRange(Option<String>, Ref, Ref),
    /// `Sheet2!A1:B2` — both endpoints on the named sheet
    SheetRange(String, Ref, Ref),
    Neg(Box<Expr>),
    Add(Box<Expr>, Box<Expr>),
    Concat(Box<Expr>, Box<Expr>),
    Sub(Box<Expr>, Box<Expr>),
    Mul(Box<Expr>, Box<Expr>),
    Div(Box<Expr>, Box<Expr>),
    Cmp(CmpOp, Box<Expr>, Box<Expr>),
    /// name uppercased
    Func(String, Vec<Expr>),
    /// a missing operand/argument — `B4=`, `IF(;;x)`: evaluates to
    /// Empty (0 in numeric context, "" in text, equal to Empty)
    Empty,
    /// a ref whose cell was deleted — parses `#REF!`, prints `#REF!`,
    /// evaluates to the #REF! error
    ErrRef,
}

impl Expr {
    /// All cell refs this expression (transitively via ranges) touches.
    pub fn refs(&self) -> Vec<CellRef> {
        let mut out = Vec::new();
        self.collect_refs(&mut out);
        out
    }

    fn collect_refs(&self, out: &mut Vec<CellRef>) {
        match self {
            Expr::Cell(r) => out.push(r.cell),
            Expr::ColumnRange(..) => {}
            Expr::Range(a, b) | Expr::SheetRange(_, a, b) => {
                for row in a.cell.row.min(b.cell.row)..=a.cell.row.max(b.cell.row) {
                    for col in a.cell.col.min(b.cell.col)..=a.cell.col.max(b.cell.col) {
                        out.push(CellRef { col, row });
                    }
                }
            }
            Expr::Neg(e) => e.collect_refs(out),
            Expr::Add(a, b)
            | Expr::Concat(a, b)
            | Expr::Sub(a, b)
            | Expr::Mul(a, b)
            | Expr::Div(a, b)
            | Expr::Cmp(_, a, b) => {
                a.collect_refs(out);
                b.collect_refs(out);
            }
            Expr::Func(_, args) => args.iter().for_each(|a| a.collect_refs(out)),
            _ => {}
        }
    }

    /// Shift all cell refs by (dcol, drow) — for fill/copy/paste.
    /// `$`-anchored axes stay put; relative axes shift. Refs that would
    /// go negative become `Err` markers handled by callers (kept as
    /// RefError flag on the whole expression is overkill — the
    /// serializer emits #REF! for them).
    pub fn shifted(&self, dcol: i64, drow: i64) -> Expr {
        match self {
            Expr::Cell(r) => match shift_ref(*r, dcol, drow) {
                Some(r2) => Expr::Cell(r2),
                None => Expr::Num(f64::NAN),
            },
            Expr::SheetCell(s, r) => match shift_ref(*r, dcol, drow) {
                Some(r2) => Expr::SheetCell(s.clone(), r2),
                None => Expr::Num(f64::NAN),
            },
            Expr::SheetRange(s, a, b) => {
                let sa = shift_ref(*a, dcol, drow);
                let sb = shift_ref(*b, dcol, drow);
                match (sa, sb) {
                    (Some(a2), Some(b2)) => Expr::SheetRange(s.clone(), a2, b2),
                    _ => Expr::Num(f64::NAN),
                }
            }
            Expr::Range(a, b) => {
                let sa = shift_ref(*a, dcol, drow);
                let sb = shift_ref(*b, dcol, drow);
                match (sa, sb) {
                    (Some(a2), Some(b2)) => Expr::Range(a2, b2),
                    _ => Expr::Num(f64::NAN),
                }
            }
            Expr::ColumnRange(sheet, a, b) => {
                match (shift_ref(*a, dcol, 0), shift_ref(*b, dcol, 0)) {
                    (Some(a), Some(b)) => Expr::ColumnRange(sheet.clone(), a, b),
                    _ => Expr::ErrRef,
                }
            }
            Expr::Concat(a, b) => Expr::Concat(
                Box::new(a.shifted(dcol, drow)),
                Box::new(b.shifted(dcol, drow)),
            ),
            Expr::Neg(e) => Expr::Neg(Box::new(e.shifted(dcol, drow))),
            Expr::Add(a, b) => Expr::Add(
                Box::new(a.shifted(dcol, drow)),
                Box::new(b.shifted(dcol, drow)),
            ),
            Expr::Sub(a, b) => Expr::Sub(
                Box::new(a.shifted(dcol, drow)),
                Box::new(b.shifted(dcol, drow)),
            ),
            Expr::Mul(a, b) => Expr::Mul(
                Box::new(a.shifted(dcol, drow)),
                Box::new(b.shifted(dcol, drow)),
            ),
            Expr::Div(a, b) => Expr::Div(
                Box::new(a.shifted(dcol, drow)),
                Box::new(b.shifted(dcol, drow)),
            ),
            Expr::Cmp(op, a, b) => Expr::Cmp(
                *op,
                Box::new(a.shifted(dcol, drow)),
                Box::new(b.shifted(dcol, drow)),
            ),
            Expr::Func(n, args) => Expr::Func(
                n.clone(),
                args.iter().map(|a| a.shifted(dcol, drow)).collect(),
            ),
            _ => self.clone(),
        }
    }

    /// Re-point refs that name sheet `from` at `to`; `to` None means the
    /// sheet was deleted, so the ref dies as `#REF!` (Excel semantics).
    /// Sheet names compare case-insensitively.
    pub fn retarget_sheet(&self, from: &str, to: Option<&str>) -> Expr {
        let hit = |s: &String| s.eq_ignore_ascii_case(from);
        match self {
            Expr::SheetCell(s, r) if hit(s) => match to {
                Some(n) => Expr::SheetCell((*n).to_string(), *r),
                None => Expr::ErrRef,
            },
            Expr::SheetRange(s, a, b) if hit(s) => match to {
                Some(n) => Expr::SheetRange((*n).to_string(), *a, *b),
                None => Expr::ErrRef,
            },
            Expr::ColumnRange(Some(s), a, b) if hit(s) => match to {
                Some(n) => Expr::ColumnRange(Some(n.to_string()), *a, *b),
                None => Expr::ErrRef,
            },
            Expr::Concat(a, b) => Expr::Concat(
                Box::new(a.retarget_sheet(from, to)),
                Box::new(b.retarget_sheet(from, to)),
            ),
            Expr::Neg(e) => Expr::Neg(Box::new(e.retarget_sheet(from, to))),
            Expr::Add(a, b) => Expr::Add(
                Box::new(a.retarget_sheet(from, to)),
                Box::new(b.retarget_sheet(from, to)),
            ),
            Expr::Sub(a, b) => Expr::Sub(
                Box::new(a.retarget_sheet(from, to)),
                Box::new(b.retarget_sheet(from, to)),
            ),
            Expr::Mul(a, b) => Expr::Mul(
                Box::new(a.retarget_sheet(from, to)),
                Box::new(b.retarget_sheet(from, to)),
            ),
            Expr::Div(a, b) => Expr::Div(
                Box::new(a.retarget_sheet(from, to)),
                Box::new(b.retarget_sheet(from, to)),
            ),
            Expr::Cmp(op, a, b) => Expr::Cmp(
                *op,
                Box::new(a.retarget_sheet(from, to)),
                Box::new(b.retarget_sheet(from, to)),
            ),
            Expr::Func(n, args) => Expr::Func(
                n.clone(),
                args.iter().map(|a| a.retarget_sheet(from, to)).collect(),
            ),
            _ => self.clone(),
        }
    }

    /// True if any ref underflowed during `shifted` (NaN marker).
    pub fn has_shift_error(&self) -> bool {
        match self {
            Expr::Num(n) => n.is_nan(),
            Expr::Neg(e) => e.has_shift_error(),
            Expr::Add(a, b)
            | Expr::Concat(a, b)
            | Expr::Sub(a, b)
            | Expr::Mul(a, b)
            | Expr::Div(a, b)
            | Expr::Cmp(_, a, b) => a.has_shift_error() || b.has_shift_error(),
            Expr::Func(_, args) => args.iter().any(|a| a.has_shift_error()),
            _ => false,
        }
    }

    /// Serialize back to formula source (without the leading '=').
    pub fn to_source(&self) -> String {
        match self {
            Expr::Num(n) => {
                if n.is_nan() {
                    "#REF!".into()
                } else {
                    crate::model::fmt_num(*n)
                }
            }
            Expr::Str(s) => format!("\"{}\"", s.replace('"', "\"\"")),
            Expr::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
            Expr::DateLit(d) => {
                let (y, m, dd) = crate::model::civil_from_days(*d);
                format!("{y:04}-{m:02}-{dd:02}")
            }
            Expr::Cell(r) => r.to_string(),
            Expr::SheetCell(s, r) => format!("{}!{r}", sheet_name_src(s)),
            Expr::SheetRange(s, a, b) => {
                format!("{}!{a}:{b}", sheet_name_src(s))
            }
            Expr::Range(a, b) => format!("{a}:{b}"),
            Expr::ColumnRange(sheet, a, b) => {
                let col = |r: &Ref| {
                    format!(
                        "{}{}",
                        if r.abs_col { "$" } else { "" },
                        CellRef::col_name(r.cell.col)
                    )
                };
                let prefix = sheet
                    .as_ref()
                    .map(|s| format!("{}!", sheet_name_src(s)))
                    .unwrap_or_default();
                format!("{prefix}{}:{}", col(a), col(b))
            }
            Expr::Neg(e) => format!("-{}", e.to_source()),
            Expr::Add(a, b) => format!("({}+{})", a.to_source(), b.to_source()),
            Expr::Concat(a, b) => format!("({}&{})", a.to_source(), b.to_source()),
            Expr::Sub(a, b) => format!("({}-{})", a.to_source(), b.to_source()),
            Expr::Mul(a, b) => format!("({}*{})", a.to_source(), b.to_source()),
            Expr::Div(a, b) => format!("({}/{})", a.to_source(), b.to_source()),
            Expr::Cmp(op, a, b) => format!(
                "({}{}{})",
                a.to_source(),
                match op {
                    CmpOp::Eq => "=",
                    CmpOp::Ne => "<>",
                    CmpOp::Lt => "<",
                    CmpOp::Le => "<=",
                    CmpOp::Gt => ">",
                    CmpOp::Ge => ">=",
                },
                b.to_source()
            ),
            Expr::Func(n, args) => format!(
                "{}({})",
                n,
                args.iter()
                    .map(|a| a.to_source())
                    .collect::<Vec<_>>()
                    .join(";")
            ),
            Expr::Empty => String::new(),
            Expr::ErrRef => "#REF!".into(),
        }
    }
}

/// Shift one ref, honouring `$` locks. Anchored axes never move; only
/// relative axes get the offset. Returns None when a relative axis
/// would underflow.
fn shift_ref(r: Ref, dcol: i64, drow: i64) -> Option<Ref> {
    let c = if r.abs_col {
        r.cell.col as i64
    } else {
        r.cell.col as i64 + dcol
    };
    let w = if r.abs_row {
        r.cell.row as i64
    } else {
        r.cell.row as i64 + drow
    };
    (c >= 0 && w >= 0).then_some(Ref {
        cell: CellRef {
            col: c as u32,
            row: w as u32,
        },
        ..r
    })
}

/// A structural row/column operation on the sheet grid.
#[derive(Debug, Clone, Copy)]
pub enum GridOp {
    /// new row at index — existing cells at/after it move down
    InsertRow(u32),
    /// row removed — its cells drop, refs to them become #REF!
    DeleteRow(u32),
    InsertCol(u32),
    DeleteCol(u32),
}

/// Where a cell ref lands after `op`. `range_end` marks a range
/// endpoint: a deleted endpoint clamps to whatever slid into its place
/// so the range shrinks instead of dying outright.
pub fn adjust_ref(r: CellRef, op: GridOp, range_end: bool) -> Option<CellRef> {
    fn del(i: u32, v: u32, range_end: bool) -> Option<u32> {
        if v < i {
            Some(v)
        } else if v > i {
            Some(v - 1)
        } else if range_end {
            Some(i)
        } else {
            None
        }
    }
    match op {
        GridOp::InsertRow(i) => Some(CellRef {
            col: r.col,
            row: if r.row >= i { r.row + 1 } else { r.row },
        }),
        GridOp::InsertCol(i) => Some(CellRef {
            col: if r.col >= i { r.col + 1 } else { r.col },
            row: r.row,
        }),
        GridOp::DeleteRow(i) => del(i, r.row, range_end).map(|row| CellRef { col: r.col, row }),
        GridOp::DeleteCol(i) => del(i, r.col, range_end).map(|col| CellRef { col, row: r.row }),
    }
}

impl Expr {
    /// Adjust refs for a row/column insert or delete. A deleted single
    /// ref becomes the NaN marker (`to_source` prints `#REF!`); a range
    /// loses its deleted rows/cols via endpoint clamping and dies only
    /// when it lay entirely on the deleted line.
    pub fn adjusted(&self, op: GridOp) -> Expr {
        match self {
            Expr::Cell(r) => match adjust_ref(r.cell, op, false) {
                Some(r2) => Expr::Cell(Ref { cell: r2, ..*r }),
                None => Expr::ErrRef,
            },
            Expr::Range(a, b) => {
                // entirely on the deleted line → dead range
                let gone = |r: Ref| adjust_ref(r.cell, op, false).is_none();
                if gone(*a) && gone(*b) {
                    Expr::ErrRef
                } else {
                    let a2 = adjust_ref(a.cell, op, true).expect("clamped endpoint");
                    let b2 = adjust_ref(b.cell, op, true).expect("clamped endpoint");
                    Expr::Range(Ref { cell: a2, ..*a }, Ref { cell: b2, ..*b })
                }
            }
            Expr::ColumnRange(None, a, b) => {
                if matches!(op, GridOp::InsertRow(_) | GridOp::DeleteRow(_)) {
                    return self.clone();
                }
                if adjust_ref(a.cell, op, false).is_none()
                    && adjust_ref(b.cell, op, false).is_none()
                {
                    Expr::ErrRef
                } else {
                    let a2 = adjust_ref(a.cell, op, true).unwrap();
                    let b2 = adjust_ref(b.cell, op, true).unwrap();
                    Expr::ColumnRange(None, Ref { cell: a2, ..*a }, Ref { cell: b2, ..*b })
                }
            }
            Expr::Neg(e) => Expr::Neg(Box::new(e.adjusted(op))),
            Expr::Add(a, b) => Expr::Add(Box::new(a.adjusted(op)), Box::new(b.adjusted(op))),
            Expr::Concat(a, b) => Expr::Concat(Box::new(a.adjusted(op)), Box::new(b.adjusted(op))),
            Expr::Sub(a, b) => Expr::Sub(Box::new(a.adjusted(op)), Box::new(b.adjusted(op))),
            Expr::Mul(a, b) => Expr::Mul(Box::new(a.adjusted(op)), Box::new(b.adjusted(op))),
            Expr::Div(a, b) => Expr::Div(Box::new(a.adjusted(op)), Box::new(b.adjusted(op))),
            Expr::Cmp(op2, a, b) => {
                Expr::Cmp(*op2, Box::new(a.adjusted(op)), Box::new(b.adjusted(op)))
            }
            Expr::Func(n, args) => {
                Expr::Func(n.clone(), args.iter().map(|a| a.adjusted(op)).collect())
            }
            _ => self.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    CellRef(Ref),
    Column(Ref),
    DateLit(i64),
    Op(char),
    Cmp(CmpOp),
    LParen,
    RParen,
    Semi,
    Colon,
    /// `Name!` / `'My Sheet'!` — the `!` is consumed, name keeps its case
    Sheet(String),
    /// `#REF!` produced by deleting a referenced row/col
    ErrRef,
}

/// Sheet name in formula source: quoted `'…'` when it isn't a plain
/// identifier (spaces, leading digit, or reserved chars).
fn sheet_name_src(name: &str) -> String {
    let plain = !name.is_empty()
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
    if plain {
        name.to_string()
    } else {
        format!("'{name}'")
    }
}

fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let b: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        match c {
            c if c.is_whitespace() => i += 1,
            '(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            ';' | ',' => {
                out.push(Tok::Semi);
                i += 1;
            }
            ':' => {
                out.push(Tok::Colon);
                i += 1;
            }
            '#' => {
                if b[i..].starts_with(&['#', 'R', 'E', 'F', '!']) {
                    out.push(Tok::ErrRef);
                    i += 5;
                } else {
                    return Err(format!("unexpected char '{c}'"));
                }
            }
            '+' | '-' | '*' | '/' | '%' | '&' => {
                out.push(Tok::Op(c));
                i += 1;
            }
            '=' => {
                out.push(Tok::Cmp(CmpOp::Eq));
                i += 1;
            }
            '<' => {
                if b.get(i + 1) == Some(&'>') {
                    out.push(Tok::Cmp(CmpOp::Ne));
                    i += 2;
                } else if b.get(i + 1) == Some(&'=') {
                    out.push(Tok::Cmp(CmpOp::Le));
                    i += 2;
                } else {
                    out.push(Tok::Cmp(CmpOp::Lt));
                    i += 1;
                }
            }
            '>' => {
                if b.get(i + 1) == Some(&'=') {
                    out.push(Tok::Cmp(CmpOp::Ge));
                    i += 2;
                } else {
                    out.push(Tok::Cmp(CmpOp::Gt));
                    i += 1;
                }
            }
            '"' => {
                i += 1;
                let mut s = String::new();
                while i < b.len() {
                    if b[i] == '"' {
                        if b.get(i + 1) == Some(&'"') {
                            s.push('"');
                            i += 2;
                        } else {
                            break;
                        }
                    } else {
                        s.push(b[i]);
                        i += 1;
                    }
                }
                if i >= b.len() {
                    return Err("unterminated string".into());
                }
                i += 1;
                out.push(Tok::Str(s));
            }
            // `'My Sheet'!A1` — a quoted sheet name must end in `!`
            '\'' => {
                i += 1;
                let mut s = String::new();
                while i < b.len() && b[i] != '\'' {
                    s.push(b[i]);
                    i += 1;
                }
                if i >= b.len() || b.get(i + 1) != Some(&'!') {
                    return Err("quoted sheet name needs '!'".into());
                }
                i += 2;
                out.push(Tok::Sheet(s));
            }
            c if c.is_ascii_digit() || c == '.' => {
                let start = i;
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') {
                    i += 1;
                }
                if i < b.len() && (b[i] == 'e' || b[i] == 'E') {
                    i += 1;
                    if i < b.len() && (b[i] == '+' || b[i] == '-') {
                        i += 1;
                    }
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let text: String = b[start..i].iter().collect();
                // `2023!B367` — a digit-leading name followed by `!`
                // is a sheet ref (numbers never precede `!`)
                if i < b.len() && b[i] == '!' {
                    i += 1;
                    out.push(Tok::Sheet(text));
                    continue;
                }
                // date literal?  YYYY-MM-DD
                if text.len() == 4
                    && i + 6 <= b.len()
                    && b[i] == '-'
                    && b[i + 3] == '-'
                    && b[i + 1].is_ascii_digit()
                    && b[i + 2].is_ascii_digit()
                    && b[i + 4].is_ascii_digit()
                    && b[i + 5].is_ascii_digit()
                    && (i + 6 == b.len()
                        || !(b[i + 6].is_ascii_digit() || b[i + 6].is_alphabetic()))
                {
                    let m: i64 = b[i + 1..i + 3].iter().collect::<String>().parse().unwrap();
                    let d: i64 = b[i + 4..i + 6].iter().collect::<String>().parse().unwrap();
                    let y: i64 = text.parse().unwrap();
                    i += 6;
                    let days = days_from_civil(y, m, d);
                    // validate via roundtrip
                    if crate::model::civil_from_days(days) == (y, m, d) && (1..=12).contains(&m) {
                        out.push(Tok::DateLit(days));
                    } else {
                        return Err(format!("invalid date {y:04}-{m:02}-{d:02}"));
                    }
                } else {
                    let n: f64 = text.parse().map_err(|_| format!("bad number {text}"))?;
                    out.push(Tok::Num(n));
                }
            }
            c if c == '$' || c.is_ascii_alphabetic() || c == '_' => {
                // cell ref anchors: optional `$` before letters locks the
                // column, optional `$` before digits locks the row
                let abs_col = c == '$';
                if abs_col {
                    i += 1;
                }
                let start = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || matches!(b[i], '_' | '.')) {
                    i += 1;
                }
                let mut word: String = b[start..i].iter().collect();
                let mut abs_row = false;
                // `F$1` — '$' isn't alphanumeric so the scan stopped; absorb
                // the anchor plus the digits after it
                if i < b.len() && b[i] == '$' && b.get(i + 1).is_some_and(|c| c.is_ascii_digit()) {
                    abs_row = true;
                    i += 1;
                    let dstart = i;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                    word.extend(b[dstart..i].iter());
                }
                // cell ref? letters followed by digits, nothing else —
                // but a word followed by `!` is a sheet name instead
                // (`Sheet2!A1`; `Sheet2` alone would lex as cell SHEET2)
                if !abs_col && !abs_row && i < b.len() && b[i] == '!' {
                    i += 1;
                    out.push(Tok::Sheet(word));
                } else if let Ok(cr) = word.parse::<CellRef>() {
                    out.push(Tok::CellRef(Ref {
                        cell: cr,
                        abs_col,
                        abs_row,
                    }));
                } else if !word.is_empty()
                    && word.chars().all(|c| c.is_ascii_alphabetic())
                    && !abs_row
                    && (abs_col
                        || b[i..].iter().find(|c| !c.is_whitespace()) == Some(&':')
                        || out.last() == Some(&Tok::Colon))
                {
                    let cell = format!("{word}1").parse::<CellRef>()?;
                    out.push(Tok::Column(Ref {
                        cell,
                        abs_col,
                        abs_row: false,
                    }));
                } else if abs_col || abs_row {
                    return Err(format!("bad anchored ref: ${word}"));
                } else {
                    out.push(Tok::Ident(word));
                }
            }
            _ => return Err(format!("unexpected char '{c}'")),
        }
    }
    Ok(out)
}

/// Parse formula source WITHOUT the leading '='.
pub fn parse_formula(src: &str) -> Result<Expr, String> {
    let toks = lex(src)?;
    if toks.is_empty() {
        return Err("empty formula".into());
    }
    let mut p = Parser { toks, pos: 0 };
    let e = p.parse_cmp()?;
    if p.pos != p.toks.len() {
        return Err("trailing tokens".into());
    }
    Ok(e)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_cmp(&mut self) -> Result<Expr, String> {
        let left = self.parse_concat()?;
        if let Some(Tok::Cmp(op)) = self.peek() {
            let op = *op;
            self.pos += 1;
            // `B4=` — a missing right operand compares against Empty,
            // like Excel's trailing `=`
            let right = match self.peek() {
                Some(Tok::Semi) | Some(Tok::RParen) | None => Expr::Empty,
                _ => self.parse_concat()?,
            };
            return Ok(Expr::Cmp(op, Box::new(left), Box::new(right)));
        }
        Ok(left)
    }

    fn parse_concat(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_add()?;
        while self.peek() == Some(&Tok::Op('&')) {
            self.pos += 1;
            expr = Expr::Concat(Box::new(expr), Box::new(self.parse_add()?));
        }
        Ok(expr)
    }

    fn parse_add(&mut self) -> Result<Expr, String> {
        let mut e = self.parse_mul()?;
        loop {
            match self.peek() {
                Some(Tok::Op('+')) => {
                    self.pos += 1;
                    e = Expr::Add(Box::new(e), Box::new(self.parse_mul()?));
                }
                Some(Tok::Op('-')) => {
                    self.pos += 1;
                    e = Expr::Sub(Box::new(e), Box::new(self.parse_mul()?));
                }
                _ => return Ok(e),
            }
        }
    }

    fn parse_mul(&mut self) -> Result<Expr, String> {
        let mut e = self.parse_unary()?;
        loop {
            match self.peek() {
                Some(Tok::Op('*')) => {
                    self.pos += 1;
                    e = Expr::Mul(Box::new(e), Box::new(self.parse_unary()?));
                }
                Some(Tok::Op('/')) => {
                    self.pos += 1;
                    e = Expr::Div(Box::new(e), Box::new(self.parse_unary()?));
                }
                _ => return Ok(e),
            }
        }
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        if self.peek() == Some(&Tok::Op('-')) {
            self.pos += 1;
            return Ok(Expr::Neg(Box::new(self.parse_unary()?)));
        }
        if self.peek() == Some(&Tok::Op('+')) {
            self.pos += 1;
            return self.parse_unary();
        }
        let mut e = self.parse_primary()?;
        // postfix `%` divides by 100 — `3%` like Excel
        while self.peek() == Some(&Tok::Op('%')) {
            self.pos += 1;
            e = Expr::Div(Box::new(e), Box::new(Expr::Num(100.0)));
        }
        Ok(e)
    }

    fn parse_columns(&mut self, sheet: Option<String>, a: Ref) -> Result<Expr, String> {
        if self.next() != Some(Tok::Colon) {
            return Err("expected ':' after column".into());
        }
        match self.next() {
            Some(Tok::Column(b)) => Ok(Expr::ColumnRange(sheet, a, b)),
            _ => Err("expected column after ':'".into()),
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        let tok = self.next().ok_or("unexpected end")?;
        match tok {
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::DateLit(d) => Ok(Expr::DateLit(d)),
            Tok::Column(a) => self.parse_columns(None, a),
            Tok::CellRef(cr) => {
                // range?
                if self.peek() == Some(&Tok::Colon) {
                    self.pos += 1;
                    match self.next() {
                        Some(Tok::CellRef(b)) => Ok(Expr::Range(cr, b)),
                        _ => Err("expected cell ref after ':'".into()),
                    }
                } else {
                    Ok(Expr::Cell(cr))
                }
            }
            // `Sheet2!A1` / `Sheet2!A1:B2` — the `!` was consumed by the
            // lexer, so the sheet name arrives as a single token
            Tok::Sheet(name) => match self.next() {
                Some(Tok::Column(a)) => self.parse_columns(Some(name), a),
                Some(Tok::CellRef(cr)) => {
                    if self.peek() == Some(&Tok::Colon) {
                        self.pos += 1;
                        match self.next() {
                            Some(Tok::CellRef(b)) => Ok(Expr::SheetRange(name, cr, b)),
                            // `2022!B367:2022!B372` — Excel lets the
                            // qualifier repeat on the right endpoint;
                            // it has to name the same sheet
                            Some(Tok::Sheet(n2)) if n2.eq_ignore_ascii_case(&name) => {
                                match self.next() {
                                    Some(Tok::CellRef(b)) => Ok(Expr::SheetRange(name, cr, b)),
                                    _ => Err("expected cell ref after ':'".into()),
                                }
                            }
                            _ => Err("expected cell ref after ':'".into()),
                        }
                    } else {
                        Ok(Expr::SheetCell(name, cr))
                    }
                }
                _ => Err("expected cell ref after '!'".into()),
            },
            Tok::Ident(name) => {
                let up = name.to_uppercase();
                if up == "TRUE" {
                    return Ok(Expr::Bool(true));
                }
                if up == "FALSE" {
                    return Ok(Expr::Bool(false));
                }
                if self.peek() == Some(&Tok::LParen) {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if self.peek() != Some(&Tok::RParen) {
                        loop {
                            // `;;` skips an argument slot — Excel
                            // reads it as an Empty argument
                            match self.peek() {
                                Some(Tok::Semi) | Some(Tok::RParen) => args.push(Expr::Empty),
                                _ => args.push(self.parse_cmp()?),
                            }
                            match self.next() {
                                Some(Tok::Semi) => continue,
                                Some(Tok::RParen) => break,
                                _ => return Err("expected ';' or ')'".into()),
                            }
                        }
                    } else {
                        self.pos += 1;
                    }
                    return Ok(Expr::Func(up, args));
                }
                Err(format!("unknown name {name}"))
            }
            Tok::LParen => {
                let e = self.parse_cmp()?;
                match self.next() {
                    Some(Tok::RParen) => Ok(e),
                    _ => Err("expected ')'".into()),
                }
            }
            Tok::ErrRef => Ok(Expr::ErrRef),
            _ => Err("unexpected token".into()),
        }
    }
}
