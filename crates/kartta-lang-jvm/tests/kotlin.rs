//! What a Kotlin file extracts to: its symbols, their names, owners, kinds and exports, their signatures and argument
//! counts, and where the doc comment of a definition starts.
#![expect(
    clippy::panic,
    reason = "clippy's allow-panic-in-tests covers #[test] functions and #[cfg(test)] modules, and the lookup \
              helpers of an integration test crate are neither; a failed lookup is the assertion"
)]

use kartta_lang::{
    Access, Accessor, Extraction, Language, MemoryRepository, RawExtraction, Receiver, Symbol,
    SymbolId, SymbolKind,
};
use kartta_lang_jvm::{Java, Kotlin};

const SAMPLE: &str = r#"package fx.app

import fx.model.User

/** A greeter. */
class Greeter(private val name: String, var count: Int, plain: Int) : Base(name), Speaker {
    val greeting: String = "hi"
    internal var hidden = 0
    protected lateinit var user: User

    constructor(count: Int) : this("x", count, 0)

    fun greet(who: String, times: Int = 1, vararg rest: String) {}

    private fun helper(a: Int, b: Int) = a + b

    class Inner {
        fun run() {}
    }

    companion object {
        const val MAX = 3
        fun make(): Greeter = Greeter(1)
    }

    fun local() {
        fun hidden() {}
        val runner = object : Runnable { override fun run() {} }
    }
}

interface Speaker {
    fun speak()
}

object Registry {
    fun register(greeter: Greeter) {}
}

enum class Color(val rgb: Int) {
    RED(1), GREEN(2);
    fun next(): Color = RED
}

annotation class Marker

typealias Names = List<String>

fun kotlinTwice(x: Int): Int = x * 2

fun String.shout(): String = uppercase()

val top = 1

const val LIMIT = 2

private fun `quoted name`() {}
"#;

fn extract(source: &str) -> RawExtraction {
    Kotlin::new().extract(source.as_bytes())
}

#[test]
fn a_call_inside_a_lambda_is_marked_and_one_in_a_function_body_is_not() {
    let raw = extract(
        r#"class Service {
    fun direct(): Int {
        return parse("a")
    }

    fun deferred(): () -> Int {
        return { parse("b") }
    }

    fun handler(items: List<String>) {
        items.forEach { parse(it) }
        val once = fun() { parse("c") }
    }

    val field = lazy { parse("d") }

    fun parse(s: String): Int = s.length
}
"#,
    );
    let marked: Vec<(&str, &str, u32, bool)> = (raw.calls.iter())
        .filter(|call| matches!(call.callee.as_str(), "parse" | "forEach" | "lazy"))
        .map(|call| {
            let site = raw.symbols[call.site_of.0 as usize].name.as_str();
            (site, call.callee.as_str(), call.line, call.in_closure)
        })
        .collect();

    assert_eq!(
        marked,
        [
            ("direct", "parse", 3, false),
            ("deferred", "parse", 7, true),
            ("handler", "forEach", 11, false),
            ("handler", "parse", 11, true),
            ("handler", "parse", 12, true),
            ("field", "lazy", 15, false),
            ("field", "parse", 15, true),
        ]
    );
}

#[test]
fn a_use_inside_a_lambda_is_marked_and_one_in_a_function_body_is_not() {
    let raw = extract(
        r"class Service {
    var count = 0

    fun direct(): Int {
        return this.count
    }

    fun deferred(): () -> Unit {
        return { count = 2 }
    }

    val field = lazy { count }
    val once = fun() { count = 3 }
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
            ("direct", 5, false),
            ("deferred", 9, true),
            ("field", 12, true),
            ("once", 13, true)
        ]
    );
}

#[test]
fn a_call_and_a_use_in_an_accessor_s_body_keep_which_accessor_holds_them() {
    let raw = extract(
        r"class Service {
    var count = 0

    var block: Int = load(count)
        get() { return load(count) }
        private set(value) { count = value; save { load(count) } }
    var line: Int get() { return load(count) } set(value) { save(count) }
    val short: Int
        get() = load(count)
    val lazily by lazy { load(count) }
    fun next(): Int = load(count)
}

val top: Int
    get() = load(0)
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
            ("load", ("block", None)),
            ("load", ("block", getter)),
            ("save", ("block", setter)),
            ("load", ("block", setter)),
            ("load", ("line", getter)),
            ("save", ("line", setter)),
            ("load", ("short", getter)),
            ("lazy", ("lazily", None)),
            ("load", ("lazily", None)),
            ("load", ("next", None)),
            ("load", ("top", getter)),
        ],
        "a lambda's call is the accessor's around it, and an initializer and a delegate hold none"
    );
    assert_eq!(
        uses,
        [
            ("block", None),
            ("block", getter),
            ("block", setter),
            ("block", setter),
            ("line", getter),
            ("line", setter),
            ("short", getter),
            ("lazily", None),
            ("next", None),
        ]
    );
}

