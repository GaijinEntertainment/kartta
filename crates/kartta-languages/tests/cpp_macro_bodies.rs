//! Who calls from a C or C++ body that a function-like macro's call heads: the call, a label no call binds, at the
//! line of each call it makes. And what a function keeps of a block that a macro alone on its line opens.
use std::fs;

use kartta::{BuildOptions, Engine, Limits, Selector};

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

const TRY_BLOCK: &str = "#define MY_TRY try
#define MY_CATCH(x) catch (x)

class Base
{
public:
  virtual void read() = 0;
};

void load()
{
  MY_TRY
  {
    class LocalImpl : public Base
    {
    public:
      void read() override {}
    };
    LocalImpl cb;
    cb.read();
  }
  MY_CATCH(...) {}
}

void control()
{
  try
  {
    class ControlImpl : public Base
    {
    public:
      void read() override {}
    };
    ControlImpl cb;
    cb.read();
  }
  catch (...) {}
}
";

#[test]
fn a_function_keeps_the_class_and_the_calls_of_a_block_a_macro_opens() {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("a.cpp"), TRY_BLOCK).expect("the file is written");
    let languages = kartta_languages::select(["cpp"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    let (_, graph) = outcome
        .engine
        .graph_of("a.cpp")
        .expect("C++ claims the file");

    let functions: Vec<(&str, u32, u32)> = (graph.outline("a.cpp"))
        .expect("the graph holds the file")
        .iter()
        .filter(|symbol| ["load", "control"].contains(&symbol.name))
        .map(|symbol| (symbol.name, symbol.line, symbol.end_line))
        .collect();
    assert_eq!(functions, [("load", 10, 23), ("control", 25, 38)]);

    let implementations = graph
        .implementations(Selector::new("Base", None), 1, 10)
        .expect("the name selects a class");
    let implementors: Vec<&str> = (implementations.found.iter())
        .map(|implementor| implementor.symbol.name)
        .collect();
    assert_eq!(implementors, ["LocalImpl", "ControlImpl"]);

    let made = graph
        .callees("load", Limits::new(1))
        .expect("the name is defined");
    let called: Vec<(&str, u32)> = (made.reached.iter())
        .map(|reached| (reached.symbol.qualified_name, reached.line))
        .collect();
    assert_eq!(called, [("LocalImpl", 19), ("LocalImpl::read", 20)]);
}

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
