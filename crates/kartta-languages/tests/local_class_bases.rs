//! Which class a base names where classes of one name are local to different bodies, of functions or of classes: the
//! class the body around the base declares, before one of the module, and never one that another body declares.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Selector, SiteQuery};
use tempfile::TempDir;

fn build(language: &str, path: &str, source: &str) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join(path), source).expect("the file is written");
    let languages = kartta_languages::select([language]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

/// The qualified name and the line of each direct implementor of the type `name` selects on `line` of `path`.
fn implementors(engine: &Engine, path: &str, name: &str, line: u32) -> Vec<(String, u32)> {
    let (_, graph) = engine.graph_of(path).expect("the language claims the file");
    let selector = Selector::new(name, Some(path)).with_line(Some(line));
    let implementations = graph
        .implementations(selector, 1, 10)
        .expect("the name selects a type");
    (implementations.found.iter())
        .map(|implementor| {
            (
                implementor.symbol.qualified_name.to_owned(),
                implementor.symbol.line,
            )
        })
        .collect()
}

const PYTHON: &str = "\
class A:
    pass


class Top(A):
    pass


def one():
    class A:
        pass

    class B(A):
        pass

    return B


def two():
    class A:
        pass

    class C(A):
        pass

    return C


def three():
    class D(A):
        pass

    return D
";

#[test]
fn a_python_base_inside_a_function_names_the_class_that_function_declares() {
    let (_tree, engine) = build("python", "m.py", PYTHON);

    assert_eq!(
        implementors(&engine, "m.py", "A", 10),
        [("m.B".to_owned(), 13)]
    );
    assert_eq!(
        implementors(&engine, "m.py", "A", 20),
        [("m.C".to_owned(), 23)]
    );
}

const FACTORY: &str = "\
def factory():
    class Tests:
        def first(self):
            class A:
                pass

            class B(A):
                pass

        def second(self):
            class A:
                pass

            class C(A):
                pass

    return Tests
";

#[test]
fn a_python_base_names_the_class_of_the_innermost_function_around_it() {
    let (_tree, engine) = build("python", "m.py", FACTORY);

    assert_eq!(
        implementors(&engine, "m.py", "A", 4),
        [("m.B".to_owned(), 7)]
    );
    assert_eq!(
        implementors(&engine, "m.py", "A", 11),
        [("m.C".to_owned(), 14)]
    );
}

const NESTED: &str = "\
def outer():
    class A:
        pass

    def inner():
        class A:
            pass

        class B(A):
            pass

        return B

    class C(A):
        pass

    return inner, C
";

#[test]
fn a_python_base_names_the_class_of_the_innermost_function_that_defines_one() {
    let (_tree, engine) = build("python", "m.py", NESTED);

    assert_eq!(
        implementors(&engine, "m.py", "A", 2),
        [("m.C".to_owned(), 14)]
    );
    assert_eq!(
        implementors(&engine, "m.py", "A", 6),
        [("m.B".to_owned(), 9)]
    );
}

#[test]
fn a_value_another_function_declares_on_the_base_s_line_hides_no_class() {
    let (_tree, engine) = build(
        "javascript",
        "bundle.js",
        "class H {} function f() { const H = 1; return H; } class W extends H {}\n",
    );

    assert_eq!(
        implementors(&engine, "bundle.js", "H", 1),
        [("W".to_owned(), 1)]
    );
}

#[test]
fn a_type_local_to_a_function_on_the_line_of_another_counts_only_in_its_own() {
    let (_tree, engine) = build(
        "rust",
        "lib.rs",
        "fn one() { trait T {} struct S; impl T for S {} } fn two() { trait T {} struct R; impl T for R {} }\n",
    );

    assert_eq!(
        implementors(&engine, "lib.rs", "T", 1),
        [("S".to_owned(), 1)]
    );
}

#[test]
fn a_type_local_to_a_function_on_an_outer_type_s_line_hides_nothing_outside_it() {
    let (_tree, engine) = build(
        "rust",
        "lib.rs",
        "pub trait T {}\nfn f() { trait T {} } pub struct S; impl T for S {}\n",
    );

    assert_eq!(
        implementors(&engine, "lib.rs", "T", 1),
        [("S".to_owned(), 2)]
    );
}

#[test]
fn a_function_its_function_defines_hides_the_module_s_class_of_its_name() {
    let (_tree, engine) = build(
        "python",
        "m.py",
        "class A:\n    pass\n\n\ndef f():\n    def A():\n        pass\n\n    class B(A):\n        pass\n",
    );

    assert_eq!(implementors(&engine, "m.py", "A", 1), []);
}

#[test]
fn a_python_base_its_function_declares_no_class_of_names_the_module_s_class() {
    let (_tree, engine) = build("python", "m.py", PYTHON);

    assert_eq!(
        implementors(&engine, "m.py", "A", 1),
        [("m.Top".to_owned(), 5), ("m.D".to_owned(), 30)]
    );
}

/// The line of each site that reads the symbol `name` selects on `line` of `path`.
fn reads(engine: &Engine, path: &str, name: &str, line: u32) -> Vec<u32> {
    let (_, graph) = engine.graph_of(path).expect("the language claims the file");
    let selector = Selector::new(name, Some(path)).with_line(Some(line));
    let references = graph
        .references(selector, SiteQuery::new(usize::MAX))
        .expect("the name selects a symbol");
    references.sites.iter().map(|site| site.line).collect()
}

const OTHER_FUNCTION: &str = "\
def g():
    class Base:
        y = 2

    return Base
";

const OWN_FUNCTION: &str = "\
def f():
    class Base:
        y = 1

    class Sub(Base):
        def m(self):
            return self.y

    return Sub
";

#[test]
fn a_python_member_of_self_in_a_local_class_binds_the_base_its_function_declares() {
    let other_first = format!("{OTHER_FUNCTION}\n\n{OWN_FUNCTION}");
    let own_first = format!("{OWN_FUNCTION}\n\n{OTHER_FUNCTION}");
    for (source, own_y, other_y, read) in [(&own_first, 3, 14, 7), (&other_first, 10, 3, 14)] {
        let (_tree, engine) = build("python", "m.py", source);

        assert_eq!(reads(&engine, "m.py", "y", own_y), [read]);
        assert_eq!(reads(&engine, "m.py", "y", other_y), Vec::<u32>::new());
    }
}

const NESTED_BASES: &str = "\
def g():
    class Outer:
        class Base:
            y = 2

    return Outer


def f():
    class Outer:
        class Base:
            y = 1

    class Sub(Outer.Base):
        def m(self):
            return self.y

    return Sub
";

#[test]
fn a_python_member_of_self_reaches_through_a_qualified_base_of_its_function_s_class() {
    let (_tree, engine) = build("python", "m.py", NESTED_BASES);

    assert_eq!(reads(&engine, "m.py", "y", 12), [16]);
    assert_eq!(reads(&engine, "m.py", "y", 4), Vec::<u32>::new());
}

/// The line of each callee of the function `name` selects on `line` of `path`.
fn callees(engine: &Engine, path: &str, name: &str, line: u32) -> Vec<u32> {
    (callees_and_through(engine, path, name, line).into_iter())
        .map(|(callee, _)| callee)
        .collect()
}

/// The line of each callee of the function `name` selects on `line` of `path`, and that of the method the call reaches
/// it through.
fn callees_and_through(
    engine: &Engine,
    path: &str,
    name: &str,
    line: u32,
) -> Vec<(u32, Option<u32>)> {
    let (_, graph) = engine.graph_of(path).expect("the language claims the file");
    let selector = Selector::new(name, Some(path)).with_line(Some(line));
    let callees = graph
        .callees(selector, Limits::new(1))
        .expect("the name selects a function");
    (callees.reached.iter())
        .map(|reached| {
            let through = reached.through.as_ref().map(|method| method.line);
            (reached.symbol.line, through)
        })
        .collect()
}

const OVERRIDES: &str = "\
class Tests:
    def test_inherits(self):
        class Base:
            def m(self):
                pass

        class Derived(Base):
            pass

        Derived.m()

    def test_overrides(self):
        class Base:
            def m(self):
                pass

        class Derived(Base):
            def m(self):
                return 42

        Derived.m()
";

#[test]
fn a_python_call_on_a_local_class_walks_to_the_base_its_function_declares() {
    let (_tree, engine) = build("python", "m.py", OVERRIDES);

    assert_eq!(callees(&engine, "m.py", "test_inherits", 2), [4]);
    assert_eq!(callees(&engine, "m.py", "test_overrides", 12), [18]);
}

const CLASS_BODIES: &str = "\
class Base:
    size = 1

    def area(self):
        return 1

    def extent(self):
        return 1

class Holder:
    class Base(Base):
        size = 2

        def area(self):
            return self.extent()

    class Kid(Base):
        def ask(self):
            return self.area(), self.size
";

#[test]
fn a_python_base_the_class_body_around_it_declares_is_that_class_and_never_the_child_itself() {
    let (_tree, engine) = build("python", "m.py", CLASS_BODIES);
    let below = |line| implementors(&engine, "m.py", "Base", line);

    assert_eq!(callees(&engine, "m.py", "ask", 18), [14]);
    assert_eq!(reads(&engine, "m.py", "size", 12), [19]);
    assert_eq!(below(11), [("m.Holder.Kid".to_owned(), 17)]);

    assert_eq!(callees(&engine, "m.py", "area", 14), [7]);
    assert_eq!(below(1), [("m.Holder.Base".to_owned(), 11)]);
}

const REBOUND: &str = "\
def rebound():
    class Base:
        def area(self):
            return 1

    class Base(Base):
        def ask(self):
            return self.area()

    return Base
";

#[test]
fn a_python_base_of_the_child_s_own_name_is_the_class_its_scope_held_before() {
    let (_tree, engine) = build("python", "m.py", REBOUND);

    assert_eq!(
        implementors(&engine, "m.py", "Base", 2),
        [("m.Base".to_owned(), 6)]
    );
    assert_eq!(callees(&engine, "m.py", "ask", 7), [3]);
}

const NAMESAKES: &str = "\
import unittest

class Library:
    class Logging(unittest.TestCase):
        def setUp(self):
            pass

class Cases:
    def test_logging(self):
        class Case(Library.Logging):
            def setUp(self):
                pass

        Case().setUp()

    def test_unittest(self):
        class Case(unittest.TestCase):
            pass

        Case().setUp()

    def test_any(self, case):
        case.setUp()
";

#[test]
fn a_python_call_reaches_no_override_of_a_namesake_of_the_local_class_its_function_constructs() {
    let (_tree, engine) = build("python", "m.py", NAMESAKES);
    let called = |test, line| callees_and_through(&engine, "m.py", test, line);

    assert_eq!(called("test_unittest", 16), [(5, None), (17, None)]);
    assert_eq!(called("test_any", 22), [(5, None), (11, Some(5))]);
}
