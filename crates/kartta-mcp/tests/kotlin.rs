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

const MIXED: &[(&str, &str)] = &[
    (
        "src/main/java/fx/model/User.java",
        "package fx.model;\n\npublic class User {\n    public void save() {}\n}\n",
    ),
    (
        "src/main/java/fx/app/Main.java",
        concat!(
            "package fx.app;\n",
            "\n",
            "import fx.util.Strings;\n",
            "\n",
            "public class Main {\n",
            "    void go() {\n",
            "        new Strings().shout(\"a\");\n",
            "    }\n",
            "}\n",
        ),
    ),
    (
        "src/main/kotlin/fx/util/Strings.kt",
        "package fx.util\n\nclass Strings {\n    fun shout(text: String): String = text\n}\n",
    ),
    (
        "src/main/kotlin/fx/app/App.kt",
        concat!(
            "package fx.app\n",
            "\n",
            "import fx.model.User\n",
            "\n",
            "class App {\n",
            "    fun run() {\n",
            "        val user = User()\n",
            "        user.save()\n",
            "    }\n",
            "}\n",
        ),
    ),
];

#[test]
fn a_kotlin_call_binds_a_java_method_and_a_java_call_binds_a_kotlin_method() {
    let answers = answers(
        MIXED,
        &[
            ("find_callers", json!({"name": "save"})),
            ("find_callers", json!({"name": "shout"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="save" total="1">"#,
                concat!(
                    r#"<match lang="jvm" of="save" qn="fx.model.User.save" loc="src/main/java/fx/model/User.java:4" "#,
                    r#"total="1" consumers="1">"#,
                ),
                concat!(
                    r#"<ref name="run" qn="fx.app.App.run" loc="src/main/kotlin/fx/app/App.kt:6-9" "#,
                    r#"role="consumer" hops="1" at="8"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="shout" total="1">"#,
                concat!(
                    r#"<match lang="jvm" of="shout" qn="fx.util.Strings.shout" "#,
                    r#"loc="src/main/kotlin/fx/util/Strings.kt:4" total="1" consumers="1">"#,
                ),
                concat!(
                    r#"<ref name="go" qn="fx.app.Main.go" loc="src/main/java/fx/app/Main.java:6-8" "#,
                    r#"role="consumer" hops="1" at="7"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
        ]
    );
}
