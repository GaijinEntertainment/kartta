//! What a C++ call written with a scope and template arguments, `ns::f<T>(x)`, binds: the function template the
//! scoped name names, and of a class template and its specializations, the one the arguments pick.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};
use tempfile::TempDir;

const SCOPED: &str = "namespace ns
{
template <int N> struct vec { vec() {} };
template <> struct vec<1> { vec() {} };
template <int N, class T> struct pv;
template <class T> struct pv<1, T> { pv(T) {} };
template <class T> struct pv<3, T> { pv(T) {} };
template <class To, class From> To bit_cast(const From &v) { return To(); }
}
namespace other
{
template <class To, class From> To bit_cast(const From &v) { return To(); }
}

void one() { ns::vec<1>(); }
void two() { ns::vec<2>(); }
void rooted() { ::ns::vec<1>(); }
template <class T> void three(T t) { ns::pv<3, T>(t); }
float cast(unsigned u) { return ns::bit_cast<float>(u); }
namespace lib
{
template <class T> struct less;
template <> struct less<char> { bool operator()(char a, char b) const { return a < b; } };
}
void compare() { lib::less<int>(); }
void compare_chars() { lib::less<char>(); }
";

fn build() -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("a.cpp"), SCOPED).expect("the file is written");
    let languages = kartta_languages::select(&["cpp"]).expect("every name is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn callees(engine: &Engine, name: &str) -> Vec<String> {
    let (_, graph) = engine
        .graph_of("a.cpp")
        .expect("a language claims the file");
    let callees = graph
        .callees(name, Limits::new(1))
        .expect("the name is defined");
    (callees.reached.iter())
        .map(|reached| format!("{}:{}", reached.symbol.qualified_name, reached.symbol.line))
        .collect()
}

#[test]
fn a_scoped_call_with_template_arguments_binds_the_function_template_its_scope_names() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "cast"), ["ns::bit_cast:8"]);
}

#[test]
fn a_scoped_construction_binds_the_specialization_its_template_arguments_pick() {
    let (_tree, engine) = build();

    for (caller, expected) in [
        ("one", "ns::vec:4"),
        ("two", "ns::vec:3"),
        ("rooted", "ns::vec:4"),
        ("three", "ns::pv:7"),
    ] {
        assert_eq!(callees(&engine, caller), [expected], "{caller}");
    }
}

#[test]
fn a_scoped_construction_of_a_class_the_graph_does_not_hold_binds_no_specialization() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "compare"), Vec::<String>::new());
    assert_eq!(callees(&engine, "compare_chars"), ["lib::less:23"]);
}
