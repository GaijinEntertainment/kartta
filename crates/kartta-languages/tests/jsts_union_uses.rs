//! What a TypeScript property read or written on a value a union annotates binds: the member of the one type of the
//! union that has it, and none where several do or where the graph holds no type of the union.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{Access, BuildOptions, Engine, Selector, SiteQuery, confidence};
use tempfile::TempDir;

const SHAPES: &str = "export class Shape {\n  sides = 4;\n}\n\n\
     export class Square {\n  edge = 1;\n}\n\n\
     export class Tile extends Shape {}\n\n\
     export class Kite extends Shape {\n  sides = 3;\n}\n\n\
     export class Circle {\n  sides = 0;\n}\n\n\
     export namespace geo {\n  export class Point {\n    sides = 1;\n  }\n}\n";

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

/// The functions that use the member `name` of `path`, each with how it does and the confidence.
fn users<'e>(engine: &'e Engine, path: &str, name: &str) -> Vec<(&'e str, Access, u8)> {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let references = graph
        .references(Selector::new(name, Some(path)), SiteQuery::new(usize::MAX))
        .expect("the name is defined");
    (references.sites.iter())
        .map(|site| (site.site_of.name, site.access, site.confidence))
        .collect()
}

/// The type whose `sides` the read of it binds on a parameter that `user.ts` annotates with `annotation`, with the
/// confidence. A read that binds none is listed among the uses that may mean `Shape.sides`.
fn bound_on(annotation: &str) -> Option<(&'static str, u8)> {
    let other = if annotation.contains("Other") {
        "import type { Shape as Other } from './other.js';\n"
    } else {
        ""
    };
    let user = format!(
        "{other}import type {{ Circle, Kite, Shape, Square, Tile, geo }} from './shapes.js';\n\
         import type {{ Shape as Renamed }} from './shapes.js';\nimport type {{ Remote }} from 'remote';\n\n\
         export function read(p: {annotation}) {{\n  return p.sides;\n}}\n"
    );
    let (_tree, engine) = build(&[
        ("other.ts", "export class Shape {\n  sides = 5;\n}\n"),
        ("shapes.ts", SHAPES),
        ("user.ts", &user),
    ]);
    let mut bound = [
        ("shapes.ts", "Shape"),
        ("shapes.ts", "Kite"),
        ("shapes.ts", "Circle"),
        ("shapes.ts", "Point"),
        ("other.ts", "Shape"),
    ]
    .into_iter()
    .filter_map(|(path, ty)| {
        let &(user, access, confidence) = users(&engine, path, &format!("{ty}.sides")).first()?;
        assert_eq!((user, access), ("read", Access::Read));
        Some((if path == "other.ts" { "other" } else { ty }, confidence))
    });
    let first = bound.next();
    assert_eq!(bound.next(), None, "{annotation}");
    let (_, graph) = engine
        .graph_of("shapes.ts")
        .expect("a language claims the file");
    let references = graph
        .references(
            Selector::new("Shape.sides", Some("shapes.ts")),
            SiteQuery::new(usize::MAX),
        )
        .expect("the name is defined");
    let listed: Vec<_> = (references.ambiguous_sites.iter())
        .map(|site| (site.site_of.name, site.access))
        .collect();
    let read = [("read", Access::Read)];
    assert_eq!(
        listed,
        if first.is_some() { &[][..] } else { &read },
        "{annotation}"
    );
    first
}

#[test]
fn a_property_read_or_written_on_a_union_binds_the_field_of_the_one_type_that_has_it() {
    let user = "import { Shape, Square } from './shapes.js';\n\n\
         export function read(p: Shape | undefined): number {\n  return p ? p.sides : 0;\n}\n\n\
         export function write(p: Shape | undefined): void {\n  if (p) {\n    p.sides = 5;\n  }\n}\n\n\
         export function held(all: Shape[]): number {\n  const found: Shape | undefined = all[0];\n  \
         return found?.sides ?? 0;\n}\n\n\
         export function either(p: Shape | Square): number {\n  return 'sides' in p ? p.sides : p.edge;\n}\n\n\
         export function asserted(p: Shape | undefined): number {\n  return p!.sides;\n}\n";
    let (_tree, engine) = build(&[("shapes.ts", SHAPES), ("user.ts", user)]);

    assert_eq!(
        users(&engine, "shapes.ts", "Shape.sides"),
        [
            ("read", Access::Read, confidence::RECEIVER),
            ("write", Access::Write, confidence::RECEIVER),
            ("held", Access::Read, confidence::RECEIVER),
            ("either", Access::Read, confidence::RECEIVER),
            ("asserted", Access::Read, confidence::RECEIVER),
        ]
    );
    assert_eq!(
        users(&engine, "shapes.ts", "Square.edge"),
        [("either", Access::Read, confidence::RECEIVER)]
    );
}

#[test]
fn a_property_on_a_union_names_each_type_as_a_property_on_that_type_alone_does() {
    for (annotation, bound) in [
        ("Shape", Some(("Shape", confidence::RECEIVER))),
        ("Shape | null", Some(("Shape", confidence::RECEIVER))),
        ("Shape | Remote", Some(("Shape", confidence::RECEIVER))),
        (
            "Shape | { sides: number }",
            Some(("Shape", confidence::RECEIVER)),
        ),
        ("Tile", Some(("Shape", confidence::SAME_FILE))),
        ("Tile | null", Some(("Shape", confidence::SAME_FILE))),
        ("geo.Point", Some(("Point", confidence::RECEIVER))),
        ("geo.Point | null", Some(("Point", confidence::RECEIVER))),
        ("Renamed | null", Some(("Shape", confidence::RECEIVER))),
        ("Other | null", Some(("other", confidence::RECEIVER))),
    ] {
        assert_eq!(bound_on(annotation), bound, "{annotation}");
    }
}

#[test]
fn a_property_that_several_types_of_a_union_have_binds_none_unless_they_share_the_member() {
    for annotation in [
        "Shape | Circle",
        "Shape | Kite",
        "Tile | Circle",
        "Renamed | Other",
        "Shape | Circle | null",
    ] {
        assert_eq!(bound_on(annotation), None, "{annotation}");
    }
    for annotation in ["Shape | Tile", "Tile | Shape", "Shape | Renamed"] {
        assert_eq!(
            bound_on(annotation),
            Some(("Shape", confidence::RECEIVER)),
            "{annotation}"
        );
    }
}

#[test]
fn a_property_on_a_union_of_no_type_that_has_it_binds_nothing() {
    for annotation in [
        "string | undefined",
        "Remote | undefined",
        "Remote | HTMLElement",
        "Square | null",
        "Readonly<Shape> | null",
    ] {
        assert_eq!(bound_on(annotation), None, "{annotation}");
    }
}
