//! What an HLSL file gives the `dshl` family's graph: its definitions and the files that include it.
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
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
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

const USER: &str = "#include \"common.hlsli\"\n\nfloat4 main_ps(float x : TEXCOORD0) : SV_Target\n{\n  \
                    return hlslTwice(x);\n}\n";

#[test]
fn a_function_an_hlsl_file_defines_is_found_on_its_line() {
    let (_tree, engine) = build(&[("s.hlsl", COMMON)]);
    let graph = graph(&engine, "s.hlsl");

    let places: Vec<String> = (graph.definitions("hlslTwice", None, 10).found.iter())
        .map(|found| format!("{}:{}", found.definition.file, found.definition.line))
        .collect();
    assert_eq!(places, ["s.hlsl:1"]);
}

#[test]
fn the_file_beside_an_hlsl_includer_answers_it_over_a_nested_namesake() {
    let (_tree, engine) = build(&[
        ("common.hlsli", COMMON),
        ("nested/common.hlsli", COMMON),
        ("user.hlsl", USER),
    ]);
    let graph = graph(&engine, "common.hlsli");

    let includers: Vec<&str> = (graph.dependents("common.hlsli", 1, 0))
        .expect("the graph holds the file")
        .found
        .iter()
        .map(|dependent| dependent.file)
        .collect();
    assert_eq!(includers, ["user.hlsl"]);
}
