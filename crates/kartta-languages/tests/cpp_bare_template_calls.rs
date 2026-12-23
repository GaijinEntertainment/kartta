//! What a C++ call written by a bare name and template arguments, `Box<int>()` or the base initializer `Box<int>(x)`,
//! binds: of a class template and its specializations, the one the arguments pick, any other definition by its name.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Miss};
use tempfile::TempDir;

const HEADER: &str = "#pragma once
namespace ns
{
template <int N> struct vec { int v[N]; };
template <> struct vec<1> { int x; };
template <> struct vec<2> { int x, y; };
template <class T> struct Base { Base(int) {} };
template <> struct Base<char> { Base(int) {} };
template <> struct Base<bool> { int on; };
template <class T> struct Only;
template <> struct Only<char> {};
template <class T> struct Part;
template <> struct Part<char> {};
template <class T> struct Part<T *> {};
template <class T> T make() { return T(); }
template <class T> using Vec = vec<sizeof(T)>;
template <class T> struct hash;
template <> struct hash<char> { int operator()(char c) const { return c; } };
template <> struct hash<long>
{
  int operator()(long l) const { return hash<char>()(l); }
};
}
#define MADE(x) (x)
template <int N> struct flat {};
template <> struct flat<2> {};
namespace far
{
template <class T> struct Near { Near(int) {} };
template <> struct Near<char> { Near(int) {} };
}
";

const USE: &str = "#include \"tpl.h\"
using namespace ns;
void primary() { vec<3>(); }
void second() { vec<2>(); }
void braced() { vec<1>{}; }
void rooted() { ::flat<2>(); }
struct ToPrimary : Base<int> { ToPrimary() : Base<int>(1) {} };
struct ToChar : Base<char> { ToChar() : Base<char>(1) {} };
struct ToScoped : ns::Base<char> { ToScoped() : ns::Base<char>(1) {} };
struct ToBool : Base<bool> { ToBool() : Base<bool>() {} };
struct Near : far::Near<char> { Near() : far::Near<char>(1) {} };
void not_held() { Only<int>(); }
void may_match() { Part<int *>(); }
void function() { make<int>(); }
void alias() { Vec<int>(); }
void cast(int i) { static_cast<long>(i); MADE(i); }
template <template <class> class T> void parameter() { T<int>(); }
";

fn build() -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in [("tpl.h", HEADER), ("use.cpp", USE)] {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(&["cpp"]).expect("every name is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn callees(engine: &Engine, name: &str) -> (Vec<String>, Vec<(String, Miss)>) {
    let (_, graph) = engine
        .graph_of("use.cpp")
        .expect("a language claims the file");
    let walk = graph
        .callees(name, Limits::new(1).with_unbound(2))
        .expect("the name is defined");
    let reached = (walk.reached.iter())
        .map(|reached| format!("{}:{}", reached.symbol.qualified_name, reached.symbol.line))
        .collect();
    let missed = (walk.unbound.iter())
        .map(|call| (call.callee.to_owned(), call.miss))
        .collect();
    (reached, missed)
}

fn assert_binds(engine: &Engine, expected: &[(&str, &str)]) {
    for &(caller, callee) in expected {
        assert_eq!(
            callees(engine, caller),
            (vec![callee.to_owned()], Vec::new()),
            "{caller}"
        );
    }
}

fn assert_site_binds(engine: &Engine, (path, callee): (&str, &str), expected: &str) {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let site = (graph.call_sites(path).expect("the graph holds the file"))
        .into_iter()
        .find(|site| site.callee == callee)
        .expect("the call is recorded with its arguments");
    let (bound, _) = site.binding.expect("the call binds");
    assert_eq!(format!("{}:{}", bound.qualified_name, bound.line), expected);
}

#[test]
fn a_bare_construction_binds_the_specialization_its_template_arguments_pick() {
    let (_tree, engine) = build();

    assert_binds(
        &engine,
        &[
            ("primary", "ns::vec:4"),
            ("second", "ns::vec:6"),
            ("braced", "ns::vec:5"),
            ("rooted", "flat:26"),
        ],
    );
}

#[test]
fn a_base_initializer_binds_the_constructor_of_the_specialization_its_arguments_pick() {
    let (_tree, engine) = build();

    assert_binds(
        &engine,
        &[
            ("ToPrimary::ToPrimary", "Base::Base:7"),
            ("ToChar::ToChar", "Base::Base:8"),
            ("ToScoped::ToScoped", "Base::Base:8"),
            ("ToBool::ToBool", "ns::Base:9"),
        ],
    );
}

#[test]
fn a_base_initializer_of_a_namesake_of_the_caller_s_class_binds_the_specialization_its_arguments_pick()
 {
    let (_tree, engine) = build();

    assert_site_binds(
        &engine,
        ("use.cpp", "far::Near<char>::Near"),
        "Near::Near:30",
    );
}

#[test]
fn a_construction_inside_a_specialization_binds_the_one_its_arguments_pick_and_not_the_class_around_it()
 {
    let (_tree, engine) = build();

    assert_site_binds(&engine, ("tpl.h", "hash<char>"), "ns::hash:18");
}

#[test]
fn a_bare_construction_of_a_class_the_graph_does_not_hold_binds_no_specialization() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "not_held"),
        (Vec::new(), vec![("Only<int>".to_owned(), Miss::Undefined)])
    );
}

#[test]
fn a_bare_construction_a_partial_specialization_may_take_binds_no_explicit_one_of_other_arguments()
{
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "may_match"),
        (
            Vec::new(),
            vec![("Part<int *>".to_owned(), Miss::Ambiguous)]
        )
    );
}

#[test]
fn template_arguments_leave_the_binding_of_a_name_that_is_no_class() {
    let (_tree, engine) = build();

    assert_binds(
        &engine,
        &[("function", "ns::make:15"), ("alias", "ns::Vec:16")],
    );
    assert_eq!(callees(&engine, "parameter"), (Vec::new(), Vec::new()));
    let (_, graph) = engine
        .graph_of("use.cpp")
        .expect("a language claims the file");
    let callers = graph
        .callers("ns::make", Limits::new(1))
        .expect("the name is defined");
    let callers: Vec<&str> = (callers.reached.iter())
        .map(|reached| reached.symbol.name)
        .collect();
    assert_eq!(callers, ["function"]);
    assert_eq!(
        callees(&engine, "cast"),
        (Vec::new(), vec![("MADE".to_owned(), Miss::Undefined)]),
        "a cast records no call, and the graph holds no macro"
    );
}
