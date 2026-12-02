//! What a C++ call through a scope that writes its own template arguments binds: of a class template and its
//! specializations, the class the arguments name, none where they name only a specialization that takes others, and a
//! function template by its name alone.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};
use tempfile::TempDir;

const SCOPED: &str = "namespace ns
{
template <int N>
struct vec
{
\tvec() {}
};
template <>
struct vec<1>
{
\tvec() {}
};
template <class T>
T get(int)
{
\treturn T();
}
}

void specialization() { ns::vec<1>(); }
void primary() { ns::vec<2>(); }
void rooted() { ::ns::vec<1>(); }
int function_template() { return ns::get<int>(0); }

namespace ns
{
template <class T>
struct Info;
template <>
struct Info<int>
{
};
}

void other_arguments() { ns::Info<float>(); }
void held_arguments() { ns::Info<int>(); }
";

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(&["cpp"]).expect("every name is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn callees(engine: &Engine, path: &str, name: &str) -> Vec<String> {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let callees = graph
        .callees(name, Limits::new(1))
        .expect("the name is defined");
    (callees.reached.iter())
        .map(|reached| format!("{}:{}", reached.symbol.qualified_name, reached.symbol.line))
        .collect()
}

#[test]
fn a_scoped_construction_binds_the_specialization_its_arguments_name_else_the_primary() {
    let (_tree, engine) = build(&[("a.cpp", SCOPED)]);

    let bound: Vec<Vec<String>> = ["specialization", "primary", "rooted"]
        .iter()
        .map(|caller| callees(&engine, "a.cpp", caller))
        .collect();
    assert_eq!(bound, [["ns::vec:9"], ["ns::vec:4"], ["ns::vec:9"]]);
}

#[test]
fn a_scoped_function_template_call_binds_the_function_by_its_name() {
    let (_tree, engine) = build(&[("a.cpp", SCOPED)]);

    assert_eq!(
        callees(&engine, "a.cpp", "function_template"),
        ["ns::get:14"]
    );
}

#[test]
fn a_scoped_construction_binds_no_specialization_whose_head_takes_other_arguments() {
    let (_tree, engine) = build(&[("a.cpp", SCOPED)]);

    assert_eq!(callees(&engine, "a.cpp", "other_arguments"), [""; 0]);
    assert_eq!(callees(&engine, "a.cpp", "held_arguments"), ["ns::Info:30"]);
}
