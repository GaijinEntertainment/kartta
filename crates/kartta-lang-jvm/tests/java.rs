//! What a Java file extracts to: its symbols, their names, owners, kinds and exports, and where the doc comment of a
//! definition starts, its calls and its uses; and the files its imports include, and what its path says it is.
#![expect(
    clippy::panic,
    reason = "clippy's allow-panic-in-tests covers #[test] functions and #[cfg(test)] modules, and the lookup \
              helpers of an integration test crate are neither; a failed lookup is the assertion"
)]

use kartta_lang::{
    Access, Extraction, Language, MemoryRepository, RawExtraction, Receiver, Symbol, SymbolKind,
};
use kartta_lang_jvm::Java;

const SAMPLE: &str = r#"package fx.app;

import java.util.List;

/** A greeter. */
public class Greeter extends Base implements Speaker, Comparable<Greeter> {
    private final List<String> names = List.of(), more;
    protected static int count;
    int packaged;

    public Greeter(String first) {}

    public void greet(String who, Object... rest) {}

    private static int helper(int a, int b) { return a + b; }

    void quiet() {}

    static class Inner {
        public void run() {}
    }

    void local() {
        class Local { void hidden() {} }
        Runnable r = new Runnable() { public void run() {} };
    }
}

interface Speaker {
    String NAME = "speaker";
    void speak();
    private void secret() {}
}

enum Color {
    RED, GREEN { void shade() {} };
    public Color next() { return RED; }
}

record Point(int x, int y) {
    Point {}
}

@interface Marker {
    String value() default "";
}
"#;

fn extract(source: &str) -> RawExtraction {
    Java::new().extract(source.as_bytes())
}

#[test]
fn a_call_inside_a_lambda_is_marked_and_one_in_a_method_body_is_not() {
    let raw = extract(
        r#"class Service {
    int direct() {
        return parse("a");
    }

    Runnable deferred() {
        return () -> parse("b");
    }

    void handler(java.util.List<String> items) {
        items.forEach(item -> parse(item));
    }

    Runnable field = () -> parse("d");

    int parse(String s) { return s.length(); }
}
"#,
    );
    let marked: Vec<(&str, &str, u32, bool)> = (raw.calls.iter())
        .filter(|call| matches!(call.callee.as_str(), "parse" | "forEach"))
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
            ("field", "parse", 14, true),
        ]
    );
}

#[test]
fn a_use_inside_a_lambda_is_marked_and_one_in_a_method_body_is_not() {
    let raw = extract(
        r"class Service {
    int count;

    int direct() {
        return this.count;
    }

    Runnable deferred() {
        return () -> this.count = 2;
    }

    java.util.function.IntSupplier field = () -> count;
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
            ("field", 12, true)
        ]
    );
}

#[test]
fn a_call_in_an_anonymous_class_method_stays_with_the_enclosing_method_unmarked() {
    let raw = extract(
        "class S {\n  void local() {\n    Runnable r = new Runnable() {\n      public void run() { parse(1); }\n    \
         };\n    parse(2);\n  }\n}\n",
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

fn symbol<'r>(symbols: &'r [Symbol], qualified: &str) -> &'r Symbol {
    symbols
        .iter()
        .find(|symbol| symbol.qualified_name == qualified)
        .unwrap_or_else(|| panic!("no symbol {qualified}"))
}

