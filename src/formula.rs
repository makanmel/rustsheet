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
            _ => Err("unexpected token".into()),
        }
    }
}