#[test]
fn a_call_in_an_object_expression_method_stays_with_the_enclosing_function_unmarked() {
    let raw = extract(
        "class S {\n  fun local() {\n    val r = object : Runnable {\n      \
         override fun run() { parse(1) }\n    }\n    parse(2)\n  }\n}\n",
    );

    let marked: Vec<(&str, u32, bool)> = (raw.calls.iter())
        .filter(|call| call.callee == "parse")
        .map(|call| {
            let site = raw.symbols[call.site_of.0 as usize].name.as_str();
            (site, call.line, call.in_closure)
        })
        .collect();

    assert_eq!(marked, [("local", 4, false), ("local", 6, false)]);
}

#[test]
fn a_bare_call_is_marked_where_it_may_run_on_a_value_no_definition_around_it_shows() {
    let raw = extract(
        r"class Service : Base() {
    fun plain() {
        check(3)
        other.check(4)
        run { check(5); other.check(5) }
        check(6)
        val once = fun() { check(7) }
        val made = object : Runnable {
            override fun run() { check(9) }
        }
        class Local { fun go() { check(11) } }
        fun Box.local() { check(12) }
        fun nested() { check(13) }
    }

    fun tested() {
        check(17)
        if (this is Box) check(18)
        check(19)
    }

    fun chosen() = when (this) {
        is Box -> check(23)
        else -> check(24)
    }

    fun compared(x: Any) {
        if (x is Box) check(28)
    }

    companion object : Factory {
        fun make() { check(32) }
    }
}

class Plain {
    companion object {
        fun make() { check(38) }
    }
}

fun Box.open() { check(42) }
fun (() -> Unit).runIt() { check(43) }
val Box.size get() = check(44)
object Single { fun go() { check(45) } }
fun Any.cast() { (this as Box).run(); check(46) }
val (() -> Unit).label get() = check(47)
",
    );
    let marked = |on_a_value: bool| -> Vec<u32> {
        (raw.calls.iter())
            .filter(|call| call.callee == "check" && call.receiver.is_some() == on_a_value)
            .filter(|call| call.on_an_unseen_value)
            .map(|call| call.line)
            .collect()
    };

    assert_eq!(
        marked(false),
        [5, 7, 9, 11, 12, 18, 19, 23, 24, 32, 43, 46, 47]
    );
    assert_eq!(marked(true), Vec::<u32>::new());
    let bare = (raw.calls.iter()).filter(|call| call.callee == "check" && call.receiver.is_none());
    assert_eq!(bare.count(), 22);
}

fn symbol<'r>(symbols: &'r [Symbol], qualified: &str) -> &'r Symbol {
    symbols
        .iter()
        .find(|symbol| symbol.qualified_name == qualified)
        .unwrap_or_else(|| panic!("no symbol {qualified}"))
}

#[test]
fn every_declaration_is_qualified_by_the_package_and_the_types_around_it() {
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
            ("fx.app.Greeter", SymbolKind::Class, None),
            ("fx.app.Greeter.name", SymbolKind::Field, Some("Greeter")),
            ("fx.app.Greeter.count", SymbolKind::Field, Some("Greeter")),
            (
                "fx.app.Greeter.greeting",
                SymbolKind::Field,
                Some("Greeter")
            ),
            ("fx.app.Greeter.hidden", SymbolKind::Field, Some("Greeter")),
            ("fx.app.Greeter.user", SymbolKind::Field, Some("Greeter")),
            (
                "fx.app.Greeter.Greeter",
                SymbolKind::Method,
                Some("Greeter")
            ),
            ("fx.app.Greeter.greet", SymbolKind::Method, Some("Greeter")),
            ("fx.app.Greeter.helper", SymbolKind::Method, Some("Greeter")),
            ("fx.app.Greeter.Inner", SymbolKind::Class, Some("Greeter")),
            (
                "fx.app.Greeter.Inner.run",
                SymbolKind::Method,
                Some("Inner")
            ),
            ("fx.app.Greeter.MAX", SymbolKind::Field, Some("Greeter")),
            ("fx.app.Greeter.make", SymbolKind::Method, Some("Greeter")),
            ("fx.app.Greeter.local", SymbolKind::Method, Some("Greeter")),
            ("fx.app.Speaker", SymbolKind::Interface, None),
            ("fx.app.Speaker.speak", SymbolKind::Method, Some("Speaker")),
            ("fx.app.Registry", SymbolKind::Class, None),
            (
                "fx.app.Registry.register",
                SymbolKind::Method,
                Some("Registry")
            ),
            ("fx.app.Color", SymbolKind::Enum, None),
            ("fx.app.Color.rgb", SymbolKind::Field, Some("Color")),
            ("fx.app.Color.RED", SymbolKind::EnumVariant, Some("Color")),
            ("fx.app.Color.GREEN", SymbolKind::EnumVariant, Some("Color")),
            ("fx.app.Color.next", SymbolKind::Method, Some("Color")),
            ("fx.app.Marker", SymbolKind::Interface, None),
            ("fx.app.Names", SymbolKind::TypeAlias, None),
            ("fx.app.kotlinTwice", SymbolKind::Function, None),
            ("fx.app.shout", SymbolKind::Function, None),
            ("fx.app.top", SymbolKind::Variable, None),
            ("fx.app.LIMIT", SymbolKind::Constant, None),
            ("fx.app.quoted name", SymbolKind::Function, None),
        ]
    );
    assert_eq!(raw.package.as_deref(), Some("fx.app"));
}

