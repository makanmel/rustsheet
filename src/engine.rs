use crate::formula::{CmpOp, Expr, GridOp, adjust_ref, parse_formula};
use crate::model::{CellRef, Style, Value, civil_from_days, days_from_civil, days_in_month};
use crate::xlsx_io::parse_fmt_code;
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
    /// Visual style — allocated only when the cell is actually styled.
    pub style: Option<Box<Style>>,
}

#[derive(Default, Clone)]
pub struct Sheet {
    cells: FxHashMap<CellRef, Cell>,
    /// bounding box for CSV/navigation
    max_col: u32,
    max_row: u32,
    /// value snapshots of other sheets for `Sheet2!A1` refs, keyed by
    /// UPPERCASE sheet name. Refreshed by the app on every tab switch;
    /// a stale map just means stale cross-sheet reads until the next
    /// refresh (cross-sheet cycles are not detected — see set_extern).
    extern_sheets: FxHashMap<String, FxHashMap<CellRef, Value>>,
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
    /// Clearing a styled cell keeps it as a styled-but-empty cell —
    /// Delete clears contents only, not formats (Excel semantics).
    pub fn set_raw(&mut self, r: &CellRef, raw: &str) {
        let raw = raw.trim();
        if raw.is_empty() {
            match self.cells.get_mut(r) {
                Some(c) if c.style.is_some() => {
                    c.raw = "".into();
                    c.value = Value::Empty;
                }
                _ => {
                    self.cells.remove(r);
                }
            }
        } else {
            let cell = self.cells.entry(*r).or_insert(Cell {
                raw: "".into(),
                value: Value::Empty,
                style: None,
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
                style: None,
            },
        );
    }

    pub fn finish_bulk(&mut self) {
        self.recalc();
    }

    /// Install the cross-sheet value map and re-evaluate. `self_name`
    /// lets a sheet also reference itself by name (`Sheet1!A1` inside
    /// Sheet1), like Excel. `others` are the workbook's parked sheets.
    pub fn set_extern(&mut self, self_name: &str, others: &[(&str, &Sheet)]) {
        let snapshot = |s: &Sheet| {
            s.iter_cells()
                .map(|(r, c)| (*r, c.value.clone()))
                .collect::<FxHashMap<CellRef, Value>>()
        };
        self.extern_sheets.clear();
        self.extern_sheets
            .insert(self_name.to_uppercase(), snapshot(self));
        for (n, s) in others {
            self.extern_sheets.insert(n.to_uppercase(), snapshot(s));
        }
        self.recalc();
    }

    /// Set or clear a cell's visual style. Creates a blank cell when the
    /// target has no content yet (Excel keeps styled-but-empty cells too).
    /// Does NOT recalc — styles don't affect values.
    pub fn set_style(&mut self, r: &CellRef, style: Option<Style>) {
        match self.cells.get_mut(r) {
            Some(c) => {
                c.style = style.map(Box::new);
                // a cell holding neither content nor style is dead weight
                if c.raw.is_empty() && c.style.is_none() {
                    self.cells.remove(r);
                }
            }
            None => {
                if style.is_some() {
                    self.cells.insert(
                        *r,
                        Cell {
                            raw: "".into(),
                            value: Value::Empty,
                            style: style.map(Box::new),
                        },
                    );
                }
            }
        }
    }

    /// Borrow a cell's style, if any.
    pub fn style(&self, r: &CellRef) -> Option<&Style> {
        self.cells.get(r).and_then(|c| c.style.as_deref())
    }

    /// Insert a row at index `i`; cells at/below move down, formulas
    /// pointing past it re-target, refs into it stay (the row is new).
    pub fn insert_row(&mut self, i: u32) {
        self.shift_grid(GridOp::InsertRow(i));
    }

    /// Delete row `i`: its cells drop, refs to them become `#REF!`.
    pub fn delete_row(&mut self, i: u32) {
        self.shift_grid(GridOp::DeleteRow(i));
    }

    /// Insert a column at index `i`.
    pub fn insert_col(&mut self, i: u32) {
        self.shift_grid(GridOp::InsertCol(i));
    }

    /// Delete column `i`: its cells drop, refs to them become `#REF!`.
    pub fn delete_col(&mut self, i: u32) {
        self.shift_grid(GridOp::DeleteCol(i));
    }

    /// Rebuild the cell map under `op`: positions move, cells on a
    /// deleted line drop, and every formula raw is rewritten through
    /// `Expr::adjusted` (a deleted ref serializes as `#REF!` inline,
    /// same as Excel). One recalc at the end.
    fn shift_grid(&mut self, op: GridOp) {
        let old = std::mem::take(&mut self.cells);
        self.cells = old
            .into_iter()
            .filter_map(|(r, mut c)| {
                let pos = adjust_ref(r, op, false)?;
                if let Some(src) = c.raw.strip_prefix('=').map(str::to_string) {
                    if let Ok(e) = parse_formula(&src) {
                        c.raw = format!("={}", e.adjusted(op).to_source()).into();
                    }
                }
                Some((pos, c))
            })
            .collect();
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
            Expr::Cell(r) => self.eval_cell(&r.cell, memo, visiting, stack),
            // a sheet ref reads the named sheet's cached value — the map
            // was snapshotted by set_extern, so it does not recurse here
            Expr::SheetCell(name, r) => self
                .extern_sheets
                .get(&name.to_uppercase())
                .and_then(|m| m.get(&r.cell))
                .cloned()
                .unwrap_or(Value::Empty),
            Expr::Range(..) | Expr::SheetRange(..) => {
                Value::Error("#ERR!".into()) // range outside func
            }
            Expr::ErrRef => Value::Error("#REF!".into()),
            Expr::Empty => Value::Empty,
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
        let (Some(x), Some(y)) = (Self::arith_num(&va), Self::arith_num(&vb)) else {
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

    /// Operand coercion for +-*/ — like `Value::as_num`, but text also
    /// gets a try: Excel parses numeric-looking text in arithmetic, and
    /// a blank/whitespace string acts as 0 so `=B1*C1-D1` over a stray
    /// space or empty-string cell doesn't die with #ERR!.
    fn arith_num(v: &Value) -> Option<f64> {
        match v {
            Value::Text(t) => {
                let t = t.trim();
                if t.is_empty() {
                    Some(0.0)
                } else {
                    t.parse::<f64>().ok()
                }
            }
            _ => v.as_num(),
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
        // Excel spells it AVERAGE — same function as AVG
        let name = if name == "AVERAGE" { "AVG" } else { name };
        // scalar/logical functions — eager args, no ranges
        match name {
            "VLOOKUP" | "HLOOKUP" => {
                if !(3..=4).contains(&args.len()) {
                    return Value::Error("#ERR!".into());
                }
                let (sheet, a, b) = match &args[1] {
                    Expr::Range(a, b) => (None, a.cell, b.cell),
                    Expr::SheetRange(s, a, b) => (Some(s), a.cell, b.cell),
                    Expr::Cell(r) => (None, r.cell, r.cell),
                    Expr::SheetCell(s, r) => (Some(s), r.cell, r.cell),
                    _ => return Value::Error("#ERR!".into()),
                };
                let val = self.eval_expr(&args[0], memo, visiting, stack);
                if matches!(val, Value::Error(_)) {
                    return val;
                }
                let index = self.eval_expr(&args[2], memo, visiting, stack);
                let Some(n) = index.as_num() else {
                    return index.propagate_or("#ERR!");
                };
                let (col0, col1) = (a.col.min(b.col), a.col.max(b.col));
                let (row0, row1) = (a.row.min(b.row), a.row.max(b.row));
                let vertical = name == "VLOOKUP";
                let size = if vertical {
                    col1 - col0 + 1
                } else {
                    row1 - row0 + 1
                };
                if !n.is_finite() || n.trunc() < 1.0 || n.trunc() > size as f64 {
                    return Value::Error("#ERR!".into());
                }
                let offset = n.trunc() as u32 - 1;
                let approximate = if let Some(arg) = args.get(3) {
                    let v = self.eval_expr(arg, memo, visiting, stack);
                    let Some(b) = v.as_bool() else {
                        return v.propagate_or("#ERR!");
                    };
                    b
                } else {
                    false
                };
                let crit = if approximate {
                    match Criterion::of(&val) {
                        Criterion::Num(_, n) => Criterion::Num(CmpOp::Le, n),
                        Criterion::Txt(_, s) => Criterion::Txt(CmpOp::Le, s),
                    }
                } else {
                    Criterion::of(&val)
                };
                let mut read = |r: CellRef| {
                    if let Some(s) = sheet {
                        self.extern_sheets
                            .get(&s.to_uppercase())
                            .and_then(|m| m.get(&r))
                            .cloned()
                            .unwrap_or(Value::Empty)
                    } else {
                        self.eval_cell(&r, memo, visiting, stack)
                    }
                };
                let mut found = None;
                let (first, last) = if vertical { (row0, row1) } else { (col0, col1) };
                for pos in first..=last {
                    let key = if vertical {
                        CellRef {
                            col: col0,
                            row: pos,
                        }
                    } else {
                        CellRef {
                            col: pos,
                            row: row0,
                        }
                    };
                    let v = read(key);
                    if matches!(v, Value::Error(_)) {
                        return v;
                    }
                    if crit.matches(&v) {
                        found = Some(if vertical {
                            CellRef {
                                col: col0 + offset,
                                row: pos,
                            }
                        } else {
                            CellRef {
                                col: pos,
                                row: row0 + offset,
                            }
                        });
                        if !approximate {
                            break;
                        }
                    }
                }
                return found
                    .map(&mut read)
                    .unwrap_or_else(|| Value::Error("#N/A".into()));
            }
            "TEXT" | "LEFT" | "RIGHT" | "MID" | "CONCAT" => {
                let valid = match name {
                    "MID" => args.len() == 3,
                    "CONCAT" => !args.is_empty(),
                    _ => args.len() == 2,
                };
                if !valid {
                    return Value::Error("#ERR!".into());
                }
                let vals: Vec<Value> = args
                    .iter()
                    .map(|a| self.eval_expr(a, memo, visiting, stack))
                    .collect();
                if let Some(e) = vals.iter().find(|v| matches!(v, Value::Error(_))) {
                    return e.clone();
                }
                if name == "CONCAT" {
                    return Value::Text(vals.iter().map(Value::display).collect());
                }
                if name == "TEXT" {
                    let Value::Text(code) = &vals[1] else {
                        return Value::Error("#ERR!".into());
                    };
                    if let Some(serial) = vals[0].as_num() {
                        if let Some(text) = text_date_format(serial, code) {
                            return Value::Text(text);
                        }
                    }
                    let style = Style {
                        num_fmt: parse_fmt_code(code),
                        ..Style::default()
                    };
                    return Value::Text(vals[0].display_fmt(Some(&style)));
                }
                let text = vals[0].display();
                let Some(n) = vals[if name == "MID" { 2 } else { 1 }].as_num() else {
                    return Value::Error("#ERR!".into());
                };
                if !n.is_finite() || n < 0.0 {
                    return Value::Error("#ERR!".into());
                }
                let count = n.trunc() as usize;
                let start = match name {
                    "MID" => {
                        let Some(start) = vals[1].as_num() else {
                            return Value::Error("#ERR!".into());
                        };
                        if !start.is_finite() || start.trunc() < 1.0 {
                            return Value::Error("#ERR!".into());
                        }
                        (start.trunc() as usize).saturating_sub(1)
                    }
                    "RIGHT" => text.chars().count().saturating_sub(count),
                    _ => 0,
                };
                return Value::Text(text.chars().skip(start).take(count).collect());
            }
            "NOW" => {
                if !args.is_empty() {
                    return Value::Error("#ERR!".into());
                }
                return Value::Number(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs_f64() / 86400.0)
                        .unwrap_or(0.0),
                );
            }
            "IF" => {
                if args.len() < 2 || args.len() > 3 {
                    return Value::Error("#ERR!".into());
                }
                let c = self.eval_expr(&args[0], memo, visiting, stack);
                if let Value::Error(_) = c {
                    return c;
                }
                let Some(b) = c.as_bool() else {
                    return Value::Error("#ERR!".into());
                };
                // lazy like Excel: only the taken branch is evaluated
                return if b {
                    self.eval_expr(&args[1], memo, visiting, stack)
                } else if args.len() == 3 {
                    self.eval_expr(&args[2], memo, visiting, stack)
                } else {
                    Value::Bool(false)
                };
            }
            "AND" | "OR" => {
                let mut acc = name == "AND";
                for arg in args {
                    let v = self.eval_expr(arg, memo, visiting, stack);
                    if let Value::Error(_) = v {
                        return v;
                    }
                    if let Some(b) = v.as_bool() {
                        match name {
                            "AND" => acc &= b,
                            _ => acc |= b,
                        }
                    }
                }
                return Value::Bool(acc);
            }
            "NOT" => {
                if args.len() != 1 {
                    return Value::Error("#ERR!".into());
                }
                let v = self.eval_expr(&args[0], memo, visiting, stack);
                if let Value::Error(_) = v {
                    return v;
                }
                return match v.as_bool() {
                    Some(b) => Value::Bool(!b),
                    None => Value::Error("#ERR!".into()),
                };
            }
            "ABS" => {
                if args.len() != 1 {
                    return Value::Error("#ERR!".into());
                }
                let v = self.eval_expr(&args[0], memo, visiting, stack);
                return match v.as_num() {
                    Some(n) => Value::Number(n.abs()),
                    None => v.propagate_or("#ERR!"),
                };
            }
            "ROUND" => {
                if args.len() != 2 {
                    return Value::Error("#ERR!".into());
                }
                let v = self.eval_expr(&args[0], memo, visiting, stack);
                let Some(n) = v.as_num() else {
                    return v.propagate_or("#ERR!");
                };
                let d = self.eval_expr(&args[1], memo, visiting, stack);
                let Some(digits) = d.as_num() else {
                    return d.propagate_or("#ERR!");
                };
                let m = 10f64.powi(digits as i32);
                return Value::Number((n * m).round() / m);
            }
            // SUMIF(range, criteria[, sum_range]) / COUNTIF(range, criteria).
            // Criteria cells matching `crit` map by offset onto sum_range's
            // top-left — Excel aligns them cell-for-cell, not by intersection.
            "SUMIF" | "COUNTIF" => {
                let arg_box = |e: &Expr| -> Option<(CellRef, CellRef)> {
                    match e {
                        Expr::Range(a, b) => Some((a.cell, b.cell)),
                        Expr::Cell(r) => Some((r.cell, r.cell)),
                        _ => None,
                    }
                };
                let want = if name == "SUMIF" { 2..=3 } else { 2..=2 };
                let Some((ca, cb)) = args.first().and_then(arg_box) else {
                    return Value::Error("#ERR!".into());
                };
                if !want.contains(&args.len()) {
                    return Value::Error("#ERR!".into());
                }
                let sum_box = if name == "SUMIF" && args.len() == 3 {
                    match arg_box(&args[2]) {
                        Some(b) => b,
                        None => return Value::Error("#ERR!".into()),
                    }
                } else {
                    (ca, cb) // no sum_range → sum the tested cells
                };
                let cv = self.eval_expr(&args[1], memo, visiting, stack);
                if let Value::Error(_) = cv {
                    return cv;
                }
                let crit = Criterion::of(&cv);
                let (mut hits, mut total) = (0usize, 0.0);
                let (row0, row1) = (ca.row.min(cb.row), ca.row.max(cb.row));
                let (col0, col1) = (ca.col.min(cb.col), ca.col.max(cb.col));
                let (sa, sb) = sum_box;
                let (srow0, srow1) = (sa.row.min(sb.row), sa.row.max(sb.row));
                let (scol0, scol1) = (sa.col.min(sb.col), sa.col.max(sb.col));
                for row in row0..=row1 {
                    for col in col0..=col1 {
                        let v = self.eval_cell(&CellRef { col, row }, memo, visiting, stack);
                        if let Value::Error(_) = v {
                            return v;
                        }
                        if !crit.matches(&v) {
                            continue;
                        }
                        hits += 1;
                        if name == "SUMIF" {
                            // aligned cell inside the sum range — offsets
                            // outside its box sum nothing
                            let sc = CellRef {
                                col: scol0 + (col - col0),
                                row: srow0 + (row - row0),
                            };
                            if sc.col >= scol0
                                && sc.col <= scol1
                                && sc.row >= srow0
                                && sc.row <= srow1
                            {
                                let sv = self.eval_cell(&sc, memo, visiting, stack);
                                if let Value::Error(_) = sv {
                                    return sv;
                                }
                                if let Some(n) = sv.as_num() {
                                    total += n;
                                }
                            }
                        }
                    }
                }
                return Value::Number(if name == "COUNTIF" {
                    hits as f64
                } else {
                    total
                });
            }
            // date & financial scalar functions — eager args
            "DATE" | "YEAR" | "MONTH" | "DAY" | "TODAY" | "EDATE" | "DATEDIF" | "DATEIF"
            | "PMT" => {
                return self.eval_date_fin(name, args, memo, visiting, stack);
            }
            _ => {}
        }

        if !matches!(
            name,
            "SUM" | "AVG" | "MIN" | "MAX" | "COUNT" | "COUNTA" | "MEDIAN"
        ) {
            return Value::Error("#NAME?".into());
        }
        if name == "MEDIAN" && args.is_empty() {
            return Value::Error("#ERR!".into());
        }
        let mut vals: Vec<f64> = Vec::new();
        let mut nonempty: usize = 0;
        for arg in args {
            // a range can live on another sheet — read its cached values
            let ext = |name: &str, r: &CellRef| {
                self.extern_sheets
                    .get(&name.to_uppercase())
                    .and_then(|m| m.get(r))
                    .cloned()
                    .unwrap_or(Value::Empty)
            };
            let mut push = |v: Value| -> Result<(), Value> {
                match v {
                    Value::Error(_) => Err(v),
                    _ if v.is_aggregate_member() => {
                        vals.push(v.as_num().unwrap());
                        nonempty += 1;
                        Ok(())
                    }
                    Value::Empty => Ok(()),
                    _ => {
                        nonempty += 1; // text counts for COUNTA only
                        Ok(())
                    }
                }
            };
            match arg {
                Expr::Range(a, b) => {
                    for row in a.cell.row.min(b.cell.row)..=a.cell.row.max(b.cell.row) {
                        for col in a.cell.col.min(b.cell.col)..=a.cell.col.max(b.cell.col) {
                            let v = self.eval_cell(&CellRef { col, row }, memo, visiting, stack);
                            if let Err(e) = push(v) {
                                return e;
                            }
                        }
                    }
                }
                Expr::SheetRange(name, a, b) => {
                    for row in a.cell.row.min(b.cell.row)..=a.cell.row.max(b.cell.row) {
                        for col in a.cell.col.min(b.cell.col)..=a.cell.col.max(b.cell.col) {
                            let v = ext(name, &CellRef { col, row });
                            if let Err(e) = push(v) {
                                return e;
                            }
                        }
                    }
                }
                _ => {
                    let v = self.eval_expr(arg, memo, visiting, stack);
                    match v {
                        Value::Error(_) => return v,
                        Value::Text(_) if name == "COUNTA" => nonempty += 1,
                        Value::Text(_) => return Value::Error("#ERR!".into()),
                        _ => {
                            if let Err(e) = push(v) {
                                return e;
                            }
                        }
                    }
                }
            }
        }
        match name {
            "COUNT" => return Value::Number(vals.len() as f64),
            "COUNTA" => return Value::Number(nonempty as f64),
            _ => {}
        }
        if vals.is_empty() {
            return match name {
                "SUM" => Value::Number(0.0),
                _ => Value::Error("#DIV/0!".into()),
            };
        }
        match name {
            "MEDIAN" => {
                vals.sort_by(f64::total_cmp);
                let mid = vals.len() / 2;
                Value::Number(if vals.len() % 2 == 0 {
                    vals[mid - 1] / 2.0 + vals[mid] / 2.0
                } else {
                    vals[mid]
                })
            }
            "SUM" => Value::Number(vals.iter().sum()),
            "AVG" => Value::Number(vals.iter().sum::<f64>() / vals.len() as f64),
            "MIN" => Value::Number(vals.iter().copied().fold(f64::INFINITY, f64::min)),
            "MAX" => Value::Number(vals.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
            _ => unreachable!(),
        }
    }

    /// DATE / YEAR / MONTH / DAY / TODAY / EDATE / DATEDIF (DATEIF) / PMT.
    /// All args are eager; every numeric slot coerces through as_num so
    /// an `Expr::Empty` slot acts as 0 (Excel semantics).
    fn eval_date_fin(
        &self,
        name: &str,
        args: &[Expr],
        memo: &mut FxHashMap<CellRef, Value>,
        visiting: &mut FxHashSet<CellRef>,
        stack: &mut Vec<CellRef>,
    ) -> Value {
        let vals: Vec<Value> = args
            .iter()
            .map(|a| self.eval_expr(a, memo, visiting, stack))
            .collect();
        if let Some(e) = vals.iter().find(|v| matches!(v, Value::Error(_))) {
            return e.clone();
        }
        let num = |i: usize| vals.get(i).and_then(|v| v.as_num());
        // Date keeps the serial; everything else truncates like Excel
        let serial = |v: &Value| -> Option<i64> {
            match v {
                Value::Date(d) => Some(*d),
                _ => v.as_num().map(|n| n.trunc() as i64),
            }
        };
        match name {
            "TODAY" => {
                if !args.is_empty() {
                    return Value::Error("#ERR!".into());
                }
                Value::Date(today_days())
            }
            "DATE" => {
                if args.len() != 3 {
                    return Value::Error("#ERR!".into());
                }
                let (Some(y), Some(m), Some(d)) = (num(0), num(1), num(2)) else {
                    return Value::Error("#ERR!".into());
                };
                // Excel normalizes overflow: month 13 → next January,
                // day 32 → next month
                let m0 = (m as i64) - 1;
                let y = (y as i64) + m0.div_euclid(12);
                let m = m0.rem_euclid(12) + 1;
                Value::Date(days_from_civil(y, m, 1) + (d as i64) - 1)
            }
            "YEAR" | "MONTH" | "DAY" => {
                let Some(s) = vals.first().and_then(serial) else {
                    return Value::Error("#ERR!".into());
                };
                if args.len() != 1 {
                    return Value::Error("#ERR!".into());
                }
                let (y, m, d) = civil_from_days(s);
                Value::Number(match name {
                    "YEAR" => y,
                    "MONTH" => m,
                    _ => d,
                } as f64)
            }
            "EDATE" => {
                if args.len() != 2 {
                    return Value::Error("#ERR!".into());
                }
                let (Some(s), Some(mo)) = (vals.first().and_then(serial), num(1)) else {
                    return Value::Error("#ERR!".into());
                };
                let (y, m, d) = civil_from_days(s);
                let m0 = m - 1 + mo as i64;
                let (y, m) = (y + m0.div_euclid(12), m0.rem_euclid(12) + 1);
                // Excel clamps the day to the target month end:
                // EDATE(2024-01-31, 1) → Feb 29, not Mar 2
                let d = d.min(days_in_month(y, m));
                Value::Date(days_from_civil(y, m, d))
            }
            "DATEDIF" | "DATEIF" => {
                if args.len() != 3 {
                    return Value::Error("#ERR!".into());
                }
                let (Some(a), Some(b)) = (serial(&vals[0]), serial(&vals[1])) else {
                    return Value::Error("#ERR!".into());
                };
                match &vals[2] {
                    Value::Text(u) => datedif(a, b, u),
                    _ => Value::Error("#ERR!".into()),
                }
            }
            "PMT" => {
                if !(3..=5).contains(&args.len()) {
                    return Value::Error("#ERR!".into());
                }
                let (Some(rate), Some(nper), Some(pv)) = (num(0), num(1), num(2)) else {
                    return Value::Error("#ERR!".into());
                };
                let fv = num(3).unwrap_or(0.0);
                let when = num(4).unwrap_or(0.0);
                if nper == 0.0 {
                    return Value::Error("#DIV/0!".into());
                }
                if rate == 0.0 {
                    return Value::Number(-(pv + fv) / nper);
                }
                let f = (1.0 + rate).powf(nper);
                Value::Number(-(pv * f + fv) * rate / ((1.0 + rate * when) * (f - 1.0)))
            }
            _ => unreachable!(),
        }
    }
}

fn text_date_format(serial: f64, code: &str) -> Option<String> {
    if !serial.is_finite()
        || serial < (i64::MIN + 1_000_000) as f64
        || serial > (i64::MAX - 1_000_000) as f64
    {
        return None;
    }
    let (year, month, day) = civil_from_days(serial.trunc() as i64);
    let mut chars = code.chars().peekable();
    let mut out = String::new();
    let mut has_date = false;
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                let mut closed = false;
                for literal in chars.by_ref() {
                    if literal == '"' {
                        closed = true;
                        break;
                    }
                    out.push(literal);
                }
                if !closed {
                    return None;
                }
            }
            '\\' => out.push(chars.next()?),
            c if matches!(c.to_ascii_lowercase(), 'y' | 'm' | 'd') => {
                let token = c.to_ascii_lowercase();
                let mut count = 1;
                while chars
                    .peek()
                    .is_some_and(|c| c.to_ascii_lowercase() == token)
                {
                    chars.next();
                    count += 1;
                }
                let part = match (token, count) {
                    ('y', 2) => format!("{:02}", year.rem_euclid(100)),
                    ('y', 4) => format!("{year:04}"),
                    ('m', 1) => month.to_string(),
                    ('m', 2) => format!("{month:02}"),
                    ('d', 1) => day.to_string(),
                    ('d', 2) => format!("{day:02}"),
                    _ => return None,
                };
                has_date = true;
                out.push_str(&part);
            }
            '-' | '/' | '.' | ' ' | ',' => out.push(ch),
            _ => return None,
        }
    }
    has_date.then_some(out)
}

/// Whole days since the epoch for the system clock (no chrono dep).
fn today_days() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_secs() / 86400) as i64)
        .unwrap_or(0)
}

