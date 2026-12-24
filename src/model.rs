use std::fmt;
use std::str::FromStr;

/// Default column width in screen pixels — used by the grid and by
/// xlsx IO to decide which widths are worth writing to `<col>`.
pub const COL_W_PX: f32 = 90.0;
/// Excel's default row height: 15pt = 20px.
pub const ROW_H_PX: f32 = 20.0;
pub const MAX_ROW_H_PX: f32 = 546.0;

/// Largest merge span we accept — the covered->anchor index costs one
/// entry per covered cell, so absurd selections are rejected instead
/// of flooding it. 100k cells ≈ Excel's own "too big" territory.
pub const MAX_MERGE_CELLS: u64 = 100_000;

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
    /// thousands separators + decimals: `#,##0.00` → "1,234.50"
    Grouped(u8),
    /// currency symbol + grouped: `"$"#,##0.00` → "$1,234.50"
    Currency(u8, char),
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
            NumFmt::Grouped(d) => format!("#,##0.{}", "0".repeat(d as usize))
                .trim_end_matches('.')
                .to_string(),
            NumFmt::Currency(d, sym) => {
                let frac = if d == 0 {
                    String::new()
                } else {
                    format!(".{}", "0".repeat(d as usize))
                };
                format!("\"{sym}\"#,##0{frac}")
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

    /// The presets offered in the toolbar, grouped for the dropdown —
    /// the combo draws a separator between each slice.
    pub const PRESET_GROUPS: &[&[NumFmt]] = &[
        &[NumFmt::Fixed(0), NumFmt::Fixed(2)],
        &[NumFmt::Grouped(0), NumFmt::Grouped(2)],
        &[
            NumFmt::Currency(0, '$'),
            NumFmt::Currency(2, '$'),
            NumFmt::Currency(2, '€'),
            NumFmt::Currency(2, '£'),
            NumFmt::Currency(2, '₴'),
        ],
        &[NumFmt::Percent(0), NumFmt::Percent(1)],
        &[NumFmt::Date],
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
    /// font size in points; None = 11pt (Excel default)
    pub font_size: Option<f32>,
    /// text color; None = theme default
    pub text_color: Option<[u8; 3]>,
    /// cell background fill; None = transparent
    pub fill_color: Option<[u8; 3]>,
    /// explicit alignment; None = auto (numbers/dates right, rest left)
    pub align: Option<HAlign>,
    /// number format; None = General
    pub num_fmt: Option<NumFmt>,
    /// per-side cell borders; None = no borders at all
    pub borders: Option<BorderSet>,
}

/// Stroke weight of one border edge — the Excel thin/medium/thick
/// subset. Line styles (dashed, double, …) are read as Thin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderWeight {
    Thin,
    Medium,
    Thick,
}

/// One painted cell edge. `color: None` = default near-black.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BorderEdge {
    pub weight: BorderWeight,
    pub color: Option<[u8; 3]>,
}

/// The four cell sides. Each is `Option` because partial borders are
/// the common case (outside-only, bottom-only). An all-None set must
/// be stored as `Style.borders: None` — see `or_none`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BorderSet {
    pub left: Option<BorderEdge>,
    pub right: Option<BorderEdge>,
    pub top: Option<BorderEdge>,
    pub bottom: Option<BorderEdge>,
}

impl BorderSet {
    /// Same edge on all four sides (Excel's "All borders").
    pub fn all(edge: BorderEdge) -> Self {
        BorderSet {
            left: Some(edge),
            right: Some(edge),
            top: Some(edge),
            bottom: Some(edge),
        }
    }

    /// Only the sides of `cell` that lie on the range's perimeter —
    /// Excel's outside-borders mask computed per cell.
    pub fn outside(
        col: u32,
        row: u32,
        c0: u32,
        c1: u32,
        r0: u32,
        r1: u32,
        edge: BorderEdge,
    ) -> Self {
        let e = |on| if on { Some(edge) } else { None };
        BorderSet {
            left: e(col == c0),
            right: e(col == c1),
            top: e(row == r0),
            bottom: e(row == r1),
        }
    }

