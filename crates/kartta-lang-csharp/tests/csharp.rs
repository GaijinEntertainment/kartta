//! What a C# file extracts to.
#![expect(
    clippy::panic,
    reason = "clippy's allow-panic-in-tests only covers #[cfg(test)] modules, and an integration test crate is built \
              without cfg(test), so a missing symbol fails the test by a panic"
)]

use kartta_lang::{
    Access, Accessor, Extraction, Language, MemoryRepository, RawExtraction, Receiver, Symbol,
    SymbolId, SymbolKind,
};
use kartta_lang_csharp::CSharp;

const SAMPLE: &str = r#"using System;

namespace Fx.App
{
    /// <summary>Greets.</summary>
    public partial class Greeter : Base, ISpeaker
    {
        private readonly string _first = "", _second;
        protected static int Count;
        public string Name { get; set; }
        public event EventHandler Changed;
        public const int Max = 3;

        public Greeter(string first) : base(first) { }
        ~Greeter() { }

        public void Greet(string who, params object[] rest) { }
        private static int Helper(int a, int b = 2) => a + b;
        void Quiet() { int Local(int x) => x; }
        public int this[int i] => i;
        public static Greeter operator +(Greeter a, Greeter b) => a;
        void ISpeaker.Speak() { }

        internal class Inner { public void Run() { } }
    }

    public interface ISpeaker { void Speak(); private void Secret() { } }
    enum Color { Red, Green = 2 }
    public record Point(int X, int Y);
    public record struct Pair(int A, int B);
    public struct Size { public int W; }
    public delegate void Handler(object sender);
    public static class Extensions { public static int Twice(this int x) => x * 2; }
}
"#;

fn extract(source: &str) -> RawExtraction {
    CSharp::new().extract(source.as_bytes())
}

#[test]
fn a_call_inside_a_lambda_is_marked_and_one_in_a_method_body_is_not() {
    let raw = extract(
        r#"class Service
{
    int Direct()
    {
        return Parse("a");
    }

    Func<int> Deferred()
    {
        return () => Parse("b");
    }

    void Handler(List<string> items)
    {
        items.ForEach(item => Parse(item));
        Action once = delegate { Parse("c"); };
        int Local() => Parse("d");
    }

    Func<int> Field = () => Parse("e");

    int Parse(string s) => s.Length;
}
"#,
    );
    let marked: Vec<(&str, &str, u32, bool)> = (raw.calls.iter())
        .filter(|call| matches!(call.callee.as_str(), "Parse" | "ForEach"))
        .map(|call| {
            let site = raw.symbols[call.site_of.0 as usize].name.as_str();
            (site, call.callee.as_str(), call.line, call.in_closure)
        })
        .collect();

    assert_eq!(
        marked,
        [
            ("Direct", "Parse", 5, false),
            ("Deferred", "Parse", 10, true),
            ("Handler", "ForEach", 15, false),
            ("Handler", "Parse", 15, true),
            ("Handler", "Parse", 16, true),
            ("Handler", "Parse", 17, true),
            ("Field", "Parse", 20, true),
        ]
    );
}

#[test]
fn a_use_inside_a_lambda_is_marked_and_one_in_a_method_body_is_not() {
    let raw = extract(
        r"class Service
{
    int count;

    int Direct()
    {
        return count;
    }

    Func<int> Deferred()
    {
        return () => count;
    }

    void Handler()
    {
        Action once = delegate { count = 1; };
        int Local() => count;
        count += 1;
    }
}
",
    );
    let marked: Vec<(&str, u32, bool)> = (raw.uses.iter())
        .filter(|site| site.name == "count")
        .map(|site| {
            let user = raw.symbols[site.site_of.0 as usize].name.as_str();
            (user, site.line, site.in_closure)
        })
        .collect();

    assert_eq!(
        marked,
        [
            ("Direct", 7, false),
            ("Deferred", 12, true),
            ("Handler", 17, true),
            ("Handler", 18, true),
            ("Handler", 19, false),
        ]
    );
}

#[test]
fn a_call_and_a_use_in_an_accessor_s_body_keep_which_accessor_holds_them() {
    let raw = extract(
        r"class Service
{
    int count;

    public int Block
    {
        get { return Load(count); }
        private set { count = value; Save(() => Load(count)); }
    }
    public int Line { get => Load(count); init => Save(count); } = Load(count);
    public int Arrow => Load(count);
    public event Action Changed { add { Save(count); } remove { Save(count); } }
    public int Next() => Load(count);
}
",
    );
    let held = |site: SymbolId, accessor| (raw.symbols[site.0 as usize].name.as_str(), accessor);
    let calls: Vec<_> = (raw.calls.iter())
        .map(|call| (call.callee.as_str(), held(call.site_of, call.accessor)))
        .collect();
    let uses: Vec<_> = (raw.uses.iter())
        .filter(|site| site.name == "count")
        .map(|site| held(site.site_of, site.accessor))
        .collect();
    let (getter, setter) = (Some(Accessor::Getter), Some(Accessor::Setter));

    assert_eq!(
        calls,
        [
            ("Load", ("Block", getter)),
            ("Save", ("Block", setter)),
            ("Load", ("Block", setter)),
            ("Load", ("Line", getter)),
            ("Save", ("Line", setter)),
            ("Load", ("Line", None)),
            ("Load", ("Arrow", getter)),
            ("Save", ("Changed", None)),
            ("Save", ("Changed", None)),
            ("Load", ("Next", None)),
        ],
        "a lambda's call is the accessor's around it, and an initializer and an event's accessors hold none"
    );
    assert_eq!(
        uses,
        [
            ("Block", getter),
            ("Block", setter),
            ("Block", setter),
            ("Line", getter),
            ("Line", setter),
            ("Line", None),
            ("Arrow", getter),
            ("Changed", None),
            ("Changed", None),
            ("Next", None),
        ]
    );
}

fn symbol<'r>(symbols: &'r [Symbol], qualified: &str) -> &'r Symbol {
    symbols
        .iter()
        .find(|symbol| symbol.qualified_name == qualified)
        .unwrap_or_else(|| panic!("no symbol {qualified}"))
}

#[test]
fn every_member_of_a_type_is_qualified_by_the_namespace_and_the_types_around_it() {
    let raw = extract(SAMPLE);
    let names: Vec<(&str, SymbolKind, Option<&str>)> = raw
        .symbols
        .iter()
        .map(|symbol| {
            (
                symbol.qualified_name.as_str(),
                symbol.kind,
                symbol.owner.as_deref(),
            )
        })
        .collect();

    assert_eq!(
        names,
        [
            ("Fx.App.Greeter", SymbolKind::Class, None),
            ("Fx.App.Greeter._first", SymbolKind::Field, Some("Greeter")),
            ("Fx.App.Greeter._second", SymbolKind::Field, Some("Greeter")),
            ("Fx.App.Greeter.Count", SymbolKind::Field, Some("Greeter")),
            ("Fx.App.Greeter.Name", SymbolKind::Field, Some("Greeter")),
            ("Fx.App.Greeter.Changed", SymbolKind::Field, Some("Greeter")),
            ("Fx.App.Greeter.Max", SymbolKind::Field, Some("Greeter")),
            (
                "Fx.App.Greeter.Greeter",
                SymbolKind::Method,
                Some("Greeter")
            ),
            (
                "Fx.App.Greeter.~Greeter",
                SymbolKind::Method,
                Some("Greeter")
            ),
            ("Fx.App.Greeter.Greet", SymbolKind::Method, Some("Greeter")),
            ("Fx.App.Greeter.Helper", SymbolKind::Method, Some("Greeter")),
            ("Fx.App.Greeter.Quiet", SymbolKind::Method, Some("Greeter")),
            ("Fx.App.Greeter.this", SymbolKind::Method, Some("Greeter")),
            (
                "Fx.App.Greeter.operator +",
                SymbolKind::Method,
                Some("Greeter")
            ),
            ("Fx.App.Greeter.Speak", SymbolKind::Method, Some("Greeter")),
            ("Fx.App.Greeter.Inner", SymbolKind::Class, Some("Greeter")),
            (
                "Fx.App.Greeter.Inner.Run",
                SymbolKind::Method,
                Some("Inner")
            ),
            ("Fx.App.ISpeaker", SymbolKind::Interface, None),
            (
                "Fx.App.ISpeaker.Speak",
                SymbolKind::Method,
                Some("ISpeaker")
            ),
            (
                "Fx.App.ISpeaker.Secret",
                SymbolKind::Method,
                Some("ISpeaker")
            ),
            ("Fx.App.Color", SymbolKind::Enum, None),
            ("Fx.App.Color.Red", SymbolKind::EnumVariant, Some("Color")),
            ("Fx.App.Color.Green", SymbolKind::EnumVariant, Some("Color")),
            ("Fx.App.Point", SymbolKind::Class, None),
            ("Fx.App.Point.X", SymbolKind::Field, Some("Point")),
            ("Fx.App.Point.Y", SymbolKind::Field, Some("Point")),
            ("Fx.App.Pair", SymbolKind::Struct, None),
            ("Fx.App.Pair.A", SymbolKind::Field, Some("Pair")),
            ("Fx.App.Pair.B", SymbolKind::Field, Some("Pair")),
            ("Fx.App.Size", SymbolKind::Struct, None),
            ("Fx.App.Size.W", SymbolKind::Field, Some("Size")),
            ("Fx.App.Handler", SymbolKind::Class, None),
            ("Fx.App.Extensions", SymbolKind::Class, None),
            (
                "Fx.App.Extensions.Twice",
                SymbolKind::Method,
                Some("Extensions")
            ),
        ]
    );
    assert_eq!(raw.package.as_deref(), Some("Fx.App"));
}

