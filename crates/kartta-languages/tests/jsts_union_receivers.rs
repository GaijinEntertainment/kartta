//! What a TypeScript member call on a value a type or a union annotates reaches: the method of the one annotated type
//! that declares it, none where several do or where the graph holds no annotated type, and a namesake of the caller's
//! file only where an annotated type inherits it, is an alias or is one the walk cannot name.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::{assert_matches, fs};

use kartta::{BuildOptions, Engine, Limits, Miss, Selector, confidence};
use tempfile::TempDir;

const PROJECT: &str = "export class Project {\n  getUri(short: boolean): string {\n    return '';\n  }\n}\n\n\
     export function find(id: string): Project {\n  return new Project();\n}\n";

const TASK: &str =
    "export class Task {\n  getUri(short: boolean): string {\n    return '';\n  }\n}\n";

const ISSUE: &str =
    "export class Issue {\n  getUri(short: boolean): string {\n    return '';\n  }\n}\n\n";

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

/// The tree of the project's files and `caller.ts`, which declares its own `Issue.getUri` ahead of `source`.
fn built(source: &str) -> (TempDir, Engine) {
    let caller = format!(
        "import {{ type Project, find }} from './project.js';\nimport type {{ Task }} from './task.js';\n\
         import type {{ Remote }} from 'remote';\n\n{ISSUE}{source}"
    );
    build(&[
        ("project.ts", PROJECT),
        ("task.ts", TASK),
        ("caller.ts", &caller),
    ])
}

/// What a call binds, as the owner's method and the confidence, or why it binds none.
type Bound = Result<(String, u8), Miss>;

/// What each call of the name `getUri` in `caller` of `caller.ts` binds.
fn reached(engine: &Engine, caller: &str) -> Vec<Bound> {
    let (_, graph) = engine
        .graph_of("caller.ts")
        .expect("a language claims the file");
    let sites = graph.call_sites("caller.ts").expect("the file is held");
    (sites.iter())
        .filter(|site| site.caller.name == caller && site.callee == "getUri")
        .map(|site| {
            site.binding
                .map(|(method, confidence)| (method.qualified_name.to_owned(), confidence))
        })
        .collect()
}

/// What `f`, which `source` declares, reaches in the tree [`built`] builds of it.
fn reached_from(source: &str) -> Vec<Bound> {
    let (_tree, engine) = built(source);
    reached(&engine, "f")
}

fn reached_through(parameter: &str, call: &str) -> Vec<Bound> {
    reached_from(&format!(
        "export function f({parameter}): string {{\n  return {call};\n}}\n"
    ))
}

/// The lines of the calls the callers of the method `name` of `path` list as ambiguous, each counted.
fn ambiguous(engine: &Engine, path: &str, name: &str) -> Vec<u32> {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let walk = graph
        .callers(
            Selector::new(name, Some(path)),
            Limits::new(1).with_ambiguous(10),
        )
        .expect("the name is defined");
    assert!(walk.reached.is_empty(), "{name}");
    assert_eq!(walk.ambiguous_other_arity, 0, "{name}");
    assert_eq!(walk.ambiguous, walk.ambiguous_sites.len(), "{name}");
    walk.ambiguous_sites.iter().map(|site| site.line).collect()
}

fn project() -> Vec<Bound> {
    vec![Ok(("Project.getUri".to_owned(), confidence::RECEIVER))]
}

#[test]
fn a_call_on_a_union_binds_the_method_of_the_one_type_the_graph_holds() {
    for parameter in [
        "p: Project | string",
        "p: Project | null",
        "p: Project | undefined",
        "p: null | Project | undefined",
        "p?: Project | string",
        "p: Project | Remote",
        "p: Project | { name: string }",
    ] {
        for call in ["p.getUri(true)", "p?.getUri(true)", "p!.getUri(true)"] {
            assert_eq!(
                reached_through(parameter, call),
                project(),
                "{parameter} {call}"
            );
        }
    }
}

#[test]
fn the_non_null_assertion_and_not_the_optional_mark_hid_the_type_of_an_optional_parameter() {
    for (parameter, call) in [
        ("p?: Project", "p.getUri(true)"),
        ("p?: Project", "p?.getUri(true)"),
        ("p: Project", "p!.getUri(true)"),
        ("p?: Project", "p!.getUri(true)"),
    ] {
        assert_eq!(
            reached_through(parameter, call),
            project(),
            "{parameter} {call}"
        );
    }
}

