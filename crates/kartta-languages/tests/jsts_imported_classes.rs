//! What a TypeScript member call on a class by its name and on a local that a `new` initializes reaches: a member of
//! the class that the file declares or imports by that name, through the re-exports of the file the import resolves to,
//! and never one of a namesake elsewhere; a class that no import gives is one of the name, as likely as the class
//! meant.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;
use std::path::Path;
use std::time::Duration;

use kartta::{BuildOptions, Engine, Miss, confidence};
use tempfile::TempDir;

const ONE: &str = "export class Api {
  static get(): number {
    return 1;
  }

  run(): number {
    return 1;
  }
}
";

const TWO: &str = "export class Api {
  static get(): number {
    return 2;
  }

  run(): number {
    return 2;
  }
}
";

const USES: &str = "
export function written(): number {
  return Api.get();
}

export function constructed(): number {
  const made = new Api();
  return made.run();
}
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

/// What a call binds: a file, the member there and the confidence.
type Bound = Result<(String, String, u8), Miss>;

/// What `Api.get()` and `made.run()` of [`USES`] bind in `app/user.ts`, below the lines `imports`.
fn uses_below(imports: &str, more: &[(&str, &str)]) -> [Bound; 2] {
    let user = format!("{imports}{USES}");
    let mut files = vec![
        ("one/api.ts", ONE),
        ("two/api.ts", TWO),
        ("app/user.ts", user.as_str()),
    ];
    files.extend(more);
    let (_tree, engine) = build(&files);
    uses(&engine)
}

fn uses(engine: &Engine) -> [Bound; 2] {
    [("written", "get"), ("constructed", "run")].map(|call| {
        bound(engine, "app/user.ts", call)
            .map(|(file, member, confidence)| (file.to_owned(), member.to_owned(), confidence))
    })
}

fn both_in(file: &str, confidence: u8) -> [Bound; 2] {
    ["Api.get", "Api.run"].map(|member| Ok((file.to_owned(), member.to_owned(), confidence)))
}

#[test]
fn a_call_on_an_imported_class_binds_the_member_of_the_file_the_import_names() {
    for file in ["one/api.ts", "two/api.ts"] {
        let module = file.trim_end_matches(".ts");
        for imports in [
            format!("import {{ Api }} from '../{module}';\n"),
            format!(
                "import type {{ Other }} from './other';\nimport {{ Api }} from '../{module}';\n"
            ),
        ] {
            assert_eq!(
                uses_below(&imports, &[]),
                both_in(file, confidence::RECEIVER),
                "{imports}"
            );
        }
    }
}

#[test]
fn a_call_on_a_new_binds_the_member_of_the_class_it_constructs_and_no_namesake_of_the_file() {
    let user = "import { Api } from '../two/api';
import * as lib from '../two/api';

export class Own {
  run(): number {
    return 3;
  }

  named(): number {
    return new Api().run();
  }

  qualified(): number {
    return (new lib.Api()).run();
  }
}
";
    let (_tree, engine) = build(&[
        ("one/api.ts", ONE),
        ("two/api.ts", TWO),
        ("app/user.ts", user),
    ]);

    for caller in ["named", "qualified"] {
        assert_eq!(
            bound(&engine, "app/user.ts", (caller, "run")),
            Ok(("two/api.ts", "Api.run", confidence::RECEIVER)),
            "{caller}"
        );
    }
}

#[test]
fn a_call_on_a_new_binds_no_member_of_the_class_or_the_namespace_that_a_value_hides() {
    let user = "import { Api } from '../one/api';
import * as lib from '../two/api';

export function plain(Api: typeof lib.Api): number {
  return new Api().run();
}

export function kept(Api: typeof lib.Api): number {
  const made = new Api();
  return made.run();
}

export function local(): number {
  const Api = choose();
  return new Api().run();
}

{
  const Api = choose();

  function blocked(): number {
    return new Api().run();
  }
}

export function called(lib: { Api: typeof Api }): number {
  return new lib.Api().run();
}

export function held(lib: { Api: typeof Api }): number {
  const made = new lib.Api();
  return made.run();
}
";
    let (_tree, engine) = build(&[
        ("one/api.ts", ONE),
        ("two/api.ts", TWO),
        ("app/user.ts", user),
    ]);

    for caller in ["plain", "kept", "local", "blocked", "called", "held"] {
        assert_eq!(
            bound(&engine, "app/user.ts", (caller, "run")),
            Err(Miss::Ambiguous),
            "{caller}"
        );
    }
}

