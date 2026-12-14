//! What the count of arguments a TypeScript call passes binds: of the methods of its name that several types define,
//! the one whose parameters take the count, and among several that take it, those alone stay ambiguous.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Selector, confidence};
use tempfile::TempDir;

const BOX: &str = "export class Box {\n  size(): number {\n    return 1;\n  }\n}\n";

const GRID: &str = "export class Grid {\n  size(rows: number, cols: number): number {\n    \
                    return rows * cols;\n  }\n}\n";

const PAD: &str = "export class Pad {\n  size(rows: number, cols?: number, ...rest: number[]): number {\n    \
                   return rows;\n  }\n}\n";

const USE: &str = "export function measure(u: any, xs: number[]) {\n  const a = u.size();\n  \
                   const b = u.size(2, 3);\n  const c = u.size(...xs);\n  return a + b + c;\n}\n";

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

/// A caller as its name, the line of its call and the call's confidence.
type Caller = (String, u32, u8);

/// The callers of `name` defined in `path`, and the lines of the ambiguous calls the walk lists.
fn callers(engine: &Engine, path: &str, name: &str) -> (Vec<Caller>, Vec<u32>) {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let walk = graph
        .callers(
            Selector::new(name, Some(path)),
            Limits::new(1).with_ambiguous(20),
        )
        .expect("the name is defined");
    let reached = (walk.reached.iter())
        .map(|reached| {
            (
                reached.symbol.name.to_owned(),
                reached.line,
                reached.confidence,
            )
        })
        .collect();
    let ambiguous = walk.ambiguous_sites.iter().map(|site| site.line).collect();
    assert_eq!(walk.ambiguous, walk.ambiguous_sites.len());
    (reached, ambiguous)
}

#[test]
fn a_typescript_call_whose_count_one_method_of_its_name_takes_binds_it_as_that_method_alone_would()
{
    let (_alone, control) = build(&[("src/box.ts", BOX), ("src/use.ts", USE)]);
    let (bound_alone, _) = callers(&control, "src/box.ts", "Box.size");
    let tier = bound_alone
        .first()
        .expect("the one method of its name is bound")
        .2;

    let (_tree, engine) = build(&[
        ("src/box.ts", BOX),
        ("src/grid.ts", GRID),
        ("src/use.ts", USE),
    ]);

    assert_eq!(
        callers(&engine, "src/box.ts", "Box.size"),
        (vec![("measure".to_owned(), 2, tier)], vec![4])
    );
    assert_eq!(
        callers(&engine, "src/grid.ts", "Grid.size"),
        (vec![("measure".to_owned(), 3, tier)], vec![4])
    );
}

#[test]
fn a_typescript_call_binds_no_guess_where_a_definition_its_count_leaves_takes_any_number() {
    let (_tree, engine) = build(&[
        (
            "lib/sizes.js",
            "export function size(a, b) {\n  return a;\n}\n",
        ),
        ("src/grid.ts", GRID),
        ("src/use.ts", USE),
    ]);

    assert_eq!(callers(&engine, "lib/sizes.js", "size").0, []);
}

#[test]
fn a_typescript_member_call_whose_count_turns_its_own_file_s_method_away_binds_another_file_s_as_a_guess()
 {
    let (_tree, engine) = build(&[
        (
            "src/listener.ts",
            "export interface Listener {\n  listen(event: unknown, at?: number): void;\n}\n",
        ),
        (
            "src/stream.ts",
            "import type { Listener } from './listener';\n\nexport class Relay {\n  wire: any;\n  \
             listeners: Listener[] = [];\n\n  listen(callback: (data: unknown) => void): void {\n    \
             this.wire.listen((event: unknown) => callback(event), null);\n  }\n}\n",
        ),
    ]);

    assert_eq!(
        callers(&engine, "src/listener.ts", "Listener.listen").0,
        [("listen".to_owned(), 8, confidence::FIRST_PARTY)]
    );
}

#[test]
fn a_typescript_member_call_on_a_value_a_call_returns_binds_through_that_call_whatever_it_passes() {
    let (_tree, engine) = build(&[
        (
            "src/kartta.ts",
            "export class Kartta {\n  close(): void {}\n}\n\nexport function opened(path: string): Kartta {\n  \
             return new Kartta();\n}\n",
        ),
        (
            "src/use.ts",
            "import { opened } from './kartta';\n\nexport function stop() {\n  const kartta = opened('x');\n  \
             kartta.close();\n}\n",
        ),
    ]);

    assert_eq!(
        callers(&engine, "src/kartta.ts", "Kartta.close").0,
        [("stop".to_owned(), 5, confidence::RECEIVER)]
    );
}

#[test]
fn a_typescript_call_whose_count_several_methods_take_is_ambiguous_for_those_alone() {
    let (_tree, engine) = build(&[
        ("src/box.ts", BOX),
        ("src/grid.ts", GRID),
        ("src/pad.ts", PAD),
        ("src/use.ts", USE),
    ]);

    assert_eq!(callers(&engine, "src/box.ts", "Box.size").1, [4]);
    assert_eq!(callers(&engine, "src/grid.ts", "Grid.size").1, [3, 4]);
    assert_eq!(callers(&engine, "src/pad.ts", "Pad.size").1, [3, 4]);
}

#[test]
fn a_bare_typescript_call_whose_count_several_functions_take_is_ambiguous_for_those_alone() {
    let pick = |parameters: &str| {
        format!("export function pick({parameters}): number {{\n  return 1;\n}}\n")
    };
    let (_tree, engine) = build(&[
        ("src/one.ts", &pick("a: number")),
        ("src/two.ts", &pick("a: number, b: number")),
        ("src/pair.ts", &pick("a: number, b: number")),
        (
            "src/use.ts",
            "export function choose(xs: number[]) {\n  return pick(1, 2) + pick(...xs);\n}\n",
        ),
    ]);

    assert_eq!(callers(&engine, "src/one.ts", "pick").1, [2]);
    assert_eq!(callers(&engine, "src/two.ts", "pick").1, [2, 2]);
}
