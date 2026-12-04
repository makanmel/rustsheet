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

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(f64),
    Str(String),
    Bool(bool),
    /// days since epoch
    DateLit(i64),
    Cell(CellRef),
    Range(CellRef, CellRef),
    Neg(Box<Expr>),
    Add(Box<Expr>, Box<Expr>),
    Sub(Box<Expr>, Box<Expr>),
    Mul(Box<Expr>, Box<Expr>),
    Div(Box<Expr>, Box<Expr>),
    Cmp(CmpOp, Box<Expr>, Box<Expr>),
    /// name uppercased
    Func(String, Vec<Expr>),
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
            Expr::Cell(r) => out.push(*r),
            Expr::Range(a, b) => {
                for row in a.row.min(b.row)..=a.row.max(b.row) {
                    for col in a.col.min(b.col)..=a.col.max(b.col) {
                        out.push(CellRef { col, row });
                    }
                }
            }
            Expr::Neg(e) => e.collect_refs(out),
            Expr::Add(a, b)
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
    /// Refs that would go negative become `Err` markers handled by callers
    /// (kept as RefError flag on the whole expression is overkill — the
    /// serializer emits #REF! for them).
    pub fn shifted(&self, dcol: i64, drow: i64) -> Expr {
        let shift_ref = |r: &CellRef| -> Expr {
            let c = r.col as i64 + dcol;
            let w = r.row as i64 + drow;
            if c < 0 || w < 0 {
                // unrepresentable — produce a parse-invalid marker; the
                // caller turns the whole formula into an #REF! literal
                Expr::Num(f64::NAN)
            } else {
                Expr::Cell(CellRef {
                    col: c as u32,
                    row: w as u32,
                })
            }
        };
        match self {
            Expr::Cell(r) => shift_ref(r),
            Expr::Range(a, b) => {
                let sa = shift_cellref(*a, dcol, drow);
                let sb = shift_cellref(*b, dcol, drow);
                match (sa, sb) {
                    (Some(a2), Some(b2)) => Expr::Range(a2, b2),
                    _ => Expr::Num(f64::NAN),
                }
            }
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

    /// True if any ref underflowed during `shifted` (NaN marker).
    pub fn has_shift_error(&self) -> bool {
        match self {
            Expr::Num(n) => n.is_nan(),
            Expr::Neg(e) => e.has_shift_error(),
            Expr::Add(a, b)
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
            Expr::Str(s) => format!("\"{s}\""),
            Expr::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
            Expr::DateLit(d) => {
                let (y, m, dd) = crate::model::civil_from_days(*d);
                format!("{y:04}-{m:02}-{dd:02}")
            }
            Expr::Cell(r) => r.to_string(),
            Expr::Range(a, b) => format!("{a}:{b}"),
            Expr::Neg(e) => format!("-{}", e.to_source()),
            Expr::Add(a, b) => format!("({}+{})", a.to_source(), b.to_source()),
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
            Expr::ErrRef => "#REF!".into(),
        }
    }
}

fn shift_cellref(r: CellRef, dcol: i64, drow: i64) -> Option<CellRef> {
    let c = r.col as i64 + dcol;
    let w = r.row as i64 + drow;
    (c >= 0 && w >= 0).then_some(CellRef {
        col: c as u32,
        row: w as u32,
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
            Expr::Cell(r) => match adjust_ref(*r, op, false) {
                Some(r2) => Expr::Cell(r2),
                None => Expr::ErrRef,
            },
            Expr::Range(a, b) => {
                // entirely on the deleted line → dead range
                let gone = |r: CellRef| adjust_ref(r, op, false).is_none();
                if gone(*a) && gone(*b) {
                    Expr::ErrRef
                } else {
                    let a2 = adjust_ref(*a, op, true).expect("clamped endpoint");
                    let b2 = adjust_ref(*b, op, true).expect("clamped endpoint");
                    Expr::Range(a2, b2)
                }
            }
            Expr::Neg(e) => Expr::Neg(Box::new(e.adjusted(op))),
            Expr::Add(a, b) => Expr::Add(Box::new(a.adjusted(op)), Box::new(b.adjusted(op))),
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
    CellRef(CellRef),
    DateLit(i64),
    Op(char),
    Cmp(CmpOp),
    LParen,
    RParen,
    Semi,
    Colon,
    /// `#REF!` produced by deleting a referenced row/col
    ErrRef,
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
                if src[i..].starts_with("#REF!") {
                    out.push(Tok::ErrRef);
                    i += 5;
                } else {
                    return Err(format!("unexpected char '{c}'"));
                }
            }
            '+' | '-' | '*' | '/' => {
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
                while i < b.len() && b[i] != '"' {
                    s.push(b[i]);
                    i += 1;
                }
                if i >= b.len() {
                    return Err("unterminated string".into());
                }
                i += 1;
                out.push(Tok::Str(s));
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
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '_') {
                    i += 1;
                }
                let word: String = b[start..i].iter().collect();
                // cell ref? letters followed by digits, nothing else
                if let Ok(cr) = word.parse::<CellRef>() {
                    out.push(Tok::CellRef(cr));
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
        let left = self.parse_add()?;
        if let Some(Tok::Cmp(op)) = self.peek() {
            let op = *op;
            self.pos += 1;
            let right = self.parse_add()?;
            return Ok(Expr::Cmp(op, Box::new(left), Box::new(right)));
        }
        Ok(left)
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
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        let tok = self.next().ok_or("unexpected end")?;
        match tok {
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::DateLit(d) => Ok(Expr::DateLit(d)),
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
                            args.push(self.parse_cmp()?);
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
