//! What a TypeScript member call on what another call returns reaches: a member of the one type that call's return
//! annotation names and that declares it, nothing where the annotation is one type the graph holds no definition of,
//! and never a namesake of another type in the caller's file.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Miss, Selector, confidence};
use tempfile::TempDir;

const SHAPE: &str = "export class Shape {\n\
     \x20 toString(): string {\n    return '';\n  }\n\n\
     \x20 area(): number {\n    return 0;\n  }\n\
     }\n\n\
     export type Outline = Shape;\n\n\
     export namespace geo {\n  export type Contour = Shape;\n}\n\n\
     export function made(): Shape {\n  return new Shape();\n}\n\n\
     export function outlined(): Outline {\n  return new Shape();\n}\n\n\
     export function contoured(): geo.Contour {\n  return new Shape();\n}\n\n\
     export function digest(input: string): Buffer {\n  return Buffer.from(input);\n}\n";

const HASH: &str = "export class Hash {\n  toString(): string {\n    return '';\n  }\n}\n\n";

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["typescript", "tsx", "javascript"])
        .expect("the languages are known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn reached<'e>(engine: &'e Engine, path: &str, name: &str) -> Vec<(&'e str, &'e str, u8)> {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let callees = graph
        .callees(Selector::new(name, Some(path)), Limits::new(1))
        .expect("the name is defined");
    (callees.reached.iter())
        .map(|reached| (reached.symbol.file, reached.symbol.name, reached.confidence))
        .collect()
}

#[test]
fn a_call_on_a_local_a_call_initializes_binds_no_method_of_a_type_outside_the_graph() {
    let held = format!(
        "import {{ digest }} from './shape';\n\n{HASH}\
         export function held(input: string): string {{\n\
         \x20 const bytes = digest(input);\n  return bytes.toString('hex');\n}}\n"
    );
    let (_tree, engine) = build(&[("src/shape.ts", SHAPE), ("src/held.ts", &held)]);

    assert_eq!(
        reached(&engine, "src/held.ts", "held"),
        [("src/shape.ts", "digest", confidence::IMPORT)]
    );
}

#[test]
fn a_call_through_a_returned_alias_binds_the_member_of_the_type_it_names() {
    let (_tree, engine) = build(&[
        ("src/shape.ts", SHAPE),
        (
            "src/trace.ts",
            "import { contoured, outlined } from './shape';\n\n\
             export function traced(): number {\n  const outline = outlined();\n  return outline.area();\n}\n\n\
             export function bounded(): number {\n  const contour = contoured();\n  return contour.area();\n}\n",
        ),
    ]);

    for (caller, returning) in [("traced", "outlined"), ("bounded", "contoured")] {
        assert_eq!(
            reached(&engine, "src/trace.ts", caller),
            [
                ("src/shape.ts", "area", confidence::RECEIVER),
                ("src/shape.ts", returning, confidence::IMPORT),
            ]
        );
    }
}

#[test]
fn a_call_on_the_result_of_a_function_an_alias_of_its_argument_types_binds_no_namesake() {
    let forward = "export function defined<T>(value: T): NonNullable<T> {\n\
                   \x20 if (value != null) return value;\n  throw new Error();\n}\n\n\
                   export class Panel {\n  child = { repaint(): void {} };\n\n\
                   \x20 repaint(): void {\n    defined(this.child).repaint();\n  }\n}\n";
    let (_tree, engine) = build(&[("src/forward.ts", forward)]);

    let (_, graph) = engine
        .graph_of("src/forward.ts")
        .expect("a language claims the file");
    let sites = graph
        .call_sites("src/forward.ts")
        .expect("the file is held");
    let bound: Vec<_> = (sites.iter())
        .filter(|site| site.callee == "repaint")
        .map(|site| {
            site.binding
                .map(|(method, confidence)| (method.qualified_name, confidence))
        })
        .collect();
    assert_eq!(bound, [Err(Miss::NotAdmitted)]);
}

#[test]
fn a_call_on_a_call_s_result_binds_no_method_of_another_type_in_its_file() {
    let hex = format!(
        "import {{ digest }} from './shape';\n\n{HASH}\
         export function hex(input: string): string {{\n  return digest(input).toString('hex');\n}}\n"
    );
    let (_tree, engine) = build(&[("src/shape.ts", SHAPE), ("src/hex.ts", &hex)]);

    assert_eq!(
        reached(&engine, "src/hex.ts", "hex"),
        [("src/shape.ts", "digest", confidence::IMPORT)]
    );
}

