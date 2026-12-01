//! The graph tools over a Java file, their answers pinned in full.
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

const A_JAVA: &str =
    "package fx;\n\npublic class A {\n    public int javaTwice(int x) { return x * 2; }\n}\n";

fn lines(lines: &[&str]) -> String {
    lines.join("\n")
}

fn answers(files: &[(&str, &str)], calls: &[(&str, Value)]) -> Vec<String> {
    let tree = tree(files);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());
    calls
        .iter()
        .map(|(tool, arguments)| client.answer(tool, arguments))
        .collect()
}

#[test]
fn a_method_is_found_by_its_package_qualified_name_and_outlined_with_its_class() {
    let answers = answers(
        &[("A.java", A_JAVA)],
        &[
            ("find_symbols", json!({"query": "javaTwice"})),
            ("file_outline", json!({"file": "A.java"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<symbols of="javaTwice" total="1">"#,
                concat!(
                    r#"<hit name="javaTwice" qn="fx.A.javaTwice" owner="A" kind="method" lang="jvm" loc="A.java:4" "#,
                    r#"sig="public int javaTwice(int x)"/>"#,
                ),
                "</symbols>",
            ]),
            lines(&[
                r#"<outline of="A.java" total="2">"#,
                r#"<symbol name="A" qn="fx.A" kind="class" lines="3-5" sig="public class A"/>"#,
                concat!(
                    r#"<symbol name="javaTwice" qn="fx.A.javaTwice" owner="A" kind="method" lines="4" "#,
                    r#"sig="public int javaTwice(int x)"/>"#,
                ),
                "</outline>",
            ]),
        ]
    );
}