#[test]
fn a_call_on_a_new_of_a_top_level_value_binds_the_class_of_the_value_s_name() {
    let user = "const { Api } = load();

export function called(): number {
  return new Api().run();
}
";
    let other = "export class Other {
  run(): number {
    return 4;
  }
}
";
    let (_tree, engine) = build(&[
        ("one/api.ts", ONE),
        ("two/other.ts", other),
        ("app/user.ts", user),
    ]);

    assert_eq!(
        bound(&engine, "app/user.ts", ("called", "run")),
        Ok(("one/api.ts", "Api.run", confidence::UNIQUE))
    );
}

#[test]
fn a_call_on_an_imported_class_follows_the_re_exports_of_the_file_the_import_names() {
    for (index, imported) in [
        ("export { Api } from '../two/api';\n", "Api"),
        ("export * from '../two/api';\n", "Api"),
        (
            "export { Api as Client } from '../two/api';\n",
            "Client as Api",
        ),
        (
            "import { Api } from '../two/api';\nexport { Api };\n",
            "Api",
        ),
        (
            "import { Api as Held } from '../two/api';\nexport { Held as Api };\n",
            "Api",
        ),
    ] {
        let imports = format!("import {{ {imported} }} from './index';\n");
        assert_eq!(
            uses_below(&imports, &[("app/index.ts", index)]),
            both_in("two/api.ts", confidence::RECEIVER),
            "{index}"
        );
    }
}

/// A class of the name that a file keeps to itself.
const KEPT: &str = "class Api {
  static get(): number {
    return 3;
  }

  run(): number {
    return 3;
  }
}
";

#[test]
fn a_call_on_an_imported_class_binds_no_member_of_a_class_a_file_keeps_to_itself() {
    let in_a_body = format!("export function hidden() {{\n{KEPT}}}\n{TWO}");
    for (index, held, file) in [
        (
            format!("{KEPT}export {{ Api }} from '../two/api';\n"),
            "",
            "two/api.ts",
        ),
        (
            format!(
                "import {{ Api as Held }} from '../two/api';\n{KEPT}export {{ Held as Api }};\n"
            ),
            "",
            "two/api.ts",
        ),
        (
            "export * from './kept';\nexport * from '../two/api';\n".to_owned(),
            KEPT,
            "two/api.ts",
        ),
        (in_a_body, "", "app/index.ts"),
    ] {
        let kept = format!("{held}export const held = 1;\n");
        assert_eq!(
            uses_below(
                "import { Api } from './index';\n",
                &[("app/index.ts", &index), ("app/kept.ts", &kept)]
            ),
            both_in(file, confidence::RECEIVER),
            "{index}"
        );
    }
}

#[test]
fn a_call_on_a_default_import_binds_no_member_of_a_class_the_file_exports_by_the_name() {
    let module = format!(
        "{TWO}\nexport default class Held {{\n  run(): number {{\n    return 3;\n  }}\n}}\n"
    );
    let calls = uses_below(
        "import Api from '../three/api';\n",
        &[("three/api.ts", &module)],
    );

    assert!(
        !matches!(&calls[0], Ok((_, member, _)) if member.starts_with("Api.")),
        "{calls:?}"
    );
    assert_eq!(
        calls[1],
        Ok((
            "three/api.ts".to_owned(),
            "Held.run".to_owned(),
            confidence::RECEIVER
        ))
    );
}

#[test]
fn an_import_gives_what_the_file_exports_and_nothing_that_the_file_imports_for_itself() {
    for index in [
        "export * from './inner';\nexport * from '../two/api';\n",
        "export * from '../one/api';\nimport { Api } from '../two/api';\nexport { Api };\n",
        "import { Api } from '../one/api';\nexport * from '../two/api';\n",
    ] {
        let inner = "import { Api } from '../one/api';\nexport const held = new Api();\n";
        let user = format!("import {{ Api }} from './index';\n{USES}");
        let (_tree, engine) = build(&[
            ("one/api.ts", ONE),
            ("two/api.ts", TWO),
            ("app/inner.ts", inner),
            ("app/index.ts", index),
            ("app/user.ts", &user),
        ]);

        assert_eq!(
            uses(&engine),
            both_in("two/api.ts", confidence::RECEIVER),
            "{index}"
        );
        assert_eq!(
            bound(&engine, "app/user.ts", ("constructed", "Api")),
            Ok(("two/api.ts", "Api", confidence::IMPORT)),
            "{index}"
        );
    }
}

