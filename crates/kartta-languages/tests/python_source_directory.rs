//! What a call through an import binds by the directory that holds the module: one around the importing file that is no
//! package, or the source directory that holds the package, and that a refresh sees such a package come and go.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;
use std::path::Path;

use kartta::{BuildOptions, Engine, Limits};

fn write(root: &Path, path: &str, source: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().expect("a file has a directory"))
        .expect("the directory is made");
    fs::write(path, source).expect("the file is written");
}

fn build(root: &Path) -> Engine {
    let mut options = BuildOptions::default();
    options.stamps = true;
    let languages = kartta_languages::select(["python"]).expect("the language is known");
    let outcome = Engine::build(root, &options, languages, None).expect("the tree builds");
    assert!(outcome.errors.is_empty());
    outcome.engine
}

/// As [`callees_in`], for a caller in `test/user.py`.
fn callees(engine: &Engine, caller: &str) -> (Vec<(String, u8)>, usize) {
    callees_in(engine, "test/user.py", caller)
}

/// The qualified name and the confidence of each callee of `caller` in the file at `path`, and how many of its calls
/// bind nothing.
fn callees_in(engine: &Engine, path: &str, caller: &str) -> (Vec<(String, u8)>, usize) {
    let (_, graph) = engine.graph_of(path).expect("Python claims the file");
    let walk = graph
        .callees(caller, Limits::new(1))
        .expect("the name is defined");
    let reached = (walk.reached.iter())
        .map(|reached| (reached.symbol.qualified_name.to_owned(), reached.confidence))
        .collect();
    (reached, walk.unresolved)
}

const USER: &str = "import kit\nimport bit\nimport json\n\n\ndef go():\n    return kit.cut()\n\n\n\
                    def control():\n    return bit.cut_one()\n\n\ndef outside():\n    return json.cut()\n";

#[test]
fn a_call_on_a_package_under_a_source_directory_binds_the_function_it_holds() {
    let tree = tempfile::tempdir().expect("a temporary directory");
    write(tree.path(), "lib/bit.py", "def cut_one():\n    pass\n");
    write(tree.path(), "test/user.py", USER);
    let mut engine = build(tree.path());
    assert_eq!(callees(&engine, "go"), (vec![], 1));

    let package = "lib/kit/__init__.py";
    write(tree.path(), package, "def cut():\n    pass\n");
    engine
        .refresh_paths([package], None)
        .expect("the refresh ends");

    assert_eq!(
        callees(&engine, "go"),
        (vec![("lib.kit.cut".to_owned(), 95)], 0)
    );
    assert_eq!(
        callees(&engine, "control"),
        (vec![("lib.bit.cut_one".to_owned(), 60)], 0)
    );
    assert_eq!(callees(&engine, "outside"), (vec![], 1));

    fs::remove_file(tree.path().join(package)).expect("the package is removed");
    engine
        .refresh_paths([package], None)
        .expect("the refresh ends");

    assert_eq!(callees(&engine, "go"), (vec![], 1));
}

#[test]
fn a_call_on_an_absolute_import_binds_what_the_nearest_directory_that_is_no_package_holds() {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in [
        ("pkg/__init__.py", ""),
        ("pkg/json.py", "def dumps(value):\n    return 'pkg'\n"),
        (
            "pkg/user.py",
            "import json\nfrom . import json as near\n\n\ndef go():\n    return json.dumps(1)\n\n\n\
             def control():\n    return near.dumps(1)\n",
        ),
        ("app/db.py", "def run():\n    return 'root'\n"),
        ("src/app/db.py", "def run():\n    return 'src'\n"),
        (
            "src/app/user.py",
            "import app.db as db\n\n\ndef go():\n    return db.run()\n",
        ),
        ("tool.py", "def load():\n    return 'module'\n"),
        (
            "src/tool/__init__.py",
            "def load():\n    return 'package'\n\n\ndef only():\n    return 'only'\n",
        ),
        (
            "src/user.py",
            "import tool\n\n\ndef go():\n    return tool.load()\n\n\ndef lost():\n    return tool.only()\n",
        ),
        ("work/part.py", "from deep import run\n"),
        ("work/deep.py", "def run():\n    return 'deep'\n"),
        (
            "work/far.py",
            "class Far:\n    def run(self):\n        return 'far'\n\n\ndef aid():\n    return 1\n",
        ),
        (
            "work/user.py",
            "import part\nfrom far import aid\n\n\ndef go():\n    return part.run()\n",
        ),
        ("scripts/part.py", "def go():\n    return 'scripts'\n"),
    ] {
        write(tree.path(), path, source);
    }
    let engine = build(tree.path());

    assert_eq!(
        callees_in(&engine, "pkg/user.py", "pkg.user.go"),
        (vec![], 1)
    );
    for (path, caller, callee) in [
        ("pkg/user.py", "pkg.user.control", "pkg.json.dumps"),
        ("src/app/user.py", "src.app.user.go", "src.app.db.run"),
        ("src/user.py", "src.user.go", "src.tool.load"),
        ("src/user.py", "src.user.lost", "src.tool.only"),
        ("work/user.py", "work.user.go", "work.deep.run"),
    ] {
        assert_eq!(
            callees_in(&engine, path, caller),
            (vec![(callee.to_owned(), 95)], 0),
            "{caller}"
        );
    }
}
