//! What an object declared with template arguments, `ns::tag<1> t;`, constructs where no class of its template declares
//! a constructor: of the template and its specializations, the class the arguments pick.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};
use tempfile::TempDir;

const TEMPLATES: &str = "#pragma once
namespace ns
{
template <int N> struct tag { int n; };
template <> struct tag<1> { int one; };
template <> struct tag<2> { int two; };
template <class T> struct slot { int n; };
template <> struct slot<char> { int c; };
template <class T> struct slot<T *> { int p; };
template <int N> struct made { made() {} };
template <> struct made<1> { made() {} };
template <class T> struct Outer { struct Inner { int n; }; };
template <> struct Outer<char> { struct Inner { int c; }; };
template <int N> struct lone { int n; };
struct Plain { int n; };
}
namespace other
{
template <int N> struct tag { int n; };
template <> struct tag<1> { int one; };
}
namespace solo
{
template <int N> struct mark { int n; };
template <> struct mark<1> { int one; };
}
";

const FIRST: &str = "#pragma once
namespace app
{
template <class T> struct digest;
template <> struct digest<int> { int i; };
}
";

const SECOND: &str = "#pragma once
#include \"first.h\"
namespace app
{
struct Item {};
template <> struct digest<Item> { int item; };
}
";

const USE: &str = "#include \"tpl.h\"
#include \"second.h\"
using namespace solo;
void one() { ns::tag<1> t; }
void two() { ns::tag<2> t; }
void braced() { ns::tag<1> t{}; }
void primary() { ns::tag<3> t; }
void scoped() { other::tag<1> t; }
void rooted() { ::other::tag<3> t; }
void unscoped() { mark<1> m; }
void nested() { ns::Outer<char>::Inner i; }
void beside_a_pattern() { ns::slot<char> s; }
void nearer() { app::digest<app::Item> d; }
void deeper() { app::digest<int> d; }
void constructor() { ns::made<1> m; }
void may_match() { ns::slot<int *> s; }
void not_held() { gone::mark<1> m; }
void only_template() { ns::lone<3> l; }
void no_template() { ns::Plain p; }
";

fn build() -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in [
        ("tpl.h", TEMPLATES),
        ("first.h", FIRST),
        ("second.h", SECOND),
        ("use.cpp", USE),
    ] {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(&["cpp"]).expect("every name is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

/// The one definition the body of `name` calls, by its qualified name and line, with the confidence of the binding.
fn callee(engine: &Engine, name: &str) -> (String, u8) {
    let (_, graph) = engine
        .graph_of("use.cpp")
        .expect("a language claims the file");
    let walk = graph
        .callees(name, Limits::new(1).with_unbound(2))
        .expect("the name is defined");
    assert!(walk.unbound.is_empty(), "{name}");
    assert_eq!(walk.reached.len(), 1, "{name}");
    let callee = walk.reached.first().expect("one definition is reached");
    let symbol = &callee.symbol;
    (
        format!("{}:{}", symbol.qualified_name, symbol.line),
        callee.confidence,
    )
}

fn assert_binds(engine: &Engine, expected: &[(&str, &str)]) {
    for &(caller, bound) in expected {
        assert_eq!(callee(engine, caller).0, bound, "{caller}");
    }
}

#[test]
fn a_declared_object_constructs_the_specialization_its_type_s_arguments_pick_else_the_template() {
    let (_tree, engine) = build();

    assert_binds(
        &engine,
        &[
            ("one", "ns::tag:5"),
            ("two", "ns::tag:6"),
            ("braced", "ns::tag:5"),
            ("primary", "ns::tag:4"),
            ("unscoped", "solo::mark:25"),
            ("nested", "ns::Outer::Inner:13"),
            ("beside_a_pattern", "ns::slot:8"),
        ],
    );
}

#[test]
fn a_declared_object_constructs_a_class_of_the_template_its_type_s_scopes_name() {
    let (_tree, engine) = build();

    assert_binds(
        &engine,
        &[("scoped", "other::tag:20"), ("rooted", "other::tag:19")],
    );
}

#[test]
fn a_declared_object_constructs_a_specialization_its_file_reaches_at_any_depth() {
    let (_tree, engine) = build();

    assert_binds(
        &engine,
        &[("nearer", "app::digest:6"), ("deeper", "app::digest:5")],
    );
}

#[test]
fn a_declared_object_of_a_specialization_with_a_constructor_calls_the_constructor() {
    let (_tree, engine) = build();

    assert_binds(&engine, &[("constructor", "made::made:11")]);
}

#[test]
fn a_declared_object_whose_type_picks_among_no_classes_binds_by_its_name() {
    let (_tree, engine) = build();
    let (_, by_name) = callee(&engine, "no_template");

    for (caller, bound) in [
        ("may_match", "ns::slot:7"),
        ("not_held", "solo::mark:24"),
        ("only_template", "ns::lone:14"),
    ] {
        assert_eq!(
            callee(&engine, caller),
            (bound.to_owned(), by_name),
            "{caller}"
        );
    }
}
