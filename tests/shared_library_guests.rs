//! Shared library sources with a test program, compiled by the nominal front
//! end to a native object, linked and run. Each program returns 42 when every
//! case in it passes.
#[path = "support/nominal_guest.rs"]
mod guest;

#[test]
fn random_u32_map() {
    let source = include_str!("fixtures/random-u32-map-guest-v1.atto");
    assert_eq!(guest::run(source), Some(42));
}

#[test]
fn philox_word_at() {
    let source = include_str!("fixtures/philox-word-at-v1.atto");
    assert_eq!(guest::run(source), Some(42));
}

#[test]
fn time_index() {
    let source = concat!(
        include_str!("fixtures/time-index-guest-v1/kernels.atto"),
        include_str!("fixtures/time-index-guest-v1/main-suffix.atto")
    );
    assert_eq!(guest::run(source), Some(42));
}

#[test]
fn then_opens_the_same_block_as_do() {
    for (value, expected) in [(1, 10), (2, 20), (3, 30)] {
        for (open, next) in [("then", "then"), ("do", "do"), ("then", "do")] {
            let source = format!(
                "fnc pick(int n): int {{\n\
                 if n == 1 {open} return 10;\n\
                 elif n == 2 {next} return 20;\n\
                 else return 30;\nfi\n}}\n\
                 pub fnc main(): int {{ return pick({value}); }}\n"
            );
            assert_eq!(guest::run(&source), Some(expected), "{source}");
        }
    }
    for body in [
        "if true then return 1; }",
        "if true then { return 1; }",
        "if true then return 1; end",
        "then return 1; fi",
    ] {
        let source = format!("pub fnc main(): int {{ {body} return 0; }}\n");
        assert!(guest::compile(&source).is_err(), "{source}");
    }
}

#[test]
fn returned_match_with_block_arms() {
    let program = |arms: &str| {
        format!(
            "fnc read(Option<int> v): int {{ return match v over {arms} end; }}\n\
             pub fnc main(): int {{ return read(Some(40)) + read(None); }}\n"
        )
    };
    let blocks = "on Some(x) -> { val int y = x + 1; return y; } on None -> { return 1; }";
    assert_eq!(guest::run(&program(blocks)), Some(42));
    let values = "on Some(x) -> x + 1, on None -> 1";
    assert_eq!(guest::run(&program(values)), Some(42));
    for arms in [
        "on Some(x) -> { val int y = x; } on None -> { return 1; }",
        "on Some(x) -> { return x; } on None -> { }",
        "on Some(x) -> { return; } on None -> { return 1; }",
        "on Some(x) -> { return x; } on None -> 1",
        "on Some(x) -> x, on None -> { return 1; }",
        "on Some(x) -> { return x; }",
    ] {
        assert!(guest::compile(&program(arms)).is_err(), "{arms}");
    }
}

#[test]
fn the_smallest_int_can_be_written() {
    for (value, expected) in [
        ("-9223372036854775808", Some(i64::MIN)),
        ("-9_223_372_036_854_775_808", Some(i64::MIN)),
        ("-9223372036854775808 + 1", Some(i64::MIN + 1)),
        ("0 - 9223372036854775807", Some(-i64::MAX)),
        ("-9223372036854775808 - 1", None),
    ] {
        let source = format!("pub fnc main(): int {{ return {value}; }}\n");
        assert_eq!(guest::run(&source), expected, "{value}");
    }
    for value in [
        "9223372036854775808",
        "0 - 9223372036854775808",
        "-(9223372036854775808)",
        "-9223372036854775809",
    ] {
        let source = format!("pub fnc main(): int {{ return {value}; }}\n");
        assert!(guest::compile(&source).is_err(), "{value}");
    }
}