/// DATEDIF(start, end, unit) — Excel's undocumented age helper.
/// Units: "D" days, "M" whole months, "Y" whole years, "MD" days
/// ignoring months/years, "YM" months ignoring years, "YD" days
/// ignoring years. Dates are serial days; end must be ≥ start.
fn datedif(a: i64, b: i64, unit: &str) -> Value {
    if b < a {
        return Value::Error("#NUM!".into());
    }
    let (ay, am, ad) = civil_from_days(a);
    let (by, bm, bd) = civil_from_days(b);
    let months = (by - ay) * 12 + (bm - am) - i64::from(bd < ad);
    match unit.to_uppercase().as_str() {
        "D" => Value::Number((b - a) as f64),
        "M" => Value::Number(months as f64),
        "Y" => Value::Number((months.div_euclid(12)) as f64),
        "YM" => Value::Number(months.rem_euclid(12) as f64),
        "MD" => {
            let n = if bd >= ad {
                bd - ad
            } else {
                // wrap: a's month length minus a's day, plus b's day —
                // borrowing from the month that ended before `b`
                let (py, pm) = if bm == 1 { (by - 1, 12) } else { (by, bm - 1) };
                days_in_month(py, pm) - ad + bd
            };
            Value::Number(n as f64)
        }
        "YD" => {
            // a's last anniversary at or before b — b may be in the same
            // month as a, so the base can be by or by-1
            let base = {
                let clamp = |y: i64| days_from_civil(y, am, ad.min(days_in_month(y, am)));
                if clamp(by) <= b {
                    clamp(by)
                } else {
                    clamp(by - 1)
                }
            };
            Value::Number((b - base) as f64)
        }
        _ => Value::Error("#ERR!".into()),
    }
}