#[test]
fn a_call_on_a_value_of_no_known_type_binds_a_definition_of_its_file_as_likely_at_most() {
    let menu = "export const menu = {\n\
                \x20 unfold(): number {\n    return 1;\n  },\n\
                \x20 toggle(): number {\n    return this.unfold();\n  },\n\
                };\n";
    let (_tree, engine) = build(&[
        ("src/menu.ts", menu),
        (
            "src/box.ts",
            "import $ from 'jquery';\n\n\
         export class Box {\n\
         \x20 contents(): number {\n    return 1;\n  }\n\n\
         \x20 count(el: string): number {\n    return $(el).contents();\n  }\n\n\
         \x20 size(): number {\n    return this.contents();\n  }\n\
         }\n\n\
         export function pick(el: string): number {\n  return $(el).contents();\n}\n\n\
         export function sized(box: Box): number {\n  return box.contents();\n}\n",
        ),
    ]);

    for (caller, bound) in [
        ("pick", confidence::UNIQUE),
        ("count", confidence::FIRST_PARTY),
        ("size", confidence::RECEIVER),
        ("sized", confidence::RECEIVER),
    ] {
        assert_eq!(
            reached(&engine, "src/box.ts", caller),
            [("src/box.ts", "contents", bound)],
            "{caller}"
        );
    }
    assert_eq!(
        reached(&engine, "src/menu.ts", "toggle"),
        [("src/menu.ts", "unfold", confidence::UNIQUE)]
    );
}

#[test]
fn a_call_on_the_result_of_a_function_a_body_declares_reads_no_namesake_s_return_type() {
    let (_tree, engine) = build(&[
        ("src/shape.ts", SHAPE),
        (
            "src/circle.ts",
            "export class Circle {\n  area(): number {\n    return 1;\n  }\n}\n\n\
             export function helper(): Circle {\n  return new Circle();\n}\n",
        ),
        (
            "src/outer.ts",
            "import { Shape } from './shape';\n\n\
             export function outer(): number {\n\
             \x20 function helper(): Shape {\n    return new Shape();\n  }\n\
             \x20 return helper().area();\n}\n",
        ),
    ]);

    let reached = reached(&engine, "src/outer.ts", "outer");
    assert!(reached.contains(&("src/outer.ts", "helper", confidence::SAME_FILE)));
    assert!(
        !reached.iter().any(|&(file, _, _)| file == "src/circle.ts"),
        "{reached:?}"
    );
}

#[test]
fn a_call_on_a_call_s_result_binds_the_method_of_the_type_the_call_returns() {
    let (_tree, engine) = build(&[
        ("src/shape.ts", SHAPE),
        (
            "src/measure.ts",
            "import { made } from './shape';\n\n\
             export class Circle {\n  area(): number {\n    return 1;\n  }\n}\n\n\
             export function measure(): number {\n  return made().area();\n}\n",
        ),
    ]);

    assert_eq!(
        reached(&engine, "src/measure.ts", "measure"),
        [
            ("src/shape.ts", "area", confidence::RECEIVER),
            ("src/shape.ts", "made", confidence::IMPORT),
        ]
    );
}

#[test]
fn a_call_on_a_bare_call_s_result_reads_the_type_of_the_export_and_not_of_a_function_a_body_declares()
 {
    let (_tree, engine) = build(&[
        ("src/shape.ts", SHAPE),
        (
            "src/circle.ts",
            "export class Circle {\n  area(): number {\n    return 1;\n  }\n}\n\n\
             export function maker() {\n  return { made };\n  \
             function made(): Circle {\n    return new Circle();\n  }\n}\n",
        ),
        (
            "src/barrel.ts",
            "export * from './circle';\nexport * from './shape';\n",
        ),
        (
            "src/measure.ts",
            "import { made } from './barrel';\n\n\
             export function measure(): number {\n  return made().area();\n}\n",
        ),
    ]);

    assert_eq!(
        reached(&engine, "src/measure.ts", "measure"),
        [
            ("src/shape.ts", "area", confidence::RECEIVER),
            ("src/shape.ts", "made", confidence::IMPORT),
        ]
    );
}

