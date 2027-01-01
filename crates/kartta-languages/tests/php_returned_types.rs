//! What a PHP call on a value that another call returned binds: the method of the class that the called function or
//! method declares as its return type.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine};

const TYPES: &str = r"<?php
namespace App;

class Red {
    static function make(): Red { return new Red; }
    function next(): Red { return $this; }
    function me(): self { return $this; }
    function same(): static { return $this; }
    function name() { return 'Red'; }
}
class Box {
    private Red $red;
    function red(): Red { return new Red; }
    function all() {
        $this->red()->name();
        $this->red->next()->name();
        $this->red()->next()->name();
        $this->red()->me()->name();
        $this->red()->same()->name();
        Red::make()->name();
        (new Box)->red()->name();
        red()->name();
        $local = $this->red();
        $local->name();
    }
    function given(Box $box) { $box->red()->name(); }
    function control(Red $red) { $red->name(); }
}
function red(): Red { return new Red; }
class Other { function name() { return 'Other'; } }
";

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

/// What each call of `name` in the file at `path` binds: the definition and the confidence, by the line of the call.
fn names(engine: &Engine, path: &str) -> Vec<(u32, String, u8)> {
    let (_, graph) = engine.graph_of(path).expect("PHP claims the file");
    (graph.call_sites(path).expect("the graph holds the file"))
        .iter()
        .filter(|site| site.callee == "name")
        .map(|site| match &site.binding {
            Ok((definition, confidence)) => {
                (site.line, definition.qualified_name.to_owned(), *confidence)
            }
            Err(_) => (site.line, String::new(), 0),
        })
        .collect()
}

fn named(line: u32, class: &str) -> (u32, String, u8) {
    (line, format!(r"App\{class}::name"), 85)
}

const fn unbound(line: u32) -> (u32, String, u8) {
    (line, String::new(), 0)
}

#[test]
fn a_php_call_binds_the_method_of_the_class_that_the_call_before_it_returns() {
    let engine = build(&[("types.php", TYPES)]);

    assert_eq!(
        names(&engine, "types.php"),
        [15, 16, 17, 18, 19, 20, 21, 22, 24, 26, 27].map(|line| named(line, "Red"))
    );
}

#[test]
fn a_php_value_has_the_class_of_a_return_type_that_another_file_writes() {
    let calls = r"<?php
namespace App;
class Page extends Shelf {
    function inherited() { $this->box->red()->name(); }
    function own() { $this->box()->red()->name(); }
}
function called() { \App\red()->name(); }
";
    let shelf = r"<?php
namespace App;
class Shelf { protected ?Box $box; function box(): ?Box { return $this->box; } }
";
    let engine = build(&[
        ("lib/types.php", TYPES),
        ("lib/shelf.php", shelf),
        ("app/page.php", calls),
    ]);

    assert_eq!(
        names(&engine, "app/page.php"),
        [4, 5, 7].map(|line| named(line, "Red"))
    );
}

#[test]
fn a_php_method_that_returns_static_gives_the_class_it_is_called_on() {
    let calls = r"<?php
namespace App;
trait Copies { function copy(): static { return clone $this; } }
class Base {
    use Copies;
    static function make(): static { return new static; }
    function same(): static { return $this; }
    function me(): self { return $this; }
    function name() {}
}
class Below extends Base {
    function name() {}
    function own() { $this->same()->name(); }
    function inherited() { parent::same()->name(); }
}
function run(Below $below) {
    Below::make()->name();
    $below->same()->same()->name();
    $below->copy()->name();
    $below->me()->name();
}
";
    let engine = build(&[("calls.php", calls)]);

    assert_eq!(
        names(&engine, "calls.php"),
        [
            named(13, "Below"),
            unbound(14),
            named(17, "Below"),
            named(18, "Below"),
            named(19, "Below"),
            named(20, "Base"),
        ]
    );
}

#[test]
fn a_php_variable_keeps_the_returned_class_up_to_its_next_write() {
    let calls = r"<?php
namespace App;
function run(Box $box, $other) {
    $value = $box->red();
    $value->name();
    $value = $other;
    $value->name();
}
";
    let engine = build(&[("lib/types.php", TYPES), ("app/calls.php", calls)]);

    assert_eq!(
        names(&engine, "app/calls.php"),
        [named(5, "Red"), unbound(7)]
    );
}

#[test]
fn a_php_call_that_declares_no_class_leaves_its_value_as_it_was() {
    let calls = r"<?php
namespace App;
class Lone { function only() {} }
class Page {
    function none() {}
    function outside(): \Psr\Name { return foreign(); }
    function run() {
        $lone = $this->none();
        $lone->only();
        $this->outside()->name();
    }
}
";
    let engine = build(&[("lib/types.php", TYPES), ("app/calls.php", calls)]);
    let (_, graph) = engine
        .graph_of("app/calls.php")
        .expect("PHP claims the file");
    let sites = graph
        .call_sites("app/calls.php")
        .expect("the graph holds the file");
    let only = (sites.iter())
        .find(|site| site.callee == "only")
        .expect("the call is recorded");

    assert_eq!(
        only.binding
            .as_ref()
            .map(|(at, tier)| (at.qualified_name, *tier)),
        Ok((r"App\Lone::only", 80))
    );
    assert_eq!(names(&engine, "app/calls.php"), [unbound(10)]);
}

#[test]
fn a_php_function_that_the_graph_only_guesses_gives_no_class() {
    let make = "<?php\nnamespace Lib;\nfunction make(): \\App\\Red {}\n";
    let calls = "<?php\nfunction run() { \\Lib\\make()->name(); }\n";
    let engine = build(&[
        ("types.php", TYPES),
        ("app/make/make.php", make),
        ("app/make/calls.php", calls),
        ("app/beside/calls.php", calls),
        ("lib/far/make.php", make),
    ]);

    assert_eq!(names(&engine, "app/make/calls.php"), [named(2, "Red")]);
    assert_eq!(names(&engine, "app/beside/calls.php"), [unbound(2)]);
}
