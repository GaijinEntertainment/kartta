//! What a TypeScript bare call or use of a name an import specifier renames reaches: the export the specifier names, in
//! the file the import resolves to, or through that file's re-exports, never a namesake of the local name elsewhere;
//! a member written on the name reaches no top-level namesake of that file.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Selector, SiteQuery, confidence};
use tempfile::TempDir;

const DATA: &str = "export function answer() {\n  return 1\n}\n";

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

fn reached<'e>(engine: &'e Engine, path: &str, name: &str) -> Vec<(&'e str, u32, u8)> {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let callees = graph
        .callees(Selector::new(name, Some(path)), Limits::new(1))
        .expect("the name is defined");
    (callees.reached.iter())
        .map(|reached| (reached.symbol.file, reached.symbol.line, reached.confidence))
        .collect()
}

fn sites<'e>(engine: &'e Engine, path: &str, name: &str) -> Vec<(&'e str, &'e str, u32, bool)> {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let references = graph
        .references(Selector::new(name, Some(path)), SiteQuery::new(usize::MAX))
        .expect("the name is defined");
    (references.sites.iter())
        .map(|site| (site.site_of.file, site.site_of.name, site.line, site.call))
        .collect()
}

#[test]
fn a_call_of_a_renamed_import_binds_the_export_its_specifier_names() {
    let (_tree, engine) = build(&[
        ("src/data.ts", DATA),
        (
            "src/plain.ts",
            "import { answer } from './data'\n\nexport function plain() {\n  return answer()\n}\n",
        ),
        (
            "src/direct.ts",
            "import { answer as direct } from './data'\n\n\
             export function directAlias() {\n  return direct()\n}\n\n\
             export function handOver() {\n  return run(direct)\n}\n",
        ),
        (
            "other/direct.ts",
            "export function direct() {\n  return 2\n}\n",
        ),
        (
            "src/run.ts",
            "export default function () {\n  return 3\n}\n",
        ),
        (
            "src/start.ts",
            "import { default as start } from './run'\n\nexport function go() {\n  return start()\n}\n",
        ),
    ]);

    assert_eq!(
        reached(&engine, "src/direct.ts", "directAlias"),
        [("src/data.ts", 1, confidence::IMPORT)]
    );
    assert_eq!(
        sites(&engine, "src/data.ts", "answer"),
        [
            ("src/direct.ts", "directAlias", 4, true),
            ("src/direct.ts", "handOver", 8, false),
            ("src/plain.ts", "plain", 4, true),
        ]
    );
    assert_eq!(sites(&engine, "other/direct.ts", "direct"), []);
    assert_eq!(
        reached(&engine, "src/start.ts", "go"),
        [("src/run.ts", 1, confidence::IMPORT)]
    );
}

#[test]
fn a_call_of_a_renamed_import_binds_through_the_re_exports_of_its_file() {
    let (_tree, engine) = build(&[
        ("src/data.ts", DATA),
        ("src/index.ts", "export { answer } from './data'\n"),
        ("src/star.ts", "export * from './data'\n"),
        ("src/reply.ts", "export { answer as reply } from './data'\n"),
        (
            "src/user.ts",
            "import { answer as named } from './index'\n\
             import { answer as starred } from './star'\n\
             import { reply as again } from './reply'\n\
             import { reply } from './reply'\n\n\
             export function viaNamed() {\n  return named()\n}\n\n\
             export function viaStar() {\n  return starred()\n}\n\n\
             export function viaRenamed() {\n  return again()\n}\n\n\
             export function viaReply() {\n  return reply()\n}\n",
        ),
    ]);

    assert_eq!(
        reached(&engine, "src/user.ts", "viaNamed"),
        [("src/data.ts", 1, confidence::IMPORT)]
    );
    assert_eq!(
        reached(&engine, "src/user.ts", "viaStar"),
        [("src/data.ts", 1, confidence::IMPORT)]
    );
    assert_eq!(
        reached(&engine, "src/user.ts", "viaRenamed"),
        [("src/data.ts", 1, confidence::IMPORT)]
    );
    assert_eq!(
        reached(&engine, "src/user.ts", "viaReply"),
        [("src/data.ts", 1, confidence::IMPORT)]
    );
}

