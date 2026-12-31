//! What a PHP call binds where a closure that a variable holds, or a free function, has its name: a bare call the
//! function alone, and a call through a value or a class a member alone.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, SiteQuery};

const HELD: &str = r"<?php
namespace App;

function outer() {
    $expects = fn ($m) => $m;
    return $expects('a');
}
";

const CALLS: &str = r"<?php
namespace App;

class Mock {
    function known($m) {}
    function own() { $this->expects('a'); }
    function ownStatic() { self::expects('a'); }
}
function typed(Mock $x) { $x->expects('a'); }
function untyped($x) { $x->expects('a'); }
function nullsafe($x) { $x?->expects('a'); }
function chained($x) { $x->made()->expects('a'); }
function throughClass() { Mock::expects('a'); }
function throughValue($x) { $x::expects('a'); }
function bare() { expects('a'); }

function helper() {}
function onMember($x) { $x->helper(); }
function onNullsafe($x) { $x?->helper(); }
function onClass() { Mock::helper(); }
function onString() { array_map('App\helper', []); }
function control(Mock $x) { $x->known('a'); helper(); }
";

const BESIDE: &str = r"<?php
namespace App;

function around($x) {
    $check = fn ($m) => check($m);
    $x->check('a');
    check('a');
    array_map('App\check', []);
    return $check('b');
}
$top = function () {};
function sibling($x) { $x->check('a'); check('a'); $x->top(); top(); array_map('App\top', []); }
";

fn build(files: &[(&str, &str)]) -> Engine {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (name, source) in files {
        fs::write(tree.path().join(name), source).expect("the file is written");
    }
    let languages = kartta_languages::select(["php"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    outcome.engine
}

/// The calls of the file at `path` that bind a definition, each with its line and that definition.
fn bound(engine: &Engine, path: &str) -> Vec<(u32, String)> {
    let (_, graph) = engine.graph_of(path).expect("PHP claims the file");
    (graph.call_sites(path).expect("the graph holds the file"))
        .iter()
        .filter_map(|site| {
            let (definition, _) = site.binding.as_ref().ok()?;
            Some((site.line, definition.qualified_name.to_owned()))
        })
        .collect()
}

/// The lines of the file at `path` that use the definition `name`, calls included.
fn used(engine: &Engine, path: &str, name: &str) -> Vec<u32> {
    let (_, graph) = engine.graph_of(path).expect("PHP claims the file");
    let references = graph
        .references(name, SiteQuery::new(usize::MAX))
        .expect("the name is defined");
    references.sites.iter().map(|site| site.line).collect()
}

#[test]
fn no_php_call_binds_a_closure_a_variable_of_another_file_holds() {
    let engine = build(&[("Held.php", HELD), ("calls.php", CALLS)]);

    assert_eq!(
        bound(&engine, "calls.php"),
        [
            (22, r"App\Mock::known".to_owned()),
            (22, r"App\helper".to_owned()),
        ]
    );
    assert_eq!(used(&engine, "Held.php", "expects"), [0; 0]);
    assert_eq!(used(&engine, "calls.php", r"App\helper"), [21, 22]);
}

#[test]
fn a_php_member_call_counts_a_closure_against_the_one_method_of_its_name() {
    let engine = build(&[
        (
            "Held.php",
            "<?php\nfunction outer() { $shared = fn () => 1; return $shared; }\n",
        ),
        (
            "Controller.php",
            "<?php\nclass Controller { function shared() {} function alone() {} }\n",
        ),
        (
            "calls.php",
            "<?php\nfunction calls($x) {\n    $x->shared();\n    $x->alone();\n}\n",
        ),
    ]);

    assert_eq!(
        bound(&engine, "calls.php"),
        [(4, "Controller::alone".to_owned())]
    );
}

#[test]
fn no_php_call_binds_a_closure_a_variable_of_its_own_file_holds() {
    let engine = build(&[("beside.php", BESIDE)]);

    assert_eq!(bound(&engine, "beside.php"), []);
    for name in ["check", "top"] {
        assert_eq!(used(&engine, "beside.php", name), [0; 0], "{name}");
    }
}
