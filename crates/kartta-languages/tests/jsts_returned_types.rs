//! What a TypeScript member call on what another call returns reaches: a member of the type that call's return
//! annotation spells, nothing where the graph holds no definition of that type, and never a namesake of another type in
//! the caller's file.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Selector, confidence};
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