#[test]
fn a_member_is_exported_where_code_outside_its_assembly_can_name_it() {
    let raw = extract(SAMPLE);
    let exported: Vec<&str> = raw
        .symbols
        .iter()
        .filter(|symbol| symbol.exported)
        .map(|symbol| symbol.qualified_name.as_str())
        .collect();

    assert_eq!(
        exported,
        [
            "Fx.App.Greeter",
            "Fx.App.Greeter.Count",
            "Fx.App.Greeter.Name",
            "Fx.App.Greeter.Changed",
            "Fx.App.Greeter.Max",
            "Fx.App.Greeter.Greeter",
            "Fx.App.Greeter.Greet",
            "Fx.App.Greeter.this",
            "Fx.App.Greeter.operator +",
            "Fx.App.Greeter.Speak",
            "Fx.App.Greeter.Inner.Run",
            "Fx.App.ISpeaker",
            "Fx.App.ISpeaker.Speak",
            "Fx.App.Color.Red",
            "Fx.App.Color.Green",
            "Fx.App.Point",
            "Fx.App.Point.X",
            "Fx.App.Point.Y",
            "Fx.App.Pair",
            "Fx.App.Pair.A",
            "Fx.App.Pair.B",
            "Fx.App.Size",
            "Fx.App.Size.W",
            "Fx.App.Handler",
            "Fx.App.Extensions",
            "Fx.App.Extensions.Twice",
        ]
    );
}

#[test]
fn a_method_counts_the_arguments_its_parameters_take() {
    let raw = extract(SAMPLE);
    let counts = |qualified| {
        let symbol = symbol(&raw.symbols, qualified);
        (symbol.fewest_arguments, symbol.most_arguments)
    };

    assert_eq!(counts("Fx.App.Greeter.Helper"), (1, 2));
    assert_eq!(counts("Fx.App.Greeter.Greet"), (1, u8::MAX));
    assert_eq!(counts("Fx.App.Greeter.Quiet"), (0, 0));
    assert_eq!(counts("Fx.App.Extensions.Twice"), (0, 0));
}

#[test]
fn a_type_counts_the_arguments_its_primary_constructor_takes() {
    let raw = extract(concat!(
        "namespace Fx;\n\n",
        "public class Opt(int a, int b = 0, params int[] rest) { }\n",
        "public class Empty() { }\n",
        "public class Explicit { public Explicit(int x) { } }\n",
        "public record Point(int X, int Y);\n",
        "public delegate void Handler(int x);\n",
    ));
    let counts = |qualified| {
        let symbol = symbol(&raw.symbols, qualified);
        (symbol.fewest_arguments, symbol.most_arguments)
    };

    assert_eq!(counts("Fx.Opt"), (1, u8::MAX));
    assert_eq!(counts("Fx.Empty"), (0, 0));
    assert_eq!(counts("Fx.Explicit"), (0, u8::MAX));
    assert_eq!(counts("Fx.Point"), (2, 2));
    assert_eq!(counts("Fx.Handler"), (0, u8::MAX));
}

#[test]
fn a_call_keeps_the_type_of_each_argument_the_file_states() {
    let raw = extract(
        r#"using Names = System.Collections.Generic.List<string>;
class Service<TItem>
{
    Names names;
    Item Owned { get; }
    void Run(int? count, Fx.Item item, TItem own)
    {
        Take(1, 300L, 0x10u, 1.5f, "s", $"{count}", 'c', true, null);
        Take(count, item, own, names, Owned, Inherited, item.Size, Color.Red);
        Take(new Map<int, Item[]>(), (Item)Make(), typeof(int), nameof(Run), this, new { A = 1 });
        Take(ref count, out Item made, "s" + 1 + 2, 1 > 2, -1, int.MaxValue);
        Take(x => x, (a, b) => { }, async () => { return 1; }, () => Make());
        Take<string, TItem>(Make());
        Take(Make());
        Take(count: 1);
        var local = new Item();
        var text = "s";
        Take(local, text, true ? 1 : 2);
        const int most = 1;
        Take(most, Least, (int)Make(), default(long), -most, int.Parse, string.Empty);
    }
    const int Least = 0;
}
"#,
    );
    let passed: Vec<Option<&str>> = (raw.calls.iter())
        .filter(|call| call.callee == "Take")
        .map(|call| call.argument_types.as_deref())
        .collect();

    assert_eq!(
        passed,
        [
            Some("Int32=127;Int64=?;UInt32=?;Single=?;String;String=$;Char;Boolean;#null"),
            Some(
                "Int32?;Item;$TItem;List`1<String>;Item;Service`1<$TItem>.Inherited;Item.Size;\
                 Color.Red"
            ),
            Some("Map`2<Int32,Item[]>;Item;Type;String;Service`1<$TItem>;new"),
            Some("ref Int32?;out Item;String;Boolean;Int32=-127;Int32=?"),
            Some("#1v;#2s;#0av;#0"),
            Some("String;$TItem|?"),
            None,
            Some(":"),
            Some("Item;String;Int32=?"),
            Some("Int32=?;Int32=?;Int32=?;Int64=?;Int32=-?;?;String"),
        ]
    );
}

#[test]
fn a_method_its_type_overloads_keeps_the_type_of_each_parameter() {
    let raw = extract(
        r"class Service<TItem>
{
    void Take(int count, string name = null) { }
    void Take<T, TKey>(T it, List<TKey> keys, TItem own) where T : class, IItem where TKey : struct { }
    void Take(this Item item, ref int a, out Fx.Item b, in long c, ref readonly byte d) { }
    protected override void Take(params string[] all) { }
    void Take(params IEnumerable<int> all) { }
    void Take(params int[][,] all) { }
    void Take() { }
    void Alone(int count) { }
}
",
    );
    let taken: Vec<Option<&str>> = (raw.symbols.iter())
        .filter(|symbol| symbol.kind == SymbolKind::Method)
        .map(|symbol| symbol.parameter_types.as_deref())
        .collect();

    assert_eq!(
        taken,
        [
            Some("Int32;=String"),
            Some("T:class&IItem;TKey:struct|$T;List`1<$TKey>;$TItem"),
            Some(".Item;ref Int32;out Item;in Int64;in Byte"),
            Some("^*String"),
            Some("*?"),
            Some("*Int32[,]"),
            Some(""),
            None,
        ]
    );
}

#[test]
fn a_constructor_beside_another_keeps_the_type_of_each_parameter_and_a_construction_those_of_its_arguments()
 {
    let raw = extract(
        r#"class Host(string name)
{
    static Host() { }
    public Host(int id) : this("id" + id) { }
}
class Alone(string name) { }
class Below(string name) : Host(name)
{
    void Run() { new Host(1); }
}
class Under : Host
{
    Under(int id) : base(id) { }
}
"#,
    );
    let taken: Vec<(&str, &str)> = (raw.symbols.iter())
        .filter_map(|symbol| Some((&*symbol.qualified_name, symbol.parameter_types.as_deref()?)))
        .collect();
    let passed: Vec<Option<&str>> = (raw.calls.iter())
        .filter(|call| call.callee == "Host")
        .map(|call| call.argument_types.as_deref())
        .collect();

    assert_eq!(taken, [("Host", "String"), ("Host.Host", "Int32")]);
    assert_eq!(
        passed,
        [
            Some("String"),
            Some("String"),
            Some("Int32=127"),
            Some("Int32"),
        ]
    );
}

#[test]
fn a_declaration_keeps_its_text_up_to_its_body_as_its_signature() {
    let raw = extract(SAMPLE);
    let signature = |qualified| symbol(&raw.symbols, qualified).signature.as_deref();

    assert_eq!(
        signature("Fx.App.Greeter"),
        Some("public partial class Greeter : Base, ISpeaker")
    );
    assert_eq!(
        signature("Fx.App.Greeter._second"),
        Some("private readonly string _second")
    );
    assert_eq!(
        signature("Fx.App.Greeter.Name"),
        Some("public string Name { get; set; }")
    );
    assert_eq!(
        signature("Fx.App.Greeter.Helper"),
        Some("private static int Helper(int a, int b = 2)")
    );
    assert_eq!(signature("Fx.App.Point.X"), Some("int X"));
    assert_eq!(
        signature("Fx.App.Handler"),
        Some("public delegate void Handler(object sender)")
    );
}

