//! What a Kotlin import brings into its file: the definitions of the name it writes, in whatever file they stand.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};
use tempfile::TempDir;

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["java", "kotlin"]).expect("the languages are known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

/// What the function `caller` calls: the file, the name and the confidence of each definition.
fn callees(engine: &Engine, caller: &str) -> Vec<(String, String, u8)> {
    let (_, graph) = engine.graphs().next().expect("the files build one graph");
    let walk = graph
        .callees(caller, Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| {
            (
                reached.symbol.file.to_owned(),
                reached.symbol.qualified_name.to_owned(),
                reached.confidence,
            )
        })
        .collect()
}

fn one(file: &str, name: &str, confidence: u8) -> Vec<(String, String, u8)> {
    vec![(file.to_owned(), name.to_owned(), confidence)]
}

const THING: &str = r"package o

class Thing {
  fun sit() {}
}

fun make() {}

fun Thing.walk() {}
";

const NEAR: &str = r"package s

fun other() {}

fun near() {}
";

const UNIMPORTED: &str = r"package p

import o.Thing
import s.other

fun make() = 1

fun bareUnimported() = near()

fun valueUnimported(thing: Thing) = thing.walk()

fun constructs() = Thing()

fun onMember(thing: Thing) = thing.sit()

fun onUnseen() = lib.thing().sit()

fun imported() = other()
";

const NAMED: &str = r"package q

import o.Thing
import o.make
import o.walk
import s.near

fun bareNamed() = make()

fun nearNamed() = near()

fun valueNamed(thing: Thing) = thing.walk()
";

const STARRED: &str = r"package r

import o.*
import s.*

fun bareStarred() = make()

fun nearStarred() = near()

fun valueStarred(thing: Thing) = thing.walk()
";

#[test]
fn a_call_binds_of_an_included_file_the_functions_its_own_file_imports_alone() {
    let (_tree, engine) = build(&[
        ("o/Thing.kt", THING),
        ("s/s.kt", NEAR),
        ("p/a.kt", UNIMPORTED),
        (
            "t/a.kt",
            "package t\n\nimport o.Thing\n\nfun bare() = make()\n",
        ),
        ("q/a.kt", NAMED),
        ("r/a.kt", STARRED),
    ]);

    for caller in ["bare", "bareUnimported", "valueUnimported"] {
        assert_eq!(callees(&engine, caller), [], "{caller}");
    }
    for (caller, file, name) in [
        ("constructs", "o/Thing.kt", "o.Thing"),
        ("onUnseen", "o/Thing.kt", "o.Thing.sit"),
        ("imported", "s/s.kt", "s.other"),
        ("bareNamed", "o/Thing.kt", "o.make"),
        ("nearNamed", "s/s.kt", "s.near"),
        ("valueNamed", "o/Thing.kt", "o.walk"),
        ("bareStarred", "o/Thing.kt", "o.make"),
        ("nearStarred", "s/s.kt", "s.near"),
        ("valueStarred", "o/Thing.kt", "o.walk"),
    ] {
        assert_eq!(callees(&engine, caller), one(file, name, 70), "{caller}");
    }
    assert_eq!(
        callees(&engine, "onMember"),
        one("o/Thing.kt", "o.Thing.sit", 85)
    );
}
