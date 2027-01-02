//! What a program made before it waits for a line is still there afterwards.
#![cfg(all(unix, target_pointer_width = "64"))]
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
};

const BOX: &str = "
define class Box as
  let mut Array<int> items;
  constructor(rebind Array<int> items) { self.items = take! items; }
  pub size(): int { return self.items.size; }
  pub note(int item): void { self.items.add(item); }
  // One longer, up to ten.
  pub more(): Box {
    let mut Array<int> out = new Array<int>();
    for (let int i = 0; i < self.items.size; set i <- i + 1) { out.add(self.items.get(i)); }
    if self.items.size < 10 do out.add(self.items.size); fi
    return new Box(take! out);
  }
end
fnc start(): Box {
  let mut Array<int> out = new Array<int>();
  out.add(1);
  return new Box(take! out);
}
";
/// The lines of `main` between two reads, and what it prints.
const BETWEEN: [(&str, &str, &str, &str); 3] = [
    (
        "text",
        "val String kept = \"a\" + to_string(7);",
        "kept",
        "a7",
    ),
    (
        "array",
        "let mut Array<int> kept = new Array<int>(); kept.add(5); kept.add(6);",
        "to_string(kept.size + kept.get(1))",
        "8",
    ),
    (
        "object",
        "val Box kept = start().more();",
        "to_string(kept.size())",
        "2",
    ),
];
/// Reads to the end of the input and counts. The second part runs for each line.
const LOOP: &str = "pub susp fnc main(): int {
  BEFORE
  let int count = 0;
  loop {
    val next = readch stdio.in;
    if next.is_err() do return 2; fi
    val line = next.unwrap();
    if line.is_none() do break; fi
    set count <- count + 1;
    EACH
  }
  stdio.println(AFTER);
  return 42;
}
";

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn ok(out: &Output) {
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
}
/// What the program prints for this input. It has to end with 42.
fn run(dir: &Dir, builder: &str, name: &str, source: &str, input: &str) -> String {
    let at = dir.0.join(name);
    fs::create_dir(&at).unwrap();
    let (file, object) = (at.join("p.atto"), at.join("p.o"));
    fs::write(&file, format!("{BOX}{source}")).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("emit-hosted-nominal-object-v1")
        .arg(&file)
        .output()
        .unwrap();
    ok(&out);
    fs::write(&object, out.stdout).unwrap();
    ok(&Command::new("bash")
        .arg(builder)
        .args([&object, &at])
        .env("ATTO_RUNTIME_OBJECTS", dir.0.join("runtime"))
        .output()
        .unwrap());
    let mut child = Command::new(at.join("native-cli"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A program that ends early closes its input; its status says so below.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let out = child.wait_with_output().unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(42), "{name}: {error}");
    String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
}

#[test]
#[ignore = "needs ATTO_NATIVE_BUILDER, the runtime linker of atto-source.llvm"]
fn values_outlive_the_next_read() {
    let builder = std::env::var("ATTO_NATIVE_BUILDER")
        .expect("ATTO_NATIVE_BUILDER: path of atto-source.llvm/scripts/build-native-source-cli.sh");
    let path = std::env::temp_dir().join(format!("atto-reads-{}", std::process::id()));
    fs::create_dir(&path).expect("exclusive test directory");
    let dir = Dir(path.canonicalize().unwrap());
    for (name, made, shown, expected) in BETWEEN {
        let source = format!(
            "pub susp fnc main(): int {{
  val one = readch stdio.in;
  {made}
  val two = readch stdio.in;
  stdio.println({shown});
  return 42;
}}\n"
        );
        assert_eq!(
            run(&dir, &builder, name, &source, "x\ny\n"),
            expected,
            "{name}"
        );
    }
    // More lines than a table has places, so what a round made has to be freed.
    let long: String = (0..70_000).map(|at| format!("line {at}\n")).collect();
    for (name, before, each, after, expected) in [
        (
            "counts",
            "",
            "val String more = line.unwrap() + \"!\";",
            "to_string(count)",
            "70000",
        ),
        (
            "keeps-text",
            "let String last = \"none\";",
            "set last <- line.unwrap() + \"!\";",
            "last + to_string(count)",
            "line 69999!70000",
        ),
        (
            "makes-arrays",
            "",
            "val parts = line.unwrap().split_literal(\" \"); set count <- count + parts.size - 2;",
            "to_string(count)",
            "70000",
        ),
        (
            "fills-an-array",
            "let mut Array<int> sizes = new Array<int>();",
            "val parts = line.unwrap().split_literal(\" \"); sizes.add(parts.get(1).length);",
            "to_string(sizes.size + sizes.get(69999))",
            "70005",
        ),
        (
            "fills-an-object",
            "let mut Box kept = start();",
            "val String more = line.unwrap() + \"!\"; kept.note(more.length);",
            "to_string(kept.size())",
            "70001",
        ),
    ] {
        let source = LOOP
            .replace("BEFORE", before)
            .replace("EACH", each)
            .replace("AFTER", after);
        assert_eq!(
            run(&dir, &builder, name, &source, &long),
            expected,
            "{name}"
        );
    }
    let source = LOOP
        .replace("BEFORE", "let Box kept = start();")
        .replace("EACH", "set kept <- kept.more();")
        .replace("AFTER", "to_string(kept.size() + count)");
    assert_eq!(
        run(&dir, &builder, "keeps-object", &source, "1\n2\n3\n"),
        "7"
    );
    // The same with a select, and in a loop inside another one.
    for (name, wait) in [
        (
            "selects",
            "val bool more = await select<bool> over when readch stdio.in: next -> next.unwrap().is_some() end",
        ),
        (
            "inner-loop",
            "val next = readch stdio.in; val bool more = next.unwrap().is_some()",
        ),
    ] {
        let source = format!(
            "pub susp fnc main(): int {{
  let int count = 0;
  for (let int part = 0; part < 1; set part <- part + 1) {{
    loop {{
      {wait};
      if !more do break; fi
      set count <- count + 1;
    }}
  }}
  stdio.println(to_string(count));
  return 42;
}}\n"
        );
        assert_eq!(run(&dir, &builder, name, &source, &long), "70000", "{name}");
    }
    // A loop over a channel frees its rounds, but not what came before it.
    let source = "pub susp fnc main(): int {
  val first = readch stdio.in;
  val String kept = \"first \" + first.unwrap().unwrap();
  val Channel<int> numbers = Channel<int>.bounded(4);
  writech numbers, 1;
  writech numbers, 3;
  let int total = 0;
  loop {
    val int next = readch numbers;
    set total <- total + next;
    if next == 3 do break; fi
  }
  val second = readch stdio.in;
  stdio.println(kept + to_string(total) + second.unwrap().unwrap());
  return 42;
}\n";
    assert_eq!(
        run(&dir, &builder, "channel-loop", source, "x\ny\n"),
        "first x4y"
    );
}
