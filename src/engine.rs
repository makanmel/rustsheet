use crate::formula::{CmpOp, Expr, parse_formula};
use crate::model::{CellRef, Value};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Cell {
    /// What the user typed. Arc so cloning a Sheet bumps refcounts
    /// instead of duplicating every string (keeps job snapshots cheap).
    pub raw: Arc<str>,
    /// Cached evaluated value.
    /// Note: the parsed AST is deliberately NOT stored — 1M tiny AST
    /// allocations dominated the sheet's memory. Raw text is re-parsed
    /// during evaluation instead (each cell parses once per recalc).
    pub value: Value,
}

#[derive(Default, Clone)]
pub struct Sheet {
    cells: FxHashMap<CellRef, Cell>,
    /// bounding box for CSV/navigation
    max_col: u32,
    max_row: u32,
}

impl Sheet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn raw(&self, r: &CellRef) -> &str {
        self.cells.get(r).map(|c| &*c.raw).unwrap_or("")
    }

    pub fn value(&self, r: &CellRef) -> &Value {
        self.cells.get(r).map(|c| &c.value).unwrap_or(&Value::Empty)
    }

    pub fn cell(&self, r: &CellRef) -> Option<&Cell> {
        self.cells.get(r)
    }

    pub fn max_col(&self) -> u32 {
        self.max_col
    }
    pub fn max_row(&self) -> u32 {
        self.max_row
    }

    pub fn iter_cells(&self) -> impl Iterator<Item = (&CellRef, &Cell)> {
        self.cells.iter()
    }

    /// Set raw text (typing semantics), re-evaluate everything.
    pub fn set_raw(&mut self, r: &CellRef, raw: &str) {
        let raw = raw.trim();
        if raw.is_empty() {
            self.cells.remove(r);
        } else {
            let cell = self.cells.entry(*r).or_insert(Cell {
                raw: "".into(),
                value: Value::Empty,
            });
            cell.raw = raw.into();
        }
        self.recalc();
    }

    /// Bulk load without intermediate recalcs.
    pub fn set_raw_bulk(&mut self, r: &CellRef, raw: &str) {
        let raw = raw.trim();
        if raw.is_empty() {
            return;
        }
        self.cells.insert(
            *r,
            Cell {
                raw: raw.into(),
                value: Value::Empty,
            },
        );
    }

    pub fn finish_bulk(&mut self) {
        self.recalc();
    }

    /// Recompute all cell values in dependency order.
    fn recalc(&mut self) {
        self.max_col = self.cells.keys().map(|r| r.col).max().unwrap_or(0);
        self.max_row = self.cells.keys().map(|r| r.row).max().unwrap_or(0);

        // eval_cell recurses once per dependency level; a chain a million
        // cells deep would overflow the default 8 MiB stack, so the whole
        // evaluation runs on a scoped thread with a large (lazily committed)
        // stack instead.
        std::thread::scope(|s| {
            std::thread::Builder::new()
                .stack_size(1 << 30)
                .spawn_scoped(s, || {
                    let keys: Vec<CellRef> = self.cells.keys().copied().collect();
                    let mut memo: FxHashMap<CellRef, Value> = FxHashMap::default();
                    let mut visiting: FxHashSet<CellRef> = FxHashSet::default();
                    for k in keys {
                        let mut stack = Vec::new();
                        let v = self.eval_cell(&k, &mut memo, &mut visiting, &mut stack);
                        if let Some(c) = self.cells.get_mut(&k) {
                            c.value = v;
                        }
                    }
                })
                .expect("spawn recalc thread")
                .join()
                .expect("recalc thread panicked");
        });
    }

    /// DFS evaluation with memoization + cycle detection.
    /// `stack` holds the current evaluation path so a back-edge can mark
    /// every member of the cycle (not just the entry point).
    fn eval_cell(
        &self,
        r: &CellRef,
        memo: &mut FxHashMap<CellRef, Value>,
        visiting: &mut FxHashSet<CellRef>,
        stack: &mut Vec<CellRef>,
    ) -> Value {
        if let Some(v) = memo.get(r) {
            return v.clone();
        }
        let Some(cell) = self.cells.get(r) else {
            return Value::Empty;
        };
        // literal (non-formula) cell — literals never recurse, so they
        // don't need a memo slot (saves one map entry per literal cell)
        let Some(src) = cell.raw.strip_prefix('=') else {
            return literal_value(&cell.raw);
        };
        if visiting.contains(r) {
            return Value::Error("#CYCLE!".into());
        }
        match parse_formula(src) {
            Err(_) => {
                // raw starts with '=' but didn't parse
                let v = Value::Error("#ERR!".into());
                memo.insert(*r, v.clone());
                v
            }
            Ok(expr) => {
                visiting.insert(*r);
                stack.push(*r);
                let v = self.eval_expr(&expr, memo, visiting, stack);
                stack.pop();
                visiting.remove(r);
                // If a dependency reported a cycle and this cell is on the
                // cycle path, it stays #CYCLE!. The eval_expr already
                // propagates errors upward, so just store the result.
                memo.insert(*r, v.clone());
                v
            }
        }
    }

    fn eval_expr(
        &self,
        e: &Expr,
        memo: &mut FxHashMap<CellRef, Value>,
        visiting: &mut FxHashSet<CellRef>,
        stack: &mut Vec<CellRef>,
    ) -> Value {
        match e {
            Expr::Num(n) => Value::Number(*n),
            Expr::Str(s) => Value::Text(s.clone()),
            Expr::Bool(b) => Value::Bool(*b),
            Expr::DateLit(d) => Value::Date(*d),
            Expr::Cell(r) => self.eval_cell(r, memo, visiting, stack),
            Expr::Range(..) => Value::Error("#ERR!".into()), // range outside func
            Expr::Neg(inner) => {
                let v = self.eval_expr(inner, memo, visiting, stack);
                match v.as_num() {
                    Some(n) => Value::Number(-n),
                    None => v.propagate_or("#ERR!"),
                }
            }
            Expr::Add(a, b) => self.arith(a, b, Arith::Add, memo, visiting, stack),
            Expr::Sub(a, b) => self.arith(a, b, Arith::Sub, memo, visiting, stack),
            Expr::Mul(a, b) => self.arith(a, b, Arith::Mul, memo, visiting, stack),
            Expr::Div(a, b) => self.arith(a, b, Arith::Div, memo, visiting, stack),
            Expr::Cmp(op, a, b) => {
                let va = self.eval_expr(a, memo, visiting, stack);
                if let Value::Error(_) = va {
                    return va;
                }
                let vb = self.eval_expr(b, memo, visiting, stack);
                if let Value::Error(_) = vb {
                    return vb;
                }
                match compare(*op, &va, &vb) {
                    Some(b) => Value::Bool(b),
                    None => Value::Error("#ERR!".into()),
                }
            }
            Expr::Func(name, args) => self.eval_func(name, args, memo, visiting, stack),
        }
    }

    fn arith(
        &self,
        a: &Expr,
        b: &Expr,
        op: Arith,
        memo: &mut FxHashMap<CellRef, Value>,
        visiting: &mut FxHashSet<CellRef>,
        stack: &mut Vec<CellRef>,
    ) -> Value {
        let va = self.eval_expr(a, memo, visiting, stack);
        if let Value::Error(_) = va {
            return va;
        }
        let vb = self.eval_expr(b, memo, visiting, stack);
        if let Value::Error(_) = vb {
            return vb;
        }
        // date-aware arithmetic
        match (op, &va, &vb) {
            (Arith::Add, Value::Date(d), Value::Number(n))
            | (Arith::Add, Value::Number(n), Value::Date(d)) => {
                return Value::Date(d + n.round() as i64);
            }
            (Arith::Sub, Value::Date(d), Value::Number(n)) => {
                return Value::Date(d - n.round() as i64);
            }
            (Arith::Sub, Value::Date(a), Value::Date(b)) => return Value::Number((a - b) as f64),
            _ => {}
        }
        let (Some(x), Some(y)) = (va.as_num(), vb.as_num()) else {
            return Value::Error("#ERR!".into());
        };
        match op {
            Arith::Add => Value::Number(x + y),
            Arith::Sub => Value::Number(x - y),
            Arith::Mul => Value::Number(x * y),
            Arith::Div => {
                if y == 0.0 {
                    Value::Error("#DIV/0!".into())
                } else {
                    Value::Number(x / y)
                }
            }
        }
    }

    fn eval_func(
        &self,
        name: &str,
        args: &[Expr],
        memo: &mut FxHashMap<CellRef, Value>,
        visiting: &mut FxHashSet<CellRef>,
        stack: &mut Vec<CellRef>,
    ) -> Value {
        if !matches!(name, "SUM" | "AVG" | "MIN" | "MAX") {
            return Value::Error("#NAME?".into());
        }
        let mut vals: Vec<f64> = Vec::new();
        for arg in args {
            if let Expr::Range(a, b) = arg {
                for row in a.row.min(b.row)..=a.row.max(b.row) {
                    for col in a.col.min(b.col)..=a.col.max(b.col) {
                        let v = self.eval_cell(&CellRef { col, row }, memo, visiting, stack);
                        match v {
                            Value::Error(_) => return v,
                            _ if v.is_aggregate_member() => vals.push(v.as_num().unwrap()),
                            _ => {}
                        }
                    }
                }
            } else {
                let v = self.eval_expr(arg, memo, visiting, stack);
                match v {
                    Value::Error(_) => return v,
                    _ if v.is_aggregate_member() => vals.push(v.as_num().unwrap()),
                    Value::Empty => {}
                    Value::Text(_) => return Value::Error("#ERR!".into()),
                    _ => {}
                }
            }
        }
        if vals.is_empty() {
            return match name {
                "SUM" => Value::Number(0.0),
                _ => Value::Error("#DIV/0!".into()),
            };
        }
        match name {
            "SUM" => Value::Number(vals.iter().sum()),
            "AVG" => Value::Number(vals.iter().sum::<f64>() / vals.len() as f64),
            "MIN" => Value::Number(vals.iter().copied().fold(f64::INFINITY, f64::min)),
            "MAX" => Value::Number(vals.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
            _ => unreachable!(),
        }
    }
}

