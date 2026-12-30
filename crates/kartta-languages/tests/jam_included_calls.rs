//! What a call in a Jam file another file includes binds: a rule the includer's other includes define, as a call
//! written in the includer does.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, confidence};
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

#[test]
fn a_call_in_an_included_file_binds_the_rule_another_include_of_its_includer_defines() {
    let (_tree, engine) = build(&[
        ("rules.jam", "rule Copy { Echo here ; }\n"),
        ("other/rules.jam", "rule Copy { Echo there ; }\n"),
        ("setup.jam", "rule Setup { Copy media ; }\n"),
        ("top.jam", "include rules.jam ;\ninclude setup.jam ;\n"),
    ]);
    let (family, graph) = engine
        .graph_of("setup.jam")
        .expect("a language claims the file");
    assert_eq!(family, "jam");

    let bound: Vec<(&str, u32, u8)> = (graph.callees("Setup", Limits::new(1)))
        .expect("the name is defined")
        .reached
        .iter()
        .map(|reached| (reached.symbol.file, reached.symbol.line, reached.confidence))
        .collect();
    assert_eq!(bound, [("rules.jam", 1, confidence::UNIQUE)]);
}

#[test]
fn a_call_binds_the_rule_of_a_file_an_include_names_by_its_path_past_a_namesake_beside_the_caller()
{
    let (_tree, engine) = build(&[
        (
            "a/top.jam",
            "include b/mid.jam ;\nrule Setup { Copy media ; }\n",
        ),
        ("a/rules.jam", "rule Other { Echo beside ; }\n"),
        ("b/mid.jam", "include c/rules.jam ;\n"),
        ("c/rules.jam", "rule Copy { Echo here ; }\n"),
        ("d/rules.jam", "rule Copy { Echo there ; }\n"),
    ]);
    let (_, graph) = engine
        .graph_of("a/top.jam")
        .expect("a language claims the file");

    let bound: Vec<(&str, u32, u8)> = (graph.callees("Setup", Limits::new(1)))
        .expect("the name is defined")
        .reached
        .iter()
        .map(|reached| (reached.symbol.file, reached.symbol.line, reached.confidence))
        .collect();
    assert_eq!(bound, [("c/rules.jam", 1, confidence::INCLUDE)]);
}
