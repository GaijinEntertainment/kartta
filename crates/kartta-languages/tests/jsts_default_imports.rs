//! What a TypeScript bare call of a name a default import binds reaches: what the imported file exports as `default`,
//! else, where that is an expression, the file's own value of the imported name, else nothing, never a namesake
//! elsewhere in the tree; a member call through the name reaches no top-level namesake of that file.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Miss, Selector, confidence};
use tempfile::TempDir;

const BOX_VUE: &str = "<script setup lang=\"ts\">
const size = 1
const slots = defineSlots<{
  default?: (props: { size: number }) => unknown
}>()
</script>

<template>
  <div>{{ size }}</div>
</template>
";

const NAMESAKES: &str = "export type Box = {
  size: number
}

export function Card() {
  return 2
}
";

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["typescript", "tsx", "javascript", "vue"])
        .expect("the languages are known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn reached<'e>(engine: &'e Engine, path: &str, name: &str) -> Vec<(&'e str, u32, u8)> {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let callees = graph
        .callees(Selector::new(name, Some(path)), Limits::new(1))
        .expect("the name is defined");
    (callees.reached.iter())
        .map(|reached| (reached.symbol.file, reached.symbol.line, reached.confidence))
        .collect()
}

fn misses(engine: &Engine) -> Vec<(&str, Miss)> {
    let [(_, resolution)] = engine
        .resolution(usize::MAX)
        .try_into()
        .expect("one family");
    let mut misses: Vec<_> = (resolution.unbound.iter())
        .map(|unbound| (unbound.callee, unbound.miss))
        .collect();
    misses.sort_unstable();
    misses
}

#[test]
fn a_call_of_a_default_import_whose_file_exports_no_definition_binds_no_namesake() {
    let (_tree, engine) = build(&[
        ("src/Box.vue", BOX_VUE),
        (
            "src/a.tsx",
            "import Box from './Box.vue'\n\nexport function render() {\n  return <Box />\n}\n",
        ),
        ("src/card.ts", "export default { name: 'Card' }\n"),
        (
            "src/b.ts",
            "import Card from './card'\n\nexport function make() {\n  return Card()\n}\n",
        ),
        (
            "src/c.js",
            "import Card from './card'\n\nexport function deal() {\n  return Card()\n}\n",
        ),
        ("other/types.ts", NAMESAKES),
    ]);

    assert_eq!(reached(&engine, "src/a.tsx", "render"), []);
    assert_eq!(reached(&engine, "src/b.ts", "make"), []);
    assert_eq!(reached(&engine, "src/c.js", "deal"), []);
    assert_eq!(
        misses(&engine),
        [
            ("Box", Miss::NotExported),
            ("Card", Miss::NotExported),
            ("Card", Miss::NotExported)
        ]
    );
}

#[test]
fn a_call_of_a_default_import_binds_the_function_or_class_its_file_exports_as_default() {
    let (_tree, engine) = build(&[
        (
            "src/run.ts",
            "export default function () {\n  return 1\n}\n",
        ),
        ("src/shape.ts", "export default class {\n  size = 1\n}\n"),
        (
            "src/a.ts",
            "import start from './run'\nimport Shape from './shape'\n\n\
             export function go() {\n  return start()\n}\n\n\
             export function make() {\n  return new Shape()\n}\n",
        ),
        (
            "other/start.ts",
            "export function start() {\n  return 2\n}\n",
        ),
    ]);

    assert_eq!(
        reached(&engine, "src/a.ts", "go"),
        [("src/run.ts", 1, confidence::IMPORT)]
    );
    assert_eq!(
        reached(&engine, "src/a.ts", "make"),
        [("src/shape.ts", 1, confidence::IMPORT)]
    );
}

#[test]
fn a_call_of_a_default_import_binds_its_file_s_value_of_the_name_and_no_type() {
    let (_tree, engine) = build(&[
        (
            "src/ribbon.tsx",
            "const Ribbon = () => null\n\nexport default Ribbon\n",
        ),
        (
            "src/message.ts",
            "export type Message = {\n  text: string\n}\n\nconst message = () => 1\n\nexport default message\n",
        ),
        (
            "src/table.tsx",
            "import Ribbon from './ribbon'\nimport Message from './message'\n\n\
             export function render() {\n  return <Ribbon />\n}\n\n\
             export function notify() {\n  return Message()\n}\n",
        ),
        (
            "other/ribbon.ts",
            "export function Ribbon() {\n  return 2\n}\n",
        ),
    ]);

    assert_eq!(
        reached(&engine, "src/table.tsx", "render"),
        [("src/ribbon.tsx", 1, confidence::IMPORT)]
    );
    assert_eq!(
        reached(&engine, "src/table.tsx", "notify"),
        [("src/message.ts", 5, confidence::IMPORT)]
    );
}

#[test]
fn a_call_of_a_default_import_binds_the_definition_its_file_exports_as_default_by_another_name() {
    let (_tree, engine) = build(&[
        (
            "src/list.ts",
            "function answer() {\n  return 1\n}\n\nexport { answer as default }\n",
        ),
        (
            "src/declared.ts",
            "export function other() {\n  return 2\n}\n\nexport default function third() {\n  return 3\n}\n",
        ),
        ("src/handed.ts", "export { default } from './declared'\n"),
        (
            "src/user.ts",
            "import named from './list'\nimport other from './declared'\nimport far from './handed'\n\n\
             export function listed() {\n  return named()\n}\n\n\
             export function declared() {\n  return other()\n}\n\n\
             export function handed() {\n  return far()\n}\n",
        ),
    ]);

    for (caller, bound) in [
        ("listed", ("src/list.ts", 1, confidence::IMPORT)),
        ("declared", ("src/declared.ts", 5, confidence::IMPORT)),
        ("handed", ("src/declared.ts", 5, confidence::IMPORT)),
    ] {
        assert_eq!(reached(&engine, "src/user.ts", caller), [bound], "{caller}");
    }
}

#[test]
fn a_member_call_through_a_default_import_reaches_no_top_level_namesake_of_its_file() {
    let (_tree, engine) = build(&[
        (
            "src/node.ts",
            "export function check() {\n  return 1\n}\n\n\
             export default class Node {\n  check() {\n    return 2\n  }\n}\n",
        ),
        (
            "src/store.ts",
            "import Node from './node'\n\nexport function walk(node: Node) {\n  return node.check()\n}\n",
        ),
    ]);

    assert_eq!(
        reached(&engine, "src/store.ts", "walk"),
        [("src/node.ts", 6, confidence::RECEIVER)]
    );
}
