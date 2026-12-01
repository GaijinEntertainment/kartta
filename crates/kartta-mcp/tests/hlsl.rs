//! The graph tools over an HLSL file, their answers pinned in full.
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

const S_HLSL: &str = "float hlslTwice(float x) { return x * 2.0; }\n";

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
fn a_function_is_found_on_its_line_and_outlined() {
    let answers = answers(
        &[("s.hlsl", S_HLSL)],
        &[
            ("find_symbols", json!({"query": "hlslTwice"})),
            ("file_outline", json!({"file": "s.hlsl"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<symbols of="hlslTwice" total="1">"#,
                concat!(
                    r#"<hit name="hlslTwice" kind="function" lang="dshl" loc="s.hlsl:1" "#,
                    r#"sig="float hlslTwice(float x)"/>"#,
                ),
                "</symbols>",
            ]),
            lines(&[
                r#"<outline of="s.hlsl" total="1">"#,
                r#"<symbol name="hlslTwice" kind="function" lines="1" sig="float hlslTwice(float x)"/>"#,
                "</outline>",
            ]),
        ]
    );
}
