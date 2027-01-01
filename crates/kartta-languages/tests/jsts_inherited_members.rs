//! What a TypeScript member call on a value of a known class or interface reaches where the type declares no member of
//! the name: the member of the nearest type above it, each parent the one its child's file declares or imports, and
//! never a namesake's; a type whose parent lies outside the tree hands on nothing.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;
use std::path::Path;
use std::time::Duration;

use kartta::{BuildOptions, Engine, Limits, Miss, Selector, confidence};
use tempfile::TempDir;

const SHAPE: &str = "export class Shape {\n  area(): number { return 1; }\n}\n";

const TILE: &str = "import { Shape } from \"./shape\";\nexport class Tile extends Shape {}\n";

const LABEL: &str = "export class Label {\n  area(): number { return 2; }\n}\n";

const LIST: &str = "import { Label } from \"./label\";
import { Tile } from \"./tile\";
export function sum(tile: Tile): number { return tile.area(); }
export function width(label: Label): number { return label.area(); }
export function made(): number { const tile = new Tile(); return tile.area(); }
";

fn write(tree: &Path, path: &str, source: &str) {
    let path = tree.join(path);
    fs::create_dir_all(path.parent().expect("a file has a directory"))
        .expect("the directory is made");
    fs::write(path, source).expect("the file is written");
}

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        write(tree.path(), path, source);
    }
    let languages = kartta_languages::select(["typescript", "tsx", "javascript"])
        .expect("the languages are known");
    let mut options = BuildOptions::default();
    options.stamps = true;
    let outcome = Engine::build(tree.path(), &options, languages, None).expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

/// What the call of `callee` in `function` of the file at `path` binds: a file, the member there and the confidence.
fn bound<'e>(
    engine: &'e Engine,
    path: &str,
    (function, callee): (&str, &str),
) -> Result<(&'e str, &'e str, u8), Miss> {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let sites = graph.call_sites(path).expect("the file is held");
    let site = (sites.iter())
        .find(|site| site.caller.name == function && site.callee == callee)
        .expect("the function makes the call");
    (site.binding).map(|(member, confidence)| (member.file, member.qualified_name, confidence))
}

const INHERITED: Result<(&str, &str, u8), Miss> =
    Ok(("shape.ts", "Shape.area", confidence::RECEIVER));

#[test]
fn a_call_on_a_type_without_the_member_binds_the_one_its_parent_declares() {
    let (_tree, engine) = build(&[
        ("shape.ts", SHAPE),
        ("tile.ts", TILE),
        ("label.ts", LABEL),
        ("list.ts", LIST),
    ]);

    assert_eq!(bound(&engine, "list.ts", ("sum", "area")), INHERITED);
    assert_eq!(bound(&engine, "list.ts", ("made", "area")), INHERITED);
    assert_eq!(
        bound(&engine, "list.ts", ("width", "area")),
        Ok(("label.ts", "Label.area", confidence::RECEIVER))
    );
}

#[test]
fn a_member_the_type_declares_itself_answers_ahead_of_its_parent_s() {
    let tile = "import { Shape } from \"./shape\";\n\
                export class Tile extends Shape {\n  area(): number { return 3; }\n}\n";
    let (_tree, engine) = build(&[
        ("shape.ts", SHAPE),
        ("tile.ts", tile),
        ("label.ts", LABEL),
        ("list.ts", LIST),
    ]);

    assert_eq!(
        bound(&engine, "list.ts", ("sum", "area")),
        Ok(("tile.ts", "Tile.area", confidence::RECEIVER))
    );
}

#[test]
fn a_parent_is_the_type_the_child_s_file_names_and_no_namesake() {
    let namesake = "export class Shape {\n  area(): number { return 4; }\n}\n";
    for tile in [
        TILE,
        "import { Shape as Base } from \"./shape\";\nexport class Tile extends Base {}\n",
        "import { Shape as Base } from \"./shape\";\nexport class Shape extends Base {}\n\
         export class Tile extends Shape {}\n",
        "import * as shapes from \"./shape\";\nexport class Tile extends shapes.Shape {}\n",
        "import { Shape } from \"./index\";\nexport class Tile extends Shape {}\n",
    ] {
        let (_tree, engine) = build(&[
            ("a/shape.ts", namesake),
            ("index.ts", "export * from \"./shape\";\n"),
            ("shape.ts", SHAPE),
            ("tile.ts", tile),
            ("label.ts", LABEL),
            ("list.ts", LIST),
        ]);

        assert_eq!(
            bound(&engine, "list.ts", ("sum", "area")),
            INHERITED,
            "{tile}"
        );
    }
}

#[test]
fn a_parent_written_through_a_namespace_import_lists_the_type_as_one_of_its_implementors() {
    let card = "import * as shapes from \"./shape\";\n\
                export class Card extends shapes.Shape {}\n";
    let (_tree, engine) = build(&[
        ("shape.ts", SHAPE),
        ("other.ts", SHAPE),
        (
            "nested.ts",
            "export namespace shapes {\n  export class Shape {}\n}\n",
        ),
        ("card.ts", card),
    ]);
    let (_, graph) = engine
        .graph_of("card.ts")
        .expect("a language claims the file");

    let found = ["shape.ts", "other.ts", "nested.ts"].map(|path| {
        let implementations = graph
            .implementations(Selector::new("Shape", Some(path)), 1, 10)
            .expect("the name selects a type");
        (implementations.found.iter())
            .map(|implementor| implementor.symbol.name)
            .collect::<Vec<&str>>()
    });

    assert_eq!(found, [vec!["Card"], vec![], vec![]]);
}

