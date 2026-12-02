//! What a TypeScript or JavaScript bare call reaches by its name alone of the top-level definitions of other files: a
//! module, a Vue component or a generated bundle keeps those it does not export, so they neither bind such a call nor
//! make it ambiguous, while a script shares its top-level names with every other script, an export may be what an
//! unresolved import names, and a call of a value or on one may reach a kept definition through the value.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;
use std::time::Duration;

use kartta::{BuildOptions, Engine, Limits};
use tempfile::TempDir;

const SHARED: &str = "export function isExternal(path: string): boolean {
  return path.startsWith('http')
}
";

const CALLER: &str = "import { isExternal } from '../missing'

export function check(href: string): boolean {
  return isExternal(href)
}
";

const KEPT: &str = "function isExternal(path: string): boolean {
  return path === ''
}
export const shown = isExternal('a')
";

const COMPONENT: &str = "<script setup lang=\"ts\">
const isExternal = (href: string) => href.length > 0
</script>

<template>
  <a v-if=\"isExternal('x')\">x</a>
</template>
";

const BUNDLED: &str = "function isExternal(p){return!p}
";

const EXPORTED: &str = "export function isExternal(path: string): boolean {
  return path === ''
}
";

const SCRIPT: &str = "function isExternal(path) {
  return path === ''
}
";

const REQUIRED: &str = "function helper() {
  return 1
}
module.exports = { helper }
";

const REQUIRING: &str = "const { helper } = require('../lib/a')

function caller() {
  return helper()
}
module.exports = { caller }
";

const PICKER: &str = "function onPick(): number {
  return 1
}
export const picked = onPick()
";

const PICKING: &str = "export function viaName(): number {
  return onPick()
}

export function viaMember(handlers: any): number {
  return handlers.onPick()
}

export function viaDestructured(props: any): number {
  const { onPick } = props
  return onPick()
}
";

fn write(root: &std::path::Path, path: &str, source: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().expect("a file has a directory"))
        .expect("the directory is made");
    fs::write(path, source).expect("the file is written");
}

fn tree(more: &[(&str, &str)]) -> TempDir {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in [("shared/s.ts", SHARED), ("client/u.ts", CALLER)]
        .iter()
        .chain(more)
    {
        write(tree.path(), path, source);
    }
    tree
}

fn engine(root: &std::path::Path, stamps: bool) -> Engine {
    let mut options = BuildOptions::default();
    options.stamps = stamps;
    let languages = kartta_languages::select(["typescript", "javascript", "vue"])
        .expect("the languages are known");
    let outcome = Engine::build(root, &options, languages, None).expect("the tree builds");
    assert!(outcome.errors.is_empty());
    outcome.engine
}

fn build(more: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tree(more);
    let engine = engine(tree.path(), false);
    (tree, engine)
}

fn callees_of_check(more: &[(&str, &str)]) -> Vec<(String, u32)> {
    callees(more, "client/u.ts", "check")
}

fn callees(more: &[(&str, &str)], file: &str, name: &str) -> Vec<(String, u32)> {
    let (_tree, engine) = build(more);
    answer(&engine, file, name)
}

fn answer(engine: &Engine, file: &str, name: &str) -> Vec<(String, u32)> {
    let (_, graph) = engine.graph_of(file).expect("TypeScript claims the file");
    let callees = graph
        .callees(name, Limits::new(1))
        .expect("the name is defined");
    (callees.reached.iter())
        .map(|reached| (reached.symbol.file.to_owned(), reached.symbol.line))
        .collect()
}

#[test]
fn a_definition_a_module_does_not_export_neither_binds_nor_ties_a_bare_call_elsewhere() {
    let shared = [("shared/s.ts".to_owned(), 1)];

    assert_eq!(callees_of_check(&[]), shared);
    assert_eq!(callees_of_check(&[("other/l.ts", KEPT)]), shared);
    assert_eq!(callees_of_check(&[("client/l.ts", KEPT)]), shared);
    assert_eq!(callees_of_check(&[("lib/bundle.min.js", BUNDLED)]), shared);
}

#[test]
fn a_definition_a_commonjs_module_keeps_neither_binds_nor_ties_a_bare_call_elsewhere() {
    let marks = [
        "module.exports = { shown: () => isExternal('a') }\n",
        "module.exports.shown = isExternal\n",
        "exports.shown = isExternal\n",
        "exports['shown'] = isExternal\n",
        "Object.defineProperty(exports, '__esModule', { value: true })\n",
        "const fs = require('fs')\n",
        "function load() {\n  return require('fs')\n}\n",
    ];

    for mark in marks {
        let source = format!("{SCRIPT}{mark}");
        assert_eq!(
            callees_of_check(&[("other/l.js", &source)]),
            [("shared/s.ts".to_owned(), 1)],
            "{mark}"
        );
    }
}

