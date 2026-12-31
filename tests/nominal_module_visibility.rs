//! A module without `pub` belongs to its package. Files of the package import it
//! by path. Another package cannot, and members without `pub` stay private.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile_package, run_object, run_package};

const SHAPES: &str = "as
  pub define class Square as
    pub val int side;
    pub area(): int { return self.side * self.side; }
  end
  pub fnc doubled(int n): int { return twice(n); }
  fnc twice(int n): int { return n * 2; }
end";
const MAIN: &str = "val shapes.Square s = new shapes.Square(6); return shapes.doubled(s.area());";

fn guest(source: &str, body: &str) -> String {
    format!("import module shapes from {source};\npub fnc main(): int {{ {body} }}")
}

#[test]
fn files_of_one_package_import_a_plain_module() {
    for define in ["define module shapes", "define pub module shapes"] {
        let shapes = format!("{define} {SHAPES}");
        for path in ["\"./shapes.atto\"", "\"+shapes.atto\""] {
            assert_eq!(
                run_package(&guest(path, MAIN), &[("shapes.atto", &shapes)]),
                Some(72),
                "{define} {path}"
            );
        }
    }
}

#[test]
fn a_member_without_pub_stays_private() {
    let shapes = format!("define module shapes {SHAPES}");
    let source = guest("\"./shapes.atto\"", "return shapes.twice(2);");
    let error = compile_package(&source, &[("shapes.atto", &shapes)]).unwrap_err();
    assert!(error.contains("private"), "{error}");
}

#[test]
fn another_package_needs_a_public_module() {
    let app = "[package]\nname = \"@acme.demo.app\"\nversion = \"1.0.0\"\n\
               [dependencies]\n\"@acme.demo.shapes\" = { path = \"./shapes\" }\n";
    let library = "[package]\nname = \"@acme.demo.shapes\"\nversion = \"1.0.0\"\n\
                   [namespaces]\nshapes = \"shapes.atto\"\n[exports]\nshapes = \"shapes\"\n";
    let compile = |define: &str| {
        let shapes = format!("namespace shapes;\n{define} {SHAPES}");
        compile_package(
            &guest("pkg \"@acme.demo.shapes/shapes\"", MAIN),
            &[
                (".atto.pkg.toml", app),
                ("shapes/.atto.pkg.toml", library),
                ("shapes/shapes.atto", &shapes),
            ],
        )
    };
    compile("define pub module shapes").unwrap();
    let error = compile("define module shapes").unwrap_err();
    assert!(error.contains("module is missing or private"), "{error}");
}

/// Builds an app that depends on a package with these namespaces and files.
fn with_tools(source: &str, namespaces: &str, files: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    let app = "[package]\nname = \"@acme.demo.app\"\nversion = \"1.0.0\"\n\
               [dependencies]\n\"@acme.demo.tools\" = { path = \"./tools\" }\n";
    let tools = format!(
        "[package]\nname = \"@acme.demo.tools\"\nversion = \"1.0.0\"\n[namespaces]\n{namespaces}"
    );
    let mut all = vec![
        (".atto.pkg.toml", app),
        ("tools/.atto.pkg.toml", tools.as_str()),
    ];
    all.extend_from_slice(files);
    compile_package(source, &all)
}

const BOTH: &str = "default = \"lib.atto\"\nns1 = \"ns1.atto\"\n";
const LIB: &str =
    "// define pub module ghost\ndefine pub module foo as pub fnc run(): int { return 1; } end";
const NS1: &str = "namespace ns1;\ndefine pub module foo as pub fnc run(): int { return 20; } end";

#[test]
fn a_package_module_is_named_by_its_namespace() {
    let files = [("tools/lib.atto", LIB), ("tools/ns1.atto", NS1)];
    let source = "import module foo from pkg '@acme.demo.tools';
import module ns1.foo from pkg \"@acme.demo.tools\";
import module ns1.foo as other from pkg '@acme.demo.tools';
pub fnc main(): int { return foo.run() + ns1.foo.run() + other.run() * 100; }";
    let object = with_tools(source, BOTH, &files).unwrap();
    assert_eq!(run_object(object), Some(2021));
}

#[test]
fn a_dotted_module_name_is_found_in_either_namespace() {
    let main = "import module ns1.foo from pkg '@acme.demo.tools';
pub fnc main(): int { return ns1.foo.run(); }";
    let dotted = LIB.replace("module foo", "module ns1.foo");
    let only_default = "default = \"lib.atto\"\n";
    let object = with_tools(main, only_default, &[("tools/lib.atto", &dotted)]).unwrap();
    assert_eq!(run_object(object), Some(1));

    let deep = NS1.replace("module foo", "module a.b");
    let source = main.replace("ns1.foo", "ns1.a.b");
    let files = [("tools/lib.atto", LIB), ("tools/ns1.atto", deep.as_str())];
    let object = with_tools(&source, BOTH, &files).unwrap();
    assert_eq!(run_object(object), Some(20));

    let files = [("tools/lib.atto", dotted.as_str()), ("tools/ns1.atto", NS1)];
    let error = with_tools(main, BOTH, &files).unwrap_err();
    assert!(error.contains("E_PACKAGE_MODULE_AMBIGUOUS"), "{error}");
}

#[test]
fn a_package_module_is_never_guessed() {
    let import = |name: &str| {
        format!(
            "import module {name} as m from pkg '@acme.demo.tools';\npub fnc main(): int {{ return m.run(); }}"
        )
    };
    let only_ns1 = "ns1 = \"ns1.atto\"\n";
    let both = [("tools/lib.atto", LIB), ("tools/ns1.atto", NS1)];
    let private = NS1.replace("pub module", "module");
    let header = LIB.replace(
        "define pub module foo",
        "namespace other;\ndefine pub module foo",
    );
    for (name, namespaces, files, message) in [
        // The message names the namespace that has it.
        ("foo", only_ns1, &both[1..], "use ns1.foo"),
        ("ns1.bar", BOTH, &both[..], "publishes no module ns1.bar"),
        ("ns2.foo", BOTH, &both[..], "publishes no module ns2.foo"),
        // A comment declares nothing.
        ("ghost", BOTH, &both[..], "publishes no module ghost"),
        // The file is there, but the manifest does not publish it.
        ("foo", "ns1 = \"ns1.atto\"\n", &both[..], "use ns1.foo"),
        (
            "ns1.foo",
            only_ns1,
            &[("tools/ns1.atto", private.as_str())][..],
            "missing or private",
        ),
        (
            "foo",
            "default = \"lib.atto\"\n",
            &[("tools/lib.atto", header.as_str())][..],
            "package namespace mismatch",
        ),
    ] {
        let error = with_tools(&import(name), namespaces, files).expect_err(name);
        assert!(error.contains(message), "{name}: {error}");
    }
}