#[test]
fn every_member_of_a_type_is_qualified_by_the_package_and_the_types_around_it() {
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
            ("fx.app.Greeter.names", SymbolKind::Field, Some("Greeter")),
            ("fx.app.Greeter.more", SymbolKind::Field, Some("Greeter")),
            ("fx.app.Greeter.count", SymbolKind::Field, Some("Greeter")),
            (
                "fx.app.Greeter.packaged",
                SymbolKind::Field,
                Some("Greeter")
            ),
            (
                "fx.app.Greeter.Greeter",
                SymbolKind::Method,
                Some("Greeter")
            ),
            ("fx.app.Greeter.greet", SymbolKind::Method, Some("Greeter")),
            ("fx.app.Greeter.helper", SymbolKind::Method, Some("Greeter")),
            ("fx.app.Greeter.quiet", SymbolKind::Method, Some("Greeter")),
            ("fx.app.Greeter.Inner", SymbolKind::Class, Some("Greeter")),
            (
                "fx.app.Greeter.Inner.run",
                SymbolKind::Method,
                Some("Inner")
            ),
            ("fx.app.Greeter.local", SymbolKind::Method, Some("Greeter")),
            ("fx.app.Speaker", SymbolKind::Interface, None),
            ("fx.app.Speaker.NAME", SymbolKind::Field, Some("Speaker")),
            ("fx.app.Speaker.speak", SymbolKind::Method, Some("Speaker")),
            ("fx.app.Speaker.secret", SymbolKind::Method, Some("Speaker")),
            ("fx.app.Color", SymbolKind::Enum, None),
            ("fx.app.Color.RED", SymbolKind::EnumVariant, Some("Color")),
            ("fx.app.Color.GREEN", SymbolKind::EnumVariant, Some("Color")),
            ("fx.app.Color.next", SymbolKind::Method, Some("Color")),
            ("fx.app.Point", SymbolKind::Class, None),
            ("fx.app.Point.x", SymbolKind::Field, Some("Point")),
            ("fx.app.Point.y", SymbolKind::Field, Some("Point")),
            ("fx.app.Point.Point", SymbolKind::Method, Some("Point")),
            ("fx.app.Marker", SymbolKind::Interface, None),
            ("fx.app.Marker.value", SymbolKind::Method, Some("Marker")),
        ]
    );
    assert_eq!(raw.package.as_deref(), Some("fx.app"));
}

#[test]
fn a_member_is_exported_where_code_outside_its_package_can_name_it() {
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
            "fx.app.Greeter",
            "fx.app.Greeter.count",
            "fx.app.Greeter.Greeter",
            "fx.app.Greeter.greet",
            "fx.app.Greeter.Inner.run",
            "fx.app.Speaker.NAME",
            "fx.app.Speaker.speak",
            "fx.app.Color.RED",
            "fx.app.Color.GREEN",
            "fx.app.Color.next",
            "fx.app.Marker.value",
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

    assert_eq!(counts("fx.app.Greeter.helper"), (2, 2));
    assert_eq!(counts("fx.app.Greeter.greet"), (1, u8::MAX));
    assert_eq!(counts("fx.app.Greeter.quiet"), (0, 0));
}

#[test]
fn a_declaration_keeps_its_text_up_to_its_body_as_its_signature() {
    let raw = extract(SAMPLE);
    let signature = |qualified| symbol(&raw.symbols, qualified).signature.as_deref();

    assert_eq!(
        signature("fx.app.Greeter"),
        Some("public class Greeter extends Base implements Speaker, Comparable<Greeter>")
    );
    assert_eq!(
        signature("fx.app.Greeter.more"),
        Some("private final List<String> more")
    );
    assert_eq!(
        signature("fx.app.Greeter.greet"),
        Some("public void greet(String who, Object... rest)")
    );
    assert_eq!(signature("fx.app.Point.x"), Some("int x"));
}

#[test]
fn a_symbol_spans_its_declaration_from_its_doc_comment_s_next_line() {
    let raw = extract(SAMPLE);
    let greeter = symbol(&raw.symbols, "fx.app.Greeter");

    assert_eq!((greeter.line, greeter.end_line), (6, 27));
    let lines: Vec<&[u8]> = SAMPLE.lines().map(str::as_bytes).collect();
    assert_eq!(
        Java::new().doc_comments().first_line(&lines, greeter.line),
        5
    );
}

#[test]
fn a_file_without_a_package_qualifies_by_its_types_alone() {
    let raw = extract("class A { void f() {} }");
    let names: Vec<&str> = raw
        .symbols
        .iter()
        .map(|symbol| symbol.qualified_name.as_str())
        .collect();

    assert_eq!(names, ["A", "A.f"]);
    assert_eq!(raw.package, None);
}

#[test]
fn a_generated_banner_marks_every_symbol_generated() {
    let generated = extract(
        "// Generated by the protocol buffer compiler.  DO NOT EDIT!\npackage p;\nclass A {}\n",
    );
    let written = extract("package p;\n// DO NOT EDIT\nclass A {}\n");

    assert!(generated.symbols[0].flags.is_generated());
    assert!(!written.symbols[0].flags.is_generated());
}

#[test]
fn java_claims_its_files_in_any_case_and_names_its_family() {
    let java = Java::new();

    assert!(java.claims("src/A.java"));
    assert!(java.claims("SRC/A.JAVA"));
    assert!(!java.claims("src/A.jav"));
    assert_eq!((java.name(), java.family()), ("java", "jvm"));
    assert!(java.fingerprint().starts_with(b"kartta-lang-jvm "));
}

