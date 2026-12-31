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
fn a_call_is_marked_where_it_may_run_on_a_value_no_definition_around_it_shows() {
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
    assert_eq!(marked(true), [5], "a call on a value as a bare one");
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
fn an_extension_function_of_a_class_s_companion_alone_is_qualified_through_the_companion() {
    let raw = extract(
        "class Media {\n  companion object {\n    fun String.toMedia(): Media = Media()\n    \
         fun parse(text: String): Media = text.toMedia()\n  }\n}\n\nclass Named {\n  \
         companion object Factory {\n    fun String.toNamed(): Named = Named()\n  }\n}\n",
    );
    let methods: Vec<(&str, Option<&str>)> = (raw.symbols.iter())
        .filter(|symbol| symbol.kind == SymbolKind::Method)
        .map(|symbol| (symbol.qualified_name.as_str(), symbol.owner.as_deref()))
        .collect();

    assert_eq!(
        methods,
        [
            ("Media.Companion.toMedia", Some("Media")),
            ("Media.parse", Some("Media")),
            ("Named.Factory.toNamed", Some("Named")),
        ]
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
            ("trim", Some(".fx.util.Strings::"), 15, 2),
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

fn chained(source: &str) -> RawExtraction {
    extract(&format!(
        "package fx\n\nimport fx.model.User\n\nclass App(val held: User) : Base() {{\n{source}\n}}\n\n\
         class Config {{ companion object {{ val DEFAULT: User = User() }} }}\n"
    ))
}

#[test]
fn a_prefix_operator_leaves_the_receivers_of_the_chain_after_it_as_they_are() {
    for chain in [
        "isOn()",
        "check(user, held)",
        "check<Int>(user)",
        "check { it }",
        "User(held)",
        "User(held).isOn()",
        "user.isOn()",
        "user?.isOn()",
        "user!!.isOn()",
        "user.on",
        "user.held.on",
        "user!!.on",
        "held",
        "held[0].on",
        "user.held.isOn()",
        "user.held!!.isOn()",
        "user.isOn().and()",
        "user.map(1) { it }",
        "user.check<Int>(user)",
        "held.isOn()",
        "this.isOn()",
        "this.held.isOn()",
        "this@App.isOn()",
        "this@App.held.isOn()",
        "super.isOn()",
        "fx.other.User(held).isOn()",
        "fx.other.User(held)",
        "Config.isOn()",
        "Config.DEFAULT.isOn()",
        "fx.other.Flags.isOn()",
        "fx.Config.isOn()",
        "(held as User).isOn()",
        "(user.isOn())",
    ] {
        let method = |chain: &str| {
            let raw = chained(&format!("fun f(user: User) {{\n    return {chain}\n}}"));
            (raw.calls, raw.uses)
        };
        let plain = method(chain);
        for operator in ["!", "-", "+", "! !", "! ", "! /* note */ "] {
            assert_eq!(
                method(&format!("{operator}{chain}")),
                plain,
                "{operator}{chain}"
            );
        }
        for operator in ["++", "--"] {
            assert_eq!(
                method(&format!("{operator}{chain}")),
                method(&format!("{chain}{operator}")),
                "{operator}{chain}"
            );
        }
    }
}

#[test]
fn a_call_of_the_value_an_operator_after_a_name_gives_is_no_call_of_the_name() {
    let raw = chained("fun f() = !isOn!!()");
    let reads: Vec<&str> = (raw.uses.iter())
        .filter(|site| site.access == Access::Read)
        .map(|site| site.name.as_str())
        .collect();

    assert!(raw.calls.iter().all(|call| call.callee != "isOn"));
    assert_eq!(reads, ["isOn"]);
}

#[test]
fn a_receiver_is_read_through_the_operators_around_the_first_operand_of_its_chain() {
    for chain in ["user++.isOn()", "user--.isOn()", "-user!!.isOn()"] {
        let raw = chained(&format!("fun f(user: User) = {chain}"));
        let receiver = (raw.calls.iter())
            .find(|call| call.callee == "isOn")
            .and_then(|call| call.receiver.as_deref());

        assert_eq!(receiver, Some(".fx.model.User"), "{chain}");
    }
}

#[test]
fn a_labeled_this_is_the_nearest_value_of_its_label() {
    for (member, receiver) in [
        ("fun f() = this@App.isOn()", ".fx.App"),
        ("fun f() = this@Other.isOn()", ""),
        ("fun User.f() = this@f.isOn()", ".fx.model.User"),
        ("fun User?.f() = this@f?.isOn()", ".fx.model.User"),
        ("fun User.App() = this@App.isOn()", ".fx.model.User"),
        ("fun User.f() = this@App.isOn()", ".fx.App"),
        ("val User.f get() = this@f.isOn()", ".fx.model.User"),
        (
            "fun User.f() = held.map { this@f.isOn() }",
            ".fx.model.User",
        ),
        ("fun User.f() = held.f { this@f.isOn() }", ""),
        ("fun User.f() = f(1) { this@f.isOn() }", ""),
        ("fun User.f() = held.f(1, { this@f.isOn() })", ""),
        ("fun User.f() = held f { this@f.isOn() }", ""),
        ("fun User.f() = f<Int> { this@f.isOn() }", ""),
        ("fun User.f() = map(f@{ this@f.isOn() })", ""),
        ("fun User.f() = fun App.() { this.isOn() }", ".fx.App"),
        (
            "fun User.f() = map(fun App.() { this@map.isOn() })",
            ".fx.App",
        ),
        (
            "fun User.f() = map(g@ fun App.() { this@g.isOn() })",
            ".fx.App",
        ),
        (
            "fun User.f() = map(fun App.() { this@f.isOn() })",
            ".fx.model.User",
        ),
        (
            "fun User.f() = map(fun() { this.isOn() })",
            ".fx.model.User",
        ),
        ("fun User.f() = fun (() -> Int).() { this.isOn() }", ""),
        ("fun User.f() = map f@{ this@f.isOn() }", ""),
        ("fun User.f() = this@f.f()", ".fx.model.User"),
        ("fun User.f() = with(held) { this@f.f() }", ""),
        (
            "fun f() {\nclass App {\nfun g() = this@App.isOn()\n}\n}",
            "",
        ),
        (
            "companion object {\nfun f() = this@Companion.isOn()\n}",
            ".fx.App",
        ),
        (
            "companion object Own {\nfun f() = this@Own.isOn()\n}",
            ".fx.App",
        ),
        ("fun (() -> Int).f() = this@f.isOn()", ""),
    ] {
        let raw = chained(member);
        let written = (raw.calls.iter())
            .rfind(|call| matches!(call.callee.as_str(), "isOn" | "f"))
            .and_then(|call| call.receiver.as_deref());

        assert_eq!(written, Some(receiver), "{member}");
    }
}

#[test]
fn a_path_in_lower_case_names_a_package_where_nothing_in_scope_has_its_first_name() {
    for (member, receiver) in [
        ("fun f() = fx.model.isOn()", ".fx.model."),
        ("fun f() = !fx . model /* note */ .isOn()", ".fx.model."),
        ("fun f() = fx.isOn()", ".fx."),
        ("fun f() = kotlin.math.isOn()", ".kotlin.math."),
        ("fun f() = kotlin.isOn()", ".kotlin."),
        ("fun f(fx: User) = fx.isOn()", ".fx.model.User"),
        ("fun f(fx: User) = fx.model.isOn()", ""),
        ("val fx = held\nfun f() = fx.model.isOn()", ""),
        ("val fx: User = held\nfun f() = fx.isOn()", ".fx.model.User"),
        ("fun f() = model.isOn()", "->model"),
        ("fun f() = other.model.isOn()", ""),
        ("fun f() = fx.model.count!!.isOn()", ""),
    ] {
        let raw = chained(member);
        let written = (raw.calls.iter())
            .find(|call| call.callee == "isOn")
            .and_then(|call| call.receiver.as_deref());

        assert_eq!(written, Some(receiver), "{member}");
    }
}

#[test]
fn the_name_of_a_class_is_told_from_a_value_of_it() {
    for (chain, receiver) in [
        ("User.isOn()", ".fx.model.User::"),
        ("!User /* note */ .isOn()", ".fx.model.User::"),
        ("fx.other.User.isOn()", ".fx.other.User::"),
        ("Config.isOn()", ".fx.Config::"),
        ("User().isOn()", ".fx.model.User"),
        ("held.isOn()", ".fx.model.User"),
        ("Held.isOn()", ".fx.model.User"),
        ("this@App.isOn()", ".fx.App"),
    ] {
        let raw = chained(&format!("fun f(Held: User) = {chain}"));
        let written = (raw.calls.iter())
            .find(|call| call.callee == "isOn")
            .and_then(|call| call.receiver.as_deref());

        assert_eq!(written, Some(receiver), "{chain}");
    }
}

#[test]
fn the_value_a_prefix_operator_gives_has_no_type_the_walk_names() {
    for value in [
        "!user",
        "!this.held",
        "!User(held)",
        "-fx.other.User(held)",
        "-user!!",
        "-Config.DEFAULT",
    ] {
        let raw = chained(&format!(
            "fun f(user: User) {{\n    val value = {value};\n    value.isOn();\n    {value} and held;\n    \
             ({value}).isOn()\n}}"
        ));
        let receivers: Vec<(&str, Option<&str>)> = (raw.calls.iter())
            .filter(|call| matches!(call.callee.as_str(), "isOn" | "and"))
            .map(|call| (call.callee.as_str(), call.receiver.as_deref()))
            .collect();

        assert_eq!(
            receivers,
            [("isOn", Some("")), ("and", Some("")), ("isOn", Some(""))],
            "{value}"
        );
    }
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
        "val s = $$\"cost $${x} and $plain $${g({ \"${y}\" }, \"}\")} ${plain} $${g($$\"$${x}\")}\"\n",
        "val r = $$$\"\"\"\n",
        "    $$$x $${x} ${g()}\n",
        "\"\"\"\n",
        "fun after(): Int = g()\n",
        "fun g(): Int = 1\n",
    ));
    let calls = held_calls(&raw);
    let uses = held_uses(&raw);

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
    assert_eq!(calls, [("s", "g", 4), ("s", "g", 4), ("after", "g", 8)]);
    assert_eq!(
        uses,
        [
            ("s", "x", Access::Read, 4),
            ("s", "y", Access::Read, 4),
            ("s", "x", Access::Read, 4),
            ("r", "x", Access::Read, 6),
            ("after", "Int", Access::Type, 8),
            ("g", "Int", Access::Type, 9)
        ]
    );
}

/// The calls of a file: the symbol that holds each, the called name and the line.
fn held_calls(raw: &RawExtraction) -> Vec<(&str, &str, u32)> {
    (raw.calls.iter())
        .map(|call| {
            let holder = &raw.symbols[call.site_of.0 as usize];
            (holder.name.as_str(), call.callee.as_str(), call.line)
        })
        .collect()
}

/// The uses of a file: the symbol that holds each, the name, its access and the line.
fn held_uses(raw: &RawExtraction) -> Vec<(&str, &str, Access, u32)> {
    (raw.uses.iter())
        .map(|site| {
            let holder = &raw.symbols[site.site_of.0 as usize];
            (
                holder.name.as_str(),
                site.name.as_str(),
                site.access,
                site.line,
            )
        })
        .collect()
}

/// A shape the grammar misreads, from line 3 of a file on, and the definitions it holds.
type Misread = (&'static str, &'static [(&'static str, u32)]);

const MISREAD: [Misread; 15] = [
    (
        "fun f() {\n    val [a, b] = g()\n    g(a)\n    val [c, d] = g()\n    g(c)\n}\n",
        &[("f", 3)],
    ),
    (
        concat!(
            "/* a /* nested */ \"\"\" */\nfun f() {\n    for ([k, v] in g()) {}\n",
            "    g(\"\\\"\") { n, [k, v] -> k }\n    g { f: (Int) -> Int, [k, v] -> k }\n",
            "    g { m: Map<Int, (Int) -> Int>, (val k, val v) -> k }\n    g { n: Int, (val k, val v) -> k }\n",
            "    g { [k, v], n: Int -> k }\n}\nval s = \"\"\"text\"\"\"\n",
        ),
        &[("f", 4), ("s", 12)],
    ),
    (
        concat!(
            "fun f() {\n    (val a = first, val b) = g()\n    g(b)\n",
            "    (\n        val c = first,\n        val d\n    ) = g()\n}\n",
        ),
        &[("f", 3)],
    ),
    (
        "fun f(x: Any) = \"${when (x) { is Int if x > 1 -> 1; else -> 2 }}\"\n",
        &[("f", 3)],
    ),
    (
        "context(_: Raise<String>)\nprivate fun f() {}\ncontext(open: Raise<Int>) val x: Int get() = 1\n",
        &[("f", 3), ("x", 5)],
    ),
    (
        concat!(
            "fun f(block: context(Raise<String>) () -> Unit) {}\n",
            "val x: context(Int) (Int) -> Unit = {}\nval y: context(Int) List<Int>.() -> Unit = {}\n",
            "val z: () -> context(Int) () -> Unit = {}\n",
        ),
        &[("f", 3), ("x", 4), ("y", 5), ("z", 6)],
    ),
    (
        concat!(
            "fun f(x: Any) = when (x) {\n    is Int if x > 1 -> 1\n    !is String if x == y -> 2\n    else -> 3\n}\n",
            "fun g(x: Any) = when (x) { is Int, is Long if x > 1 -> 1; else -> 3 }\n",
        ),
        &[("f", 3), ("g", 8)],
    ),
    (
        "private var open = false\nfun f() {\n    open = true\n    if (!open) return\n}\n",
        &[("open", 3), ("f", 4)],
    ),
    (
        concat!(
            "fun f() {\n    val x = 1\n    get(\"/a\") { x }\n    val y = map get x\n    set(x, y)\n",
            "    val z = 1\n    set(z, x) { y }\n    val w = 1\n    set(\"w\") { y }\n}\n",
            "infix fun Int.get(x: Int) = 1\n",
        ),
        &[("f", 3), ("get", 13)],
    ),
    (
        "fun f() {\n    val in1 = g()\n    in1.close()\n    set_x()\n}\n",
        &[("f", 3)],
    ),
    (
        concat!(
            "class A {\n    var x: Int = 0\n        @p.Ann(\n            1,\n        )\n",
            "        // note\n        set\n    var y = 1\n",
            "    val z: Int\n        @Ann(\n            1,\n        )\n        get(): Int = 1\n}\n",
        ),
        &[("A", 3), ("A.x", 4), ("A.y", 10), ("A.z", 11)],
    ),
    ("class B(@all:Ann val x: Int)\n", &[("B", 3), ("B.x", 3)]),
    (
        "actual class B<T>\nactual constructor(actual val x: T) {}\n",
        &[("B", 3), ("B.x", 4)],
    ),
    (
        "fun <\n    T,\n> f(x: Map<\n    T,\n    List<Int>,\n    >) {}\n",
        &[("f", 3)],
    ),
    (
        "val x = \"\"\"k=\"\\\"v\\\"\"\"\"\"\nval y = \"\"\"\"v\"\"\"\"\"\n",
        &[("x", 3), ("y", 4)],
    ),
];

#[test]
fn a_shape_the_grammar_misreads_keeps_every_definition_of_its_file_at_its_line() {
    for (shape, definitions) in MISREAD {
        let source = format!("package p\n\n{shape}fun last() {{}}\n");
        let raw = extract(&source);
        let last = u32::try_from(shape.lines().count()).unwrap() + 3;
        let expected: Vec<(String, u32)> = definitions
            .iter()
            .chain(&[("last", last)])
            .map(|(name, line)| (format!("p.{name}"), *line))
            .collect();
        let found: Vec<(String, u32)> = names_and_lines(&raw)
            .into_iter()
            .map(|(name, line)| (name.to_owned(), line))
            .collect();

        assert_eq!(found, expected, "{shape}");
    }
}

#[test]
fn a_destructuring_its_repair_would_move_a_line_for_is_left() {
    let raw = extract(
        "package p\n\nfun before() {}\nfun f() {\n    (val\n        a, val b) = g()\n}\nfun last() {}\n",
    );

    assert_eq!(names_and_lines(&raw), [("p.before", 3)]);
}

#[test]
fn a_repaired_file_keeps_its_own_names_signatures_and_calls() {
    let raw = extract(concat!(
        "package p\n\nclass A {\n",
        "    /** Doc. */\n",
        "    context(_: Raise<String>)\n",
        "    fun open(final: Int): Int = final\n\n",
        "    fun f() {\n",
        "        val x = 1\n",
        "        get(\"/a\") { open(x) }\n",
        "        val y = map get x\n",
        "        this.open(y)\n",
        "        set_y()\n",
        "    }\n\n",
        "    fun g() {\n",
        "        val x = 1\n",
        "        by = 1\n",
        "    }\n\n",
        "    fun h() {\n",
        "        val z = 1\n",
        "        where = open(z)\n",
        "    }\n\n",
        "    fun i(block: context(Raise<String>) () -> Unit) {}\n\n",
        "    var j: Int = 0\n",
        "        @Ann(\n            1,\n        )\n        set\n",
        "}\nvar open = 0\nfun k() {\n    open = 1\n    if (open > 0) g()\n}\n",
    ));
    let calls = held_calls(&raw);

    assert_eq!(
        names_and_lines(&raw),
        [
            ("p.A", 3),
            ("p.A.open", 5),
            ("p.A.f", 8),
            ("p.A.g", 16),
            ("p.A.h", 21),
            ("p.A.i", 26),
            ("p.A.j", 28),
            ("p.open", 34),
            ("p.k", 35)
        ]
    );
    assert_eq!(
        symbol(&raw.symbols, "p.A.open").signature.as_deref(),
        Some("context(_: Raise<String>)\n    fun open(final: Int): Int")
    );
    assert_eq!(
        calls,
        [
            ("f", "get", 10),
            ("f", "open", 10),
            ("f", "get", 11),
            ("f", "open", 12),
            ("f", "set_y", 13),
            ("h", "open", 23),
            ("k", "g", 37)
        ]
    );
    let uses = held_uses(&raw);
    assert_eq!(
        uses,
        [
            ("open", "Raise", Access::Type, 5),
            ("open", "String", Access::Type, 5),
            ("open", "Int", Access::Type, 6),
            ("open", "Int", Access::Type, 6),
            ("f", "map", Access::Read, 11),
            ("g", "by", Access::Write, 18),
            ("h", "where", Access::Write, 23),
            ("i", "Raise", Access::Type, 26),
            ("i", "String", Access::Type, 26),
            ("i", "Unit", Access::Type, 26),
            ("j", "Int", Access::Type, 28),
            ("j", "Ann", Access::Type, 29),
            ("k", "open", Access::Write, 36),
            ("k", "open", Access::Read, 37)
        ]
    );
}

#[test]
fn a_repaired_guard_and_destructuring_keep_their_calls_and_uses() {
    let raw = extract(concat!(
        "package p\n\nfun f(x: Any) = when (x) {\n    is Foo if ready(x, LIMIT) -> run(x)\n    else -> stop()\n}\n",
        "fun g() {\n    val [a, b] = pair()\n    each { [k, v] -> k.put(v, a, b, rest) }\n",
        "    for ([m, n] in rows(SIZE)) m.take(n)\n    (val c, val d = left) = other(HERE)\n    c.run(d)\n}\n",
        "class H {\n    var h: Int = 0\n        @Kept(LIMIT) private set\n}\n",
    ));
    let calls = held_calls(&raw);
    let uses = held_uses(&raw);

    assert_eq!(
        calls,
        [
            ("f", "ready", 4),
            ("f", "run", 4),
            ("f", "stop", 5),
            ("g", "pair", 8),
            ("g", "each", 9),
            ("g", "put", 9),
            ("g", "rows", 10),
            ("g", "take", 10),
            ("g", "other", 11),
            ("g", "run", 12)
        ]
    );
    assert_eq!(
        uses,
        [
            ("f", "Any", Access::Type, 3),
            ("f", "Foo", Access::Type, 4),
            ("f", "LIMIT", Access::Read, 4),
            ("g", "rest", Access::Read, 9),
            ("g", "SIZE", Access::Read, 10),
            ("g", "HERE", Access::Read, 11),
            ("h", "Int", Access::Type, 15),
            ("h", "Kept", Access::Type, 16),
            ("h", "LIMIT", Access::Read, 16)
        ]
    );
}

#[test]
fn a_call_of_a_function_named_context_in_a_repaired_file_stays_a_call() {
    let raw = extract(concat!(
        "package p\n\nfun f(x: Any) {\n    context(x)\n    open(x)\n    context(x)\n    context(x)\n    run()\n",
        "    in1.close()\n    when {\n        x -> context(x)\n        (x == 1) -> run()\n    }\n",
        "    context(x)\n    val y = 1\n    context(Any::class)\n    val z = 1\n    context(run())\n    val w = 1\n",
        "    context(π)\n    val v = 1\n}\n",
        "context(x: Any) context(y: Any)\n@Ann(1)\npublic @Two open fun g() {}\n",
        "context(p.Older, Old<Int>)\nfun h() {}\n",
    ));
    let calls = held_calls(&raw);

    assert_eq!(
        names_and_lines(&raw),
        [("p.f", 3), ("p.g", 23), ("p.h", 26)]
    );
    assert_eq!(
        calls,
        [
            ("f", "context", 4),
            ("f", "open", 5),
            ("f", "context", 6),
            ("f", "context", 7),
            ("f", "run", 8),
            ("f", "close", 9),
            ("f", "context", 11),
            ("f", "run", 12),
            ("f", "context", 14),
            ("f", "context", 16),
            ("f", "context", 18),
            ("f", "run", 18),
            ("f", "context", 20)
        ]
    );
    assert!(held_uses(&raw).contains(&("f", "π", Access::Read, 20)));
}

#[test]
fn an_annotated_call_of_a_function_named_get_is_no_accessor_in_a_file_in_error() {
    let raw = extract(concat!(
        "annotation class Mark\nfun get() = 0\nfun probe() {\n    @Mark get()\n    @Mark get() == 1\n",
        "    @Mark get()::toString\n    val y = 1\n}\nfun broken() = \n",
    ));

    assert_eq!(
        names_and_lines(&raw),
        [("Mark", 1), ("get", 2), ("probe", 3), ("broken", 9)]
    );
    assert_eq!(
        held_calls(&raw),
        [
            ("probe", "get", 4),
            ("probe", "get", 5),
            ("probe", "get", 6)
        ]
    );
    assert_eq!(
        held_uses(&raw),
        [
            ("probe", "Mark", Access::Type, 4),
            ("probe", "Mark", Access::Type, 5),
            ("probe", "Mark", Access::Type, 6),
            ("probe", "toString", Access::Read, 6)
        ]
    );
}

#[test]
fn a_type_a_repair_leaves_out_is_a_use_of_the_declaration_that_names_it() {
    let raw = extract(concat!(
        "package p\n\nimport a.b.Far\ntypealias H = context(Skipped) () -> Unit\nclass A {\n",
        "    context(r: Raise<in E, a.b.Far>, _: other.Near, f: suspend (Int) -> Copy)\n",
        "    fun f() {}\n\n",
        "    fun g(block: context(Scope,\n        r: Outer.`Inner`) () -> Unit) {}\n\n",
        "    var j: Int = 0\n        @field:[One Two(SKIPPED)]\n        @Kept private set\n",
        "    var k: Int = 0\n        @field:Three(\n",
        "            SKIPPED, n = Four::class, m = Five(SKIPPED)) private set\n",
        "    val m: () -> context(Six) () -> Unit = {}\n    var n: Int = 0\n        @A set\n",
        "    var o: Int = 0\n        @B(\n            1) set\n    var q: Int = 10 @D set\n",
        "    init {\n        val l: context(Last) () -> Unit = {}\n    }\n",
        "}\nclass C(@all:Every val p: Int)\n",
    ));
    let left_out: Vec<(&str, &str, u32)> = raw
        .uses
        .iter()
        .map(|site| {
            assert_eq!(site.access, Access::Type);
            let holder = &raw.symbols[site.site_of.0 as usize];
            (holder.name.as_str(), site.name.as_str(), site.line)
        })
        .collect();

    assert_eq!(
        left_out,
        [
            ("f", "Raise", 6),
            ("f", "E", 6),
            ("f", "Far", 6),
            ("f", "Int", 6),
            ("f", "Copy", 6),
            ("g", "Scope", 9),
            ("g", "Inner", 10),
            ("g", "Unit", 10),
            ("j", "Int", 12),
            ("j", "One", 13),
            ("j", "Two", 13),
            ("j", "Kept", 14),
            ("k", "Int", 15),
            ("k", "Three", 16),
            ("k", "Four", 17),
            ("m", "Six", 18),
            ("m", "Unit", 18),
            ("n", "Int", 19),
            ("n", "A", 20),
            ("o", "Int", 21),
            ("o", "B", 22),
            ("q", "Int", 24),
            ("q", "D", 24),
            ("A", "Last", 26),
            ("A", "Unit", 26),
            ("C", "Every", 29),
            ("C", "Int", 29)
        ]
    );
    let signatures: Vec<Option<&str>> = ["j", "k", "n", "o", "q"]
        .iter()
        .map(|name| {
            symbol(&raw.symbols, &format!("p.A.{name}"))
                .signature
                .as_deref()
        })
        .collect();
    assert_eq!(
        signatures,
        [
            Some("var j: Int @Kept private set"),
            Some(
                "var k: Int @field:Three( SKIPPED, n = Four::class, m = Five(SKIPPED)) private set"
            ),
            Some("var n: Int @A set"),
            Some("var o: Int set"),
            Some("var q: Int set")
        ]
    );
}

#[test]
fn a_left_out_type_keeps_the_accessor_and_the_closure_that_hold_it_as_a_type_beside_it_does() {
    let raw = extract(concat!(
        "package p\n\nclass A {\n    var x: context(Zero) () -> Zero = make()\n",
        "        get() {\n            val a: context(One) () -> One = make()\n",
        "            run { val b: context(Two) () -> Two = make() }\n            return a\n        }\n",
        "        set(value) { val c: context(Three) () -> Three = value }\n",
        "    fun f() {\n        val d: context(Four) () -> Four = make()\n",
        "        run { val e: context(Five) () -> Five = make() }\n",
        "        val g: context(Six) () -> Six = make()\n    }\n}\n",
    ));
    let marks: Vec<_> = (raw.uses.iter().zip(held_uses(&raw)))
        .filter(|(site, _)| site.access == Access::Type)
        .map(|(site, (holder, name, _, line))| (holder, name, line, site.accessor, site.in_closure))
        .collect();
    let (getter, setter) = (Some(Accessor::Getter), Some(Accessor::Setter));
    let expected = [
        ("x", "Zero", 4, None, false),
        ("x", "One", 6, getter, false),
        ("x", "Two", 7, getter, true),
        ("x", "Three", 10, setter, false),
        ("f", "Four", 12, None, false),
        ("f", "Five", 13, None, true),
        ("f", "Six", 14, None, false),
    ];

    assert_eq!(
        marks,
        expected.map(|marks| [marks; 2]).concat(),
        "the copy leaves out the first of each two, and the grammar reads the second"
    );
}

#[test]
fn a_left_out_type_named_like_a_modifier_or_inside_a_nested_list_is_one_use() {
    let raw = extract(concat!(
        "package p\n\ncontext(a: context(Raise<String>) () -> Unit, b: suspend, c: List<out @Kept out>)\nfun f() {}\n",
        "class A {\n    var x: Int = 0\n        @suspend(1) set\n}\n",
    ));

    assert_eq!(
        held_uses(&raw),
        [
            ("f", "Raise", Access::Type, 3),
            ("f", "String", Access::Type, 3),
            ("f", "Unit", Access::Type, 3),
            ("f", "suspend", Access::Type, 3),
            ("f", "List", Access::Type, 3),
            ("f", "Kept", Access::Type, 3),
            ("f", "out", Access::Type, 3),
            ("x", "Int", Access::Type, 6),
            ("x", "suspend", Access::Type, 7)
        ]
    );
}

#[test]
fn a_repair_changes_nothing_the_grammar_reads_well_elsewhere_in_the_file() {
    let healthy = concat!(
        "package p\n\nimport a.b.C\n\nclass Read<T>(private val xs: Array<Array<Int>>) {\n",
        "    var p: Int = 0\n        get() = field\n        private set\n",
        "    var q: Int = 0\n        set(value) { field = value }\n",
        "    var m: Map<Int, Int> = p\n        set(value: Map<Int, Int>) { field = value }\n",
        "    var n: Int = 0\n        set(@Ann value: Int) { field = value }\n",
        "    val r: List<Int> get() = list\n",
        "    suspend fun run(f: suspend (Int) -> Unit, g: suspend (Int).() -> Unit, vararg data: Int) {}\n",
        "    @Ann open fun get(): Int = xs[0][1]\n",
        "    fun value(data: Data, inner: Int) = context(data) + run(xs[inner], data.value)\n",
        "    @get:Ann val s = 1\n",
        "    val made = context(xs)()\n    val paired = context(xs) to (made)\n",
        "    fun run() {\n        context(xs)\n        run()\n    }\n",
        "    @Ann(1, [2, 3]) fun noted() {}\n",
        "    fun kind(x: Any) = when (x) {\n",
        "        is Int -> if (x > 1) run() else kind(x)\n",
        "        else -> \"\"\"a \"$x\" ${kind(\"b\")}\"\"\"\n",
        "    }\n",
        "    fun tested(x: Any) {\n        if (x is Int) if (p > 1) run()\n",
        "        val b = x is Int; if (b) run()\n    }\n",
        "    fun cases() = when { xs[1] -> 3; else -> 4 }\n",
        "    fun compared() = when { (p == q) -> 1; else -> 4 }\n",
        "    fun pairs() { val (a, b) = pair(); each { (k, v), n -> k(v) }; f({ n -> (n) }, '\"') }\n",
        "    private class Holder<in V> internal constructor(val v: Int) where V : Any\n",
        "}\n",
    );
    let read = extract(healthy);
    let repaired = extract(&format!("{healthy}fun last() {{ val [a, b] = pair() }}\n"));

    assert_eq!(
        names_and_lines(&repaired)[read.symbols.len()..],
        [("p.last", 40)]
    );
    assert_eq!(
        held_calls(&repaired)[read.calls.len()..],
        [("last", "pair", 40)]
    );
    assert_eq!(repaired.uses.len(), read.uses.len());
    assert_eq!(repaired.symbols[..read.symbols.len()], read.symbols[..]);
    assert_eq!(repaired.calls[..read.calls.len()], read.calls[..]);
    assert_eq!(repaired.uses[..read.uses.len()], read.uses[..]);
    assert_eq!(repaired.package, read.package);
    assert_eq!(repaired.directives, read.directives);
    assert_eq!(read.directives.len(), 1);
}

#[test]
fn strings_nested_deep_in_each_other_do_not_exhaust_the_stack() {
    let raw = extract(&"\"${".repeat(50_000));

    assert_eq!(names_and_lines(&raw), []);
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