#[test]
fn a_member_of_an_interface_s_companion_is_qualified_through_the_companion() {
    let raw = extract(concat!(
        "package fx\n",
        "\n",
        "interface Channel {\n",
        "    fun send()\n",
        "    companion object Factory {\n",
        "        const val BUFFERED = -2\n",
        "        fun make(): Int = 1\n",
        "    }\n",
        "}\n",
        "\n",
        "interface Flow {\n",
        "    companion object {\n",
        "        val EMPTY: Flow? = null\n",
        "    }\n",
        "}\n",
    ));
    let names: Vec<(&str, Option<&str>)> = raw
        .symbols
        .iter()
        .map(|symbol| (symbol.qualified_name.as_str(), symbol.owner.as_deref()))
        .collect();

    assert_eq!(
        names,
        [
            ("fx.Channel", None),
            ("fx.Channel.send", Some("Channel")),
            ("fx.Channel.Factory.BUFFERED", Some("Channel")),
            ("fx.Channel.Factory.make", Some("Channel")),
            ("fx.Flow", None),
            ("fx.Flow.Companion.EMPTY", Some("Flow")),
        ]
    );
    assert_eq!(
        symbol(&raw.symbols, "fx.Flow.Companion.EMPTY").value_types,
        [".fx.Flow"]
    );
}

#[test]
fn a_declaration_is_exported_unless_it_is_private_or_internal() {
    let raw = extract(SAMPLE);
    let hidden: Vec<&str> = raw
        .symbols
        .iter()
        .filter(|symbol| !symbol.exported)
        .map(|symbol| symbol.qualified_name.as_str())
        .collect();

    assert_eq!(
        hidden,
        [
            "fx.app.Greeter.name",
            "fx.app.Greeter.hidden",
            "fx.app.Greeter.helper",
            "fx.app.quoted name",
        ]
    );
}

#[test]
fn a_function_counts_the_arguments_its_parameters_take() {
    let raw = extract(SAMPLE);
    let counts = |qualified| {
        let symbol = symbol(&raw.symbols, qualified);
        (symbol.fewest_arguments, symbol.most_arguments)
    };

    assert_eq!(counts("fx.app.Greeter.helper"), (2, 2));
    assert_eq!(counts("fx.app.Greeter.greet"), (1, u8::MAX));
    assert_eq!(counts("fx.app.Greeter.Greeter"), (1, 1));
    assert_eq!(counts("fx.app.Greeter.Inner.run"), (0, 0));
}

#[test]
fn a_class_counts_the_arguments_its_primary_constructor_takes() {
    let raw = extract(concat!(
        "package fx\n\n",
        "class Opt(val a: Int, val b: Int = 0, vararg val rest: Int)\n",
        "class Bare(x: Int)\n",
        "class Empty()\n",
        "class Secondary {\n    constructor(x: Int)\n}\n",
    ));
    let counts = |qualified| {
        let symbol = symbol(&raw.symbols, qualified);
        (symbol.fewest_arguments, symbol.most_arguments)
    };

    assert_eq!(counts("fx.Opt"), (1, u8::MAX));
    assert_eq!(counts("fx.Bare"), (1, 1));
    assert_eq!(counts("fx.Empty"), (0, 0));
    assert_eq!(counts("fx.Secondary"), (0, u8::MAX));
}

#[test]
fn a_declaration_keeps_its_text_up_to_its_body_as_its_signature() {
    let raw = extract(SAMPLE);
    let signature = |qualified| symbol(&raw.symbols, qualified).signature.as_deref();

    assert_eq!(
        signature("fx.app.Greeter"),
        Some(
            "class Greeter(private val name: String, var count: Int, plain: Int) : Base(name), Speaker"
        )
    );
    assert_eq!(
        signature("fx.app.Greeter.name"),
        Some("private val name: String")
    );
    assert_eq!(
        signature("fx.app.Greeter.greeting"),
        Some("val greeting: String")
    );
    assert_eq!(
        signature("fx.app.Greeter.greet"),
        Some("fun greet(who: String, times: Int = 1, vararg rest: String)")
    );
    assert_eq!(
        signature("fx.app.kotlinTwice"),
        Some("fun kotlinTwice(x: Int): Int")
    );
    assert_eq!(
        signature("fx.app.Names"),
        Some("typealias Names = List<String>")
    );
}