#[test]
fn a_property_s_signature_lists_its_accessors_with_each_body_cut() {
    let raw = extract(concat!(
        "namespace Fx;\n\n",
        "public class Box\n",
        "{\n",
        "    private int start;\n",
        "    public int Index { get { return start; } private set => start = value; }\n",
        "    public int Mark { get; set { field = value; } }\n",
        "    public int Twice => start * 2;\n",
        "    public abstract int Area { get ; }\n",
        "    public event EventHandler Changed { add { } remove { } }\n",
        "}\n",
    ));
    let signature = |qualified| symbol(&raw.symbols, qualified).signature.as_deref();

    assert_eq!(
        signature("Fx.Box.Index"),
        Some("public int Index { get {…} private set => …; }")
    );
    assert_eq!(
        signature("Fx.Box.Mark"),
        Some("public int Mark { get; set {…} }")
    );
    assert_eq!(signature("Fx.Box.Twice"), Some("public int Twice => …"));
    assert_eq!(
        signature("Fx.Box.Area"),
        Some("public abstract int Area { get; }")
    );
    assert_eq!(
        signature("Fx.Box.Changed"),
        Some("public event EventHandler Changed { add {…} remove {…} }")
    );
}

#[test]
fn a_symbol_spans_its_declaration_from_its_doc_comment_s_next_line() {
    let raw = extract(SAMPLE);
    let greeter = symbol(&raw.symbols, "Fx.App.Greeter");

    assert_eq!((greeter.line, greeter.end_line), (6, 25));
    let lines: Vec<&[u8]> = SAMPLE.lines().map(str::as_bytes).collect();
    assert_eq!(
        CSharp::new()
            .doc_comments()
            .first_line(&lines, greeter.line),
        5
    );
}

#[test]
fn a_file_scoped_namespace_qualifies_every_type_after_it() {
    let raw = extract("namespace Fx.Models;\n\nclass A { void F() {} }\nclass B {}\n");
    let names: Vec<&str> = raw
        .symbols
        .iter()
        .map(|symbol| symbol.qualified_name.as_str())
        .collect();

    assert_eq!(names, ["Fx.Models.A", "Fx.Models.A.F", "Fx.Models.B"]);
    assert_eq!(raw.package.as_deref(), Some("Fx.Models"));
}

#[test]
fn nested_namespaces_join_their_names() {
    let raw = extract("namespace Fx { namespace Models { class A {} } class B {} }\nclass C {}\n");
    let names: Vec<&str> = raw
        .symbols
        .iter()
        .map(|symbol| symbol.qualified_name.as_str())
        .collect();

    assert_eq!(names, ["Fx.Models.A", "Fx.B", "C"]);
    assert_eq!(raw.package.as_deref(), Some("Fx"));
}

fn qualified_names(raw: &RawExtraction) -> Vec<&str> {
    raw.symbols
        .iter()
        .map(|symbol| symbol.qualified_name.as_str())
        .collect()
}

/// Each call of `raw` as the qualified name of the symbol it is made in and the name it calls.
fn calls_by_site(raw: &RawExtraction) -> Vec<(&str, &str)> {
    raw.calls
        .iter()
        .map(|call| {
            let site = usize::try_from(call.site_of.0).map_or("", |at| {
                raw.symbols
                    .get(at)
                    .map_or("", |symbol| symbol.qualified_name.as_str())
            });
            (site, call.callee.as_str())
        })
        .collect()
}

#[test]
fn a_declaration_a_conditional_holds_is_declared_where_the_conditional_stands() {
    let raw = extract(
        "namespace Fx
{
    public class C
    {
#if DEBUG
        public void OnlyDebug() { Plain(); }
#elif TRACE
        int traced;
#else
        public class Inner { }
#endif

        public void Plain() { }
    }

#if NET20
    class Legacy { }
#endif

    enum E
    {
        A,
#if DEBUG
        B
#endif
    }
}
",
    );

    assert_eq!(
        qualified_names(&raw),
        [
            "Fx.C",
            "Fx.C.OnlyDebug",
            "Fx.C.traced",
            "Fx.C.Inner",
            "Fx.C.Plain",
            "Fx.Legacy",
            "Fx.E",
            "Fx.E.A",
            "Fx.E.B",
        ]
    );
    assert_eq!(calls_by_site(&raw), [("Fx.C.OnlyDebug", "Plain")]);
}

#[test]
fn a_type_a_conditional_holds_at_the_top_of_its_file_is_a_symbol() {
    let raw = extract(
        "#if NET20
class Legacy { void Old() { } }
#endif
",
    );

    assert_eq!(qualified_names(&raw), ["Legacy", "Legacy.Old"]);
}

#[test]
fn a_method_head_split_across_branches_keeps_the_members_after_it() {
    let raw = extract(
        "namespace Fx;

public class A
{
    public void Before() { }

#if NET20
    public void M(int x)
#else
    public void M(long x)
#endif
    {
        Before();
    }

    public void After() { Before(); }
}
",
    );

    assert_eq!(
        qualified_names(&raw),
        ["Fx.A", "Fx.A.Before", "Fx.A.M", "Fx.A.M", "Fx.A.After"]
    );
    assert_eq!(
        calls_by_site(&raw),
        [("Fx.A.M", "Before"), ("Fx.A.After", "Before")]
    );
}

