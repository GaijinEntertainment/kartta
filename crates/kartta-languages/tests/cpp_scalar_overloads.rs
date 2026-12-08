//! What a C++ bare call binds where the headers its file includes define several free functions of its name: the one
//! that its arguments, each of a builtin arithmetic type, match exactly, a non-template ahead of a template, and
//! nothing where none or several do, or where a parameter's type may name a builtin.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, confidence};
use tempfile::TempDir;

const FILES: [(&str, &str); 25] = [
    (
        "float.h",
        "#pragma once\ninline float lo(float a, float b) { return a < b ? a : b; }\n",
    ),
    (
        "int.h",
        "#pragma once\ninline int lo(int a, int b) { return a < b ? a : b; }\n",
    ),
    (
        "template.h",
        "#pragma once\ntemplate <class T> inline T lo(T a, T b) { return a < b ? a : b; }\n",
    ),
    (
        "point.h",
        "#pragma once\nstruct Point2 { float x, y; };\n\
         inline Point2 lo(const Point2 &a, const Point2 &b) { return a; }\n",
    ),
    (
        "alias.h",
        "#pragma once\ntypedef float real;\ninline real hi(real a, real b) { return a < b ? b : a; }\n",
    ),
    (
        "float_hi.h",
        "#pragma once\ninline float hi(float a, float b) { return a < b ? b : a; }\n",
    ),
    (
        "other.h",
        "#pragma once\nnamespace other { inline double lo(double a, double b) { return a; } }\n",
    ),
    (
        "base.h",
        "#pragma once\nstruct Base { int lo(int a, int b); float lo(float a, float b); };\n",
    ),
    (
        "shim.h",
        "#pragma once
inline int shut(int fd) { return fd; }
",
    ),
    (
        "client.h",
        "#pragma once
inline int shut(int fd) { return 0; }
",
    ),
    (
        "vec.h",
        "#pragma once
float splat(float a);
",
    ),
    (
        "vec_sse.h",
        "#pragma once
inline float splat(float a) { return a; }
",
    ),
    (
        "vec_neon.h",
        "#pragma once
inline float splat(float a) { return a + 0.f; }
",
    ),
    (
        "three.h",
        "#pragma once\ninline float lo(float a, float b, float c) { return c; }\n",
    ),
    (
        "unreached.h",
        "#pragma once\ninline int lo(int a, int b) { return b; }\n",
    ),
    (
        "pad_int.h",
        "#pragma once\ninline int pad(int a, int b = 0) { return a + b; }\n",
    ),
    (
        "pad_float.h",
        "#pragma once\ninline float pad(float a) { return a; }\n",
    ),
    (
        "mid.h",
        "#pragma once\ninline float mid(float a, float b) { return a; }\n",
    ),
    (
        "mid_wide.h",
        "#pragma once\ninline float mid(float a, float b, int c = 0) { return b; }\n",
    ),
    (
        "span_int.h",
        "#pragma once\ninline int span(int a) { return a; }\n",
    ),
    (
        "span_float.h",
        "#pragma once\ninline float span(float a) { return a; }\n",
    ),
    ("span_value.h", "#pragma once\nint span = 0;\n"),
    (
        "plain.c",
        "#include \"float.h\"\n#include \"int.h\"\n\nfloat c_floats(float a, float b) { return lo(a, b); }\n",
    ),
    (
        "plain.cpp",
        "#include \"float.h\"\n#include \"int.h\"\n\nfloat cpp_floats(float a, float b) { return lo(a, b); }\n",
    ),
    (
        "main.cpp",
        "#include \"float.h\"
#include \"int.h\"
#include \"template.h\"
#include \"point.h\"
#include \"alias.h\"
#include \"float_hi.h\"
#include \"other.h\"
#include \"base.h\"
#include \"shim.h\"
#include \"client.h\"
#include \"vec.h\"
#include \"vec_sse.h\"
#include \"vec_neon.h\"
#include \"three.h\"
#include \"pad_int.h\"
#include \"pad_float.h\"
#include \"mid.h\"
#include \"mid_wide.h\"
#include \"span_int.h\"
#include \"span_float.h\"
#include \"span_value.h\"

float floats(float a, float b) { return lo(a, b); }
int ints() { return lo(1, 2); }
double doubles(double a) { return lo(a, 2.0); }
float mixed(float a) { return lo(a, 1); }
Point2 points(Point2 p) { return lo(p, p); }
float aliased(float a, float b) { return hi(a, b); }
struct Derived : Base { int inherited() { return lo(1, 2); } };
struct Outside : Unheld { float inside(float a, float b) { return lo(a, b); } };
int shut_down(int fd) { return shut(fd); }
float splatted(float a) { return splat(a); }
int padded() { return pad(1); }
float middle(float a, float b) { return mid(a, b); }
int spanned() { return span(1); }
namespace other {
double nearer(double a) { return lo(a, a); }
float hidden(float a) { return lo(a, a); }
}
",
    ),
];

