//! What a TypeScript member call on what another call returns reaches: a member of the type that call's return
//! annotation spells, nothing where the graph holds no definition of that type, and never a namesake of another type in
//! the caller's file.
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
        [("src/shape.ts", "digest", confidence::INCLUDE)]
    );
}

#[test]
fn a_call_through_a_returned_type_the_graph_holds_keeps_the_tiers_of_its_name() {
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
                ("src/shape.ts", "area", confidence::INCLUDE),
                ("src/shape.ts", returning, confidence::INCLUDE),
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
        [("src/shape.ts", "digest", confidence::INCLUDE)]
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
            ("src/shape.ts", "made", confidence::INCLUDE),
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
            ("src/shape.ts", "made", confidence::RE_EXPORT),
        ]
    );
}
