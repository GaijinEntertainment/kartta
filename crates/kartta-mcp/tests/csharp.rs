//! The graph tools over a C# file, their answers pinned in full.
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

const C_CS: &str =
    "namespace Fx;\n\npublic class C {\n    public int CsharpTwice(int x) { return x * 2; }\n}\n";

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
fn a_method_is_found_by_its_namespace_qualified_name_and_outlined_with_its_class() {
    let answers = answers(
        &[("C.cs", C_CS)],
        &[
            ("find_symbols", json!({"query": "CsharpTwice"})),
            ("file_outline", json!({"file": "C.cs"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<symbols of="CsharpTwice" total="1">"#,
                concat!(
                    r#"<hit name="CsharpTwice" qn="Fx.C.CsharpTwice" owner="C" kind="method" lang="csharp" "#,
                    r#"loc="C.cs:4" sig="public int CsharpTwice(int x)"/>"#,
                ),
                "</symbols>",
            ]),
            lines(&[
                r#"<outline of="C.cs" total="2">"#,
                r#"<symbol name="C" qn="Fx.C" kind="class" lines="3-5" sig="public class C"/>"#,
                concat!(
                    r#"<symbol name="CsharpTwice" qn="Fx.C.CsharpTwice" owner="C" kind="method" lines="4" "#,
                    r#"sig="public int CsharpTwice(int x)"/>"#,
                ),
                "</outline>",
            ]),
        ]
    );
}
