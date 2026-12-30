//! What a call through an import of a package that lies under a source directory binds, and that a refresh sees such a
//! package come and go.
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

/// The qualified name and the confidence of each callee of `caller` in `test/user.py`, and how many of its calls bind
/// nothing.
fn callees(engine: &Engine, caller: &str) -> (Vec<(String, u8)>, usize) {
    let (_, graph) = engine
        .graph_of("test/user.py")
        .expect("Python claims the file");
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