/// The `Circle.area` of a caller's file, a namesake of the method of each type the functions of [`FIND`] return.
const CIRCLE: &str = "export class Circle {\n  area(): string {\n    return '';\n  }\n}\n\n";

const FIND: &str = "import type { Shape } from './shape';\nimport type { Board as Panel } from './board';\n\
     import type { Remote } from 'remote';\n\n\
     export function find(): Shape | undefined {}\n\
     export async function load(): Promise<Shape | null> {}\n\
     export function mixed<T>(value: T): T | Shape {}\n\
     export function either(): Shape | Panel {}\n\
     export function panel(): Panel | null {}\n\
     export function finder(): Finder | undefined {}\n\
     export function remote(): Remote | undefined {}\n\
     export function element(): HTMLElement | null {}\n\
     export function text(): string | undefined {}\n\
     export function untyped() {}\n\
     export class Finder {\n  next(): Shape | null {}\n  other(): Shape | Panel {}\n}\n";

const BOARD: &str = "export class Board {\n  area(): number {\n    return 2;\n  }\n}\n";

/// What the call of `area` in `body` binds, as [`area_after`] gives it, where the file imports the functions of
/// [`FIND`].
fn area_in(body: &str) -> Result<(String, u8), Miss> {
    let names = "either, element, find, finder, load, mixed, panel, remote, text, untyped";
    area_after(FIND, names, body)
}

/// What the call of `area` in `body`, a function's of a file that declares [`CIRCLE`] and imports `names` from a file
/// of the text `find`, binds, as the method's qualified name and the confidence, or why it binds none.
fn area_after(find: &str, names: &str, body: &str) -> Result<(String, u8), Miss> {
    let user = format!(
        "import {{ {names} }} from './find';\n\n{CIRCLE}export async function user() {{\n  {body}\n}}\n"
    );
    let (_tree, engine) = build(&[
        ("src/shape.ts", SHAPE),
        ("src/board.ts", BOARD),
        ("src/find.ts", find),
        ("src/user.ts", &user),
    ]);
    let (_, graph) = engine
        .graph_of("src/user.ts")
        .expect("a language claims the file");
    let sites = graph.call_sites("src/user.ts").expect("the file is held");
    let area = (sites.iter())
        .find(|site| site.callee == "area")
        .expect("the body calls the method");
    area.binding
        .map(|(method, confidence)| (method.qualified_name.to_owned(), confidence))
}

#[test]
fn a_call_on_the_result_of_a_function_that_returns_a_union_binds_the_method_of_its_one_type() {
    for (body, method) in [
        ("return find()?.area();", "Shape.area"),
        (
            "const found = find();\n  return found ? found.area() : 0;",
            "Shape.area",
        ),
        (
            "const found = await load();\n  return found ? found.area() : 0;",
            "Shape.area",
        ),
        ("return find()!.area();", "Shape.area"),
        ("return (find()!).area();", "Shape.area"),
        ("return (await load())!.area();", "Shape.area"),
        (
            "const found = find()!;\n  return found.area();",
            "Shape.area",
        ),
        ("return finder()!.next()!.area();", "Shape.area"),
        ("return mixed(1).area();", "Shape.area"),
        ("return finder()?.next()?.area();", "Shape.area"),
        ("return panel()?.area();", "Board.area"),
    ] {
        assert_eq!(
            area_in(body),
            Ok((method.to_owned(), confidence::RECEIVER)),
            "{body}"
        );
    }
}

#[test]
fn a_call_on_an_awaited_union_binds_where_no_other_annotation_spells_the_union() {
    let find = "import type { Shape } from './shape';\n\n\
                export async function load(): Promise<Shape | null> {}\n";
    for body in [
        "return (await load())?.area();",
        "return (await load())!.area();",
        "const found = await load();\n  return found?.area();",
    ] {
        assert_eq!(
            area_after(find, "load", body),
            Ok(("Shape.area".to_owned(), confidence::RECEIVER)),
            "{body}"
        );
    }
}

#[test]
fn a_returned_union_names_the_type_the_function_s_file_reaches_and_no_namesake_of_the_caller_s_file()
 {
    let user = "import { find } from './find';\n\n\
                export class Shape {\n  area(): string {\n    return '';\n  }\n}\n\n\
                export function user() {\n  return find()?.area();\n}\n";
    let (_tree, engine) = build(&[
        ("src/shape.ts", SHAPE),
        ("src/board.ts", BOARD),
        ("src/find.ts", FIND),
        ("src/user.ts", user),
    ]);

    assert_eq!(
        reached(&engine, "src/user.ts", "user"),
        [
            ("src/find.ts", "find", confidence::IMPORT),
            ("src/shape.ts", "area", confidence::RECEIVER),
        ]
    );
}