#[test]
fn a_property_s_signature_ends_in_its_accessors_each_body_cut() {
    let raw = extract(concat!(
        "package p\n\nclass Box {\n",
        "    var index: Int = 0\n",
        "        @Synchronized get() = compute()\n",
        "        private set(value) { // stored\n            store(value)\n        }\n",
        "    var count: Int = 0\n        private set\n",
        "    val late by lazy { compute() }\n}\n\n",
        "val Box.half: Int get () : Int { return index / 2 }\n",
    ));
    let signature = |qualified| symbol(&raw.symbols, qualified).signature.as_deref();

    assert_eq!(
        signature("p.Box.index"),
        Some("var index: Int @Synchronized get() = … private set(value) {…}")
    );
    assert_eq!(
        signature("p.Box.count"),
        Some("var count: Int private set"),
        "an accessor with no body writes no cut"
    );
    assert_eq!(signature("p.Box.late"), Some("val late"));
    assert_eq!(
        signature("p.half"),
        Some("val Box.half: Int get() : Int {…}")
    );
}

#[test]
fn a_type_names_the_types_it_extends_from_the_root() {
    let raw = extract(SAMPLE);

    assert_eq!(
        symbol(&raw.symbols, "fx.app.Greeter").parents,
        ["fx.app.Base", "fx.app.Speaker"]
    );
}

#[test]
fn an_extension_names_the_type_it_extends_from_the_root() {
    let raw = extract(concat!(
        "package fx.app\n\n",
        "import fx.model.User\n\n",
        "class Box\n\n",
        "fun String.shout(): String = this\n",
        "fun <T> List<T>?.firstOr(x: T): T = x\n",
        "fun Box.open() {}\n",
        "fun User.greet() {}\n",
        "fun plain() {}\n",
        "fun (() -> Unit).runIt() {}\n",
        "class Holder {\n",
        "    fun String.inner() {}\n",
        "    val User.label get() = 1\n",
        "}\n",
        "val Box.size get() = 1\n",
    ));

    let parents = |qualified| symbol(&raw.symbols, qualified).parents.clone();
    assert_eq!(parents("fx.app.shout"), ["fx.app.String"]);
    assert_eq!(parents("fx.app.firstOr"), ["fx.app.List"]);
    assert_eq!(parents("fx.app.open"), ["fx.app.Box"]);
    assert_eq!(parents("fx.app.greet"), ["fx.model.User"]);
    assert_eq!(parents("fx.app.plain"), Vec::<String>::new());
    assert_eq!(parents("fx.app.runIt"), Vec::<String>::new());
    assert_eq!(parents("fx.app.Holder.inner"), ["fx.app.String"]);
    assert_eq!(parents("fx.app.Holder.label"), ["fx.model.User"]);
    assert_eq!(parents("fx.app.size"), ["fx.app.Box"]);

    let unpackaged = extract(
        "class Box
fun Box.open() {}
fun String.shout() {}
",
    );
    let parents = |qualified| symbol(&unpackaged.symbols, qualified).parents.clone();
    assert_eq!(parents("open"), ["Box"]);
    assert_eq!(parents("shout"), ["String"]);
}

#[test]
fn an_extension_of_a_type_parameter_names_the_parameter_and_then_its_bound() {
    let raw = extract(concat!(
        "package fx.app\n\n",
        "import fx.model.User\n\n",
        "class Box\n\n",
        "fun <T : User> T.bound() {}\n",
        "fun <T> T.clause() where T : Box {}\n",
        "fun <T> T.unbound() {}\n",
        "val <T : Box> T.width get() = 1\n",
        "class Host<T : User, V> where V : Box {\n",
        "    fun T.member() {}\n",
        "    val V.size get() = 1\n",
        "    fun <T : Box> T.own() {}\n",
        "}\n",
    ));

    let parents = |qualified| symbol(&raw.symbols, qualified).parents.clone();
    assert_eq!(parents("fx.app.bound"), ["fx.app.T", "fx.model.User"]);
    assert_eq!(parents("fx.app.clause"), ["fx.app.T", "fx.app.Box"]);
    assert_eq!(parents("fx.app.unbound"), ["fx.app.T", "fx.app.Any"]);
    assert_eq!(parents("fx.app.width"), ["fx.app.T", "fx.app.Box"]);
    assert_eq!(parents("fx.app.Host.member"), ["fx.app.T", "fx.model.User"]);
    assert_eq!(parents("fx.app.Host.size"), ["fx.app.V", "fx.app.Box"]);
    assert_eq!(parents("fx.app.Host.own"), ["fx.app.T", "fx.app.Box"]);
}

#[test]
fn a_symbol_spans_its_declaration_from_its_doc_comment_s_next_line() {
    let raw = extract(SAMPLE);
    let greeter = symbol(&raw.symbols, "fx.app.Greeter");

    assert_eq!((greeter.line, greeter.end_line), (6, 30));
    let lines: Vec<&[u8]> = SAMPLE.lines().map(str::as_bytes).collect();
    assert_eq!(
        Kotlin::new()
            .doc_comments()
            .first_line(&lines, greeter.line),
        5
    );
}

