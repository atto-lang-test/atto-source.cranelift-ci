//! Lambdas that set a variable from outside. The variable moves into the lambda and
//! keeps its value between calls (atto-spec, decision of 2027-01-01 on objects in
//! lambdas, rule 2). The first line of each fixture says what to expect.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};
use std::{fs, path::PathBuf};

fn fixtures(kind: &str) -> Vec<(PathBuf, String, String)> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/lambda-variables-v1")
        .join(kind);
    let mut found = fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let source = fs::read_to_string(&path).unwrap();
            let expected = source.lines().next().unwrap();
            let expected = expected.strip_prefix("// ").unwrap().to_owned();
            (path, expected, source)
        })
        .collect::<Vec<_>>();
    found.sort();
    assert!(!found.is_empty());
    found
}

/// A program that waits needs the scheduler, which is in the LLVM repository, so
/// this test only compiles it.
#[test]
fn a_lambda_keeps_what_it_set_until_the_next_call() {
    for (path, expected, source) in fixtures("pass") {
        if source.contains("susp fnc main") {
            if let Err(error) = compile(&source) {
                panic!("{}: {error}", path.display());
            }
        } else {
            let answer = expected.strip_prefix("exit ").unwrap().parse().ok();
            assert_eq!(run(&source), answer, "{}", path.display());
        }
    }
}

#[test]
fn a_refused_program_says_why() {
    for (path, reason, source) in fixtures("reject") {
        let error = compile(&source).expect_err(&path.display().to_string());
        assert!(error.contains(&reason), "{}: {error}", path.display());
    }
}