#[test]
fn a_conditional_the_grammar_cannot_place_keeps_the_declarations_and_calls_of_the_file() {
    let raw = extract(
        "namespace Fx;

public class G
{
    public string Describe(int kind)
    {
        switch (kind)
        {
            case 1:
#if NET20
            case 2:
#endif
#if NET40
            case 3:
#endif
                return Before();
            default:
                return \"\";
        }
    }

    public string Before() { return \"\"; }

    public void After() { Before(); }
}
",
    );

    assert_eq!(
        qualified_names(&raw),
        ["Fx.G", "Fx.G.Describe", "Fx.G.Before", "Fx.G.After"]
    );
    assert_eq!(
        calls_by_site(&raw),
        [("Fx.G.Describe", "Before"), ("Fx.G.After", "Before")]
    );
    assert_eq!(symbol(&raw.symbols, "Fx.G.After").line, 24);
}

#[test]
fn a_conditional_whose_directive_holds_a_quote_keeps_the_declarations_of_its_first_branch() {
    let raw = extract(
        "namespace Fx;

#if NET20 // \"legacy\"
class Legacy { void Old() { } }
#else // \"current\"
public class C
{
#if DEBUG // \"debug\" builds
    public void OnlyDebug() { }
#endif
}
#endif
",
    );

    assert_eq!(qualified_names(&raw), ["Fx.Legacy", "Fx.Legacy.Old"]);
}

#[test]
fn a_conditional_s_symbols_are_no_uses() {
    let raw = extract(
        "namespace Fx;

public class C
{
    public void Run()
    {
#if NET20
        Old();
#endif
    }
}
",
    );

    assert_eq!(
        raw.uses.iter().filter(|site| site.name == "NET20").count(),
        0
    );
}

#[test]
fn a_file_read_with_its_directives_blanked_keeps_the_banner_of_its_leading_comment() {
    let raw = extract(
        "/*
#if DO NOT EDIT
*/
namespace Fx;

public class G
{
    public int Describe(int kind)
    {
        switch (kind)
        {
            case 1:
#if NET20
            case 2:
#endif
#if NET40
            case 3:
#endif
                return 0;
            default:
                return 1;
        }
    }
}
",
    );

    assert_eq!(qualified_names(&raw), ["Fx.G", "Fx.G.Describe"]);
    assert!(raw.symbols.iter().all(|symbol| symbol.flags.is_generated()));
}

#[test]
fn each_part_of_a_partial_type_is_a_symbol_of_one_qualified_name() {
    let csharp = CSharp::new();
    let first = csharp.extract(b"namespace Fx;\npartial class A { void F() {} }\n");
    let second = csharp.extract(b"namespace Fx;\npartial class A { void G() {} }\n");
    let names = |raw: &RawExtraction| -> Vec<String> {
        raw.symbols
            .iter()
            .map(|symbol| symbol.qualified_name.clone())
            .collect()
    };

    assert_eq!(names(&first), ["Fx.A", "Fx.A.F"]);
    assert_eq!(names(&second), ["Fx.A", "Fx.A.G"]);
}

#[test]
fn a_generated_banner_marks_every_symbol_generated() {
    let generated = extract(
        "// <auto-generated>\n//     Generated by a tool.\n// </auto-generated>\nclass A {}\n",
    );
    let written = extract("class A {}\n// <auto-generated>\n");

    assert!(generated.symbols[0].flags.is_generated());
    assert!(!written.symbols[0].flags.is_generated());
}

#[test]
fn csharp_claims_its_files_in_any_case_and_names_its_family() {
    let csharp = CSharp::new();

    assert!(csharp.claims("src/A.cs"));
    assert!(csharp.claims("SRC/A.CS"));
    assert!(!csharp.claims("src/A.csx"));
    assert!(!csharp.claims("src/A.csproj"));
    assert_eq!((csharp.name(), csharp.family()), ("csharp", "csharp"));
    assert!(csharp.fingerprint().starts_with(b"kartta-lang-csharp "));
}

fn resolve(source: &str, path: &str, files: &[&str]) -> Extraction {
    let csharp = CSharp::new();
    let repository = MemoryRepository::of_paths(files);
    let resolver = csharp.resolver(&repository);
    resolver.resolve(csharp.extract(source.as_bytes()), path, &repository)
}

fn includes(extraction: &Extraction) -> Vec<&str> {
    extraction
        .includes
        .iter()
        .map(|include| include.target.as_str())
        .collect()
}

fn imports(extraction: &Extraction) -> Vec<&str> {
    extraction
        .imports
        .iter()
        .map(|import| import.module.as_str())
        .collect()
}

const USINGS: &str = "using System;
using Fx.Core.Models;
using static Fx.Core.Util.Strings;
using Mailer = Fx.Mail.Sender;
global using Fx.Mail;

namespace Fx.Web.Pages;

class App {}
";

const TREE: &[&str] = &[
    "src/Fx.Web/Pages/App.cs",
    "src/Fx.Web/Pages/Home.cs",
    "src/Fx.Web/Fx.Web.csproj",
    "src/Fx.Core/Fx.Core.csproj",
    "src/Fx.Core/Models/User.cs",
    "src/Fx.Core/Models/Role.cs",
    "src/Fx.Core/Models/notes.txt",
    "src/Fx.Core/Util/Strings.cs",
    "lib/Fx.Mail/Sender.cs",
    "lib/Fx.Mail/Queue.cs",
    "other/Models/User.cs",
];

#[test]
fn a_using_of_a_namespace_or_of_a_type_s_members_keeps_the_namespace_whose_declaration_holds_it() {
    let tree = [
        "Fx/Fx.csproj",
        "Fx/App/Far.cs",
        "Fx/Model/A.cs",
        "Fx/Store/B.cs",
        "Fx/Text/C.cs",
        "Fx/Util/Strings.cs",
    ];
    let extraction = resolve(
        concat!(
            "using Fx.Model;\nusing static Fx.Util.Strings;\n",
            "namespace Fx.App\n{\n    using Fx.Store;\n    using static Fx.Util.Strings;\n    using static Tables;\n",
            "    namespace Inner { using Fx.Text; class A { } }\n}\n",
        ),
        tree[1],
        &tree,
    );
    let held: Vec<[Option<&str>; 3]> = (extraction.bindings.iter())
        .map(|binding| {
            let (alias, target) = (&binding.alias, &binding.target_dir);
            [
                alias.as_deref(),
                target.as_deref(),
                Some(&binding.last_segment),
            ]
        })
        .collect();

    assert_eq!(
        held,
        [
            [".", "Fx/App", ""],
            [".", "Fx/Model", ""],
            [".", "Fx/Store", "Fx.App"],
            ["_", "Fx.Util.Strings", "Fx.App"],
            ["_", "Tables", "Fx.App"],
            [".", "Fx/Text", "Fx.App.Inner"],
        ]
        .map(|binding| binding.map(Some))
    );
}

#[test]
fn a_using_of_a_namespace_includes_the_files_its_project_places_it_in() {
    let extraction = resolve(USINGS, TREE[0], TREE);

    assert_eq!(
        includes(&extraction),
        [
            "src/Fx.Core/Models/User.cs",
            "src/Fx.Core/Models/Role.cs",
            "src/Fx.Core/Util/Strings.cs",
        ]
    );
    assert_eq!(
        imports(&extraction),
        ["System", "Fx.Mail.Sender", "Fx.Mail"]
    );
}

#[test]
fn a_using_inside_a_namespace_names_what_the_innermost_namespace_around_it_holds() {
    let tree = [
        "Fx.csproj",
        "App/Use.cs",
        "App/Near/Item.cs",
        "Near/Item.cs",
        "Model/Item.cs",
        "Model/Tools.cs",
        "Globals.cs",
    ];
    let in_app = |directive: &str| {
        let source = format!("namespace Fx.App\n{{\n    {directive}\n\n    class Use {{ }}\n}}\n");
        let extraction = resolve(&source, "App/Use.cs", &tree);
        let imported: Vec<String> = (extraction.bindings.iter().skip(1))
            .filter_map(|binding| binding.target_dir.clone())
            .collect();
        let included = includes(&extraction).join(" ");
        (included, imports(&extraction).join(" "), imported.join(" "))
    };
    let included =
        |files: &str, imported: &str| (files.to_owned(), String::new(), imported.to_owned());

    assert_eq!(
        in_app("using Model;"),
        included("Model/Item.cs Model/Tools.cs", "Model")
    );
    assert_eq!(
        in_app("using Near;"),
        included("App/Near/Item.cs", "App/Near"),
        "the inner namespace's comes before the outer one's"
    );
    assert_eq!(in_app("using Fx.Near;"), included("Near/Item.cs", "Near"));
    assert_eq!(
        in_app("using static Model.Tools;"),
        included("Model/Tools.cs", "Fx.Model.Tools")
    );
    assert_eq!(in_app("using static Globals;").0, "Globals.cs");
    assert_eq!(
        in_app("using Held = Model.Item;"),
        included("Model/Item.cs", "")
    );
    assert_eq!(
        in_app("using Held = Model;"),
        included("Model/Item.cs Model/Tools.cs", "")
    );
    for package in ["Lib.Model", "static Lib.Tools"] {
        let name = package.trim_start_matches("static ");
        let (included, imports, _) = in_app(&format!("using {package};"));
        assert_eq!((included.as_str(), imports.as_str()), ("", name));
    }
}

#[test]
fn a_using_written_with_global_names_what_the_global_namespace_holds() {
    let tree = [
        "Fx.csproj",
        "App/Use.cs",
        "App/Fx/Model/Item.cs",
        "Model/Item.cs",
        "Model/Tools.cs",
    ];
    let in_app = |directive: &str| {
        let source = format!("namespace Fx.App\n{{\n    using {directive};\n}}\n");
        let extraction = resolve(&source, "App/Use.cs", &tree);
        [
            includes(&extraction).join(" "),
            imports(&extraction).join(" "),
        ]
    };

    assert_eq!(in_app("Fx.Model"), ["App/Fx/Model/Item.cs", ""]);
    assert_eq!(
        in_app("global::Fx.Model"),
        ["Model/Item.cs Model/Tools.cs", ""]
    );
    assert_eq!(
        in_app("static global::Fx.Model.Tools"),
        ["Model/Tools.cs", ""]
    );
    assert_eq!(
        in_app("Held = global::Fx.Model.Item"),
        ["Model/Item.cs", ""]
    );
    assert_eq!(in_app("global::Model"), ["", "global::Model"]);
    assert_eq!(in_app("global::Lib.Net"), ["", "global::Lib.Net"]);
}

#[test]
fn a_base_named_by_an_alias_written_with_global_is_the_type_it_names() {
    let raw =
        extract("using Held = global::Fx.Model.Item;\n\nnamespace Fx;\n\nclass C : Held {}\n");

    assert_eq!(raw.symbols[0].parents, ["Fx.Model.Item"]);
}

#[test]
fn a_using_written_with_the_verbatim_prefix_includes_the_files_of_the_name_without_it() {
    let tree = [
        "Fx/Fx.csproj",
        "Fx/App/C.cs",
        "Fx/event/A.cs",
        "Fx/Util/class.cs",
    ];
    let extraction = resolve(
        "using Fx.@event;\nusing static Fx.Util.@class;\nusing @Lib.Net;\n\nclass C {}\n",
        "Fx/App/C.cs",
        &tree,
    );

    assert_eq!(includes(&extraction), ["Fx/event/A.cs", "Fx/Util/class.cs"]);
    assert_eq!(imports(&extraction), ["Lib.Net"]);
}

#[test]
fn a_using_reaches_a_namespace_under_the_root_the_importing_file_s_own_namespace_leaves() {
    let tree = [
        "lib/Fx/Web/App.cs",
        "lib/Fx/Mail/Sender.cs",
        "lib/Fx/Mail/Queue.cs",
    ];
    let extraction = resolve(
        "using Fx.Mail;\nusing Mailer = Fx.Mail.Sender;\nnamespace Fx.Web { class App {} }\n",
        tree[0],
        &tree,
    );

    assert_eq!(
        includes(&extraction),
        ["lib/Fx/Mail/Sender.cs", "lib/Fx/Mail/Queue.cs"]
    );
}

#[test]
fn a_namespace_s_segments_name_directories_or_dotted_parts_of_one() {
    let tree = [
        "Fx.Web/App.cs",
        "Fx.Core/Fx.Core.csproj",
        "Fx.Core/Data.Sql/Store.cs",
        "Fx.Core/Data/Sql/Pool.cs",
    ];
    let extraction = resolve("using Fx.Core.Data.Sql;\nclass App {}\n", tree[0], &tree);

    assert_eq!(
        includes(&extraction),
        ["Fx.Core/Data.Sql/Store.cs", "Fx.Core/Data/Sql/Pool.cs"]
    );
}

#[test]
fn a_file_in_a_test_project_is_test_code() {
    let flagged = |path: &str| {
        resolve("class A { void F() {} }\n", path, &[path]).symbols[0]
            .flags
            .is_test()
    };

    assert!(flagged("tests/Fx.Api/AppHost.cs"));
    assert!(flagged("src/Fx.Api.Tests/AppHost.cs"));
    assert!(flagged("src/Fx.Api.UnitTests/AppHost.cs"));
    assert!(flagged("src/Fx.Api/AppHostTests.cs"));
    assert!(!flagged("src/Fx.Api/AppHost.cs"));
    assert!(!flagged("src/Fx.Api/Contest.cs"));
}

#[test]
fn a_use_names_its_receiver_s_type_as_qualified_as_written_or_as_a_using_alias_spells_it_and_a_call_by_its_last_name()
 {
    let raw = extract(concat!(
        "using Store = global::Fx.Data.UserStore;\nusing Models = Fx.Models;\nusing Boxes = Fx.Box<int>;\n",
        "using Slot = Fx.Box<int>.Slot<string>;\n",
        "class C\n{\n    private Fx.Data.Log _log;\n",
        "    void Run(Store s, Models.User u, Fx.Box<int> b, Boxes c, User v, Slot t, Boxes.Lid l)\n    {\n",
        "        var x = s.A; x = u.B; x = b.D; x = c.E; x = v.F; x = _log.G; x = Fx.Data.Log.H; x = t.I; x = l.J;\n",
        "        s.Go(); u.Go(); v.Go(); t.Go(); l.Go();\n    }\n}\n",
    ));
    let uses: Vec<(&str, &Receiver)> = (raw.uses.iter())
        .filter(|site| site.access == Access::Read && site.receiver != Receiver::Bare)
        .map(|site| (site.name.as_str(), &site.receiver))
        .collect();
    let calls: Vec<Option<&str>> = (raw.calls.iter())
        .map(|call| call.receiver.as_deref())
        .collect();

    let path = |path: &str| Receiver::Path(path.to_owned());
    assert_eq!(
        uses,
        [
            ("A", &path("Fx.Data.UserStore")),
            ("B", &path("Fx.Models.User")),
            ("D", &path("Fx.Box`1")),
            ("E", &path("Fx.Box`1")),
            ("F", &path("User")),
            ("G", &path("Fx.Data.Log")),
            ("H", &path("Fx.Data.Log")),
            ("I", &path("Fx.Box`1.Slot`1")),
            ("J", &path("Fx.Box`1.Lid")),
        ]
    );
    assert_eq!(
        calls,
        [
            Some("UserStore"),
            Some("User"),
            Some("User"),
            Some("Slot`1<String>"),
            Some("Lid")
        ]
    );
}

const CALLS: &str = r#"using Fx.Models;
using Store = Fx.Data.UserStore;

namespace Fx.App;

public class Service : BaseService, IService
{
    private readonly Store _store;
    private Repository repo;
    private string[] names;
    public Logger Log { get; }
    public Logger Logger { get; }
    private Logger _last;

    public Service(Store store) : base(store) { _store = store; }

    public void Run(User user, int count)
    {
        user.Save();
        _store.Find(count);
        repo.Load();
        Log.Write("x");
        this.Helper();
        base.Run(user, count);
        Helper();
        var made = new Widget(1);
        made.Draw();
        Widget.Create();
        int Local(int x) => x;
        Local(count);
        GetUser().Save();
        user?.Delete();
        inherited.Go();
        count.CompareTo(2);
        names.Clone();
        var n = nameof(Helper);
        count++;
        user.Name = "a";
        Total = count;
        var w = new Widget(1) { Size = 2 };
        var named = user?.Name;
    }

    private void Helper() { }
}
"#;

#[test]
fn a_call_names_its_receiver_s_class_where_the_file_declares_it() {
    let raw = extract(CALLS);
    let calls: Vec<(&str, Option<&str>, u8)> = raw
        .calls
        .iter()
        .map(|call| {
            (
                call.callee.as_str(),
                call.receiver.as_deref(),
                call.arguments,
            )
        })
        .collect();

    assert_eq!(
        calls,
        [
            ("BaseService", Some("base"), 2),
            ("Save", Some("User"), 1),
            ("Find", Some("UserStore"), 2),
            ("Load", Some("Repository"), 1),
            ("Write", Some("Logger"), 2),
            ("Helper", Some("this"), 1),
            ("Run", Some("base"), 3),
            ("Helper", None, 0),
            ("Widget", None, 1),
            ("Draw", Some("Widget"), 1),
            ("Create", Some("Widget"), 1),
            ("Save", Some(""), 1),
            ("GetUser", None, 0),
            ("Delete", Some("User"), 1),
            ("Go", Some("->inherited"), 1),
            ("CompareTo", Some("Int32"), 2),
            ("Clone", Some("Array"), 1),
            ("Widget", None, 1),
        ]
    );
}

#[test]
fn a_field_s_value_type_is_the_class_its_declaration_names() {
    let raw = extract(CALLS);
    let value_types = |qualified| symbol(&raw.symbols, qualified).value_types.clone();

    assert_eq!(value_types("Fx.App.Service._store"), ["UserStore"]);
    assert_eq!(value_types("Fx.App.Service.Log"), ["Logger"]);
    assert_eq!(
        symbol(&raw.symbols, "Fx.App.Service").parents,
        ["BaseService", "IService"]
    );
}

#[test]
fn a_member_read_or_written_and_a_type_named_are_uses() {
    let raw = extract(CALLS);
    assert!(
        !raw.uses.iter().any(|site| site.name == "Logger"),
        "a type named as a property of the class records no use"
    );
    let uses: Vec<(&str, String, Access)> = raw
        .uses
        .iter()
        .filter(|site| site.line >= 16)
        .map(|site| {
            (
                site.name.as_str(),
                format!("{:?}", site.receiver),
                site.access,
            )
        })
        .collect();

    assert_eq!(
        uses,
        [
            ("User", "Bare".to_owned(), Access::Type),
            ("_store", "Bare".to_owned(), Access::Read),
            ("repo", "Bare".to_owned(), Access::Read),
            ("Log", "Bare".to_owned(), Access::Read),
            ("Widget", "Bare".to_owned(), Access::Read),
            ("inherited", "Bare".to_owned(), Access::Read),
            ("names", "Bare".to_owned(), Access::Read),
            ("Helper", "Bare".to_owned(), Access::Read),
            ("Name", "Path(\"User\")".to_owned(), Access::Write),
            ("Total", "Bare".to_owned(), Access::Write),
            ("Size", "Path(\"Widget\")".to_owned(), Access::Write),
            ("Name", "Path(\"User\")".to_owned(), Access::Read),
        ]
    );
}

#[test]
fn an_attribute_names_its_class_through_a_using_alias_and_with_its_suffix() {
    let raw = extract(
        "using Marker = Fx.Meta.TagAttribute;\n\nnamespace Fx;\n\n[Marker]\n[Obsolete]\npublic class C { }\n",
    );
    let classes: Vec<&str> = raw
        .uses
        .iter()
        .filter(|site| site.access == Access::Type)
        .map(|site| site.name.as_str())
        .collect();

    assert_eq!(classes, ["TagAttribute", "ObsoleteAttribute"]);
}

#[test]
fn an_attribute_written_with_the_verbatim_prefix_names_its_class_as_written() {
    let raw = extract(
        "namespace Fx;\n\n[@Note]\n[Fx.@Mark]\n[@Tag<int>]\n[@Fx.Plain]\npublic class C { }\n",
    );
    let classes: Vec<&str> = (raw.uses.iter())
        .filter(|site| site.access == Access::Type)
        .map(|site| site.name.as_str())
        .collect();

    assert_eq!(classes, ["Note", "Mark", "Tag`1", "PlainAttribute"]);
}

#[test]
fn a_definition_is_named_without_the_verbatim_prefix_that_its_signature_keeps() {
    let raw = extract(
        r"namespace Fx.@event;

public class @class
{
    public int @field, plain;
    public int @lock { get; }
    public void @do<@T>(int @in) { }
    public static implicit operator @Key(@class value) => null;
}
public enum @enum { @default }
public record Point(int @new);
",
    );

    assert_eq!(raw.package.as_deref(), Some("Fx.event"));
    assert_eq!(
        qualified_names(&raw),
        [
            "Fx.event.class",
            "Fx.event.class.field",
            "Fx.event.class.plain",
            "Fx.event.class.lock",
            "Fx.event.class.do",
            "Fx.event.class.operator Key",
            "Fx.event.enum",
            "Fx.event.enum.default",
            "Fx.event.Point",
            "Fx.event.Point.new",
        ]
    );
    let signature = |qualified| symbol(&raw.symbols, qualified).signature.as_deref();
    assert_eq!(signature("Fx.event.class"), Some("public class @class"));
    assert_eq!(signature("Fx.event.class.field"), Some("public int @field"));
    assert_eq!(
        signature("Fx.event.class.lock"),
        Some("public int @lock { get; }")
    );
    assert_eq!(
        signature("Fx.event.class.do"),
        Some("public void @do<@T>(int @in)")
    );
    assert_eq!(signature("Fx.event.Point.new"), Some("int @new"));
}

#[test]
fn a_name_written_with_and_without_the_verbatim_prefix_is_one_name() {
    let raw = extract(
        r"using @Mail = Fx.@Net.@Sender;

class Box : @Base
{
    int plain;
    @Store _store;
    void Go(@Store store, List<@Item> items, Mail mail)
    {
        @Go(); this.@Go(); @store.@Save(); @_store.Save(); Fx.@Tools.Run(); mail.Send(); items.Add(1);
        new @Store { @Size = 1 };
        var a = @plain + this.@plain + store.@Size;
        System.Action @run = null;
        run();
    }
}
static class Ext { static void On<@T>(this T value) { } }
",
    );
    let calls: Vec<(&str, Option<&str>)> = (raw.calls.iter())
        .map(|call| (call.callee.as_str(), call.receiver.as_deref()))
        .collect();
    assert_eq!(
        calls,
        [
            ("Go", None),
            ("Go", Some("this")),
            ("Save", Some("Store")),
            ("Save", Some("Store")),
            ("Run", Some("Tools")),
            ("Send", Some("Sender")),
            ("Add", Some("List`1<Item>")),
            ("Store", None),
        ]
    );
    let uses: Vec<(&str, String)> = (raw.uses.iter())
        .filter(|site| site.access != Access::Type)
        .map(|site| (site.name.as_str(), format!("{:?}", site.receiver)))
        .collect();
    assert_eq!(
        uses,
        [
            ("_store", "Bare".to_owned()),
            ("Fx", "Bare".to_owned()),
            ("Size", "Path(\"Store\")".to_owned()),
            ("plain", "Bare".to_owned()),
            ("plain", "Own".to_owned()),
            ("Size", "Path(\"Store\")".to_owned()),
        ]
    );
    assert!(raw.uses.iter().any(|site| site.name == "Item"));
    assert_eq!(symbol(&raw.symbols, "Box").parents, ["Base"]);
    assert_eq!(symbol(&raw.symbols, "Ext.On").parents, ["Object"]);
}

#[test]
fn a_type_parameter_declared_with_the_verbatim_prefix_is_no_type_argument_of_a_receiver() {
    let raw = extract("class Q<@T>\n{\n    Box<T> _box;\n    void Run() { _box.Go(); }\n}\n");

    assert_eq!(raw.calls[0].receiver.as_deref(), Some("Box`1"));
}

#[test]
fn a_name_that_means_something_else_without_the_verbatim_prefix_keeps_it() {
    let raw = extract(
        r"class @_ { }
class @base { public void Go() { } }
class C
{
    int @this;
    void Run(@base other, @_ last) { _ = 1; other.Go(); @nameof(other); nameof(other); @this = 2; }
    void @nameof(object of) { }
}
",
    );

    assert_eq!(
        qualified_names(&raw),
        [
            "@_",
            "@base",
            "@base.Go",
            "C",
            "C.@this",
            "C.Run",
            "C.@nameof"
        ]
    );
    let calls: Vec<(&str, Option<&str>)> = (raw.calls.iter())
        .map(|call| (call.callee.as_str(), call.receiver.as_deref()))
        .collect();
    assert_eq!(calls, [("Go", Some("@base")), ("@nameof", None)]);
    let types: Vec<&str> = (raw.uses.iter())
        .filter(|site| site.access == Access::Type)
        .map(|site| site.name.as_str())
        .collect();
    assert_eq!(types, ["@base", "@_"]);
}

#[test]
fn a_generic_call_written_right_after_a_cast_is_a_call_and_no_read_of_its_name() {
    let raw = extract(
        r"namespace Fx;

public class A
{
    public object Run(string json)
    {
        var first = ((object[])C.Make<Pair<object[], bool>>(json).Value)[0];
        var plain = ((object)C.Make<Pair>(json).Value);
        return (Pair)Make<Pair>(json);
    }
}
",
    );
    let calls: Vec<(&str, Option<&str>, u32)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.receiver.as_deref(), call.line))
        .collect();

    assert_eq!(
        calls,
        [
            ("Make", Some("C"), 7),
            ("Make", Some("C"), 8),
            ("Make", None, 9),
        ]
    );
    assert!(!raw.uses.iter().any(|site| site.name == "Make"));
}

