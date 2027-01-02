//! `emit-coverage-nominal-object-v1` on programs with actors.
//! `fixtures/index-actors/*.expected` holds `key kind line:column hits` for
//! each site, as atto-source.rs maps and counts them. It never runs `on_start`
//! and `tear_down`, so their hits are those of the native runtime.
#![cfg(all(unix, target_pointer_width = "64"))]
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const FIXTURES: [&str; 3] = ["hooks", "members", "two-actors"];
/// Writes the counters when the program exits, also after a failure.
const DUMP: &str = r#"
#include <stdio.h>
#include <stdlib.h>
extern _Atomic long long atto_cov_counters_v1[];
__attribute__((destructor)) static void dump(void) {
    FILE *file = fopen(getenv("HITS"), "w");
    if (!file) abort();
    for (int i = 0; i < SITES; ++i) fprintf(file, "%lld\n", atto_cov_counters_v1[i]);
    fclose(file);
}
"#;

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn dir(name: &str, source: &str) -> Dir {
    let path = std::env::temp_dir().join(format!("atto-actcov-{name}-{}", std::process::id()));
    fs::create_dir(&path).expect("exclusive test directory");
    let path = path.canonicalize().unwrap();
    fs::write(path.join("p.atto"), source).unwrap();
    Dir(path)
}
fn fixture(name: &str, extension: &str) -> String {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/index-actors");
    fs::read_to_string(base.join(format!("{name}.{extension}"))).unwrap()
}
fn ok(out: Output) -> Vec<u8> {
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    out.stdout
}
fn compiler(dir: &Dir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .current_dir(&dir.0)
        .args(args)
        .output()
        .unwrap()
}
/// The plain object, the counted one, and `key kind line:column` of its sites.
fn objects(dir: &Dir) -> (Vec<u8>, Vec<u8>, Vec<String>) {
    let plain = ok(compiler(dir, &["emit-hosted-nominal-object-v1", "p.atto"]));
    let args = ["emit-coverage-nominal-object-v1", "p.atto", "p.atto", "m"];
    let counted = ok(compiler(dir, &args));
    let map = fs::read_to_string(dir.0.join("m")).unwrap();
    let field = |site: &str, name: &str| {
        let (_, rest) = site.split_once(&format!("\"{name}\":")).unwrap();
        let rest = rest.strip_prefix('"').unwrap_or(rest);
        rest[..rest.find(['"', ',', '}']).unwrap()].to_owned()
    };
    let (_, sites) = map.split_once("\"sites\":").unwrap();
    let sites = sites.split('{').skip(1).map(|site| {
        let [key, kind, line, column] =
            ["semantic_id", "kind", "line", "column"].map(|name| field(site, name));
        let key = key.strip_prefix("p.atto::").unwrap();
        format!("{key} {kind} {line}:{column}")
    });
    (plain, counted, sites.collect())
}
fn names(object: &[u8], symbol: &str) -> bool {
    object
        .windows(symbol.len())
        .any(|part| part == symbol.as_bytes())
}

#[test]
fn actor_programs_have_the_sites_of_the_reference_compiler() {
    for name in FIXTURES {
        let dir = dir(name, &fixture(name, "atto"));
        let (plain, counted, sites) = objects(&dir);
        let expected = fixture(name, "expected");
        let expected = expected.lines().map(|row| row.rsplit_once(' ').unwrap().0);
        assert_eq!(sites, expected.collect::<Vec<_>>(), "{name}");
        assert!(names(&counted, "atto_cov_counters_v1"), "{name}");
        assert!(!names(&plain, "atto_cov_counters_v1"), "{name}");
    }
}

/// Call counters know about functions only, and an actor member is none.
#[test]
fn call_counters_still_refuse_actors() {
    let dir = dir("calls", &fixture("members", "atto"));
    let args = ["emit-profile-nominal-object-v1", "p.atto", "p.atto", "m"];
    let out = compiler(&dir, &args);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && out.stdout.is_empty());
    assert!(error.contains("E_PROFILE_UNSUPPORTED"), "{error}");
    assert!(!dir.0.join("m").exists());
}

