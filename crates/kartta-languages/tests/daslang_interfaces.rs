//! Which types a daslang interface lists as its implementors: those an `[implements(Name)]` annotation of
//! `daslib/interfaces` binds to it or to an interface below it, none of which inherits a member of it.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};

fn build(files: &[(&str, &str)]) -> Engine {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(["daslang"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    outcome.engine
}

#[test]
fn an_interface_lists_the_types_annotated_to_implement_it_or_an_interface_below_it() {
    let shapes = "options gen2
module shapes
require daslib/interfaces
[interface]
class IShape {
    def abstract area() : float
}
[interface]
class ISolid : IShape {
    def abstract volume() : float
}
";
    let square = "options gen2
require shapes
require daslib/interfaces
[implements(IShape)]
class Square {
    def IShape`area() : float {
        return 1.0
    }
}
[implements(ISolid)]
struct Cube {
    side : float
}
class Plain {
}
";

    let engine = build(&[("square.das", square), ("shapes.das", shapes)]);
    let (_, graph) = engine
        .graph_of("shapes.das")
        .expect("daslang claims the file");
    let implementations = graph
        .implementations("IShape", u32::MAX, 10)
        .expect("the name is defined");
    let implementors: Vec<_> = (implementations.found.iter())
        .map(|found| (found.symbol.qualified_name, found.depth))
        .collect();

    assert_eq!(
        implementors,
        [("shapes.ISolid", 1), ("Square", 1), ("Cube", 2)]
    );
}

#[test]
fn a_type_that_implements_an_interface_inherits_none_of_its_methods() {
    let source = "options gen2
require daslib/interfaces
[interface]
class ILogger {
    def flush() {
    }
}
[implements(ILogger)]
class Actor {
    def tick() {
        flush()
    }
}
";
    let engine = build(&[("a.das", source)]);
    let (_, graph) = engine.graph_of("a.das").expect("daslang claims the file");
    let callees = graph
        .callees("Actor.tick", Limits::new(1))
        .expect("the name is defined");

    assert_eq!(callees.reached.len(), 0);
}
