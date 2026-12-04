use std::fmt;
use std::str::FromStr;

/// A1-style cell reference. col/row are 0-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CellRef {
    pub col: u32,
    pub row: u32,
}

impl CellRef {
    pub fn col_name(col: u32) -> String {
        let mut n = col + 1;
        let mut s = String::new();
        while n > 0 {
            n -= 1;
            s.insert(0, (b'A' + (n % 26) as u8) as char);
            n /= 26;
        }
        s
    }

    /// "B2" -> (letters, digits) split used by parser.
    fn parse_str(s: &str) -> Option<(u32, u32)> {
        let split = s.find(|c: char| c.is_ascii_digit())?;
        let (letters, digits) = s.split_at(split);
        if letters.is_empty() || digits.is_empty() {
            return None;
        }
        let mut col: u32 = 0;
        for c in letters.chars() {
            let u = c.to_ascii_uppercase();
            if !u.is_ascii_uppercase() {
                return None;
            }
            col = col
                .checked_mul(26)?
                .checked_add((u as u32) - ('A' as u32) + 1)?;
        }
        let row: u32 = digits.parse().ok()?;
        if row == 0 {
            return None;
        }
        Some((col - 1, row - 1))
    }
}

impl fmt::Display for CellRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", CellRef::col_name(self.col), self.row + 1)
    }
}

impl FromStr for CellRef {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse_str(s.trim())
            .map(|(col, row)| CellRef { col, row })
            .ok_or_else(|| format!("bad cell ref: {s}"))
    }
}

/// How a number renders on screen. `Date` also applies to bare numbers
/// (treated as days since 1970-01-01, like an Excel serial).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NumFmt {
    /// fixed decimals: `0.00` → 123.5 shows "123.50"
    Fixed(u8),
    /// percent: `0.0%` → 0.1234 shows "12.3%"
    Percent(u8),
    /// yyyy-mm-dd
    Date,
}

impl NumFmt {
    /// Toolbar/combobox label.
    pub fn label(self) -> String {
        self.xlsx_code()
    }

    /// XLSX format code (also the label — both are the Excel syntax).
    pub fn xlsx_code(self) -> String {
        match self {
            NumFmt::Fixed(d) => {
                if d == 0 {
                    "0".into()
                } else {
                    format!("0.{}", "0".repeat(d as usize))
                }
            }
            NumFmt::Percent(d) => {
                if d == 0 {
                    "0%".into()
                } else {
                    format!("0.{}%", "0".repeat(d as usize))
                }
            }
            NumFmt::Date => "yyyy\\-mm\\-dd".into(),
        }
    }

    /// The presets offered in the toolbar.
    pub const PRESETS: &[NumFmt] = &[
        NumFmt::Fixed(0),
        NumFmt::Fixed(2),
        NumFmt::Percent(0),
        NumFmt::Percent(1),
        NumFmt::Date,
    ];
}

/// Per-cell visual style. Boxed on `Cell` so unstyled cells cost only a
/// pointer (styles are rare; 2M cells must not grow unconditionally).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// faux-bold: painter draws the text twice with a 1px x offset
    /// (egui's default fonts have no real bold weight)
    pub bold: bool,
    /// italic text — rendered with the family's italic face when the
    /// font variant is registered
    pub italic: bool,
    /// index into `FONTS`; None = default monospace
    pub font: Option<u8>,
    /// text color; None = theme default
    pub text_color: Option<[u8; 3]>,
    /// cell background fill; None = transparent
    pub fill_color: Option<[u8; 3]>,
    /// explicit alignment; None = auto (numbers/dates right, rest left)
    pub align: Option<HAlign>,
    /// number format; None = General
    pub num_fmt: Option<NumFmt>,
}

