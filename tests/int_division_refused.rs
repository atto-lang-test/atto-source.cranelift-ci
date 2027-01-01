//! int / int gives a double (atto-spec decisions/2026-12-31-int-division.md). This
//! compiler has no double, so it must refuse the operator and never truncate.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use std::{fs, path::PathBuf, process::Command};

struct Workspace(PathBuf);

impl Workspace {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("atto-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn command(&self, verb: &str, source: &str) -> (bool, String, String) {
        let path = self.0.join("main.atto");
        fs::write(&path, source).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg(verb)
            .arg(&path)
            .output()
            .unwrap();
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
        (out.status.success(), text(&out.stdout), text(&out.stderr))
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn every_front_end_refuses_int_by_int() {
    let space = Workspace::new("int-division");
    for source in [
        // scalar
        "fnc main():int{return 7 / 2;}",
        "fnc main():int{return 4/2;}",
        "fnc main():int{return 1 / 0;}",
        // Truncating here would change the answer without a type error.
        "fnc main():int{if 5 > 9 / 2 { return 1; } return 0;}",
        // linked functions, also in code that never runs
        "pub fnc half(int a): int { return a / 2; } pub fnc main(): int { return half(84); }",
        "pub fnc main(): int { if false then return 1 / 2; fi return 42; }",
        // inside an Option, which another front end reads
        "pub fnc main(int n) -> int { val Option<int> x = n eq 0 ? None : Some(42 / n); return trap! x.unwrap() |> match<int> over on Ok(v): int -> v, on Err(): int -> 7, end; }",
        // units are declared, but these two values have none
        "define dimension Length; define unit Meter: Length; fnc main():int{return 7 / 2;}",
        // sized integers follow the same rule
        "type Narrow = i32 where self > 0; pub fnc main() -> int { val Narrow a = 42; val Narrow b = 2; return a / b; }",
        "type Narrow = i32 where self > 0; pub fnc main() -> int { val Narrow a = 42; return a / 2; }",
    ] {
        for verb in ["run", "ir", "check"] {
            let (ok, stdout, stderr) = space.command(verb, source);
            assert!(!ok && stdout.is_empty(), "{verb} {source}: {stdout}");
            assert!(
                stderr.contains("E_INT_DIVISION"),
                "{verb} {source}: {stderr}"
            );
            assert!(
                stderr.contains("Integer.div_trunc"),
                "{verb} {source}: {stderr}"
            );
        }
    }
}

#[test]
fn quantities_keep_their_own_division() {
    let space = Workspace::new("quantity-division");
    let units = "define dimension Length; define unit Meter: Length;";
    let source = format!("{units} fnc main():int{{return 84.<Meter> / 2.<Meter>;}}");
    let (ok, stdout, stderr) = space.command("run", &source);
    assert!(ok, "{stderr}");
    assert_eq!(stdout, "42");
}

#[test]
fn the_nominal_front_end_refuses_it_too() {
    let source = |value: &str| format!("pub fnc main(): int {{ let int n = 84; return {value}; }}");
    assert_eq!(
        nominal_guest::run(&source("Integer.div_trunc(n, 2)")),
        Some(42)
    );
    let error = nominal_guest::compile(&source("n / 2")).unwrap_err();
    assert!(error.contains("E_INT_DIVISION"), "{error}");
}