#[test]
fn a_call_of_a_name_a_file_exports_under_another_binds_the_definition_it_renames() {
    let (_tree, engine) = build(&[
        (
            "src/data.ts",
            "function answer() {\n  return 1\n}\n\n\
             export { answer as reply }\nexport { extra } from './extra'\n",
        ),
        ("src/extra.ts", "export function extra() {\n  return 2\n}\n"),
        (
            "src/user.ts",
            "import { reply, extra } from './data'\nimport { reply as again } from './data'\n\n\
             export function viaReply() {\n  return reply()\n}\n\n\
             export function viaAgain() {\n  return again()\n}\n\n\
             export function viaExtra() {\n  return extra()\n}\n",
        ),
    ]);

    assert_eq!(
        reached(&engine, "src/user.ts", "viaReply"),
        [("src/data.ts", 1, confidence::IMPORT)]
    );
    assert_eq!(
        reached(&engine, "src/user.ts", "viaAgain"),
        [("src/data.ts", 1, confidence::IMPORT)]
    );
    assert_eq!(
        reached(&engine, "src/user.ts", "viaExtra"),
        [("src/extra.ts", 1, confidence::IMPORT)]
    );
}

#[test]
fn a_renamed_import_of_a_path_that_resolves_to_no_file_binds_nothing() {
    let (_tree, engine) = build(&[
        ("src/data.ts", DATA),
        (
            "src/user.ts",
            "import { answer } from './data'\nimport { answer as gone } from './missing'\n\n\
             export function lost() {\n  return gone()\n}\n",
        ),
    ]);

    assert_eq!(reached(&engine, "src/user.ts", "lost"), []);
}

#[test]
fn a_use_of_a_name_a_package_gives_lists_under_no_namesake_of_an_included_file() {
    let (_tree, engine) = build(&[
        (
            "src/kinds.ts",
            "export enum Kind {\n  One,\n}\n\nexport const limit = 2\n",
        ),
        (
            "src/user.ts",
            "import { Kind } from 'kit'\nimport { limit } from './kinds'\n\n\
             export function first() {\n  return [Kind, limit]\n}\n",
        ),
    ]);

    assert_eq!(sites(&engine, "src/kinds.ts", "Kind"), []);
    assert_eq!(
        sites(&engine, "src/kinds.ts", "limit"),
        [("src/user.ts", "first", 5, false)]
    );
}

#[test]
fn a_member_written_on_a_renamed_import_reaches_no_top_level_namesake_of_its_file() {
    let (_tree, engine) = build(&[
        (
            "src/api.ts",
            "export function get() {\n  return 1\n}\n\nexport const limit = 2\n\n\
             export class Api {\n  static limit = 3\n\n  static get() {\n    return 4\n  }\n}\n",
        ),
        (
            "src/user.ts",
            "import { Api as Client } from './api'\n\n\
             export function fetch() {\n  return Client.get() + Client.limit\n}\n",
        ),
    ]);

    assert_eq!(
        reached(&engine, "src/user.ts", "fetch"),
        [("src/api.ts", 10, confidence::RECEIVER)]
    );
    assert_eq!(sites(&engine, "src/api.ts", "limit"), []);
}

#[test]
fn a_parameter_that_shadows_a_renamed_import_binds_nothing() {
    let (_tree, engine) = build(&[
        ("src/data.ts", DATA),
        (
            "src/user.ts",
            "import { answer as direct } from './data'\n\n\
             export function shadowed(direct: () => number) {\n  return direct()\n}\n",
        ),
    ]);

    assert_eq!(reached(&engine, "src/user.ts", "shadowed"), []);
}

#[test]
fn an_import_reads_what_a_file_exports_by_the_name_and_not_a_class_it_keeps_to_itself() {
    let (_tree, engine) = build(&[
        (
            "src/api.js",
            "import { user } from './user'\n\nlet instance\nexport { instance as Api }\n\n\
             class Api {}\n\ninstance = new Api()\nuser()\n",
        ),
        (
            "src/user.js",
            "import { Api } from './api'\n\nexport function user() {\n  return Api\n}\n",
        ),
    ]);

    let read = ("src/user.js", "user", 4, false);
    assert!(sites(&engine, "src/api.js", "instance").contains(&read));
    assert!(!sites(&engine, "src/api.js", "Api").contains(&read));
}
