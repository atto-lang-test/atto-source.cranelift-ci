//! Type aliases, tuple values and taking a tuple apart in nominal programs.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

const MAIN: &str = "pub fnc main(): int { return 1; }";

#[test]
fn an_alias_is_a_second_name_for_a_type() {
    let source = "
        type Row = Array<Number>;
        type Number = int;
        define type Place as Point;
        define class Point as pub val Number x; end
        define class Box<T> as pub val T value; end
        fnc first(Row row): Number { return row[0]; }
        fnc hold<T>(T value): Box<T> { return new Box<T>(value); }
        pub fnc main(): int {
          val Row row = [40, 2];
          val Box<int> held = hold<Number>(1);
          val Point p = new Place(held.value);
          val (Number, Number) pair = (row[1], 0);
          return first(row) + p.x + pair[0];
        }";
    assert_eq!(run(source), Some(43));
}

#[test]
fn a_wrong_alias_is_refused() {
    for (alias, text) in [
        ("type A = B; type B = A;", "refers to itself"),
        ("type A = Array<A>;", "refers to itself"),
        ("type A = int; type A = bool;", "E_DUPLICATE"),
        ("type int = bool;", "E_DUPLICATE"),
        ("type Option = bool;", "E_DUPLICATE"),
        (
            "define class A as pub val int x; end type A = int;",
            "E_DUPLICATE",
        ),
        ("type P<T> = T;", "E_GENERIC"),
        (
            "type A = int; fnc f(A<int> a): int { return 1; }",
            "E_GENERIC",
        ),
        ("type A = int where self > 0;", "expected ;"),
        (
            "type A = int; fnc f(A a): int { return a; } fnc g(): int { return f(true); }",
            "type",
        ),
    ] {
        let refusal = compile(&format!("{alias} {MAIN}")).expect_err(alias);
        assert!(refusal.contains(text), "{alias}\n{refusal}");
    }
}

#[test]
fn a_tuple_literal_is_a_value_and_can_be_taken_apart() {
    let source = "
        fnc order(int a, int b): (int, int) { if a < b do return (a, b); fi return (b, a); }
        fnc names(): (String, String, String) { return (\"a\", \"bb\", \"ccc\"); }
        pub fnc main(): int {
          let (low, high) = order(9, 4);
          low = low * 10;
          val (x, y, z) = names();
          const (p, q) = (true, false);
          if !p || q do return 0; fi
          val pair = (1, 2);
          return low + high + x.length + y.length * z.length + pair[1];
        }";
    assert_eq!(run(source), Some(40 + 9 + 1 + 6 + 2));
    for body in [
        "val (a, b) = (1, 2, 3); return a;",
        "val (a, a) = (1, 2); return a;",
        "val (a, b) = 3; return a;",
        "val (a, b) = (1, 2); a = 3; return a;",
        "val (a, b) = (1, true); return a;",
    ] {
        let source = format!("pub fnc main(): int {{ {body} }}");
        assert!(compile(&source).is_err(), "{body}");
    }
}
