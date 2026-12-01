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
                "</outline>",
            ]),
            lines(&[
                r#"<outline of="Jamfile" total="2">"#,
                r#"<symbol name="TargetType" kind="variable" lines="3"/>"#,
                r#"<symbol name="Sources" kind="variable" lines="4"/>"#,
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
                "in it</note>",
            ),
            r#"<file path="Jamfile"/>"#,
            "</importers>",
        ])]
    );
}