#[test]
fn a_file_without_a_package_qualifies_by_its_types_alone() {
    let raw = extract(
        "class A { fun f() {} }
fun g() {}
",
    );
    let names: Vec<&str> = raw
        .symbols
        .iter()
        .map(|symbol| symbol.qualified_name.as_str())
        .collect();

    assert_eq!(names, ["A", "A.f", "g"]);
    assert_eq!(raw.package, None);
}

#[test]
fn a_generated_banner_marks_every_symbol_generated() {
    let generated = extract("// Generated code. DO NOT EDIT.\npackage p\nclass A\n");
    let written = extract("package p\n// DO NOT EDIT\nclass A\n");

    assert!(generated.symbols[0].flags.is_generated());
    assert!(!written.symbols[0].flags.is_generated());
}

#[test]
fn kotlin_claims_its_sources_and_scripts_in_any_case_and_joins_java_s_family() {
    let kotlin = Kotlin::new();

    assert!(kotlin.claims("src/A.kt"));
    assert!(kotlin.claims("build.gradle.kts"));
    assert!(kotlin.claims("SRC/A.KT"));
    assert!(!kotlin.claims("src/A.ktm"));
    assert_eq!((kotlin.name(), kotlin.family()), ("kotlin", "jvm"));
    assert!(kotlin.fingerprint().starts_with(b"kartta-lang-jvm "));
}

const CALLS: &str = r#"package fx.app

import fx.model.User
import fx.util.Strings
import fx.util.Strings.join

class App(private val owner: User) : Base(1) {
    var count = 0

    constructor(name: String) : this(User())

    fun run(user: User) {
        user.save()
        owner.save()
        Strings.trim("a")
        join("a", "b")
        helper()
        this.count = 1
        count += 1
        val made = User()
        made.save()
        val pair = owner to user
        listOf(1).forEach { println(it) }
        fun local() {}
        local()
    }
}

fun helper() {}
"#;

#[test]
fn a_receiver_names_its_type_from_the_root_and_an_upper_case_call_constructs_its_class() {
    let raw = extract(CALLS);
    let calls: Vec<(&str, Option<&str>, u32, u8)> = raw
        .calls
        .iter()
        .map(|call| {
            (
                call.callee.as_str(),
                call.receiver.as_deref(),
                call.line,
                call.arguments,
            )
        })
        .collect();

    assert_eq!(
        calls,
        [
            ("Base", Some("super"), 7, 1),
            ("App", Some("this"), 10, 1),
            ("User", None, 10, 0),
            ("save", Some(".fx.model.User"), 13, 1),
            ("save", Some(".fx.model.User"), 14, 1),
            ("trim", Some(".fx.util.Strings"), 15, 2),
            ("join", Some(".fx.util.Strings"), 16, 3),
            ("helper", None, 17, 0),
            ("User", None, 20, 0),
            ("save", Some(".fx.model.User"), 21, 1),
            ("to", Some(".fx.model.User"), 22, 2),
            ("forEach", Some(""), 23, 2),
            ("listOf", None, 23, 1),
            ("println", None, 23, 1),
        ]
    );
    let constructions: Vec<(&str, u32)> = raw
        .calls
        .iter()
        .filter(|call| !call.calls_a_method)
        .map(|call| (call.callee.as_str(), call.line))
        .collect();
    assert_eq!(
        constructions,
        [("Base", 7), ("App", 10), ("User", 10), ("User", 20)]
    );
}

#[test]
fn properties_and_types_a_body_names_are_uses_and_its_locals_are_not() {
    let raw = extract(CALLS);
    let uses: Vec<(&str, &Receiver, Access, u32)> = raw
        .uses
        .iter()
        .filter(|site| site.line >= 12)
        .map(|site| (site.name.as_str(), &site.receiver, site.access, site.line))
        .collect();

    assert_eq!(
        uses,
        [
            ("User", &Receiver::Bare, Access::Type, 12),
            ("owner", &Receiver::Bare, Access::Read, 14),
            ("Strings", &Receiver::Bare, Access::Read, 15),
            ("count", &Receiver::Own, Access::Write, 18),
            ("count", &Receiver::Bare, Access::Update, 19),
            ("owner", &Receiver::Bare, Access::Read, 22),
        ]
    );
}

#[test]
fn an_accessor_s_parameter_and_backing_field_are_locals_of_the_property_s_type() {
    let raw = extract(concat!(
        "package fx\n\nclass Box(val plain: Int) {\n",
        "    var user: User = User()\n",
        "        get() = field\n",
        "        set(value) {\n",
        "            field.leave()\n",
        "            value.enter()\n",
        "            field = value\n",
        "            plain\n",
        "        }\n",
        "    val User.field: Int\n",
        "        get() = field\n",
        "    val name\n",
        "        get() = field\n",
        "    var count = 0\n",
        "        set(to) { field = to }\n",
        "}\n",
    ));
    let reads: Vec<(&str, u32)> = (raw.uses.iter())
        .filter(|site| site.access != Access::Type)
        .map(|site| (site.name.as_str(), site.line))
        .collect();
    let calls: Vec<(&str, Option<&str>)> = (raw.calls.iter())
        .filter(|call| call.line > 4)
        .map(|call| (call.callee.as_str(), call.receiver.as_deref()))
        .collect();

    assert_eq!(
        reads,
        [("plain", 10), ("field", 13), ("field", 15)],
        "an extension property has no backing field, and neither has one whose getter alone gives its type"
    );
    assert_eq!(
        calls,
        [("leave", Some(".fx.User")), ("enter", Some(".fx.User"))]
    );
}

