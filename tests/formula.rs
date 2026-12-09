use rustsheet::formula::{Expr, Ref, parse_formula};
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
        Expr::Cell(Ref::rel(CellRef { col: 1, row: 1 }))
    );
}

#[test]
fn parse_anchored_refs() {
    // $ before the column locks it, $ before the row locks it;
    // each axis is independent
    let cases = [
        ("$F$1", true, true),
        ("$F1", true, false),
        ("F$1", false, true),
        ("F1", false, false),
    ];
    for (src, acol, arow) in cases {
        match parse_formula(src).unwrap() {
            Expr::Cell(r) => {
                assert_eq!(r.cell, CellRef { col: 5, row: 0 }, "{src}");
                assert_eq!(r.abs_col, acol, "{src}");
                assert_eq!(r.abs_row, arow, "{src}");
                assert_eq!(r.to_string(), src);
            }
            _ => panic!("expected cell ref for {src}"),
        }
    }
    // anchored range endpoints
    match parse_formula("SUM($A$1:B3)").unwrap() {
        Expr::Func(_, args) => match &args[0] {
            Expr::Range(a, b) => {
                assert!(a.abs_col && a.abs_row);
                assert!(!b.abs_col && !b.abs_row);
            }
            _ => panic!("expected range"),
        },
        _ => panic!("expected func"),
    }
    // garbage after $ rejected
    assert!(parse_formula("$FOO").is_err());
}

#[test]
fn anchored_refs_stay_put_on_shift() {
    // copying $F$1/$H$1 one row down must not move the refs at all
    let e = parse_formula("$F$1/$H$1").unwrap();
    let s = e.shifted(0, 1);
    assert_eq!(s.to_source(), "($F$1/$H$1)");
    // mixed: $F1 row moves, F$1 col moves
    let e = parse_formula("$F1+F$1").unwrap();
    let s = e.shifted(1, 2);
    assert_eq!(s.to_source(), "($F3+G$1)");
    // round-trip through source
    assert_eq!(parse_formula(&s.to_source()).unwrap(), s);
}

