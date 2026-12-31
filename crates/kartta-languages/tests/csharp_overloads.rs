//! The overload a C# call binds by the types of its arguments, and the tie it keeps where they do not tell one.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fmt::Write as _;
use std::path::Path;
use std::{fs, time::Duration};

use kartta::{BuildOptions, Engine, Limits, Selector, SymbolKind, confidence};

/// The types that the cases name, declared in a file of their own.
const TYPES: &str = "namespace Fx;
public enum Color { Red, Green }
public interface IShape { }
public class Shape : IShape { public string Name { get; } = \"\"; public Color Color; public int? Rank; }
public class Circle : Shape { }
public struct Size { }
public class Text { public static implicit operator Text(Shape shape) => new Text(); }
public class Label : Text { }
public class Word { public static implicit operator string(Word word) => \"\"; }
public class Node : Outside.INode { }
public class Leaf : Node { }
public class Box<T> { }
public class Crate<T> : Box<T> { }
public class Drawn : Shape { public virtual void M(int a) { } public virtual void M(float? a) { } }
public class Open { public dynamic Any = 1; }
public static class Limits { public const int Small = 1; public const long None = 0; public static int Value = 1; }
";

/// Overloads of a method `M`, the method `Run` that calls it, and the index of the overload that the call binds as
/// settled, or `None` where it keeps the tie.
type Case<'c> = (&'c [&'c str], &'c str, Option<usize>);

/// Asserts what the call of each case binds, each case a class of a file of its own.
fn assert_bound(cases: &[Case<'_>]) {
    assert_bound_below("Shape", cases);
}

/// [`assert_bound`], each class below the type `base`.
fn assert_bound_below(base: &str, cases: &[Case<'_>]) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("Types.cs"), TYPES).expect("the file is written");
    for (at, (overloads, run, _)) in cases.iter().enumerate() {
        let mut source = format!("using System;\nnamespace Fx;\nclass Case{at} : {base} {{\n");
        for overload in *overloads {
            writeln!(source, "{overload}").expect("write to a string");
        }
        write!(source, "{run}\n}}\n").expect("write to a string");
        let path = tree.path().join(format!("Case{at}.cs"));
        fs::write(path, source).expect("the file is written");
    }
    let engine = build(tree.path(), false);
    for (at, (overloads, run, expected)) in cases.iter().enumerate() {
        let bound = bound(&engine, format!("Fx.Case{at}.Run").as_str());
        let settled: Vec<usize> = (bound.iter())
            .filter(|&&(_, tier)| tier > confidence::INCLUDE)
            .map(|&(line, _)| line as usize - 4)
            .collect();
        assert_eq!(bound.len(), 1, "{run} calls one method of {overloads:?}");
        assert_eq!(settled.first(), expected.as_ref(), "{run} of {overloads:?}");
    }
}

fn build(root: &Path, stamps: bool) -> Engine {
    let mut options = BuildOptions::default();
    options.stamps = stamps;
    let languages = kartta_languages::select(["csharp"]).expect("the language is known");
    let outcome = Engine::build(root, &options, languages, None).expect("the tree builds");
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    outcome.engine
}

/// The line and the confidence of each method `M` that the method `caller` calls.
fn bound<'c>(engine: &Engine, caller: impl Into<Selector<'c>>) -> Vec<(u32, u8)> {
    let (_, graph) = engine.graph_of("Types.cs").expect("C# claims the file");
    let callees = graph
        .callees(caller, Limits::new(1))
        .expect("the name is defined");
    (callees.reached.iter())
        .filter(|reached| reached.symbol.name == "M")
        .map(|reached| (reached.symbol.line, reached.confidence))
        .collect()
}

#[test]
fn a_literal_a_typed_value_and_a_creation_select_the_overload_of_their_type() {
    let by_type: &[&str] = &[
        "void M(string s) { }",
        "void M(int x) { }",
        "void M(double x) { }",
        "void M(bool x) { }",
        "void M(char x) { }",
        "void M(Type x) { }",
        "void M(Shape x) { }",
        "void M(int[] x) { }",
        "void M(Color x) { }",
    ];
    assert_bound(&[
        (by_type, "void Run() { M(\"s\"); }", Some(0)),
        (by_type, "void Run(int a) { M(\"s\" + a); }", Some(0)),
        (by_type, "void Run() { M(nameof(Run)); }", Some(0)),
        (by_type, "void Run() { M(1); }", Some(1)),
        (by_type, "void Run() { M(-1); }", Some(1)),
        (by_type, "void Run() { M(1.5); }", Some(2)),
        (by_type, "void Run() { M(double.NaN); }", Some(2)),
        (by_type, "void Run(int a) { M(a == 1); }", Some(3)),
        (by_type, "void Run() { M('c'); }", Some(4)),
        (by_type, "void Run() { M(typeof(Shape)); }", Some(5)),
        (by_type, "void Run() { M(new Shape()); }", Some(6)),
        (by_type, "void Run(object o) { M((Shape)o); }", Some(6)),
        (by_type, "void Run() { M(this); }", Some(6)),
        (by_type, "void Run() { M(new int[2]); }", Some(7)),
        (by_type, "void Run(string s) { M(s); }", Some(0)),
        (by_type, "void Run() { Shape s = Make(); M(s); }", Some(6)),
        (
            by_type,
            "void Run() { var s = new Shape(); M(s); }",
            Some(6),
        ),
        (by_type, "void Run() { var s = \"s\"; M(s); }", Some(0)),
        (by_type, "void Run() { M(size); }\nint size;", Some(1)),
        (by_type, "void Run() { M(this.size); }\nint size;", Some(1)),
    ]);
}

#[test]
fn a_member_of_a_value_and_an_enumeration_s_give_the_type_the_graph_holds_them_with() {
    let overloads: &[&str] = &[
        "void M(Shape x) { }",
        "void M(string x) { }",
        "void M(Color x) { }",
        "void M(int x) { }",
    ];
    assert_bound(&[
        (overloads, "void Run() { M(Color.Red); }", Some(2)),
        (overloads, "void Run(Circle c) { M(c.Name); }", Some(1)),
        (overloads, "void Run(Circle c) { M(c.Color); }", Some(2)),
        (overloads, "void Run() { M(Name); }", Some(1)),
        (overloads, "void Run() { M(DayOfWeek.Friday); }", None),
        (overloads, "void Run(Circle c) { M(c.Rank.Value); }", None),
    ]);
}

#[test]
fn an_argument_of_no_known_type_settles_nothing_where_the_overloads_differ_at_its_place() {
    assert_bound(&[
        (
            &["void M(string s) { }", "void M(int x) { }"],
            "void Run() { M(Make()); }",
            None,
        ),
        (
            &[
                "void M(string s, int x) { }",
                "void M(string s, string x) { }",
            ],
            "void Run() { M(\"s\", Make()); }",
            None,
        ),
        (
            &["void M(int s, int x) { }", "void M(string s, int x) { }"],
            "void Run() { M(\"s\", Make()); }",
            Some(1),
        ),
        (
            &["void M(object a, int b) { }", "void M(string a, int b) { }"],
            "void Run() { M(b: 1, a: \"s\"); }",
            None,
        ),
    ]);
}

#[test]
fn a_conversion_picks_the_nearest_type_and_an_overload_no_argument_converts_to_is_out() {
    assert_bound(&[
        (
            &["void M(object x) { }", "void M(IShape x) { }"],
            "void Run(Circle c) { M(c); }",
            Some(1),
        ),
        (
            &["void M(IShape x) { }", "void M(Shape x) { }"],
            "void Run(Circle c) { M(c); }",
            Some(1),
        ),
        (
            &["void M(Exception x) { }", "void M(object x) { }"],
            "void Run(ArgumentException e) { M(e); }",
            Some(0),
        ),
        (
            &[
                "void M(double x) { }",
                "void M(long x) { }",
                "void M(byte x) { }",
            ],
            "void Run(int a) { M(a); }",
            Some(1),
        ),
        (
            &["void M(string x) { }", "void M(byte x) { }"],
            "void Run() { M(200); }",
            Some(1),
        ),
        (
            &["void M(sbyte x) { }", "void M(byte x) { }"],
            "void Run() { M(200); }",
            Some(1),
        ),
        (
            &["void M(int x) { }", "void M(string x) { }"],
            "void Run() { M(null); }",
            Some(1),
        ),
        (
            &["void M(int x) { }", "void M(int? x) { }"],
            "void Run(int? a) { M(a); }",
            Some(1),
        ),
        (
            &["void M(int? x) { }", "void M(int x) { }"],
            "void Run(int a) { M(a); }",
            Some(1),
        ),
        (
            &["void M(string x) { }", "void M(int x) { }"],
            "void Run(Shape s) { M(s); }",
            None,
        ),
        (
            &["void M(ulong x) { }", "void M(long x) { }"],
            "void Run() { M(1); }",
            Some(1),
        ),
        (
            &[
                "void M(IShape x, Text y) { }",
                "void M(object x, Shape y) { }",
            ],
            "void Run(Shape s) { M(s, s); }",
            None,
        ),
    ]);
}

#[test]
fn a_constant_of_no_known_value_rules_out_no_narrower_type_and_a_variable_does() {
    let narrower: &[&str] = &["void M(long x) { }", "void M(byte x) { }"];
    let other: &[&str] = &[
        "void M(string x) { }",
        "void M(sbyte x) { }",
        "void M(int x) { }",
    ];
    assert_bound(&[
        (narrower, "void Run() { M(1); }", Some(1)),
        (
            narrower,
            "void Run() { M(size); }\nconst int size = 1;",
            None,
        ),
        (narrower, "void Run() { const int n = 1; M(n); }", None),
        (narrower, "void Run() { M(Limits.Small); }", None),
        (narrower, "void Run() { M((int)Color.Red); }", None),
        (narrower, "void Run() { M(-1); }", Some(0)),
        (narrower, "void Run() { M(true ? 2 : 1); }", None),
        (
            &["void M(long x) { }", "void M(sbyte x) { }"],
            "void Run() { M(-1); }",
            Some(1),
        ),
        (
            &["void M(object x) { }", "void M(Color x) { }"],
            "void Run() { M(-1); }",
            Some(0),
        ),
        (
            &["void M(ulong x) { }", "void M(long x) { }"],
            "void Run() { M(int.MaxValue); }",
            None,
        ),
        (narrower, "void Run() { M(size); }\nint size = 1;", Some(0)),
        (narrower, "void Run() { M(Limits.Value); }", Some(0)),
        (narrower, "void Run() { var n = 1; M(n); }", Some(0)),
        (other, "void Run() { M(-1); }", Some(2)),
        (other, "void Run() { M(Limits.Small); }", Some(2)),
        (
            &["void M(double x) { }", "void M(ulong x) { }"],
            "void Run() { M(1L); }",
            None,
        ),
        (
            &["void M(object x) { }", "void M(Color x) { }"],
            "void Run() { M(Limits.Small); }",
            None,
        ),
        (
            &["void M(object x) { }", "void M(Shape x) { }"],
            "void Run() { M(Limits.Small); }",
            Some(0),
        ),
    ]);
}

#[test]
fn a_nullable_value_and_a_null_convert_to_the_classes_above_a_value_type() {
    assert_bound(&[
        (
            &["void M(object x) { }", "void M(ValueType x) { }"],
            "void Run(int? n) { M(n); }",
            Some(1),
        ),
        (
            &["void M(object x) { }", "void M(Enum x) { }"],
            "void Run(Color? c) { M(c); }",
            Some(1),
        ),
        (
            &["void M(int x) { }", "void M(ValueType x) { }"],
            "void Run() { M(null); }",
            Some(1),
        ),
    ]);
}

#[test]
fn a_type_of_two_spellings_is_one_and_a_type_the_rules_do_not_settle_rules_nothing_out() {
    let nullable = &["void M(object x) { }", "void M(int? x) { }"];
    let of_a_class = &["void M<T>(T x) where T : class { }", "void M(object x) { }"];
    let of_a_struct = &[
        "void M<T>(T x) where T : struct { }",
        "void M(object x) { }",
    ];
    let unmanaged = &[
        "void M<T>(T x) where T : unmanaged { }",
        "void M(object x) { }",
    ];
    let of_text = &["void M(object x) { }", "void M(string x) { }"];
    assert_bound(&[
        (nullable, "void Run(Nullable<int> n) { M(n); }", Some(1)),
        (
            &["void M(object x) { }", "void M(System.Nullable<int> x) { }"],
            "void Run(int? n) { M(n); }",
            Some(1),
        ),
        (of_a_class, "void Run(int? n) { M(n); }", Some(1)),
        (of_a_class, "void Run(Outside.Thing t) { M(t); }", None),
        (of_a_class, "void Run(Shape? s) { M(s); }", Some(0)),
        (of_a_struct, "void Run(int? n) { M(n); }", Some(1)),
        (of_a_struct, "void Run(Size s) { M(s); }", Some(0)),
        (unmanaged, "void Run(Size s) { M(s); }", None),
        (unmanaged, "void Run(int n) { M(n); }", Some(0)),
        (unmanaged, "void Run(string s) { M(s); }", Some(1)),
        (of_text, "void Run(Open o) { M(o.Any); }", None),
        (of_text, "dynamic? any; void Run() { M(any); }", None),
        (
            &[
                "void M(object x) { }",
                "void M(params IEnumerable<int> x) { }",
            ],
            "void Run(List<int> n) { M(n); }",
            None,
        ),
        (
            &[
                "void M(params int[] x) { }",
                "void M(params ReadOnlySpan<int> x) { }",
            ],
            "void Run() { M(1, 2); }",
            None,
        ),
        (
            &["void M(object x) { }", "void M(int x) { }"],
            "void Run() { M(-2147483648); }",
            Some(1),
        ),
    ]);
}

#[test]
fn a_method_of_a_keyword_s_type_is_no_value_of_that_type() {
    assert_bound(&[
        (
            &["void M(object x) { }", "void M(Func<string, int> x) { }"],
            "void Run() { M(int.Parse); }",
            None,
        ),
        (
            &["void M(object x) { }", "void M(string x) { }"],
            "void Run() { M(string.Empty); }",
            Some(1),
        ),
    ]);
}

#[test]
fn an_array_converts_to_one_of_its_rank_whose_elements_its_own_convert_to_by_reference() {
    let overloads = &["void M(object x) { }", "void M(object[] x) { }"];
    assert_bound(&[
        (overloads, "void Run() { M(new string[1]); }", Some(1)),
        (overloads, "void Run() { M(new string[1, 2]); }", Some(0)),
        (overloads, "void Run() { M(new int?[1]); }", Some(0)),
        (overloads, "void Run() { M(new int[1][,]); }", Some(1)),
        (
            &["void M(object x) { }", "void M(params int[][,] x) { }"],
            "void Run() { M(new int[1, 2]); }",
            Some(1),
        ),
    ]);
}

#[test]
fn an_argument_that_may_be_a_constant_zero_rules_out_no_enumeration() {
    let overloads = &["void M(object x) { }", "void M(Color x) { }"];
    let zeros = [
        "0",
        "-0",
        "0L",
        "0.0",
        "0m",
        "(byte)0",
        "default(uint)",
        "checked(-0)",
        "true ? 0 : 1",
        "Limits.None",
    ]
    .map(|zero| format!("void Run() {{ M({zero}); }}"));
    let mut cases: Vec<Case<'_>> = (zeros.iter())
        .map(|run| (&overloads[..], run.as_str(), None))
        .collect();
    cases.push((overloads, "void Run() { M(1); }", Some(0)));
    assert_bound(&cases);
}

#[test]
fn an_operator_on_a_type_that_may_declare_it_gives_no_known_type() {
    let size = &["void M(Size x) { }", "void M(string x) { }"];
    let flag = &["void M(string x) { }", "void M(bool x) { }"];
    assert_bound(&[
        (size, "void Run(Size s) { M(-s); }", None),
        (flag, "void Run(Size s) { M(!s); }", None),
        (flag, "void Run(Shape s) { M(!s.Color); }", None),
        (flag, "void Run(Size s) { M(s == s); }", None),
        (flag, "void Run(Size s) { M(s + \"s\"); }", None),
        (flag, "void Run(int n) { M(n * 2 > 1 && n < 9); }", Some(1)),
        (flag, "void Run(bool b) { M(!b); }", Some(1)),
        (
            &["void M(long x) { }", "void M(int x) { }"],
            "void Run(int n) { M(-n); }",
            Some(1),
        ),
    ]);
}

#[test]
fn a_type_s_name_that_stands_for_several_types_settles_no_conversion() {
    let tree = tempfile::tempdir().expect("a temporary directory");
    let source = "namespace Lib { public class Base { } public class Item : Base { } }
namespace App { enum Base { None } class Stream { }
class Item { }
class Near {
static void M(object o) { }
static void M(Lib.Base b) { }
static void Run(Item i) { M(i); }
}
class Same {
static void M(object o) { }
static void M(Lib.Item i) { }
static void Run(Item i) { M(i); }
}
class Apart {
static void M(string s) { }
static void M(object o) { }
static void Run(Item i) { M(i); }
}
class Listed {
static void M(object o) { }
static void M(System.IDisposable d) { }
static void Run(System.IO.Stream s) { M(s); }
}
}
";
    fs::write(tree.path().join("Types.cs"), source).expect("the file is written");
    let engine = build(tree.path(), false);

    assert_eq!(bound(&engine, "App.Near.Run"), [(5, confidence::INCLUDE)]);
    assert_eq!(bound(&engine, "App.Same.Run"), [(10, confidence::INCLUDE)]);
    assert_eq!(
        bound(&engine, "App.Apart.Run"),
        [(16, confidence::SAME_FILE)]
    );
    assert_eq!(
        bound(&engine, "App.Listed.Run"),
        [(20, confidence::INCLUDE)]
    );
}

#[test]
fn an_implicit_operator_counts_in_the_direction_it_converts_alone() {
    assert_bound(&[
        (
            &["void M(string x) { }", "void M(Text x) { }"],
            "void Run(Shape s) { M(s); }",
            Some(1),
        ),
        (
            &["void M(Label x) { }", "void M(object x) { }"],
            "void Run(Shape s) { M(s); }",
            Some(1),
        ),
        (
            &["void M(string x) { }", "void M(object x) { }"],
            "void Run(Word w) { M(w); }",
            None,
        ),
    ]);
}

#[test]
fn a_type_below_one_the_repository_does_not_declare_converts_to_no_type_that_one_cannot_be_below() {
    assert_bound(&[
        (
            &["void M(Shape x) { }", "void M(object x) { }"],
            "void Run(Leaf l) { M(l); }",
            Some(1),
        ),
        (
            &["void M(Shape x) { }", "void M(Leaf x) { }"],
            "void Run() { M(null); }",
            None,
        ),
        (
            &["void M(IDisposable x) { }", "void M(object x) { }"],
            "void Run(Leaf l) { M(l); }",
            None,
        ),
        (
            &["void M(params object[] a) { }", "void M(object a) { }"],
            "void Run(Leaf l) { M(l); }",
            Some(1),
        ),
        (
            &["void M(int x) { }", "void M(Leaf x) { }"],
            "void Run() { M(null); }",
            Some(1),
        ),
    ]);
}

#[test]
fn a_passing_mode_and_an_anonymous_function_s_parameters_rule_an_overload_out() {
    assert_bound(&[
        (
            &["void M(string x) { }", "void M(out string x) { x = \"\"; }"],
            "void Run() { M(out var x); }",
            Some(1),
        ),
        (
            &["void M(ref int x) { }", "void M(ref string x) { }"],
            "void Run(string s) { M(ref s); }",
            Some(1),
        ),
        (
            &["void M(string x) { }", "void M(Action<int> x) { }"],
            "void Run() { M(x => { }); }",
            Some(1),
        ),
        (
            &["void M(Action x) { }", "void M(Action<int> x) { }"],
            "void Run() { M(x => { }); }",
            Some(1),
        ),
        (
            &["void M(Func<int, bool> x) { }", "void M(Action<int> x) { }"],
            "void Run() { M(x => { }); }",
            Some(1),
        ),
        (
            &["void M(Func<int, bool> x) { }", "void M(Action<int> x) { }"],
            "void Run() { M(x => Make(x)); }",
            None,
        ),
    ]);
}

#[test]
fn a_type_parameter_takes_the_type_its_arguments_or_the_call_give_it() {
    let either: &[&str] = &["void M(object a, object b) { }", "void M<T>(T a, T b) { }"];
    assert_bound(&[
        (either, "void Run(string s) { M(\"s\", s); }", Some(1)),
        (either, "void Run(string s) { M(\"s\", 1); }", Some(0)),
        (either, "void Run(object o) { M(\"s\", o); }", Some(0)),
        (either, "void Run() { M(\"s\", Make()); }", None),
        (
            &["void M(object a) { }", "void M<T>(Box<T> a) { }"],
            "void Run(Box<int> b) { M(b); }",
            Some(1),
        ),
        (
            &[
                "void M<T>(T a) where T : IShape { }",
                "void M(object a) { }",
            ],
            "void Run(string s) { M(s); }",
            Some(1),
        ),
        (
            &["object M(string a) { }", "T M<T>(string a) { }"],
            "void Run(string s) { M<int>(s); }",
            Some(1),
        ),
        (
            &["T M<T>(string a) { }", "object M(string a) { }"],
            "void Run(string s) { M(s); }",
            Some(1),
        ),
    ]);
}

#[test]
fn an_overload_that_leaves_no_default_and_takes_its_last_parameter_whole_is_better() {
    assert_bound(&[
        (
            &["void M(string a, int b = 0) { }", "void M(string a) { }"],
            "void Run() { M(Make()); }",
            Some(1),
        ),
        (
            &["void M(params object[] a) { }", "void M(object? a) { }"],
            "void Run(string s) { M(s); }",
            Some(1),
        ),
        (
            &["void M(object a) { }", "void M(params object[] a) { }"],
            "void Run(object[] s) { M(s); }",
            Some(1),
        ),
        (
            &[
                "void M(string a, params int[] b) { }",
                "void M(params object[] a) { }",
            ],
            "void Run() { M(\"s\", 1, 2); }",
            Some(0),
        ),
    ]);
}

/// The line and the confidence of each constructor that the method `caller` reaches, and whether it reaches the class
/// `class` as certain.
fn constructed<'c>(
    engine: &Engine,
    caller: impl Into<Selector<'c>>,
    class: &str,
) -> (Vec<(u32, u8)>, bool) {
    let (_, graph) = engine.graph_of("Types.cs").expect("C# claims the file");
    let callees = (graph.callees(caller, Limits::new(1))).expect("the name is defined");
    let is_the_class = callees.reached.iter().any(|reached| {
        reached.symbol.qualified_name == class && reached.confidence > confidence::INCLUDE
    });
    let constructors = (callees.reached.iter())
        .filter(|reached| reached.symbol.kind == SymbolKind::Method)
        .map(|reached| (reached.symbol.line, reached.confidence))
        .collect();
    (constructors, is_the_class)
}

#[test]
fn a_construction_reaches_the_constructor_that_its_arguments_types_select_and_its_class() {
    let tree = tempfile::tempdir().expect("a temporary directory");
    let source = "namespace Fx;
class Value {
    public Value(int number) : this(\"id\" + number) { }
    public Value(string text) { }
    static Value() { }
}
class Host(string name) {
    public Host(int id) : this(\"id\" + id) { }
}
class Below(string name) : Value(name) { }
class Under : Value {
    public Under(string s) : base(1) { }
}
class App {
    void Text() { new Value(\"a\"); }
    void Number() { new Value(1); }
    void Unknown() { new Value(Make()); }
    void Primary() { new Host(\"a\"); }
    void Declared() { new Host(1); }
    void Negated(Host h) { new Value(-h); }
}
";
    fs::write(tree.path().join("Types.cs"), source).expect("the file is written");
    let engine = build(tree.path(), false);
    let settled = |line| (vec![(line, confidence::SAME_FILE)], true);

    assert_eq!(constructed(&engine, "Fx.App.Text", "Fx.Value"), settled(4));
    assert_eq!(
        constructed(&engine, "Fx.App.Number", "Fx.Value"),
        settled(3)
    );
    assert_eq!(
        constructed(&engine, "Fx.App.Primary", "Fx.Host"),
        (vec![], true)
    );
    assert_eq!(
        constructed(&engine, "Fx.App.Declared", "Fx.Host"),
        settled(8)
    );
    assert_eq!(
        constructed(&engine, "Fx.App.Unknown", "Fx.Value"),
        (
            vec![(3, confidence::INCLUDE), (4, confidence::INCLUDE)],
            true
        )
    );
    assert_eq!(
        constructed(&engine, "Fx.App.Negated", "Fx.Value"),
        constructed(&engine, "Fx.App.Unknown", "Fx.Value")
    );
    assert_eq!(constructed(&engine, "Fx.Below", "Fx.Value"), settled(4));
    let mut number = Selector::new("Fx.Value.Value", None);
    number.line = Some(3);
    let (delegated, _) = constructed(&engine, number, "Fx.Value");
    assert_eq!(delegated, [(4, confidence::SAME_FILE)]);
    let (under, _) = constructed(&engine, "Fx.Under.Under", "Fx.Value");
    assert_eq!(under, [(3, confidence::RECEIVER)]);
}

#[test]
fn an_overload_its_class_declares_is_taken_ahead_of_an_override() {
    assert_bound_below(
        "Drawn",
        &[
            (
                &[
                    "public override void M(int a) { }",
                    "public void M(double a) { }",
                ],
                "void Run() { M(1); }",
                Some(1),
            ),
            (
                &[
                    "public override void M(int a) { }",
                    "public void M(string a) { }",
                ],
                "void Run() { M(1); }",
                Some(0),
            ),
            (
                &[
                    "public override void M(float? a) { }",
                    "public void M(string a) { }",
                ],
                "void Run(int? a) { M(a); }",
                None,
            ),
        ],
    );
}

#[test]
fn an_explicit_implementation_that_calls_its_own_name_binds_the_overload_its_argument_selects() {
    let tree = tempfile::tempdir().expect("a temporary directory");
    let source = "namespace Fx;\ninterface I { int M(int x); }\nclass C : I {\n\
                  int I.M(int x) => M(\"x\");\nint M(int x) => x;\nint M(string s) => 0;\n}\n";
    fs::write(tree.path().join("Types.cs"), source).expect("the file is written");
    let mut explicit = Selector::new("Fx.C.M", None);
    explicit.line = Some(4);

    assert_eq!(
        bound(&build(tree.path(), false), explicit),
        [(6, confidence::SAME_FILE)]
    );
}

#[test]
fn an_extension_overload_is_picked_by_the_value_a_call_is_written_on() {
    let tree = tempfile::tempdir().expect("a temporary directory");
    let source = "namespace Fx;\npublic class Shape { }\npublic class Size { }\n\
                  public static class Extensions {\n\
                  public static void M(this Shape s, int x) { }\n\
                  public static void M(this Size s, int x) { }\n\
                  public static void M(this Size s, string x) { }\n}\n\
                  public class A { public void Run(Size s) { s.M(1); } }\n";
    fs::write(tree.path().join("Types.cs"), source).expect("the file is written");
    let engine = build(tree.path(), false);
    let bound = bound(&engine, "Fx.A.Run");

    assert_eq!(bound.len(), 1);
    assert!(
        matches!(bound[..], [(6, tier)] if tier > confidence::INCLUDE),
        "{bound:?}"
    );
}

#[test]
fn a_refresh_that_changes_a_type_an_argument_converts_by_answers_as_a_build() {
    let declared = "namespace Fx;\npublic class Shape { }\npublic class Circle : Shape { }\n";
    let changed = "namespace Fx;\npublic class Shape { }\npublic class Circle : Exception { }\n";
    let caller = "namespace Fx;\nclass C {\nvoid M(Exception e) { }\nvoid M(Shape s) { }\n\
                  void Run(Circle c) { M(c); }\nvoid Make(Circle c) { new V(c); }\n}\n\
                  class V {\npublic V(Exception e) { }\npublic V(Shape s) { }\n}\n";
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("Types.cs"), declared).expect("the file is written");
    fs::write(tree.path().join("C.cs"), caller).expect("the file is written");
    // constraint: a stamp is trusted only when its file last changed over two seconds before the walk began
    std::thread::sleep(Duration::from_millis(2100));
    let mut engine = build(tree.path(), true);
    assert_eq!(bound(&engine, "Fx.C.Run"), [(4, confidence::SAME_FILE)]);
    let made = constructed(&engine, "Fx.C.Make", "Fx.V");
    assert_eq!(made, (vec![(10, confidence::SAME_FILE)], true));

    fs::write(tree.path().join("Types.cs"), changed).expect("the file is written");
    engine
        .refresh_paths(["Types.cs"], None)
        .expect("the refresh completes");

    let refreshed = bound(&engine, "Fx.C.Run");
    assert_eq!(refreshed, [(3, confidence::SAME_FILE)]);
    let rebuilt = build(tree.path(), false);
    assert_eq!(refreshed, bound(&rebuilt, "Fx.C.Run"));
    let made = constructed(&engine, "Fx.C.Make", "Fx.V");
    assert_eq!(made, (vec![(9, confidence::SAME_FILE)], true));
    assert_eq!(made, constructed(&rebuilt, "Fx.C.Make", "Fx.V"));
}
