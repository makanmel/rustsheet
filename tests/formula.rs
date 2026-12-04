use rustsheet::formula::{Expr, parse_formula};
use rustsheet::model::CellRef;

#[test]
fn parse_literals() {
    assert_eq!(parse_formula("42").unwrap(), Expr::Num(42.0));
    assert_eq!(
        parse_formula("-3.5").unwrap(),
        Expr::Neg(Box::new(Expr::Num(3.5)))
    );
    assert_eq!(parse_formula("TRUE").unwrap(), Expr::Bool(true));
    assert_eq!(parse_formula("false").unwrap(), Expr::Bool(false));
    assert_eq!(parse_formula("\"hi\"").unwrap(), Expr::Str("hi".into()));
}

#[test]
fn parse_cell_ref() {
    assert_eq!(
        parse_formula("B2").unwrap(),
        Expr::Cell(CellRef { col: 1, row: 1 })
    );
}

#[test]
fn parse_arithmetic_precedence() {
    // 1+2*3 => Add(1, Mul(2,3))
    let e = parse_formula("1+2*3").unwrap();
    assert_eq!(
        e,
        Expr::Add(
            Box::new(Expr::Num(1.0)),
            Box::new(Expr::Mul(
                Box::new(Expr::Num(2.0)),
                Box::new(Expr::Num(3.0))
            ))
        )
    );
    // (1+2)*3
    let e = parse_formula("(1+2)*3").unwrap();
    assert_eq!(
        e,
        Expr::Mul(
            Box::new(Expr::Add(
                Box::new(Expr::Num(1.0)),
                Box::new(Expr::Num(2.0))
            )),
            Box::new(Expr::Num(3.0))
        )
    );
}

#[test]
fn parse_comparison() {
    let e = parse_formula("A1>=5").unwrap();
    match e {
        Expr::Cmp(op, _, _) => assert_eq!(op, rustsheet::formula::CmpOp::Ge),
        _ => panic!("expected comparison"),
    }
}

#[test]
fn parse_date_literal() {
    match parse_formula("2026-12-03").unwrap() {
        Expr::DateLit(days) => {
            // must equal model conversion
            let v = rustsheet::model::Value::date_from_ymd(2026, 12, 3).unwrap();
            match v {
                rustsheet::model::Value::Date(d) => assert_eq!(d, days),
                _ => panic!(),
            }
        }
        _ => panic!("expected date literal"),
    }
}

#[test]
fn parse_function_with_range_and_args() {
    let e = parse_formula("SUM(A1:B3;2)").unwrap();
    match e {
        Expr::Func(name, args) => {
            assert_eq!(name, "SUM");
            assert_eq!(args.len(), 2);
            assert_eq!(
                args[0],
                Expr::Range(CellRef { col: 0, row: 0 }, CellRef { col: 1, row: 2 })
            );
        }
        _ => panic!("expected func"),
    }
    // lowercase names normalized to uppercase
    match parse_formula("avg(a1)").unwrap() {
        Expr::Func(name, _) => assert_eq!(name, "AVG"),
        _ => panic!(),
    }
}

#[test]
fn parse_errors() {
    assert!(parse_formula("").is_err());
    assert!(parse_formula("1+").is_err());
    assert!(parse_formula("(1").is_err());
    assert!(parse_formula("SUM(").is_err());
    assert!(parse_formula("@").is_err());
}

#[test]
#[test]
fn shift_and_serialize() {
    // refs shift by offset; serialization reparses to an equal AST
    let e = parse_formula("A1+B2*SUM(C1:D4)").unwrap();
    let s = e.shifted(2, 3);
    let src = s.to_source();
    let reparsed = parse_formula(&src).unwrap();
    assert_eq!(reparsed, s);
    // A1→C4, B2→D5, C1:D4→E4:F7
    assert!(src.contains('C'));
    assert!(src.contains('E'));
    let refs = reparsed.refs();
    assert!(refs.contains(&CellRef { col: 2, row: 3 }));
    assert!(refs.contains(&CellRef { col: 3, row: 4 }));
}

#[test]
fn shift_underflow_is_error() {
    let e = parse_formula("A1*2").unwrap();
    let s = e.shifted(0, -5);
    assert!(s.has_shift_error());
    assert!(s.to_source().contains("#REF!"));
}

#[test]
fn expr_refs_extraction() {
    let e = parse_formula("A1+B2*SUM(C1:D4)").unwrap();
    let mut refs = e.refs();
    refs.sort();
    assert_eq!(
        refs,
        vec![
            CellRef { col: 0, row: 0 },
            CellRef { col: 1, row: 1 },
            CellRef { col: 2, row: 0 },
            CellRef { col: 2, row: 1 },
            CellRef { col: 2, row: 2 },
            CellRef { col: 2, row: 3 },
            CellRef { col: 3, row: 0 },
            CellRef { col: 3, row: 1 },
            CellRef { col: 3, row: 2 },
            CellRef { col: 3, row: 3 },
        ]
    );
}