/// Runs an object on the native runtime of atto-source.llvm.
struct Guest<'a> {
    dir: &'a Dir,
    builder: String,
}
impl Guest<'_> {
    fn link(&self, name: &str, object: &[u8]) {
        let input = self.dir.0.join(format!("{name}.o"));
        fs::write(&input, object).unwrap();
        ok(Command::new("bash")
            .arg(&self.builder)
            .args([&input, &self.dir.0.join(name)])
            .env("ATTO_RUNTIME_OBJECTS", self.dir.0.join("runtime"))
            .output()
            .unwrap());
    }
    /// Status and output. Actors may interleave, so the lines are sorted.
    fn run(&self, name: &str, carriers: &str) -> (Option<i32>, Vec<String>) {
        let out = Command::new(self.dir.0.join(name).join("native-cli"))
            .args(["--carriers", carriers, "--"])
            .env("HITS", self.dir.0.join("hits"))
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let mut lines: Vec<_> = text.lines().map(String::from).collect();
        lines.sort_unstable();
        (out.status.code(), lines)
    }
}
/// `site hits` for each site, after the same run with and without counters.
fn counted(name: &str, source: &str, status: i32) -> Vec<String> {
    let builder = std::env::var("ATTO_NATIVE_BUILDER")
        .expect("ATTO_NATIVE_BUILDER: path of atto-source.llvm/scripts/build-native-source-cli.sh");
    let dir = dir(&format!("run-{name}"), source);
    let (plain, counted, sites) = objects(&dir);
    fs::write(dir.0.join("counted.o"), counted).unwrap();
    fs::write(dir.0.join("dump.c"), DUMP).unwrap();
    let tool = |tool: &str, args: &[&str]| {
        let out = Command::new(tool).current_dir(&dir.0).args(args).output();
        ok(out.unwrap());
    };
    let sites_flag = format!("-DSITES={}", sites.len());
    tool("cc", &["-c", &sites_flag, "dump.c", "-o", "dump.o"]);
    tool("ld", &["-r", "counted.o", "dump.o", "-o", "both.o"]);
    let guest = Guest { dir: &dir, builder };
    guest.link("plain", &plain);
    guest.link("counted", &fs::read(dir.0.join("both.o")).unwrap());
    let rows = ["1", "2", "4"].map(|carriers| {
        let expected = guest.run("plain", carriers);
        assert_eq!(expected.0, Some(status), "{name} on {carriers}");
        assert_eq!(guest.run("counted", carriers), expected, "{name}");
        let hits = fs::read_to_string(dir.0.join("hits")).unwrap();
        let rows = sites.iter().zip(hits.lines());
        rows.map(|(site, hits)| format!("{site} {hits}"))
            .collect::<Vec<_>>()
    });
    assert!(rows.iter().all(|other| *other == rows[0]), "{name}");
    let [rows, ..] = rows;
    rows
}

#[test]
#[ignore = "needs ATTO_NATIVE_BUILDER, the runtime linker of atto-source.llvm"]
fn actors_count_every_turn_on_the_native_runtime() {
    for name in FIXTURES {
        let rows = counted(name, &fixture(name, "atto"), 0);
        let expected = fixture(name, "expected");
        assert_eq!(rows, expected.lines().collect::<Vec<_>>(), "{name}");
    }
}

/// A supervisor restarts the actor until its budget is used up. The hits of the
/// failed turns stay.
#[test]
#[ignore = "needs ATTO_NATIVE_BUILDER, the runtime linker of atto-source.llvm"]
fn failed_turns_keep_their_hits() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mail-actors-v1");
    let source = fs::read_to_string(base.join("pass/restart-budget.atto")).unwrap();
    let rows = counted("restart", &source, 2);
    let hits = |key: &str| {
        let row = rows.iter().find(|row| row.split(' ').next() == Some(key));
        row.unwrap().rsplit_once(' ').unwrap().1.to_owned()
    };
    assert_eq!(hits("Bad.receive/1"), "4");
    assert_eq!(hits("Bad.receive/1/site/2"), "0");
    assert_eq!(hits("main/0"), "1");
}

/// The statements of a task count in the function that starts it, each time that
/// a task reaches them.
const TASKS: &str = "susp fnc twice(int n): int {
  return n * 2;
}
susp fnc both(int a, bool quick): int {
  val work = task<int> {
    val b = a + 1;
    if quick {
      return b;
    }
    return await twice(b);
  };
  return await work;
}
define class Ask as
  pub val int n;