fn resolve(source: &str, path: &str, files: &[&str]) -> Extraction {
    let java = Java::new();
    let repository = MemoryRepository::new::<&str, &str>([]).with_paths(files);
    let resolver = java.resolver(&repository);
    resolver.resolve(java.extract(source.as_bytes()), path, &repository)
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

const IMPORTS: &str = "package fx.app;
import fx.model.User;
import fx.model.Outer.Inner;
import static fx.util.Strings.join;
import static fx.util.Strings.*;
import fx.service.*;
import java.util.List;
class App {}
";

const TREE: &[&str] = &[
    "core/src/main/java/fx/app/App.java",
    "core/src/main/java/fx/model/User.java",
    "core/src/main/java/fx/model/Outer.java",
    "core/src/main/java/fx/util/Strings.java",
    "core/src/main/java/fx/service/Mail.java",
    "core/src/main/java/fx/service/Sms.java",
    "core/src/main/java/fx/service/notes.txt",
    "other/src/main/java/fx/model/User.java",
];

#[test]
fn an_import_of_a_type_includes_the_file_its_package_and_name_place_under_the_source_root() {
    let extraction = resolve(IMPORTS, TREE[0], TREE);

    assert_eq!(
        includes(&extraction),
        [
            "core/src/main/java/fx/model/User.java",
            "core/src/main/java/fx/model/Outer.java",
            "core/src/main/java/fx/util/Strings.java",
            "core/src/main/java/fx/util/Strings.java",
            "core/src/main/java/fx/service/Mail.java",
            "core/src/main/java/fx/service/Sms.java",
        ]
    );
    assert_eq!(imports(&extraction), ["java.util.List"]);
}

#[test]
fn a_type_outside_the_source_root_is_the_copy_nearest_the_importing_file() {
    let tree = [
        "app/src/fx/app/App.java",
        "lib/a/fx/model/User.java",
        "app/b/fx/model/User.java",
    ];
    let tied = [
        "app/src/fx/app/App.java",
        "lib/a/fx/model/User.java",
        "lib/b/fx/model/User.java",
    ];

    assert_eq!(
        includes(&resolve(
            "package fx.app;\nimport fx.model.User;\n",
            tree[0],
            &tree
        )),
        ["app/b/fx/model/User.java"]
    );
    assert_eq!(
        includes(&resolve(
            "package fx.app;\nimport fx.model.User;\n",
            tied[0],
            &tied
        )),
        [""; 0]
    );
}

#[test]
fn a_package_may_name_a_segment_in_upper_case() {
    let tree = [
        "src/fx/Game/Game.java",
        "src/fx/Game/Common.java",
        "src/fx/Vr/Vr.java",
    ];
    let extraction = resolve("package fx.Vr;\nimport fx.Game.Common;\n", tree[2], &tree);

    assert_eq!(includes(&extraction), ["src/fx/Game/Common.java"]);
}

#[test]
fn a_file_whose_directories_leave_its_package_takes_the_nearest_file_of_the_type_s_name() {
    let tree = [
        "bundle/src/Main.java",
        "bundle/src/Billing.java",
        "lib/play/Store.java",
        "lib/stub/Store.java",
        "lib/List.java",
    ];
    let source = "package fx.app;\nimport fx.billing.Billing;\nimport fx.store.Store;\nimport java.util.List;\n";
    let placed = resolve(
        source,
        "src/fx/app/Main.java",
        &["src/fx/app/Main.java", "src/fx/List.java"],
    );

    let extraction = resolve(source, tree[0], &tree);

    assert_eq!(
        includes(&extraction),
        ["bundle/src/Billing.java", "lib/List.java"]
    );
    assert_eq!(imports(&extraction), ["fx.store.Store"]);
    assert_eq!(
        imports(&placed),
        ["fx.billing.Billing", "fx.store.Store", "java.util.List"]
    );
}

#[test]
fn a_file_of_a_test_source_set_or_a_test_class_s_name_is_test_code() {
    let is_test = |path| {
        resolve("class A {}", path, &[path]).symbols[0]
            .flags
            .is_test()
    };

    for path in [
        "core/src/test/java/fx/A.java",
        "app/src/androidTest/java/fx/A.java",
        "src/fx/ATest.java",
        "src/fx/ATests.java",
        "src/fx/ATestCase.java",
        "src/fx/TestA.java",
        "src/fx/ATest.JAVA",
    ] {
        assert!(is_test(path), "{path}");
    }
    for path in [
        "core/src/main/java/fx/A.java",
        "src/fx/Contest.java",
        "src/testing/A.java",
    ] {
        assert!(!is_test(path), "{path}");
    }
}

const CALLS: &str = r#"package fx.app;

import fx.model.User;
import static fx.util.Strings.join;
import static fx.util.Strings.pad;
import static fx.util.Other.pad;

public class App extends Base {
    private User owner;
    private int count;

    public App() {
        super(1);
    }

    App(int n) {
        this();
    }

    void run(User user, Object o) {
        user.save();
        owner.save();
        this.count = 2;
        count++;
        join("a");
        pad("b");
        Strings.trim("c");
        helper().go();
        inherited.go();
        new User();
        Object k = Service.class;
        if (o instanceof User) {}
        User cast = (User) o;
        user
            .save();
    }

    User helper() { return owner; }
}
"#;

#[test]
fn a_call_names_the_type_it_is_written_on_from_the_root_and_counts_its_object_among_its_arguments()
{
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
            ("Base", Some("super"), 13, 1),
            ("App", Some("this"), 17, 0),
            ("save", Some(".fx.model.User"), 21, 1),
            ("save", Some(".fx.model.User"), 22, 1),
            ("join", Some(".fx.util.Strings"), 25, 2),
            ("trim", Some(".fx.app.Strings"), 27, 2),
            ("go", Some(""), 28, 1),
            ("helper", None, 28, 0),
            ("go", Some("->inherited"), 29, 1),
            ("User", None, 30, 0),
            ("save", Some(".fx.model.User"), 35, 1),
        ]
    );
}

