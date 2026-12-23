//! What a TypeScript or JavaScript bare call reaches of the functions a body or an object literal declares: no name in
//! scope binds such a function outside its body, so a bare call of an imported or unbound name binds none of them,
//! while a call through a receiver, of a parameter or of a destructured name, which calls a value, still reaches one.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fmt::Write as _;
use std::fs;

use kartta::{BuildOptions, Engine, Limits, SymbolKind};
use tempfile::TempDir;

const UTILS: &str = "export function delay(ms) {
  return ms;
}
";

const EFFECTS: &str = "export class Effects {
  ended = {
    delay: () => {},
  };
}

const handlers = {
  stop: () => 1,
};

export function halt() {
  return handlers.stop();
}
";

const SCRIPT: &str = "import { delay } from './utils.js';
import { Effects } from './effects.js';

export function fix() {
  return delay(1) && new Effects();
}
";

const NESTED: &str = "export function outer() {
  function helper() {
    return 1;
  }
  return helper();
}

export function caller() {
  return helper();
}

function apply(fn) {
  return fn();
}

export function run() {
  const fn = () => 1;
  return apply(fn);
}
";

const OTHER: &str = "export function helper() {
  return 2;
}
";

const MUTEX: &str = "export class Mutex {
  stop() {
    return 3;
  }
}
";

const REMOTE: &str = "export function pause(timer) {
  return timer.stop();
}
";

const FIELD: &str = "export class Panel {
  actions = { close() { return 1; } };
  shut() { return close(); }
  hide() { return this.actions.close(); }
}
";

const WRAPPER: &str = "(function () {
  var memoize = function memoize(fn) { return fn; };
  var cached = memoize(function () { return 1; });
})();
";

const HOOKS: &str = "export function useCounter() {
  return {
    inc() {
      return 1;
    },
  };
}
";

const PAGE: &str = "import { useCounter } from './hooks.js';

export function click() {
  const { inc } = useCounter();
  return inc();
}
";

const NODES: &str = "export function createNodes() {
  return { createFile };
  function createFile(name) {
    return { name };
  }
}

export const { visitFile } = (function () {
  return {
    visitFile(file) {
      return file;
    },
  };
})();
";

const HOST: &str = "const host = globalThis.process
  ? { cwd() { return globalThis.process.cwd(); } }
  : { cwd() { return '/'; } };

export const cwd = host.cwd;
";

const MACHINE: &str = "export class Machine {
  cwd() {
    return '/';
  }
}
";

const PARSER: &str = "export function createFile(name) {
  return createNodes().createFile(name);
}
";

const BARREL: &str = "export * from './nodes.js';
export * from './parser.js';
";

const SERVICE: &str = "import { createFile } from './barrel.js';

export function open() {
  return createFile('a');
}
";

const SPACE: &str = "import * as lib from './barrel.js';
import * as host from './host.js';
import { Machine } from './machine.js';

export function load() {
  return lib.createFile('a');
}

export function walk() {
  return lib.visitFile('a');
}

export function count() {
  return lib.inc();
}

export function place() {
  return host.cwd() || new Machine();
}

export function make(lib) {
  return lib.createFile('a');
}
";

fn build() -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (name, source) in [
        ("utils.js", UTILS),
        ("effects.js", EFFECTS),
        ("script.js", SCRIPT),
        ("nested.js", NESTED),
        ("hooks.js", HOOKS),
        ("page.js", PAGE),
        ("other.js", OTHER),
        ("mutex.js", MUTEX),
        ("remote.js", REMOTE),
        ("wrapper.js", WRAPPER),
        ("field.js", FIELD),
        ("nodes.js", NODES),
        ("parser.js", PARSER),
        ("barrel.js", BARREL),
        ("service.js", SERVICE),
        ("space.js", SPACE),
        ("host.js", HOST),
        ("machine.js", MACHINE),
    ] {
        fs::write(tree.path().join(name), source).expect("the file is written");
    }
    let crowd = (0..64).fold(String::new(), |mut crowd, at| {
        writeln!(crowd, "export const stops{at} = {{ stop: () => {at} }};")
            .expect("a String takes the write");
        crowd
    });
    fs::write(tree.path().join("crowd.js"), crowd).expect("the file is written");
    let languages = kartta_languages::select(["javascript"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn callees<'e>(engine: &'e Engine, file: &str, name: &str) -> Vec<(&'e str, &'e str, u32)> {
    let (_, graph) = engine.graph_of(file).expect("JavaScript claims the file");
    let callees = graph
        .callees(name, Limits::new(1))
        .expect("the name is defined");
    (callees.reached.iter())
        .map(|reached| {
            (
                reached.symbol.name,
                reached.symbol.file,
                reached.symbol.line,
            )
        })
        .collect()
}

#[test]
fn a_call_of_an_imported_name_binds_the_import_and_no_object_literal_s_function_of_the_name() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "script.js", "fix"),
        [("Effects", "effects.js", 1), ("delay", "utils.js", 1)]
    );
}