#[test]
fn a_default_import_binds_no_default_behind_an_export_of_everything() {
    let calls = uses_below(
        "import Api from './index';\n",
        &[
            (
                "app/held.ts",
                "export default class Held {\n  static get() {}\n\n  run() {}\n}\n",
            ),
            ("app/index.ts", "export * from './held';\n"),
        ],
    );

    for call in calls {
        assert!(
            !matches!(&call, Ok((_, _, tier)) if *tier >= confidence::SAME_FILE),
            "{call:?}"
        );
    }
}

#[test]
fn a_type_of_a_namespace_is_the_one_that_the_namespace_holds() {
    let user = "import { lib } from './names';

export function annotated(api: lib.Api): number {
  return api.run();
}

export function constructed(): number {
  const made = new lib.Api();
  return made.run();
}
";
    let declared = format!("{ONE}\nexport namespace lib {{\n{TWO}}}\n");
    let handed = format!("export * as lib from '../two/api';\n{ONE}");
    for (names, file, member) in [
        (declared, "app/names.ts", "lib.Api.run"),
        (handed, "two/api.ts", "Api.run"),
    ] {
        let (_tree, engine) = build(&[
            ("two/api.ts", TWO),
            ("app/names.ts", &names),
            ("app/user.ts", user),
        ]);
        for caller in ["annotated", "constructed"] {
            assert_eq!(
                bound(&engine, "app/user.ts", (caller, "run")),
                Ok((file, member, confidence::RECEIVER)),
                "{caller} {names}"
            );
        }
        assert_eq!(
            bound(&engine, "app/user.ts", ("constructed", "Api")).map(|(held, _, _)| held),
            Ok(file),
            "{names}"
        );
    }
}

#[test]
fn a_type_named_by_its_path_from_a_namespace_around_it_is_the_one_of_that_namespace() {
    let user = format!(
        "export namespace protocol {{\n  export namespace net {{\n{TWO}  }}\n\n\
         \x20 export namespace fetch {{\n    export function read(api: net.Api): number {{\n      \
         return api.run();\n    }}\n  }}\n}}\n"
    );
    let (_tree, engine) = build(&[("app/one.ts", ONE), ("app/user.ts", &user)]);

    assert_eq!(
        bound(&engine, "app/user.ts", ("read", "run")),
        Ok(("app/user.ts", "protocol.net.Api.run", confidence::RECEIVER))
    );
}

#[test]
fn a_class_of_a_namespace_hides_the_import_of_its_name_inside_that_namespace_alone() {
    let user = format!(
        "import {{ Api }} from '../one/api';\n\nexport namespace lib {{\n{TWO}{USES}}}\n\n\
         export function outside(api: Api): number {{\n  return api.run();\n}}\n"
    );
    let (_tree, engine) = build(&[("one/api.ts", ONE), ("app/user.ts", &user)]);

    for (call, member) in [
        (("written", "get"), "lib.Api.get"),
        (("constructed", "Api"), "lib.Api"),
        (("constructed", "run"), "lib.Api.run"),
    ] {
        assert_eq!(
            bound(&engine, "app/user.ts", call).map(|(file, member, _)| (file, member)),
            Ok(("app/user.ts", member)),
            "{call:?}"
        );
    }
    assert_eq!(
        bound(&engine, "app/user.ts", ("outside", "run")),
        Ok(("one/api.ts", "Api.run", confidence::RECEIVER))
    );
}

#[test]
fn a_plain_import_beside_a_renamed_one_of_the_name_keeps_the_file_it_names() {
    assert_eq!(
        uses_below(
            "import { Api as Far } from '../one/api';\nimport { Api } from '../two/api';\n",
            &[]
        ),
        both_in("two/api.ts", confidence::RECEIVER)
    );
}

#[test]
fn a_call_on_a_class_of_the_caller_s_file_binds_its_member() {
    assert_eq!(
        uses_below(TWO, &[]),
        both_in("app/user.ts", confidence::RECEIVER)
    );
}

#[test]
fn a_call_on_a_class_that_no_import_gives_binds_a_namesake_s_member_as_likely() {
    let user = USES.trim_start();
    let (_tree, engine) = build(&[("one/api.ts", ONE), ("app/user.ts", user)]);

    assert_eq!(uses(&engine), both_in("one/api.ts", confidence::UNIQUE));
}