#[derive(Clone, Copy)]
enum Arith {
    Add,
    Sub,
    Mul,
    Div,
}

/// A SUMIF/COUNTIF criterion parsed from a cell value or literal:
/// numbers compare numerically, text compares case-insensitively with
/// `*`/`?` wildcards on `=`/`<>` and lexicographically on orderings.
enum Criterion {
    Num(CmpOp, f64),
    Txt(CmpOp, String),
}

/// Split a criteria string's leading comparison operator.
/// `">=5"` → `(Ge, "5")`, `"<>x"` → `(Ne, "x")`, plain → None.
fn crit_prefix(s: &str) -> Option<(CmpOp, &str)> {
    [
        (CmpOp::Ge, ">="),
        (CmpOp::Le, "<="),
        (CmpOp::Ne, "<>"),
        (CmpOp::Gt, ">"),
        (CmpOp::Lt, "<"),
        (CmpOp::Eq, "="),
    ]
    .into_iter()
    .find_map(|(op, p)| s.strip_prefix(p).map(|rest| (op, rest)))
}

impl Criterion {
    /// `of` never fails — Excel treats any value as a valid criterion
    /// (an unmatched kind just selects nothing).
    fn of(v: &Value) -> Criterion {
        match v {
            Value::Number(n) => Criterion::Num(CmpOp::Eq, *n),
            Value::Date(d) => Criterion::Num(CmpOp::Eq, *d as f64),
            Value::Bool(b) => Criterion::Txt(CmpOp::Eq, if *b { "TRUE" } else { "FALSE" }.into()),
            Value::Text(s) => match crit_prefix(s) {
                Some((op, rest)) => rest
                    .parse::<f64>()
                    .map(|n| Criterion::Num(op, n))
                    .unwrap_or_else(|_| Criterion::Txt(op, rest.into())),
                None => s
                    .parse::<f64>()
                    .map(|n| Criterion::Num(CmpOp::Eq, n))
                    .unwrap_or_else(|_| Criterion::Txt(CmpOp::Eq, s.clone())),
            },
            _ => Criterion::Txt(CmpOp::Ne, "".into()), // Empty/Error → match nothing
        }
    }