#[test]
fn a_definition_a_file_its_extension_makes_a_module_neither_binds_nor_ties_a_bare_call_elsewhere() {
    for path in ["other/l.mjs", "other/l.cjs", "other/l.mts", "other/l.cts"] {
        assert_eq!(
            callees_of_check(&[(path, SCRIPT)]),
            [("shared/s.ts".to_owned(), 1)],
            "{path}"
        );
    }
}

#[test]
fn a_script_that_writes_no_commonjs_export_or_a_typescript_file_that_calls_require_still_ties_the_call()
 {
    let scripts = [
        (
            "other/l.js",
            "const exported = {}\nexported.shown = isExternal\n",
        ),
        ("other/l.js", "require('a', 'b')\n"),
        (
            "other/l.js",
            "Object.defineProperty(exported, 'shown', {})\n",
        ),
        ("other/l.js", "Object.defineProperty(exports, key, {})\n"),
        (
            "other/l.js",
            "Object.defineProperty(exports, 'shown', {}, 1)\n",
        ),
        (
            "other/l.js",
            "function write(key) {\n  exports[key] = isExternal\n}\n",
        ),
        (
            "other/l.ts",
            "const fs = require('fs')\nexports.shown = isExternal\n",
        ),
    ];

    for (path, statements) in scripts {
        let source = format!("{SCRIPT}{statements}");
        assert_eq!(
            callees_of_check(&[(path, &source)]),
            [],
            "{path}: {statements}"
        );
    }
}

#[test]
fn a_bare_call_of_a_name_a_require_of_a_commonjs_module_binds_still_binds_its_definition() {
    let more = [("lib/a.js", REQUIRED), ("app/b.js", REQUIRING)];

    assert_eq!(
        callees(&more, "app/b.js", "caller"),
        [("lib/a.js".to_owned(), 1)]
    );
}

#[test]
fn a_declaration_of_a_script_setup_block_neither_binds_nor_ties_a_bare_call_elsewhere() {
    assert_eq!(
        callees_of_check(&[("other/c.vue", COMPONENT)]),
        [("shared/s.ts".to_owned(), 1)]
    );
}

#[test]
fn an_exported_namesake_or_a_script_s_top_level_one_still_ties_the_call() {
    assert_eq!(callees_of_check(&[("other/l.ts", EXPORTED)]), []);
    assert_eq!(callees_of_check(&[("other/l.js", SCRIPT)]), []);
}

#[test]
fn a_definition_a_module_does_not_export_takes_no_guess_beside_the_caller() {
    assert_eq!(
        callees_of_check(&[("other/x.ts", EXPORTED), ("client/l.ts", KEPT)]),
        []
    );
}

#[test]
fn many_definitions_other_modules_keep_turn_no_bare_call_away() {
    let crowd: Vec<(String, String)> = (0..64)
        .map(|at| (format!("crowd/c{at}.ts"), KEPT.to_owned()))
        .collect();
    let crowd: Vec<(&str, &str)> = (crowd.iter())
        .map(|(path, source)| (path.as_str(), source.as_str()))
        .collect();

    assert_eq!(callees_of_check(&crowd), [("shared/s.ts".to_owned(), 1)]);
}

#[test]
fn a_call_of_a_value_or_on_one_may_still_reach_a_definition_a_module_does_not_export() {
    let more = [("other/p.ts", PICKER), ("client/v.ts", PICKING)];
    let picker = [("other/p.ts".to_owned(), 1)];

    assert_eq!(callees(&more, "client/v.ts", "viaName"), []);
    assert_eq!(callees(&more, "client/v.ts", "viaMember"), picker);
    assert_eq!(callees(&more, "client/v.ts", "viaDestructured"), picker);
}

#[test]
fn a_module_that_an_edit_makes_a_script_shares_its_top_level_names_again() {
    let tree = tree(&[("other/l.ts", KEPT)]);
    // constraint: a refresh trusts a stamp only once its file last changed over two seconds before the walk began
    std::thread::sleep(Duration::from_millis(2100));
    let mut engine = engine(tree.path(), true);
    write(tree.path(), "other/l.ts", SCRIPT);

    let refresh = engine
        .refresh_paths(["other/l.ts"], None)
        .expect("the refresh completes");

    assert_eq!(refresh.errors().count(), 0);
    assert_eq!(answer(&engine, "client/u.ts", "check"), []);
}
