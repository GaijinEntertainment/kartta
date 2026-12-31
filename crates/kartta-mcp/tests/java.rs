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

const SHAPES: &[(&str, &str)] = &[
    (
        "src/main/java/fx/shape/Shape.java",
        "package fx.shape;\n\npublic interface Shape {\n    double area();\n}\n",
    ),
    (
        "src/main/java/fx/shape/Circle.java",
        "package fx.shape;\n\npublic class Circle implements Shape {\n    public double area() { return 3.0; }\n}\n",
    ),
    (
        "src/main/java/fx/shape/Square.java",
        concat!(
            "package fx.shape;\n",
            "\n",
            "public class Square implements Shape {\n",
            "    public double area() { return 1.0; }\n",
            "    public void grow() {}\n",
            "    public boolean fits(Circle c) { return c.area() < area(); }\n",
            "}\n",
        ),
    ),
    (
        "src/main/java/fx/app/Report.java",
        concat!(
            "package fx.app;\n",
            "\n",
            "import fx.shape.Shape;\n",
            "import fx.shape.Square;\n",
            "\n",
            "public class Report {\n",
            "    private Square last;\n",
            "\n",
            "    public double total(Shape shape, Square square) {\n",
            "        square.grow();\n",
            "        last.grow();\n",
            "        return shape.area();\n",
            "    }\n",
            "}\n",
        ),
    ),
];