#[test]
fn a_base_class_written_with_arguments_after_a_primary_constructor_calls_its_constructor() {
    let raw = extract(
        "namespace Fx;\n\npublic class Shop(int size, string name) : Store(size), IShop\n{\n}\n",
    );
    let calls: Vec<(&str, Option<&str>, u8)> = raw
        .calls
        .iter()
        .map(|call| {
            (
                call.callee.as_str(),
                call.receiver.as_deref(),
                call.arguments,
            )
        })
        .collect();

    assert_eq!(calls, [("Store", None, 1)]);
}

#[test]
fn a_member_calls_on_a_primary_constructor_parameter_through_the_type_it_declares() {
    let raw = extract(
        "namespace Fx;\n\npublic class Runner(IStore store, Func<int> next, string name)\n{\n\
         private readonly IReport _report = store.Report();\n\n\
         public void Run()\n    {\n        store.Save(name);\n        next();\n        name.Trim();\n    }\n\n\
         public void Local(Cache store) => store.Get();\n}\n\n\
         public class Holder(IStore store)\n{\n    private readonly Cache store = new Cache(store);\n\n\
         public void Run() => store.Get();\n}\n\n\
         public struct Pair(IStore store)\n{\n    public void Save() => store.Save();\n}\n",
    );
    let calls: Vec<(&str, Option<&str>)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.receiver.as_deref()))
        .collect();

    assert_eq!(
        calls,
        [
            ("Report", Some("IStore")),
            ("Save", Some("IStore")),
            ("Trim", Some("String")),
            ("Get", Some("Cache")),
            ("Cache", None),
            ("Get", Some("Cache")),
            ("Save", Some("IStore")),
        ]
    );
}