#[test]
fn a_union_that_a_function_of_the_caller_s_file_returns_names_the_type_the_file_imports() {
    let user = "import type { Shape } from './types/shape';\nimport type * as api from 'api';\n\n\
                function find(): Shape | undefined {}\n\
                function open(): api.Shape | undefined {}\n\n\
                export function imported() {\n  return find()?.area();\n}\n\n\
                export function ambient() {\n  return open()?.area();\n}\n";
    let api = "declare module 'api' {\n  export class Shape {\n    area(): number;\n  }\n}\n";
    let (_tree, engine) = build(&[
        ("api/index.d.ts", api),
        ("lib/shape.ts", SHAPE),
        ("src/types/shape.ts", SHAPE),
        ("src/user.ts", user),
    ]);

    for (caller, declaring) in [
        ("imported", "src/types/shape.ts"),
        ("ambient", "api/index.d.ts"),
    ] {
        let reached = reached(&engine, "src/user.ts", caller);
        assert!(
            reached.contains(&(declaring, "area", confidence::RECEIVER)),
            "{caller} {reached:?}"
        );
        assert_eq!(reached.len(), 2, "{caller} {reached:?}");
    }
}

#[test]
fn a_call_on_a_returned_union_of_several_types_that_declare_the_method_is_ambiguous_among_those() {
    for body in [
        "return either().area();",
        "return finder()?.other().area();",
    ] {
        assert_eq!(area_in(body), Err(Miss::Ambiguous), "{body}");
    }

    let namesake = CIRCLE.replace("Circle", "Shape");
    let user = format!(
        "import {{ either }} from './find';\n\n{namesake}export function user() {{\n  return either().area();\n}}\n"
    );
    let (_tree, engine) = build(&[
        ("src/shape.ts", SHAPE),
        ("src/board.ts", BOARD),
        ("src/find.ts", FIND),
        ("src/user.ts", &user),
    ]);
    let ambiguous = |path: &str, name: &str| {
        let (_, graph) = engine.graph_of(path).expect("a language claims the file");
        let walk = graph
            .callers(
                Selector::new(name, Some(path)),
                Limits::new(1).with_ambiguous(10),
            )
            .expect("the name is defined");
        assert!(walk.reached.is_empty(), "{name}");
        walk.ambiguous
    };
    assert_eq!(ambiguous("src/shape.ts", "Shape.area"), 1);
    assert_eq!(ambiguous("src/board.ts", "Board.area"), 1);
    assert_eq!(ambiguous("src/user.ts", "Shape.area"), 0);
}

#[test]
fn a_call_on_a_returned_union_of_no_type_the_graph_holds_binds_nothing() {
    for body in [
        "return remote()?.area();",
        "const found = remote();\n  return found?.area();",
        "return element()?.area();",
    ] {
        assert_eq!(area_in(body), Err(Miss::NotAdmitted), "{body}");
    }
}

#[test]
fn a_call_on_a_result_whose_path_reaches_no_type_binds_as_on_a_value_of_no_known_type() {
    for body in [
        "return untyped().area();",
        "return text()?.area();",
        "return either().next().area();",
    ] {
        assert_eq!(
            area_in(body),
            Ok(("Circle.area".to_owned(), confidence::UNIQUE)),
            "{body}"
        );
    }
}

#[test]
fn a_call_on_a_returned_union_of_a_type_without_the_method_binds_no_namesake_of_the_caller_s_file()
{
    assert_eq!(area_in("return finder()?.area();"), Err(Miss::NotAdmitted));
}

#[test]
fn a_call_on_a_returned_union_binds_a_method_its_type_inherits_from_the_caller_s_file() {
    let user = "import { open } from './open';\n\n\
                export class Shape {\n  area(): number {\n    return 1;\n  }\n}\n\n\
                export function user() {\n  return open()?.area();\n}\n";
    let tile = "import { Shape } from './user';\n\n\
                export class Tile extends Shape {}\n";
    let open = "import type { Tile as Panel } from './tile';\n\n\
                export function open(): Panel | null {}\n";
    let (_tree, engine) = build(&[
        ("src/tile.ts", tile),
        ("src/open.ts", open),
        ("src/user.ts", user),
    ]);

    assert_eq!(
        reached(&engine, "src/user.ts", "user"),
        [
            ("src/open.ts", "open", confidence::IMPORT),
            ("src/user.ts", "area", confidence::SAME_FILE),
        ]
    );
}

