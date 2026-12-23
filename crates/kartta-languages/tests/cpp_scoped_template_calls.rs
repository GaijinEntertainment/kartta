//! What a C++ call written with a scope and template arguments, `ns::f<T>(x)`, binds: the function template the
//! scoped name names, and of a class template and its specializations, the one the arguments pick.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Miss};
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
namespace ns
{
template <class T> struct Outer { static void make() {} struct Inner { static void make() {} }; };
template <> struct Outer<char> { static void make() {} };
struct Plain { static void make() {} };
void inside() { Outer<int>::make(); }
void inside_specialized() { Outer<char>::make(); }
}
namespace other
{
template <class T> struct Outer { static void make() {} };
}
void through_a_template() { ns::Outer<int>::make(); }
void through_a_specialization() { ns::Outer<char>::make(); }
void through_another_namespace() { other::Outer<int>::make(); }
void through_a_class() { ns::Plain::make(); }
void through_a_nested_class() { ns::Outer<ns::Plain>::Inner::make(); }
namespace sel
{
template <class T> struct Box;
template <> struct Box<char> { static void make() {} };
template <class T> struct Box<T *> { static void make() {} };
template <class T> struct Only;
template <> struct Only<char> { static void make() {} };
template <class T> struct Two { static void make() {} static void make(int) {} };
}
namespace eastl
{
template <class T> struct numeric_limits { static T max() { return T(); } };
}
void picks_none() { sel::Box<int>::make(); }
void names_no_class_held() { sel::Only<int>::make(); }
void names_another_scope() { std::numeric_limits<long>::max(); }
void overloaded() { sel::Two<int>::make(1); }
namespace tpl
{
template <class R> struct Invoke { template <class... A> static void call(A...) {} };
template <> struct Invoke<void> { template <class... A> static void call(A...) {} };
}
void member_template() { tpl::Invoke<void>::call<int>(1); }
namespace clock
{
template <class D> struct time_point { static void max() {} };
}
namespace app
{
template <class D> using time_point = std::chrono::time_point<D>;
template <class T> using Outer = ns::Outer<T>;
using Inner = std::inner;
void through_an_alias_of_a_class_not_held() { time_point<int>::max(); }
void through_an_alias_of_a_held_class() { Outer<char>::make(); }
void through_a_nested_class_an_alias_shares_its_name_with() { ns::Outer<int>::Inner::make(); }
}
namespace local
{
template <class D> using time_point = moment<D>;
void through_an_alias_of_an_unscoped_name() { time_point<int>::max(); }
}
namespace far
{
namespace sub
{
template <class T> struct Held { static void make() {} };
}
template <class T> using Held = sub::Held<T>;
}
namespace near
{
namespace sub
{
template <class T> struct Held { static void make() {} };
}
void through_an_alias_spelled_from_its_own_scope() { far::Held<int>::make(); }
}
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

#[test]
fn a_call_through_a_scope_with_template_arguments_binds_the_member_of_the_class_they_pick() {
    let (_tree, engine) = build();

    for (caller, expected) in [
        ("through_a_template", "Outer::make:29"),
        ("through_a_specialization", "Outer::make:30"),
        ("through_another_namespace", "Outer::make:37"),
        ("ns::inside", "Outer::make:29"),
        ("ns::inside_specialized", "Outer::make:30"),
        ("through_a_nested_class", "Inner::make:29"),
        ("through_a_class", "Plain::make:31"),
        ("member_template", "Invoke::call:64"),
        ("app::through_an_alias_of_a_held_class", "Outer::make:30"),
        (
            "app::through_a_nested_class_an_alias_shares_its_name_with",
            "Inner::make:29",
        ),
        (
            "near::through_an_alias_spelled_from_its_own_scope",
            "Held::make:89",
        ),
    ] {
        assert_eq!(callees(&engine, caller), [expected], "{caller}");
    }
}

fn bound(engine: &Engine, name: &str) -> (Vec<(String, u8)>, Vec<Miss>) {
    let (_, graph) = engine
        .graph_of("a.cpp")
        .expect("a language claims the file");
    let walk = graph
        .callees(name, Limits::new(1).with_unbound(1))
        .expect("the name is defined");
    let reached = (walk.reached.iter())
        .map(|reached| {
            let symbol = &reached.symbol;
            (
                format!("{}:{}", symbol.qualified_name, symbol.line),
                reached.confidence,
            )
        })
        .collect();
    (reached, walk.unbound.iter().map(|call| call.miss).collect())
}

#[test]
fn a_call_through_a_scope_whose_arguments_pick_no_class_binds_nothing() {
    let (_tree, engine) = build();

    assert_eq!(
        bound(&engine, "picks_none"),
        (Vec::new(), vec![Miss::Ambiguous]),
        "a partial specialization's pattern may take the arguments"
    );
    assert_eq!(
        bound(&engine, "names_no_class_held"),
        (Vec::new(), vec![Miss::Undefined]),
        "every class of the name is an explicit specialization of other arguments"
    );
    assert_eq!(
        bound(&engine, "names_another_scope"),
        (Vec::new(), vec![Miss::Undefined]),
        "the scope names a class of no scope the graph holds"
    );
    for caller in [
        "app::through_an_alias_of_a_class_not_held",
        "local::through_an_alias_of_an_unscoped_name",
    ] {
        assert_eq!(
            bound(&engine, caller),
            (Vec::new(), vec![Miss::Undefined]),
            "{caller}: the scope is an alias of a class the graph does not hold"
        );
    }
}

#[test]
fn a_member_a_scope_s_arguments_pick_among_overloads_binds_at_the_include_tier() {
    let (_tree, engine) = build();

    assert_eq!(
        bound(&engine, "overloaded"),
        (vec![("Two::make:51".to_owned(), 70)], Vec::new())
    );
}

#[test]
fn a_member_declared_in_its_class_and_defined_in_another_file_is_no_overload() {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (name, text) in [
        (
            "out.h",
            "namespace sel\n{\ntemplate <class T> struct Out { static void make(); };\n}\n#include \"out.inl\"\n",
        ),
        (
            "out.inl",
            "namespace sel\n{\ntemplate <class T> void Out<T>::make() {}\n}\n",
        ),
        (
            "a.cpp",
            "#include \"out.h\"\nvoid defined_outside() { sel::Out<int>::make(); }\n",
        ),
    ] {
        fs::write(tree.path().join(name), text).expect("the file is written");
    }
    let languages = kartta_languages::select(&["cpp"]).expect("every name is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");

    assert_eq!(
        bound(&outcome.engine, "defined_outside"),
        (vec![("Out::make:3".to_owned(), 88)], Vec::new())
    );
}
