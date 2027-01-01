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

use common::{Client, tree, unsearched_names};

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
                "<note>the csharp graph records no namespace - grep for one</note>",
                "</outline>",
            ]),
        ]
    );
}

const SHAPES: &[(&str, &str)] = &[
    (
        "src/Fx.Shapes/Fx.Shapes.csproj",
        "<Project Sdk=\"Microsoft.NET.Sdk\" />\n",
    ),
    (
        "src/Fx.Shapes/IShape.cs",
        "namespace Fx.Shapes;\n\npublic interface IShape\n{\n    double Area();\n}\n",
    ),
    (
        "src/Fx.Shapes/Circle.cs",
        "namespace Fx.Shapes;\n\npublic class Circle : IShape\n{\n    public double Area() => 3.0;\n}\n",
    ),
    (
        "src/Fx.Shapes/Square.cs",
        concat!(
            "namespace Fx.Shapes;\n",
            "\n",
            "public class Square : IShape\n",
            "{\n",
            "    public double Area() => 1.0;\n",
            "    public void Grow() { }\n",
            "    public bool Fits(Circle c) => c.Area() < Area();\n",
            "}\n",
        ),
    ),
    (
        "src/Fx.Shapes/ShapeExtensions.cs",
        concat!(
            "namespace Fx.Shapes;\n",
            "\n",
            "public static class ShapeExtensions\n",
            "{\n",
            "    public static double Twice(this IShape shape) => shape.Area() * 2;\n",
            "}\n",
        ),
    ),
    (
        "src/Fx.App/Report.cs",
        concat!(
            "using Fx.Shapes;\n",
            "\n",
            "namespace Fx.App;\n",
            "\n",
            "public class Report\n",
            "{\n",
            "    private Square _last;\n",
            "\n",
            "    public double Total(IShape shape, Square square)\n",
            "    {\n",
            "        square.Grow();\n",
            "        _last.Grow();\n",
            "        return shape.Area() + shape.Twice();\n",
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
            ("find_implementations", json!({"name": "IShape"})),
            ("find_callers", json!({"name": "Grow"})),
            ("find_callees", json!({"name": "Total"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<implementations of="IShape" total="2">"#,
                r#"<type name="Circle" qn="Fx.Shapes.Circle" lang="csharp" loc="src/Fx.Shapes/Circle.cs:3-6"/>"#,
                r#"<type name="Square" qn="Fx.Shapes.Square" lang="csharp" loc="src/Fx.Shapes/Square.cs:3-8"/>"#,
                "</implementations>",
            ]),
            lines(&[
                r#"<callers of="Grow" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Grow" qn="Fx.Shapes.Square.Grow" loc="src/Fx.Shapes/Square.cs:6" "#,
                    r#"total="1" consumers="1">"#,
                ),
                concat!(
                    r#"<ref name="Total" qn="Fx.App.Report.Total" loc="src/Fx.App/Report.cs:9-14" role="consumer" "#,
                    r#"hops="1" at="11"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callees of="Total" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Total" qn="Fx.App.Report.Total" loc="src/Fx.App/Report.cs:9-14" "#,
                    r#"total="5" unexpanded="5">"#,
                ),
                concat!(
                    r#"<ref name="Area" qn="Fx.Shapes.IShape.Area" loc="src/Fx.Shapes/IShape.cs:5" role="consumer" "#,
                    r#"hops="1" at="13"/>"#,
                ),
                concat!(
                    r#"<ref name="Twice" qn="Fx.Shapes.ShapeExtensions.Twice" "#,
                    r#"loc="src/Fx.Shapes/ShapeExtensions.cs:5" "#,
                    r#"role="consumer" confidence="likely" hops="1" at="13"/>"#,
                ),
                concat!(
                    r#"<ref name="Grow" qn="Fx.Shapes.Square.Grow" loc="src/Fx.Shapes/Square.cs:6" role="consumer" "#,
                    r#"hops="1" at="11"/>"#,
                ),
                concat!(
                    r#"<ref name="Area" qn="Fx.Shapes.Circle.Area" loc="src/Fx.Shapes/Circle.cs:5" role="consumer" "#,
                    r#"through="Fx.Shapes.IShape.Area" hops="1" at="13"/>"#,
                ),
                concat!(
                    r#"<ref name="Area" qn="Fx.Shapes.Square.Area" loc="src/Fx.Shapes/Square.cs:5" role="consumer" "#,
                    r#"through="Fx.Shapes.IShape.Area" hops="1" at="13"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn a_using_directive_imports_its_namespace_s_files_and_a_field_is_referenced_where_a_body_reads_it()
{
    let answers = answers(
        SHAPES,
        &[
            ("find_importers", json!({"file": "src/Fx.Shapes/Square.cs"})),
            ("find_references", json!({"name": "_last"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<importers of="src/Fx.Shapes/Square.cs" total="1">"#,
                concat!(
                    r#"<note>the csharp graph counts the files whose using directive names the namespace of "#,
                    r#"this file's "#,
                    r#"directory, and those whose static or alias using directive names a type of this file's "#,
                    r#"name</note>"#,
                ),
                r#"<file path="src/Fx.App/Report.cs"/>"#,
                "</importers>",
            ]),
            lines(&[
                r#"<references of="_last" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="_last" qn="Fx.App.Report._last" loc="src/Fx.App/Report.cs:7" "#,
                    r#"kind="field" total="1" files="1" reads="1">"#,
                ),
                r#"<file path="src/Fx.App/Report.cs" total="1">"#,
                r#"<ref name="Total" qn="Fx.App.Report.Total" lines="9-14" role="consumer" site="read" at="12"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ]
    );
}

#[test]
fn a_call_on_a_value_of_a_sub_interface_reaches_only_the_classes_that_implement_it_or_inherit_into_one()
 {
    let answers = answers(
        &[
            ("P/I.cs", "namespace P;\npublic interface I { void M(); }\n"),
            ("P/J.cs", "namespace P;\npublic interface J : I {}\n"),
            (
                "P/X.cs",
                "namespace P;\npublic class X : J { public void M() {} }\n",
            ),
            (
                "P/Y.cs",
                "namespace P;\npublic class Y : I { public void M() {} }\n",
            ),
            (
                "P/A.cs",
                "namespace P;\npublic class A\n{\n    void F(J j) { j.M(); }\n    void G(I i) { i.M(); }\n}\n",
            ),
        ],
        &[
            ("find_callees", json!({"name": "P.A.F"})),
            ("find_callers", json!({"name": "P.Y.M"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="P.A.F" total="1">"#,
                r#"<match lang="csharp" of="F" qn="P.A.F" loc="P/A.cs:4" total="2" unexpanded="2">"#,
                r#"<ref name="M" qn="P.I.M" loc="P/I.cs:2" role="consumer" hops="1" at="4"/>"#,
                r#"<ref name="M" qn="P.X.M" loc="P/X.cs:2" role="consumer" through="P.I.M" hops="1" at="4"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callers of="P.Y.M" total="1">"#,
                r#"<match lang="csharp" of="M" qn="P.Y.M" loc="P/Y.cs:2" total="1" consumers="1">"#,
                r#"<ref name="G" qn="P.A.G" loc="P/A.cs:5" role="consumer" through="P.I.M" hops="1" at="5"/>"#,
                "</match>",
                "</callers>",
            ]),
        ]
    );
}

#[test]
fn a_call_binds_the_overload_that_a_literal_s_type_selects_as_certain() {
    let answers = answers(
        &[(
            "A.cs",
            concat!(
                "namespace Fx;\n",
                "public class A\n{\n",
                "    public void M(string s) { }\n",
                "    public void M(int x) { }\n",
                "    public void Run() { M(1); }\n",
                "    public void N(int x) { }\n",
                "    public void Ctl() { N(1); }\n",
                "}\n",
            ),
        )],
        &[
            ("find_callees", json!({"name": "Fx.A.Run"})),
            ("find_callees", json!({"name": "Fx.A.Ctl"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="Fx.A.Run" total="1">"#,
                r#"<match lang="csharp" of="Run" qn="Fx.A.Run" loc="A.cs:6" total="1" unexpanded="1">"#,
                r#"<ref name="M" qn="Fx.A.M" loc="A.cs:5" role="consumer" hops="1" at="6"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Fx.A.Ctl" total="1">"#,
                r#"<match lang="csharp" of="Ctl" qn="Fx.A.Ctl" loc="A.cs:8" total="1" unexpanded="1">"#,
                r#"<ref name="N" qn="Fx.A.N" loc="A.cs:7" role="consumer" hops="1" at="8"/>"#,
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn a_call_two_overloads_take_by_its_argument_count_binds_the_first_as_likely_and_one_its_count_picks_as_certain()
 {
    let answers = answers(
        &[(
            "C.cs",
            concat!(
                "namespace Fx;\n\npublic class C\n{\n",
                "    public void F(int x) { }\n",
                "    public void F(string s) { }\n",
                "    public void G(int a) { }\n",
                "    public void G(int a, int b) { }\n",
                "    public void ByType(string[] all) { F(all[0]); }\n",
                "    public void ByCount() { G(1, 2); }\n",
                "}\n",
            ),
        )],
        &[
            ("find_callees", json!({"name": "Fx.C.ByType"})),
            ("find_callees", json!({"name": "Fx.C.ByCount"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="Fx.C.ByType" total="1">"#,
                r#"<match lang="csharp" of="ByType" qn="Fx.C.ByType" loc="C.cs:9" total="1" unexpanded="1">"#,
                r#"<ref name="F" qn="Fx.C.F" loc="C.cs:5" role="consumer" confidence="likely" hops="1" at="9"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Fx.C.ByCount" total="1">"#,
                r#"<match lang="csharp" of="ByCount" qn="Fx.C.ByCount" loc="C.cs:10" total="1" unexpanded="1">"#,
                r#"<ref name="G" qn="Fx.C.G" loc="C.cs:8" role="consumer" hops="1" at="10"/>"#,
                "</match>",
                "</callees>",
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
                "P/I.cs",
                "namespace P;\npublic interface I { void M(string s); }\n",
            ),
            ("P/J.cs", "namespace P;\npublic interface J : I { }\n"),
            (
                "P/Base.cs",
                "namespace P;\npublic class Base : I { public void M(string s) { } }\n",
            ),
            (
                "P/Sub.cs",
                "namespace P;\npublic class Sub : Base, J { public void M(int n) { } }\n",
            ),
            (
                "P/A.cs",
                "namespace P;\npublic class A { void F(J j) { j.M(\"x\"); } }\n",
            ),
        ],
        &[("find_callers", json!({"name": "P.Base.M"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callers of="P.Base.M" total="1">"#,
            r#"<match lang="csharp" of="M" qn="P.Base.M" loc="P/Base.cs:2" total="1" consumers="1">"#,
            r#"<ref name="F" qn="P.A.F" loc="P/A.cs:2" role="consumer" through="P.I.M" hops="1" at="2"/>"#,
            "</match>",
            "</callers>",
        ])]
    );
}

#[test]
fn a_call_on_a_field_typed_as_the_interface_its_class_implements_reaches_every_implementation() {
    let answers = answers(
        &[
            (
                "P/IStore.cs",
                "namespace P;\npublic interface IStore { string Get(string k); }\n",
            ),
            (
                "P/DiskStore.cs",
                "namespace P;\npublic class DiskStore : IStore { public string Get(string k) => k; }\n",
            ),
            (
                "P/MemoryStore.cs",
                "namespace P;\npublic class MemoryStore : IStore { public string Get(string k) => k; }\n",
            ),
            (
                "P/CachedStore.cs",
                concat!(
                    "namespace P;\n",
                    "public class CachedStore : IStore\n",
                    "{\n",
                    "    private readonly IStore _inner;\n",
                    "    public CachedStore(IStore inner) { _inner = inner; }\n",
                    "    public string Get(string k) => _inner.Get(k);\n",
                    "    public string Fresh(string k) { var m = new MemoryStore(); return _inner.Get(k); }\n",
                    "}\n",
                ),
            ),
        ],
        &[
            ("find_callers", json!({"name": "P.DiskStore.Get"})),
            ("find_callees", json!({"name": "P.CachedStore.Get"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="P.DiskStore.Get" total="1">"#,
                r#"<match lang="csharp" of="Get" qn="P.DiskStore.Get" loc="P/DiskStore.cs:2" total="2" consumers="2">"#,
                concat!(
                    r#"<ref name="Get" qn="P.CachedStore.Get" loc="P/CachedStore.cs:6" role="consumer" "#,
                    r#"through="P.IStore.Get" hops="1" at="6"/>"#,
                ),
                concat!(
                    r#"<ref name="Fresh" qn="P.CachedStore.Fresh" loc="P/CachedStore.cs:7" role="consumer" "#,
                    r#"through="P.IStore.Get" hops="1" at="7"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callees of="P.CachedStore.Get" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Get" qn="P.CachedStore.Get" loc="P/CachedStore.cs:6" total="3" "#,
                    r#"unexpanded="3">"#,
                ),
                r#"<ref name="Get" qn="P.IStore.Get" loc="P/IStore.cs:2" role="consumer" hops="1" at="6"/>"#,
                concat!(
                    r#"<ref name="Get" qn="P.DiskStore.Get" loc="P/DiskStore.cs:2" role="consumer" "#,
                    r#"through="P.IStore.Get" hops="1" at="6"/>"#,
                ),
                concat!(
                    r#"<ref name="Get" qn="P.MemoryStore.Get" loc="P/MemoryStore.cs:2" role="consumer" "#,
                    r#"through="P.IStore.Get" hops="1" at="6"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

const TOKENS: &[(&str, &str)] = &[
    (
        "src/Fx.Linq/Token.cs",
        concat!(
            "namespace Fx.Linq;\n",
            "\n",
            "public abstract class Token : IEnumerable<Token>\n",
            "{\n",
            "    public virtual T Value<T>(object key) => default;\n",
            "    public override string ToString() => ToString(Formatting.Indented);\n",
            "    public string ToString(Formatting formatting) => \"\";\n",
            "    public static Token Parse(string json) => null;\n",
            "}\n",
        ),
    ),
    (
        "src/Fx.Linq/Container.cs",
        "namespace Fx.Linq;\n\npublic abstract class Container : Token { }\n",
    ),
    (
        "src/Fx.Linq/Obj.cs",
        concat!(
            "namespace Fx.Linq;\n",
            "\n",
            "public partial class Obj : Container\n",
            "{\n",
            "    public static new Obj Parse(string json) => null;\n",
            "}\n",
        ),
    ),
    (
        "src/Fx.Linq/Obj.Async.cs",
        "namespace Fx.Linq;\n\npublic partial class Obj { }\n",
    ),
    (
        "src/Fx.Linq/Val.cs",
        concat!(
            "namespace Fx.Linq;\n",
            "\n",
            "public class Val : Token\n",
            "{\n",
            "    public object Value { get; set; }\n",
            "    public string ToString(string format) => format;\n",
            "    public override string ToString() => \"\";\n",
            "}\n",
        ),
    ),
    (
        "src/Fx.Linq/Extensions.cs",
        concat!(
            "namespace Fx.Linq;\n",
            "\n",
            "public static class Extensions\n",
            "{\n",
            "    public static U Value<U>(this IEnumerable<Token> value) => default;\n",
            "}\n",
        ),
    ),
    (
        "src/Fx.App/Report.cs",
        concat!(
            "using Fx.Linq;\n",
            "\n",
            "namespace Fx.App;\n",
            "\n",
            "public class Report\n",
            "{\n",
            "    private static readonly Val Single = new Val();\n",
            "\n",
            "    public string Convert() => Single.Value<string>();\n",
            "\n",
            "    public string Print(Obj o) => o.ToString(Formatting.None);\n",
            "\n",
            "    public Obj Load() => Obj.Parse(\"{}\");\n",
            "\n",
            "    public string Show(Obj o) => o.ToString();\n",
            "}\n",
        ),
    ),
];

#[test]
fn a_call_on_a_value_binds_an_extension_where_no_method_of_its_class_takes_its_arguments() {
    let answers = answers(
        TOKENS,
        &[("find_callees", json!({"name": "Fx.App.Report.Convert"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="Fx.App.Report.Convert" total="1">"#,
            concat!(
                r#"<match lang="csharp" of="Convert" qn="Fx.App.Report.Convert" loc="src/Fx.App/Report.cs:9" "#,
                r#"total="1" unexpanded="1">"#,
            ),
            concat!(
                r#"<ref name="Value" qn="Fx.Linq.Extensions.Value" loc="src/Fx.Linq/Extensions.cs:5" "#,
                r#"role="consumer" confidence="likely" hops="1" at="9"/>"#,
            ),
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_on_a_value_of_a_partial_class_reaches_a_method_above_the_base_another_part_declares() {
    let answers = answers(
        TOKENS,
        &[
            ("find_callees", json!({"name": "Fx.App.Report.Print"})),
            ("find_callees", json!({"name": "Fx.App.Report.Load"})),
            ("find_callees", json!({"name": "Fx.App.Report.Show"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="Fx.App.Report.Print" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Print" qn="Fx.App.Report.Print" loc="src/Fx.App/Report.cs:11" "#,
                    r#"total="1" unexpanded="1">"#,
                ),
                concat!(
                    r#"<ref name="ToString" qn="Fx.Linq.Token.ToString" loc="src/Fx.Linq/Token.cs:7" role="consumer" "#,
                    r#"hops="1" at="11"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Fx.App.Report.Load" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Load" qn="Fx.App.Report.Load" loc="src/Fx.App/Report.cs:13" "#,
                    r#"total="1" unexpanded="1">"#,
                ),
                concat!(
                    r#"<ref name="Parse" qn="Fx.Linq.Obj.Parse" loc="src/Fx.Linq/Obj.cs:5" role="consumer" "#,
                    r#"hops="1" at="13"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Fx.App.Report.Show" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Show" qn="Fx.App.Report.Show" loc="src/Fx.App/Report.cs:15" "#,
                    r#"total="1" unexpanded="1">"#,
                ),
                concat!(
                    r#"<ref name="ToString" qn="Fx.Linq.Token.ToString" loc="src/Fx.Linq/Token.cs:6" role="consumer" "#,
                    r#"hops="1" at="15"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

const NODES: &[(&str, &str)] = &[
    (
        "src/Fx.Tree/Node.cs",
        "namespace Fx.Tree;\n\npublic abstract class Node\n{\n    public virtual string Name() => \"\";\n}\n",
    ),
    (
        "src/Fx.Tree/Leaf.cs",
        concat!(
            "namespace Fx.Tree;\n",
            "\n",
            "public partial class Leaf : Node\n",
            "{\n",
            "    public override string Name() => \"leaf\";\n",
            "}\n",
        ),
    ),
    (
        "src/Fx.Tree/Leaf.Async.cs",
        "namespace Fx.Tree;\n\npublic partial class Leaf { }\n",
    ),
    (
        "src/Fx.Tree/Twig.cs",
        "namespace Fx.Tree;\n\npublic partial class Twig : Node { }\n",
    ),
    (
        "src/Fx.Tree/Twig.Async.cs",
        concat!(
            "namespace Fx.Tree;\n",
            "\n",
            "public partial class Twig\n",
            "{\n",
            "    public override string Name() => \"twig\";\n",
            "}\n",
        ),
    ),
    (
        "src/Fx.Tree/Walk.cs",
        "namespace Fx.Tree;\n\npublic class Walk\n{\n    public string Show(Node node) => node.Name();\n}\n",
    ),
];

#[test]
fn a_call_through_a_base_reaches_an_override_in_a_part_that_names_no_base() {
    let answers = answers(
        NODES,
        &[("find_callees", json!({"name": "Fx.Tree.Walk.Show"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="Fx.Tree.Walk.Show" total="1">"#,
            concat!(
                r#"<match lang="csharp" of="Show" qn="Fx.Tree.Walk.Show" loc="src/Fx.Tree/Walk.cs:5" total="3" "#,
                r#"unexpanded="3">"#,
            ),
            concat!(
                r#"<ref name="Name" qn="Fx.Tree.Node.Name" loc="src/Fx.Tree/Node.cs:5" role="consumer" hops="1" "#,
                r#"at="5"/>"#,
            ),
            concat!(
                r#"<ref name="Name" qn="Fx.Tree.Leaf.Name" loc="src/Fx.Tree/Leaf.cs:5" role="consumer" "#,
                r#"through="Fx.Tree.Node.Name" hops="1" at="5"/>"#,
            ),
            concat!(
                r#"<ref name="Name" qn="Fx.Tree.Twig.Name" loc="src/Fx.Tree/Twig.Async.cs:5" role="consumer" "#,
                r#"through="Fx.Tree.Node.Name" hops="1" at="5"/>"#,
            ),
            "</match>",
            "</callees>",
        ])]
    );
}

const REPOSITORY: &[(&str, &str)] = &[
    (
        "src/Fx.Store/IRepo.cs",
        "namespace Fx.Store;\n\npublic interface IRepo\n{\n    int Count();\n    int Sum();\n}\n",
    ),
    (
        "src/Fx.Store/Repo.cs",
        "namespace Fx.Store;\n\npublic partial class Repo : IRepo\n{\n    public int Count() => 1;\n}\n",
    ),
    (
        "src/Fx.Store/Repo.Query.cs",
        concat!(
            "namespace Fx.Store;\n",
            "\n",
            "public partial class Repo\n",
            "{\n",
            "    public int Sum() => 2;\n",
            "}\n",
            "\n",
            "public class Near : Repo { }\n",
        ),
    ),
    (
        "src/Fx.Store/User.cs",
        concat!(
            "namespace Fx.Store;\n",
            "\n",
            "public class User\n",
            "{\n",
            "    private readonly IRepo repo;\n",
            "\n",
            "    public int Total() => repo.Count() + repo.Sum();\n",
            "\n",
            "    public int Fresh()\n",
            "    {\n",
            "        IRepo made = new Repo();\n",
            "        return made.Count() + made.Sum();\n",
            "    }\n",
            "}\n",
        ),
    ),
];

#[test]
fn a_call_through_an_interface_reaches_the_methods_of_every_part_of_its_implementor() {
    let answers = answers(
        REPOSITORY,
        &[
            ("find_callees", json!({"name": "Fx.Store.User.Total"})),
            ("find_callees", json!({"name": "Fx.Store.User.Fresh"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="Fx.Store.User.Total" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Total" qn="Fx.Store.User.Total" loc="src/Fx.Store/User.cs:7" "#,
                    r#"total="4" unexpanded="4">"#,
                ),
                concat!(
                    r#"<ref name="Count" qn="Fx.Store.IRepo.Count" loc="src/Fx.Store/IRepo.cs:5" role="consumer" "#,
                    r#"hops="1" at="7"/>"#,
                ),
                concat!(
                    r#"<ref name="Sum" qn="Fx.Store.IRepo.Sum" loc="src/Fx.Store/IRepo.cs:6" role="consumer" "#,
                    r#"hops="1" at="7"/>"#,
                ),
                concat!(
                    r#"<ref name="Sum" qn="Fx.Store.Repo.Sum" loc="src/Fx.Store/Repo.Query.cs:5" role="consumer" "#,
                    r#"through="Fx.Store.IRepo.Sum" hops="1" at="7"/>"#,
                ),
                concat!(
                    r#"<ref name="Count" qn="Fx.Store.Repo.Count" loc="src/Fx.Store/Repo.cs:5" role="consumer" "#,
                    r#"through="Fx.Store.IRepo.Count" hops="1" at="7"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Fx.Store.User.Fresh" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Fresh" qn="Fx.Store.User.Fresh" loc="src/Fx.Store/User.cs:9-13" "#,
                    r#"total="5" unexpanded="5">"#,
                ),
                concat!(
                    r#"<ref name="Count" qn="Fx.Store.IRepo.Count" loc="src/Fx.Store/IRepo.cs:5" role="consumer" "#,
                    r#"hops="1" at="12"/>"#,
                ),
                concat!(
                    r#"<ref name="Sum" qn="Fx.Store.IRepo.Sum" loc="src/Fx.Store/IRepo.cs:6" role="consumer" "#,
                    r#"hops="1" at="12"/>"#,
                ),
                concat!(
                    r#"<ref name="Repo" qn="Fx.Store.Repo" loc="src/Fx.Store/Repo.Query.cs:3-6" role="consumer" "#,
                    r#"hops="1" at="11"/>"#,
                ),
                concat!(
                    r#"<ref name="Sum" qn="Fx.Store.Repo.Sum" loc="src/Fx.Store/Repo.Query.cs:5" role="consumer" "#,
                    r#"through="Fx.Store.IRepo.Sum" hops="1" at="12"/>"#,
                ),
                concat!(
                    r#"<ref name="Count" qn="Fx.Store.Repo.Count" loc="src/Fx.Store/Repo.cs:5" role="consumer" "#,
                    r#"through="Fx.Store.IRepo.Count" hops="1" at="12"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn a_part_that_names_no_interface_is_called_through_it_and_a_type_naming_that_part_implements_it() {
    let answers = answers(
        REPOSITORY,
        &[
            ("find_callers", json!({"name": "Fx.Store.Repo.Sum"})),
            ("find_implementations", json!({"name": "Fx.Store.IRepo"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="Fx.Store.Repo.Sum" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Sum" qn="Fx.Store.Repo.Sum" loc="src/Fx.Store/Repo.Query.cs:5" "#,
                    r#"total="2" consumers="2">"#,
                ),
                concat!(
                    r#"<ref name="Total" qn="Fx.Store.User.Total" loc="src/Fx.Store/User.cs:7" role="consumer" "#,
                    r#"through="Fx.Store.IRepo.Sum" hops="1" at="7"/>"#,
                ),
                concat!(
                    r#"<ref name="Fresh" qn="Fx.Store.User.Fresh" loc="src/Fx.Store/User.cs:9-13" role="consumer" "#,
                    r#"through="Fx.Store.IRepo.Sum" hops="1" at="12"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<implementations of="Fx.Store.IRepo" total="2">"#,
                r#"<type name="Repo" qn="Fx.Store.Repo" lang="csharp" loc="src/Fx.Store/Repo.cs:3-6"/>"#,
                r#"<type name="Near" qn="Fx.Store.Near" lang="csharp" loc="src/Fx.Store/Repo.Query.cs:8" depth="2"/>"#,
                "</implementations>",
            ]),
        ]
    );
}

const STOCK: &[(&str, &str)] = &[
    (
        "src/Fx.Shop/Stock.cs",
        "namespace Fx.Shop;\n\npublic partial class Stock\n{\n    public virtual int Count() => 1;\n}\n",
    ),
    (
        "src/Fx.Shop/Stock.Extra.cs",
        concat!(
            "namespace Fx.Shop;\n",
            "\n",
            "public partial class Stock\n",
            "{\n",
            "    public virtual int Sum() => 2;\n",
            "}\n",
            "\n",
            "public class Shelf : Stock\n",
            "{\n",
            "    public override int Count() => 3;\n",
            "}\n",
        ),
    ),
    (
        "src/Fx.Shop/Audit.cs",
        concat!(
            "namespace Fx.Shop;\n",
            "\n",
            "public class Audit : Stock\n",
            "{\n",
            "    private readonly Stock inner;\n",
            "\n",
            "    public int Both() => inner.Count();\n",
            "}\n",
        ),
    ),
    (
        "src/Fx.Shop/Clerk.cs",
        "namespace Fx.Shop;\n\npublic class Clerk\n{\n    public int Tally(Stock stock) => stock.Count();\n}\n",
    ),
];

#[test]
fn a_call_on_a_value_of_a_partial_class_reaches_an_override_below_a_part_other_than_the_method_s() {
    let answers = answers(
        STOCK,
        &[("find_callers", json!({"name": "Fx.Shop.Shelf.Count"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callers of="Fx.Shop.Shelf.Count" total="1">"#,
            concat!(
                r#"<match lang="csharp" of="Count" qn="Fx.Shop.Shelf.Count" loc="src/Fx.Shop/Stock.Extra.cs:10" "#,
                r#"total="2" consumers="2">"#,
            ),
            concat!(
                r#"<ref name="Both" qn="Fx.Shop.Audit.Both" loc="src/Fx.Shop/Audit.cs:7" role="consumer" "#,
                r#"through="Fx.Shop.Stock.Count" hops="1" at="7"/>"#,
            ),
            concat!(
                r#"<ref name="Tally" qn="Fx.Shop.Clerk.Tally" loc="src/Fx.Shop/Clerk.cs:5" role="consumer" "#,
                r#"through="Fx.Shop.Stock.Count" hops="1" at="5"/>"#,
            ),
            "</match>",
            "</callers>",
        ])]
    );
}

const CONSTRUCTIONS: &[(&str, &str)] = &[
    (
        "Fx/Store.cs",
        concat!(
            "namespace Fx;\n\npublic class Store\n{\n",
            "    public Store() { }\n",
            "    public Store(int size) { }\n",
            "    public Store(string name) { }\n",
            "}\n\npublic struct Point\n{\n",
            "    public Point(int x) { }\n",
            "}\n\npublic class Maker\n{\n",
            "    public Store Empty() => new Store();\n",
            "    public Store Sized(int[] all) => new Store(all.First());\n",
            "    public Point Origin() => new Point();\n",
            "}\n",
        ),
    ),
    (
        "Gx/Store.cs",
        "namespace Gx;\n\npublic class Store\n{\n    public Store() { }\n}\n",
    ),
];

#[test]
fn a_construction_reaches_the_constructors_of_its_class_that_take_its_count_of_arguments() {
    let answers = answers(
        CONSTRUCTIONS,
        &[
            ("find_callees", json!({"name": "Fx.Maker.Empty"})),
            ("find_callees", json!({"name": "Fx.Maker.Sized"})),
            ("find_callees", json!({"name": "Fx.Maker.Origin"})),
            (
                "find_callers",
                json!({"name": "Fx.Store.Store", "path_prefix": "Fx/Store.cs", "line": 6}),
            ),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="Fx.Maker.Empty" total="1">"#,
                r#"<match lang="csharp" of="Empty" qn="Fx.Maker.Empty" loc="Fx/Store.cs:17" total="2" unexpanded="2">"#,
                r#"<ref name="Store" qn="Fx.Store" loc="Fx/Store.cs:3-8" role="consumer" hops="1" at="17"/>"#,
                r#"<ref name="Store" qn="Fx.Store.Store" loc="Fx/Store.cs:5" role="consumer" hops="1" at="17"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Fx.Maker.Sized" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Sized" qn="Fx.Maker.Sized" loc="Fx/Store.cs:18" total="3" "#,
                    r#"unexpanded="3" unresolved="1">"#,
                ),
                r#"<ref name="Store" qn="Fx.Store" loc="Fx/Store.cs:3-8" role="consumer" hops="1" at="18"/>"#,
                concat!(
                    r#"<ref name="Store" qn="Fx.Store.Store" loc="Fx/Store.cs:6" role="consumer" confidence="likely" "#,
                    r#"hops="1" at="18"/>"#,
                ),
                concat!(
                    r#"<ref name="Store" qn="Fx.Store.Store" loc="Fx/Store.cs:7" role="consumer" confidence="likely" "#,
                    r#"hops="1" at="18"/>"#,
                ),
                r#"<unresolved name="First" receiver="Array" at="18" miss="undefined"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Fx.Maker.Origin" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Origin" qn="Fx.Maker.Origin" loc="Fx/Store.cs:19" total="1" "#,
                    r#"unexpanded="1">"#,
                ),
                r#"<ref name="Point" qn="Fx.Point" loc="Fx/Store.cs:10-13" role="consumer" hops="1" at="19"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callers of="Fx.Store.Store" total="1">"#,
                r#"<match lang="csharp" of="Store" qn="Fx.Store.Store" loc="Fx/Store.cs:6" total="1" consumers="1">"#,
                concat!(
                    r#"<ref name="Sized" qn="Fx.Maker.Sized" loc="Fx/Store.cs:18" role="consumer" "#,
                    r#"confidence="likely" hops="1" at="18"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
        ]
    );
}

#[test]
fn a_construction_reaches_the_constructor_that_a_literal_s_type_selects_and_no_other() {
    let answers = answers(
        &[(
            "Program.cs",
            concat!(
                "public class Value\n{\n",
                "    public Value(int number) { }\n",
                "    public Value(string text) { }\n",
                "}\npublic class Host(string name)\n{\n",
                "    public Host(int id) : this(\"id\" + id) { }\n",
                "}\npublic class Plain\n{\n",
                "    public Plain(int number) { }\n",
                "    public Plain(int number, int other) { }\n",
                "}\npublic static class App\n{\n",
                "    static void Text() { new Value(\"a\"); }\n",
                "    static void Primary() { new Host(\"a\"); }\n",
                "    static void Control() { new Plain(1); }\n",
                "}\n",
            ),
        )],
        &[
            ("find_callees", json!({"name": "App.Text"})),
            ("find_callees", json!({"name": "App.Primary"})),
            ("find_callees", json!({"name": "App.Control"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="App.Text" total="1">"#,
                r#"<match lang="csharp" of="Text" qn="App.Text" loc="Program.cs:17" total="2" unexpanded="2">"#,
                r#"<ref name="Value" loc="Program.cs:1-5" role="consumer" hops="1" at="17"/>"#,
                r#"<ref name="Value" qn="Value.Value" loc="Program.cs:4" role="consumer" hops="1" at="17"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="App.Primary" total="1">"#,
                r#"<match lang="csharp" of="Primary" qn="App.Primary" loc="Program.cs:18" total="1" unexpanded="1">"#,
                r#"<ref name="Host" loc="Program.cs:6-9" role="consumer" hops="1" at="18"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="App.Control" total="1">"#,
                r#"<match lang="csharp" of="Control" qn="App.Control" loc="Program.cs:19" total="2" unexpanded="2">"#,
                r#"<ref name="Plain" loc="Program.cs:10-14" role="consumer" hops="1" at="19"/>"#,
                r#"<ref name="Plain" qn="Plain.Plain" loc="Program.cs:12" role="consumer" hops="1" at="19"/>"#,
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn a_construction_reaches_a_constructor_tied_with_the_primary_one_below_certain() {
    let answers = answers(
        &[(
            "Fx/Store.cs",
            concat!(
                "namespace Fx;\n\npublic class Copyable(int data)\n{\n",
                "    public Copyable(System.Exception cause) : this(42) { }\n",
                "}\n\npublic class Sized(int width, int height)\n{\n",
                "    public Sized(int side) : this(side, side) { }\n",
                "    public Sized(int a, int b, int c) : this(a, b) { }\n",
                "}\n\npublic class Maker\n{\n",
                "    public Copyable Copy(int[] all) => new Copyable(all.First());\n",
                "    public Sized Square() => new Sized(1);\n",
                "    public Sized Box() => new Sized(1, 2, 3);\n",
                "}\n",
            ),
        )],
        &[
            ("find_callees", json!({"name": "Fx.Maker.Copy"})),
            ("find_callees", json!({"name": "Fx.Maker.Square"})),
            ("find_callees", json!({"name": "Fx.Maker.Box"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="Fx.Maker.Copy" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Copy" qn="Fx.Maker.Copy" loc="Fx/Store.cs:16" total="2" "#,
                    r#"unexpanded="2" unresolved="1">"#,
                ),
                r#"<ref name="Copyable" qn="Fx.Copyable" loc="Fx/Store.cs:3-6" role="consumer" hops="1" at="16"/>"#,
                concat!(
                    r#"<ref name="Copyable" qn="Fx.Copyable.Copyable" loc="Fx/Store.cs:5" role="consumer" "#,
                    r#"confidence="likely" hops="1" at="16"/>"#,
                ),
                r#"<unresolved name="First" receiver="Array" at="16" miss="undefined"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Fx.Maker.Square" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Square" qn="Fx.Maker.Square" loc="Fx/Store.cs:17" total="2" "#,
                    r#"unexpanded="2">"#,
                ),
                r#"<ref name="Sized" qn="Fx.Sized" loc="Fx/Store.cs:8-12" role="consumer" hops="1" at="17"/>"#,
                r#"<ref name="Sized" qn="Fx.Sized.Sized" loc="Fx/Store.cs:10" role="consumer" hops="1" at="17"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Fx.Maker.Box" total="1">"#,
                r#"<match lang="csharp" of="Box" qn="Fx.Maker.Box" loc="Fx/Store.cs:18" total="2" unexpanded="2">"#,
                r#"<ref name="Sized" qn="Fx.Sized" loc="Fx/Store.cs:8-12" role="consumer" hops="1" at="18"/>"#,
                r#"<ref name="Sized" qn="Fx.Sized.Sized" loc="Fx/Store.cs:11" role="consumer" hops="1" at="18"/>"#,
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn a_constructor_a_construction_reaches_is_not_unused_and_a_namesake_class_s_constructor_is() {
    let answers = answers(CONSTRUCTIONS, &[("find_unused", json!({}))]);

    assert_eq!(
        answers,
        [lines(&[
            r#"<unused total="5" exported="5" live="3">"#,
            r#"<unjudged unobservable="4"/>"#,
            concat!(
                r#"<symbol name="Point" qn="Fx.Point.Point" kind="method" lang="csharp" loc="Fx/Store.cs:12" "#,
                r#"exported="true" name_used_elsewhere="true"/>"#,
            ),
            concat!(
                r#"<symbol name="Empty" qn="Fx.Maker.Empty" kind="method" lang="csharp" loc="Fx/Store.cs:17" "#,
                r#"exported="true"/>"#,
            ),
            concat!(
                r#"<symbol name="Sized" qn="Fx.Maker.Sized" kind="method" lang="csharp" loc="Fx/Store.cs:18" "#,
                r#"exported="true"/>"#,
            ),
            concat!(
                r#"<symbol name="Origin" qn="Fx.Maker.Origin" kind="method" lang="csharp" loc="Fx/Store.cs:19" "#,
                r#"exported="true"/>"#,
            ),
            concat!(
                r#"<symbol name="Store" qn="Gx.Store.Store" kind="method" lang="csharp" loc="Gx/Store.cs:5" "#,
                r#"exported="true" name_used_elsewhere="true"/>"#,
            ),
            &unsearched_names(3),
            "</unused>",
        ]),]
    );
}

const INJECTED: &[(&str, &str)] = &[
    (
        "Fx/IFoo.cs",
        "namespace Fx;\n\npublic interface IFoo { void Run(); }\n",
    ),
    (
        "Fx/P.cs",
        "namespace Fx;\n\npublic partial class P(IFoo foo)\n{\n    public void Here() => foo.Run();\n}\n",
    ),
    (
        "Fx/P.Other.cs",
        "namespace Fx;\n\npublic partial class P\n{\n    public void There() => foo.Run();\n}\n",
    ),
    (
        "Fx/Q.cs",
        "namespace Fx;\n\npublic partial class Q\n{\n    private readonly IFoo _foo = null;\n}\n",
    ),
    (
        "Fx/Q.Other.cs",
        "namespace Fx;\n\npublic partial class Q\n{\n    public void Go() => _foo.Run();\n}\n",
    ),
];

#[test]
fn a_call_on_a_field_binds_through_the_type_another_part_of_its_class_declares_it_as() {
    let answers = answers(INJECTED, &[("find_callees", json!({"name": "Fx.Q.Go"}))]);

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="Fx.Q.Go" total="1">"#,
            r#"<match lang="csharp" of="Go" qn="Fx.Q.Go" loc="Fx/Q.Other.cs:5" total="1" unexpanded="1">"#,
            r#"<ref name="Run" qn="Fx.IFoo.Run" loc="Fx/IFoo.cs:3" role="consumer" hops="1" at="5"/>"#,
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_on_a_primary_constructor_parameter_binds_through_its_type_in_another_part_of_its_class() {
    let answers = answers(
        INJECTED,
        &[
            ("find_callees", json!({"name": "Fx.P.There"})),
            ("file_outline", json!({"file": "Fx/P.cs"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="Fx.P.There" total="1">"#,
                r#"<match lang="csharp" of="There" qn="Fx.P.There" loc="Fx/P.Other.cs:5" total="1" unexpanded="1">"#,
                r#"<ref name="Run" qn="Fx.IFoo.Run" loc="Fx/IFoo.cs:3" role="consumer" hops="1" at="5"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<outline of="Fx/P.cs" total="3">"#,
                r#"<symbol name="P" qn="Fx.P" kind="class" lines="3-6" sig="public partial class P(IFoo foo)"/>"#,
                r#"<symbol name="foo" qn="Fx.P.foo" owner="P" kind="field" lines="3" sig="IFoo foo"/>"#,
                r#"<symbol name="Here" qn="Fx.P.Here" owner="P" kind="method" lines="5" sig="public void Here()"/>"#,
                "<note>the csharp graph records no namespace - grep for one</note>",
                "</outline>",
            ]),
        ]
    );
}

const ARITIES: &[(&str, &str)] = &[
    (
        "Fx/Performer.cs",
        concat!(
            "namespace Fx;\n",
            "\n",
            "public interface IPerformer<in TSpec>\n",
            "{\n",
            "    int Perform(TSpec spec);\n",
            "}\n",
            "\n",
            "public interface IPerformer\n",
            "{\n",
            "    int Perform(object spec);\n",
            "}\n",
        ),
    ),
    (
        "Fx/Coin.cs",
        "namespace Fx;\n\npublic class Coin : IPerformer<string>\n{\n    public int Perform(string spec) => 1;\n}\n",
    ),
    (
        "Fx/Wrapper.cs",
        concat!(
            "namespace Fx;\n",
            "\n",
            "public class Wrapper<T> : IPerformer\n",
            "{\n",
            "    private readonly IPerformer<T> _inner;\n",
            "\n",
            "    public int Perform(object spec) => _inner.Perform((T)spec);\n",
            "}\n",
        ),
    ),
    (
        "Fx/Desk.cs",
        concat!(
            "using System.Collections.Generic;\n",
            "\n",
            "namespace Fx;\n",
            "\n",
            "public class Desk\n",
            "{\n",
            "    private readonly IPerformer _performer;\n",
            "    private readonly List<int> _done;\n",
            "\n",
            "    public int Run()\n",
            "    {\n",
            "        _done.Add(1);\n",
            "        return _performer.Perform(\"a\");\n",
            "    }\n",
            "}\n",
            "\n",
            "public class Bag\n",
            "{\n",
            "    public void Add(int item) { }\n",
            "}\n",
        ),
    ),
    (
        "Fx/Pad.cs",
        concat!(
            "using System.Threading.Tasks;\n",
            "\n",
            "namespace Fx;\n",
            "\n",
            "public static class Notes\n",
            "{\n",
            "    public static void Note<T>(this IPerformer<T> performer, string text) { }\n",
            "    public static bool Done(this Task task) => true;\n",
            "}\n",
            "\n",
            "public class Pad\n",
            "{\n",
            "    private readonly IPerformer<int> _typed;\n",
            "    private readonly IPerformer _plain;\n",
            "    private readonly Task<int> _job;\n",
            "\n",
            "    public void Write()\n",
            "    {\n",
            "        _typed.Note(\"a\");\n",
            "        _plain.Note(\"b\");\n",
            "        _job.Done();\n",
            "    }\n",
            "}\n",
        ),
    ),
];

#[test]
fn an_extension_binds_on_a_value_of_the_generic_type_it_extends_and_not_on_the_type_of_its_name() {
    let answers = answers(
        ARITIES,
        &[("find_callees", json!({"name": "Fx.Pad.Write"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="Fx.Pad.Write" total="1">"#,
            r#"<match lang="csharp" of="Write" qn="Fx.Pad.Write" loc="Fx/Pad.cs:17-22" total="2" unexpanded="2">"#,
            r#"<ref name="Note" qn="Fx.Notes.Note" loc="Fx/Pad.cs:7" role="consumer" hops="1" at="19"/>"#,
            r#"<ref name="Done" qn="Fx.Notes.Done" loc="Fx/Pad.cs:8" role="consumer" hops="1" at="21"/>"#,
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_generic_type_is_apart_from_the_type_of_its_name_with_another_count_of_type_parameters() {
    let answers = answers(
        ARITIES,
        &[
            ("find_implementations", json!({"name": "Fx.IPerformer"})),
            ("find_implementations", json!({"name": "Fx.IPerformer`1"})),
            ("find_callees", json!({"name": "Fx.Desk.Run"})),
            ("find_callers", json!({"name": "Fx.Coin.Perform"})),
            ("find_callers", json!({"name": "Fx.Wrapper.Perform"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<implementations of="Fx.IPerformer" total="1">"#,
                r#"<type name="Wrapper`1" qn="Fx.Wrapper`1" lang="csharp" loc="Fx/Wrapper.cs:3-8"/>"#,
                "</implementations>",
            ]),
            lines(&[
                r#"<implementations of="Fx.IPerformer`1" total="1">"#,
                r#"<type name="Coin" qn="Fx.Coin" lang="csharp" loc="Fx/Coin.cs:3-6"/>"#,
                "</implementations>",
            ]),
            lines(&[
                r#"<callees of="Fx.Desk.Run" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Run" qn="Fx.Desk.Run" loc="Fx/Desk.cs:10-14" total="2" "#,
                    r#"unexpanded="2" unresolved="1">"#,
                ),
                concat!(
                    r#"<ref name="Perform" qn="Fx.IPerformer.Perform" loc="Fx/Performer.cs:10" role="consumer" "#,
                    r#"hops="1" at="13"/>"#,
                ),
                concat!(
                    r#"<ref name="Perform" qn="Fx.Wrapper`1.Perform" loc="Fx/Wrapper.cs:7" role="consumer" "#,
                    r#"through="Fx.IPerformer.Perform" hops="1" at="13"/>"#,
                ),
                r#"<unresolved name="Add" receiver="List`1" at="12" miss="not_admitted"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callers of="Fx.Coin.Perform" total="1">"#,
                r#"<match lang="csharp" of="Perform" qn="Fx.Coin.Perform" loc="Fx/Coin.cs:5" total="2" consumers="2">"#,
                concat!(
                    r#"<ref name="Perform" qn="Fx.Wrapper`1.Perform" loc="Fx/Wrapper.cs:7" role="consumer" "#,
                    r#"through="Fx.IPerformer`1.Perform" hops="1" at="7"/>"#,
                ),
                concat!(
                    r#"<ref name="Run" qn="Fx.Desk.Run" loc="Fx/Desk.cs:10-14" role="consumer" "#,
                    r#"through="Fx.IPerformer.Perform" hops="2" at="13"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="Fx.Wrapper.Perform" total="0">"#,
                "no symbol matches - did you mean:",
                concat!(
                    r#"<suggestion name="Perform" qn="Fx.Wrapper`1.Perform" kind="method" lang="csharp" "#,
                    r#"loc="Fx/Wrapper.cs:7"/>"#,
                ),
                concat!(
                    r#"<suggestion name="Wrapper`1" qn="Fx.Wrapper`1" kind="class" lang="csharp" "#,
                    r#"loc="Fx/Wrapper.cs:3-8"/>"#,
                ),
                concat!(
                    r#"<suggestion name="_inner" qn="Fx.Wrapper`1._inner" kind="field" lang="csharp" "#,
                    r#"loc="Fx/Wrapper.cs:5"/>"#,
                ),
                r#"<suggestion name="Perform" qn="Fx.Coin.Perform" kind="method" lang="csharp" loc="Fx/Coin.cs:5"/>"#,
                concat!(
                    r#"<suggestion name="Perform" qn="Fx.IPerformer.Perform" kind="method" lang="csharp" "#,
                    r#"loc="Fx/Performer.cs:10"/>"#,
                ),
                "</callers>",
            ]),
        ]
    );
}

#[test]
fn a_call_on_a_generic_interface_reaches_no_class_that_gives_it_other_type_arguments() {
    let answers = answers(
        &[
            (
                "P/IPerformer.cs",
                "namespace P;\npublic interface IPerformer<TSpec> { void Perform(); }\n",
            ),
            (
                "P/Specs.cs",
                "namespace P;\npublic class Item { }\npublic class Flag { }\n",
            ),
            (
                "P/ItemPerformer.cs",
                "namespace P;\npublic class ItemPerformer : IPerformer<Item> { public void Perform() { } }\n",
            ),
            (
                "P/FlagPerformer.cs",
                "namespace P;\npublic class FlagPerformer : IPerformer<Flag> { public void Perform() { } }\n",
            ),
            (
                "P/Both.cs",
                "namespace P;\npublic class Both : IPerformer<Flag>, IPerformer<Item> { public void Perform() { } }\n",
            ),
            (
                "P/Use.cs",
                "namespace P;\npublic class Runner\n{\n    void Run(IPerformer<Item> items) => items.Perform();\n}\n",
            ),
        ],
        &[("find_callees", json!({"name": "P.Runner.Run"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="P.Runner.Run" total="1">"#,
            r#"<match lang="csharp" of="Run" qn="P.Runner.Run" loc="P/Use.cs:4" total="3" unexpanded="3">"#,
            concat!(
                r#"<ref name="Perform" qn="P.IPerformer`1.Perform" loc="P/IPerformer.cs:2" role="consumer" hops="1" "#,
                r#"at="4"/>"#,
            ),
            concat!(
                r#"<ref name="Perform" qn="P.Both.Perform" loc="P/Both.cs:2" role="consumer" "#,
                r#"through="P.IPerformer`1.Perform" hops="1" at="4"/>"#,
            ),
            concat!(
                r#"<ref name="Perform" qn="P.ItemPerformer.Perform" loc="P/ItemPerformer.cs:2" role="consumer" "#,
                r#"through="P.IPerformer`1.Perform" hops="1" at="4"/>"#,
            ),
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_on_a_value_of_a_constructed_type_binds_the_extension_method_of_its_generic_type() {
    let answers = answers(
        &[
            ("Fx.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\" />\n"),
            (
                "Ext/NameExtensions.cs",
                "using System.Collections.Generic;\nnamespace Fx.Ext;\npublic static class NameExtensions\n{\n\
                 public static IEnumerable<string> DistinctNames(this IEnumerable<string> names) => names;\n}\n",
            ),
            (
                "Use/Music.cs",
                "using System.Collections.Generic;\nusing Fx.Ext;\nnamespace Fx.Use;\npublic class Music\n{\n\
                 public void Mix(IEnumerable<string> genres) => genres.DistinctNames();\n}\n",
            ),
        ],
        &[("find_callees", json!({"name": "Fx.Use.Music.Mix"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="Fx.Use.Music.Mix" total="1">"#,
            r#"<match lang="csharp" of="Mix" qn="Fx.Use.Music.Mix" loc="Use/Music.cs:6" total="1" unexpanded="1">"#,
            concat!(
                r#"<ref name="DistinctNames" qn="Fx.Ext.NameExtensions.DistinctNames" loc="Ext/NameExtensions.cs:5" "#,
                r#"role="consumer" confidence="likely" hops="1" at="6"/>"#,
            ),
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_on_a_contravariant_interface_reaches_a_class_whose_argument_the_receiver_s_derives_from()
{
    let answers = answers(
        &[
            (
                "P/IPerformer.cs",
                "namespace P;\npublic interface IPerformer<in TSpec> { void Perform(); }\n",
            ),
            (
                "P/Specs.cs",
                "namespace P;\npublic class Spec { }\npublic class Item : Spec { }\npublic class Flag : Spec { }\n",
            ),
            (
                "P/SpecPerformer.cs",
                "namespace P;\npublic class SpecPerformer : IPerformer<Spec> { public void Perform() { } }\n",
            ),
            (
                "P/ItemPerformer.cs",
                "namespace P;\npublic class ItemPerformer : IPerformer<Item> { public void Perform() { } }\n",
            ),
            (
                "P/FlagPerformer.cs",
                "namespace P;\npublic class FlagPerformer : IPerformer<Flag> { public void Perform() { } }\n",
            ),
            (
                "P/Use.cs",
                "namespace P;\npublic class Runner\n{\n    void Run(IPerformer<Item> items) => items.Perform();\n}\n",
            ),
        ],
        &[("find_callees", json!({"name": "P.Runner.Run"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="P.Runner.Run" total="1">"#,
            r#"<match lang="csharp" of="Run" qn="P.Runner.Run" loc="P/Use.cs:4" total="3" unexpanded="3">"#,
            concat!(
                r#"<ref name="Perform" qn="P.IPerformer`1.Perform" loc="P/IPerformer.cs:2" role="consumer" hops="1" "#,
                r#"at="4"/>"#,
            ),
            concat!(
                r#"<ref name="Perform" qn="P.ItemPerformer.Perform" loc="P/ItemPerformer.cs:2" role="consumer" "#,
                r#"through="P.IPerformer`1.Perform" hops="1" at="4"/>"#,
            ),
            concat!(
                r#"<ref name="Perform" qn="P.SpecPerformer.Perform" loc="P/SpecPerformer.cs:2" role="consumer" "#,
                r#"through="P.IPerformer`1.Perform" hops="1" at="4"/>"#,
            ),
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_on_a_generic_interface_reaches_a_class_that_one_of_several_parents_gives_its_arguments() {
    let answers = answers(
        &[
            (
                "P/IStep.cs",
                "namespace P;\npublic interface IStep<T> { void Run(); }\n\
                 public interface ITextStep : IStep<string> { }\npublic interface IFlagStep : IStep<bool> { }\n",
            ),
            (
                "P/Both.cs",
                "namespace P;\npublic class Both : IFlagStep, ITextStep { public void Run() { } }\n",
            ),
            (
                "P/Flag.cs",
                "namespace P;\npublic class Flag : IFlagStep { public void Run() { } }\n",
            ),
            (
                "P/Use.cs",
                "namespace P;\npublic class Runner\n{\n    void Go(IStep<string> texts) => texts.Run();\n}\n",
            ),
        ],
        &[("find_callees", json!({"name": "P.Runner.Go"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="P.Runner.Go" total="1">"#,
            r#"<match lang="csharp" of="Go" qn="P.Runner.Go" loc="P/Use.cs:4" total="2" unexpanded="2">"#,
            concat!(
                r#"<ref name="Run" qn="P.IStep`1.Run" loc="P/IStep.cs:2" role="consumer" hops="1" "#,
                r#"at="4"/>"#,
            ),
            concat!(
                r#"<ref name="Run" qn="P.Both.Run" loc="P/Both.cs:2" role="consumer" "#,
                r#"through="P.IStep`1.Run" hops="1" at="4"/>"#,
            ),
            "</match>",
            "</callees>",
        ])]
    );
}

#[test]
fn a_call_on_a_generic_interface_reads_an_alias_in_a_base_list_as_the_type_it_stands_for() {
    let answers = answers(
        &[
            (
                "P/Slots.cs",
                "namespace P;\npublic class Base<T> { }\npublic class Wrap<T> : Base<T> { }\n\
                 public class Other<T> { }\n\
                 public interface ISlot<T> { void Hit(); }\n\
                 public interface ITake<in T> { void Hit(); }\n\
                 public interface IGive<out T> { void Hit(); }\n",
            ),
            (
                "P/Wraps.cs",
                "using Alias = P.Wrap<int>;\nnamespace P;\n\
                 public class SlotWrap : ISlot<Alias> { public void Hit() { } }\n\
                 public class TakeWrap : ITake<Alias> { public void Hit() { } }\n\
                 public class GiveWrap : IGive<Alias> { public void Hit() { } }\n",
            ),
            (
                "P/Wraps.Nested.cs",
                "using Outer = P.Wrap<int>;\nnamespace P\n{\n    using Alias = Outer;\n\
                 \x20   public class SlotNested : ISlot<Alias> { public void Hit() { } }\n}\n",
            ),
            (
                "P/Others.cs",
                "using Alias = P.Other<int>;\nnamespace P;\n\
                 public class SlotOther : ISlot<Alias> { public void Hit() { } }\n\
                 public class TakeOther : ITake<Alias> { public void Hit() { } }\n\
                 public class GiveOther : IGive<Alias> { public void Hit() { } }\n",
            ),
            (
                "P/Use.cs",
                "namespace P;\npublic class Runner\n{\n\
                 \x20   void Slot<T>(ISlot<Wrap<T>> on) => on.Hit();\n\
                 \x20   void Take<T>(ITake<Wrap<T>> on) => on.Hit();\n\
                 \x20   void Give<T>(IGive<Base<T>> on) => on.Hit();\n}\n",
            ),
        ],
        &["Slot", "Take", "Give"]
            .map(|name| ("find_callees", json!({"name": format!("P.Runner.{name}")}))),
    );
    let reached: Vec<Vec<&str>> = (answers.iter())
        .map(|answer| {
            (answer.split("qn=\"").skip(2))
                .filter_map(|rest| rest.split('"').next())
                .collect()
        })
        .collect();

    assert_eq!(
        reached,
        [
            vec!["P.ISlot`1.Hit", "P.SlotNested.Hit", "P.SlotWrap.Hit"],
            vec!["P.ITake`1.Hit", "P.TakeWrap.Hit"],
            vec!["P.IGive`1.Hit", "P.GiveWrap.Hit"],
        ]
    );
}

#[test]
fn a_call_on_a_generic_argument_around_a_type_parameter_reaches_the_classes_of_its_generic_type() {
    let answers = answers(
        &[(
            "P/Boxes.cs",
            "namespace P;\npublic interface IBox<T> { void Open(); }\npublic class List<T> { }\n\
             public class Set<T> { }\npublic class ListBox : IBox<List<string>> { public void Open() { } }\n\
             public class SetBox : IBox<Set<string>> { public void Open() { } }\n\
             public class Runner { void Run<T>(IBox<List<T>> box) => box.Open(); }\n",
        )],
        &[
            ("find_callees", json!({"name": "P.Runner.Run"})),
            ("find_callers", json!({"name": "P.ListBox.Open"})),
            ("find_callers", json!({"name": "P.SetBox.Open"})),
        ],
    );

    assert!(answers[0].contains("P.ListBox.Open"), "{}", answers[0]);
    assert!(!answers[0].contains("P.SetBox.Open"), "{}", answers[0]);
    assert!(answers[1].contains("P.Runner.Run"), "{}", answers[1]);
    assert!(!answers[2].contains("P.Runner.Run"), "{}", answers[2]);
}

#[test]
fn a_call_on_a_contravariant_interface_reaches_a_class_by_the_generic_type_of_its_argument() {
    let answers = answers(
        &[
            (
                "P/IPipe.cs",
                "namespace P;\npublic interface IPipe<in TContext> { void Send(); }\n",
            ),
            (
                "P/Contexts.cs",
                "namespace P;\npublic interface Consume { }\npublic interface Consume<out T> : Consume { }\n\
                 public interface Saga<TSaga, out T> : Consume<T> { }\npublic interface Publish<out T> { }\n",
            ),
            (
                "P/ConsumePipe.cs",
                "namespace P;\npublic class ConsumePipe<T> : IPipe<Consume<T>> { public void Send() { } }\n",
            ),
            (
                "P/PlainPipe.cs",
                "namespace P;\npublic class PlainPipe : IPipe<Consume> { public void Send() { } }\n",
            ),
            (
                "P/PublishPipe.cs",
                "namespace P;\npublic class PublishPipe<T> : IPipe<Publish<T>> { public void Send() { } }\n",
            ),
            (
                "P/Use.cs",
                "namespace P;\npublic class Filter<TSaga, T>\n{\n\
                 \x20   void Run(IPipe<Saga<TSaga, T>> saga) => saga.Send();\n\
                 \x20   void Pass(IPipe<Consume> plain) => plain.Send();\n}\n",
            ),
        ],
        &[
            ("find_callees", json!({"name": "P.Filter`2.Run"})),
            ("find_callees", json!({"name": "P.Filter`2.Pass"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="P.Filter`2.Run" total="1">"#,
                r#"<match lang="csharp" of="Run" qn="P.Filter`2.Run" loc="P/Use.cs:4" total="3" unexpanded="3">"#,
                concat!(
                    r#"<ref name="Send" qn="P.IPipe`1.Send" loc="P/IPipe.cs:2" role="consumer" hops="1" "#,
                    r#"at="4"/>"#,
                ),
                concat!(
                    r#"<ref name="Send" qn="P.ConsumePipe`1.Send" loc="P/ConsumePipe.cs:2" role="consumer" "#,
                    r#"through="P.IPipe`1.Send" hops="1" at="4"/>"#,
                ),
                concat!(
                    r#"<ref name="Send" qn="P.PlainPipe.Send" loc="P/PlainPipe.cs:2" role="consumer" "#,
                    r#"through="P.IPipe`1.Send" hops="1" at="4"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="P.Filter`2.Pass" total="1">"#,
                r#"<match lang="csharp" of="Pass" qn="P.Filter`2.Pass" loc="P/Use.cs:5" total="2" unexpanded="2">"#,
                concat!(
                    r#"<ref name="Send" qn="P.IPipe`1.Send" loc="P/IPipe.cs:2" role="consumer" hops="1" "#,
                    r#"at="5"/>"#,
                ),
                concat!(
                    r#"<ref name="Send" qn="P.PlainPipe.Send" loc="P/PlainPipe.cs:2" role="consumer" "#,
                    r#"through="P.IPipe`1.Send" hops="1" at="5"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn a_call_on_a_contravariant_interface_rules_out_no_class_whose_argument_names_several_types() {
    let answers = answers(
        &[
            (
                "P/IPerformer.cs",
                "namespace P;\npublic interface IPerformer<in TSpec> { void Perform(); }\n",
            ),
            (
                "A/Spec.cs",
                "namespace A;\npublic class Spec { }\npublic class Item { }\n",
            ),
            ("B/Spec.cs", "namespace B;\npublic class Spec { }\n"),
            (
                "B/SpecPerformer.cs",
                "using P;\nnamespace B;\npublic class SpecPerformer : IPerformer<Spec> { public void Perform() { } }\n",
            ),
            (
                "P/Use.cs",
                "using A;\nnamespace P;\npublic class Runner\n{\n\
                 void Run(IPerformer<Item> items) => items.Perform();\n}\n",
            ),
        ],
        &[("find_callees", json!({"name": "P.Runner.Run"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callees of="P.Runner.Run" total="1">"#,
            r#"<match lang="csharp" of="Run" qn="P.Runner.Run" loc="P/Use.cs:5" total="2" unexpanded="2">"#,
            concat!(
                r#"<ref name="Perform" qn="P.IPerformer`1.Perform" loc="P/IPerformer.cs:2" role="consumer" hops="1" "#,
                r#"at="5"/>"#,
            ),
            concat!(
                r#"<ref name="Perform" qn="B.SpecPerformer.Perform" loc="B/SpecPerformer.cs:3" role="consumer" "#,
                r#"through="P.IPerformer`1.Perform" hops="1" at="5"/>"#,
            ),
            "</match>",
            "</callees>",
        ])]
    );
}

const REGISTRATIONS: &[(&str, &str)] = &[
    (
        "Fx/Services.cs",
        concat!(
            "namespace Fx;\n\npublic interface IStore { void Save(); }\n\n",
            "public class Store : IStore\n{\n",
            "    public Store() { }\n",
            "    public Store(IClock clock) { }\n",
            "    public void Save() { }\n",
            "}\n\npublic class Clock\n{\n",
            "    public Clock(IStore store) { }\n",
            "}\n\npublic class Cache\n{\n",
            "    public Cache(IStore store) { }\n",
            "}\n\npublic class Setup\n{\n",
            "    public void Register(IServiceCollection services)\n    {\n",
            "        services.AddScoped<IStore, Store>();\n",
            "        services.AddSingleton(typeof(Clock));\n",
            "        services.AddSingleton<Cache>(provider => null);\n",
            "    }\n}\n",
        ),
    ),
    (
        "Fx/More.cs",
        concat!(
            "namespace Fx;\n\npublic class Dual(IStore store)\n{\n",
            "    public Dual() : this(null) { }\n",
            "}\n\npublic class More\n{\n",
            "    public void Register(IServiceCollection services) => services.AddTransient<Dual>();\n",
            "}\n",
        ),
    ),
];

#[test]
fn a_registration_the_container_constructs_from_reaches_every_constructor_of_its_class() {
    let answers = answers(
        REGISTRATIONS,
        &[
            ("find_callees", json!({"name": "Fx.Setup.Register"})),
            ("find_unused", json!({})),
            ("find_callees", json!({"name": "Fx.More.Register"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="Fx.Setup.Register" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Register" qn="Fx.Setup.Register" loc="Fx/Services.cs:24-29" "#,
                    r#"total="5" unexpanded="5" unresolved="3">"#,
                ),
                r#"<ref name="Store" qn="Fx.Store" loc="Fx/Services.cs:5-10" role="consumer" hops="1" at="26"/>"#,
                concat!(
                    r#"<ref name="Store" qn="Fx.Store.Store" loc="Fx/Services.cs:7" role="consumer" "#,
                    r#"confidence="likely" hops="1" at="26"/>"#,
                ),
                concat!(
                    r#"<ref name="Store" qn="Fx.Store.Store" loc="Fx/Services.cs:8" role="consumer" "#,
                    r#"confidence="likely" hops="1" at="26"/>"#,
                ),
                r#"<ref name="Clock" qn="Fx.Clock" loc="Fx/Services.cs:12-15" role="consumer" hops="1" at="27"/>"#,
                r#"<ref name="Clock" qn="Fx.Clock.Clock" loc="Fx/Services.cs:14" role="consumer" hops="1" at="27"/>"#,
                r#"<unresolved name="AddScoped" receiver="IServiceCollection" at="26" miss="undefined"/>"#,
                r#"<unresolved name="AddSingleton" receiver="IServiceCollection" at="27" miss="undefined"/>"#,
                r#"<unresolved name="AddSingleton" receiver="IServiceCollection" at="28" miss="undefined"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<unused total="4" exported="4" live="4">"#,
                r#"<unjudged unobservable="7" dispatched="1"/>"#,
                concat!(
                    r#"<symbol name="Register" qn="Fx.More.Register" kind="method" lang="csharp" loc="Fx/More.cs:10" "#,
                    r#"exported="true"/>"#,
                ),
                concat!(
                    r#"<symbol name="Save" qn="Fx.IStore.Save" kind="method" lang="csharp" loc="Fx/Services.cs:3" "#,
                    r#"exported="true"/>"#,
                ),
                concat!(
                    r#"<symbol name="Cache" qn="Fx.Cache.Cache" kind="method" lang="csharp" loc="Fx/Services.cs:19" "#,
                    r#"exported="true" name_used_elsewhere="true"/>"#,
                ),
                concat!(
                    r#"<symbol name="Register" qn="Fx.Setup.Register" kind="method" lang="csharp" "#,
                    r#"loc="Fx/Services.cs:24-29" exported="true"/>"#,
                ),
                &unsearched_names(3),
                "</unused>",
            ]),
            lines(&[
                r#"<callees of="Fx.More.Register" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Register" qn="Fx.More.Register" loc="Fx/More.cs:10" total="2" "#,
                    r#"unexpanded="2" unresolved="1">"#,
                ),
                r#"<ref name="Dual" qn="Fx.Dual" loc="Fx/More.cs:3-6" role="consumer" hops="1" at="10"/>"#,
                concat!(
                    r#"<ref name="Dual" qn="Fx.Dual.Dual" loc="Fx/More.cs:5" role="consumer" confidence="likely" "#,
                    r#"hops="1" at="10"/>"#,
                ),
                r#"<unresolved name="AddTransient" receiver="IServiceCollection" at="10" miss="undefined"/>"#,
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn a_read_of_a_member_a_receiver_s_class_inherits_from_a_base_in_another_file_of_its_namespace_binds_the_base_s()
 {
    let answers = answers(
        &[
            (
                "Fx/Base3.cs",
                concat!(
                    "namespace Fx;\n",
                    "\n",
                    "public class Base3\n",
                    "{\n",
                    "    public int Count;\n",
                    "    public bool Flag { get; set; }\n",
                    "    public void Run() { }\n",
                    "}\n",
                ),
            ),
            (
                "Fx/Sub3.cs",
                "namespace Fx;\n\npublic class Sub3 : Base3\n{\n}\n",
            ),
            (
                "Fx/User3.cs",
                concat!(
                    "namespace Fx;\n",
                    "\n",
                    "public class User3\n",
                    "{\n",
                    "    public int Check(Sub3 sub)\n",
                    "    {\n",
                    "        sub.Run();\n",
                    "        var f = sub.Flag;\n",
                    "        return sub.Count;\n",
                    "    }\n",
                    "}\n",
                ),
            ),
        ],
        &[
            ("find_references", json!({"name": "Fx.Base3.Count"})),
            ("find_references", json!({"name": "Fx.Base3.Flag"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="Fx.Base3.Count" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Count" qn="Fx.Base3.Count" loc="Fx/Base3.cs:5" kind="field" "#,
                    r#"total="1" files="1" reads="1">"#,
                ),
                r#"<file path="Fx/User3.cs" total="1">"#,
                r#"<ref name="Check" qn="Fx.User3.Check" lines="5-10" role="consumer" site="read" at="9"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="Fx.Base3.Flag" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Flag" qn="Fx.Base3.Flag" loc="Fx/Base3.cs:6" kind="field" "#,
                    r#"total="1" files="1" reads="1">"#,
                ),
                r#"<file path="Fx/User3.cs" total="1">"#,
                r#"<ref name="Check" qn="Fx.User3.Check" lines="5-10" role="consumer" site="read" at="8"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ]
    );
}

#[test]
fn a_call_on_a_local_set_to_this_or_on_a_name_a_type_test_narrows_reaches_only_that_class() {
    let answers = answers(
        &[
            (
                "P/IInfo.cs",
                "namespace P;\npublic interface IInfo { bool Has(); int Line { get; } }\n",
            ),
            (
                "P/Token.cs",
                "namespace P;\npublic class Token : IInfo { public bool Has() => false; public int Line => 0; }\n",
            ),
            (
                "P/Reader.cs",
                concat!(
                    "namespace P;\n",
                    "public class Reader : IInfo\n",
                    "{\n",
                    "    public bool Has() => true;\n",
                    "    public void Raise() { IInfo info = this; info.Has(); _ = info.Line; }\n",
                    "    int IInfo.Line => 1;\n",
                    "}\n",
                ),
            ),
            (
                "P/Check.cs",
                "namespace P;\npublic class Check { public bool Run(IInfo info) => info is Token && info.Has(); }\n",
            ),
        ],
        &[
            ("find_callees", json!({"name": "P.Reader.Raise"})),
            ("find_callees", json!({"name": "P.Check.Run"})),
            ("find_references", json!({"name": "P.IInfo.Line"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="P.Reader.Raise" total="1">"#,
                r#"<match lang="csharp" of="Raise" qn="P.Reader.Raise" loc="P/Reader.cs:5" total="3" unexpanded="3">"#,
                r#"<ref name="Has" qn="P.Reader.Has" loc="P/Reader.cs:4" role="consumer" hops="1" at="5"/>"#,
                concat!(
                    r#"<ref name="Line" qn="P.Reader.Line" loc="P/Reader.cs:6" role="consumer" "#,
                    r#"through="P.IInfo.Line" hops="1" at="5"/>"#,
                ),
                concat!(
                    r#"<ref name="Line" qn="P.Token.Line" loc="P/Token.cs:2" role="consumer" "#,
                    r#"through="P.IInfo.Line" hops="1" at="5"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="P.Check.Run" total="1">"#,
                r#"<match lang="csharp" of="Run" qn="P.Check.Run" loc="P/Check.cs:2" total="1" unexpanded="1">"#,
                r#"<ref name="Has" qn="P.Token.Has" loc="P/Token.cs:2" role="consumer" hops="1" at="2"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<references of="P.IInfo.Line" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Line" qn="P.IInfo.Line" loc="P/IInfo.cs:2" "#,
                    r#"kind="field" total="1" files="1" reads="1">"#,
                ),
                r#"<file path="P/Reader.cs" total="1">"#,
                r#"<ref name="Raise" qn="P.Reader.Raise" lines="5" role="consumer" site="read" at="5"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ],
        "a read of the local's property keeps the type the local declares, so it reaches each implementation of it"
    );
}

const HIDING: &[(&str, &str)] = &[(
    "Fx/Hide.cs",
    concat!(
        "namespace Fx;\n",
        "\n",
        "public interface IRun\n",
        "{\n",
        "    void Go();\n",
        "}\n",
        "\n",
        "public class Base\n",
        "{\n",
        "    public static void Plain() { }\n",
        "\n",
        "    public static void Quiet() { }\n",
        "\n",
        "    public void Shadowed() { }\n",
        "\n",
        "    public virtual void Fresh() { }\n",
        "\n",
        "    public virtual void Run() { }\n",
        "\n",
        "    public void Go() { }\n",
        "}\n",
        "\n",
        "public class Derived : Base, IRun\n",
        "{\n",
        "    public static void Plain() { }\n",
        "\n",
        "    public new static void Quiet() { }\n",
        "\n",
        "    public new void Shadowed() { }\n",
        "\n",
        "    public new virtual void Fresh() { }\n",
        "\n",
        "    public override void Run() { }\n",
        "\n",
        "    public new void Go() { }\n",
        "}\n",
        "\n",
        "public class Use\n",
        "{\n",
        "    public void StaticCall() { Base.Plain(); Base.Quiet(); }\n",
        "\n",
        "    public void InstanceNew(Base b) { b.Shadowed(); }\n",
        "\n",
        "    public void NewVirtual(Base b) { b.Fresh(); }\n",
        "\n",
        "    public void Overridden(Base b) { b.Run(); }\n",
        "\n",
        "    public void Implemented(IRun r) { r.Go(); }\n",
        "}\n",
    ),
)];

#[test]
fn a_call_on_a_base_reaches_only_the_overrides_and_an_interface_call_every_implementation() {
    let answers = answers(
        HIDING,
        &[
            ("find_callees", json!({"name": "Fx.Use.StaticCall"})),
            ("find_callees", json!({"name": "Fx.Use.InstanceNew"})),
            ("find_callees", json!({"name": "Fx.Use.NewVirtual"})),
            ("find_callees", json!({"name": "Fx.Use.Overridden"})),
            ("find_callees", json!({"name": "Fx.Use.Implemented"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="Fx.Use.StaticCall" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="StaticCall" qn="Fx.Use.StaticCall" loc="Fx/Hide.cs:40" total="2" "#,
                    r#"unexpanded="2">"#,
                ),
                r#"<ref name="Plain" qn="Fx.Base.Plain" loc="Fx/Hide.cs:10" role="consumer" hops="1" at="40"/>"#,
                r#"<ref name="Quiet" qn="Fx.Base.Quiet" loc="Fx/Hide.cs:12" role="consumer" hops="1" at="40"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Fx.Use.InstanceNew" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="InstanceNew" qn="Fx.Use.InstanceNew" loc="Fx/Hide.cs:42" total="1" "#,
                    r#"unexpanded="1">"#,
                ),
                concat!(
                    r#"<ref name="Shadowed" qn="Fx.Base.Shadowed" loc="Fx/Hide.cs:14" role="consumer" hops="1" "#,
                    r#"at="42"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Fx.Use.NewVirtual" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="NewVirtual" qn="Fx.Use.NewVirtual" loc="Fx/Hide.cs:44" total="1" "#,
                    r#"unexpanded="1">"#,
                ),
                r#"<ref name="Fresh" qn="Fx.Base.Fresh" loc="Fx/Hide.cs:16" role="consumer" hops="1" at="44"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Fx.Use.Overridden" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Overridden" qn="Fx.Use.Overridden" loc="Fx/Hide.cs:46" total="2" "#,
                    r#"unexpanded="2">"#,
                ),
                r#"<ref name="Run" qn="Fx.Base.Run" loc="Fx/Hide.cs:18" role="consumer" hops="1" at="46"/>"#,
                concat!(
                    r#"<ref name="Run" qn="Fx.Derived.Run" loc="Fx/Hide.cs:33" role="consumer" "#,
                    r#"through="Fx.Base.Run" hops="1" at="46"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Fx.Use.Implemented" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Implemented" qn="Fx.Use.Implemented" loc="Fx/Hide.cs:48" total="2" "#,
                    r#"unexpanded="2">"#,
                ),
                r#"<ref name="Go" qn="Fx.IRun.Go" loc="Fx/Hide.cs:5" role="consumer" hops="1" at="48"/>"#,
                concat!(
                    r#"<ref name="Go" qn="Fx.Derived.Go" loc="Fx/Hide.cs:35" role="consumer" through="Fx.IRun.Go" "#,
                    r#"hops="1" at="48"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn a_call_on_a_value_of_a_sub_interface_reaches_no_method_a_class_hides_where_it_maps_the_interface()
 {
    let answers = answers(
        &[
            (
                "P/I.cs",
                "namespace P;\npublic interface I { void M(string s); }\n",
            ),
            ("P/J.cs", "namespace P;\npublic interface J : I { }\n"),
            (
                "P/Base.cs",
                "namespace P;\npublic class Base : I { public void M(string s) { } }\n",
            ),
            (
                "P/Sub.cs",
                "namespace P;\npublic class Sub : Base, J { public new void M(string s) { } }\n",
            ),
            (
                "P/A.cs",
                "namespace P;\npublic class A { void F(J j) { j.M(\"x\"); } }\n",
            ),
        ],
        &[
            ("find_callers", json!({"name": "P.Base.M"})),
            ("find_callers", json!({"name": "P.Sub.M"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="P.Base.M" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="M" qn="P.Base.M" loc="P/Base.cs:2" total="0">"#,
                    "no callers - entry point, dead code, or dynamic dispatch</match>",
                ),
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="P.Sub.M" total="1">"#,
                r#"<match lang="csharp" of="M" qn="P.Sub.M" loc="P/Sub.cs:2" total="1" consumers="1">"#,
                r#"<ref name="F" qn="P.A.F" loc="P/A.cs:2" role="consumer" through="P.I.M" hops="1" at="2"/>"#,
                "</match>",
                "</callers>",
            ]),
        ]
    );
}

#[test]
fn a_read_through_a_base_another_directory_of_the_namespace_declares_binds_the_base_s_member() {
    let answers = answers(
        &[
            ("Fx.csproj", "<Project />\n"),
            (
                "Model/Base.cs",
                "namespace Fx;\n\npublic class Base\n{\n    public int Count;\n}\n",
            ),
            (
                "Model/Near.cs",
                concat!(
                    "namespace Fx;\n\npublic class Near : Base\n{\n}\n\npublic class NearUse\n{\n",
                    "    public int Read(Near near) { return near.Count; }\n}\n",
                ),
            ),
            (
                "App/Far.cs",
                concat!(
                    "namespace Fx;\n\npublic class Far : Base\n{\n}\n\npublic class FarUse\n{\n",
                    "    public int Read(Far far) { return far.Count; }\n}\n",
                ),
            ),
        ],
        &[("find_references", json!({"name": "Fx.Base.Count"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<references of="Fx.Base.Count" total="1">"#,
            concat!(
                r#"<match lang="csharp" of="Count" qn="Fx.Base.Count" loc="Model/Base.cs:5" kind="field" "#,
                r#"total="2" files="2" reads="2">"#,
            ),
            r#"<file path="App/Far.cs" total="1">"#,
            r#"<ref name="Read" qn="Fx.FarUse.Read" lines="9" role="consumer" site="read" at="9"/>"#,
            "</file>",
            r#"<file path="Model/Near.cs" total="1">"#,
            r#"<ref name="Read" qn="Fx.NearUse.Read" lines="9" role="consumer" site="read" at="9"/>"#,
            "</file>",
            "</match>",
            "</references>",
        ])],
        "a namespace holds the types of every directory that declares it"
    );
}

#[test]
fn a_read_through_a_base_binds_the_innermost_enclosing_namespace_s_type_and_no_sibling_namespace_s()
{
    let root = |namespace: &str| {
        format!(
            "namespace {namespace};\n\npublic class Root\n{{\n    public bool Flag {{ get; set; }}\n}}\n"
        )
    };
    let episode = concat!(
        "namespace Fx.Entities.Tv;\n\npublic class Episode : Root\n{\n}\n\npublic class Use\n{\n",
        "    public bool Read(Episode episode) { return episode.Flag; }\n}\n",
    );
    let (outer, inner, sibling) = (root("Fx"), root("Fx.Entities"), root("Fx.Entities.Movies"));
    let answers = answers(
        &[
            ("Fx.csproj", "<Project />\n"),
            ("Root.cs", &outer),
            ("Entities/Root.cs", &inner),
            ("Entities/Movies/Root.cs", &sibling),
            ("Entities/Tv/Episode.cs", episode),
        ],
        &[
            "Fx.Entities.Root.Flag",
            "Fx.Root.Flag",
            "Fx.Entities.Movies.Root.Flag",
        ]
        .map(|name| ("find_references", json!({ "name": name }))),
    );
    let unread = |name: &str, path: &str| {
        lines(&[
            &format!(r#"<references of="{name}" total="1">"#),
            &format!(
                "{}{}{}",
                format_args!(
                    r#"<match lang="csharp" of="Flag" qn="{name}" loc="{path}:5" kind="field" total="0">"#
                ),
                "no recorded site - resolved calls can omit dynamic or unresolved ones, and uses other than calls \
                 are recorded only where the graph records them, so this does not show that nothing uses the symbol",
                "</match>",
            ),
            "</references>",
        ])
    };

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="Fx.Entities.Root.Flag" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Flag" qn="Fx.Entities.Root.Flag" loc="Entities/Root.cs:5" "#,
                    r#"kind="field" total="1" files="1" reads="1">"#,
                ),
                r#"<file path="Entities/Tv/Episode.cs" total="1">"#,
                r#"<ref name="Read" qn="Fx.Entities.Tv.Use.Read" lines="9" role="consumer" site="read" at="9"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            unread("Fx.Root.Flag", "Root.cs"),
            unread("Fx.Entities.Movies.Root.Flag", "Entities/Movies/Root.cs"),
        ],
        "the innermost enclosing namespace that holds the type is the one read, and a sibling namespace is no \
         enclosing one"
    );
}

#[test]
fn a_read_through_a_base_two_files_of_the_namespace_declare_binds_the_one_in_its_directory() {
    let answers = answers(
        &[
            ("Fx.csproj", "<Project />\n"),
            (
                "Model/Base.cs",
                "namespace Fx;\n\npublic class Base\n{\n    public int Count;\n}\n",
            ),
            (
                "Copy/Base.cs",
                "namespace Fx;\n\npublic class Base\n{\n    public int Count;\n}\n",
            ),
            (
                "Model/Near.cs",
                concat!(
                    "namespace Fx;\n\npublic class Near : Base\n{\n}\n\npublic class NearUse\n{\n",
                    "    public int Read(Near near) { return near.Count; }\n}\n",
                ),
            ),
        ],
        &[("find_references", json!({"name": "Fx.Base.Count"}))],
    );
    assert_eq!(
        answers,
        [lines(&[
            r#"<references of="Fx.Base.Count" total="1">"#,
            concat!(
                r#"<match lang="csharp" of="Count" qn="Fx.Base.Count" loc="Model/Base.cs:5" kind="field" "#,
                r#"total="1" files="1" reads="1" passed_over="1">"#,
            ),
            r#"<file path="Model/Near.cs" total="1">"#,
            r#"<ref name="Read" qn="Fx.NearUse.Read" lines="9" role="consumer" site="read" at="9"/>"#,
            "</file>",
            r#"<candidate name="Count" qn="Fx.Base.Count" kind="field" loc="Copy/Base.cs:5" sites="0"/>"#,
            "</match>",
            "</references>",
        ]),],
        "of two types of one qualified name, the one in a directory the file dot-imports"
    );
}

/// The members `Count` that `App/Far.cs`, whose source is `far`, reads, each of a class `Base` declared in a file of
/// its own in a directory and a namespace that `declaring` names, with the lines that read it.
fn bases_read_in_far(declaring: &[(&str, &str)], far: &str) -> Vec<(String, String)> {
    let bases: Vec<(String, String)> = declaring
        .iter()
        .map(|(directory, namespace)| {
            let class = "public class Base\n{\n    public int Count;\n}\n";
            let source = match *namespace {
                "" => class.to_owned(),
                _ => format!("namespace {namespace};\n\n{class}"),
            };
            (format!("{directory}/Base.cs"), source)
        })
        .collect();
    let mut files = vec![("Fx.csproj", "<Project />\n"), ("App/Far.cs", far)];
    files.extend(
        bases
            .iter()
            .map(|(path, source)| (path.as_str(), source.as_str())),
    );
    let names: Vec<String> = declaring
        .iter()
        .map(|(_, namespace)| format!("{namespace}.Base.Count"))
        .map(|name| name.trim_start_matches('.').to_owned())
        .collect();
    let calls: Vec<(&str, Value)> = names
        .iter()
        .map(|name| ("find_references", json!({ "name": name })))
        .collect();
    let lines_read = |answer: &str| {
        let read: Vec<&str> = (answer.split(r#" at=""#).skip(1))
            .filter_map(|rest| rest.split('"').next())
            .collect();
        read.join(" ")
    };
    let read = answers(&files, &calls);
    (names.into_iter())
        .zip(read.iter().map(|answer| lines_read(answer)))
        .filter(|(_, lines)| !lines.is_empty())
        .collect()
}

fn read_at(member: &str, lines: &str) -> Vec<(String, String)> {
    vec![(member.to_owned(), lines.to_owned())]
}

#[test]
fn a_read_on_a_value_of_a_qualified_or_aliased_type_binds_that_type_and_no_namesake_of_its_own_namespace()
 {
    let bases = [("Model", "Fx.Model"), ("App", "Fx.App")];
    let qualified = concat!(
        "namespace Fx.App;\n\npublic class FarUse\n{\n",
        "    public int Qualified(Fx.Model.Base held) { return held.Count; }\n",
        "    public int Partly(Model.Base held) { return held.Count; }\n}\n",
    );
    let aliased = concat!(
        "using Held = Fx.Model.Base;\n\nnamespace Fx.App;\n\npublic class FarUse\n{\n",
        "    public int Aliased(Held held) { return held.Count; }\n}\n",
    );

    assert_eq!(
        bases_read_in_far(&bases, qualified),
        read_at("Fx.Model.Base.Count", "5 6")
    );
    assert_eq!(
        bases_read_in_far(&bases, aliased),
        read_at("Fx.Model.Base.Count", "7")
    );
}

#[test]
fn a_read_binds_the_type_of_an_enclosing_namespace_before_one_the_compilation_unit_s_using_imports()
{
    let far = concat!(
        "using Fx.Model;\n\nnamespace Fx.App;\n\npublic class Far : Base\n{\n}\n\npublic class FarUse\n{\n",
        "    public int Inherited(Far far) { return far.Count; }\n",
        "    public int Declared(Base held) { return held.Count; }\n}\n",
    );
    let model = ("Model", "Fx.Model");

    assert_eq!(
        bases_read_in_far(&[model, ("App", "Fx.App")], far),
        read_at("Fx.App.Base.Count", "11 12"),
        "the use's own namespace"
    );
    assert_eq!(
        bases_read_in_far(&[model, ("Root", "Fx")], far),
        read_at("Fx.Base.Count", "11 12"),
        "a namespace enclosing the use's"
    );
    assert_eq!(
        bases_read_in_far(&[model, ("Global", "")], far),
        read_at("Base.Count", "11 12"),
        "the global namespace"
    );
    assert_eq!(
        bases_read_in_far(&[model, ("Other", "Fx.Other")], far),
        read_at("Fx.Model.Base.Count", "11 12"),
        "no namespace around the use holds another"
    );
    assert_eq!(
        bases_read_in_far(&[model, ("Tests", "Fx.App")], far),
        read_at("Fx.Model.Base.Count", "11 12"),
        "test code is built apart, so its type hides none from code outside it"
    );
}

#[test]
fn a_read_binds_the_part_a_using_imports_of_a_partial_type_of_an_enclosing_namespace() {
    let part = |member: &str| {
        format!(
            "namespace Fx.Model;\n\npublic partial class Base\n{{\n    public int {member};\n}}\n"
        )
    };
    let (count, size) = (part("Count"), part("Size"));
    let answers = answers(
        &[
            ("Fx.csproj", "<Project />\n"),
            ("Model/Base.cs", &count),
            ("Model/Base.Size.cs", &size),
            (
                "Model/Deep/Far.cs",
                concat!(
                    "using Fx.Model;\n\nnamespace Fx.Model.Deep;\n\npublic class Far\n{\n",
                    "    public int Read(Base held) { return held.Count; }\n}\n",
                ),
            ),
        ],
        &[("find_references", json!({"name": "Fx.Model.Base.Count"}))],
    );

    assert!(
        answers[0].contains(
            r#"qn="Fx.Model.Deep.Far.Read" lines="7" role="consumer" site="read" at="7"/>"#
        ),
        "{answers:?}"
    );
}

#[test]
fn a_read_binds_the_type_of_its_namespace_that_the_file_of_an_imported_namesake_declares_too() {
    let base = "public class Base\n    {\n        public int Count;\n    }";
    let both =
        format!("namespace Fx.Model\n{{\n    {base}\n}}\n\nnamespace Fx.App\n{{\n    {base}\n}}\n");
    let answers = answers(
        &[
            ("Fx.csproj", "<Project />\n"),
            ("Model/Base.cs", &both),
            (
                "App/Far.cs",
                concat!(
                    "using Fx.Model;\n\nnamespace Fx.App;\n\npublic class Far\n{\n",
                    "    public int Read(Base held) { return held.Count; }\n}\n",
                ),
            ),
        ],
        &[
            ("find_references", json!({"name": "Fx.App.Base.Count"})),
            ("find_references", json!({"name": "Fx.Model.Base.Count"})),
        ],
    );

    let read = r#"qn="Fx.App.Far.Read" lines="7" role="consumer" site="read" at="7"/>"#;
    assert!(answers[0].contains(read), "{answers:?}");
    assert!(!answers[1].contains(read), "{answers:?}");
}

#[test]
fn a_read_binds_a_type_a_using_inside_the_namespace_imports_before_an_enclosing_namespace_s() {
    let far = concat!(
        "namespace Fx.App;\n\nusing Fx.Model;\n\npublic class Far : Base\n{\n}\n\npublic class FarUse\n{\n",
        "    public int Inherited(Far far) { return far.Count; }\n",
        "    public int Declared(Base held) { return held.Count; }\n}\n",
    );
    let (model, root) = (("Model", "Fx.Model"), ("Root", "Fx"));

    assert_eq!(
        bases_read_in_far(&[model, root], far),
        read_at("Fx.Model.Base.Count", "11 12"),
        "the directive counts at the namespace that holds it, before the one enclosing that"
    );
    assert_eq!(
        bases_read_in_far(&[model, root, ("App", "Fx.App")], far),
        read_at("Fx.App.Base.Count", "11 12"),
        "the namespace's own type counts before the directive its declaration holds"
    );
    for outside in [("Early", "Fx.Early"), ("Other", "Fx.Other")] {
        assert_eq!(
            bases_read_in_far(&[outside, model], &format!("using {};\n\n{far}", outside.1)),
            read_at("Fx.Model.Base.Count", "13 14"),
            "the directive counts before the compilation unit's of {outside:?}"
        );
    }
    let tied = far.replace("using Fx.Model;", "using Fx.Model; using Fx.Other;");
    assert_eq!(
        bases_read_in_far(&[("Other", "Fx.Other"), model], &tied),
        [
            read_at("Fx.Other.Base.Count", "11 12"),
            read_at("Fx.Model.Base.Count", "11 12"),
        ]
        .concat(),
        "two directives of one declaration leave the read ambiguous between their types"
    );
}

#[test]
fn a_read_binds_a_type_a_static_using_inside_the_namespace_imports_before_an_enclosing_namespace_s()
{
    let read_in_far = |outer: &str| {
        let answers = answers(
            &[
                ("Fx.csproj", "<Project />\n"),
                ("Model/Outer.cs", outer),
                (
                    "Root/Base.cs",
                    "namespace Fx;\n\npublic class Base\n{\n    public int Count;\n}\n",
                ),
                (
                    "App/Far.cs",
                    concat!(
                        "using Fx.Model;\n\nnamespace Fx.App;\n\nusing static Fx.Model.Outer;\n\n",
                        "public class Far\n{\n",
                        "    public int Read(Base held) { return held.Count; }\n}\n",
                    ),
                ),
            ],
            &[
                (
                    "find_references",
                    json!({"name": "Fx.Model.Outer.Base.Count"}),
                ),
                ("find_references", json!({"name": "Fx.Base.Count"})),
            ],
        );
        let read = r#"qn="Fx.App.Far.Read" lines="9" role="consumer" site="read" at="9"/>"#;
        [answers[0].contains(read), answers[1].contains(read)]
    };
    let nested = concat!(
        "namespace Fx.Model;\n\npublic class Outer\n{\n",
        "    public class Base\n    {\n        public int Count;\n    }\n}\n",
    );
    let beside = concat!(
        "namespace Fx.Model;\n\npublic class Outer\n{\n}\n\n",
        "public class Base\n{\n    public int Count;\n}\n",
    );

    assert_eq!(read_in_far(nested), [true, false]);
    assert_eq!(
        read_in_far(beside),
        [false, true],
        "the directive imports no type beside the one it names"
    );
}

#[test]
fn a_using_of_an_included_file_brings_no_type_nearer() {
    let base = |namespace: &str| format!("namespace {namespace} {{ public class Base {{ }} }}\n");
    let (deep, other) = (base("Fx.Deep"), base("Fx.Other"));
    let answers = answers(
        &[
            ("Fx.csproj", "<Project />\n"),
            ("Deep/Base.cs", &deep),
            ("Other/Base.cs", &other),
            (
                "Mid/Step.cs",
                "using Fx.Deep;\n\nnamespace Fx.Mid { public class Step : Base { } }\n",
            ),
            (
                "App/Use.cs",
                "using Fx.Mid;\n\nnamespace Fx.App { public class Use : Base { } }\n",
            ),
        ],
        &["Fx.Deep.Base", "Fx.Other.Base"]
            .map(|name| ("find_implementations", json!({ "name": name }))),
    );

    assert!(
        answers.iter().all(|answer| answer.contains("Fx.App.Use")),
        "{answers:?}"
    );
    assert!(answers[0].contains("Fx.Mid.Step"), "{}", answers[0]);
    assert!(!answers[1].contains("Fx.Mid.Step"), "{}", answers[1]);
}

#[test]
fn a_bare_read_binds_the_field_of_its_own_class_and_not_of_an_imported_class_of_that_name() {
    let watch = |namespace: &str, using: &str| {
        format!(
            "{using}namespace {namespace};\n\npublic class Watch\n{{\n    private int _count;\n\n    \
             public int Read() {{ return _count; }}\n}}\n"
        )
    };
    let (model, view) = (
        watch("Fx.Model", ""),
        watch("Fx.View", "using Fx.Model;\n\n"),
    );
    let answers = answers(
        &[
            ("Fx.csproj", "<Project />\n"),
            ("Model/Watch.cs", &model),
            ("View/Watch.cs", &view),
        ],
        &["Fx.Model.Watch._count", "Fx.View.Watch._count"]
            .map(|name| ("find_references", json!({ "name": name }))),
    );

    assert!(!answers[0].contains("Fx.View.Watch.Read"), "{answers:?}");
    assert!(answers[1].contains("Fx.View.Watch.Read"), "{answers:?}");
}

#[test]
fn a_bare_name_binds_the_member_that_its_class_declares_or_inherits_and_no_namesake() {
    let members = |class: &str, field: &str| {
        format!(
            "public partial class {class}\n{{\n    {field}\n    public void One(int x) {{ }}\n    \
             public void Two(int x) {{ }}\n    public void Two(string x) {{ }}\n    \
             public void Own() {{ }}\n}}\n"
        )
    };
    let (root, stray) = (
        members("Root", "protected int Children;"),
        members(
            "Stray",
            "public int Children, Depth;\n    public void More() { }\n    public void More(int x) { }",
        ),
    );
    let (root, stray) = (
        format!("namespace Fx.App;\n\n{root}"),
        format!("namespace Fx.Other;\n\n{stray}"),
    );
    let found = names(
        &[
            (
                "App/Leaf.cs",
                concat!(
                    "namespace Fx.App;\n\npublic partial class Leaf : Root\n{\n",
                    "    public void Run() { One(1); Two(1); Own(); }\n",
                    "    public int Read() { return Children; }\n}\n",
                ),
            ),
            (
                "App/Base/Root.More.cs",
                concat!(
                    "namespace Fx.App;\n\npublic partial class Root\n{\n    internal int Depth;\n",
                    "    protected void More() { }\n    protected void More(int x) { }\n}\n",
                ),
            ),
            (
                "App/Leaf.More.cs",
                concat!(
                    "namespace Fx.App;\n\npublic partial class Leaf\n{\n    private void Own() { }\n",
                    "    public void Later() { More(); }\n    public int Deep() { return Depth; }\n}\n",
                ),
            ),
            ("App/Root.cs", &root),
            ("Other/Stray.cs", &stray),
        ],
        &[
            ("find_callers", "Fx.App.Root.One", "Fx.App.Leaf.Run"),
            ("find_callers", "Fx.App.Root.Two", "Fx.App.Leaf.Run"),
            (
                "find_references",
                "Fx.App.Root.Children",
                "Fx.App.Leaf.Read",
            ),
            ("find_callers", "Fx.App.Root.More", "Fx.App.Leaf.Later"),
            ("find_references", "Fx.App.Root.Depth", "Fx.App.Leaf.Deep"),
            ("find_callers", "Fx.App.Leaf.Own", "Fx.App.Leaf.Run"),
            ("find_callers", "Fx.App.Root.Own", "Fx.App.Leaf.Run"),
            ("find_callers", "Fx.Other.Stray.One", "Fx.App.Leaf.Run"),
            ("find_callers", "Fx.Other.Stray.Two", "Fx.App.Leaf.Run"),
            (
                "find_references",
                "Fx.Other.Stray.Children",
                "Fx.App.Leaf.Read",
            ),
        ],
    );

    assert_eq!(
        found,
        [
            true, true, true, true, true, true, false, false, false, false
        ]
    );
}

#[test]
fn a_type_written_where_an_inherited_member_has_its_name_is_the_type() {
    let found = names(
        &[
            ("Fx.csproj", "<Project />\n"),
            (
                "App/Item.cs",
                "namespace Fx.App;\n\npublic class Item { }\n",
            ),
            (
                "App/Holder.cs",
                "namespace Fx.App;\n\npublic class Holder { public Item Item; }\n",
            ),
            (
                "App/Use.cs",
                concat!(
                    "namespace Fx.App;\n\npublic class Use : Holder\n{\n",
                    "    public void Run(Item item) { }\n}\n",
                ),
            ),
        ],
        &[
            ("find_references", "Fx.App.Item", "Fx.App.Use.Run"),
            ("find_references", "Fx.App.Holder.Item", "Fx.App.Use.Run"),
        ],
    );

    assert_eq!(found, [true, false]);
}

#[test]
fn a_using_of_the_file_s_own_directory_keeps_the_types_beside_the_file_in_scope() {
    let answer = answers(
        &[
            ("Fx.csproj", "<Project />\n"),
            (
                "App/Item.cs",
                "namespace Fx.App { public class Item { } }\n",
            ),
            (
                "App/Use.cs",
                concat!(
                    "using Fx.App;\n\nnamespace Fx.App\n{\n",
                    "    public class Use { public void Run(Item item) { } }\n}\n",
                ),
            ),
        ],
        &[("find_references", json!({"name": "Fx.App.Item"}))],
    );

    assert!(answer[0].contains("Fx.App.Use.Run"), "{answer:?}");
}

#[test]
fn a_using_written_relative_to_its_namespace_or_with_global_brings_the_types_it_names_in_scope() {
    let item = |namespace: &str| {
        format!(
            "namespace {namespace} {{ public class Item {{ public int Count; public void Run() {{ }} }} }}\n"
        )
    };
    let (model, other) = (item("Fx.Model"), item("Fx.Other"));
    let uses = |directive: &str| {
        let using = format!(
            "{directive}\n    public class Use\n    {{\n        \
             public int Read(Item item) {{ return item.Count; }}\n        \
             public object Make() {{ return new Item(); }}\n    }}\n}}\n"
        );
        let answers = answers(
            &[
                ("Fx.csproj", "<Project />\n"),
                ("Model/Item.cs", &model),
                ("Other/Item.cs", &other),
                ("App/Use.cs", &using),
            ],
            &[
                ("find_references", json!({"name": "Fx.Model.Item.Count"})),
                ("find_callers", json!({"name": "Fx.Model.Item"})),
                ("find_references", json!({"name": "Fx.Other.Item.Count"})),
                ("find_callers", json!({"name": "Fx.Other.Item"})),
            ],
        );
        let names = ["Fx.App.Use.Read", "Fx.App.Use.Make"];
        let reader = |answer: &String| names.iter().any(|name| answer.contains(name));
        answers.iter().map(reader).collect::<Vec<bool>>()
    };

    for directive in [
        "namespace Fx.App\n{\n    using Model;\n",
        "using global::Fx.Model;\n\nnamespace Fx.App\n{",
    ] {
        assert_eq!(uses(directive), [true, true, false, false], "{directive}");
    }
}

#[test]
fn a_type_nested_in_one_a_static_using_names_relative_to_its_namespace_is_read() {
    let nested = |outer: &str| {
        format!("public static class {outer} {{ public class Slot {{ public int Count; }} }}\n")
    };
    let tools = format!("namespace Fx.Model {{ {} }}\n", nested("Tools"));
    let globals = nested("Globals");
    let read = |class: &str| {
        format!("public class {class} {{ public int Read(Slot slot) {{ return slot.Count; }} }}")
    };
    let inside = format!(
        "namespace Fx.App\n{{\n    using static Model.Tools;\n\n    {}\n}}\n",
        read("Static")
    );
    let outside = format!(
        "using static Globals;\n\nnamespace Fx.App\n{{\n    {}\n}}\n",
        read("Global")
    );
    let answers = answers(
        &[
            ("Fx.csproj", "<Project />\n"),
            ("Model/Tools.cs", &tools),
            ("Globals.cs", &globals),
            ("App/Static.cs", &inside),
            ("App/Global.cs", &outside),
        ],
        &["Fx.Model.Tools.Slot.Count", "Globals.Slot.Count"]
            .map(|name| ("find_references", json!({ "name": name }))),
    );

    assert!(answers[0].contains("Fx.App.Static.Read"), "{answers:?}");
    assert!(answers[1].contains("Fx.App.Global.Read"), "{answers:?}");
}

/// Whether the answer to each of `calls`, a tool and the definition it is asked about, names the definition beside it.
fn names(files: &[(&str, &str)], calls: &[(&str, &str, &str)]) -> Vec<bool> {
    let asked: Vec<(&str, Value)> = (calls.iter())
        .map(|&(tool, name, _)| (tool, json!({ "name": name })))
        .collect();
    let answers = answers(files, &asked);
    (answers.iter().zip(calls))
        .map(|(answer, (_, _, found))| answer.contains(&format!(r#"qn="{found}""#)))
        .collect()
}

#[test]
fn a_base_is_the_type_of_the_innermost_namespace_around_its_class_that_declares_the_name() {
    let settings = |namespace: &str| {
        format!("namespace {namespace} {{ public interface Settings {{ void Apply(); }} }}\n")
    };
    let (one, two) = (settings("Fx.One"), settings("Fx.Two"));
    let files = [
        ("src/Fx.One/Settings.cs", one.as_str()),
        ("src/Fx.Two/Settings.cs", two.as_str()),
        (
            "src/Fx.One/Setup/QueueSettings.cs",
            concat!(
                "namespace Fx.One.Setup\n{\n",
                "    public class QueueSettings : Settings { public void Apply() { } }\n}\n",
            ),
        ),
        (
            "src/Fx.Two/Use.cs",
            concat!(
                "namespace Fx.Two\n{\n    public class Use\n    {\n",
                "        public void Run(Settings settings) { settings.Apply(); }\n    }\n}\n",
            ),
        ),
    ];

    assert_eq!(
        names(
            &files,
            &[
                (
                    "find_implementations",
                    "Fx.One.Settings",
                    "Fx.One.Setup.QueueSettings"
                ),
                (
                    "find_implementations",
                    "Fx.Two.Settings",
                    "Fx.One.Setup.QueueSettings"
                ),
                ("find_callees", "Fx.Two.Use.Run", "Fx.Two.Settings.Apply"),
                (
                    "find_callees",
                    "Fx.Two.Use.Run",
                    "Fx.One.Setup.QueueSettings.Apply"
                ),
            ]
        ),
        [true, false, true, false]
    );
}

#[test]
fn a_base_is_the_type_of_its_own_namespace_before_one_that_a_using_imports() {
    let base = |namespace: &str| {
        format!("namespace {namespace} {{ public class Base {{ public void Run() {{ }} }} }}\n")
    };
    let (model, app) = (base("Fx.Model"), base("Fx.App"));
    let far = concat!(
        "using Fx.Model;\n\nnamespace Fx.App\n{\n    public class Far : Base { }\n\n",
        "    public class FarUse\n    {\n        public void Call(Far far) { far.Run(); }\n    }\n}\n",
    );
    let bound = |files: &[(&str, &str)]| {
        names(
            files,
            &[
                ("find_implementations", "Fx.App.Base", "Fx.App.Far"),
                ("find_callees", "Fx.App.FarUse.Call", "Fx.App.Base.Run"),
                ("find_implementations", "Fx.Model.Base", "Fx.App.Far"),
                ("find_callees", "Fx.App.FarUse.Call", "Fx.Model.Base.Run"),
            ],
        )
    };
    let imported = [
        ("Fx.csproj", "<Project />\n"),
        ("Model/Base.cs", model.as_str()),
        ("App/Far.cs", far),
    ];

    assert_eq!(
        bound(&[&imported[..], &[("App/Base.cs", &app)]].concat()),
        [true, true, false, false]
    );
    assert_eq!(
        bound(&[&imported[..], &[("Tests/Base.cs", &app)]].concat()),
        [false, false, true, true],
        "test code is built apart, so its type hides none from code outside it"
    );
    let inside = far.replace("using Fx.Model;\n\n", "").replace(
        "{\n    public class Far",
        "{\n    using Fx.Model;\n\n    public class Far",
    );
    let outer = base("Fx");
    let nested = [
        ("Fx.csproj", "<Project />\n"),
        ("Model/Base.cs", model.as_str()),
        ("Base.cs", outer.as_str()),
        ("App/Far.cs", inside.as_str()),
    ];
    assert_eq!(
        names(
            &nested,
            &[
                ("find_implementations", "Fx.Base", "Fx.App.Far"),
                ("find_implementations", "Fx.Model.Base", "Fx.App.Far"),
            ]
        ),
        [false, true],
        "a directive inside the namespace comes before the namespace around it"
    );
}

#[test]
fn a_base_that_no_namespace_or_using_brings_is_every_type_of_the_name_as_near() {
    let base = |namespace: &str| {
        format!("namespace {namespace} {{ public class Base {{ public void Run() {{ }} }} }}\n")
    };
    let (one, two) = (base("Fx.One"), base("Fx.Two"));

    assert_eq!(
        names(
            &[
                ("Fx.csproj", "<Project />\n"),
                ("One/Base.cs", &one),
                ("Two/Base.cs", &two),
                (
                    "App/Far.cs",
                    "namespace Fx.App { public class Far : Base { } }\n"
                ),
                (
                    "App/Told.cs",
                    "using Fx.One;\nnamespace Fx.App { public class Told : Base { } }\n"
                ),
            ],
            &[
                ("find_implementations", "Fx.One.Base", "Fx.App.Far"),
                ("find_implementations", "Fx.Two.Base", "Fx.App.Far"),
                ("find_implementations", "Fx.One.Base", "Fx.App.Told"),
                ("find_implementations", "Fx.Two.Base", "Fx.App.Told"),
            ]
        ),
        [true, true, true, false]
    );
}

#[test]
fn a_call_on_base_in_a_part_that_names_no_base_class_binds_the_class_that_another_part_names() {
    let found = names(
        &[
            (
                "App/Root.cs",
                "namespace Fx.App;\n\npublic class Root { public virtual void Run() { } }\n",
            ),
            (
                "App/Runs.cs",
                "namespace Fx.App;\n\npublic interface Runs { void Run(); }\n",
            ),
            (
                "App/Leaf.cs",
                concat!(
                    "namespace Fx.App;\n\npublic partial class Leaf : Root\n{\n",
                    "    public override void Run() { }\n}\n",
                ),
            ),
            (
                "App/Leaf.Bare.cs",
                "namespace Fx.App;\n\npublic partial class Leaf { public void Bare() { base.Run(); } }\n",
            ),
            (
                "App/Leaf.Runs.cs",
                "namespace Fx.App;\n\npublic partial class Leaf : Runs { public void Call() { base.Run(); } }\n",
            ),
            (
                "App/Low.cs",
                "namespace Fx.App;\n\npublic class Low : Leaf { public override void Run() { } }\n",
            ),
        ],
        &[
            ("find_callers", "Fx.App.Root.Run", "Fx.App.Leaf.Bare"),
            ("find_callers", "Fx.App.Root.Run", "Fx.App.Leaf.Call"),
            ("find_callers", "Fx.App.Leaf.Run", "Fx.App.Leaf.Bare"),
            ("find_callers", "Fx.App.Low.Run", "Fx.App.Leaf.Bare"),
            ("find_callers", "Fx.App.Low.Run", "Fx.App.Leaf.Call"),
        ],
    );

    assert_eq!(found, [true, true, false, false, false]);
}

#[test]
fn a_call_on_base_binds_the_class_that_the_namespaces_around_its_class_or_its_qualifier_name() {
    let root = |namespace: &str| {
        format!(
            "namespace {namespace} {{ public class Root {{ public virtual void Run() {{ }} }} }}\n"
        )
    };
    let (outer, core, other) = (root("Fx"), root("Fx.Core"), root("Fx.Other"));
    let leaf = |namespace: &str, base: &str| {
        format!(
            "namespace {namespace}\n{{\n    public class Leaf : {base}\n    {{\n        \
             public override void Run() {{ base.Run(); }}\n    }}\n}}\n"
        )
    };
    let (enclosed, qualified) = (leaf("Fx.App", "Root"), leaf("Fx.Other", "Fx.Core.Root"));
    let files = [
        ("Fx.csproj", "<Project />\n"),
        ("Root.cs", outer.as_str()),
        ("Core/Root.cs", core.as_str()),
        ("Other/Root.cs", other.as_str()),
        ("App/Leaf.cs", enclosed.as_str()),
        ("Other/Leaf.cs", qualified.as_str()),
    ];

    assert_eq!(
        names(
            &files,
            &[
                ("find_callees", "Fx.App.Leaf.Run", "Fx.Root.Run"),
                ("find_callees", "Fx.Other.Leaf.Run", "Fx.Core.Root.Run"),
                ("find_callees", "Fx.Other.Leaf.Run", "Fx.Other.Root.Run"),
            ]
        ),
        [true, true, false]
    );
}

#[test]
fn a_base_nested_beside_its_class_is_the_one_of_the_type_around_it_and_no_other_of_its_file() {
    let source = concat!(
        "namespace Fx;\n\npublic class First\n{\n    public class Base { public int Count; }\n}\n\n",
        "public class Second\n{\n    public class Base { public int Count; }\n",
        "    public class Leaf : Base { }\n    public int Read(Leaf leaf) { return leaf.Count; }\n}\n",
    );

    assert_eq!(
        names(
            &[("Nested.cs", source)],
            &[
                ("find_implementations", "Fx.First.Base", "Fx.Second.Leaf"),
                ("find_implementations", "Fx.Second.Base", "Fx.Second.Leaf"),
                ("find_references", "Fx.First.Base.Count", "Fx.Second.Read"),
                ("find_references", "Fx.Second.Base.Count", "Fx.Second.Read"),
            ]
        ),
        [false, true, false, true]
    );
}

#[test]
fn a_property_whose_accessor_has_a_body_and_no_caller_says_no_read_or_write_binds_it() {
    let answers = answers(
        &[(
            "Limits.cs",
            concat!(
                "namespace Demo;\n\npublic interface IShape { int Area { get; } }\n\n",
                "public class Square\n{\n    public int Area => Compute();\n",
                "    int Compute() { return 4; }\n}\n\n",
                "public class Box\n{\n    int[] items;\n    public int Index { get { return items.Length; } }\n}\n\n",
                "public class User\n{\n    int Read(IShape s, Box b) { return s.Area + b.Index; }\n}\n",
            ),
        )],
        &[
            ("find_callers", json!({"name": "Demo.Square.Area"})),
            ("find_callers", json!({"name": "Demo.IShape.Area"})),
            ("find_callers", json!({"name": "Demo.Box.Index"})),
        ],
    );
    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="Demo.Square.Area" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Area" qn="Demo.Square.Area" loc="Limits.cs:7" total="0">"#,
                    "no callers - no read or write binds it: entry point, dead code, or dynamic dispatch; ",
                    "find_references lists its recorded uses</match>",
                ),
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="Demo.IShape.Area" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Area" qn="Demo.IShape.Area" loc="Limits.cs:3" total="0">"#,
                    "no callers - a field is read and written, not called; find_references lists its reads and ",
                    "writes</match>",
                ),
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="Demo.Box.Index" total="1">"#,
                concat!(
                    r#"<match lang="csharp" of="Index" qn="Demo.Box.Index" loc="Limits.cs:14" total="1" "#,
                    r#"consumers="1">"#,
                ),
                r#"<ref name="Read" qn="Demo.User.Read" loc="Limits.cs:19" role="consumer" hops="1" at="19"/>"#,
                "</match>",
                "</callers>",
            ]),
        ],
        "Square's arrow runs code where IShape's get has no body, and Box's get runs for the read"
    );
}

#[test]
fn a_read_on_a_value_of_no_written_type_binds_its_file_s_field_as_likely_or_as_a_guess_beside_a_namesake()
 {
    let limits = (
        "Limits.cs",
        concat!(
            "namespace Demo;\n\npublic class Square { public int Area; }\n\npublic class Box\n{\n",
            "    public string Name => \"box\";\n",
            "    public string Lambda(List<Square> items) => items.Select(i => i.Name).First();\n",
            "    public string Untyped() => Name;\n",
            "    public string Typed(Box b) => b.Name;\n}\n",
        ),
    );
    let user = (
        "User.cs",
        "namespace Demo;\n\npublic class User { public string Name; }\n",
    );
    let calls = [
        ("find_callees", json!({"name": "Demo.Box.Lambda"})),
        ("find_callees", json!({"name": "Demo.Box.Untyped"})),
        ("find_callees", json!({"name": "Demo.Box.Typed"})),
    ];
    let alone = answers(&[limits], &calls);
    let beside = answers(&[limits, user], &calls);
    let read = |caller: &str, line: &str, unresolved: &str, mark: &str| {
        format!(
            concat!(
                r#"<callees of="Demo.Box.{0}" total="1">"#,
                "\n",
                r#"<match lang="csharp" of="{0}" qn="Demo.Box.{0}" loc="Limits.cs:{1}" total="1" unexpanded="1"{2}"#,
                "\n",
                r#"<ref name="Name" qn="Demo.Box.Name" loc="Limits.cs:7" role="consumer"{3} hops="1" at="{1}"/>"#,
                "\n",
            ),
            caller, line, unresolved, mark
        )
    };
    let lambda = |mark| {
        lines(&[
            &format!(
                "{}{}",
                read("Lambda", "8", r#" unresolved="2">"#, mark),
                concat!(
                    r#"<unresolved name="First" receiver="" at="8" miss="undefined"/>"#,
                    "\n",
                    r#"<unresolved name="Select" receiver="List`1" at="8" miss="undefined"/>"#,
                )
            ),
            "</match>",
            "</callees>",
        ])
    };
    let certain = |caller, line| format!("{}</match>\n</callees>", read(caller, line, ">", ""));
    assert_eq!(
        alone,
        [
            lambda(r#" confidence="likely" in_closure="true""#),
            certain("Untyped", "9"),
            certain("Typed", "10"),
        ]
    );
    assert_eq!(
        beside,
        [
            lambda(r#" confidence="guess" in_closure="true""#),
            certain("Untyped", "9"),
            certain("Typed", "10"),
        ]
    );
}