#[test]
fn an_initializer_reads_a_primary_constructor_parameter_ahead_of_a_member_of_its_name() {
    let raw = extract(
        "namespace Fx;\n\npublic class C(IFoo foo) : Base(foo.Make())\n{\n\
         private readonly Bar foo = foo.Make();\n\
         public Bar Held { get; } = foo.Make();\n\
         public Bar Read => foo.Make();\n\
         public event Handler Changed = foo.Handler();\n\
         public Bar Run() => foo.Make();\n}\n\n\
         public record R(IFoo Foo)\n{\n    public Bar Foo { get; } = Foo.Make();\n}\n",
    );
    let calls: Vec<(&str, Option<&str>)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.receiver.as_deref()))
        .collect();
    let reads: Vec<&str> = raw
        .uses
        .iter()
        .filter(|site| site.name.eq_ignore_ascii_case("foo"))
        .map(|site| raw.symbols[site.site_of.0 as usize].qualified_name.as_str())
        .collect();

    assert_eq!(
        calls,
        [
            ("Base", None),
            ("Make", Some("IFoo")),
            ("Make", Some("IFoo")),
            ("Make", Some("IFoo")),
            ("Make", Some("Bar")),
            ("Handler", Some("IFoo")),
            ("Make", Some("Bar")),
            ("Make", Some("IFoo")),
        ]
    );
    assert_eq!(reads, ["Fx.C.Read", "Fx.C.Run", "Fx.R.Foo"]);
}

#[test]
fn a_partial_type_s_primary_constructor_parameter_is_a_private_field_of_it() {
    let raw = extract(
        "namespace Fx;\n\npublic partial class P(IFoo foo) { }\n\npublic class N(IFoo bar) { }\n",
    );
    let foo = symbol(&raw.symbols, "Fx.P.foo");

    assert_eq!(
        (
            foo.kind,
            foo.owner.as_deref(),
            foo.exported,
            foo.value_types.as_slice()
        ),
        (
            SymbolKind::Field,
            Some("P"),
            false,
            ["IFoo".to_owned()].as_slice()
        )
    );
    assert!(
        raw.symbols
            .iter()
            .all(|symbol| symbol.qualified_name != "Fx.N.bar")
    );
}

#[test]
fn a_var_local_takes_the_type_its_initializer_writes() {
    let raw = extract(
        "namespace Fx;\n\npublic class Runner\n{\n    public void Run(IServiceProvider provider, object item)\n    {\n\
         var store = provider.GetRequiredService<IStore>();\n        store.Save();\n\
         var cache = provider.GetService<ICache>();\n        cache.Get();\n\
         var report = (IReport)item;\n        report.Print();\n\
         var log = item as ILog;\n        log.Write();\n\
         var wrapped = (item as ILog);\n        wrapped.Write();\n\
         var all = provider.GetServices<IStore>();\n        all.Save();\n\
         var made = Make<IStore>();\n        made.Save();\n\
         var own = GetService<IStore>();\n        own.Save();\n\
         var pair = provider.GetService<IStore, ICache>();\n        pair.Save();\n\
         provider.GetRequiredService<IStore>().Save();\n        (item as ILog).Write();\n    }\n}\n",
    );
    let calls: Vec<(&str, Option<&str>)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.receiver.as_deref()))
        .collect();

    assert_eq!(
        calls,
        [
            ("GetRequiredService", Some("IServiceProvider")),
            ("Save", Some("IStore")),
            ("GetService", Some("IServiceProvider")),
            ("Get", Some("ICache")),
            ("Print", Some("IReport")),
            ("Write", Some("ILog")),
            ("Write", Some("ILog")),
            ("GetServices", Some("IServiceProvider")),
            ("Save", Some("")),
            ("Make", None),
            ("Save", Some("")),
            ("GetService", None),
            ("Save", Some("")),
            ("GetService", Some("IServiceProvider")),
            ("Save", Some("")),
            ("Save", Some("IStore")),
            ("GetRequiredService", Some("IServiceProvider")),
            ("Write", Some("ILog")),
        ]
    );
}

