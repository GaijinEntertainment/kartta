//! What a static PHP call on an unqualified class name binds where classes of that name stand in several namespaces:
//! the member of the class PHP compiles the name to, wherever the files of the others stand in path order.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};

const COMPOSER: (&str, &str) = (
    "composer.json",
    r#"{"autoload": {"psr-4": {"Lib\\": "lib/"}}}"#,
);

const NAMESAKES: &str = r"<?php
namespace N1;

class Foo {
    public static function make() {}
}

enum Suit {
    public static function pick() {}
}
";

const OWN: &str = r"<?php
namespace N2;

class Foo {
    public static function make() {}
}

enum Suit {
    public static function pick() {}
}
";

const NO_NAMESPACE: &str = r"<?php
class Foo {
    public static function make() {}
}
";

const IMPORTED: &str = r"<?php
namespace Lib;

class Foo {
    public static function make() {}
}

enum Suit {
    public static function pick() {}
}
";

const CALLER: (&str, &str) = (
    "c.php",
    r"<?php
namespace N2;

function inAFunction() { Foo::make(); }
function onAnEnum() { Suit::pick(); }

class Caller {
    public function inAMethod() { Foo::make(); }
}
",
);

const GLOBAL_CALLER: (&str, &str) = (
    "g.php",
    "<?php\nfunction inNoNamespace() { Foo::make(); }\n",
);

const DECLARING_CALLER: (&str, &str) = (
    "o.php",
    r"<?php
namespace N2;

use Lib\Foo as Other;

class Foo {
    public static function make() {}
}

function besideAnAlias() { Foo::make(); }
",
);

const TWO_NAMESPACES: (&str, &str) = (
    "t.php",
    r"<?php
namespace N1;

class Foo {
    public static function make() {}
}

namespace N2;

class Foo {
    public static function make() {}
}

function inTheSecond() { Foo::make(); }
",
);

const IMPORTING_CALLER: (&str, &str) = (
    "i.php",
    r"<?php
namespace N2;

use Lib\Foo;

function throughAUse() { Foo::make(); }
function besideAUse() { Suit::pick(); }
",
);

fn built(files: &[(&str, &str)]) -> Engine {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files.iter().chain([&COMPOSER]) {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["php"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    outcome.engine
}

/// The qualified name and the confidence of each callee of `caller`, which `file` defines.
fn callees(engine: &Engine, (file, caller): (&str, &str)) -> Vec<(String, u8)> {
    let (_, graph) = engine.graph_of(file).expect("PHP claims the file");
    graph
        .callees(caller, Limits::new(1))
        .expect("the name is defined")
        .reached
        .iter()
        .map(|reached| (reached.symbol.qualified_name.to_owned(), reached.confidence))
        .collect()
}

fn bound(qualified: &str) -> [(String, u8); 1] {
    [(qualified.to_owned(), 85)]
}

#[test]
fn an_unqualified_class_name_binds_the_class_of_its_namespace_in_any_path_order() {
    for namesakes in ["a.php", "d.php"] {
        let engine = built(&[CALLER, ("b.php", OWN), (namesakes, NAMESAKES)]);

        for caller in ["N2\\inAFunction", "N2\\Caller::inAMethod"] {
            assert_eq!(
                callees(&engine, (CALLER.0, caller)),
                bound("N2\\Foo::make"),
                "{caller} beside {namesakes}"
            );
        }
    }
}

#[test]
fn an_unqualified_enum_name_binds_the_enum_of_its_namespace() {
    let engine = built(&[CALLER, ("a.php", NAMESAKES), ("b.php", OWN)]);

    assert_eq!(
        callees(&engine, (CALLER.0, "N2\\onAnEnum")),
        bound("N2\\Suit::pick")
    );
}

#[test]
fn an_unqualified_class_name_outside_a_namespace_binds_the_class_outside_one() {
    let engine = built(&[GLOBAL_CALLER, ("a.php", NAMESAKES), ("z.php", NO_NAMESPACE)]);

    assert_eq!(
        callees(&engine, (GLOBAL_CALLER.0, "inNoNamespace")),
        bound("Foo::make")
    );
}

#[test]
fn an_imported_class_name_binds_the_imported_class_ahead_of_the_namespace_s_own() {
    let engine = built(&[
        IMPORTING_CALLER,
        ("b.php", OWN),
        ("lib/Foo.php", IMPORTED),
        ("a.php", NAMESAKES),
    ]);

    assert_eq!(
        callees(&engine, (IMPORTING_CALLER.0, "N2\\throughAUse")),
        bound("Lib\\Foo::make")
    );
}

#[test]
fn a_file_of_two_namespaces_binds_the_class_of_the_caller_s() {
    let engine = built(&[TWO_NAMESPACES]);

    assert_eq!(
        callees(&engine, (TWO_NAMESPACES.0, "N2\\inTheSecond")),
        bound("N2\\Foo::make")
    );
}

#[test]
fn a_class_its_own_file_declares_binds_ahead_of_a_namesake_a_use_renames() {
    let engine = built(&[DECLARING_CALLER, ("lib/Foo.php", IMPORTED)]);

    assert_eq!(
        callees(&engine, (DECLARING_CALLER.0, "N2\\besideAnAlias")),
        bound("N2\\Foo::make")
    );
}

#[test]
fn a_class_beside_the_imported_one_in_its_file_takes_no_call_from_the_namespace_s_own() {
    let engine = built(&[IMPORTING_CALLER, ("b.php", OWN), ("lib/Foo.php", IMPORTED)]);

    assert_eq!(
        callees(&engine, (IMPORTING_CALLER.0, "N2\\besideAUse")),
        bound("N2\\Suit::pick")
    );
}
