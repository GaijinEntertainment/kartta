//! Which class a Python base that an import binds names: the module-level class of that name in the module the import
//! takes it from, as `from a import Dispatcher` binds `a.Dispatcher`, whether the class implements the base or a call
//! through the base dispatches to the class's override.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, confidence};
use tempfile::TempDir;

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["python"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

/// The qualified name of each direct implementor of the type `name` selects.
fn implementors(engine: &Engine, name: &str) -> Vec<String> {
    let (_, graph) = engine.graph_of("a.py").expect("Python claims the file");
    let implementations = graph
        .implementations(name, 1, 10)
        .expect("the name selects a type");
    let mut found: Vec<String> = (implementations.found.iter())
        .map(|implementor| implementor.symbol.qualified_name.to_owned())
        .collect();
    found.sort();
    found
}

/// The qualified name of each caller of `name`, with the method it calls through and the call's confidence.
fn callers(engine: &Engine, name: &str) -> Vec<(String, Option<String>, u8)> {
    let (_, graph) = engine.graph_of("a.py").expect("Python claims the file");
    let callers = graph
        .callers(name, Limits::new(1))
        .expect("the name is defined");
    (callers.reached.iter())
        .map(|reached| {
            (
                reached.symbol.qualified_name.to_owned(),
                reached
                    .through
                    .map(|through| through.qualified_name.to_owned()),
                reached.confidence,
            )
        })
        .collect()
}

/// The qualified name of each method a call of `name` reaches through another, with the call's confidence.
fn dispatched_callees(engine: &Engine, name: &str) -> Vec<(String, u8)> {
    let (_, graph) = engine.graph_of("a.py").expect("Python claims the file");
    let callees = graph
        .callees(name, Limits::new(1))
        .expect("the name is defined");
    let mut found: Vec<(String, u8)> = (callees.reached.iter())
        .filter(|reached| reached.through.is_some())
        .map(|reached| (reached.symbol.qualified_name.to_owned(), reached.confidence))
        .collect();
    found.sort();
    found
}

const DISPATCHER: &str = "\
class Dispatcher:
    def readable(self):
        return True

    def run(self):
        self.readable()
";

const FROM_IMPORT: &str = "\
from a import Dispatcher


class Chat(Dispatcher):
    def readable(self):
        return False
";

const MODULE_IMPORT: &str = "\
import a


class Chat2(a.Dispatcher):
    def readable(self):
        return False
";

#[test]
fn a_base_a_from_import_binds_names_the_class_of_the_imported_module() {
    let (_tree, engine) = build(&[
        ("a.py", DISPATCHER),
        ("b.py", FROM_IMPORT),
        ("c.py", MODULE_IMPORT),
    ]);

    assert_eq!(implementors(&engine, "a.Dispatcher"), ["b.Chat", "c.Chat2"]);
    assert_eq!(
        callers(&engine, "b.Chat.readable"),
        [(
            "a.Dispatcher.run".to_owned(),
            Some("a.Dispatcher.readable".to_owned()),
            confidence::FIRST_PARTY,
        )]
    );
}

#[test]
fn a_call_reaches_a_method_through_a_parent_only_an_import_s_name_reads_as_a_guess() {
    let (_tree, engine) = build(&[
        ("a.py", DISPATCHER),
        (
            "b.py",
            "from a import Dispatcher
import a


class Chat(Dispatcher):
    def readable(self):
        return False


class Deeper(Chat):
    def readable(self):
        return False


class Spelled(Chat, a.Dispatcher):
    def readable(self):
        return False
",
        ),
        ("c.py", MODULE_IMPORT),
    ]);

    let through_the_module = callers(&engine, "c.Chat2.readable");
    assert_eq!(through_the_module.len(), 1, "{through_the_module:?}");
    let scoped = through_the_module[0].2;
    assert!(scoped > confidence::FIRST_PARTY);
    assert_eq!(
        dispatched_callees(&engine, "a.Dispatcher.run"),
        [
            ("b.Chat.readable".to_owned(), confidence::FIRST_PARTY),
            ("b.Deeper.readable".to_owned(), confidence::FIRST_PARTY),
            ("b.Spelled.readable".to_owned(), scoped),
            ("c.Chat2.readable".to_owned(), scoped),
        ]
    );
    assert_eq!(
        callers(&engine, "b.Deeper.readable"),
        [(
            "a.Dispatcher.run".to_owned(),
            Some("a.Dispatcher.readable".to_owned()),
            confidence::FIRST_PARTY,
        )]
    );
}

#[test]
fn a_base_a_relative_or_absolute_from_import_binds_names_the_package_module_s_class() {
    let (_tree, engine) = build(&[
        ("a.py", ""),
        ("pkg/__init__.py", ""),
        ("pkg/x.py", "class Base:\n    pass\n"),
        (
            "pkg/y.py",
            "from .x import Base\n\n\nclass Kid(Base):\n    pass\n",
        ),
        (
            "pkg/z.py",
            "from pkg.x import Base\n\n\nclass Kid2(Base):\n    pass\n",
        ),
    ]);

    assert_eq!(
        implementors(&engine, "pkg.x.Base"),
        ["pkg.y.Kid", "pkg.z.Kid2"]
    );
}

#[test]
fn a_base_a_package_re_exports_names_the_class_of_the_module_it_imports_from() {
    let (_tree, engine) = build(&[
        ("a.py", ""),
        ("pkg/__init__.py", "from .x import Base\n"),
        ("pkg/x.py", "class Base:\n    pass\n"),
        (
            "app.py",
            "from pkg import Base\n\n\nclass Kid(Base):\n    pass\n",
        ),
    ]);

    assert_eq!(implementors(&engine, "pkg.x.Base"), ["app.Kid"]);
}

#[test]
fn a_base_an_import_binds_outside_the_repository_names_no_imported_namesake() {
    let (_tree, engine) = build(&[
        ("a.py", DISPATCHER),
        (
            "b.py",
            "from django.views import Dispatcher\nimport a\n\n\nclass Chat(Dispatcher):\n    pass\n",
        ),
    ]);

    assert_eq!(implementors(&engine, "a.Dispatcher"), Vec::<String>::new());
}

#[test]
fn a_base_names_the_class_of_the_module_it_imports_before_one_that_module_imports() {
    let (_tree, engine) = build(&[
        (
            "a.py",
            "import c\n\n\nclass Dispatcher(c.Dispatcher):\n    pass\n",
        ),
        ("c.py", "class Dispatcher:\n    pass\n"),
        ("b.py", FROM_IMPORT),
    ]);

    assert_eq!(implementors(&engine, "a.Dispatcher"), ["b.Chat"]);
    assert_eq!(implementors(&engine, "c.Dispatcher"), ["a.Dispatcher"]);
}

#[test]
fn a_base_two_imported_modules_declare_names_neither() {
    let (_tree, engine) = build(&[
        ("a.py", DISPATCHER),
        ("d.py", "class Dispatcher:\n    pass\n"),
        (
            "b.py",
            "from a import Dispatcher\nimport d\n\n\nclass Chat(Dispatcher):\n    pass\n",
        ),
    ]);

    assert_eq!(implementors(&engine, "a.Dispatcher"), Vec::<String>::new());
    assert_eq!(implementors(&engine, "d.Dispatcher"), Vec::<String>::new());
}

#[test]
fn a_base_names_a_class_nested_in_the_imported_class_through_it_and_never_alone() {
    let (_tree, engine) = build(&[
        ("a.py", "class Outer:\n    class Inner:\n        pass\n"),
        (
            "b.py",
            "from a import Outer\n\n\nclass Spelled(Outer.Inner):\n    pass\n\n\nclass Bare(Inner):\n    pass\n",
        ),
    ]);

    assert_eq!(implementors(&engine, "a.Outer.Inner"), ["b.Spelled"]);
}

#[test]
fn a_class_local_to_a_function_of_an_imported_module_is_no_class_the_import_binds() {
    let (_tree, engine) = build(&[
        ("a.py", DISPATCHER),
        (
            "d.py",
            "def make():\n    class Dispatcher:\n        pass\n\n    return Dispatcher\n",
        ),
        (
            "b.py",
            "from a import Dispatcher\nimport d\n\n\nclass Chat(Dispatcher):\n    pass\n",
        ),
    ]);

    assert_eq!(implementors(&engine, "a.Dispatcher"), ["b.Chat"]);
}