#[test]
fn a_field_holds_the_class_its_type_names_from_the_root() {
    let raw = extract(CALLS);

    assert_eq!(
        symbol(&raw.symbols, "fx.app.App.owner").value_types,
        [".fx.model.User"]
    );
    assert_eq!(
        symbol(&raw.symbols, "fx.app.App.count").value_types,
        Vec::<String>::new()
    );
}

#[test]
fn fields_and_types_a_body_names_are_uses() {
    let raw = extract(CALLS);
    let uses: Vec<(&str, &Receiver, Access, u32)> = raw
        .uses
        .iter()
        .filter(|site| site.line >= 22 && site.line <= 33)
        .map(|site| (site.name.as_str(), &site.receiver, site.access, site.line))
        .collect();

    assert_eq!(
        uses,
        [
            ("owner", &Receiver::Bare, Access::Read, 22),
            ("count", &Receiver::Own, Access::Write, 23),
            ("count", &Receiver::Bare, Access::Update, 24),
            ("Strings", &Receiver::Bare, Access::Read, 27),
            ("inherited", &Receiver::Bare, Access::Read, 29),
            ("Object", &Receiver::Bare, Access::Type, 31),
            ("Service", &Receiver::Bare, Access::Type, 31),
            ("User", &Receiver::Bare, Access::Type, 32),
            ("User", &Receiver::Bare, Access::Type, 33),
            ("User", &Receiver::Bare, Access::Type, 33),
        ]
    );
}

#[test]
fn a_field_read_through_super_is_a_use_of_the_base_class_s_field() {
    let raw = extract(
        "package fx;\n\nclass B extends A {\n    int x;\n    void f() { super.x = 1; this.x = 2; }\n}\n",
    );
    let uses: Vec<(&str, &Receiver, Access)> = raw
        .uses
        .iter()
        .filter(|site| site.name == "x")
        .map(|site| (site.name.as_str(), &site.receiver, site.access))
        .collect();

    assert_eq!(
        uses,
        [
            ("x", &Receiver::Path("A".to_owned()), Access::Write),
            ("x", &Receiver::Own, Access::Write),
        ]
    );
}

#[test]
fn a_lambda_parameter_shadows_a_field_only_inside_its_lambda() {
    let raw = extract(concat!(
        "package fx;\n",
        "\n",
        "import fx.model.User;\n",
        "\n",
        "class A {\n",
        "    User owner;\n",
        "    void f(java.util.List<User> users) {\n",
        "        users.forEach(owner -> owner.save());\n",
        "        owner.save();\n",
        "    }\n",
        "}\n",
    ));
    let saves: Vec<(Option<&str>, u32)> = raw
        .calls
        .iter()
        .filter(|call| call.callee == "save")
        .map(|call| (call.receiver.as_deref(), call.line))
        .collect();

    assert_eq!(saves, [(Some(""), 8), (Some(".fx.model.User"), 9)]);
}