#[test]
fn invoking_a_delegate_field_or_property_of_the_class_records_no_call() {
    let raw = extract(
        "namespace Fx;\n\npublic class C\n{\n    private Action _done;\n    public Func<int> Next { get; }\n\n\
         public void Run()\n    {\n        _done();\n        this.Next();\n        Stop();\n\
         this.Stop();\n    }\n\n\
         private void Stop() { }\n}\n",
    );
    let callees: Vec<&str> = raw.calls.iter().map(|call| call.callee.as_str()).collect();

    assert_eq!(callees, ["Stop", "Stop"]);
}

#[test]
fn each_member_a_conditional_access_chain_binds_first_reads_the_value_of_its_condition() {
    let raw = extract(concat!(
        "public class C\n{\n",
        "    private User _user;\n",
        "    public void Run()\n    {\n",
        "        _user?.Profile.Save();\n",
        "        _user?.Load()?.Close();\n",
        "        _user?.Profile?.Save();\n",
        "        _user?.Name = null;\n",
        "    }\n}\n",
    ));
    let calls: Vec<(&str, Option<&str>, u32)> = (raw.calls.iter())
        .map(|call| (call.callee.as_str(), call.receiver.as_deref(), call.line))
        .collect();
    let uses: Vec<(&str, &Receiver, Access, u32)> = (raw.uses.iter())
        .filter(|site| site.access != Access::Type)
        .map(|site| (site.name.as_str(), &site.receiver, site.access, site.line))
        .collect();

    assert_eq!(
        calls,
        [
            ("Save", Some(""), 6),
            ("Load", Some("User"), 7),
            ("Close", Some(""), 7),
            ("Save", Some(""), 8),
        ]
    );
    assert_eq!(
        uses,
        [
            ("_user", &Receiver::Bare, Access::Read, 6),
            (
                "Profile",
                &Receiver::Path("User".to_owned()),
                Access::Read,
                6
            ),
            ("_user", &Receiver::Bare, Access::Read, 7),
            ("_user", &Receiver::Bare, Access::Read, 8),
            (
                "Profile",
                &Receiver::Path("User".to_owned()),
                Access::Read,
                8
            ),
            ("_user", &Receiver::Bare, Access::Read, 9),
            ("Name", &Receiver::Path("User".to_owned()), Access::Write, 9),
        ]
    );
}

#[test]
fn a_member_read_on_base_keeps_the_base_receiver_and_not_the_class_it_names() {
    let raw = extract(concat!(
        "class Low : Level\n",
        "{\n",
        "    public int Above(Level level) => base.Mark + level.Mark + this.Mark;\n",
        "}\n",
    ));
    let receivers: Vec<&Receiver> = (raw.uses.iter())
        .filter(|site| site.name == "Mark")
        .map(|site| &site.receiver)
        .collect();

    assert_eq!(
        receivers,
        [
            &Receiver::Path("base".to_owned()),
            &Receiver::Path("Level".to_owned()),
            &Receiver::Own
        ]
    );
}

#[test]
fn an_extension_method_names_the_type_of_its_this_parameter_as_its_parent_as_a_receiver_names_it() {
    let raw = extract(concat!(
        "namespace Fx;\n",
        "public static class E\n",
        "{\n",
        "    public static int Twice(this int x) => x;\n",
        "    public static int Count(this string[]? a) => 0;\n",
        "    public static void Note<T>(this ILogger<T> logger, string text) { }\n",
        "    public static void Warn<T>(this Fx.Logging.ILogger<T> logger) { }\n",
        "    public static int Plain(int x) => x;\n",
        "    public static int Names(this IEnumerable<string> names) => 0;\n",
        "    public static T Echo<T>(this T value) => value;\n",
        "    public static T Head<T, U>(this T? list) where U : class where T : class, IList<U> => list;\n",
        "}\n",
    ));
    let parents = |qualified| symbol(&raw.symbols, qualified).parents.clone();

    assert_eq!(
        [
            parents("Fx.E.Twice"),
            parents("Fx.E.Count"),
            parents("Fx.E.Note"),
            parents("Fx.E.Warn"),
            parents("Fx.E.Plain"),
            parents("Fx.E.Names"),
            parents("Fx.E.Echo"),
            parents("Fx.E.Head"),
        ],
        [
            vec!["Int32".to_owned()],
            vec!["Array".to_owned()],
            vec!["ILogger`1".to_owned()],
            vec!["Fx.Logging.ILogger`1".to_owned()],
            Vec::new(),
            vec!["IEnumerable`1".to_owned()],
            vec!["Object".to_owned()],
            vec!["T".to_owned()],
        ]
    );
}

#[test]
fn a_generic_type_and_each_type_written_with_type_arguments_carry_the_count_of_its_parameters() {
    let raw = extract(
        "namespace Fx;\n\n[Tag<int>]\npublic class Box<T> : Store<T>, IStore, IMap<string, T>\n{\n\
         private IMap<int, T> _map;\n\n    public Box() : base(1) { }\n    ~Box() { }\n\n\
         public void Fill()\n    {\n        _map.Put(new Box<int>());\n        var kind = typeof(IMap<,>);\n\
         Cache<T>.Clear();\n    }\n\n    public class Slot<K, V> { }\n}\n\n\
         public class Box { }\n\npublic delegate T Make<T>();\n",
    );
    let names: Vec<(&str, Option<&str>)> = raw
        .symbols
        .iter()
        .map(|symbol| (symbol.qualified_name.as_str(), symbol.owner.as_deref()))
        .collect();
    let calls: Vec<(&str, Option<&str>, u8)> = raw
        .calls
        .iter()
        .map(|call| {
            (
                call.callee.as_str(),
                call.receiver.as_deref(),
                call.arguments,
            )
        })
        .collect();
    let generic_types: Vec<&str> = raw
        .uses
        .iter()
        .filter(|site| site.access == Access::Type && site.name.contains('`'))
        .map(|site| site.name.as_str())
        .collect();

    assert_eq!(
        names,
        [
            ("Fx.Box`1", None),
            ("Fx.Box`1._map", Some("Box`1")),
            ("Fx.Box`1.Box`1", Some("Box`1")),
            ("Fx.Box`1.~Box`1", Some("Box`1")),
            ("Fx.Box`1.Fill", Some("Box`1")),
            ("Fx.Box`1.Slot`2", Some("Box`1")),
            ("Fx.Box", None),
            ("Fx.Make`1", None),
        ]
    );
    assert_eq!(
        symbol(&raw.symbols, "Fx.Box`1").parents,
        ["Store`1", "IStore", "IMap`2"]
    );
    assert_eq!(
        symbol(&raw.symbols, "Fx.Box`1._map").value_types,
        ["IMap`2"]
    );
    assert_eq!(
        calls,
        [
            ("Store`1", Some("base"), 2),
            ("Put", Some("IMap`2<Int32,?>"), 2),
            ("Box`1", None, 0),
            ("Clear", Some("Cache`1"), 1),
        ]
    );
    assert_eq!(
        generic_types,
        ["TagAttribute`1", "Store`1", "IMap`2", "IMap`2", "IMap`2"]
    );
    assert!(
        raw.uses
            .iter()
            .any(|site| site.name == "Cache`1" && site.access == Access::Read)
    );
}

#[test]
fn a_receiver_declared_with_a_generic_type_keeps_the_type_arguments_it_writes() {
    let raw = extract(
        "namespace Fx;\n\npublic class Runner<TItem>\n{\n    private readonly IBox<Item> _items;\n\
         public IBox<global::Fx.Item?> Shown { get; }\n\n\
         public void Run(IBox<string> names, IBox<TItem> own, IPair<int[], Item> pair, Fx.IBox<Item>? maybe,\n\
         IBox<Dictionary<string, List<TItem?>>> maps)\n\
         {\n        IBox<List<Item>> lists = null;\n        var located = provider.GetService<IBox<bool>>();\n\
         _items.Get();\n        Shown.Get();\n        names.Get();\n        own.Get();\n        pair.Get();\n\
         maybe.Get();\n        lists.Get();\n        maps.Get();\n        located.Get();\n\
         _items.Count = 1;\n    }\n}\n",
    );
    let calls: Vec<(&str, Option<&str>)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.receiver.as_deref()))
        .filter(|&(callee, _)| callee == "Get")
        .collect();

    assert_eq!(
        calls,
        [
            ("Get", Some("IBox`1<Item>")),
            ("Get", Some("IBox`1<Item>")),
            ("Get", Some("IBox`1<String>")),
            ("Get", Some("IBox`1")),
            ("Get", Some("IPair`2<?,Item>")),
            ("Get", Some("IBox`1<Item>")),
            ("Get", Some("IBox`1<List<Item>>")),
            ("Get", Some("IBox`1<Dictionary<String,List<?>>>")),
            ("Get", Some("IBox`1<Boolean>")),
        ]
    );
    assert_eq!(
        symbol(&raw.symbols, "Fx.Runner`1._items").value_types,
        ["IBox`1"]
    );
    let count = raw.uses.iter().find(|site| site.name == "Count");
    assert_eq!(
        count.map(|site| format!("{:?}", site.receiver)),
        Some("Path(\"IBox`1\")".to_owned())
    );
}