#[test]
fn a_call_on_an_imported_class_that_inherits_the_member_binds_no_namesake_s_own() {
    let bare = "import { Base } from 'base';\n\nexport class Api extends Base {}\n";
    let user = format!("import {{ Api }} from '../three/api';\n{USES}");
    let (_tree, engine) = build(&[
        ("one/api.ts", ONE),
        ("three/api.ts", bare),
        ("app/user.ts", &user),
    ]);

    assert_eq!(uses(&engine), [const { Err(Miss::NotAdmitted) }; 2]);
}

#[test]
fn a_call_on_a_class_from_outside_the_tree_binds_no_namesake_s_member() {
    let calls = uses_below("import { Api } from 'api';\n", &[]);

    assert_eq!(calls, [Err(Miss::ExternalImport), Err(Miss::Ambiguous)]);
}

#[test]
fn a_call_on_a_class_of_a_module_that_a_declaration_file_declares_binds_its_member() {
    let ambient = "declare module 'api' {\n  export class Api {\n    static get(): number;\n\
                   \x20   run(): number;\n  }\n}\n";
    let named = uses_below(
        "import { Api } from 'api';\n",
        &[("types/api.d.ts", ambient)],
    );

    assert_eq!(
        named,
        ["api.Api.get", "api.Api.run"].map(|member| {
            Ok((
                "types/api.d.ts".to_owned(),
                member.to_owned(),
                confidence::RECEIVER,
            ))
        })
    );
}

#[test]
fn a_call_on_a_class_of_a_module_namespace_binds_the_member_of_the_file_the_namespace_names() {
    let user = "import * as lib from '../two/api';

export function written(): number {
  return lib.Api.get();
}

export function constructed(): number {
  const made = new lib.Api();
  return made.run();
}
";
    let (_tree, engine) = build(&[
        ("one/api.ts", ONE),
        ("two/api.ts", TWO),
        ("app/user.ts", user),
    ]);

    let [_, run] = both_in("two/api.ts", confidence::RECEIVER);
    assert_eq!(
        uses(&engine),
        [Err(Miss::NotAdmitted), run],
        "`lib.Api.get()` is read as a call on an unnamed value"
    );
}

#[test]
fn a_class_behind_a_namespace_that_a_file_hands_on_is_the_one_of_the_module_it_names() {
    let user = "import { all } from './names';

export function annotated(api: all.inner.Api): number {
  return api.run();
}

export function constructed(): number {
  const made = new all.inner.Api();
  return made.run();
}
";
    let (_tree, engine) = build(&[
        ("one/api.ts", ONE),
        ("two/api.ts", TWO),
        (
            "app/inner.ts",
            "import * as inner from '../two/api';\nexport { inner };\n",
        ),
        (
            "app/outer.ts",
            "import * as all from './inner';\nexport { all };\n",
        ),
        ("app/names.ts", "export * from './outer';\n"),
        ("app/user.ts", user),
    ]);

    for caller in ["annotated", "constructed"] {
        assert_eq!(
            bound(&engine, "app/user.ts", (caller, "run")),
            Ok(("two/api.ts", "Api.run", confidence::RECEIVER)),
            "{caller}"
        );
    }
}

#[test]
fn a_call_on_an_alias_binds_the_member_of_the_type_it_names() {
    let user = "import type { Client, Either, Loop } from './names';

export function one(api: Client): number {
  return api.run();
}

export function either(api: Either): number {
  return api.run();
}

export function looped(api: Loop): number {
  return api.run();
}
";
    let names = "import type { Api } from '../two/api';\n\n\
                 export type Client = Api;\nexport type Either = Api | Text;\n\
                 export interface Text {\n  size: number;\n}\n\
                 export type Loop = Round;\nexport type Round = Loop;\n";
    let (_tree, engine) = build(&[
        ("two/api.ts", TWO),
        ("app/names.ts", names),
        ("app/user.ts", user),
    ]);

    for caller in ["one", "either"] {
        assert_eq!(
            bound(&engine, "app/user.ts", (caller, "run")),
            Ok(("two/api.ts", "Api.run", confidence::RECEIVER)),
            "{caller}"
        );
    }
    assert!(!matches!(
        bound(&engine, "app/user.ts", ("looped", "run")),
        Ok((_, _, tier)) if tier >= confidence::SAME_FILE
    ));
}

#[test]
fn a_class_that_a_body_declares_hides_the_import_of_its_name_inside_that_body_alone() {
    let user = "import { Api } from '../two/api';

export function outside(): number {
  const made = new Api();
  return made.run();
}

export function inside(): number {
  class Api {
    run(): number {
      return 3;
    }
  }
  const made = new Api();
  return made.run();
}
";
    let (_tree, engine) = build(&[("two/api.ts", TWO), ("app/user.ts", user)]);

    let member = Ok(("two/api.ts", "Api.run", confidence::RECEIVER));
    assert_eq!(bound(&engine, "app/user.ts", ("outside", "run")), member);
    assert_eq!(
        bound(&engine, "app/user.ts", ("inside", "run")).map(|(file, _, _)| file),
        Ok("app/user.ts")
    );
}

