//! What an HLSL file gives the `dshl` family's graph: its definitions.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Graph};
use tempfile::TempDir;

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let outcome = Engine::build(
        tree.path(),
        &BuildOptions::default(),
        kartta_languages::all(),
        None,
    )
    .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn graph<'e>(engine: &'e Engine, path: &str) -> &'e Graph {
    let (family, graph) = engine.graph_of(path).expect("a language claims the file");
    assert_eq!(family, "dshl");
    graph
}

const COMMON: &str = "float hlslTwice(float x) { return x * 2.0; }\n";

#[test]
fn a_function_an_hlsl_file_defines_is_found_on_its_line() {
    let (_tree, engine) = build(&[("s.hlsl", COMMON)]);
    let graph = graph(&engine, "s.hlsl");

    let places: Vec<String> = (graph.definitions("hlslTwice", None, 10).found.iter())
        .map(|found| format!("{}:{}", found.definition.file, found.definition.line))
        .collect();
    assert_eq!(places, ["s.hlsl:1"]);
}
