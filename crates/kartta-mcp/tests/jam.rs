//! The graph tools over Jam build files, their answers pinned in full.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and an integration test crate is built \
              without cfg(test), so the client's helpers fail the test by a failed expectation"
)]

#[expect(
    dead_code,
    reason = "the helpers serve every test crate, and this one calls some of them"
)]
mod common;

use serde_json::{Value, json};

use common::{Client, tree};

const JAMFILE: &str = "SubDir TOP app ;\n\nTargetType = exe ;\nSources = main.cpp util.cpp ;\n\n\
                       include $(TOP)/rules.jam ;\nBuildApp app : $(Sources) ;\n";
const RULES_JAM: &str = "rule BuildApp\n{\n  Main $(1) : $(2) ;\n}\n";
const MAIN_CPP: &str = "int jamMain() { return 0; }\n";

fn lines(lines: &[&str]) -> String {
    lines.join("\n")
}

fn answers(calls: &[(&str, Value)]) -> Vec<String> {
    let tree = tree(&[
        ("Jamfile", JAMFILE),
        ("rules.jam", RULES_JAM),
        ("main.cpp", MAIN_CPP),
    ]);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());
    calls
        .iter()
        .map(|(tool, arguments)| client.answer(tool, arguments))
        .collect()
}

#[test]
fn a_rule_is_found_by_its_name_and_outlined_with_its_file() {
    let answers = answers(&[
        ("find_symbols", json!({"query": "BuildApp"})),
        ("file_outline", json!({"file": "rules.jam"})),
        ("file_outline", json!({"file": "Jamfile"})),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<symbols of="BuildApp" total="1">"#,
                r#"<hit name="BuildApp" kind="function" lang="jam" loc="rules.jam:1-4" sig="rule BuildApp"/>"#,
                "</symbols>",
            ]),
            lines(&[
                r#"<outline of="rules.jam" total="1">"#,
                r#"<symbol name="BuildApp" kind="function" lines="1-4" sig="rule BuildApp"/>"#,
                concat!(
                    "<note>the jam graph records no variable set other than by a global assignment outside a ",
                    "rule's body - grep for one</note>",
                ),
                "</outline>",
            ]),
            lines(&[
                r#"<outline of="Jamfile" total="2">"#,
                r#"<symbol name="TargetType" kind="variable" lines="3"/>"#,
                r#"<symbol name="Sources" kind="variable" lines="4"/>"#,
                concat!(
                    "<note>the jam graph records no variable set other than by a global assignment outside a ",
                    "rule's body - grep for one</note>",
                ),
                "</outline>",
            ]),
        ]
    );
}

#[test]
fn the_jamfile_that_includes_a_rules_file_is_its_importer() {
    let answers = answers(&[("find_importers", json!({"file": "rules.jam"}))]);

    assert_eq!(
        answers,
        [lines(&[
            r#"<importers of="rules.jam" total="1">"#,
            concat!(
                "<note>the jam graph counts the Jam files whose include statement names this file first in its list, ",
                "by a literal path beside the including file or from the root, or by the literal tail after the ",
                "expansions it starts with, as in $(TOP)/rules.jam, from the root or as the one file whose path ends ",
                "in it; and the Jam files that list it as a dependency, which the build rules include at run time: a ",
                "word of UseProgLibs or ImportProgLibs names the file an include of $(Root)/prog/<word>/jamfile ",
                "names, one of UseRootLibs that of $(Root)/<word>/jamfile, and one of Dependencies that of the path ",
                "it spells</note>",
            ),
            r#"<file path="Jamfile"/>"#,
            "</importers>",
        ])]
    );
}

#[test]
fn the_jamfile_that_invokes_a_rule_is_its_caller() {
    let answers = answers(&[
        ("find_callers", json!({"name": "BuildApp"})),
        ("find_references", json!({"name": "Sources"})),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="BuildApp" total="1">"#,
                r#"<match lang="jam" of="BuildApp" loc="rules.jam:1-4" total="0" file_scope="1">"#,
                r#"<file_scope path="Jamfile" confidence="likely" hops="1" at="7"/>"#,
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<references of="Sources" total="1">"#,
                r#"<match lang="jam" of="Sources" loc="Jamfile:4" kind="variable" total="0" file_scope="1">"#,
                r#"<file_scope path="Jamfile" at="7"/>"#,
                "</match>",
                "</references>",
            ]),
        ]
    );
}

