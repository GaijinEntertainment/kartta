//! A JavaScript or TypeScript class's constructor runs only for its own class, so a derived class's constructor
//! overrides no base's, while its other methods do.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine};
use tempfile::TempDir;

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages =
        kartta_languages::select(["javascript", "typescript"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn overrides(engine: &Engine, path: &str, method: &str) -> Vec<String> {
    let (_, graph) = engine.graph_of(path).expect("the family claims the file");
    let overrides = graph
        .overrides(method, u32::MAX, 10)
        .expect("the method is defined");
    (overrides.found.iter())
        .map(|found| found.symbol.qualified_name.to_owned())
        .collect()
}

#[test]
fn a_derived_class_s_constructor_overrides_no_base_constructor_and_its_methods_do() {
    let (_tree, engine) = build(&[
        (
            "shape.js",
            "export class Shape {\n  constructor(size) { this.size = size; }\n  area() { return 0; }\n}\n",
        ),
        (
            "square.js",
            "import { Shape } from './shape.js';\nexport class Square extends Shape {\n  \
             constructor(size) { super(size); }\n  area() { return this.size * this.size; }\n}\n",
        ),
        (
            "widget.ts",
            "export class Widget {\n  constructor(public name: string) {}\n  draw(): void {}\n}\n\
             export class Button extends Widget {\n  constructor(name: string) { super(name); }\n  \
             draw(): void {}\n}\n",
        ),
    ]);

    assert_eq!(
        overrides(&engine, "shape.js", "Shape.area"),
        ["Square.area"]
    );
    assert_eq!(
        overrides(&engine, "shape.js", "Shape.constructor"),
        Vec::<&str>::new()
    );
    assert_eq!(
        overrides(&engine, "widget.ts", "Widget.draw"),
        ["Button.draw"]
    );
    assert_eq!(
        overrides(&engine, "widget.ts", "Widget.constructor"),
        Vec::<&str>::new()
    );
}
