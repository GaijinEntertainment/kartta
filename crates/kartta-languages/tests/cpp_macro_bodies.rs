//! Who calls from a C or C++ body that a function-like macro's call heads: the call, a label no call binds, at the
//! line of each call it makes.
use std::fs;

use kartta::{BuildOptions, Engine, Limits};

const MACRO_BODIES: &str = "#define SYSCALL_DEFINE1(name, t, a) long sys_##name(t a)
#define TEST_CASE(n) static void test_fn(void)

long helper(int fd) { return fd; }

SYSCALL_DEFINE1(read, int, fd)
{
\treturn helper(fd);
}

TEST_CASE(\"x\")
{
\thelper(1);
}

long control(int fd)
{
\treturn helper(fd);
}
";

const SUITE: &str = "#define TEST_SUITE(n) namespace
#define TEST_CASE(n) static void test_fn()
void helper();
TEST_SUITE(\"s\")
{
TEST_CASE(\"a\")
{
  helper();
}
}
";

#[test]
fn a_call_in_a_body_a_macro_call_heads_is_made_by_that_call_at_its_line() {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("a.c"), MACRO_BODIES).expect("the file is written");
    let languages = kartta_languages::select(["cpp"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    let (_, graph) = outcome.engine.graph_of("a.c").expect("C++ claims the file");

    let callers = graph
        .callers("helper", Limits::new(1))
        .expect("the name is defined");
    let reached: Vec<(&str, u32)> = (callers.reached.iter())
        .map(|reached| (reached.symbol.name, reached.line))
        .collect();
    assert_eq!(
        reached,
        [
            ("SYSCALL_DEFINE1(read, int, fd)", 8),
            ("TEST_CASE(\"x\")", 13),
            ("control", 18)
        ]
    );
    assert_eq!(
        callers.file_scope,
        [],
        "no call of helper is made at file scope"
    );

    let made = graph
        .callees("SYSCALL_DEFINE1(read, int, fd)", Limits::new(1))
        .expect("the label is a symbol the agent can name");
    let called: Vec<&str> = (made.reached.iter())
        .map(|reached| reached.symbol.name)
        .collect();
    assert_eq!(called, ["helper"]);
}

#[test]
fn a_call_in_a_body_a_namespace_like_macro_body_holds_is_made_by_the_inner_body() {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("a.cpp"), SUITE).expect("the file is written");
    let languages = kartta_languages::select(["cpp"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    let (_, graph) = outcome
        .engine
        .graph_of("a.cpp")
        .expect("C++ claims the file");

    let callers = graph
        .callers("helper", Limits::new(1))
        .expect("the name is defined");
    let reached: Vec<(&str, &str, u32)> = (callers.reached.iter())
        .map(|reached| {
            (
                reached.symbol.name,
                reached.symbol.qualified_name,
                reached.line,
            )
        })
        .collect();
    assert_eq!(
        reached,
        [("TEST_CASE(\"a\")", "TEST_SUITE(\"s\")::TEST_CASE(\"a\")", 8)]
    );
}