    fn matches(&self, v: &Value) -> bool {
        let ord = |op: &CmpOp, c: std::cmp::Ordering| match op {
            CmpOp::Eq => c == std::cmp::Ordering::Equal,
            CmpOp::Ne => c != std::cmp::Ordering::Equal,
            CmpOp::Lt => c == std::cmp::Ordering::Less,
            CmpOp::Le => c != std::cmp::Ordering::Greater,
            CmpOp::Gt => c == std::cmp::Ordering::Greater,
            CmpOp::Ge => c != std::cmp::Ordering::Less,
        };
        match (self, v) {
            (Criterion::Num(op, n), _) => v
                .as_num()
                .is_some_and(|x| ord(op, x.partial_cmp(n).unwrap_or(std::cmp::Ordering::Greater))),
            (Criterion::Txt(op, pat), Value::Text(s)) => match op {
                // wildcard equality on text; ordering ops compare literally
                CmpOp::Eq => wild_match(&pat.to_lowercase(), &s.to_lowercase()),
                CmpOp::Ne => !wild_match(&pat.to_lowercase(), &s.to_lowercase()),
                _ => ord(op, s.to_lowercase().cmp(&pat.to_lowercase())),
            },
            (Criterion::Txt(op, pat), Value::Bool(b)) => {
                let name = if *b { "true" } else { "false" };
                match op {
                    CmpOp::Eq => wild_match(&pat.to_lowercase(), name),
                    CmpOp::Ne => !wild_match(&pat.to_lowercase(), name),
                    _ => false,
                }
            }
            _ => false, // empty, error, wrong kind — Excel skips them
        }
    }
}