#[test]
fn a_call_through_a_receiver_binds_the_object_literal_s_function_among_many_of_its_name() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "effects.js", "halt"),
        [("stop", "effects.js", 8)]
    );
    assert_eq!(
        callees(&engine, "remote.js", "pause"),
        [],
        "the object literals' functions keep the class's method from being the one of its name"
    );
}

#[test]
fn a_function_a_body_declares_binds_a_call_in_that_body_and_keeps_one_outside_it_from_a_guess() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "nested.js", "outer"),
        [("helper", "nested.js", 2)]
    );
    assert_eq!(callees(&engine, "nested.js", "caller"), []);
}

#[test]
fn a_call_of_a_parameter_binds_the_function_its_file_declares_in_a_body() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "nested.js", "apply"),
        [("fn", "nested.js", 17)]
    );
}

#[test]
fn a_call_of_a_destructured_name_binds_the_function_another_file_s_body_returns() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "page.js", "click"),
        [("useCounter", "hooks.js", 1), ("inc", "hooks.js", 3)]
    );
}

#[test]
fn a_call_a_re_export_answers_binds_the_export_and_no_function_another_module_s_body_declares() {
    let (_tree, engine) = build();

    let exported = [("createFile", "parser.js", 1)];
    assert_eq!(callees(&engine, "service.js", "open"), exported);
    assert_eq!(callees(&engine, "space.js", "load"), exported);
    assert_eq!(
        callees(&engine, "space.js", "make"),
        [("createFile", "nodes.js", 3)],
        "a parameter that hides the namespace is a value, which can hold the function"
    );
}

#[test]
fn a_call_on_a_module_namespace_binds_the_body_s_function_its_module_exports_by_a_pattern() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "space.js", "walk"),
        [("visitFile", "nodes.js", 10)]
    );
    assert!(
        !callees(&engine, "space.js", "place").contains(&("cwd", "machine.js", 2)),
        "the method of a class another import reaches is no export of the module"
    );
}

#[test]
fn a_call_on_a_module_namespace_binds_no_function_a_body_declares_in_a_file_no_import_reaches() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "space.js", "count"), []);
}

#[test]
fn a_call_at_the_top_level_of_a_wrapper_function_names_its_local_function_from_file_scope() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("wrapper.js")
        .expect("JavaScript claims the file");

    let callers = graph
        .callers("memoize", Limits::new(1))
        .expect("the name is defined");
    let file_scope: Vec<&str> = callers.file_scope.iter().map(|scope| scope.file).collect();
    assert_eq!(file_scope, ["wrapper.js"]);
}

#[test]
fn an_object_literal_s_method_in_a_class_field_is_no_member_of_the_class() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("field.js")
        .expect("JavaScript claims the file");

    let outline: Vec<(&str, SymbolKind)> =
        (graph.outline("field.js").expect("the graph holds the file"))
            .iter()
            .map(|definition| (definition.qualified_name, definition.kind))
            .collect();
    assert_eq!(
        outline,
        [
            ("Panel", SymbolKind::Class),
            ("Panel.actions", SymbolKind::Field),
            ("close", SymbolKind::Function),
            ("Panel.shut", SymbolKind::Method),
            ("Panel.hide", SymbolKind::Method),
        ]
    );
    assert_eq!(callees(&engine, "field.js", "shut"), []);
    assert_eq!(
        callees(&engine, "field.js", "hide"),
        [("close", "field.js", 2)]
    );
}