#[test]
fn a_rule_that_invokes_another_is_its_caller_at_the_invocation() {
    let tree = tree(&[(
        "lib.jam",
        "Prefix = lib ;\nrule Inner { }\nrule Outer\n{\n  Inner $(Prefix) ;\n}\n",
    )]);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    assert_eq!(
        [
            client.answer("find_callers", &json!({"name": "Inner"})),
            client.answer("find_references", &json!({"name": "Prefix"})),
        ],
        [
            lines(&[
                r#"<callers of="Inner" total="1">"#,
                r#"<match lang="jam" of="Inner" loc="lib.jam:2" total="1" consumers="1">"#,
                r#"<ref name="Outer" loc="lib.jam:3-6" role="consumer" hops="1" at="5"/>"#,
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<references of="Prefix" total="1">"#,
                concat!(
                    r#"<match lang="jam" of="Prefix" loc="lib.jam:1" kind="variable" total="1" files="1" "#,
                    r#"reads="1">"#,
                ),
                r#"<file path="lib.jam" total="1">"#,
                r#"<ref name="Outer" lines="3-6" role="consumer" site="read" at="5"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ]
    );
}

#[test]
fn a_rule_reads_the_variable_an_included_file_assigns() {
    let tree = tree(&[
        ("base.jam", "Opt = -O2 ;\n"),
        (
            "jamfile",
            "include $(TOP)/base.jam ;\nrule Use\n{\n  Echo $(Opt) ;\n}\n",
        ),
    ]);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    assert_eq!(
        client.answer("find_references", &json!({"name": "Opt"})),
        lines(&[
            r#"<references of="Opt" total="1">"#,
            concat!(
                r#"<match lang="jam" of="Opt" loc="base.jam:1" kind="variable" total="1" files="1" "#,
                r#"reads="1">"#,
            ),
            r#"<file path="jamfile" total="1">"#,
            concat!(
                r#"<ref name="Use" lines="2-5" role="consumer" site="read" at="4" "#,
                r#"confidence="likely"/>"#,
            ),
            "</file>",
            "</match>",
            "</references>",
        ])
    );
}

#[test]
fn the_jamfile_whose_sources_name_a_file_of_another_language_is_listed_among_its_importers() {
    let tree = tree(&[
        (
            "prog/lib/a/jamfile",
            "Location = prog/lib/a ;\nTarget = a ;\nSources = a.cpp ;\nSources += a.cpp res/a.rc ;\n",
        ),
        (
            "prog/lib/a/a.cpp",
            "#include \"a.h\"\nint a() { return 1; }\n",
        ),
        ("prog/lib/a/a.h", "int a();\n"),
        ("prog/lib/a/all.cpp", "#include \"a.cpp\"\n"),
        ("prog/lib/a/res/a.rc", "1 ICON a.ico\n"),
    ]);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());
    let jam_counts = concat!(
        "the jam graph counts the Jam files whose Sources list names this file, below the directory their ",
        r#"Location names or beside them where none holds, and those whose include statement or dependency list "#,
        r#"names it, listed with lang="jam""#,
    );

    assert_eq!(
        [
            client.answer("find_importers", &json!({"file": "prog/lib/a/a.cpp"})),
            client.answer("find_importers", &json!({"file": "prog/lib/a/a.h"})),
            client.answer("find_importers", &json!({"file": "prog/lib/a/res/a.rc"})),
        ],
        [
            lines(&[
                r#"<importers of="prog/lib/a/a.cpp" total="2">"#,
                &format!(
                    "<note>the cpp graph counts the files whose #include names this file, and none through a \
                     #include of a macro; {jam_counts}</note>"
                ),
                r#"<file path="prog/lib/a/jamfile" lang="jam"/>"#,
                r#"<file path="prog/lib/a/all.cpp"/>"#,
                "</importers>",
            ]),
            lines(&[
                r#"<importers of="prog/lib/a/a.h" total="2">"#,
                "<note>the cpp graph counts the files whose #include names this file, and none through a #include \
                 of a macro</note>",
                r#"<file path="prog/lib/a/a.cpp"/>"#,
                r#"<file path="prog/lib/a/all.cpp" hops="2"/>"#,
                "</importers>",
            ]),
            lines(&[
                r#"<importers of="prog/lib/a/res/a.rc" total="1">"#,
                &format!(
                    "<note>no indexed language claims this file, so no code graph holds it - read or grep it; \
                     {jam_counts}</note>"
                ),
                r#"<file path="prog/lib/a/jamfile" lang="jam"/>"#,
                "</importers>",
            ]),
        ]
    );
}

#[test]
fn a_jamfile_that_names_a_library_in_a_dependency_list_is_an_importer_of_its_jamfile() {
    let tree = tree(&[
        (
            "prog/_jBuild/build.jam",
            concat!(
                "rule ProcessTargetVariables\n{\n  for t in $(UseProgLibs) {\n",
                "    Dependencies += $(Root)/prog/$(t)/jamfile ;\n  }\n  UseProgLibs = ;\n}\n\n",
                "ProcessTargetVariables ;\n\nfor t_jamfile in $(Dependencies) {\n  include $(t_jamfile) ;\n}\n",
            ),
        ),
        (
            "prog/app/jamfile",
            "Root ?= ../.. ;\nTarget = app ;\nUseProgLibs = lib/a ;\ninclude $(Root)/prog/_jBuild/build.jam ;\n",
        ),
        ("prog/lib/a/jamfile", "Target = a ;\n"),
        (
            "prog/app2/jamfile",
            "Root ?= ../.. ;\ninclude $(Root)/prog/lib/b/jamfile ;\n",
        ),
        ("prog/lib/b/jamfile", "Target = b ;\n"),
    ]);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    let listed = |answer: String| -> Vec<String> {
        answer
            .lines()
            .filter(|line| line.starts_with("<file "))
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(
        [
            listed(client.answer("find_importers", &json!({"file": "prog/lib/a/jamfile"}))),
            listed(client.answer("find_importers", &json!({"file": "prog/lib/b/jamfile"}))),
        ],
        [
            [r#"<file path="prog/app/jamfile"/>"#],
            [r#"<file path="prog/app2/jamfile"/>"#],
        ]
    );
}