#[test]
fn anchored_refs_move_on_structural_ops() {
    // insert/delete still moves anchored refs (Excel semantics —
    // $ only locks copy/fill, not grid changes)
    use rustsheet::formula::GridOp;
    let e = parse_formula("$A$2").unwrap();
    let a = e.adjusted(GridOp::InsertRow(0));
    assert_eq!(a.to_source(), "$A$3");
    let e = parse_formula("$B$1").unwrap();
    let a = e.adjusted(GridOp::DeleteCol(0));
    assert_eq!(a.to_source(), "$A$1");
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
fn sheet_range_repeated_qualifier() {
    // Excel repeats the sheet name on the right endpoint —
    // `2022!B367:2022!B372` must parse like `2022!B367:B372`
    let e = parse_formula("IF(2022!B367=;;AVERAGE(2022!B367:2022!B372;B3))").unwrap();
    let Expr::Func(_, args) = &e else {
        panic!("expected IF");
    };
    assert!(matches!(args[1], Expr::Empty)); // skipped `;` slot
    let Expr::Func(_, avg_args) = &args[2] else {
        panic!("expected AVERAGE");
    };
    assert!(matches!(avg_args[0], Expr::SheetRange(..)));
    assert!(matches!(avg_args[1], Expr::Cell(_)));
    // and on its own, without the function wrapper
    assert!(matches!(
        parse_formula("2022!B367:2022!B372").unwrap(),
        Expr::SheetRange(..)
    ));
}

#[test]
fn parse_postfix_percent() {
    // `3%` is `(3/100)` — percent binds inside unary, after its operand
    match parse_formula("C2*D2*3%").unwrap() {
        Expr::Mul(_, b) => match *b {
            Expr::Div(_, d) => assert_eq!(*d, Expr::Num(100.0)),
            _ => panic!("expected div-by-100"),
        },
        _ => panic!("expected mul"),
    }
    // standalone + negated operand keep working
    assert!(parse_formula("50%").is_ok());
    assert!(parse_formula("-50%").is_ok());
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
                Expr::Range(
                    Ref::rel(CellRef { col: 0, row: 0 }),
                    Ref::rel(CellRef { col: 1, row: 2 })
                )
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

#[test]
fn sheet_refs() {
    match parse_formula("Sheet2!A1").unwrap() {
        Expr::SheetCell(n, _) => assert_eq!(n, "Sheet2"),
        _ => panic!(),
    }
    match parse_formula("'My Data'!A1:B2").unwrap() {
        Expr::SheetRange(n, ..) => assert_eq!(n, "My Data"),
        _ => panic!(),
    }
    // digit-leading sheet name — 2023!B367 not a number
    match parse_formula("2023!B367").unwrap() {
        Expr::SheetCell(n, r) => {
            assert_eq!(n, "2023");
            assert_eq!(r.cell, CellRef { col: 1, row: 366 });
        }
        _ => panic!(),
    }
    // case preserved; quoting survives the round trip
    assert_eq!(parse_formula("Sheet2!A1").unwrap().to_source(), "Sheet2!A1");
    assert_eq!(
        parse_formula("'My Data'!A1").unwrap().to_source(),
        "'My Data'!A1"
    );
    // retarget: rename follows case-insensitively, delete → #REF!
    let e = parse_formula("Sheet2!A1+1").unwrap();
    assert_eq!(
        e.retarget_sheet("SHEET2", Some("Data")).to_source(),
        "(Data!A1+1)"
    );
    assert_eq!(e.retarget_sheet("Sheet2", None).to_source(), "(#REF!+1)");
}

#[test]
fn escaped_string_quotes_decode_and_serialize_losslessly() {
    for text in [
        "",
        "\"",
        "\"\"",
        "abc\"",
        "\"abc",
        "a \"quoted\" value",
        "Поставка & QUERY(A:D)",
    ] {
        let source = format!("\"{}\"", text.replace('"', "\"\""));
        let expr = parse_formula(&source).unwrap();
        assert_eq!(expr, Expr::Str(text.into()));
        assert_eq!(expr.to_source(), source);
        assert_eq!(parse_formula(&expr.to_source()).unwrap(), expr);
    }
    let expr =
        parse_formula(r#"IFERROR(__xludf.DUMMYFUNCTION("IF(B2<>"""";""Поставка"")");A1)"#).unwrap();
    let shifted = expr.shifted(1, 1);
    assert_eq!(parse_formula(&shifted.to_source()).unwrap(), shifted);
    assert_eq!(shifted.refs(), vec![CellRef { col: 1, row: 1 }]);
}

#[test]
fn escaped_quotes_still_require_a_closing_string_delimiter() {
    for source in ["\"", "\"unterminated", "\"a\"\"", "\"\"\""] {
        assert!(parse_formula(source).is_err(), "{source}");
    }
}

#[test]
fn whole_column_ranges_parse_serialize_and_preserve_anchors_on_copy() {
    for source in ["$A:$A", "A:D", "$A:D", "Data!$A:$D", "'Поставка'!A:D"] {
        let expr = parse_formula(source).unwrap();
        assert!(matches!(expr, Expr::ColumnRange(..)));
        assert_eq!(expr.to_source(), source);
        assert!(expr.refs().is_empty());
        assert_eq!(parse_formula(&expr.to_source()).unwrap(), expr);
    }
    assert_eq!(parse_formula("A : A").unwrap().to_source(), "A:A");
    let expr = parse_formula("SUM($A:D)").unwrap();
    assert_eq!(expr.shifted(2, 99).to_source(), "SUM($A:F)");
    assert_eq!(
        expr.adjusted(rustsheet::formula::GridOp::InsertRow(0)),
        expr
    );
    assert_eq!(
        expr.adjusted(rustsheet::formula::GridOp::InsertCol(0))
            .to_source(),
        "SUM($B:E)"
    );
    assert_eq!(
        parse_formula("A:A")
            .unwrap()
            .adjusted(rustsheet::formula::GridOp::DeleteCol(0)),
        Expr::ErrRef
    );
    assert_eq!(
        parse_formula("Data!$A:$A")
            .unwrap()
            .retarget_sheet("Data", Some("New"))
            .to_source(),
        "New!$A:$A"
    );
    for source in ["$A", "A:", "A:A1", "A1:A", "$A$:$A"] {
        assert!(parse_formula(source).is_err(), "{source}");
    }
}

#[test]
fn concat_parses_with_excel_precedence_associativity_and_round_trips() {
    let expr = parse_formula("A1&B1+C1").unwrap();
    assert!(matches!(&expr, Expr::Concat(_, right) if matches!(right.as_ref(), Expr::Add(..))));
    assert_eq!(expr.to_source(), "(A1&(B1+C1))");
    let cmp = parse_formula("A1&B1=C1").unwrap();
    assert!(matches!(&cmp, Expr::Cmp(_, left, _) if matches!(left.as_ref(), Expr::Concat(..))));
    let chain = parse_formula(r#""a"&"b"&"c""#).unwrap();
    assert!(matches!(&chain, Expr::Concat(left, _) if matches!(left.as_ref(), Expr::Concat(..))));
    for source in [
        "A1&B1+C1",
        "A1&B1=C1",
        r#""a&b"&"c""#,
        r#"A1&"quote ""here""""#,
    ] {
        let expr = parse_formula(source).unwrap();
        assert_eq!(parse_formula(&expr.to_source()).unwrap(), expr);
    }
    for source in ["&A1", "A1&", "A1&&B1"] {
        assert!(parse_formula(source).is_err(), "{source}");
    }
}

#[test]
fn concat_reference_traversals_cover_copy_structure_and_sheet_rename() {
    let expr = parse_formula("$A1&B$2").unwrap();
    assert_eq!(
        expr.refs(),
        vec!["A1".parse().unwrap(), "B2".parse().unwrap()]
    );
    assert_eq!(expr.shifted(1, 1).to_source(), "($A2&C$2)");
    assert_eq!(
        expr.adjusted(rustsheet::formula::GridOp::InsertRow(0))
            .to_source(),
        "($A2&B$3)"
    );
    assert_eq!(
        expr.adjusted(rustsheet::formula::GridOp::DeleteCol(0))
            .to_source(),
        "(#REF!&A$2)"
    );
    assert!(expr.shifted(0, -1).has_shift_error());
    let external = parse_formula("Data!A1&B2").unwrap();
    assert_eq!(
        external.retarget_sheet("Data", Some("New")).to_source(),
        "(New!A1&B2)"
    );
    assert_eq!(
        external.retarget_sheet("Data", None).to_source(),
        "(#REF!&B2)"
    );
}