/// Excel-style wildcard match: `*` any run, `?` one char (already
/// lowercased by the caller).
fn wild_match(pat: &str, s: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = s.chars().collect();
    let (mut i, mut j, mut star, mut mark) = (0, 0, usize::MAX, 0);
    while j < t.len() {
        if i < p.len() && (p[i] == '?' || p[i] == t[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = i;
            mark = j;
            i += 1;
        } else if star != usize::MAX {
            i = star + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == '*' {
        i += 1;
    }
    i == p.len()
}

impl Value {
    fn propagate_or(self, code: &str) -> Value {
        match self {
            Value::Error(_) => self,
            _ => Value::Error(code.into()),
        }
    }

    /// Boolean coercion for IF/AND/OR/NOT conditions:
    /// Bool → itself, Number → != 0, Empty → false. Text/Error → None.
    fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            Value::Number(n) => Some(*n != 0.0),
            Value::Date(d) => Some(*d != 0),
            Value::Empty => Some(false),
            _ => None,
        }
    }
}

fn compare(op: CmpOp, a: &Value, b: &Value) -> Option<bool> {
    // Empty coerces to "" against text (Excel: `=A1=""` is true for a
    // blank cell); against numbers/bool/date it coerces via as_num → 0
    match (a, b) {
        (Value::Empty, Value::Text(_)) => {
            return compare(op, &Value::Text(String::new()), b);
        }
        (Value::Text(_), Value::Empty) => {
            return compare(op, a, &Value::Text(String::new()));
        }
        _ => {}
    }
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
    if matches!(op, CmpOp::Eq | CmpOp::Ne)
        && ((a.as_num().is_some() && matches!(b, Value::Text(_)))
            || (b.as_num().is_some() && matches!(a, Value::Text(_))))
    {
        return Some(matches!(op, CmpOp::Ne));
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
