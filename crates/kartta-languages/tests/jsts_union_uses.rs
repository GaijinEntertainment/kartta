//! What a TypeScript property read or written on a value binds: the member of the type the value's annotation, its
//! field's or its cast names, or of the one type of a union that has it, and none where several do or where the graph
//! holds no type of the union.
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

/// Two types that each have `sides`, so that the name alone tells no owner.
const NAMESAKES: &str = "export class Shape {\n  sides = 4;\n\n  area(): number {\n    return 1;\n  }\n}\n\n\
     export class Square {\n  sides = 4;\n  edge = 1;\n}\n";

#[test]
fn a_property_on_a_field_of_this_binds_the_member_of_the_type_of_the_field() {
    let user = "import { Shape, Square, Shape as Renamed } from './shapes';\n\n\
         export class Holder<T> {\n  sure: Shape = new Shape();\n  shape?: Shape;\n  either: Shape | null = null;\n  \
         made = new Shape();\n  renamed!: Renamed;\n  both!: Shape | Square;\n  untyped;\n  text = '';\n  \
         generic!: T;\n  static sure: Square;\n\n  \
         read() { return this.sure.sides; }\n  \
         optional() { return this.shape?.sides; }\n  \
         union() { return this.either?.sides; }\n  \
         asserted() { return (this.shape!).sides; }\n  \
         write() { this.sure.sides = 5; }\n  \
         update() { this.sure.sides++; }\n  \
         constructed() { return this.made.sides; }\n  \
         imported() { return this.renamed.sides; }\n  \
         ambiguous() { return this.both.sides; }\n  \
         unknown() { return [this.untyped.sides, this.text.sides, this.generic.sides, this.missing.sides]; }\n  \
         rebound() { return function () { return this.sure.sides; }; }\n  \
         static side() { return this.sure.sides; }\n}\n\n\
         export class Kept {\n  constructor(private readonly kept: Shape) {}\n\n  \
         parameter() { return this.kept.sides; }\n}\n\n\
         export class Below extends Holder<Shape> {\n  sure: Square;\n\n  \
         again() { return this.sure.sides; }\n}\n";
    let (_tree, engine) = build(&[("shapes.ts", NAMESAKES), ("user.ts", user)]);

    assert_eq!(
        users(&engine, "shapes.ts", "Shape.sides"),
        [
            ("read", Access::Read, confidence::RECEIVER),
            ("optional", Access::Read, confidence::RECEIVER),
            ("union", Access::Read, confidence::RECEIVER),
            ("asserted", Access::Read, confidence::RECEIVER),
            ("write", Access::Write, confidence::RECEIVER),
            ("update", Access::Update, confidence::RECEIVER),
            ("constructed", Access::Read, confidence::RECEIVER),
            ("imported", Access::Read, confidence::RECEIVER),
            ("parameter", Access::Read, confidence::RECEIVER),
        ]
    );
    assert_eq!(
        users(&engine, "shapes.ts", "Square.sides"),
        [
            ("side", Access::Read, confidence::RECEIVER),
            ("again", Access::Read, confidence::RECEIVER),
        ]
    );
}

#[test]
fn a_property_on_a_cast_binds_the_member_of_the_type_the_cast_names() {
    let user = "import { Shape, Square } from './shapes';\n\n\
         export function cast(p: unknown) { return (p as Shape).sides; }\n\
         export function angle(p: unknown) { return (<Shape>p).sides; }\n\
         export function castWrite(p: unknown) { (p as Shape).sides = 5; }\n\
         export function castUnion(p: unknown) { return (p as Shape | undefined)?.sides; }\n\
         export function parentheses(p: Shape) { return (p).sides; }\n\
         export function twice(p: Square) { return (p as unknown as Shape)!.sides; }\n\
         export function noted(p: unknown) { return (p /* one */ as /* two */ Shape).sides; }\n\
         export function angleNoted(p: unknown) { return (</* one */ Shape>p).sides; }\n\
         export function parenthesesNoted(p: Shape) { return (/* one */ p).sides; }\n\
         export function control(p: Shape) { return p.sides; }\n\
         export function several(p: unknown) { return (p as Shape | Square).sides; }\n\
         export function erased(p: Shape) {\n  \
         return [(p as any).sides, (p as unknown).sides, (p as { sides: number }).sides, (p as const).sides];\n}\n\
         export function generic<T>(p: Shape) { return (p as T).sides; }\n";
    let (_tree, engine) = build(&[("shapes.ts", NAMESAKES), ("user.ts", user)]);

    assert_eq!(
        users(&engine, "shapes.ts", "Shape.sides"),
        [
            ("cast", Access::Read, confidence::RECEIVER),
            ("angle", Access::Read, confidence::RECEIVER),
            ("castWrite", Access::Write, confidence::RECEIVER),
            ("castUnion", Access::Read, confidence::RECEIVER),
            ("parentheses", Access::Read, confidence::RECEIVER),
            ("twice", Access::Read, confidence::RECEIVER),
            ("noted", Access::Read, confidence::RECEIVER),
            ("angleNoted", Access::Read, confidence::RECEIVER),
            ("parenthesesNoted", Access::Read, confidence::RECEIVER),
            ("control", Access::Read, confidence::RECEIVER),
        ]
    );
    assert_eq!(users(&engine, "shapes.ts", "Square.sides"), []);
}