#[test]
fn a_file_that_names_something_suspend_keeps_every_declaration_and_call_after_it() {
    let raw = extract(concat!(
        "package p\n\nclass A {\n",
        "    fun f() {\n",
        "        val c = suspend {\n",
        "            g()\n",
        "        }\n",
        "        h(suspend = true)\n",
        "    }\n\n",
        "    fun g() {}\n\n",
        "    fun h(suspend: Boolean) {\n",
        "        suspend(g())\n",
        "    }\n\n",
        "    fun k(): suspend () -> Unit {\n",
        "        return suspend { g() }\n",
        "    }\n",
        "}\n\n",
        "val t: suspend () -> Unit = {}\n",
    ));
    let symbols: Vec<&str> = raw
        .symbols
        .iter()
        .map(|symbol| symbol.qualified_name.as_str())
        .collect();
    let calls: Vec<(&str, u32)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.line))
        .collect();

    assert_eq!(symbols, ["p.A", "p.A.f", "p.A.g", "p.A.h", "p.A.k", "p.t"]);
    assert_eq!(
        calls,
        [
            ("suspend", 5),
            ("g", 6),
            ("h", 8),
            ("g", 14),
            ("suspend", 18),
            ("g", 18)
        ]
    );
    assert_eq!(
        symbol(&raw.symbols, "p.A.k").signature.as_deref(),
        Some("fun k(): suspend () -> Unit")
    );
}

fn names_and_lines(raw: &RawExtraction) -> Vec<(&str, u32)> {
    raw.symbols
        .iter()
        .map(|symbol| (symbol.qualified_name.as_str(), symbol.line))
        .collect()
}

#[test]
fn a_primary_constructor_on_the_line_after_the_class_name_keeps_the_rest_of_the_file() {
    let raw = extract(concat!(
        "package p\n\n",
        "class C {\n",
        "    class Entry\n",
        "    // made by C alone\n",
        "    private constructor(val key: String) {\n",
        "        fun get(): String = key\n",
        "    }\n",
        "}\n\n",
        "class A\n",
        "(val x: Int)\n\n",
        "class G<T>\n",
        "@Ann internal constructor(val t: T)\n\n",
        "class O {\n",
        "    class N\n",
        "    (val y: Int) {\n",
        "        fun m(): Int = helper()\n",
        "    }\n",
        "}\n\n",
        "fun helper(): Int = 1\n\n",
        "class W\n",
        "/** Doc. */\n",
        "@Keep\n",
        "internal constructor( // the handle\n",
        "    private var handle: Long,\n",
        ") : Base() {\n",
        "    fun close() = helper()\n",
        "}\n",
    ));
    let calls: Vec<(&str, u32)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.line))
        .collect();

    assert_eq!(
        names_and_lines(&raw),
        [
            ("p.C", 3),
            ("p.C.Entry", 4),
            ("p.C.Entry.key", 6),
            ("p.C.Entry.get", 7),
            ("p.A", 11),
            ("p.A.x", 12),
            ("p.G", 14),
            ("p.G.t", 15),
            ("p.O", 17),
            ("p.O.N", 18),
            ("p.O.N.y", 19),
            ("p.O.N.m", 20),
            ("p.helper", 24),
            ("p.W", 26),
            ("p.W.handle", 30),
            ("p.W.close", 32)
        ]
    );
    assert_eq!(calls, [("helper", 20), ("Base", 31), ("helper", 32)]);
}

#[test]
fn an_annotated_declaration_on_the_line_after_a_class_name_stays_its_own_in_a_file_the_grammar_misreads()
 {
    let raw = extract(concat!(
        "package p\n\n",
        "class K\n",
        "@Ann fun k(): Int = 1\n\n",
        "fun broken(: Int) {}\n\n",
        "fun after() = 1\n",
    ));

    assert_eq!(
        names_and_lines(&raw),
        [("p.K", 3), ("p.k", 4), ("p.broken", 6), ("p.after", 8)]
    );
}

#[test]
fn a_comment_that_holds_a_dollar_run_between_a_class_and_its_constructor_keeps_the_rest_of_the_file()
 {
    let raw = extract(concat!(
        "package p\n\n",
        "class A // costs $$\"\n",
        "(val x: Int)\n\n",
        "fun after(): Int = 1\n",
    ));

    assert_eq!(
        names_and_lines(&raw),
        [("p.A", 3), ("p.A.x", 4), ("p.after", 6)]
    );
}