/// System font candidates: (family, regular, italic, bold, bold-italic)
/// file names inside the OS font directory. `Style::font` indexes this
/// table so `Style` stays `Copy` and a missing file just isn't offered.
pub const FONTS: &[(&str, &str, &str, &str, &str)] = &[
    (
        "Consolas",
        "consola.ttf",
        "consolai.ttf",
        "consolab.ttf",
        "consolaz.ttf",
    ),
    (
        "Arial",
        "arial.ttf",
        "ariali.ttf",
        "arialbd.ttf",
        "arialbi.ttf",
    ),
    (
        "Calibri",
        "calibri.ttf",
        "calibrii.ttf",
        "calibrib.ttf",
        "calibriz.ttf",
    ),
    (
        "Segoe UI",
        "segoeui.ttf",
        "segoeuii.ttf",
        "segoeuib.ttf",
        "segoeuiz.ttf",
    ),
    (
        "Courier New",
        "cour.ttf",
        "couri.ttf",
        "courbd.ttf",
        "courbi.ttf",
    ),
    (
        "Times New Roman",
        "times.ttf",
        "timesi.ttf",
        "timesbd.ttf",
        "timesbi.ttf",
    ),
    (
        "Georgia",
        "georgia.ttf",
        "georgiai.ttf",
        "georgiab.ttf",
        "georgiaz.ttf",
    ),
    (
        "Verdana",
        "verdana.ttf",
        "verdanai.ttf",
        "verdanab.ttf",
        "verdanaz.ttf",
    ),
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            bold: false,
            italic: false,
            font: None,
            text_color: None,
            fill_color: None,
            align: None,
            num_fmt: None,
        }
    }
}

/// Computed cell value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    /// Days since 1970-01-01.
    Date(i64),
    /// e.g. "#ERR!", "#CYCLE!", "#DIV/0!", "#NAME?"
    Error(String),
}

impl Value {
    pub fn display(&self) -> String {
        self.display_fmt(None)
    }

    /// `display` honoring a cell style's `num_fmt`. Only `Number` obeys
    /// Fixed/Percent; `Date` formats both Number (as a serial) and Date.
    pub fn display_fmt(&self, style: Option<&Style>) -> String {
        let nf = style.and_then(|s| s.num_fmt);
        match (self, nf) {
            (Value::Number(n), Some(NumFmt::Fixed(d))) => format!("{:.*}", d as usize, n),
            (Value::Number(n), Some(NumFmt::Percent(d))) => {
                format!("{:.*}%", d as usize, n * 100.0)
            }
            (Value::Number(n), Some(NumFmt::Date)) => {
                let (y, m, d) = civil_from_days(n.trunc() as i64);
                format!("{y:04}-{m:02}-{d:02}")
            }
            _ => self.display_plain(),
        }
    }

    fn display_plain(&self) -> String {
        match self {
            Value::Empty => String::new(),
            Value::Number(n) => fmt_num(*n),
            Value::Text(s) => s.clone(),
            Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
            Value::Date(days) => {
                let (y, m, d) = civil_from_days(*days);
                format!("{y:04}-{m:02}-{d:02}")
            }
            Value::Error(e) => e.clone(),
        }
    }

    /// Numeric coercion for arithmetic/aggregates: Number→n, Bool→1/0,
    /// Date→serial days, Empty→0. Text/Error → None (caller decides).
    pub fn as_num(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Value::Date(d) => Some(*d as f64),
            Value::Empty => Some(0.0),
            _ => None,
        }
    }

    /// True for values aggregates (SUM/AVG/MIN/MAX) should count:
    /// Number, Bool, Date. Empty/Text ignored, Error handled separately.
    pub fn is_aggregate_member(&self) -> bool {
        matches!(self, Value::Number(_) | Value::Bool(_) | Value::Date(_))
    }

    /// Build a Date from y/m/d, validating the calendar date.
    pub fn date_from_ymd(y: i64, m: i64, d: i64) -> Option<Value> {
        if !(1..=12).contains(&m) {
            return None;
        }
        if d < 1 || d > days_in_month(y, m) {
            return None;
        }
        Some(Value::Date(days_from_civil(y, m, d)))
    }
}

pub(crate) fn fmt_num(n: f64) -> String {
    if n == n.trunc() && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else if n.is_finite() && n != 0.0 && (n.abs() >= 1e15 || n.abs() < 1e-6) {
        // Rust's Display expands 6.74e97 to ~100 digits; use Excel-style
        // scientific notation "6.74E+97" instead
        let s = format!("{:.2e}", n);
        let (mantissa, exp) = s.split_once('e').unwrap();
        let exp: i64 = exp.parse().unwrap();
        format!("{mantissa}E{exp:+}")
    } else {
        format!("{n}")
    }
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i64, m: i64) -> i64 {
    const DIM: [i64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if m == 2 && is_leap(y) {
        29
    } else {
        DIM[(m - 1) as usize]
    }
}

/// Howard Hinnant's days_from_civil (days since 1970-01-01).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Inverse of days_from_civil.
pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}