#[derive(Clone, Copy)]
enum Arith {
    Add,
    Sub,
    Mul,
    Div,
}

impl Value {
    fn propagate_or(self, code: &str) -> Value {
        match self {
            Value::Error(_) => self,
            _ => Value::Error(code.into()),
        }
    }
}

fn compare(op: CmpOp, a: &Value, b: &Value) -> Option<bool> {
    // numeric-ish compare via as_num
    if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) {
        let ord = x.partial_cmp(&y)?;
        return Some(match op {
            CmpOp::Eq => ord == std::cmp::Ordering::Equal,
            CmpOp::Ne => ord != std::cmp::Ordering::Equal,
            CmpOp::Lt => ord == std::cmp::Ordering::Less,
            CmpOp::Le => ord != std::cmp::Ordering::Greater,
            CmpOp::Gt => ord == std::cmp::Ordering::Greater,
            CmpOp::Ge => ord != std::cmp::Ordering::Less,
        });
    }
    if let (Value::Text(x), Value::Text(y)) = (a, b) {
        return Some(match op {
            CmpOp::Eq => x == y,
            CmpOp::Ne => x != y,
            CmpOp::Lt => x < y,
            CmpOp::Le => x <= y,
            CmpOp::Gt => x > y,
            CmpOp::Ge => x >= y,
        });
    }
    None
}

/// Interpret a raw literal (non-formula) like the typing rules.
pub fn literal_value(raw: &str) -> Value {
    if let Ok(n) = raw.parse::<f64>() {
        return Value::Number(n);
    }
    let up = raw.to_uppercase();
    if up == "TRUE" {
        return Value::Bool(true);
    }
    if up == "FALSE" {
        return Value::Bool(false);
    }
    if let Some(v) = parse_date_text(raw) {
        return v;
    }
    Value::Text(raw.to_string())
}

fn parse_date_text(s: &str) -> Option<Value> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    if !b
        .iter()
        .enumerate()
        .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return None;
    }
    let y: i64 = s[0..4].parse().ok()?;
    let m: i64 = s[5..7].parse().ok()?;
    let d: i64 = s[8..10].parse().ok()?;
    Value::date_from_ymd(y, m, d)
}