#[test]
fn a_typeof_test_and_an_assignment_inside_it_leave_a_call_on_a_union_its_one_type() {
    let source = "export function f(p: Project): string;\nexport function f(p: string): string;\n\
         export function f(p: Project | string): string {\n  if (typeof p === 'string') {\n    p = find(p);\n  }\n  \
         return p.getUri(true);\n}\n";

    assert_eq!(reached_from(source), project());
}

/// What `f` of a class that declares its own `getUri` reaches by `call`, for each way the class declares its field
/// `p` as `written`.
fn reached_through_a_field(written: &str, call: &str) -> [Vec<Bound>; 2] {
    let class = |members: &str| {
        reached_from(&format!(
            "export class Panel {{\n  {members}\n  f(): string {{\n    return {call};\n  }}\n  \
             getUri(short: boolean): string {{\n    return '';\n  }}\n}}\n"
        ))
    };
    [
        class(&format!("private readonly {written};")),
        class(&format!("constructor(private readonly {written}) {{}}")),
    ]
}

#[test]
fn a_call_on_a_field_of_this_binds_as_one_on_a_parameter_of_its_annotation() {
    for annotation in [
        "Project",
        "Project | undefined",
        "Project | Remote",
        "Task | Project",
        "Issue",
        "Buffer",
        "Remote",
        "Project[]",
        "string",
    ] {
        let parameter = reached_through(&format!("p: {annotation}"), "p.getUri(true)");
        for call in [
            "this.p.getUri(true)",
            "this.p?.getUri(true)",
            "this.p!.getUri(true)",
        ] {
            for field in reached_through_a_field(&format!("p: {annotation}"), call) {
                assert_eq!(field, parameter, "{annotation} {call}");
            }
        }
    }
    for field in reached_through_a_field("p: Project", "this.p.getUri(true)") {
        assert_eq!(field, project());
    }
}

#[test]
fn a_call_on_a_field_without_an_annotation_binds_as_one_on_a_parameter_of_its_initializer_s_type() {
    for (initializer, annotation) in [
        ("find('')", "Project"),
        ("new Project()", "Project"),
        ("new Issue()", "Issue"),
        ("new Remote()", "Remote"),
        ("new Map()", "Map"),
    ] {
        let parameter = reached_through(&format!("p: {annotation}"), "p.getUri(true)");
        for field in reached_through_a_field(&format!("p = {initializer}"), "this.p.getUri(true)") {
            assert_eq!(field, parameter, "{initializer}");
        }
    }
    for (outside, miss) in [
        ("p = new Remote()", Miss::ExternalImport),
        ("p = new Map()", Miss::NotAdmitted),
    ] {
        for field in reached_through_a_field(outside, "this.p.getUri(true)") {
            assert_eq!(field, [Err(miss)], "{outside}");
        }
    }
}

#[test]
fn a_field_a_call_initializes_has_a_type_only_from_the_function_s_return_annotation() {
    for (returned, bound) in [
        (": Project", project()),
        (
            "",
            vec![Ok(("Issue.getUri".to_owned(), confidence::UNIQUE))],
        ),
    ] {
        let source = format!(
            "function made(){returned} {{\n  return new Project();\n}}\n\nexport class Panel {{\n  \
             private p = made();\n  f(): string {{\n    return this.p.getUri(true);\n  }}\n}}\n"
        );
        assert_eq!(reached_from(&source), bound, "{returned}");
    }
}

#[test]
fn a_field_a_global_class_constructs_reaches_no_namesake_another_module_exports() {
    let (_tree, engine) = build(&[
        (
            "decoy.ts",
            "export class Map {\n  getUri(short: boolean): string {\n    return '';\n  }\n}\n",
        ),
        (
            "caller.ts",
            "export class Panel {\n  p = new Map<string, string>();\n  \
             f(): string {\n    return this.p.getUri(true);\n  }\n}\n",
        ),
    ]);

    assert_eq!(reached(&engine, "f"), [Err(Miss::NotAdmitted)]);
}

