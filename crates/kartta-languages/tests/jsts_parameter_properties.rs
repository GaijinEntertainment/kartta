//! What a use of a field that a TypeScript constructor declares in its parameter list binds: the field of the class, as
//! one the class body declares, on `this`, on a value of the class and on `this` of a class below it.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{Access, BuildOptions, Engine, Selector, SiteQuery, confidence};
use tempfile::TempDir;

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(["typescript", "tsx", "javascript"])
        .expect("the languages are known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

/// The lines that use the member `name` of `path`, each with how it does and the confidence.
fn uses(engine: &Engine, path: &str, name: &str) -> Vec<(u32, Access, u8)> {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let references = graph
        .references(Selector::new(name, Some(path)), SiteQuery::new(usize::MAX))
        .expect("the name is defined");
    (references.sites.iter())
        .map(|site| (site.line, site.access, site.confidence))
        .collect()
}

#[test]
fn a_read_on_this_or_on_a_value_of_the_class_binds_the_field_the_constructor_declares() {
    let source = "export class Node1 {
  constructor(readonly resource: string, private depth: number) {}
  show() { return this.resource + this.depth; }
}
export class Plain {
  readonly label: string = \"\";
  show() { return this.label; }
}
export function read(n: Node1, p: Plain) { return n.resource + p.label; }
";
    let (_tree, engine) = build(&[("a.ts", source)]);

    let resource = uses(&engine, "a.ts", "Node1.resource");
    assert_eq!(
        resource.iter().map(|site| site.0).collect::<Vec<_>>(),
        [3, 9]
    );
    let label = uses(&engine, "a.ts", "Plain.label");
    let confidences = |sites: &[(u32, Access, u8)]| -> Vec<(Access, u8)> {
        sites.iter().map(|site| (site.1, site.2)).collect()
    };
    assert_eq!(confidences(&resource), confidences(&label));
    assert_eq!(uses(&engine, "a.ts", "Node1.depth").len(), 1);
}

#[test]
fn a_use_on_this_of_a_subclass_binds_the_field_the_parent_s_constructor_declares() {
    let base = "export class Base {\n  constructor(protected resource: string) {}\n}\n";
    let panel = "import { Base } from './base.js';
import { Other } from './other.js';

export class Panel extends Base {
  show(other: Other): string {
    this.resource = other.resource;
    return this.resource;
  }
}
";
    let other = "export class Other {\n  constructor(readonly resource: string) {}\n}\n";
    let (_tree, engine) = build(&[("base.ts", base), ("other.ts", other), ("panel.ts", panel)]);

    let lines = |path, name| -> Vec<(u32, Access)> {
        (uses(&engine, path, name).into_iter())
            .map(|(line, access, _)| (line, access))
            .collect()
    };
    assert_eq!(
        lines("base.ts", "Base.resource"),
        [(6, Access::Write), (7, Access::Read)]
    );
    assert_eq!(lines("other.ts", "Other.resource"), [(6, Access::Read)]);
}

#[test]
fn a_property_of_a_union_binds_the_field_one_type_declares_and_none_where_both_do() {
    let shapes = "export class Shape {\n  constructor(readonly sides: number) {}\n}\n
export class Square {\n  constructor(readonly sides: number, readonly edge: number) {}\n}\n
export function read(p: Shape | Square): number {\n  return 'edge' in p ? p.edge : p.sides;\n}\n";
    let (_tree, engine) = build(&[("shapes.ts", shapes)]);

    assert_eq!(
        uses(&engine, "shapes.ts", "Square.edge"),
        [(10, Access::Read, confidence::RECEIVER)]
    );
    assert_eq!(uses(&engine, "shapes.ts", "Shape.sides"), []);
    assert_eq!(uses(&engine, "shapes.ts", "Square.sides"), []);
}

#[test]
fn a_field_the_constructor_declares_is_judged_unused_only_where_it_holds_a_function() {
    let source = "export class Panel {
  constructor(
    private read: string,
    private unread: string,
    private called = () => 1,
    private uncalled = () => 2,
  ) {}
  show(): string {
    return this.read + this.called();
  }
}
";
    let (_tree, engine) = build(&[("panel.ts", source)]);
    let (_, graph) = engine
        .graph_of("panel.ts")
        .expect("a language claims the file");

    let unused = graph.dead_code(&[], None, usize::MAX);
    let names: Vec<&str> = (unused.found.iter())
        .map(|dead| dead.definition.qualified_name)
        .collect();
    assert_eq!(names, ["Panel.constructor", "Panel.uncalled", "Panel.show"]);
}