#[test]
fn a_receiver_s_type_argument_written_through_a_using_alias_is_the_type_it_stands_for() {
    let raw = extract(
        "using Pick = Fx.Models.Item;\nusing Picks = System.Collections.Generic.List<Fx.Models.Item>;\n\
         using Names = IBox<string>;\nusing Items = Fx.Models.IBox<Fx.Models.Item>;\n\n\
         namespace Fx;\n\npublic class Runner\n{\n\
         public void Run(IBox<Pick> one, IBox<Picks> many, Names names, Items items, IBox<Other.Names> other)\n    {\n\
         other.Get();\n        one.Get();\n        many.Get();\n        names.Get();\n        items.Get();\n    }\n}\n",
    );
    let receivers: Vec<Option<&str>> = raw
        .calls
        .iter()
        .map(|call| call.receiver.as_deref())
        .collect();

    assert_eq!(
        receivers,
        [
            Some("IBox`1<Names>"),
            Some("IBox`1<Item>"),
            Some("IBox`1<List<Item>>"),
            Some("IBox`1<String>"),
            Some("IBox`1<Item>")
        ]
    );
}

#[test]
fn a_type_s_signature_writes_in_its_base_list_the_type_a_using_alias_stands_for() {
    let raw = extract(
        "using Item = Fx.Models.Item<int>;\nusing Models = Fx.Models;\nusing Slot = Fx.ISlot<string>;\n\n\
         namespace Fx;\n\n\
         public class Aliased : Slot, IBox<Item>, IMap<Models.Key, List<Item /* one */[]>> { }\n\
         public class Named(Item first) : Base<Other.Item, Item<bool>, Other::Item, Item::Key, (int Item, int At)>\
         (Item.Zero) where T : Item { }\n\
         public class Shadowed<Item> : IBox<Item> { }\n",
    );
    let written = |name: &str| symbol(&raw.symbols, name).signature.as_deref();

    assert_eq!(
        written("Fx.Aliased"),
        Some(
            "public class Aliased : Fx.ISlot<string>, IBox<Fx.Models.Item<int>>, \
             IMap<Models.Key, List<Fx.Models.Item<int>[]>>"
        )
    );
    assert_eq!(
        written("Fx.Named"),
        Some(
            "public class Named(Item first) : \
             Base<Other.Item, Item<bool>, Other::Item, Item::Key, (int Item, int At)>(Item.Zero) where T : Item"
        )
    );
    assert_eq!(
        written("Fx.Shadowed`1"),
        Some("public class Shadowed<Item> : IBox<Item>")
    );
}

#[test]
fn an_alias_of_an_alias_is_the_type_the_outer_one_stands_for() {
    let raw = extract(
        "using Inner = Fx.IBox<int>;\nusing Round = Trip;\nusing Trip = Round;\n\nnamespace Fx\n{\n\
         \x20   using Outer = Inner;\n    using Round = Trip;\n\n\
         \x20   public class Aliased : IBox<Outer>, IBox<Round>\n    {\n\
         \x20       void Run(IBox<Outer> one, Outer box) { one.Get(); box.Get(); }\n    }\n}\n",
    );
    let receivers = raw.calls.iter().map(|call| call.receiver.as_deref());

    assert_eq!(
        symbol(&raw.symbols, "Fx.Aliased").signature.as_deref(),
        Some("public class Aliased : IBox<Fx.IBox<int>>, IBox<Trip>")
    );
    assert_eq!(
        receivers.collect::<Vec<_>>(),
        [Some("IBox`1<IBox<Int32>>"), Some("IBox`1<Int32>")]
    );
}

#[test]
fn a_registration_the_container_constructs_from_records_a_construction_a_container_makes() {
    let raw = extract(concat!(
        "namespace Fx;\n\npublic class Setup\n{\n",
        "    public void Register(IServiceCollection s, object key)\n    {\n",
        "        s.AddScoped<IStore, Store>();\n",
        "        s.AddSingleton<Clock>();\n",
        "        s.TryAddTransient<Lazy.Cache>();\n",
        "        s.AddKeyedSingleton<IStore, Keyed>(key);\n",
        "        s.AddTransient(typeof(IRepo<>), typeof(Repo<>));\n",
        "        s.AddScoped(typeof(Single));\n",
        "        s.AddKeyedScoped(typeof(IStore), key, typeof(KeyedType));\n",
        "        s.AddKeyedScoped(typeof(KeyedSelf), key);\n",
        "        s.AddSingleton<IStore, Made>(provider => null);\n",
        "        s.AddSingleton<Instance>(new Instance());\n",
        "        s.AddSingleton(typeof(IStore), provider => null);\n",
        "        s.AddKeyedSingleton<IStore>(key, provider => null);\n",
        "        s.AddOptions<Settings>();\n",
        "        s.AddSingleton<IStore, Box<int>>();\n",
        "        s.AddTransient(typeof(IPair<,>), typeof(Pair<,>));\n",
        "    }\n}\n",
    ));
    let made: Vec<(&str, u32)> = (raw.calls.iter())
        .filter(|call| call.made_by_a_container)
        .map(|call| (call.callee.as_str(), call.line))
        .collect();

    assert_eq!(
        made,
        [
            ("Store", 7),
            ("Clock", 8),
            ("Cache", 9),
            ("Keyed", 10),
            ("Repo`1", 11),
            ("Single", 12),
            ("KeyedType", 13),
            ("KeyedSelf", 14),
            ("Box`1", 20),
            ("Pair`2", 21),
        ]
    );
}

#[test]
fn a_type_test_and_a_local_set_to_this_narrow_the_receiver_they_give_a_value() {
    let raw = extract(concat!(
        "namespace Fx;\n\npublic class Reader : IInfo\n{\n",
        "    private ISource _held;\n",
        "    public bool Has() => true;\n",
        "    public void Raise(ISource source)\n    {\n",
        "        IInfo info = this;\n",
        "        info.Has();\n",
        "        if (source is TextSource && source.Read()) { }\n",
        "        if (source != null && source is TextSource && source.Read()) { }\n",
        "        if (_held is TextSource && _held.Read()) { }\n",
        "        source.Read();\n",
        "        if (source.Read() && source is TextSource) { }\n",
        "        if (source is TextSource || source.Read()) { }\n",
        "        if (source is not TextSource && source.Read()) { }\n",
        "        if ((source is TextSource) && source.Read()) { }\n",
        "        if (source is TextSource && source.Open) { }\n",
        "        if (source is TextSource text && source.Read()) { }\n",
        "        if (_held is TextSource && Any(_held => _held.Read())) { }\n",
        "        var own = this;\n",
        "        own.Has();\n",
        "        bool flag = info.Flag && own.Flag;\n",
        "        info?.Has();\n",
        "        info = null;\n",
        "        info.Has();\n",
        "        if (source is TextSource && (source = null) == null && source.Read()) { }\n",
        "    }\n}\n",
    ));
    let calls: Vec<(&str, Option<&str>, u32)> = (raw.calls.iter())
        .map(|call| (call.callee.as_str(), call.receiver.as_deref(), call.line))
        .collect();

    assert_eq!(
        calls,
        [
            ("Has", Some("Reader"), 10),
            ("Read", Some("TextSource"), 11),
            ("Read", Some("TextSource"), 12),
            ("Read", Some("TextSource"), 13),
            ("Read", Some("ISource"), 14),
            ("Read", Some("ISource"), 15),
            ("Read", Some("ISource"), 16),
            ("Read", Some("ISource"), 17),
            ("Read", Some("TextSource"), 18),
            ("Read", Some("TextSource"), 20),
            ("Any", None, 21),
            ("Read", Some(""), 21),
            ("Has", Some("Reader"), 23),
            ("Has", Some("Reader"), 25),
            ("Has", Some("IInfo"), 27),
            ("Read", Some("ISource"), 28),
        ]
    );
    let open = raw.uses.iter().find(|site| site.name == "Open");
    assert_eq!(
        open.map(|site| &site.receiver),
        Some(&Receiver::Path("ISource".to_owned()))
    );
    let flags: Vec<&Receiver> = (raw.uses.iter())
        .filter(|site| site.name == "Flag")
        .map(|site| &site.receiver)
        .collect();
    assert_eq!(
        flags,
        [
            &Receiver::Path("IInfo".to_owned()),
            &Receiver::Path("Reader".to_owned())
        ]
    );
}

#[test]
fn a_call_in_a_chain_takes_the_line_of_its_name() {
    let raw = extract(
        "class Chain(int x) : Base
  (x)
{
  void Multi()
  {
    Make()
      .Stage()
      ?.Done();
    new
      Widget();
  }
}
",
    );

    let mut lines: Vec<(u32, &str)> = (raw.calls.iter())
        .map(|call| (call.line, call.callee.as_str()))
        .collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        [
            (1, "Base"),
            (6, "Make"),
            (7, "Stage"),
            (8, "Done"),
            (10, "Widget")
        ]
    );
}
