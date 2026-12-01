//! What a Kotlin file extracts to: its symbols, their names, owners, kinds and exports, their signatures and argument
//! counts, and where the doc comment of a definition starts.
#![expect(
    clippy::panic,
    reason = "clippy's allow-panic-in-tests covers #[test] functions and #[cfg(test)] modules, and the lookup \
              helpers of an integration test crate are neither; a failed lookup is the assertion"
)]

use kartta_lang::{Language, RawExtraction, Symbol, SymbolKind};
use kartta_lang_jvm::Kotlin;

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
fn a_type_names_the_types_it_extends_from_the_root() {
    let raw = extract(SAMPLE);

    assert_eq!(
        symbol(&raw.symbols, "fx.app.Greeter").parents,
        ["fx.app.Base", "fx.app.Speaker"]
    );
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