    /// Keeps `borders` canonical: an empty set is stored as None so
    /// `Style::default()` stays the only "unstyled" shape.
    pub fn or_none(self) -> Option<BorderSet> {
        if self.left.is_some()
            || self.right.is_some()
            || self.top.is_some()
            || self.bottom.is_some()
        {
            Some(self)
        } else {
            None
        }
    }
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

/// Runtime font-family table — `Style::font` indexes this. Seeded with
/// `FONTS` (curated indices stay stable), then grown by the background
/// system-font scan and by fonts named in loaded workbooks. Cap is
/// `u8::MAX` because `Style::font` is a `u8`.
static FONT_FAMILIES: std::sync::OnceLock<std::sync::RwLock<Vec<String>>> =
    std::sync::OnceLock::new();

fn families() -> &'static std::sync::RwLock<Vec<String>> {
    FONT_FAMILIES
        .get_or_init(|| std::sync::RwLock::new(FONTS.iter().map(|f| f.0.to_string()).collect()))
}

/// Family name for a `Style::font` index. Registered by name, so a
/// workbook font that isn't installed still keeps its slot and
/// round-trips back to xlsx.
pub fn font_name(i: u8) -> Option<String> {
    families().read().unwrap().get(i as usize).cloned()
}

/// Index of a registered family, or None when it isn't in the table.
pub fn font_index(name: &str) -> Option<u8> {
    let r = families().read().unwrap();
    u8::try_from(r.iter().position(|n| n == name)?).ok()
}

/// Find-or-append a family name; returns its `Style::font` index.
/// None only when the 255-entry table is full.
pub fn register_font_family(name: &str) -> Option<u8> {
    let mut w = families().write().unwrap();
    if let Some(i) = w.iter().position(|n| n == name) {
        return u8::try_from(i).ok();
    }
    if w.len() > u8::MAX as usize {
        return None;
    }
    w.push(name.to_string());
    u8::try_from(w.len() - 1).ok()
}

/// All registered family names in index order — for the picker.
pub fn font_list() -> Vec<String> {
    families().read().unwrap().clone()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

impl Style {
    /// Excel's layered style resolution: `self` wins field-by-field
    /// over the level below (`under`). Option fields take the outer
    /// layer's value when set. `bold`/`italic` are plain bools with no
    /// "unset" state, so they OR through the chain — a cell in a bold
    /// row can't become un-bold via its own record (Excel can express
    /// b="0"; our flat bool can't, documented divergence).
    pub fn layered_over(self, under: &Style) -> Style {
        Style {
            bold: self.bold || under.bold,
            italic: self.italic || under.italic,
            font: self.font.or(under.font),
            font_size: self.font_size.or(under.font_size),
            text_color: self.text_color.or(under.text_color),
            fill_color: self.fill_color.or(under.fill_color),
            align: self.align.or(under.align),
            num_fmt: self.num_fmt.or(under.num_fmt),
            borders: self.borders.or(under.borders),
        }
    }
}

impl Default for Style {
    fn default() -> Self {
        Style {
            bold: false,
            italic: false,
            font: None,
            font_size: None,
            text_color: None,
            fill_color: None,
            align: None,
            num_fmt: None,
            borders: None,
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
            (Value::Number(n), Some(NumFmt::Grouped(d))) => fmt_grouped(*n, d as usize),
            (Value::Number(n), Some(NumFmt::Currency(d, sym))) => {
                format!("{}{}", sym, fmt_grouped(*n, d as usize))
            }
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

/// Integer part grouped with `,` separators, sign preserved:
/// `1234.5, 2` → "1,234.50". Excel-style display commas, not locale.
pub(crate) fn fmt_grouped(n: f64, decimals: usize) -> String {
    let neg = n.is_sign_negative() && n != 0.0;
    let s = format!("{:.*}", decimals, n.abs());
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let mut g = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            g.push(',');
        }
        g.push(c);
    }
    if !frac.is_empty() {
        g.push('.');
        g.push_str(frac);
    }
    if neg { format!("-{g}") } else { g }
}

/// Number → Excel-ish display (integers whole, huge/tiny in E notation).
pub fn fmt_num(n: f64) -> String {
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
        // f64 accumulation leaves noise like 93.69999999999999; Excel
        // only displays 15 significant digits, so round to that and
        // drop the trailing zeros
        let sig_decimals = (14 - n.abs().log10().floor() as i32).clamp(0, 25) as usize;
        let s = format!("{:.*}", sig_decimals, n);
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s
        }
    }
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// Days in a calendar month (leap-aware); m is 1-12.
pub fn days_in_month(y: i64, m: i64) -> i64 {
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