#[test]
fn a_call_on_an_imported_value_binds_no_member_of_a_class_of_its_name() {
    let registry = "class Held {\n  get(): number {\n    return 3;\n  }\n}\n\nexport const Api = new Held();\n";
    let calls = uses_below(
        "import { Api } from '../three/registry';\n",
        &[("three/registry.ts", registry)],
    );

    assert!(
        !matches!(&calls[0], Ok((_, _, confidence)) if *confidence >= confidence::SAME_FILE),
        "{calls:?}"
    );
}

#[test]
fn a_generic_class_and_one_a_declaration_file_declares_bind_through_the_import() {
    let user = "import { Box } from '../two/box';

export function constructed(): number {
  const made = new Box<number>(1);
  return made.run();
}
";
    let one = "export class Box<T> {\n  run(): number {\n    return 1;\n  }\n}\n";
    let two = "export declare class Box<T> {\n  constructor(held: T);\n  run(): number;\n}\n";
    let (_tree, engine) = build(&[
        ("one/box.ts", one),
        ("two/box.d.ts", two),
        ("app/user.ts", user),
    ]);

    assert_eq!(
        bound(&engine, "app/user.ts", ("constructed", "run")),
        Ok(("two/box.d.ts", "Box.run", confidence::RECEIVER))
    );
}

#[test]
fn a_call_of_an_imported_name_binds_what_a_test_file_exports_and_no_value_a_body_declares_by_it() {
    let (_tree, engine) = build(&[
        (
            "helper.test.ts",
            "export function opened(): number {\n  return 1;\n}\n",
        ),
        (
            "app/user.ts",
            "import { opened } from '../helper.test';\n\n\
             export function imported() {\n  return opened();\n}\n\n\
             export function given(opened: () => number) {\n  return opened();\n}\n\n\
             export function made() {\n  const opened = imported();\n  return opened();\n}\n",
        ),
    ]);

    assert_eq!(
        bound(&engine, "app/user.ts", ("imported", "opened")),
        Ok(("helper.test.ts", "opened", confidence::IMPORT))
    );
    assert_eq!(
        bound(&engine, "app/user.ts", ("given", "opened")),
        Err(Miss::NotAdmitted)
    );
    assert_eq!(
        bound(&engine, "app/user.ts", ("made", "opened")),
        Ok(("app/user.ts", "opened", confidence::SAME_FILE))
    );
}

#[test]
fn a_call_on_a_value_that_no_file_declares_binds_an_interface_s_member_of_its_name_as_likely() {
    let (_tree, engine) = build(&[
        ("clock.d.ts", "interface Clock {\n  now(): number;\n}\n"),
        (
            "app/user.ts",
            "export function user() {\n  return Clock.now();\n}\n",
        ),
    ]);

    assert_eq!(
        bound(&engine, "app/user.ts", ("user", "now")),
        Ok(("clock.d.ts", "Clock.now", confidence::UNIQUE))
    );
}

#[test]
fn a_refresh_of_one_file_answers_as_a_build_of_the_changed_tree() {
    let importing = |module: &str| format!("import {{ Api }} from '{module}';\n{USES}");
    let (tree, mut engine) = build(&[
        ("one/api.ts", ONE),
        ("two/api.ts", TWO),
        ("app/index.ts", "export { Api } from '../one/api';\n"),
        ("app/user.ts", &importing("../two/api")),
    ]);
    assert_eq!(uses(&engine), both_in("two/api.ts", confidence::RECEIVER));

    for (path, source, expected) in [
        ("app/user.ts", importing("./index"), "one/api.ts"),
        (
            "app/index.ts",
            "export { Api } from '../two/api';\n".to_owned(),
            "two/api.ts",
        ),
    ] {
        // constraint: a refresh trusts a stamp only once its file last changed over two seconds before the walk began
        std::thread::sleep(Duration::from_millis(2100));
        write(tree.path(), path, &source);
        let refresh = engine
            .refresh_paths([path], None)
            .expect("the refresh completes");

        assert_eq!(refresh.errors().count(), 0);
        assert_eq!(
            uses(&engine),
            both_in(expected, confidence::RECEIVER),
            "{path}"
        );
    }
}
