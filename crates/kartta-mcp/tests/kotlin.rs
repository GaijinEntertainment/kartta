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

#[test]
fn a_call_on_a_generic_type_reaches_no_class_that_gives_it_other_type_arguments() {
    let answers = answers(
        &[
            (
                "p/Box.java",
                "package p;\npublic interface Box<T> { T get(); }\n",
            ),
            (
                "p/BoolBox.java",
                "package p;\npublic class BoolBox implements Box<Boolean> { public Boolean get() { return true; } }\n",
            ),
            (
                "p/StrBox.java",
                "package p;\npublic class StrBox implements Box<String> { public String get() { return \"\"; } }\n",
            ),
            (
                "p/A.java",
                concat!(
                    "package p;\n",
                    "public class A {\n",
                    "    void f(Box<Boolean> b) { b.get(); }\n",
                    "    void h(Box<?> w) { w.get(); }\n",
                    "}\n",
                ),
            ),
            (
                "k/K.kt",
                "package p\n\nclass K {\n    fun f(b: Box<Boolean>) { b.get() }\n}\n",
            ),
        ],
        &[
            ("find_callers", json!({"name": "p.StrBox.get"})),
            ("find_callees", json!({"name": "p.K.f"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="p.StrBox.get" total="1">"#,
                r#"<match lang="jvm" of="get" qn="p.StrBox.get" loc="p/StrBox.java:2" total="1" consumers="1">"#,
                concat!(
                    r#"<ref name="h" qn="p.A.h" loc="p/A.java:4" role="consumer" through="p.Box.get" hops="1" "#,
                    r#"at="4"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callees of="p.K.f" total="1">"#,
                r#"<match lang="jvm" of="f" qn="p.K.f" loc="k/K.kt:4" total="2" unexpanded="2">"#,
                r#"<ref name="get" qn="p.Box.get" loc="p/Box.java:2" role="consumer" hops="1" at="4"/>"#,
                concat!(
                    r#"<ref name="get" qn="p.BoolBox.get" loc="p/BoolBox.java:2" role="consumer" "#,
                    r#"through="p.Box.get" hops="1" at="4"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn a_call_two_overloads_take_by_its_argument_count_binds_the_first_as_likely() {
    let answers = answers(
        &[(
            "p/K.kt",
            concat!(
                "package p\n\nclass K {\n",
                "    fun g(x: Int) { }\n",
                "    fun g(s: String) { }\n",
                "    fun byTypeK() { g(\"s\") }\n",
                "}\n",
            ),
        )],
        &[("find_callees", json!({"name": "p.K.byTypeK"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="p.K.byTypeK" total="1">"#,
            r#"<match lang="jvm" of="byTypeK" qn="p.K.byTypeK" loc="p/K.kt:6" total="1" unexpanded="1">"#,
            r#"<ref name="g" qn="p.K.g" loc="p/K.kt:4" role="consumer" confidence="likely" hops="1" at="6"/>"#,
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_with_a_lambda_after_its_parenthesized_arguments_binds_the_function_that_takes_both() {
    let answers = answers(
        &[(
            "p/a.kt",
            concat!(
                "package p\n\nfun two(a: Int, b: () -> Unit) {}\n\n",
                "fun same() {\n",
                "    two(1) { }\n",
                "}\n",
            ),
        )],
        &[("find_callees", json!({"name": "p.same"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="p.same" total="1">"#,
            r#"<match lang="jvm" of="same" qn="p.same" loc="p/a.kt:5-7" total="1" unexpanded="1">"#,
            r#"<ref name="two" qn="p.two" loc="p/a.kt:3" role="consumer" hops="1" at="6"/>"#,
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_bound_to_a_function_reaches_only_the_overrides_below_it_and_none_from_a_private_one() {
    let answers = answers(
        &[(
            "p/a.kt",
            concat!(
                "package p\n",
                "\n",
                "open class Base {\n",
                "    private fun h() {}\n",
                "    protected open fun k() {}\n",
                "    fun g() { h(); k() }\n",
                "}\n",
                "\n",
                "class Sub : Base() {\n",
                "    private fun h() {}\n",
                "    override fun k() {}\n",
                "    fun k(n: Int) {}\n",
                "}\n",
            ),
        )],
        &[("find_callees", json!({"name": "p.Base.g"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="p.Base.g" total="1">"#,
            r#"<match lang="jvm" of="g" qn="p.Base.g" loc="p/a.kt:6" total="3" unexpanded="3">"#,
            r#"<ref name="h" qn="p.Base.h" loc="p/a.kt:4" role="consumer" hops="1" at="6"/>"#,
            r#"<ref name="k" qn="p.Base.k" loc="p/a.kt:5" role="consumer" hops="1" at="6"/>"#,
            concat!(
                r#"<ref name="k" qn="p.Sub.k" loc="p/a.kt:11" role="consumer" through="p.Base.k" hops="1" "#,
                r#"at="6"/>"#,
            ),
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_of_a_function_after_a_primary_constructor_on_its_own_line_binds_it_in_its_package() {
    let answers = answers(
        &[
            (
                "a.kt",
                "package p\n\nclass A\n(val x: Int)\n\nfun helper(): Int = 1\n",
            ),
            ("c.kt", "package p\n\nfun use(): Int = helper()\n"),
            ("q/b.kt", "package q\n\nfun helper(): Int = 2\n"),
        ],
        &[("find_callees", json!({"name": "use"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="use" total="1">"#,
            r#"<match lang="jvm" of="use" qn="p.use" loc="c.kt:3" total="1" unexpanded="1">"#,
            concat!(
                r#"<ref name="helper" qn="p.helper" loc="a.kt:6" role="consumer" confidence="likely" hops="1" "#,
                r#"at="3"/>"#,
            ),
            "</match>",
            "</callees>",
        ])]
    );
}