#[test]
fn a_method_reaches_the_class_a_field_constructs_and_not_itself() {
    let (_tree, engine) = build(&[
        (
            "shape.ts",
            "export class Shape {\n  area(): number { return 1; }\n}\n",
        ),
        (
            "panel.ts",
            "import { Shape } from \"./shape\";\nexport class Panel {\n  private shape = new Shape();\n  \
             area(): number { return this.shape.area(); }\n  \
             local(): number { const shape = new Shape(); return shape.area(); }\n}\n",
        ),
    ]);
    let (_, graph) = engine
        .graph_of("panel.ts")
        .expect("a language claims the file");
    let sites = graph.call_sites("panel.ts").expect("the file is held");
    let bound: Vec<(&str, &str, u8)> = (sites.iter())
        .filter(|site| site.callee == "area")
        .filter_map(|site| {
            let (method, confidence) = site.binding.ok()?;
            Some((site.caller.name, method.qualified_name, confidence))
        })
        .collect();

    assert_eq!(
        bound,
        [
            ("area", "Shape.area", confidence::RECEIVER),
            ("local", "Shape.area", confidence::RECEIVER),
        ]
    );
}

#[test]
fn a_method_that_calls_its_own_name_on_a_field_reaches_the_field_s_type_and_not_itself() {
    let (_tree, engine) = built(
        "export class Panel {\n  constructor(private readonly p: Project) {}\n  \
         getUri(short: boolean): string {\n    return this.p.getUri(short);\n  }\n}\n",
    );

    assert_eq!(reached(&engine, "getUri"), project());
}

#[test]
fn a_local_a_union_annotates_binds_as_a_parameter_does() {
    for body in [
        "let p: Project | undefined;\n  p = find('');\n  return p.getUri(true);",
        "const p: Project | null = find('');\n  return p.getUri(true);",
        "const p: Project | null = read();\n  return p.getUri(true);",
    ] {
        let source = format!("export function f(): string {{\n  {body}\n}}\n");
        assert_eq!(reached_from(&source), project(), "{body}");
    }
}

#[test]
fn a_call_on_a_value_annotated_with_no_type_the_graph_holds_binds_nothing() {
    for (annotation, miss) in [
        ("string", Miss::NotAdmitted),
        ("string[]", Miss::NotAdmitted),
        ("Project[]", Miss::NotAdmitted),
        ("() => Project", Miss::NotAdmitted),
        ("Buffer", Miss::NotAdmitted),
        ("Map<string, Project>", Miss::NotAdmitted),
        ("Remote", Miss::ExternalImport),
        ("string | null", Miss::NotAdmitted),
        ("Remote | null", Miss::ExternalImport),
        ("HTMLElement | undefined", Miss::NotAdmitted),
        ("Remote | HTMLElement | string", Miss::NotAdmitted),
    ] {
        for source in [
            format!(
                "export function f(p: {annotation}): string {{\n  return p.getUri(true);\n}}\n"
            ),
            format!(
                "export function f(): string {{\n  const p: {annotation} = read();\n  return p.getUri(true);\n}}\n"
            ),
        ] {
            assert_eq!(reached_from(&source), [Err(miss)], "{source}");
        }
    }
}

#[test]
fn a_call_on_a_value_of_one_type_reaches_the_file_s_own_method_only_where_it_may_be_that_type_s() {
    let issue = Ok(("Issue.getUri".to_owned(), confidence::RECEIVER));
    let in_file = Ok(("Issue.getUri".to_owned(), confidence::SAME_FILE));
    let guessed = Ok(("Issue.getUri".to_owned(), confidence::UNIQUE));
    for (declared, annotation, bound) in [
        (
            "",
            "Issue",
            Ok(("Issue.getUri".to_owned(), confidence::RECEIVER)),
        ),
        ("class Plain {}\n", "Plain", Err(Miss::NotAdmitted)),
        (
            "class Plain extends Remote {}\n",
            "Plain",
            Err(Miss::NotAdmitted),
        ),
        ("class Plain extends Issue {}\n", "Plain", in_file.clone()),
        ("interface Plain extends Issue {}\n", "Plain", in_file),
        ("type Plain = Issue;\n", "Plain", issue),
        ("", "Readonly<Issue>", guessed.clone()),
        ("", "Partial<Issue>", guessed.clone()),
        (
            "function made() {\n  return new Issue();\n}\n",
            "ReturnType<typeof made>",
            guessed.clone(),
        ),
        ("", "any", guessed.clone()),
    ] {
        let source = format!(
            "{declared}export function f(p: {annotation}): string {{\n  return p.getUri(true);\n}}\n"
        );
        assert_eq!(reached_from(&source), [bound], "{declared} {annotation}");
    }

    let bounded =
        "export function f<T extends Issue>(p: T): string {\n  return p.getUri(true);\n}\n";
    assert_eq!(reached_from(bounded), [guessed]);
}