end
define actor Worker as
  susp receive(ActorMail<Ask> mail): void {
    val n = mail.value.n;
    val part = task<int> {
      return await twice(n);
    };
    stdio.println(await part);
  }
end
pub susp fnc main(): int {
  val a = await both(1, true);
  val b = await both(2, false);
  task scope {
    do task<void> {
      stdio.println(7);
    };
  }
  val worker = await spawn Worker();
  worker.send(new Ask(a + b));
  return 0;
}
";

/// Without the statements of the other functions.
const COUNTED_TASKS: [&str; 14] = [
    "Worker.receive/1 function 18:8 1",
    "Worker.receive/1/site/0 region 19:5 1",
    "Worker.receive/1/site/1 region 20:5 1",
    "Worker.receive/1/site/2 region 21:7 1",
    "Worker.receive/1/site/3 region 23:5 1",
    "both/2 function 4:10 2",
    "both/2/coverage/6 branch 7:5 1",
    "both/2/g0 branch 7:8 1",
    "both/2/site/0 region 5:3 2",
    "both/2/site/1 region 6:5 2",
    "both/2/site/2 region 7:5 2",
    "both/2/site/3 region 8:7 1",
    "both/2/site/4 region 10:5 1",
    "both/2/site/5 region 12:3 2",
];
fn of_tasks(rows: &[String]) -> Vec<&str> {
    let rows = rows.iter().map(String::as_str);
    rows.filter(|row| row.starts_with("both/") || row.starts_with("Worker."))
        .collect()
}

#[test]
fn a_task_has_the_sites_of_its_function() {
    let dir = dir("tasks", TASKS);
    let (_, _, sites) = objects(&dir);
    let expected = COUNTED_TASKS.map(|row| row.rsplit_once(' ').unwrap().0);
    assert_eq!(of_tasks(&sites), expected);
}

#[test]
#[ignore = "needs ATTO_NATIVE_BUILDER, the runtime linker of atto-source.llvm"]
fn tasks_count_on_the_native_runtime() {
    let rows = counted("tasks", TASKS, 0);
    assert_eq!(of_tasks(&rows), COUNTED_TASKS);
}

/// A channel between a task and its function, and a `select`, whose arms have no
/// sites of their own.
const CHANNEL: &str = "susp fnc pass(int count): int {
  val line = Channel<int>.bounded(2);
  val writer = task<void> {
    for (let int i = 0; i < count; set i <- i + 1) {
      writech line, i;
    }
  };
  let int sum = 0;
  for (let int i = 0; i < count; set i <- i + 1) {
    val n = readch line;
    set sum <- sum + n;
  }
  await writer;
  writech line, 5;
  val last = await select<int> over
    when readch line: int n -> n + sum
  end;
  return last;
}
pub susp fnc main(): int { return await pass(4); }
";

#[test]
#[ignore = "needs ATTO_NATIVE_BUILDER, the runtime linker of atto-source.llvm"]
fn channels_count_on_the_native_runtime() {
    let rows = counted("channel", CHANNEL, 11);
    assert_eq!(
        rows,
        [
            "main/0 function 20:14 1",
            "main/0/site/0 region 20:28 1",
            "pass/1 function 1:10 1",
            "pass/1/site/0 region 2:3 1",
            "pass/1/site/1 region 3:3 1",
            "pass/1/site/10 region 11:5 4",
            "pass/1/site/11 region 9:34 4",
            "pass/1/site/12 region 13:3 1",
            "pass/1/site/13 region 14:3 1",
            "pass/1/site/14 region 15:3 1",
            "pass/1/site/15 region 18:3 1",
            "pass/1/site/2 region 4:5 1",
            "pass/1/site/3 region 4:10 1",
            "pass/1/site/4 region 5:7 4",
            "pass/1/site/5 region 4:36 4",
            "pass/1/site/6 region 8:3 1",
            "pass/1/site/7 region 9:3 1",
            "pass/1/site/8 region 9:8 1",
            "pass/1/site/9 region 10:5 4",
        ]
    );
}