/// The functions that give a value of one of [`NAMESAKES`], in a file whose reader imports none of the types.
const MAKERS: &str = "import { Shape as Renamed, Shape, Square } from './shapes';\nimport { Remote } from 'remote';\n\n\
     export function find(id: string): Shape {\n  return new Shape();\n}\n\n\
     export async function load(): Promise<Shape> {\n  return new Shape();\n}\n\n\
     export function maybe(): Shape | undefined {\n  return undefined;\n}\n\n\
     export function renamed(): Renamed {\n  return new Shape();\n}\n\n\
     export function either(): Shape | Square {\n  return new Shape();\n}\n\n\
     export function untyped() {\n  return new Shape();\n}\n\n\
     export function text(): string {\n  return '';\n}\n\n\
     export function remote(): Remote {\n  return new Remote();\n}\n\n\
     export class Store {\n  child(): Shape {\n    return new Shape();\n  }\n}\n\n\
     export function open(): Store {\n  return new Store();\n}\n";

#[test]
fn a_property_on_the_result_of_a_call_binds_the_member_of_the_type_the_call_returns() {
    let user = "import { either, find, load, maybe, open, remote, renamed, Store, text, untyped } from './makers';\n\n\
         class Shape {\n  sides = 0;\n}\n\n\
         export function use(id: string) {\n  const found = find(id);\n  return found.sides;\n}\n\
         export function write(id: string) {\n  const found = find(id);\n  found.sides = 5;\n}\n\
         export async function awaited() {\n  const found = await load();\n  return found.sides;\n}\n\
         export function asserted(id: string) {\n  const found = find(id)!;\n  return found.sides;\n}\n\
         export function chained() {\n  const found = open().child();\n  return found.sides;\n}\n\
         export function optional() {\n  const found = maybe();\n  return found?.sides;\n}\n\
         export function aliased() {\n  const found = renamed();\n  return found.sides;\n}\n\
         export function direct(id: string) {\n  return find(id).sides;\n}\n\
         export async function parentheses() {\n  return (await load()).sides;\n}\n\
         export function method(store: Store) {\n  const found = store.child();\n  return found.sides;\n}\n\
         export class Kept {\n  held = open().child();\n\n  field() {\n    return this.held.sides;\n  }\n}\n\
         export function none(find: () => Shape) {\n  const promised = load();\n  const both = either();\n  \
         const inferred = untyped();\n  const word = text();\n  const outside = remote();\n  const local = find();\n  \
         return [promised.sides, both.sides, inferred.sides, word.sides, outside.sides, local.sides];\n}\n";
    let (_tree, engine) = build(&[
        ("shapes.ts", NAMESAKES),
        ("makers.ts", MAKERS),
        ("user.ts", user),
    ]);

    assert_eq!(
        users(&engine, "shapes.ts", "Shape.sides"),
        [
            ("use", Access::Read, confidence::RECEIVER),
            ("write", Access::Write, confidence::RECEIVER),
            ("awaited", Access::Read, confidence::RECEIVER),
            ("asserted", Access::Read, confidence::RECEIVER),
            ("chained", Access::Read, confidence::RECEIVER),
            ("optional", Access::Read, confidence::RECEIVER),
            ("aliased", Access::Read, confidence::RECEIVER),
            ("direct", Access::Read, confidence::RECEIVER),
            ("parentheses", Access::Read, confidence::RECEIVER),
            ("method", Access::Read, confidence::RECEIVER),
            ("field", Access::Read, confidence::RECEIVER),
        ]
    );
    assert_eq!(users(&engine, "shapes.ts", "Square.sides"), []);
    assert_eq!(users(&engine, "user.ts", "Shape.sides"), []);
}