#[test]
fn a_call_through_a_pattern_variable_names_its_type_and_one_through_super_names_the_field() {
    let raw = extract(concat!(
        "package fx;\n",
        "\n",
        "import fx.model.User;\n",
        "\n",
        "class B extends A {\n",
        "    void f(Object o) {\n",
        "        if (o instanceof User u && u.valid()) {}\n",
        "        switch (o) { case User v -> v.save(); default -> {} }\n",
        "        super.owner.save();\n",
        "    }\n",
        "}\n",
    ));
    let calls: Vec<(&str, Option<&str>, u32)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.receiver.as_deref(), call.line))
        .collect();

    assert_eq!(
        calls,
        [
            ("valid", Some(".fx.model.User"), 7),
            ("save", Some(".fx.model.User"), 8),
            ("save", Some("->owner"), 9),
        ]
    );
}

#[test]
fn a_type_name_two_classes_declare_names_the_one_nearest_the_call() {
    let raw = extract(concat!(
        "package fx;\n",
        "\n",
        "class A {\n",
        "    static class Inner {}\n",
        "}\n",
        "\n",
        "class B {\n",
        "    static class Inner {}\n",
        "    void f() {\n",
        "        Inner.make();\n",
        "    }\n",
        "}\n",
    ));
    let calls: Vec<(&str, Option<&str>)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.receiver.as_deref()))
        .collect();

    assert_eq!(calls, [("make", Some(".fx.B.Inner"))]);
}

#[test]
fn a_type_written_from_its_package_is_a_use_only_where_its_simple_name_names_that_type() {
    let raw = extract(concat!(
        "package fx;\n",
        "\n",
        "import fx.model.User;\n",
        "\n",
        "class A {\n",
        "    okhttp3.Headers headers;\n",
        "    fx.Local local;\n",
        "    fx.model.User user;\n",
        "}\n",
    ));
    let names: Vec<&str> = raw.uses.iter().map(|site| site.name.as_str()).collect();

    assert_eq!(names, ["Local", "User"]);
}

#[test]
fn a_call_on_a_field_named_in_upper_case_goes_through_the_field_s_type() {
    let raw = extract(concat!(
        "package fx;\n",
        "\n",
        "import fx.model.User;\n",
        "\n",
        "class A {\n",
        "    static final User OWNER = null;\n",
        "    void f() {\n",
        "        OWNER.save();\n",
        "        Strings.join();\n",
        "    }\n",
        "}\n",
    ));
    let calls: Vec<(&str, Option<&str>)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.receiver.as_deref()))
        .collect();

    assert_eq!(
        calls,
        [
            ("save", Some(".fx.model.User")),
            ("join", Some(".fx.Strings"))
        ]
    );
}

#[test]
fn a_type_written_from_its_package_as_a_call_s_object_is_checked_whole() {
    let raw = extract(concat!(
        "package fx;\n",
        "\n",
        "import fx.other.User;\n",
        "\n",
        "class A {\n",
        "    void f() {\n",
        "        fx.model.User.of();\n",
        "        fx.other.User.of();\n",
        "    }\n",
        "}\n",
    ));
    let uses: Vec<(&str, u32)> = raw
        .uses
        .iter()
        .map(|site| (site.name.as_str(), site.line))
        .collect();

    assert_eq!(uses, [("User", 8)]);
}

#[test]
fn a_call_on_a_constant_a_type_declares_goes_through_the_constant_s_type() {
    let raw = extract(concat!(
        "package fx;\n",
        "\n",
        "import fx.model.User;\n",
        "\n",
        "class Config {\n",
        "    static final User DEFAULT = null;\n",
        "}\n",
        "\n",
        "class A {\n",
        "    void f() {\n",
        "        Config.DEFAULT.save();\n",
        "    }\n",
        "}\n",
    ));
    let calls: Vec<(&str, Option<&str>)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.receiver.as_deref()))
        .collect();
    let uses: Vec<(&str, u32)> = raw
        .uses
        .iter()
        .map(|site| (site.name.as_str(), site.line))
        .filter(|&(_, line)| line == 11)
        .collect();

    assert_eq!(calls, [("save", Some(".fx.model.User"))]);
    assert_eq!(uses, [("DEFAULT", 11), ("Config", 11)]);
}

