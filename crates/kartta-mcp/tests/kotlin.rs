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
fn a_call_on_a_generic_type_reaches_no_class_one_of_whose_supertypes_gives_it_other_type_arguments()
{
    let answers = answers(
        &[
            (
                "p/Box.java",
                "package p;\npublic interface Box<T> { T get(); }\n",
            ),
            (
                "p/Named.java",
                "package p;\npublic interface Named<T> extends Box<T> { }\n",
            ),
            (
                "p/StrBox.java",
                concat!(
                    "package p;\n",
                    "public class StrBox implements Named<String>, Box<String> {\n",
                    "    public String get() { return \"\"; }\n}\n",
                ),
            ),
            (
                "k/K.kt",
                "package p\n\nclass K {\n    fun f(b: Box<Boolean>) { b.get() }\n}\n",
            ),
        ],
        &[("find_callees", json!({"name": "p.K.f"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="p.K.f" total="1">"#,
            r#"<match lang="jvm" of="f" qn="p.K.f" loc="k/K.kt:4" total="1" unexpanded="1">"#,
            r#"<ref name="get" qn="p.Box.get" loc="p/Box.java:2" role="consumer" hops="1" at="4"/>"#,
            "</match>",
            "</callees>",
        ])]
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

#[test]
fn a_call_on_a_value_binds_an_extension_function_of_the_receiver_s_type_its_file_sees() {
    let answers = answers(
        &[
            (
                "p/a.kt",
                concat!(
                    "package p\n",
                    "\n",
                    "fun String.shout(): String = this\n",
                    "\n",
                    "class C {\n",
                    "    fun m() {}\n",
                    "}\n",
                    "\n",
                    "fun String.twice(): String = shout()\n",
                    "\n",
                    "fun use(s: String, c: C) {\n",
                    "    s.shout()\n",
                    "    c.m()\n",
                    "}\n",
                    "\n",
                    "fun C.m() {}\n",
                ),
            ),
            (
                "p/b.kt",
                "package p\n\nfun C.ext() {}\n\nfun other(c: C) {\n    c.ext()\n}\n",
            ),
            (
                "p/J.java",
                "package p;\n\nclass J {\n    void run(C c) {\n        c.ext();\n    }\n}\n",
            ),
        ],
        &[
            ("find_callees", json!({"name": "p.use"})),
            ("find_callees", json!({"name": "p.other"})),
            ("find_callers", json!({"name": "p.shout"})),
            ("find_callees", json!({"name": "p.J.run"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="p.use" total="1">"#,
                r#"<match lang="jvm" of="use" qn="p.use" loc="p/a.kt:11-14" total="2" unexpanded="2">"#,
                r#"<ref name="shout" qn="p.shout" loc="p/a.kt:3" role="consumer" hops="1" at="12"/>"#,
                r#"<ref name="m" qn="p.C.m" loc="p/a.kt:6" role="consumer" hops="1" at="13"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="p.other" total="1">"#,
                r#"<match lang="jvm" of="other" qn="p.other" loc="p/b.kt:5-7" total="1" unexpanded="1">"#,
                r#"<ref name="ext" qn="p.ext" loc="p/b.kt:3" role="consumer" hops="1" at="6"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callers of="p.shout" total="1">"#,
                r#"<match lang="jvm" of="shout" qn="p.shout" loc="p/a.kt:3" total="2" consumers="2">"#,
                r#"<ref name="twice" qn="p.twice" loc="p/a.kt:9" role="consumer" hops="1" at="9"/>"#,
                r#"<ref name="use" qn="p.use" loc="p/a.kt:11-14" role="consumer" hops="1" at="12"/>"#,
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callees of="p.J.run" total="1">"#,
                r#"<match lang="jvm" of="run" qn="p.J.run" loc="p/J.java:4-6" total="0" unresolved="1">"#,
                concat!(
                    "no callees - no call in its body binds a definition the graph holds; each unresolved record is a ",
                    "call that binds none, and its miss says why",
                ),
                r#"<unresolved name="ext" receiver=".p.C" at="5" miss="not_admitted"/>"#,
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn a_call_binds_an_imported_extension_of_a_type_above_its_receiver_s_and_on_an_unknown_value_as_a_guess()
 {
    let answers = answers(
        &[
            (
                "p/base.kt",
                concat!(
                    "package p\n",
                    "\n",
                    "open class Base\n",
                    "\n",
                    "class Derived : Base()\n",
                    "\n",
                    "fun Int.ping() {}\n",
                    "\n",
                    "fun Base.ping() {}\n",
                    "\n",
                    "fun Base.pong() {}\n",
                ),
            ),
            (
                "q/use.kt",
                concat!(
                    "package q\n",
                    "\n",
                    "import p.Derived\n",
                    "import p.ping\n",
                    "import p.pong\n",
                    "\n",
                    "fun make(): Derived = Derived()\n",
                    "\n",
                    "fun use(d: Derived, n: Long) {\n",
                    "    d.ping()\n",
                    "    make().pong()\n",
                    "    n.ping()\n",
                    "}\n",
                ),
            ),
        ],
        &[("find_callees", json!({"name": "q.use"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="q.use" total="1">"#,
            concat!(
                r#"<match lang="jvm" of="use" qn="q.use" loc="q/use.kt:9-13" total="3" unexpanded="3" "#,
                r#"unresolved="1">"#,
            ),
            concat!(
                r#"<ref name="ping" qn="p.ping" loc="p/base.kt:9" role="consumer" confidence="likely" hops="1" "#,
                r#"at="10"/>"#,
            ),
            concat!(
                r#"<ref name="pong" qn="p.pong" loc="p/base.kt:11" role="consumer" confidence="guess" hops="1" "#,
                r#"at="11"/>"#,
            ),
            r#"<ref name="make" qn="q.make" loc="q/use.kt:7" role="consumer" hops="1" at="11"/>"#,
            r#"<unresolved name="ping" receiver=".q.Long" at="12" miss="not_admitted"/>"#,
            "</match>",
            "</callees>",
        ])]
    );
}

const COMPANIONS: &[(&str, &str)] = &[
    (
        "p/Channel.kt",
        concat!(
            "package p\n",
            "\n",
            "interface Channel {\n",
            "    companion object Factory {\n",
            "        const val BUFFERED: Int = -2\n",
            "        fun make(): Int = 1\n",
            "    }\n",
            "}\n",
        ),
    ),
    (
        "p/BufferedChannel.kt",
        concat!(
            "package p\n",
            "\n",
            "open class Base {\n",
            "    companion object {\n",
            "        const val LIMIT: Int = 8\n",
            "    }\n",
            "}\n",
            "\n",
            "class BufferedChannel : Base(), Channel {\n",
            "    fun state(): Any = BUFFERED\n",
            "    fun limit(): Int = LIMIT\n",
            "    fun made(): Int = make()\n",
            "}\n",
            "\n",
            "internal val BUFFERED = Any()\n",
            "\n",
            "fun make(): Int = 2\n",
        ),
    ),
    (
        "q/Reader.kt",
        concat!(
            "package q\n",
            "\n",
            "import p.Channel\n",
            "\n",
            "class Reader {\n",
            "    fun capacity(): Int = Channel.BUFFERED\n",
            "}\n",
        ),
    ),
];

#[test]
fn a_bare_name_in_a_class_reaches_its_superclass_s_companion_and_not_an_interface_s() {
    let answers = answers(
        COMPANIONS,
        &[
            ("find_references", json!({"name": "p.BUFFERED"})),
            (
                "find_references",
                json!({"name": "p.Channel.Factory.BUFFERED"}),
            ),
            ("find_references", json!({"name": "p.Base.LIMIT"})),
            ("find_callers", json!({"name": "p.make"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="p.BUFFERED" total="1">"#,
                concat!(
                    r#"<match lang="jvm" of="BUFFERED" qn="p.BUFFERED" loc="p/BufferedChannel.kt:15" "#,
                    r#"kind="variable" total="1" files="1" reads="1">"#,
                ),
                r#"<file path="p/BufferedChannel.kt" total="1">"#,
                r#"<ref name="state" qn="p.BufferedChannel.state" lines="10" role="consumer" site="read" at="10"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="p.Channel.Factory.BUFFERED" total="1">"#,
                concat!(
                    r#"<match lang="jvm" of="BUFFERED" qn="p.Channel.Factory.BUFFERED" loc="p/Channel.kt:5" "#,
                    r#"kind="field" total="1" files="1" reads="1">"#,
                ),
                r#"<file path="q/Reader.kt" total="1">"#,
                r#"<ref name="capacity" qn="q.Reader.capacity" lines="6" role="consumer" site="read" at="6"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="p.Base.LIMIT" total="1">"#,
                concat!(
                    r#"<match lang="jvm" of="LIMIT" qn="p.Base.LIMIT" loc="p/BufferedChannel.kt:5" kind="field" "#,
                    r#"total="1" files="1" reads="1">"#,
                ),
                r#"<file path="p/BufferedChannel.kt" total="1">"#,
                r#"<ref name="limit" qn="p.BufferedChannel.limit" lines="11" role="consumer" site="read" at="11"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<callers of="p.make" total="1">"#,
                r#"<match lang="jvm" of="make" qn="p.make" loc="p/BufferedChannel.kt:17" total="1" consumers="1">"#,
                concat!(
                    r#"<ref name="made" qn="p.BufferedChannel.made" loc="p/BufferedChannel.kt:12" role="consumer" "#,
                    r#"hops="1" at="12"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
        ]
    );
}

#[test]
fn a_construction_reaches_the_secondary_constructor_that_takes_its_count_of_arguments() {
    let answers = answers(
        &[(
            "fx/Store.kt",
            concat!(
                "package fx\n\nclass Store {\n",
                "    constructor() {}\n",
                "    constructor(size: Int) {}\n",
                "}\n\nfun make(): Store = Store(1)\n",
            ),
        )],
        &[("find_callees", json!({"name": "fx.make"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="fx.make" total="1">"#,
            r#"<match lang="jvm" of="make" qn="fx.make" loc="fx/Store.kt:8" total="2" unexpanded="2">"#,
            r#"<ref name="Store" qn="fx.Store" loc="fx/Store.kt:3-6" role="consumer" hops="1" at="8"/>"#,
            r#"<ref name="Store" qn="fx.Store.Store" loc="fx/Store.kt:5" role="consumer" hops="1" at="8"/>"#,
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_that_extension_overloads_of_one_type_take_binds_the_first_as_likely() {
    let answers = answers(
        &[(
            "p/call.kt",
            concat!(
                "package p\n",
                "\n",
                "interface Call<T>\n",
                "\n",
                "fun <T : Any> Call<T>.await(): T = TODO()\n",
                "\n",
                "fun <T : Any> Call<T?>.await(): T? = TODO()\n",
                "\n",
                "fun use(c: Call<String?>) {\n",
                "    c.await()\n",
                "}\n",
            ),
        )],
        &[("find_callees", json!({"name": "p.use"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="p.use" total="1">"#,
            r#"<match lang="jvm" of="use" qn="p.use" loc="p/call.kt:9-11" total="1" unexpanded="1">"#,
            concat!(
                r#"<ref name="await" qn="p.await" loc="p/call.kt:5" role="consumer" confidence="likely" hops="1" "#,
                r#"at="10"/>"#,
            ),
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_on_a_value_of_a_type_the_walk_cannot_name_binds_the_first_extension_its_file_offers_as_a_guess()
 {
    let answers = answers(
        &[(
            "p/a.kt",
            concat!(
                "package p\n",
                "\n",
                "interface A\n",
                "\n",
                "interface B\n",
                "\n",
                "fun A.go() {}\n",
                "\n",
                "fun B.go() {}\n",
                "\n",
                "fun make(): B = TODO()\n",
                "\n",
                "fun use(b: B) {\n",
                "    make().go()\n",
                "    b.go()\n",
                "}\n",
            ),
        )],
        &[("find_callees", json!({"name": "p.use"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="p.use" total="1">"#,
            r#"<match lang="jvm" of="use" qn="p.use" loc="p/a.kt:13-16" total="3" unexpanded="3">"#,
            concat!(
                r#"<ref name="go" qn="p.go" loc="p/a.kt:7" role="consumer" confidence="guess" hops="1" "#,
                r#"at="14"/>"#,
            ),
            r#"<ref name="go" qn="p.go" loc="p/a.kt:9" role="consumer" hops="1" at="15"/>"#,
            r#"<ref name="make" qn="p.make" loc="p/a.kt:11" role="consumer" hops="1" at="14"/>"#,
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_on_a_value_of_a_type_an_on_demand_import_supplies_binds_the_extension_of_that_type() {
    let answers = answers(
        &[
            (
                "p/a.kt",
                concat!(
                    "package p\n",
                    "\n",
                    "interface A\n",
                    "\n",
                    "interface B\n",
                    "\n",
                    "fun A.go() {}\n",
                    "\n",
                    "fun B.go() {}\n",
                    "\n",
                    "class C : B\n",
                ),
            ),
            (
                "q/use.kt",
                concat!(
                    "package q\n",
                    "\n",
                    "import p.*\n",
                    "\n",
                    "fun use() {\n",
                    "    val c = C()\n",
                    "    c.go()\n",
                    "}\n",
                ),
            ),
        ],
        &[("find_callees", json!({"name": "q.use"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="q.use" total="1">"#,
            r#"<match lang="jvm" of="use" qn="q.use" loc="q/use.kt:5-8" total="2" unexpanded="2">"#,
            concat!(
                r#"<ref name="go" qn="p.go" loc="p/a.kt:9" role="consumer" confidence="likely" hops="1" "#,
                r#"at="7"/>"#,
            ),
            concat!(
                r#"<ref name="C" qn="p.C" loc="p/a.kt:11" role="consumer" confidence="likely" hops="1" "#,
                r#"at="6"/>"#,
            ),
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_construction_reaches_a_secondary_constructor_tied_with_the_primary_one_below_certain() {
    let answers = answers(
        &[(
            "fx/Store.kt",
            concat!(
                "package fx\n\nclass Copyable(val data: Int) {\n",
                "    constructor(cause: Throwable) : this(42)\n",
                "}\n\nclass Sized(val width: Int, val height: Int) {\n",
                "    constructor(side: Int) : this(side, side)\n",
                "    constructor(a: Int, b: Int, c: Int) : this(a, b)\n",
                "}\n\nfun copy(): Copyable = Copyable(239)\n",
                "fun square(): Sized = Sized(1)\n",
                "fun box(): Sized = Sized(1, 2, 3)\n",
            ),
        )],
        &[
            ("find_callees", json!({"name": "fx.copy"})),
            ("find_callees", json!({"name": "fx.square"})),
            ("find_callees", json!({"name": "fx.box"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="fx.copy" total="1">"#,
                r#"<match lang="jvm" of="copy" qn="fx.copy" loc="fx/Store.kt:12" total="2" unexpanded="2">"#,
                r#"<ref name="Copyable" qn="fx.Copyable" loc="fx/Store.kt:3-5" role="consumer" hops="1" at="12"/>"#,
                concat!(
                    r#"<ref name="Copyable" qn="fx.Copyable.Copyable" loc="fx/Store.kt:4" role="consumer" "#,
                    r#"confidence="likely" hops="1" at="12"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="fx.square" total="1">"#,
                r#"<match lang="jvm" of="square" qn="fx.square" loc="fx/Store.kt:13" total="2" unexpanded="2">"#,
                r#"<ref name="Sized" qn="fx.Sized" loc="fx/Store.kt:7-10" role="consumer" hops="1" at="13"/>"#,
                r#"<ref name="Sized" qn="fx.Sized.Sized" loc="fx/Store.kt:8" role="consumer" hops="1" at="13"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="fx.box" total="1">"#,
                r#"<match lang="jvm" of="box" qn="fx.box" loc="fx/Store.kt:14" total="2" unexpanded="2">"#,
                r#"<ref name="Sized" qn="fx.Sized" loc="fx/Store.kt:7-10" role="consumer" hops="1" at="14"/>"#,
                r#"<ref name="Sized" qn="fx.Sized.Sized" loc="fx/Store.kt:9" role="consumer" hops="1" at="14"/>"#,
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

const PACKAGES: &[(&str, &str)] = &[
    (
        "common/src/locks.kt",
        concat!(
            "package q\n",
            "\n",
            "inline fun <T> synchronized(lock: Any, block: () -> T): T = block()\n",
            "\n",
            "inline fun <T> guarded(lock: Any, block: () -> T): T = block()\n",
        ),
    ),
    (
        "lib/text.kt",
        "package kotlin.text\n\nfun trimmed(text: String): String = text\n",
    ),
    (
        "p/a.kt",
        concat!(
            "package p\n",
            "\n",
            "class C {\n",
            "    fun m() {\n",
            "        synchronized(this) { }\n",
            "        guarded(this) { }\n",
            "        trimmed(\"c\")\n",
            "    }\n",
            "}\n",
        ),
    ),
    (
        "r/named.kt",
        concat!(
            "package r\n",
            "\n",
            "import q.synchronized\n",
            "import q.guarded as held\n",
            "\n",
            "class Named {\n",
            "    fun m() {\n",
            "        synchronized(this) { }\n",
            "        guarded(this) { }\n",
            "        held(this) { }\n",
            "    }\n",
            "}\n",
        ),
    ),
    (
        "common/src/held.kt",
        "package r\n\ninline fun <T> held(lock: Any, block: () -> T): T = block()\n\nfun shut() {}\n",
    ),
    (
        "q/Guards.kt",
        "package q\n\nobject Guards {\n    fun close() {}\n}\n",
    ),
    (
        "r/member.kt",
        concat!(
            "package r\n",
            "\n",
            "import q.Guards.close as shut\n",
            "\n",
            "class Member {\n",
            "    fun m() {\n",
            "        shut()\n",
            "    }\n",
            "}\n",
        ),
    ),
    (
        "r/star.kt",
        concat!(
            "package r\n",
            "\n",
            "import q.*\n",
            "\n",
            "class Star {\n",
            "    fun m() {\n",
            "        guarded(this) { }\n",
            "    }\n",
            "}\n",
        ),
    ),
    (
        "r/Outside.java",
        concat!(
            "package r;\n",
            "\n",
            "import q.*;\n",
            "\n",
            "class Outside {\n",
            "    void m() {\n",
            "        guarded(this, null);\n",
            "        trimmed(\"c\");\n",
            "    }\n",
            "}\n",
        ),
    ),
    (
        "elsewhere/own.kt",
        concat!(
            "package q\n",
            "\n",
            "class Own {\n",
            "    fun m() {\n",
            "        guarded(this) { }\n",
            "    }\n",
            "}\n",
        ),
    ),
];

#[test]
fn a_bare_call_binds_a_function_of_another_package_only_where_its_file_imports_it() {
    let answers = answers(
        PACKAGES,
        &[
            ("find_callees", json!({"name": "p.C.m"})),
            ("find_callees", json!({"name": "r.Named.m"})),
            ("find_callees", json!({"name": "r.Member.m"})),
            ("find_callees", json!({"name": "r.Star.m"})),
            ("find_callees", json!({"name": "q.Own.m"})),
            ("find_callees", json!({"name": "r.Outside.m"})),
        ],
    );

    assert_eq!(
        answers,
        [
            concat!(
                "<callees of=\"p.C.m\" total=\"1\">\n",
                "<match lang=\"jvm\" of=\"m\" qn=\"p.C.m\" loc=\"p/a.kt:4-8\" total=\"1\" unexpanded=\"1\"",
                " unresolved=\"2\">\n",
                "<ref name=\"trimmed\" qn=\"kotlin.text.trimmed\" loc=\"lib/text.kt:3\"",
                " role=\"consumer\" confidence=\"likely\" hops=\"1\" at=\"7\"/>\n",
                "<unresolved name=\"synchronized\" at=\"5\" miss=\"not_admitted\"/>\n",
                "<unresolved name=\"guarded\" at=\"6\" miss=\"not_admitted\"/>\n",
                "</match>\n",
                "</callees>",
            ),
            concat!(
                "<callees of=\"r.Named.m\" total=\"1\">\n",
                "<match lang=\"jvm\" of=\"m\" qn=\"r.Named.m\" loc=\"r/named.kt:7-11\" total=\"1\" unexpanded=\"1\"",
                " unresolved=\"2\">\n",
                "<ref name=\"synchronized\" qn=\"q.synchronized\" loc=\"common/src/locks.kt:3\"",
                " role=\"consumer\" confidence=\"likely\" hops=\"1\" at=\"8\"/>\n",
                "<unresolved name=\"guarded\" at=\"9\" miss=\"not_admitted\"/>\n",
                "<unresolved name=\"held\" at=\"10\" miss=\"external_import\"/>\n",
                "</match>\n",
                "</callees>",
            ),
            concat!(
                "<callees of=\"r.Member.m\" total=\"1\">\n",
                "<match lang=\"jvm\" of=\"m\" qn=\"r.Member.m\" loc=\"r/member.kt:6-8\" total=\"0\"",
                " unresolved=\"1\">\n",
                "no callees - no call in its body binds a definition the graph holds; each unresolved record is a",
                " call that binds none, and its miss says why\n",
                "<unresolved name=\"shut\" at=\"7\" miss=\"external_import\"/>\n",
                "</match>\n",
                "</callees>",
            ),
            concat!(
                "<callees of=\"r.Star.m\" total=\"1\">\n",
                "<match lang=\"jvm\" of=\"m\" qn=\"r.Star.m\" loc=\"r/star.kt:6-8\" total=\"1\" unexpanded=\"1\"",
                ">\n",
                "<ref name=\"guarded\" qn=\"q.guarded\" loc=\"common/src/locks.kt:5\"",
                " role=\"consumer\" confidence=\"likely\" hops=\"1\" at=\"7\"/>\n",
                "</match>\n",
                "</callees>",
            ),
            concat!(
                "<callees of=\"q.Own.m\" total=\"1\">\n",
                "<match lang=\"jvm\" of=\"m\" qn=\"q.Own.m\" loc=\"elsewhere/own.kt:4-6\" total=\"1\" unexpanded=\"1\"",
                ">\n",
                "<ref name=\"guarded\" qn=\"q.guarded\" loc=\"common/src/locks.kt:5\"",
                " role=\"consumer\" confidence=\"likely\" hops=\"1\" at=\"5\"/>\n",
                "</match>\n",
                "</callees>",
            ),
            concat!(
                "<callees of=\"r.Outside.m\" total=\"1\">\n",
                "<match lang=\"jvm\" of=\"m\" qn=\"r.Outside.m\" loc=\"r/Outside.java:6-9\" total=\"0\"",
                " unresolved=\"2\">\n",
                "no callees - no call in its body binds a definition the graph holds; each unresolved record is a",
                " call that binds none, and its miss says why\n",
                "<unresolved name=\"guarded\" at=\"7\" miss=\"not_admitted\"/>\n",
                "<unresolved name=\"trimmed\" at=\"8\" miss=\"not_admitted\"/>\n",
                "</match>\n",
                "</callees>",
            ),
        ]
    );
}

/// A class that is no `E`, one that is, and a caller per value that a bare call may run on.
const RECEIVERS: &[(&str, &str)] = &[
    (
        "p/a.kt",
        concat!(
            "package p\n",
            "\n",
            "interface E\n",
            "\n",
            "fun E.check(value: Boolean, lazyMessage: () -> Any) {}\n",
            "\n",
            "fun <T : E> T.probe() {}\n",
            "\n",
            "class C {\n",
            "    fun m() {\n",
            "        check(true) { \"c\" }\n",
            "        probe()\n",
            "    }\n",
            "\n",
            "    fun lambda(e: E) = with(e) { check(true) { \"l\" } }\n",
            "\n",
            "    fun literal() = object : E {\n",
            "        fun go() = check(true) { \"o\" }\n",
            "    }\n",
            "}\n",
            "\n",
            "class D : E {\n",
            "    fun m() {\n",
            "        check(true) { \"d\" }\n",
            "        probe()\n",
            "    }\n",
            "}\n",
            "\n",
            "fun D.outside() = check(true) { \"e\" }\n",
            "\n",
            "fun C.other() = check(true) { \"f\" }\n",
            "\n",
            "fun plain() = check(true) { \"g\" }\n",
            "\n",
            "class Host {\n",
            "    fun E.member() = check(true) { \"h\" }\n",
            "\n",
            "    val E.label get() = check(true) { \"i\" }\n",
            "\n",
            "    fun own() = check(true) { \"j\" }\n",
            "}\n",
        ),
    ),
    (
        "p/build.kts",
        "package p\n\nfun scripted() = check(true) { \"s\" }\n",
    ),
];

#[test]
fn a_bare_call_binds_an_extension_only_of_a_type_a_receiver_in_scope_may_be() {
    let answers = answers(
        RECEIVERS,
        &[
            ("find_callees", json!({"name": "p.C.m"})),
            ("find_callees", json!({"name": "p.D.m"})),
            ("find_callers", json!({"name": "p.check"})),
        ],
    );

    assert_eq!(
        answers,
        [
            concat!(
                "<callees of=\"p.C.m\" total=\"1\">\n",
                "<match lang=\"jvm\" of=\"m\" qn=\"p.C.m\" loc=\"p/a.kt:10-13\" total=\"0\" unresolved=\"2\">\n",
                "no callees - no call in its body binds a definition the graph holds; each unresolved record is a",
                " call that binds none, and its miss says why\n",
                "<unresolved name=\"check\" at=\"11\" miss=\"not_admitted\"/>\n",
                "<unresolved name=\"probe\" at=\"12\" miss=\"not_admitted\"/>\n",
                "</match>\n",
                "</callees>",
            ),
            concat!(
                "<callees of=\"p.D.m\" total=\"1\">\n",
                "<match lang=\"jvm\" of=\"m\" qn=\"p.D.m\" loc=\"p/a.kt:23-26\" total=\"2\" unexpanded=\"2\">\n",
                "<ref name=\"check\" qn=\"p.check\" loc=\"p/a.kt:5\" role=\"consumer\" hops=\"1\" at=\"24\"/>\n",
                "<ref name=\"probe\" qn=\"p.probe\" loc=\"p/a.kt:7\" role=\"consumer\" hops=\"1\" at=\"25\"/>\n",
                "</match>\n",
                "</callees>",
            ),
            concat!(
                "<callers of=\"p.check\" total=\"1\">\n",
                "<match lang=\"jvm\" of=\"check\" qn=\"p.check\" loc=\"p/a.kt:5\" total=\"7\" consumers=\"7\">\n",
                "<ref name=\"lambda\" qn=\"p.C.lambda\" loc=\"p/a.kt:15\" role=\"consumer\" in_closure=\"true\"",
                " hops=\"1\" at=\"15\"/>\n",
                "<ref name=\"literal\" qn=\"p.C.literal\" loc=\"p/a.kt:17-19\" role=\"consumer\" hops=\"1\"",
                " at=\"18\"/>\n",
                "<ref name=\"m\" qn=\"p.D.m\" loc=\"p/a.kt:23-26\" role=\"consumer\" hops=\"1\" at=\"24\"/>\n",
                "<ref name=\"outside\" qn=\"p.outside\" loc=\"p/a.kt:29\" role=\"consumer\" hops=\"1\" at=\"29\"/>\n",
                "<ref name=\"member\" qn=\"p.Host.member\" loc=\"p/a.kt:36\" role=\"consumer\" hops=\"1\"",
                " at=\"36\"/>\n",
                "<ref name=\"label\" qn=\"p.Host.label\" loc=\"p/a.kt:38\" role=\"consumer\" hops=\"1\" at=\"38\"/>\n",
                "<ref name=\"scripted\" qn=\"p.scripted\" loc=\"p/build.kts:3\" role=\"consumer\" hops=\"1\"",
                " at=\"3\"/>\n",
                "</match>\n",
                "</callers>",
            ),
        ]
    );
}

#[test]
fn a_property_with_an_accessor_and_no_caller_says_no_read_or_write_binds_it() {
    let answers = answers(
        &[(
            "Box.kt",
            concat!(
                "package fx\n\nval total: Int\n    get() = 1\n\nval stored: Int = 1\n\n",
                "class Box {\n    val index: Int\n        get() = 1\n}\n",
            ),
        )],
        &[
            ("find_callers", json!({"name": "fx.total"})),
            ("find_callers", json!({"name": "fx.Box.index"})),
            ("find_callers", json!({"name": "fx.stored"})),
        ],
    );
    let accessor = concat!(
        "no callers - no read or write binds it: entry point, dead code, or dynamic dispatch; ",
        "find_references lists its recorded uses</match>",
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="fx.total" total="1">"#,
                &format!(
                    r#"<match lang="jvm" of="total" qn="fx.total" loc="Box.kt:3-4" total="0">{accessor}"#
                ),
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="fx.Box.index" total="1">"#,
                &format!(
                    r#"<match lang="jvm" of="index" qn="fx.Box.index" loc="Box.kt:9-10" total="0">{accessor}"#
                ),
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="fx.stored" total="1">"#,
                concat!(
                    r#"<match lang="jvm" of="stored" qn="fx.stored" loc="Box.kt:6" total="0">"#,
                    "no callers - the graph holds no call that names this variable; ",
                    "find_references lists its recorded uses</match>",
                ),
                "</callers>",
            ]),
        ],
        "stored has no accessor to run"
    );
}
