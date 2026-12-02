//! What a C++ object declared with an initializer in parentheses or braces calls: its class's constructor, else the
//! class, where a `new` of the class calls the class.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};
use tempfile::TempDir;

const CONSTRUCTIONS: &str = "namespace lib
{
struct Other
{
\tOther(int) {}
};
struct Third
{
\tThird(int) {}
};
struct Fourth
{
\tFourth(int) {}
};
struct Plain
{
\tint at;
};
}

void stack() { lib::Other b(2); }
void brace() { lib::Third c{3}; }
void heap() { auto *d = new lib::Fourth(4); }
void plain() { lib::Plain e{}; }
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
        .map(|reached| reached.symbol.qualified_name.to_owned())
        .collect()
}

#[test]
fn an_object_declared_with_parentheses_or_braces_calls_the_constructor_else_the_class() {
    let (_tree, engine) = build(&[("a.cpp", CONSTRUCTIONS)]);

    let bound: Vec<Vec<String>> = ["stack", "brace", "heap", "plain"]
        .iter()
        .map(|caller| callees(&engine, "a.cpp", caller))
        .collect();
    assert_eq!(
        bound,
        [
            ["Other::Other"],
            ["Third::Third"],
            ["lib::Fourth"],
            ["lib::Plain"]
        ]
    );
}
