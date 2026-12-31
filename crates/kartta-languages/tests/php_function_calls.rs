//! What a PHP call by a plain name binds: a function, whatever methods share the name, the one of the caller's own
//! namespace before the global one.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine};

const HELPERS: (&str, &str) = (
    "support/helpers.php",
    r"<?php
function collect($value = []) { return $value; }
function only($value) { return $value; }
",
);

const BOX: &str = r"<?php
namespace App\Models;
class Box { public function collect() { return []; } }
";

const PAGE: (&str, &str) = (
    "http/Page.php",
    r"<?php
namespace App\Http;
class Page {
    public function show() { return collect([1]); }
    public function control() { return only([1]); }
}
",
);

fn build(files: &[(&str, &str)]) -> Engine {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (name, source) in files {
        let path = tree.path().join(name);
        fs::create_dir_all(path.parent().expect("the file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["php"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    outcome.engine
}

/// The calls of the file at `path` that bind a definition: the line, the definition's file and name, the confidence.
fn bound(engine: &Engine, path: &str) -> Vec<(u32, String, String, u8)> {
    let (_, graph) = engine.graph_of(path).expect("PHP claims the file");
    (graph.call_sites(path).expect("the graph holds the file"))
        .iter()
        .filter_map(|site| {
            let (definition, confidence) = site.binding.as_ref().ok()?;
            let name = definition.qualified_name.to_owned();
            Some((site.line, definition.file.to_owned(), name, *confidence))
        })
        .collect()
}

fn helper(line: u32, name: &str) -> (u32, String, String, u8) {
    (line, HELPERS.0.to_owned(), name.to_owned(), 60)
}

#[test]
fn a_php_function_call_binds_the_one_function_wherever_a_method_of_its_name_stands() {
    let engine = build(&[
        HELPERS,
        ("models/Box.php", BOX),
        ("http/Box.php", BOX),
        ("support/Box.php", BOX),
        PAGE,
    ]);

    assert_eq!(
        bound(&engine, PAGE.0),
        [helper(4, "collect"), helper(5, "only")]
    );
}

#[test]
fn a_php_function_call_passes_over_the_method_of_its_name_around_it_and_beside_it() {
    let own = r"<?php
namespace App;
class Items {
    public function collect() { return collect([1]); }
    public function gather() { return gather(); }
}
class Beside {
    public function show() { return collect([1]); }
}
";
    let engine = build(&[HELPERS, ("app/Items.php", own)]);

    assert_eq!(
        bound(&engine, "app/Items.php"),
        [helper(4, "collect"), helper(8, "collect")]
    );
}

#[test]
fn a_php_function_call_binds_the_one_function_of_an_imported_namespace_beside_a_method() {
    let calls = r"<?php
namespace App;
use function Lib\assist;
class Page {
    public function assist() { return 1; }
    public function show() { return assist(); }
}
";
    let engine = build(&[
        (
            "lib/assist.php",
            "<?php\nnamespace Lib;\nfunction assist() {}\n",
        ),
        ("app/Page.php", calls),
    ]);

    assert_eq!(
        bound(&engine, "app/Page.php"),
        [(6, "lib/assist.php".to_owned(), r"Lib\assist".to_owned(), 60)]
    );
}

#[test]
fn a_php_function_call_binds_no_class_and_a_construction_no_function() {
    let class = r"<?php
namespace App;
class pick {}
class Beside {
    public function show() { return pick(1); }
    public function made() { return new pick(1); }
    public function unnamed() { return new class {}; }
}
";
    let far = r"<?php
namespace App;
class Far {
    public function show() { return pick(1); }
    public function made() { return new pick(1); }
}
";
    let engine = build(&[
        ("a/global.php", "<?php\nfunction pick() {}\n"),
        ("b/pick.php", class),
        ("c/Far.php", far),
    ]);
    let global = |line| (line, "a/global.php".to_owned(), "pick".to_owned(), 60);
    let made = |line, name: &str| (line, "b/pick.php".to_owned(), format!(r"App\{name}"), 85);

    assert_eq!(
        bound(&engine, "b/pick.php"),
        [global(5), made(6, "pick"), made(7, "{unnamed}")]
    );
    assert_eq!(bound(&engine, "c/Far.php"), [global(4), made(5, "pick")]);
}

#[test]
fn a_php_function_call_takes_the_function_of_its_namespace_and_else_the_global_one() {
    let calls = r"<?php
namespace App;
class Page {
    public function show() { return pick(); }
    public function held() { $f = fn () => pick(); return $f; }
}
function shown() { return pick(); }
";
    let engine = build(&[
        ("a/global.php", "<?php\nfunction pick() {}\n"),
        (
            "b/own.php",
            "<?php\nnamespace App;\nfunction pick() {}\nclass Own { function pick() {} }\n",
        ),
        ("c/lib.php", "<?php\nnamespace Lib;\nfunction pick() {}\n"),
        ("d/e/calls.php", calls),
        (
            "d/e/other.php",
            "<?php\nnamespace Other;\nfunction shown() { return pick(); }\n",
        ),
        (
            "d/e/spelled.php",
            "<?php\nnamespace app;\nfunction spelled() { return pick(); }\n",
        ),
        (
            "f/plain.php",
            "<?php\nfunction plain() { return pick(); }\n",
        ),
    ]);
    let own = |line| (line, "b/own.php".to_owned(), r"App\pick".to_owned(), 60);
    let global = |line| (line, "a/global.php".to_owned(), "pick".to_owned(), 60);

    assert_eq!(bound(&engine, "d/e/calls.php"), [own(4), own(5), own(7)]);
    assert_eq!(bound(&engine, "d/e/spelled.php"), [own(3)]);
    assert_eq!(bound(&engine, "d/e/other.php"), [global(3)]);
    assert_eq!(bound(&engine, "f/plain.php"), [global(2)]);
}
