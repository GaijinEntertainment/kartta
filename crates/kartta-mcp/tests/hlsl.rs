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
                "<note>the dshl graph records no #define macro, enumerator or namespace - grep for one</note>",
                "</outline>",
            ]),
        ]
    );
}

#[test]
fn a_file_of_another_language_whose_include_names_the_file_is_listed_among_its_importers() {
    let answers = answers(
        &[
            ("a.hlsli", "float twice(float x) { return x * 2; }\n"),
            (
                "c.hlsl",
                "#include \"a.hlsli\"\nfloat use(float y) { return twice(y); }\n",
            ),
            ("b.cpp", "#include \"a.hlsli\"\nint main() { return 0; }\n"),
            ("d.h", "#define SIZE 4\n"),
            ("e.cpp", "#include \"d.h\"\nint k = SIZE;\n"),
            (
                "s.dshl",
                concat!(
                    "shader s {\n  hlsl(ps) {\n    #include \"d.h\"\n",
                    "    float4 main_ps() : SV_Target { return SIZE; }\n  }\n}\n",
                ),
            ),
        ],
        &[
            ("find_importers", json!({"file": "a.hlsli"})),
            ("find_importers", json!({"file": "d.h"})),
        ],
    );
    let cpp = "the cpp graph counts the files whose #include names this file, and none through a #include of a macro";
    let dshl = "the dshl graph counts the files whose include, or #include inside an hlsl block, names this file";

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<importers of="a.hlsli" total="2">"#,
                &format!(r#"<note>{dshl}; {cpp}, listed with lang="cpp"</note>"#),
                r#"<file path="b.cpp" lang="cpp"/>"#,
                r#"<file path="c.hlsl"/>"#,
                "</importers>",
            ]),
            lines(&[
                r#"<importers of="d.h" total="2">"#,
                &format!(r#"<note>{cpp}; {dshl}, listed with lang="dshl"</note>"#),
                r#"<file path="s.dshl" lang="dshl"/>"#,
                r#"<file path="e.cpp"/>"#,
                "</importers>",
            ]),
        ]
    );
}