#[test]
fn a_local_an_alias_annotates_keeps_the_file_s_own_method_where_a_call_initializes_it() {
    for (declared, body) in [
        (
            "function frozen(): Readonly<Issue>",
            "const p: Readonly<Issue> = frozen();",
        ),
        (
            "async function frozen(): Promise<Readonly<Issue>>",
            "const p: Readonly<Issue> = await frozen();",
        ),
        (
            "function frozen(): Readonly<Issue>",
            "const p: (Readonly<Issue>) = frozen();",
        ),
        (
            "function frozen(): Issue",
            "const p: Readonly<Issue> = frozen();",
        ),
    ] {
        let source = format!(
            "{declared} {{\n  return new Issue();\n}}\n\n\
             export async function f(): Promise<string> {{\n  {body}\n  return p.getUri(true);\n}}\n"
        );
        let bound = reached_from(&source);
        assert_matches!(&bound[..], [Ok((method, _))] if method == "Issue.getUri", "{source}");
    }
}

#[test]
fn a_call_on_a_value_of_a_type_the_repository_declares_for_every_file_reaches_it() {
    let ambient = "declare global {\n  interface Window {\n    getUri(short: boolean): string;\n  }\n}\n\n\
                   export {};\n";
    let script = "interface Gadget {\n  getUri(short: boolean): string;\n}\n\n\
                  declare class Widget {\n  getUri(short: boolean): string;\n}\n";
    for written in ["Window", "Gadget", "Widget"] {
        let caller = format!(
            "{ISSUE}export function f(p: {written}): string {{\n  return p.getUri(true);\n}}\n"
        );
        let (_tree, engine) = build(&[
            ("project.ts", PROJECT),
            ("window.ts", ambient),
            ("gadget.d.ts", script),
            ("caller.ts", &caller),
        ]);

        assert_eq!(
            reached(&engine, "f"),
            [Ok((format!("{written}.getUri"), confidence::UNIQUE))],
            "{written}"
        );
    }
}

#[test]
fn a_call_on_a_union_of_several_types_that_declare_the_method_is_ambiguous_among_those_alone() {
    let (_tree, engine) = built(
        "export function f(p: Project | Task | null): string {\n  return p.getUri(true);\n}\n\
         declare function isTask(p: unknown): p is Task;\n\
         export function g(p: Project | Task): string {\n  return isTask(p) ? p.getUri(true) : '';\n}\n",
    );

    assert_eq!(ambiguous(&engine, "project.ts", "Project.getUri"), [12, 16]);
    assert_eq!(ambiguous(&engine, "task.ts", "Task.getUri"), [12, 16]);
    assert_eq!(
        ambiguous(&engine, "caller.ts", "Issue.getUri"),
        [] as [u32; 0]
    );
}

#[test]
fn a_union_s_type_that_declares_no_such_method_reaches_the_file_s_own_only_where_it_inherits_it() {
    let issue = |confidence| vec![Ok(("Issue.getUri".to_owned(), confidence))];
    for (declared, bound) in [
        ("class Plain {}", vec![Err(Miss::NotAdmitted)]),
        ("class Plain extends Issue {}", issue(confidence::SAME_FILE)),
        ("type Plain = Issue;", issue(confidence::RECEIVER)),
    ] {
        for union in ["Plain | null", "Empty | Plain", "Plain | Empty"] {
            let source = format!(
                "class Empty {{}}\n{declared}\nexport function f(p: {union}): string {{\n  return p.getUri(true);\n}}\n"
            );
            assert_eq!(reached_from(&source), bound, "{declared} {union}");
        }
    }
}