#[test]
fn a_member_type_of_another_class_does_not_shadow_an_imported_type() {
    let raw = extract(concat!(
        "package fx;\n",
        "\n",
        "import fx.model.User;\n",
        "\n",
        "class Other {\n",
        "    static class User {}\n",
        "}\n",
        "\n",
        "class App {\n",
        "    void f(User user) {\n",
        "        user.save();\n",
        "    }\n",
        "}\n",
    ));
    let calls: Vec<(&str, Option<&str>)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.receiver.as_deref()))
        .collect();

    assert_eq!(calls, [("save", Some(".fx.model.User"))]);
}

const TYPED: &str = r"package fx.app;

import java.util.Map;
import fx.model.Box;
import fx.model.Pair;

public class Holder<T> {
    private Box<Boolean> flag;
    private Box<T> own;

    <U> void run(Box<java.lang.String> named, Box<?> any, Box<U> each, Pair<U, String> pair) {
        Box<Map.Entry<String, Integer>> entry = null;
        named.get();
        any.get();
        each.get();
        pair.get();
        entry.get();
        flag.get();
        own.get();
        flag.open = true;
    }
}
";

#[test]
fn a_receiver_keeps_the_type_arguments_its_declaration_names_alike_in_any_scope() {
    let raw = extract(TYPED);
    let receivers: Vec<(&str, Option<&str>)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.receiver.as_deref()))
        .collect();

    assert_eq!(
        receivers,
        [
            ("get", Some(".fx.model.Box<String>")),
            ("get", Some(".fx.model.Box")),
            ("get", Some(".fx.model.Box")),
            ("get", Some(".fx.model.Pair<?,String>")),
            ("get", Some(".fx.model.Box<Entry<String,Integer>>")),
            ("get", Some(".fx.model.Box<Boolean>")),
            ("get", Some(".fx.model.Box")),
        ]
    );
    assert_eq!(
        symbol(&raw.symbols, "fx.app.Holder.flag").value_types,
        [".fx.model.Box"]
    );
    let open = raw.uses.iter().find(|site| site.name == "open");
    assert_eq!(
        open.map(|site| &site.receiver),
        Some(&Receiver::Path("Box".to_owned()))
    );
}

#[test]
fn a_type_test_narrows_the_receiver_it_names_on_the_right_of_its_and() {
    let raw = extract(concat!(
        "package fx;\n",
        "\n",
        "class Reader {\n",
        "    Source held;\n",
        "    void f(Source source) {\n",
        "        if (source instanceof TextSource && source.read()) {}\n",
        "        if (source != null && source instanceof TextSource\n",
        "            && source.read()) {}\n",
        "        if (held instanceof TextSource && held.read()) {}\n",
        "        source.read();\n",
        "        if (source.read() && source instanceof TextSource) {}\n",
        "        if (source instanceof TextSource || source.read()) {}\n",
        "        if (source instanceof TextSource && source.open) {}\n",
        "        if (held instanceof TextSource && any(held -> held.read())) {}\n",
        "        if ((source instanceof TextSource) && source.read()) {}\n",
        "        if (source instanceof TextSource && (source = null) == null && source.read()) {}\n",
        "    }\n",
        "}\n",
    ));
    let calls: Vec<(&str, Option<&str>, u32)> = (raw.calls.iter())
        .map(|call| (call.callee.as_str(), call.receiver.as_deref(), call.line))
        .collect();

    assert_eq!(
        calls,
        [
            ("read", Some(".fx.TextSource"), 6),
            ("read", Some(".fx.TextSource"), 8),
            ("read", Some(".fx.TextSource"), 9),
            ("read", Some(".fx.Source"), 10),
            ("read", Some(".fx.Source"), 11),
            ("read", Some(".fx.Source"), 12),
            ("any", None, 14),
            ("read", Some(""), 14),
            ("read", Some(".fx.TextSource"), 15),
            ("read", Some(".fx.Source"), 16),
        ]
    );
    let open = raw.uses.iter().find(|site| site.name == "open");
    assert_eq!(
        open.map(|site| &site.receiver),
        Some(&Receiver::Path("Source".to_owned()))
    );
}

#[test]
fn a_call_in_a_chain_takes_the_line_of_its_name() {
    let raw = extract(
        "class Chain {
  void multi() {
    make()
      .stage()
      .new Inner();
  }
}
",
    );

    let lines: Vec<(&str, u32)> = (raw.calls.iter())
        .map(|call| (call.callee.as_str(), call.line))
        .collect();
    assert_eq!(lines, [("Inner", 5), ("stage", 4), ("make", 3)]);
}
