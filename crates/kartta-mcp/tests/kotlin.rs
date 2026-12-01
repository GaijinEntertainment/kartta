//! The graph tools over a Kotlin file, their answers pinned in full.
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

const B_KT: &str = "package fx\n\nfun kotlinTwice(x: Int): Int = x * 2\n";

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
fn a_top_level_function_is_found_by_its_package_qualified_name_and_outlined() {
    let answers = answers(
        &[("B.kt", B_KT)],
        &[
            ("find_symbols", json!({"query": "kotlinTwice"})),
            ("file_outline", json!({"file": "B.kt"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<symbols of="kotlinTwice" total="1">"#,
                concat!(
                    r#"<hit name="kotlinTwice" qn="fx.kotlinTwice" kind="function" lang="jvm" loc="B.kt:3" "#,
                    r#"sig="fun kotlinTwice(x: Int): Int"/>"#,
                ),
                "</symbols>",
            ]),
            lines(&[
                r#"<outline of="B.kt" total="1">"#,
                concat!(
                    r#"<symbol name="kotlinTwice" qn="fx.kotlinTwice" kind="function" lines="3" "#,
                    r#"sig="fun kotlinTwice(x: Int): Int"/>"#,
                ),
                "</outline>",
            ]),
        ]
    );
}