#[test]
fn a_string_that_opens_with_more_than_one_dollar_keeps_the_rest_of_the_file() {
    let raw = extract(concat!(
        "package p\n\n",
        "val x = 1\n",
        "val s = $$\"cost $${x} and $plain\"\n",
        "val r = $$$\"\"\"\n",
        "    $$$x $${x} ${g()}\n",
        "\"\"\"\n",
        "fun after(): Int = g()\n",
        "fun g(): Int = 1\n",
    ));
    let calls: Vec<(&str, u32)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.line))
        .collect();
    let uses: Vec<(&str, u32)> = raw
        .uses
        .iter()
        .map(|site| (site.name.as_str(), site.line))
        .collect();

    assert_eq!(
        names_and_lines(&raw),
        [
            ("p.x", 3),
            ("p.s", 4),
            ("p.r", 5),
            ("p.after", 8),
            ("p.g", 9)
        ]
    );
    assert_eq!(calls, [("g", 8)]);
    assert_eq!(uses, [("x", 4), ("x", 6), ("Int", 8), ("Int", 9)]);
}

#[test]
fn a_call_with_one_type_argument_the_grammar_reads_as_comparisons_is_a_call() {
    let raw = extract(concat!(
        "package fx\n\nfun f(x: Any) {\n",
        "    check<Int>(x)\n",
        "    check<Int>(x, x)\n",
        "    select<Unit> { }\n",
        "    if (x < 1 && x > (2)) {}\n",
        "}\n",
    ));
    let calls: Vec<(&str, u32, u8)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.line, call.arguments))
        .collect();
    let types: Vec<(&str, u32)> = raw
        .uses
        .iter()
        .filter(|site| site.access == Access::Type)
        .map(|site| (site.name.as_str(), site.line))
        .collect();

    assert_eq!(calls, [("check", 4, 1), ("check", 5, 2), ("select", 6, 1)]);
    assert_eq!(types, [("Any", 3), ("Int", 4), ("Int", 5), ("Unit", 6)]);
}

#[test]
fn a_lambda_after_parenthesized_arguments_is_an_argument_of_that_call() {
    let raw = extract(concat!(
        "package fx\n\nfun f(x: Any) {\n",
        "    two(1) { }\n",
        "    two(1, { })\n",
        "    one { }\n",
        "    x.two(1) { }\n",
        "    none() { }\n",
        "    make(1)(2)\n",
        "}\n",
    ));
    let calls: Vec<(&str, u32, u8)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.line, call.arguments))
        .collect();

    assert_eq!(
        calls,
        [
            ("two", 4, 2),
            ("two", 5, 2),
            ("one", 6, 1),
            ("two", 7, 3),
            ("none", 8, 1),
            ("make", 9, 1)
        ]
    );
}

fn resolve(language: &dyn Language, source: &str, path: &str, files: &[&str]) -> Extraction {
    let repository = MemoryRepository::new::<&str, &str>([]).with_paths(files);
    let resolver = language.resolver(&repository);
    resolver.resolve(language.extract(source.as_bytes()), path, &repository)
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

/// An import binding's alias, target and last segment.
type Binding<'e> = (Option<&'e str>, Option<&'e str>, &'e str);

const IMPORTS: &str = "package fx.app
import fx.model.User
import fx.model.Outer.Inner
import fx.model.Account as Profile
import fx.util.Strings.join
import fx.util.Strings.split as cut
import fx.util.twice
import fx.service.*
import kotlinx.coroutines.launch
import kotlinx.coroutines.async as spawn
class App
";

const TREE: &[&str] = &[
    "core/src/main/kotlin/fx/app/App.kt",
    "core/src/main/kotlin/fx/model/User.kt",
    "core/src/main/kotlin/fx/model/Outer.kt",
    "core/src/main/java/fx/model/Account.java",
    "core/src/main/kotlin/fx/util/Strings.kt",
    "core/src/main/kotlin/fx/util/Numbers.kt",
    "core/src/main/kotlin/fx/service/Service.kt",
    "core/src/main/kotlin/fx/service/Legacy.java",
    "core/src/main/kotlin/fx/service/README.md",
];

#[test]
fn an_import_includes_the_kotlin_or_java_file_that_declares_what_it_names() {
    let extraction = resolve(
        &Kotlin::new(),
        IMPORTS,
        "core/src/main/kotlin/fx/app/App.kt",
        TREE,
    );

    assert_eq!(
        includes(&extraction),
        [
            "core/src/main/kotlin/fx/model/User.kt",
            "core/src/main/kotlin/fx/model/Outer.kt",
            "core/src/main/java/fx/model/Account.java",
            "core/src/main/kotlin/fx/util/Strings.kt",
            "core/src/main/kotlin/fx/util/Strings.kt",
            "core/src/main/kotlin/fx/util/Strings.kt",
            "core/src/main/kotlin/fx/util/Numbers.kt",
            "core/src/main/kotlin/fx/service/Service.kt",
            "core/src/main/kotlin/fx/service/Legacy.java",
        ]
    );
    assert_eq!(
        imports(&extraction),
        ["kotlinx.coroutines.launch", "kotlinx.coroutines.async"]
    );
}

