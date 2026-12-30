//! What a call that binds a class's method reaches of the classes below it that a namespace, a module or another class
//! holds.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};

/// The qualified name of each callee of `caller` in a tree of `files` in `language`, with that of the method the call
/// reaches it through.
fn callees(language: &str, files: &[(&str, &str)], caller: &str) -> Vec<(String, Option<String>)> {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select([language]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    let (_, graph) = (outcome.engine.graph_of(files[0].0)).expect("the language claims the file");
    let walk = (graph.callees(caller, Limits::new(1))).expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| {
            let through = (reached.through.as_ref()).map(|it| it.qualified_name.to_owned());
            (reached.symbol.qualified_name.to_owned(), through)
        })
        .collect()
}

/// A call that binds `method` and reaches `overriding` through it, as [`callees`] lists them.
fn bound_and_through(method: &str, overriding: &str) -> [(String, Option<String>); 2] {
    [
        (method.to_owned(), None),
        (overriding.to_owned(), Some(method.to_owned())),
    ]
}

#[test]
fn a_typescript_call_reaches_the_override_of_a_class_in_a_namespace() {
    let source = "\
class Shape {
    run() { this.step(); }
    step() {}
}

namespace Round {
    export class Circle extends Shape {
        step() {}
    }
}
";

    assert_eq!(
        callees("typescript", &[("shape.ts", source)], "Shape.run"),
        bound_and_through("Shape.step", "Round.Circle.step")
    );
}

#[test]
fn a_call_a_name_alone_binds_to_an_interface_in_a_namespace_reaches_no_class_implementing_it() {
    let event = "\
export namespace Event {
    export interface Chain {
        map(each: (item: string) => void): void;
    }
    export class Chained implements Chain {
        map(each: (item: string) => void): void {}
    }
}
";
    let draw = "\
import { Event } from './event';

export function draw(items) {
    items.map(item => item);
}
";

    assert_eq!(
        callees(
            "typescript",
            &[("event.ts", event), ("draw.ts", draw)],
            "draw"
        ),
        [("Event.Chain.map".to_owned(), None)]
    );
}

#[test]
fn a_ruby_call_reaches_the_override_of_a_class_in_a_module() {
    let source = "\
module Geo
  class Shape
    def run
      step
    end

    def step
    end
  end

  class Round < Shape
    def step
    end
  end
end
";

    assert_eq!(
        callees("ruby", &[("shape.rb", source)], "Geo::Shape#run"),
        bound_and_through("Geo::Shape#step", "Geo::Round#step")
    );
}
