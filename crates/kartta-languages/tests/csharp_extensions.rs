//! What a C# call of an extension method binds where the value it is written on is of a type the repository does not
//! declare, a predefined type, an array or a library's class, and where it is written through the extension's own
//! class.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, confidence};
use tempfile::TempDir;

const FILES: &[(&str, &str)] = &[
    (
        "Fx/Strings.cs",
        concat!(
            "namespace Fx;\n",
            "\n",
            "public static class Strings\n",
            "{\n",
            "    public static string Twice(this string s) => s + s;\n",
            "\n",
            "    public static string Len(string s) => s;\n",
            "\n",
            "    public static string Four(string s) => Twice(Twice(s));\n",
            "}\n",
        ),
    ),
    (
        "Fx/Arrays.cs",
        concat!(
            "namespace Fx;\n",
            "\n",
            "public static class Arrays\n",
            "{\n",
            "    public static int Count(this int[] a) => a.Length;\n",
            "}\n",
        ),
    ),
    (
        "Fx/Sync.cs",
        concat!(
            "namespace Fx;\n",
            "\n",
            "public static class Sync\n",
            "{\n",
            "    public static T Run<T>(this Task<T> task) => task.Result;\n",
            "\n",
            "    public static T Run<T>(Func<Task<T>> make) => make().Result;\n",
            "}\n",
        ),
    ),
    (
        "Fx/App/Caller.cs",
        concat!(
            "using Fx;\n",
            "\n",
            "namespace Fx.App;\n",
            "\n",
            "public class Caller\n",
            "{\n",
            "    public int Once(Func<Task<int>> make) => Sync.Run(make);\n",
            "}\n",
        ),
    ),
    (
        "Fx/W.cs",
        concat!(
            "namespace Fx;\n",
            "\n",
            "public class W\n",
            "{\n",
            "    public void Own() { }\n",
            "}\n",
            "\n",
            "public static class WExt\n",
            "{\n",
            "    public static void Ext(this W w) { }\n",
            "\n",
            "    public static void Own(this W w) { }\n",
            "}\n",
        ),
    ),
    (
        "Fx/Text.cs",
        concat!(
            "namespace Fx;\n",
            "\n",
            "public class Text\n",
            "{\n",
            "    public bool StartsWith(string prefix) => true;\n",
            "}\n",
        ),
    ),
    (
        "Fx/U.cs",
        concat!(
            "namespace Fx;\n",
            "\n",
            "public class U\n",
            "{\n",
            "    public void OnValue(string s) { s.Twice(); }\n",
            "\n",
            "    public void OnArray(int[] a) { a.Count(); }\n",
            "\n",
            "    public void ThroughClass(string s) { Strings.Twice(s); }\n",
            "\n",
            "    public void Plain(string s) { Strings.Len(s); }\n",
            "\n",
            "    public void OnRepoType(W w) { w.Ext(); }\n",
            "\n",
            "    public void OnOwnMember(W w) { w.Own(); }\n",
            "\n",
            "    public void OnAnotherType(int n, string s) { n.Twice(); s.StartsWith(\"x\"); }\n",
            "}\n",
        ),
    ),
    (
        "Fx/Logs/LogExtensions.cs",
        concat!(
            "using Microsoft.Extensions.Logging;\n",
            "\n",
            "namespace Fx.Logs;\n",
            "\n",
            "public static class LogExtensions\n",
            "{\n",
            "    public static void Note<T>(this ILogger<T> logger, string text) { }\n",
            "}\n",
        ),
    ),
    (
        "Fx/App/Mailbox.cs",
        concat!(
            "using Fx.Logs;\n",
            "using Microsoft.Extensions.Logging;\n",
            "\n",
            "namespace Fx.App;\n",
            "\n",
            "public class Mailbox\n",
            "{\n",
            "    private readonly ILogger<Mailbox> _logger;\n",
            "\n",
            "    public void OnField() { _logger.Note(\"x\"); }\n",
            "\n",
            "    public void OnParameter(ILogger<Mailbox> log) { log.Note(\"y\"); }\n",
            "\n",
            "    public void OnAnotherType(string s) { s.Note(\"z\"); }\n",
            "}\n",
        ),
    ),
    (
        "Fx/Limits.cs",
        concat!(
            "using System.Collections.Generic;\n",
            "\n",
            "namespace Fx;\n",
            "\n",
            "public static class Seq\n",
            "{\n",
            "    public static int Total(this IEnumerable<int> xs) => 0;\n",
            "\n",
            "    public static string Shout(this String s) => s;\n",
            "\n",
            "    public static T Echo<T>(this T value) => value;\n",
            "\n",
            "    public static int IndexOf(this string s, char c) => 0;\n",
            "\n",
            "    public static bool Empty<T>(this IEnumerable<T> xs) => false;\n",
            "\n",
            "    public static string Trim(this string s, int start, int length) => s;\n",
            "\n",
            "    public static int Pick(this IEnumerable<int> xs) => 0;\n",
            "\n",
            "    public static int Pick(this int[] xs) => 1;\n",
            "\n",
            "    public static bool Contains(this IEnumerable<string> xs, string x, StringComparison c) => false;\n",
            "\n",
            "    public static Exception GetBaseException(this IOException e) => e;\n",
            "}\n",
            "\n",
            "public class L\n",
            "{\n",
            "    public void OnList(List<int> xs) { xs.Total(); }\n",
            "\n",
            "    public void OnArray(int[] xs) { xs.Total(); }\n",
            "\n",
            "    public void OnString(string s) { s.Shout(); }\n",
            "\n",
            "    public void OnAnyValue(TimeSpan span) { span.Echo(); }\n",
            "\n",
            "    public void OnOwnMethod(string s) { s.IndexOf('x'); }\n",
            "\n",
            "    public void ThroughTheType() { Array.Empty<int>(); }\n",
            "\n",
            "    public void OnOtherParameters(string s) { s.Trim(0, 1); }\n",
            "\n",
            "    public void OnTheOwnType(int[] xs) { xs.Pick(); }\n",
            "\n",
            "    public void OnAConvertedType(List<int> ys) { ys.Pick(); }\n",
            "\n",
            "    public void OnAConvertedValue(List<string> xs) { xs.Contains(\"x\", StringComparison.Ordinal); }\n",
            "\n",
            "    public void OnACountItTakes(string s) { s.Contains(\"x\", StringComparison.Ordinal); }\n",
            "\n",
            "    public void OnAnInheritedMethod(FileNotFoundException e) { e.GetBaseException(); }\n",
            "\n",
            "    public void Spelled(IEnumerable<int> xs, String s) { xs.Total(); s.Shout(); }\n",
            "\n",
            "    public void OnANarrowedValue(object o) { if (o is List<int> ys && o.Total() > 0) { } }\n",
            "}\n",
        ),
    ),
];