/// The class `Api` of a file, whose methods bear the names of those of every other such file, beside one `Part`.
const API: &str = "import { Part } from './part';\n\n\
     export class Api {\n  part(): Part {\n    return new Part();\n  }\n\n\
     \x20 run(): number {\n    return 1;\n  }\n}\n\n\
     export function opened(): Api {\n  return new Api();\n}\n";

const PART: &str = "export class Part {\n  run(): number {\n    return 1;\n  }\n}\n";

#[test]
fn a_call_on_a_result_binds_the_member_of_the_type_that_the_function_s_file_imports() {
    for module in ["one", "two"] {
        let user = format!(
            "import {{ Api }} from '../{module}/api';\nimport * as lib from '../{module}/api';\n\
             import {{ handed, held }} from './hand';\nimport {{ Part }} from './part';\n\n\
             export function make(): Api {{\n  return new Api();\n}}\n\n\
             export function returned() {{\n  return make().run();\n}}\n\n\
             export function chained(api: Api) {{\n  return api.part().run();\n}}\n\n\
             export function constructed() {{\n  const api = new Api();\n  return api.part().run();\n}}\n\n\
             export function named() {{\n  return lib.opened().run();\n}}\n\n\
             export function elsewhere() {{\n  return handed().part().run();\n}}\n\n\
             export function shadowed(part: Part) {{\n  class Api {{\n    run() {{}}\n  }}\n\
             \x20 return make().run();\n}}\n\n\
             export function namespaced() {{\n  return held.make().run();\n}}\n"
        );
        let hand = format!(
            "import {{ Api as Held }} from '../{module}/api';\n\n\
             export function handed(): Held {{\n  return new Held();\n}}\n\n\
             export namespace held {{\n  export class Held {{\n    run() {{}}\n  }}\n\n\
             \x20 export function make(): Held {{\n    return new Held();\n  }}\n}}\n"
        );
        let namesake = "import { Part } from './part';\n\n\
                        export class lib {\n  static opened(): Part {\n    return new Part();\n  }\n}\n";
        let (_tree, engine) = build(&[
            ("one/api.ts", API),
            ("one/part.ts", PART),
            ("two/api.ts", API),
            ("two/part.ts", PART),
            ("app/hand.ts", &hand),
            ("app/lib.ts", namesake),
            ("app/part.ts", PART),
            ("app/user.ts", &user),
        ]);
        let (_, graph) = engine
            .graph_of("app/user.ts")
            .expect("a language claims the file");
        let sites = graph.call_sites("app/user.ts").expect("the file is held");

        let [api, part] = ["api", "part"].map(|name| format!("{module}/{name}.ts"));
        for (caller, file, member) in [
            ("returned", api.as_str(), "Api.run"),
            ("chained", &part, "Part.run"),
            ("constructed", &part, "Part.run"),
            ("named", &api, "Api.run"),
            ("elsewhere", &part, "Part.run"),
            ("shadowed", &api, "Api.run"),
            ("namespaced", "app/hand.ts", "held.Held.run"),
        ] {
            let site = (sites.iter())
                .find(|site| site.caller.name == caller && site.callee == "run")
                .expect("the function makes the call");
            assert_eq!(
                site.binding
                    .map(|(held, confidence)| (held.file, held.qualified_name, confidence)),
                Ok((file, member, confidence::RECEIVER)),
                "{caller}"
            );
        }
    }
}

#[test]
fn a_call_on_the_result_of_a_function_the_name_alone_finds_is_as_likely_as_that_function() {
    let (_tree, engine) = build(&[
        ("one/api.ts", API),
        (
            "app/user.ts",
            "export function user() {\n  return opened().run();\n}\n",
        ),
    ]);

    assert_eq!(
        reached(&engine, "app/user.ts", "user"),
        [
            ("one/api.ts", "run", confidence::UNIQUE),
            ("one/api.ts", "opened", confidence::UNIQUE),
        ]
    );
}
