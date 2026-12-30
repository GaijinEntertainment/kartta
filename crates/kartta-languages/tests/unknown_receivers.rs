//! What a member call on a value whose class or type gives it no such member binds: nothing, though a class of the
//! same name elsewhere in the tree has one, and whether or not another call of the tree is on a value of unknown type.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};
use tempfile::TempDir;

fn build(language: &str, files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select([language]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn callees<'e>(engine: &'e Engine, path: &str) -> Vec<(&'e str, u8)> {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let callees = graph
        .callees("run", Limits::new(1))
        .expect("the name is defined");
    (callees.reached.iter())
        .map(|reached| (reached.symbol.qualified_name, reached.confidence))
        .collect()
}

#[test]
fn a_cpp_call_on_a_class_without_the_method_binds_no_namesake_s() {
    let header = ("x.h", "struct X { void f() {} };\n");

    for run in [
        "struct X {}; void run(X x) { x.f(); }\n",
        "struct X {}; void run(X x) { x.f(); g.ping(); }\n",
    ] {
        let (_tree, engine) = build("cpp", &[header, ("run.cpp", run)]);

        assert_eq!(callees(&engine, "run.cpp"), [], "{run}");
    }
}

#[test]
fn a_go_call_on_a_variable_of_unknown_type_binds_no_method_of_a_type_of_its_name() {
    let module = ("go.mod", "module example.com/m\n\ngo 1.24\n");
    let namesake = (
        "x/x.go",
        "package x\n\ntype X struct{}\n\nfunc (X) F() {}\n\ntype Y struct{}\n\nfunc (Y) F() {}\n",
    );
    let head = "package a\n\nimport _ \"example.com/m/x\"\n\nvar X = table[0]()\n\nfunc run() {\n\tX.F()\n";

    for tail in ["}\n", "\ttable[0]().Ping()\n}\n"] {
        let run = format!("{head}{tail}");
        let (_tree, engine) = build("go", &[module, namesake, ("a/run.go", &run)]);

        assert_eq!(callees(&engine, "a/run.go"), [], "{run}");
    }
}