fn build() -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in FILES {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(["cpp"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn callees(engine: &Engine, caller: &str) -> Vec<(String, u8)> {
    let (_, graph) = engine.graph_of("main.cpp").expect("C++ claims the file");
    let walk = graph
        .callees(caller, Limits::new(1))
        .expect("the caller is defined");
    (walk.reached.iter())
        .map(|reached| (reached.symbol.file.to_owned(), reached.confidence))
        .collect()
}

#[test]
fn a_bare_call_binds_the_overload_its_scalar_arguments_match_exactly() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "floats"),
        [("float.h".to_owned(), confidence::INCLUDE)]
    );
    assert_eq!(
        callees(&engine, "ints"),
        [("int.h".to_owned(), confidence::INCLUDE)]
    );
}

#[test]
fn a_template_binds_where_no_function_that_is_none_matches_exactly() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "doubles"),
        [("template.h".to_owned(), confidence::INCLUDE)]
    );
}

#[test]
fn a_call_binds_no_overload_where_none_matches_exactly_or_an_argument_type_is_unknown() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "mixed"), []);
    assert_eq!(callees(&engine, "points"), []);
}

#[test]
fn a_call_binds_no_overload_where_a_parameter_type_may_name_a_builtin() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "aliased"), []);
}

#[test]
fn a_call_in_a_member_binds_no_free_function_where_a_base_has_a_member_of_its_name() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "Derived::inherited"), []);
}

#[test]
fn a_call_binds_the_declaration_beside_the_definitions_of_one_signature_and_no_definition_of_two_apart()
 {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "splatted"),
        [("vec.h".to_owned(), confidence::INCLUDE)]
    );
    assert_eq!(callees(&engine, "shut_down"), []);
}

#[test]
fn a_call_binds_an_overload_only_where_each_parameter_past_its_arguments_has_a_default() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "padded"),
        [("pad_int.h".to_owned(), confidence::INCLUDE)]
    );
    assert_eq!(
        callees(&engine, "floats"),
        [("float.h".to_owned(), confidence::INCLUDE)]
    );
}

#[test]
fn a_call_binds_no_overload_where_two_that_differ_match_exactly() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "middle"), []);
}

#[test]
fn a_call_binds_no_overload_where_a_namesake_it_finds_is_no_function() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "spanned"), []);
}

#[test]
fn a_call_binds_no_overload_of_a_file_its_file_does_not_reach() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "ints"),
        [("int.h".to_owned(), confidence::INCLUDE)]
    );
}

#[test]
fn a_call_inside_a_namespace_binds_only_among_the_overloads_that_namespace_declares() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "other::nearer"),
        [("other.h".to_owned(), confidence::INCLUDE)]
    );
    assert_eq!(callees(&engine, "other::hidden"), []);
}

#[test]
fn a_call_in_a_file_that_reads_as_c_binds_no_overload() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "c_floats"), []);
}

#[test]
fn a_call_in_a_cpp_source_that_reads_as_c_binds_the_overload_its_arguments_match() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "cpp_floats"),
        [("float.h".to_owned(), confidence::INCLUDE)]
    );
}

#[test]
fn a_call_in_a_member_binds_no_free_function_where_a_base_is_one_the_graph_does_not_hold() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "Outside::inside"), []);
}
