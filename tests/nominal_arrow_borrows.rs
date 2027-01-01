//! `a <- b` borrows an object and `a <- take! b` moves it (atto-spec,
//! `decisions/2026-12-31-arrow-borrows.md`). The `contract-` programs are those
//! of `contracts/arrow-borrow-v1.json` in atto-platform-conformance. The first
//! line of each program is its result, or a part of the error.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};
use std::{fs, path::PathBuf, thread};

fn programs(kind: &str) -> Vec<(String, String, String)> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/arrow-borrow-v1")
        .join(kind);
    let mut found = fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let source = fs::read_to_string(&path).unwrap();
            let expected = source.lines().next().unwrap();
            let expected = expected.strip_prefix("// ").unwrap().to_owned();
            (path.display().to_string(), expected, source)
        })
        .collect::<Vec<_>>();
    found.sort();
    assert!(!found.is_empty());
    found
}

#[test]
fn a_local_lends_moves_and_is_set_again() {
    // Every program is linked with a C host, so run several at a time.
    let programs = programs("pass");
    let threads = thread::available_parallelism().map_or(1, |count| count.get().min(8));
    thread::scope(|scope| {
        for part in programs.chunks(programs.len().div_ceil(threads)) {
            scope.spawn(move || {
                for (path, expected, source) in part {
                    assert_eq!(run(source), Some(expected.parse().unwrap()), "{path}");
                }
            });
        }
    });
}

#[test]
fn an_unproved_loan_or_an_unmarked_move_is_an_error() {
    for (path, expected, source) in programs("reject") {
        let error = compile(&source).expect_err(&path);
        assert!(error.contains(&expected), "{path}: {error}");
    }
}