#[test]
fn a_call_on_a_value_of_a_type_an_import_renames_reaches_the_type_it_imports() {
    let caller = format!(
        "import type {{ Project as P }} from './project.js';\nimport type {{ Task }} from './task.js';\n\n\
         {ISSUE}\
         export function f(p: P | null): string {{\n  return p.getUri(true);\n}}\n\
         export function g(p: P | Task): string {{\n  return p.getUri(true);\n}}\n\
         export function h(p: P): string {{\n  return p.getUri(true);\n}}\n"
    );
    let (_tree, engine) = build(&[
        ("project.ts", PROJECT),
        ("task.ts", TASK),
        ("caller.ts", &caller),
    ]);

    assert_eq!(reached(&engine, "f"), project());
    assert_eq!(reached(&engine, "h"), project());
    assert_eq!(ambiguous(&engine, "task.ts", "Task.getUri"), [14]);
    let (_, graph) = engine
        .graph_of("caller.ts")
        .expect("a language claims the file");
    let callers = graph
        .callers("Project.getUri", Limits::new(1))
        .expect("the name is defined");
    assert_eq!(callers.ambiguous, 1);
}

#[test]
fn a_call_on_a_value_of_a_type_two_files_declare_reaches_the_one_the_caller_imports() {
    let second = PROJECT.replace("getUri(short: boolean)", "\n  getUri(short: boolean)");
    for (module, declaring) in [
        ("first", "first.ts"),
        ("second", "second.ts"),
        ("index", "second.ts"),
    ] {
        for body in [
            "function f(p: Project): string {\n  return p.getUri(true);\n}",
            "function f(p?: Project | string): string {\n  return p.getUri(true);\n}",
            "function f(): string {\n  const p: Project = read();\n  return p.getUri(true);\n}",
            "class Panel {\n  p: Project;\n  f(): string {\n    return this.p.getUri(true);\n  }\n}",
            "class Panel {\n  p = new Project();\n  f(): string {\n    return this.p.getUri(true);\n  }\n}",
        ] {
            let caller = format!("import {{ Project }} from './{module}.js';\n\nexport {body}\n");
            let (_tree, engine) = build(&[
                ("first.ts", PROJECT),
                ("second.ts", &second),
                ("index.ts", "export { Project } from './second.js';\n"),
                ("caller.ts", &caller),
            ]);
            let (_, graph) = engine
                .graph_of("caller.ts")
                .expect("a language claims the file");
            let bound: Vec<(&str, u8)> = (graph.call_sites("caller.ts"))
                .expect("the file is held")
                .iter()
                .filter(|site| site.callee == "getUri")
                .filter_map(|site| site.binding.ok())
                .map(|(method, confidence)| (method.file, confidence))
                .collect();

            assert_eq!(
                bound,
                [(declaring, confidence::RECEIVER)],
                "{module} {body}"
            );
        }
    }
}

#[test]
fn a_call_on_a_union_of_two_types_of_one_name_is_ambiguous_among_both() {
    let board =
        "export class Board {\n  getUri(short: boolean): string {\n    return '';\n  }\n}\n";
    let from_right = "import type { Board as B } from './right.js';\n";
    for (union, others, declaring) in [
        (
            "A | B",
            "import type { Board as A } from './left.js';\n",
            "left.ts",
        ),
        (
            "A | Over | null",
            "import type { Board as A } from './over-left.js';\n\
             import type { Board as Over } from './over-right.js';\n",
            "left.ts",
        ),
        ("Board | B", "import Board from './top.js';\n", "top.ts"),
        ("Board | B", board, "caller.ts"),
    ] {
        let imports = format!("{from_right}{others}");
        let line = u32::try_from(imports.lines().count() + 2).expect("the caller is short");
        let caller = format!(
            "{imports}export function f(p: {union}): string {{\n  return p.getUri(true);\n}}\n"
        );
        let (_tree, engine) = build(&[
            ("left.ts", board),
            ("right.ts", board),
            (
                "top.ts",
                &board.replace("export class", "export default class"),
            ),
            ("over-left.ts", "export { Board } from './left.js';\n"),
            ("over-right.ts", "export * from './right.js';\n"),
            ("caller.ts", &caller),
        ]);

        assert_eq!(reached(&engine, "f"), [Err(Miss::Ambiguous)], "{caller}");
        for path in [declaring, "right.ts"] {
            assert_eq!(
                ambiguous(&engine, path, "Board.getUri"),
                [line],
                "{path} {caller}"
            );
        }
    }
}