#[test]
fn an_import_names_what_it_brings_into_scope_and_a_renaming_one_only_its_new_name() {
    let extraction = resolve(
        &Kotlin::new(),
        IMPORTS,
        "core/src/main/kotlin/fx/app/App.kt",
        TREE,
    );
    let bindings: Vec<Binding<'_>> = extraction
        .bindings
        .iter()
        .map(|binding| {
            (
                binding.alias.as_deref(),
                binding.target_dir.as_deref(),
                binding.last_segment.as_str(),
            )
        })
        .collect();

    assert_eq!(
        bindings,
        [
            (Some("."), Some("core/src/main/kotlin/fx/app"), ""),
            (Some("."), None, "fx.model.User"),
            (None, Some("core/src/main/kotlin/fx/model/User.kt"), "User"),
            (Some("."), None, "fx.model.Outer.Inner"),
            (
                None,
                Some("core/src/main/kotlin/fx/model/Outer.kt"),
                "Inner"
            ),
            (
                Some("Profile"),
                Some("core/src/main/java/fx/model/Account.java"),
                "Account"
            ),
            (Some("."), None, "fx.util.Strings.join"),
            (Some("cut"), None, "split"),
            (Some("."), None, "fx.util.twice"),
            (Some("."), None, "fx.service"),
            (Some("."), None, "kotlinx.coroutines.launch"),
            (Some("spawn"), None, "async"),
        ]
    );
}

#[test]
fn an_import_takes_the_type_under_its_own_source_root_before_one_elsewhere() {
    let extraction = resolve(
        &Kotlin::new(),
        "package fx.app\nimport fx.model.User\nclass App\n",
        "core/src/main/kotlin/fx/app/App.kt",
        &[
            "core/src/main/kotlin/fx/app/App.kt",
            "other/src/main/java/fx/model/User.java",
            "core/src/main/kotlin/fx/model/User.kt",
        ],
    );

    assert_eq!(
        includes(&extraction),
        ["core/src/main/kotlin/fx/model/User.kt"]
    );
}

#[test]
fn a_java_import_includes_the_kotlin_file_of_the_type_it_names() {
    let extraction = resolve(
        &Java::new(),
        "package fx.app;\nimport fx.model.User;\nclass Main {}\n",
        "core/src/main/java/fx/app/Main.java",
        TREE,
    );

    assert_eq!(
        includes(&extraction),
        ["core/src/main/kotlin/fx/model/User.kt"]
    );
}

#[test]
fn a_kotlin_test_source_set_holds_test_code() {
    let test = resolve(
        &Kotlin::new(),
        "package fx\nfun check() {}\n",
        "core/src/test/kotlin/fx/UserTest.kt",
        &[],
    );
    let main = resolve(
        &Kotlin::new(),
        "package fx\nfun check() {}\n",
        "core/src/main/kotlin/fx/User.kt",
        &[],
    );

    assert!(test.symbols[0].flags.is_test());
    assert!(!main.symbols[0].flags.is_test());
}

const TYPED: &str = r"package fx.app

import fx.model.Box

class Holder<T>(val flag: Box<Boolean>, val own: Box<T>) {
    fun <U> run(named: Box<Int?>, any: Box<*>, each: Box<U>, wide: Box<out Number>) {
        val list: Box<MutableList<String>> = make()
        named.get()
        any.get()
        each.get()
        wide.get()
        list.get()
        flag.get()
        own.get()
    }
}
";

#[test]
fn a_receiver_keeps_the_type_arguments_its_declaration_names_by_their_java_names() {
    let raw = extract(TYPED);
    let receivers: Vec<(&str, Option<&str>)> = raw
        .calls
        .iter()
        .filter(|call| call.callee == "get")
        .map(|call| (call.callee.as_str(), call.receiver.as_deref()))
        .collect();

    assert_eq!(
        receivers,
        [
            ("get", Some(".fx.model.Box<Integer>")),
            ("get", Some(".fx.model.Box")),
            ("get", Some(".fx.model.Box")),
            ("get", Some(".fx.model.Box")),
            ("get", Some(".fx.model.Box<List<String>>")),
            ("get", Some(".fx.model.Box<Boolean>")),
            ("get", Some(".fx.model.Box")),
        ]
    );
}

#[test]
fn a_call_in_a_chain_takes_the_line_of_its_name() {
    let raw = extract(
        "fun multi() {
  make()
    .stage()
    ?.done { 1 }
  val made = pkg
    .Widget(1)
}
",
    );

    let lines: Vec<(&str, u32)> = (raw.calls.iter())
        .map(|call| (call.callee.as_str(), call.line))
        .collect();
    assert_eq!(
        lines,
        [("done", 4), ("stage", 3), ("make", 2), ("Widget", 6)]
    );
}