#[test]
fn a_type_whose_parent_lies_outside_the_tree_hands_on_nothing() {
    for tile in [
        "import { Shape } from \"shapes\";\nexport class Tile extends Shape {}\n",
        "export class Tile extends Shape {}\n",
    ] {
        let (_tree, engine) = build(&[
            ("shape.ts", SHAPE),
            ("tile.ts", tile),
            ("label.ts", LABEL),
            ("list.ts", LIST),
        ]);

        let inherited = bound(&engine, "list.ts", ("sum", "area"));
        assert!(
            !matches!(inherited, Ok((_, _, confidence)) if confidence >= confidence::SAME_FILE),
            "{tile}: {inherited:?}"
        );
    }
}

#[test]
fn an_interface_hands_on_the_members_of_each_interface_it_extends() {
    let log = "export interface ILogger {\n  info(message: string): void;\n}\n\n\
               export interface INamed {\n  title(): string;\n}\n\n\
               export interface ILogService extends ILogger, INamed {\n  level(): number;\n}\n";
    let user = "import { ILogService } from \"./log\";\n\n\
                export class Task {\n  constructor(private readonly log: ILogService) {}\n\n\
                \x20 run(): void {\n    this.log.info(this.log.title());\n  }\n}\n";
    let other = "export class Console {\n  info(message: string): void {}\n  title(): string { return \"\"; }\n}\n";
    let (_tree, engine) = build(&[("log.ts", log), ("user.ts", user), ("console.ts", other)]);

    assert_eq!(
        bound(&engine, "user.ts", ("run", "info")),
        Ok(("log.ts", "ILogger.info", confidence::RECEIVER))
    );
    assert_eq!(
        bound(&engine, "user.ts", ("run", "title")),
        Ok(("log.ts", "INamed.title", confidence::RECEIVER))
    );
}

#[test]
fn a_call_on_this_binds_the_member_a_parent_of_the_class_declares() {
    let tile = "import { Shape } from \"./shape\";\n\
                export class Tile extends Shape {\n  twice(): number { return 2 * this.area(); }\n}\n";
    let (_tree, engine) = build(&[("shape.ts", SHAPE), ("tile.ts", tile), ("label.ts", LABEL)]);

    assert_eq!(bound(&engine, "tile.ts", ("twice", "area")), INHERITED);
}

#[test]
fn two_types_that_name_each_other_as_parents_end_the_walk() {
    let ring = "export class Tile extends Ring {}\nexport class Ring extends Tile {}\n";
    let list = "import { Tile } from \"./tile\";\n\
                export function sum(tile: Tile): number { return tile.area(); }\n";
    let (_tree, engine) = build(&[("tile.ts", ring), ("list.ts", list)]);

    assert_eq!(
        bound(&engine, "list.ts", ("sum", "area")),
        Err(Miss::Undefined)
    );
}

#[test]
fn a_refresh_that_changes_the_file_a_parent_comes_from_answers_as_a_build() {
    let (tree, mut engine) = build(&[
        (
            "a/shape.ts",
            "export class Shape {\n  area(): number { return 4; }\n}\n",
        ),
        ("shape.ts", SHAPE),
        ("tile.ts", TILE),
        ("label.ts", LABEL),
        ("list.ts", LIST),
    ]);
    assert_eq!(bound(&engine, "list.ts", ("sum", "area")), INHERITED);

    // constraint: a refresh trusts a stamp only once its file last changed over two seconds before the walk began
    std::thread::sleep(Duration::from_millis(2100));
    write(
        tree.path(),
        "tile.ts",
        &TILE.replace("./shape", "./a/shape"),
    );
    let refresh = engine
        .refresh_paths(["tile.ts"], None)
        .expect("the refresh completes");

    assert_eq!(refresh.errors().count(), 0);
    assert_eq!(
        bound(&engine, "list.ts", ("sum", "area")),
        Ok(("a/shape.ts", "Shape.area", confidence::RECEIVER))
    );
}

#[test]
fn a_call_on_a_value_of_a_class_reaches_no_override_of_a_class_beside_it() {
    let (_tree, engine) = build(&[
        ("shape.ts", SHAPE),
        (
            "tile.ts",
            "import { Shape } from \"./shape\";\nexport class Tile extends Shape {}\n\
             export class Small extends Tile {\n  area(): number { return 3; }\n}\n\
             export class Round extends Shape {\n  area(): number { return 4; }\n}\n",
        ),
        (
            "list.ts",
            "import { Tile } from \"./tile\";\nexport function sum(tile: Tile): number { return tile.area(); }\n",
        ),
    ]);
    let (_, graph) = engine
        .graph_of("list.ts")
        .expect("a language claims the file");

    for (method, reached) in [("Small.area", vec!["sum"]), ("Round.area", vec![])] {
        let callers = graph
            .callers(Selector::new(method, None), Limits::new(1))
            .expect("the name is defined");
        let names: Vec<&str> = (callers.reached.iter())
            .map(|caller| caller.symbol.qualified_name)
            .collect();
        assert_eq!(names, reached, "{method}");
    }
}
