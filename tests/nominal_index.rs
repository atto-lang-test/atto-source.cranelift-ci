//! `--index-nominal-facts-v1`: atto-index facts-v1 of a nominal source. The
//! `.index` files hold what atto-source.rs exports for the same source, without
//! the fields that this backend words differently or does not export.
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn dir(name: &str, source: &str) -> Dir {
    let path = std::env::temp_dir().join(format!("atto-nomix-{name}-{}", std::process::id()));
    fs::create_dir(&path).expect("exclusive test directory");
    fs::write(path.join("p.atto"), source).unwrap();
    Dir(path)
}
fn compiler(dir: &Dir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .current_dir(&dir.0)
        .args(args)
        .output()
        .unwrap()
}
fn facts(name: &str, source: &str) -> Vec<String> {
    let dir = dir(name, source);
    let out = compiler(&dir, &["--index-nominal-facts-v1", "p.atto", "p.atto"]);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{name}: {error}");
    let text = String::from_utf8(out.stdout).unwrap();
    text.lines().map(String::from).collect()
}
fn of_kind<'a>(facts: &'a [String], kind: &str) -> Vec<&'a String> {
    let start = format!("{{\"kind\":\"{kind}\"");
    facts.iter().filter(|row| row.starts_with(&start)).collect()
}
/// A record without the text and reads of a guard, and without the gaps.
fn shared(row: &str) -> String {
    if let Some((row, _)) = row.split_once(",\"coverage\":") {
        return format!("{row}}}");
    }
    match (row.find(",\"text\":"), row.rfind(",\"negates\":")) {
        (Some(from), Some(to)) => format!("{}{}", &row[..from], &row[to..]),
        _ => row.into(),
    }
}

#[test]
fn functions_guards_and_sites_are_those_of_the_reference_compiler() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/coverage-nominal");
    let mut compared = 0;
    for entry in fs::read_dir(&base).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "atto") {
            continue;
        }
        let name = path.file_stem().unwrap().to_str().unwrap();
        let facts = facts(name, &fs::read_to_string(&path).unwrap());
        assert!(
            facts[0].contains(r#""outcome":"accepted","diagnostic":null,"precision":"start-pos""#)
        );
        let mut rows: Vec<_> = facts[1..].iter().map(|row| shared(row)).collect();
        rows.sort_unstable();
        let expected = fs::read_to_string(path.with_extension("index")).unwrap();
        assert_eq!(rows.join("\n") + "\n", expected, "{name}");
        compared += 1;
    }
    assert_eq!(compared, 12);
}

/// A `for ... of` loop takes a guard number (atto.tool-hooks.v1), and coverage
/// counts the same keys that the index names.
#[test]
fn index_and_coverage_agree_on_a_loop_over_an_array() {
    let source = "fnc sum(Array<int> xs, int lim): int {
  let int s = 0;
  for (const x of xs) {
    if x > lim { s = s + x; }
  }
  if s > 3 { return s; }
  return 0;
}
pub fnc main(): int { val Array<int> a = [1, 2, 3]; return sum(a, 1); }
";
    let facts = facts("for-of", source);
    let guards = of_kind(&facts, "guard");
    let expected = [
        r#""sum/2/g0","fn":"sum/2","parent":null,"form":"for-in","arm":0,"line":3,"col":3,"text":"xs""#,
        r#""sum/2/g1","fn":"sum/2","parent":"sum/2/g0","form":"if","arm":0,"line":4,"col":10,"text":"x > lim""#,
        r#""sum/2/g2","fn":"sum/2","parent":null,"form":"if","arm":0,"line":6,"col":8,"text":"s > 3""#,
    ];
    assert_eq!(guards.len(), expected.len());
    for (guard, expected) in guards.iter().zip(expected) {
        assert!(guard.contains(expected), "{guard}");
    }
    let dir = dir("for-of-map", source);
    let args = ["emit-coverage-nominal-object-v1", "p.atto", "p.atto", "m"];
    let out = compiler(&dir, &args);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    let map = fs::read_to_string(dir.0.join("m")).unwrap();
    assert!(map.contains("::sum/2/g1\"") && map.contains("::sum/2/g2\""));
    assert!(!map.contains("::sum/2/g0\""), "a loop has no arms");
    for site in of_kind(&facts, "site") {
        let key = site.split('"').nth(7).unwrap();
        assert!(map.contains(&format!("\"p.atto::{key}\"")), "{key}");
    }
}

#[test]
fn guard_text_is_the_written_condition() {
    let source = "fnc f(string s, int n): int {
  if s == \"a\\\"\u{e9}\" { return 1; }
  unless n > 1 { return 2; }
  while n < 0 do return 3; done
  for (let int i = 0; i < n; i++) do return i; done
  if n == 2 do return 4; elif n == 3 do return 5; else return 6; fi
}
pub fnc main(): int { return f(\"b\", 2); }
";
    let facts = facts("text", source);
    let texts: Vec<_> = of_kind(&facts, "guard")
        .into_iter()
        .map(|row| {
            let from = row.find("\"text\":").unwrap() + 7;
            &row[from..row.find(",\"reads\":").unwrap()]
        })
        .collect();
    let expected = [
        "\"s == \\\"a\\\\\\\"\u{e9}\\\"\"",
        "\"unless n > 1\"",
        "\"n < 0\"",
        "\"(let int i = 0; i < n; i++)\"",
        "\"n == 2\"",
        "\"n == 3\"",
        "\"else\"",
    ];
    assert_eq!(texts, expected);
}

#[test]
fn every_function_says_what_is_missing() {
    let source = "fnc plain(): int { return 1; }
fnc pick(Option<int> o): int {
  match o over
    on Some(v) -> { return v; }
    on None -> { return 0; }
  end
}
pub fnc main(): int { return plain() + pick(None); }
";
    let facts = facts("gaps", source);
    let gaps: Vec<_> = of_kind(&facts, "function")
        .into_iter()
        .map(|row| row.split_once("\"coverage\":").unwrap().1)
        .collect();
    let always = r#""calls-not-exported","locals-and-references-not-exported""#;
    let plain = format!(r#""partial","gaps":[{always}],"rejected":null}}"#);
    let matched = format!(
        r#""partial","gaps":[{always},"guard-reads-not-exported","match arms are guarded by the subject only"],"rejected":null}}"#
    );
    assert_eq!(gaps, [plain.as_str(), matched.as_str(), plain.as_str()]);
}

#[test]
fn unsupported_and_wrong_programs_give_no_facts() {
    for (name, source, expected) in [
        (
            "try",
            "fnc f(int a): int { try { return a; } catch (e) { return 7; } }
pub fnc main(): int { return 0; }",
            "E_INDEX_UNSUPPORTED",
        ),
        (
            "wrong",
            "pub fnc main(): int { return true; }",
            "E_NOMINAL_SOURCE",
        ),
    ] {
        let dir = dir(name, source);
        let out = compiler(&dir, &["--index-nominal-facts-v1", "p.atto", "p.atto"]);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && out.stdout.is_empty(), "{name}");
        assert!(error.contains(expected), "{name}: {error}");
        assert!(!error.contains("E_COVERAGE"), "{name}: {error}");
    }
}