fn build() -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in FILES {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["csharp"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn callees<'e>(engine: &'e Engine, file: &str, name: &str) -> Vec<(&'e str, u8)> {
    let (_, graph) = engine.graph_of(file).expect("C# claims the file");
    let callees = graph
        .callees(name, Limits::new(1))
        .expect("the name is defined");
    callees
        .reached
        .iter()
        .map(|reached| (reached.symbol.qualified_name, reached.confidence))
        .collect()
}

#[test]
fn an_extension_method_binds_a_call_on_a_value_of_a_predefined_type_or_an_array() {
    let (_tree, engine) = build();

    assert_eq!(
        [
            callees(&engine, "Fx/U.cs", "Fx.U.OnValue"),
            callees(&engine, "Fx/U.cs", "Fx.U.OnArray"),
        ],
        [
            vec![("Fx.Strings.Twice", confidence::PACKAGE)],
            vec![("Fx.Arrays.Count", confidence::PACKAGE)],
        ]
    );
}

#[test]
fn an_extension_method_binds_a_call_through_its_class_and_one_its_class_writes_bare() {
    let (_tree, engine) = build();

    assert_eq!(
        [
            callees(&engine, "Fx/U.cs", "Fx.U.ThroughClass"),
            callees(&engine, "Fx/U.cs", "Fx.U.Plain"),
            callees(&engine, "Fx/Strings.cs", "Fx.Strings.Four"),
        ],
        [
            vec![("Fx.Strings.Twice", confidence::RECEIVER)],
            vec![("Fx.Strings.Len", confidence::RECEIVER)],
            vec![("Fx.Strings.Twice", confidence::SAME_FILE)],
        ]
    );
}

#[test]
fn a_call_through_the_class_binds_a_method_that_extends_no_type_ahead_of_an_extension_overload() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("Fx/App/Caller.cs")
        .expect("C# claims the file");
    let callees = graph
        .callees("Fx.App.Caller.Once", Limits::new(1))
        .expect("the name is defined");
    let bound: Vec<(&str, u32, u8)> = callees
        .reached
        .iter()
        .map(|reached| {
            (
                reached.symbol.qualified_name,
                reached.symbol.line,
                reached.confidence,
            )
        })
        .collect();

    assert_eq!(bound, [("Fx.Sync.Run", 7, confidence::RECEIVER)]);
}

#[test]
fn an_extension_method_binds_a_call_on_a_value_of_a_class_outside_the_repository() {
    let (_tree, engine) = build();

    assert_eq!(
        [
            callees(&engine, "Fx/App/Mailbox.cs", "Fx.App.Mailbox.OnField"),
            callees(&engine, "Fx/App/Mailbox.cs", "Fx.App.Mailbox.OnParameter"),
        ],
        [
            vec![("Fx.Logs.LogExtensions.Note", confidence::INCLUDE)],
            vec![("Fx.Logs.LogExtensions.Note", confidence::INCLUDE)]
        ]
    );
}