#[test]
fn a_call_on_a_value_of_a_type_a_re_export_renames_reads_the_type_it_exports() {
    let renamed = "import type { Plan as P } from './barrel.js';\n";
    for (barrel, import, written) in [
        (
            "export { Project as Plan } from './project.js';\n",
            renamed,
            "P",
        ),
        ("export * from './names.js';\n", renamed, "P"),
        (
            "export { Project as Plan } from './project.js';\n",
            "import type { Plan } from './barrel.js';\n",
            "Plan",
        ),
    ] {
        let caller = format!(
            "{import}import type {{ Task }} from './task.js';\n\n{ISSUE}\
             export function f(p: {written} | null): string {{\n  return p.getUri(true);\n}}\n\
             export function g(p: {written} | Task): string {{\n  return p.getUri(true);\n}}\n\
             export function h(p: {written}): string {{\n  return p.getUri(true);\n}}\n"
        );
        let (_tree, engine) = build(&[
            ("project.ts", PROJECT),
            ("task.ts", TASK),
            (
                "names.ts",
                "export { Project as Plan } from './project.js';\n",
            ),
            ("barrel.ts", barrel),
            ("caller.ts", &caller),
        ]);

        assert_eq!(reached(&engine, "f"), project(), "{barrel} {import}");
        assert_eq!(reached(&engine, "h"), project(), "{barrel} {import}");
        assert_eq!(
            reached(&engine, "g"),
            [Err(Miss::Ambiguous)],
            "{barrel} {import}"
        );
        assert_eq!(
            ambiguous(&engine, "task.ts", "Task.getUri"),
            [14],
            "{barrel} {import}"
        );
    }
}

#[test]
fn a_call_on_a_union_of_two_types_that_inherit_the_method_lists_for_both_parents() {
    let child = |name: &str| {
        format!(
            "export class {name}Base {{\n  getUri(short: boolean): string {{\n    return '';\n  }}\n}}\n\
             export class {name} extends {name}Base {{}}\n"
        )
    };
    let (_tree, engine) = build(&[
        ("left.ts", &child("Left")),
        ("right.ts", &child("Right")),
        (
            "caller.ts",
            "import type { Left } from './left.js';\nimport type { Right } from './right.js';\n\n\
             export function f(p: Left | Right): string {\n  return p.getUri(true);\n}\n",
        ),
    ]);

    assert_eq!(reached(&engine, "f"), [Err(Miss::Ambiguous)]);
    assert_eq!(ambiguous(&engine, "left.ts", "LeftBase.getUri"), [5]);
    assert_eq!(ambiguous(&engine, "right.ts", "RightBase.getUri"), [5]);
}

const PLANE: &str =
    "export default class Plane {\n  getUri(short: boolean): string {\n    return '';\n  }\n}\n";

/// What `p.getUri(true)` binds in `caller.ts`, below `above`, with `p` of the type `annotation`.
fn reached_beside_a_plane(above: &str, annotation: &str) -> Vec<Result<(String, u8), Miss>> {
    let caller = format!(
        "{above}\nexport function f(p: {annotation}): string {{\n  return p.getUri(true);\n}}\n"
    );
    let (_tree, engine) = build(&[
        ("project.ts", PROJECT),
        ("plane.ts", PLANE),
        ("caller.ts", &caller),
    ]);
    reached(&engine, "f")
}

#[test]
fn a_type_a_default_or_a_namespace_import_names_is_the_one_of_the_file_it_names() {
    for (import, annotation) in [
        ("import Board from './plane.js';\n", "Board"),
        ("import Board from './plane.js';\n", "Board | null"),
        ("import * as planes from './plane.js';\n", "planes.Plane"),
        (
            "import * as planes from './plane.js';\n",
            "planes.Plane | null",
        ),
    ] {
        for above in [import.to_owned(), format!("{import}{ISSUE}")] {
            assert_eq!(
                reached_beside_a_plane(&above, annotation),
                [Ok(("Plane.getUri".to_owned(), confidence::RECEIVER))],
                "{above}{annotation}"
            );
        }
    }
}

#[test]
fn a_union_with_a_type_the_walk_cannot_name_keeps_the_tiers_of_a_value_of_no_known_type() {
    let source = "class Plain {}\nexport function f<T>(p: Plain | T): string {\n  return p.getUri(true);\n}\n";

    assert_eq!(
        reached_from(source),
        [Ok(("Issue.getUri".to_owned(), confidence::UNIQUE))]
    );
}
