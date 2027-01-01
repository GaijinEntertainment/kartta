//! What a PHP call on a value that another call returned records as its receiver: the path of calls that gives the
//! value. And the class that a function or a method records as its return type.

use kartta_lang::{Language, SymbolKind};
use kartta_lang_php::Php;

/// The receiver of the call of `m` in `body`, which runs in a method of `Suite` in the namespace `App`.
fn receiver(body: &str) -> Option<String> {
    receiver_in("class Suite extends Base", body)
}

fn receiver_in(class: &str, body: &str) -> Option<String> {
    let source = format!(
        "<?php\nnamespace App;\nuse Other\\Client;\nuse function Lib\\pick;\n{class} {{\n    private Pool $c;\n    \
         private $d;\n    public function run($a, Local $l) {{ {body} }}\n}}\n"
    );
    let raw = Php::new().extract(source.as_bytes());
    raw.calls
        .into_iter()
        .find(|call| call.callee == "m")
        .and_then(|call| call.receiver)
}

#[test]
fn a_call_on_a_returned_value_records_the_path_of_calls_to_it() {
    for (read, path) in [
        ("$this->f()", r"\App\Suite::f()"),
        ("$this?->f()", r"\App\Suite::f()"),
        ("self::f()", r"\App\Suite::f()"),
        ("STATIC::f()", r"\App\Suite::f()"),
        ("Client::f()", r"\Other\Client::f()"),
        ("(new Local)->f()", r"\App\Local::f()"),
        ("$l->f()", r"\App\Local::f()"),
        ("$this->c->f()", "->c::f()"),
        ("$this->f()->g()", r"\App\Suite::f()::g()"),
        ("$this->f()::g()", r"\App\Suite::f()::g()"),
        ("($this->f())->g()", r"\App\Suite::f()::g()"),
        ("f()", "f()"),
        (r"\Lib\f()", r"\Lib\f()"),
        ("pick()->g()", r"\Lib\pick()::g()"),
    ] {
        assert_eq!(
            receiver(&format!("{read}->m();")).as_deref(),
            Some(path),
            "{read}"
        );
    }
}

#[test]
fn a_call_on_a_value_that_no_path_names_records_none() {
    for read in [
        "$a->f()",
        "$a->f()->g()",
        "parent::f()",
        "$this->$a()",
        "$this->{f}()",
        "$this->c->d->f()",
        "$this->f(...)",
        "f(...)",
        "$this->f()()",
        "$this->f()[0]",
        "$this->f()->p",
        "$a()",
    ] {
        assert_eq!(
            receiver(&format!("{read}->m();")).as_deref(),
            Some(""),
            "{read}"
        );
    }
}

#[test]
fn a_path_holds_sixteen_calls_at_most() {
    let chain = |calls| format!("$this{}", "->f()".repeat(calls));
    let path = format!(r"\App\Suite{}", "::f()".repeat(16));

    assert_eq!(
        receiver(&format!("{}->m();", chain(16))),
        Some(path.clone())
    );
    assert_eq!(
        receiver(&format!("{}->m();", chain(17))).as_deref(),
        Some("")
    );
    assert_eq!(
        receiver(&format!("$v = {}; $v->m();", chain(16))),
        Some(format!("{path}|$v"))
    );
    assert_eq!(
        receiver(&format!("$v = {}; $v->f()->m();", chain(16))).as_deref(),
        Some("")
    );
}

#[test]
fn a_variable_holds_the_path_of_the_call_that_set_it_up_to_the_next_write() {
    for (body, recorded) in [
        ("$v = $this->f(); $v->m();", r"\App\Suite::f()|$v"),
        ("$v = $this->f(); $v::m();", r"\App\Suite::f()|$v"),
        ("$v = $this->f(); $v->m(); $v = 1;", r"\App\Suite::f()|$v"),
        ("$v = $this->f(); $v = 1; $v->m();", "$v"),
        (
            "$v = $this->f(); $v = $v->g(); $v->m();",
            r"\App\Suite::f()::g()|$v",
        ),
        ("$v = $this->f(); $v->g()->m();", r"\App\Suite::f()::g()"),
        ("$v = $a->f(); $v->m();", "$v"),
    ] {
        assert_eq!(receiver(body).as_deref(), Some(recorded), "{body}");
    }
}

#[test]
fn an_untyped_property_holds_the_path_of_the_call_that_sets_it() {
    assert_eq!(
        receiver("$this->d = $l->f(); $this->d->m();").as_deref(),
        Some(r"\App\Local::f()")
    );
}

#[test]
fn a_path_starts_at_the_trait_or_the_unnamed_class_around_the_call() {
    let of_the_trait = receiver_in("trait Shared", "$this->f()->m();");
    let of_its_parent = receiver_in("trait Shared", "parent::f()->m();");
    let unnamed = receiver("return new class { function g() { $this->f()->m(); } };");

    assert_eq!(of_the_trait.as_deref(), Some(r"\App\Shared::f()"));
    assert_eq!(of_its_parent.as_deref(), Some(""));
    assert_eq!(unnamed.as_deref(), Some(r"\App\{run}::f()"));
    assert_eq!(
        receiver("$v = new class { function f() {} }; $v->f()->m();").as_deref(),
        Some(r"\App\{run·v}::f()")
    );
}

/// The value types of the one function or method that `declaration` writes, in the namespace `App`.
fn returned(declaration: &str) -> Vec<String> {
    let source = format!("<?php\nnamespace App;\nuse Other\\Client;\n{declaration}\n");
    let raw = Php::new().extract(source.as_bytes());
    (raw.symbols.into_iter())
        .filter(|symbol| matches!(symbol.kind, SymbolKind::Function | SymbolKind::Method))
        .flat_map(|symbol| symbol.value_types)
        .collect()
}

#[test]
fn a_method_records_the_one_class_that_its_return_type_names() {
    for (declared, class) in [
        ("Local", r"\App\Local"),
        ("Client", r"\Other\Client"),
        (r"\Exception", r"\Exception"),
        ("?Local", r"\App\Local"),
        ("Local|null", r"\App\Local"),
        ("Local|false", r"\App\Local"),
        ("self", r"\App\Suite"),
        ("?SELF", r"\App\Suite"),
        ("parent", r"\App\Base"),
        ("static", "static"),
        ("?static", "static"),
        ("static|null", "static"),
        ("Static", "static"),
    ] {
        let method =
            format!("class Suite extends Base {{ public function &f($a): {declared} {{}} }}");
        assert_eq!(returned(&method), [class], "{declared}");
    }
    for declared in [
        "int",
        "mixed",
        "void",
        "object",
        "Local|Client",
        "Local&Client",
    ] {
        let method = format!("class Suite {{ function f(): {declared} {{}} }}");
        assert_eq!(returned(&method), [""; 0], "{declared}");
    }
}

#[test]
fn a_trait_s_method_and_a_function_record_a_return_type_that_any_file_can_read() {
    for (declaration, class) in [
        ("trait T { function f(): Local {} }", r"\App\Local"),
        ("trait T { function f(): static {} }", "static"),
        ("interface I { function f(): self; }", r"\App\I"),
        ("enum E { static function f(): self {} }", r"\App\E"),
        ("function f(): ?Local {}", r"\App\Local"),
    ] {
        assert_eq!(returned(declaration), [class], "{declaration}");
    }
    for declaration in [
        "trait T { function f(): self {} }",
        "trait T { function f(): parent {} }",
        "class C { function f(): parent {} }",
        "function f() {}",
        "function f(): int {}",
    ] {
        assert_eq!(returned(declaration), [""; 0], "{declaration}");
    }
}