#[test]
fn a_call_binds_through_the_type_its_receiver_is_declared_as_and_an_interface_call_reaches_its_implementations()
 {
    let answers = answers(
        SHAPES,
        &[
            ("find_implementations", json!({"name": "Shape"})),
            ("find_callers", json!({"name": "grow"})),
            ("find_callers", json!({"name": "fx.shape.Circle.area"})),
            ("find_callees", json!({"name": "total"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<implementations of="Shape" total="2">"#,
                r#"<type name="Circle" qn="fx.shape.Circle" lang="jvm" loc="src/main/java/fx/shape/Circle.java:3-5"/>"#,
                r#"<type name="Square" qn="fx.shape.Square" lang="jvm" loc="src/main/java/fx/shape/Square.java:3-7"/>"#,
                "</implementations>",
            ]),
            lines(&[
                r#"<callers of="grow" total="1">"#,
                concat!(
                    r#"<match lang="jvm" of="grow" qn="fx.shape.Square.grow" "#,
                    r#"loc="src/main/java/fx/shape/Square.java:5" "#,
                    r#"total="1" consumers="1">"#,
                ),
                concat!(
                    r#"<ref name="total" qn="fx.app.Report.total" loc="src/main/java/fx/app/Report.java:9-13" "#,
                    r#"role="consumer" hops="1" at="10"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="fx.shape.Circle.area" total="1">"#,
                concat!(
                    r#"<match lang="jvm" of="area" qn="fx.shape.Circle.area" "#,
                    r#"loc="src/main/java/fx/shape/Circle.java:4" "#,
                    r#"total="2" consumers="2">"#,
                ),
                concat!(
                    r#"<ref name="total" qn="fx.app.Report.total" loc="src/main/java/fx/app/Report.java:9-13" "#,
                    r#"role="consumer" through="fx.shape.Shape.area" hops="1" at="12"/>"#,
                ),
                concat!(
                    r#"<ref name="fits" qn="fx.shape.Square.fits" loc="src/main/java/fx/shape/Square.java:6" "#,
                    r#"role="consumer" hops="1" at="6"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callees of="total" total="1">"#,
                concat!(
                    r#"<match lang="jvm" of="total" qn="fx.app.Report.total" "#,
                    r#"loc="src/main/java/fx/app/Report.java:9-13" "#,
                    r#"total="4" unexpanded="4">"#,
                ),
                concat!(
                    r#"<ref name="area" qn="fx.shape.Shape.area" loc="src/main/java/fx/shape/Shape.java:4" "#,
                    r#"role="consumer" hops="1" at="12"/>"#,
                ),
                concat!(
                    r#"<ref name="grow" qn="fx.shape.Square.grow" loc="src/main/java/fx/shape/Square.java:5" "#,
                    r#"role="consumer" hops="1" at="10"/>"#,
                ),
                concat!(
                    r#"<ref name="area" qn="fx.shape.Circle.area" loc="src/main/java/fx/shape/Circle.java:4" "#,
                    r#"role="consumer" through="fx.shape.Shape.area" hops="1" at="12"/>"#,
                ),
                concat!(
                    r#"<ref name="area" qn="fx.shape.Square.area" loc="src/main/java/fx/shape/Square.java:4" "#,
                    r#"role="consumer" through="fx.shape.Shape.area" hops="1" at="12"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn an_imported_type_and_a_field_are_referenced_where_a_body_names_them() {
    let answers = answers(
        SHAPES,
        &[
            ("find_references", json!({"name": "Square"})),
            ("find_references", json!({"name": "last"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="Square" total="1">"#,
                concat!(
                    r#"<match lang="jvm" of="Square" qn="fx.shape.Square" "#,
                    r#"loc="src/main/java/fx/shape/Square.java:3-7" "#,
                    r#"kind="class" total="2" files="1" types="2">"#,
                ),
                r#"<file path="src/main/java/fx/app/Report.java" total="2">"#,
                concat!(
                    r#"<ref name="last" qn="fx.app.Report.last" lines="7" role="consumer" site="type" at="7" "#,
                    r#"confidence="likely"/>"#,
                ),
                concat!(
                    r#"<ref name="total" qn="fx.app.Report.total" lines="9-13" role="consumer" site="type" at="9" "#,
                    r#"confidence="likely"/>"#,
                ),
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="last" total="1">"#,
                concat!(
                    r#"<match lang="jvm" of="last" qn="fx.app.Report.last" loc="src/main/java/fx/app/Report.java:7" "#,
                    r#"kind="field" total="1" files="1" reads="1">"#,
                ),
                r#"<file path="src/main/java/fx/app/Report.java" total="1">"#,
                r#"<ref name="total" qn="fx.app.Report.total" lines="9-13" role="consumer" site="read" at="11"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ]
    );
}

#[test]
fn a_call_on_an_interface_outside_the_repository_reaches_no_overload_of_a_class_that_implements_it()
{
    let answers = answers(
        &[(
            "src/main/java/fx/Pipe.java",
            concat!(
                "package fx;\n",
                "\n",
                "import java.nio.ByteBuffer;\n",
                "import java.nio.channels.WritableByteChannel;\n",
                "\n",
                "abstract class Buffer implements WritableByteChannel {\n",
                "    public int write(String text) { return 0; }\n",
                "    public int write(ByteBuffer source) { return 1; }\n",
                "}\n",
                "\n",
                "class Pipe {\n",
                "    int drain(WritableByteChannel channel, ByteBuffer bytes) { return channel.write(bytes); }\n",
                "}\n",
            ),
        )],
        &[("find_callees", json!({"name": "drain"}))],
    );

    assert!(
        answers[0].contains(r#" total="0" unresolved="1""#),
        "{}",
        answers[0]
    );
}

#[test]
fn a_call_on_a_type_imported_from_outside_the_repository_binds_no_namesake_the_repository_holds() {
    let answers = answers(
        &[
            (
                "src/main/java/fx/Headers.java",
                "package fx;\n\npublic class Headers {\n    public static Headers of() { return null; }\n}\n",
            ),
            (
                "src/main/java/fx/app/Client.java",
                concat!(
                    "package fx.app;\n",
                    "\n",
                    "import okhttp3.Headers;\n",
                    "\n",
                    "public class Client {\n",
                    "    void send() {\n",
                    "        Headers.of();\n",
                    "    }\n",
                    "}\n",
                ),
            ),
        ],
        &[("find_callees", json!({"name": "send"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="send" total="1">"#,
            concat!(
                r#"<match lang="jvm" of="send" qn="fx.app.Client.send" loc="src/main/java/fx/app/Client.java:6-8" "#,
                r#"total="0" unresolved="1">"#,
            ),
            concat!(
                "no callees - no call in its body binds a definition the graph holds; ",
                "each unresolved record is a call ",
                "that binds none, and its miss says why",
            ),
            r#"<unresolved name="of" receiver=".okhttp3.Headers" at="7" miss="not_admitted"/>"#,
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_on_a_field_a_base_class_declares_in_another_file_binds_through_the_field_s_type() {
    let files: Vec<(&str, &str)> = SHAPES
        .iter()
        .copied()
        .chain([
            (
                "src/main/java/fx/shape/Holder.java",
                "package fx.shape;\n\npublic class Holder {\n    protected Square held;\n}\n",
            ),
            (
                "src/main/java/fx/app/Display.java",
                concat!(
                    "package fx.app;\n",
                    "\n",
                    "import fx.shape.Holder;\n",
                    "\n",
                    "public class Display extends Holder {\n",
                    "    void show() {\n",
                    "        held.grow();\n",
                    "    }\n",
                    "}\n",
                ),
            ),
        ])
        .collect();
    let answers = answers(&files, &[("find_callers", json!({"name": "grow"}))]);

    assert_eq!(
        answers,
        [lines(&[
            r#"<callers of="grow" total="1">"#,
            concat!(
                r#"<match lang="jvm" of="grow" qn="fx.shape.Square.grow" loc="src/main/java/fx/shape/Square.java:5" "#,
                r#"total="2" consumers="2">"#,
            ),
            concat!(
                r#"<ref name="show" qn="fx.app.Display.show" loc="src/main/java/fx/app/Display.java:6-8" "#,
                r#"role="consumer" hops="1" at="7"/>"#,
            ),
            concat!(
                r#"<ref name="total" qn="fx.app.Report.total" loc="src/main/java/fx/app/Report.java:9-13" "#,
                r#"role="consumer" hops="1" at="10"/>"#,
            ),
            "</match>",
            "</callers>",
        ])]
    );
}

#[test]
fn a_call_on_an_outside_class_whose_name_holds_a_dollar_binds_no_method_of_the_caller_s_file() {
    let answers = answers(
        &[(
            "src/main/java/fx/app/Client.java",
            concat!(
                "package fx.app;\n",
                "\n",
                "import okhttp3.Lib$Headers;\n",
                "\n",
                "public class Client {\n",
                "    static void of() {}\n",
                "    void send() {\n",
                "        Lib$Headers.of();\n",
                "    }\n",
                "}\n",
            ),
        )],
        &[("find_callees", json!({"name": "send"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="send" total="1">"#,
            concat!(
                r#"<match lang="jvm" of="send" qn="fx.app.Client.send" loc="src/main/java/fx/app/Client.java:7-9" "#,
                r#"total="0" unresolved="1">"#,
            ),
            concat!(
                "no callees - no call in its body binds a definition the graph holds; ",
                "each unresolved record is a call that binds none, and its miss says why",
            ),
            r#"<unresolved name="of" receiver=".okhttp3.Lib$Headers" at="8" miss="not_admitted"/>"#,
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_on_an_unnamed_value_binds_a_lone_method_and_leaves_a_shared_one_unresolved() {
    let answers = answers(
        &[
            (
                "src/main/java/fx/a/Only.java",
                "package fx.a;\n\npublic class Only {\n    public void unique() {}\n    public void shared() {}\n}\n",
            ),
            (
                "src/main/java/fx/app/Near.java",
                "package fx.app;\n\nclass Near {\n    void shared() {}\n}\n",
            ),
            (
                "src/main/java/fx/app/Use.java",
                concat!(
                    "package fx.app;\n",
                    "\n",
                    "public class Use {\n",
                    "    void run() {\n",
                    "        lookup().unique();\n",
                    "        lookup().shared();\n",
                    "    }\n",
                    "}\n",
                ),
            ),
        ],
        &[("find_callees", json!({"name": "run"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="run" total="1">"#,
            concat!(
                r#"<match lang="jvm" of="run" qn="fx.app.Use.run" loc="src/main/java/fx/app/Use.java:4-7" "#,
                r#"total="1" unexpanded="1" unresolved="3">"#,
            ),
            concat!(
                r#"<ref name="unique" qn="fx.a.Only.unique" loc="src/main/java/fx/a/Only.java:4" role="consumer" "#,
                r#"confidence="likely" hops="1" at="5"/>"#,
            ),
            r#"<unresolved name="lookup" at="5" miss="undefined"/>"#,
            r#"<unresolved name="shared" receiver="" at="6" miss="ambiguous"/>"#,
            r#"<unresolved name="lookup" at="6" miss="undefined"/>"#,
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_qualified_creation_binds_the_class_it_names_and_not_a_namesake_the_file_declares() {
    let answers = answers(
        &[
            (
                "src/main/java/fx/model/Outer.java",
                "package fx.model;\n\npublic class Outer {\n    public static class Inner {}\n}\n",
            ),
            (
                "src/main/java/fx/app/Use.java",
                concat!(
                    "package fx.app;\n",
                    "\n",
                    "public class Use {\n",
                    "    void run() {\n",
                    "        new fx.model.Outer.Inner();\n",
                    "        new com.lib.Moshi.Builder();\n",
                    "    }\n",
                    "\n",
                    "    static final class Inner {}\n",
                    "\n",
                    "    static final class Builder {}\n",
                    "}\n",
                ),
            ),
        ],
        &[("find_callees", json!({"name": "run"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="run" total="1">"#,
            concat!(
                r#"<match lang="jvm" of="run" qn="fx.app.Use.run" loc="src/main/java/fx/app/Use.java:4-7" "#,
                r#"total="1" unexpanded="1" unresolved="1">"#,
            ),
            concat!(
                r#"<ref name="Inner" qn="fx.model.Outer.Inner" loc="src/main/java/fx/model/Outer.java:4" "#,
                r#"role="consumer" hops="1" at="5"/>"#,
            ),
            r#"<unresolved name="Builder" receiver=".com.lib.Moshi.Builder" at="6" miss="not_admitted"/>"#,
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_through_a_super_field_a_subclass_hides_binds_no_method_of_the_hiding_field_s_type() {
    let answers = answers(
        &[
            (
                "src/main/java/fx/app/Printer.java",
                "package fx.app;\n\npublic class Printer {\n    public void print() {}\n}\n",
            ),
            (
                "src/main/java/fx/app/Logger.java",
                "package fx.app;\n\npublic class Logger {\n    public void print() {}\n}\n",
            ),
            (
                "src/main/java/fx/app/Base.java",
                "package fx.app;\n\npublic class Base {\n    protected Printer out;\n}\n",
            ),
            (
                "src/main/java/fx/app/Sub.java",
                concat!(
                    "package fx.app;\n",
                    "\n",
                    "public class Sub extends Base {\n",
                    "    protected Logger out;\n",
                    "\n",
                    "    void run() {\n",
                    "        super.out.print();\n",
                    "    }\n",
                    "}\n",
                ),
            ),
        ],
        &[("find_callees", json!({"name": "run"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="run" total="1">"#,
            concat!(
                r#"<match lang="jvm" of="run" qn="fx.app.Sub.run" loc="src/main/java/fx/app/Sub.java:6-8" "#,
                r#"total="0" unresolved="1">"#,
            ),
            concat!(
                "no callees - no call in its body binds a definition the graph holds; ",
                "each unresolved record is a call that binds none, and its miss says why",
            ),
            r#"<unresolved name="print" receiver="" at="7" miss="ambiguous"/>"#,
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn an_explicit_constructor_invocation_calls_a_constructor_of_its_own_class_or_of_its_base() {
    let answers = answers(
        &[
            (
                "src/main/java/fx/app/A.java",
                "package fx.app;\n\npublic class A {\n    public A() {}\n}\n",
            ),
            (
                "src/main/java/fx/app/B.java",
                concat!(
                    "package fx.app;\n",
                    "\n",
                    "public class B extends A {\n",
                    "    public B() {\n",
                    "        super();\n",
                    "    }\n",
                    "\n",
                    "    public B(String s) {\n",
                    "        this();\n",
                    "    }\n",
                    "}\n",
                ),
            ),
        ],
        &[
            ("find_callers", json!({"name": "fx.app.A.A", "hops": 1})),
            ("find_callers", json!({"name": "fx.app.B.B", "hops": 1})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="fx.app.A.A" total="1">"#,
                concat!(
                    r#"<match lang="jvm" of="A" qn="fx.app.A.A" loc="src/main/java/fx/app/A.java:4" total="1" "#,
                    r#"unexpanded="1" consumers="1">"#,
                ),
                concat!(
                    r#"<ref name="B" qn="fx.app.B.B" loc="src/main/java/fx/app/B.java:4-6" role="consumer" hops="1" "#,
                    r#"at="5"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="fx.app.B.B" total="1">"#,
                concat!(
                    r#"<match lang="jvm" of="B" qn="fx.app.B.B" loc="src/main/java/fx/app/B.java:4-6" total="1" "#,
                    r#"unexpanded="1" passed_over="1" consumers="1">"#,
                ),
                concat!(
                    r#"<ref name="B" qn="fx.app.B.B" loc="src/main/java/fx/app/B.java:8-10" role="consumer" hops="1" "#,
                    r#"at="9"/>"#,
                ),
                concat!(
                    r#"<candidate name="B" qn="fx.app.B.B" kind="method" loc="src/main/java/fx/app/B.java:8-10" "#,
                    r#"callers="0"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
        ]
    );
}

#[test]
fn a_call_on_a_constant_a_base_class_declares_in_another_file_binds_through_its_type() {
    let answers = answers(
        &[
            (
                "src/main/java/fx/app/Printer.java",
                "package fx.app;\n\npublic class Printer {\n    public void print() {}\n}\n",
            ),
            (
                "src/main/java/fx/app/Base.java",
                "package fx.app;\n\npublic class Base {\n    protected static final Printer OUT = new Printer();\n}\n",
            ),
            (
                "src/main/java/fx/app/Sub.java",
                concat!(
                    "package fx.app;\n",
                    "\n",
                    "public class Sub extends Base {\n",
                    "    void run() {\n",
                    "        OUT.print();\n",
                    "    }\n",
                    "}\n",
                ),
            ),
        ],
        &[("find_callees", json!({"name": "run"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="run" total="1">"#,
            concat!(
                r#"<match lang="jvm" of="run" qn="fx.app.Sub.run" loc="src/main/java/fx/app/Sub.java:4-6" total="1" "#,
                r#"unexpanded="1">"#,
            ),
            concat!(
                r#"<ref name="print" qn="fx.app.Printer.print" loc="src/main/java/fx/app/Printer.java:4" "#,
                r#"role="consumer" hops="1" at="5"/>"#,
            ),
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_on_a_value_of_a_sub_interface_reaches_only_the_classes_that_implement_it_or_inherit_into_one()
 {
    let answers = answers(
        &[
            ("p/I.java", "package p;\npublic interface I { void m(); }\n"),
            ("p/J.java", "package p;\npublic interface J extends I {}\n"),
            (
                "p/X.java",
                "package p;\npublic class X implements J { public void m() {} }\n",
            ),
            (
                "p/Y.java",
                "package p;\npublic class Y implements I { public void m() {} }\n",
            ),
            (
                "p/Base.java",
                "package p;\npublic class Base implements I { public void m() {} }\n",
            ),
            (
                "p/Sub.java",
                "package p;\npublic class Sub extends Base implements J {}\n",
            ),
            (
                "p/Base2.java",
                "package p;\npublic class Base2 implements I { public void m() {} }\n",
            ),
            (
                "p/Over.java",
                "package p;\npublic class Over extends Base2 implements J { public void m() {} }\n",
            ),
            (
                "p/A.java",
                concat!(
                    "package p;\n",
                    "public class A {\n",
                    "    void f(J j) { j.m(); }\n",
                    "    void g(I i) { i.m(); }\n",
                    "}\n",
                ),
            ),
        ],
        &[
            ("find_callees", json!({"name": "p.A.f"})),
            ("find_callers", json!({"name": "p.Y.m"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="p.A.f" total="1">"#,
                r#"<match lang="jvm" of="f" qn="p.A.f" loc="p/A.java:3" total="4" unexpanded="4">"#,
                r#"<ref name="m" qn="p.I.m" loc="p/I.java:2" role="consumer" hops="1" at="3"/>"#,
                concat!(
                    r#"<ref name="m" qn="p.Base.m" loc="p/Base.java:2" role="consumer" through="p.I.m" hops="1" "#,
                    r#"at="3"/>"#,
                ),
                concat!(
                    r#"<ref name="m" qn="p.Over.m" loc="p/Over.java:2" role="consumer" through="p.I.m" hops="1" "#,
                    r#"at="3"/>"#,
                ),
                r#"<ref name="m" qn="p.X.m" loc="p/X.java:2" role="consumer" through="p.I.m" hops="1" at="3"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callers of="p.Y.m" total="1">"#,
                r#"<match lang="jvm" of="m" qn="p.Y.m" loc="p/Y.java:2" total="1" consumers="1">"#,
                r#"<ref name="g" qn="p.A.g" loc="p/A.java:4" role="consumer" through="p.I.m" hops="1" at="4"/>"#,
                "</match>",
                "</callers>",
            ]),
        ]
    );
}

#[test]
fn a_call_on_a_value_of_a_sub_interface_reaches_a_method_a_class_inherits_beside_an_overload_of_its_name()
 {
    let answers = answers(
        &[
            ("p/I.java", "package p;\npublic interface I { void m(); }\n"),
            ("p/J.java", "package p;\npublic interface J extends I {}\n"),
            (
                "p/Base.java",
                "package p;\npublic class Base implements I { public void m() {} }\n",
            ),
            (
                "p/Sub.java",
                "package p;\npublic class Sub extends Base implements J { static void m(int n) {} }\n",
            ),
            (
                "p/A.java",
                "package p;\npublic class A { void f(J j) { j.m(); } }\n",
            ),
        ],
        &[("find_callers", json!({"name": "p.Base.m"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callers of="p.Base.m" total="1">"#,
            r#"<match lang="jvm" of="m" qn="p.Base.m" loc="p/Base.java:2" total="1" consumers="1">"#,
            r#"<ref name="f" qn="p.A.f" loc="p/A.java:2" role="consumer" through="p.I.m" hops="1" at="2"/>"#,
            "</match>",
            "</callers>",
        ])]
    );
}

#[test]
fn a_call_two_overloads_take_by_its_argument_count_binds_the_first_as_likely() {
    let answers = answers(
        &[(
            "p/C.java",
            concat!(
                "package p;\n\npublic class C {\n",
                "    void f(int x) { }\n",
                "    void f(String s) { }\n",
                "    void byType() { f(\"s\"); }\n",
                "}\n",
            ),
        )],
        &[("find_callees", json!({"name": "p.C.byType"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="p.C.byType" total="1">"#,
            r#"<match lang="jvm" of="byType" qn="p.C.byType" loc="p/C.java:6" total="1" unexpanded="1">"#,
            r#"<ref name="f" qn="p.C.f" loc="p/C.java:4" role="consumer" confidence="likely" hops="1" at="6"/>"#,
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_bound_to_an_interface_method_reaches_no_static_method_or_overload_of_its_name_below_it() {
    let answers = answers(
        &[
            ("p/I.java", "package p;\npublic interface I { void m(); }\n"),
            (
                "p/Base.java",
                "package p;\npublic class Base implements I { public void m() {} }\n",
            ),
            (
                "p/Sub.java",
                "package p;\npublic class Sub extends Base { static void m(int n) {} }\n",
            ),
            (
                "p/Inst.java",
                "package p;\npublic class Inst extends Base { public void m(int a, int b) {} }\n",
            ),
            (
                "p/Over.java",
                "package p;\npublic class Over extends Base { @Override public void m() {} }\n",
            ),
            (
                "p/A.java",
                "package p;\npublic class A { void f(I i) { i.m(); } }\n",
            ),
        ],
        &[
            ("find_callees", json!({"name": "p.A.f"})),
            ("find_callers", json!({"name": "p.Inst.m"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="p.A.f" total="1">"#,
                r#"<match lang="jvm" of="f" qn="p.A.f" loc="p/A.java:2" total="3" unexpanded="3">"#,
                r#"<ref name="m" qn="p.I.m" loc="p/I.java:2" role="consumer" hops="1" at="2"/>"#,
                concat!(
                    r#"<ref name="m" qn="p.Base.m" loc="p/Base.java:2" role="consumer" through="p.I.m" hops="1" "#,
                    r#"at="2"/>"#,
                ),
                concat!(
                    r#"<ref name="m" qn="p.Over.m" loc="p/Over.java:2" role="consumer" through="p.I.m" hops="1" "#,
                    r#"at="2"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callers of="p.Inst.m" total="1">"#,
                concat!(
                    r#"<match lang="jvm" of="m" qn="p.Inst.m" loc="p/Inst.java:2" total="0">"#,
                    "no callers - entry point, dead code, or dynamic dispatch</match>",
                ),
                "</callers>",
            ]),
        ]
    );
}

#[test]
fn a_call_on_a_value_of_a_sub_interface_reaches_a_method_a_class_inherits_beside_an_overload_of_its_count()
 {
    let answers = answers(
        &[
            (
                "p/I.java",
                "package p;\npublic interface I { void m(String s); }\n",
            ),
            ("p/J.java", "package p;\npublic interface J extends I {}\n"),
            (
                "p/Base.java",
                "package p;\npublic class Base implements I { public void m(String s) {} }\n",
            ),
            (
                "p/Sub.java",
                "package p;\npublic class Sub extends Base implements J { public void m(int n) {} }\n",
            ),
            (
                "p/A.java",
                "package p;\npublic class A { void f(J j) { j.m(\"x\"); } }\n",
            ),
        ],
        &[("find_callees", json!({"name": "p.A.f"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="p.A.f" total="1">"#,
            r#"<match lang="jvm" of="f" qn="p.A.f" loc="p/A.java:2" total="2" unexpanded="2">"#,
            r#"<ref name="m" qn="p.I.m" loc="p/I.java:2" role="consumer" hops="1" at="2"/>"#,
            concat!(
                r#"<ref name="m" qn="p.Base.m" loc="p/Base.java:2" role="consumer" through="p.I.m" hops="1" "#,
                r#"at="2"/>"#,
            ),
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_bound_to_a_private_method_reaches_no_namesake_below_it_and_one_bound_to_a_package_method_its_override()
 {
    let answers = answers(
        &[
            (
                "p/Base.java",
                concat!(
                    "package p;\n",
                    "public class Base {\n",
                    "    private void h() {}\n",
                    "    void k() {}\n",
                    "    public void g() { h(); k(); }\n",
                    "}\n",
                ),
            ),
            (
                "p/Sub.java",
                concat!(
                    "package p;\n",
                    "public class Sub extends Base {\n",
                    "    private void h() {}\n",
                    "    void k() {}\n",
                    "}\n",
                ),
            ),
        ],
        &[("find_callees", json!({"name": "p.Base.g"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="p.Base.g" total="1">"#,
            r#"<match lang="jvm" of="g" qn="p.Base.g" loc="p/Base.java:5" total="3" unexpanded="3">"#,
            r#"<ref name="h" qn="p.Base.h" loc="p/Base.java:3" role="consumer" hops="1" at="5"/>"#,
            r#"<ref name="k" qn="p.Base.k" loc="p/Base.java:4" role="consumer" hops="1" at="5"/>"#,
            concat!(
                r#"<ref name="k" qn="p.Sub.k" loc="p/Sub.java:4" role="consumer" through="p.Base.k" hops="1" "#,
                r#"at="5"/>"#,
            ),
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_construction_reaches_the_constructor_of_its_class_that_takes_its_count_of_arguments() {
    let answers = answers(
        &[
            (
                "fx/A.java",
                "package fx;\n\npublic class A {\n    public A() {}\n    public A(int x) {}\n}\n",
            ),
            (
                "fx/B.java",
                concat!(
                    "package fx;\n\npublic class B {\n",
                    "    A plain() { return new A(); }\n",
                    "    A qualified() { return new fx.A(1); }\n",
                    "}\n",
                ),
            ),
        ],
        &[
            ("find_callees", json!({"name": "fx.B.plain"})),
            ("find_callees", json!({"name": "fx.B.qualified"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="fx.B.plain" total="1">"#,
                r#"<match lang="jvm" of="plain" qn="fx.B.plain" loc="fx/B.java:4" total="2" unexpanded="2">"#,
                r#"<ref name="A" qn="fx.A" loc="fx/A.java:3-6" role="consumer" hops="1" at="4"/>"#,
                r#"<ref name="A" qn="fx.A.A" loc="fx/A.java:4" role="consumer" hops="1" at="4"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="fx.B.qualified" total="1">"#,
                r#"<match lang="jvm" of="qualified" qn="fx.B.qualified" loc="fx/B.java:5" total="2" unexpanded="2">"#,
                r#"<ref name="A" qn="fx.A" loc="fx/A.java:3-6" role="consumer" hops="1" at="5"/>"#,
                r#"<ref name="A" qn="fx.A.A" loc="fx/A.java:5" role="consumer" hops="1" at="5"/>"#,
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn a_read_of_a_field_a_receiver_s_class_inherits_from_a_base_in_another_file_of_its_package_binds_the_base_s()
 {
    let answers = answers(
        &[
            (
                "src/main/java/fx/Base.java",
                "package fx;\n\npublic class Base {\n    public int count;\n}\n",
            ),
            (
                "src/main/java/fx/Sub.java",
                "package fx;\n\npublic class Sub extends Base {\n}\n",
            ),
            (
                "src/main/java/fx/User.java",
                concat!(
                    "package fx;\n",
                    "\n",
                    "public class User {\n",
                    "    int check(Sub sub) {\n",
                    "        return sub.count;\n",
                    "    }\n",
                    "}\n",
                ),
            ),
        ],
        &[("find_references", json!({"name": "fx.Base.count"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<references of="fx.Base.count" total="1">"#,
            concat!(
                r#"<match lang="jvm" of="count" qn="fx.Base.count" loc="src/main/java/fx/Base.java:4" kind="field" "#,
                r#"total="1" files="1" reads="1">"#,
            ),
            r#"<file path="src/main/java/fx/User.java" total="1">"#,
            r#"<ref name="check" qn="fx.User.check" lines="4-6" role="consumer" site="read" at="5"/>"#,
            "</file>",
            "</match>",
            "</references>",
        ])]
    );
}

#[test]
fn a_call_on_a_name_a_type_test_narrows_reaches_only_the_tested_class() {
    let answers = answers(
        &[
            (
                "p/Info.java",
                "package p;\n\npublic interface Info { boolean has(); }\n",
            ),
            (
                "p/Token.java",
                "package p;\n\npublic class Token implements Info { public boolean has() { return false; } }\n",
            ),
            (
                "p/Reader.java",
                "package p;\n\npublic class Reader implements Info { public boolean has() { return true; } }\n",
            ),
            (
                "p/Check.java",
                concat!(
                    "package p;\n\npublic class Check {\n",
                    "    boolean run(Info info) { return info instanceof Token && info.has(); }\n",
                    "}\n",
                ),
            ),
        ],
        &[("find_callees", json!({"name": "p.Check.run"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="p.Check.run" total="1">"#,
            r#"<match lang="jvm" of="run" qn="p.Check.run" loc="p/Check.java:4" total="1" unexpanded="1">"#,
            r#"<ref name="has" qn="p.Token.has" loc="p/Token.java:3" role="consumer" hops="1" at="4"/>"#,
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_read_through_a_class_of_the_package_another_source_set_declares_binds_its_member() {
    let answers = answers(
        &[
            (
                "src/main/java/fx/Base.java",
                "package fx;\n\npublic class Base {\n    public int count;\n}\n",
            ),
            (
                "src/test/java/fx/Far.java",
                concat!(
                    "package fx;\n\npublic class Far extends Base {\n}\n\nclass FarUse {\n",
                    "    int read(Far far) { return far.count; }\n}\n",
                ),
            ),
            (
                "src/test/java/fx/NearUse.java",
                "package fx;\n\nclass NearUse {\n    int read(Base base) { return base.count; }\n}\n",
            ),
            (
                "src/test/java/fx/app/Apart.java",
                "package fx.app;\n\nclass Apart {\n    int read(Base base) { return base.count; }\n}\n",
            ),
        ],
        &[("find_references", json!({"name": "fx.Base.count"}))],
    );
    assert_eq!(
        answers,
        [lines(&[
            r#"<references of="fx.Base.count" total="1">"#,
            concat!(
                r#"<match lang="jvm" of="count" qn="fx.Base.count" loc="src/main/java/fx/Base.java:4" "#,
                r#"kind="field" total="2" files="2" reads="2">"#,
            ),
            r#"<file path="src/test/java/fx/Far.java" total="1">"#,
            r#"<ref name="read" qn="fx.FarUse.read" lines="7" role="test" site="read" at="7"/>"#,
            "</file>",
            r#"<file path="src/test/java/fx/NearUse.java" total="1">"#,
            r#"<ref name="read" qn="fx.NearUse.read" lines="4" role="test" site="read" at="4"/>"#,
            "</file>",
            "</match>",
            "</references>",
        ]),],
        "a package holds the classes of every source set that declares it, and no enclosing package's class is seen"
    );
}