#[test]
fn a_call_on_a_value_of_a_type_no_extension_of_its_name_extends_binds_nothing() {
    let (_tree, engine) = build();

    assert_eq!(
        [
            callees(&engine, "Fx/U.cs", "Fx.U.OnAnotherType"),
            callees(&engine, "Fx/App/Mailbox.cs", "Fx.App.Mailbox.OnAnotherType"),
        ],
        [Vec::new(), Vec::new()]
    );
}

#[test]
fn an_extension_method_of_a_repository_class_binds_a_call_on_a_value_of_that_class() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "Fx/U.cs", "Fx.U.OnRepoType"),
        [("Fx.WExt.Ext", confidence::UNIQUE)]
    );
}

#[test]
fn a_method_of_the_value_s_class_binds_a_call_ahead_of_an_extension_method_of_its_name() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "Fx/U.cs", "Fx.U.OnOwnMember"),
        [("Fx.W.Own", confidence::RECEIVER)]
    );
}

#[test]
fn an_extension_method_binds_a_call_on_a_value_of_a_library_type_that_converts_to_its_parameter_s_type()
 {
    let (_tree, engine) = build();

    assert_eq!(
        [
            callees(&engine, "Fx/Limits.cs", "Fx.L.OnList"),
            callees(&engine, "Fx/Limits.cs", "Fx.L.OnArray"),
            callees(&engine, "Fx/Limits.cs", "Fx.L.OnString"),
            callees(&engine, "Fx/Limits.cs", "Fx.L.Spelled"),
        ],
        [
            vec![("Fx.Seq.Total", confidence::SAME_FILE)],
            vec![("Fx.Seq.Total", confidence::SAME_FILE)],
            vec![("Fx.Seq.Shout", confidence::SAME_FILE)],
            vec![
                ("Fx.Seq.Total", confidence::SAME_FILE),
                ("Fx.Seq.Shout", confidence::SAME_FILE)
            ],
        ]
    );
}

#[test]
fn an_extension_method_of_an_unconstrained_type_parameter_binds_a_call_on_a_value_of_any_type() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "Fx/Limits.cs", "Fx.L.OnAnyValue"),
        [("Fx.Seq.Echo", confidence::SAME_FILE)]
    );
}

#[test]
fn a_method_of_the_library_type_that_takes_as_many_arguments_answers_ahead_of_an_extension_of_a_type_it_converts_to()
 {
    let (_tree, engine) = build();

    assert_eq!(
        [
            callees(&engine, "Fx/Limits.cs", "Fx.L.ThroughTheType"),
            callees(&engine, "Fx/Limits.cs", "Fx.L.OnACountItTakes"),
            callees(&engine, "Fx/Limits.cs", "Fx.L.OnAConvertedValue"),
            callees(&engine, "Fx/Limits.cs", "Fx.L.OnAnInheritedMethod"),
        ],
        [
            Vec::new(),
            Vec::new(),
            vec![("Fx.Seq.Contains", confidence::SAME_FILE)],
            Vec::new(),
        ]
    );
}

#[test]
fn an_extension_method_of_the_value_s_own_type_binds_whatever_methods_the_library_type_declares() {
    let (_tree, engine) = build();

    assert_eq!(
        [
            callees(&engine, "Fx/Limits.cs", "Fx.L.OnOwnMethod"),
            callees(&engine, "Fx/Limits.cs", "Fx.L.OnOtherParameters"),
        ],
        [
            vec![("Fx.Seq.IndexOf", confidence::SAME_FILE)],
            vec![("Fx.Seq.Trim", confidence::SAME_FILE)],
        ]
    );
}

#[test]
fn a_call_binds_the_extension_method_of_the_value_s_own_type_ahead_of_one_of_a_type_it_converts_to()
{
    let (_tree, engine) = build();
    let (_, graph) = engine.graph_of("Fx/Limits.cs").expect("C# claims the file");
    let bound = |caller| {
        let callees = graph
            .callees(caller, Limits::new(1))
            .expect("the name is defined");
        callees
            .reached
            .iter()
            .map(|reached| {
                (
                    reached.symbol.qualified_name,
                    reached.symbol.line,
                    reached.confidence,
                )
            })
            .collect::<Vec<_>>()
    };

    assert_eq!(
        [bound("Fx.L.OnTheOwnType"), bound("Fx.L.OnAConvertedType")],
        [
            vec![("Fx.Seq.Pick", 21, confidence::INCLUDE)],
            vec![("Fx.Seq.Pick", 19, confidence::SAME_FILE)],
        ]
    );
}

#[test]
fn a_value_a_type_test_narrows_to_a_library_type_binds_an_extension_of_a_type_it_converts_to() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "Fx/Limits.cs", "Fx.L.OnANarrowedValue"),
        [("Fx.Seq.Total", confidence::SAME_FILE)]
    );
}
