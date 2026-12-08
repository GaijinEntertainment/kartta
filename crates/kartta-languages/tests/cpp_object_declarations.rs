//! What a C++ object declared with an initializer in parentheses or braces calls: its class's constructor, else the
//! class, where a `new` of the class calls the class. An object declared with no initializer calls them too, and
//! narrows no call through a parent. A braced construction, `T{...}`, calls what `T(...)` calls.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};
use tempfile::TempDir;

const CONSTRUCTIONS: &str = "namespace lib
{
struct Other
{
\tOther(int) {}
};
struct Third
{
\tThird(int) {}
};
struct Fourth
{
\tFourth(int) {}
};
struct Plain
{
\tint at;
};
struct Fifth
{
\tFifth() {}
};
struct Sixth
{
\tSixth(int) {}
};
struct Seventh
{
\tSeventh(int) {}
};
}

struct Holder
{
\tlib::Seventh member{7};
};

void stack() { lib::Other b(2); }
void brace() { lib::Third c{3}; }
void heap() { auto *d = new lib::Fourth(4); }
void plain() { lib::Plain e{}; }
void bare() { lib::Fifth f; }
void misread() { lib::Sixth g(at); }
";

const DISPATCH: &str = "class Base
{
public:
\tvirtual void run();
};
class Left : public Base
{
public:
\tvoid run() override;
};
class Right : public Base
{
public:
\tvoid run() override;
};

void declared(Base *b) { Left l; b->run(); }
void braced(Base *b) { Left l{}; b->run(); }
";

const BRACED: &str = "struct Flat
{
\tint a;
};
struct Made
{
\tMade(int) {}
};
class Base
{
public:
\tvirtual void run();
};
class Left : public Base
{
public:
\tvoid run() override;
};
class Right : public Base
{
public:
\tvoid run() override;
};

void flat_braced() { Flat{}; }
void flat_parenthesized() { Flat(); }
void made_braced() { take(Made{1}); }
void made_parenthesized() { take(Made(1)); }
void left_braced(Base *b) { Left{}; b->run(); }
void left_parenthesized(Base *b) { Left(); b->run(); }
";

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(&["cpp"]).expect("every name is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn callees(engine: &Engine, path: &str, name: &str) -> Vec<String> {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let callees = graph
        .callees(name, Limits::new(1))
        .expect("the name is defined");
    (callees.reached.iter())
        .map(|reached| reached.symbol.qualified_name.to_owned())
        .collect()
}

#[test]
fn an_object_declared_with_parentheses_or_braces_calls_the_constructor_else_the_class() {
    let (_tree, engine) = build(&[("a.cpp", CONSTRUCTIONS)]);

    let bound: Vec<Vec<String>> = ["stack", "brace", "heap", "plain"]
        .iter()
        .map(|caller| callees(&engine, "a.cpp", caller))
        .collect();
    assert_eq!(
        bound,
        [
            ["Other::Other"],
            ["Third::Third"],
            ["lib::Fourth"],
            ["lib::Plain"]
        ]
    );
}

#[test]
fn an_object_declared_without_an_initializer_or_read_as_a_function_calls_the_constructor() {
    let (_tree, engine) = build(&[("a.cpp", CONSTRUCTIONS)]);

    let bound: Vec<Vec<String>> = ["bare", "misread"]
        .iter()
        .map(|caller| callees(&engine, "a.cpp", caller))
        .collect();
    assert_eq!(bound, [["Fifth::Fifth"], ["Sixth::Sixth"]]);
}

#[test]
fn an_object_declared_without_an_initializer_narrows_no_call_through_a_parent() {
    let (_tree, engine) = build(&[("a.cpp", DISPATCH)]);

    let reached = |caller| {
        let mut callees = callees(&engine, "a.cpp", caller);
        callees.sort_unstable();
        callees
    };
    assert_eq!(
        reached("declared"),
        ["Base::run", "Left", "Left::run", "Right::run"]
    );
    assert_eq!(reached("braced"), ["Base::run", "Left", "Left::run"]);
    let (_, graph) = engine
        .graph_of("a.cpp")
        .expect("a language claims the file");
    let callers = graph
        .callers("Right::run", Limits::new(1))
        .expect("the name is defined");
    let names: Vec<&str> = (callers.reached.iter())
        .map(|reached| reached.symbol.qualified_name)
        .collect();
    assert_eq!(names, ["declared"]);
}

#[test]
fn a_braced_construction_calls_what_its_parenthesized_form_calls() {
    let (_tree, engine) = build(&[("a.cpp", BRACED)]);

    let reached = |caller: &str| {
        let mut callees = callees(&engine, "a.cpp", caller);
        callees.sort_unstable();
        callees
    };
    for (class, bound) in [
        ("flat", &["Flat"][..]),
        ("made", &["Made"]),
        ("left", &["Base::run", "Left", "Left::run"]),
    ] {
        assert_eq!(reached(&format!("{class}_braced")), bound);
        assert_eq!(reached(&format!("{class}_parenthesized")), bound);
    }
}

#[test]
fn a_member_its_class_initializes_with_braces_calls_the_constructor_from_its_file() {
    let (_tree, engine) = build(&[("a.cpp", CONSTRUCTIONS)]);

    let (_, graph) = engine
        .graph_of("a.cpp")
        .expect("a language claims the file");
    let callers = graph
        .callers("Seventh::Seventh", Limits::new(1))
        .expect("the name is defined");
    let files: Vec<&str> = (callers.file_scope.iter())
        .map(|scope| scope.file)
        .collect();
    assert_eq!(files, ["a.cpp"]);
}
