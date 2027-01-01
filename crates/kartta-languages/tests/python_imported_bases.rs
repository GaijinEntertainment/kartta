//! Which class a Python base that an import binds names: the module-level class of that name in the module the import
//! takes it from, as `from a import Dispatcher` binds `a.Dispatcher`, whether the class implements the base or a call
//! through the base dispatches to the class's override.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Selector, SiteQuery, confidence};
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
fn a_base_names_the_class_of_the_module_it_is_taken_from_beside_another_import_of_the_name() {
    let (_tree, engine) = build(&[
        ("a.py", DISPATCHER),
        ("d.py", "class Dispatcher:\n    pass\n"),
        (
            "b.py",
            "from a import Dispatcher\nimport d\n\n\nclass Chat(Dispatcher):\n    pass\n",
        ),
    ]);

    assert_eq!(implementors(&engine, "a.Dispatcher"), ["b.Chat"]);
    assert_eq!(implementors(&engine, "d.Dispatcher"), Vec::<String>::new());
}

#[test]
fn a_base_two_imports_away_names_the_class_the_imports_lead_to() {
    let (_tree, engine) = build(&[
        ("a.py", ""),
        ("n.py", "class X:\n    pass\n"),
        ("p.py", "class X:\n    pass\n"),
        ("q.py", "import p\n"),
        ("m.py", "from n import X\nimport q\n"),
        ("b.py", "from m import X\n\n\nclass Kid(X):\n    pass\n"),
    ]);

    assert_eq!(implementors(&engine, "n.X"), ["b.Kid"]);
    assert_eq!(implementors(&engine, "p.X"), Vec::<String>::new());
}

#[test]
fn a_base_an_import_binds_names_the_class_past_a_value_its_module_gives_the_name_first() {
    let (_tree, engine) = build(&[
        ("a.py", &format!("Dispatcher = None\n\n\n{DISPATCHER}")),
        (
            "b.py",
            "from a import Dispatcher\n\n\nclass Chat(Dispatcher):\n    pass\n",
        ),
    ]);

    assert_eq!(implementors(&engine, "a.Dispatcher"), ["b.Chat"]);
}

#[test]
fn a_base_of_the_same_file_names_the_class_past_a_value_the_name_holds_first() {
    let (_tree, engine) = build(&[(
        "a.py",
        "Other = Root = None\n\n\nclass Root:\n    def up(self):\n        pass\n\n\n\
         class Child(Root):\n    def go(self):\n        self.up()\n\n\n\
         class Around:\n    Held = None\n\n    class Held:\n        pass\n\n    class Near(Held):\n        pass\n",
    )]);

    assert_eq!(implementors(&engine, "a.Root"), ["a.Child"]);
    assert_eq!(implementors(&engine, "a.Around.Held"), ["a.Around.Near"]);
    assert_eq!(
        callers(&engine, "a.Root.up"),
        [("a.Child.go".to_owned(), None, 85)]
    );
}

#[test]
fn a_base_an_import_renames_names_the_class_it_takes_and_lends_its_members() {
    let namesake = "class Base:\n    def readable(self):\n        pass\n\n\ndef aid():\n    pass\n";
    let chat = "class Chat(Base):\n    def write(self):\n        self.readable()\n";
    for (imports, handed_on) in [
        ("from a import Dispatcher as Base\n", ""),
        (
            "from kit import Base\n",
            "from a import Dispatcher as Base\n",
        ),
        (
            "from kit import Own as Base\n",
            "from a import Dispatcher as Own\n",
        ),
        ("from kit import *\n", "from a import Dispatcher as Base\n"),
    ] {
        let source = format!("{imports}from far import aid\n\n\n{chat}");
        let (_tree, engine) = build(&[
            ("a.py", DISPATCHER),
            ("kit.py", handed_on),
            ("far.py", namesake),
            ("b.py", &source),
        ]);

        assert_eq!(
            implementors(&engine, "a.Dispatcher"),
            ["b.Chat"],
            "{imports}"
        );
        assert_eq!(
            implementors(&engine, "far.Base"),
            Vec::<String>::new(),
            "{imports}"
        );
        let callers = callers(&engine, "a.Dispatcher.readable");
        assert!(
            (callers.iter()).any(|(caller, _, _)| caller == "b.Chat.write"),
            "{imports}: {callers:?}"
        );
    }
}

#[test]
fn a_base_an_import_binds_is_never_the_class_a_wildcard_import_beside_it_brings() {
    let base = "class Base:\n    pass\n";
    let either = "try:\n    from x import Base\nexcept ImportError:\n    from y import Base\n";
    for (taken, children) in [
        (either, vec!["b.Child"]),
        ("from gone import Base\n", vec![]),
        ("globals()['Base'] = object\n", vec![]),
    ] {
        let (_tree, engine) = build(&[
            ("a.py", taken),
            ("x.py", base),
            ("y.py", base),
            ("w.py", base),
            (
                "b.py",
                "from w import *\nfrom a import Base\n\n\nclass Child(Base):\n    pass\n",
            ),
        ]);

        assert_eq!(implementors(&engine, "w.Base"), Vec::<String>::new());
        assert_eq!(implementors(&engine, "x.Base"), children, "{taken}");
    }
}

#[test]
fn a_base_the_file_defines_is_never_the_class_a_wildcard_import_brings() {
    let base = "class Base:\n    pass\n";
    let child = format!("from w import *\n\n\n{base}\n\nclass Child(Base):\n    pass\n");
    let (_tree, engine) = build(&[("a.py", &child), ("w.py", base)]);

    assert_eq!(implementors(&engine, "a.Base"), ["a.Child"]);
    assert_eq!(implementors(&engine, "w.Base"), Vec::<String>::new());
}

#[test]
fn a_base_a_scope_around_the_class_binds_to_something_else_is_not_the_imported_one() {
    let base = "class Base:\n    def ping(self):\n        pass\n";
    let kid = "class Child(Base):\n    def run(self):\n        self.ping()\n";
    let within = |scope: &str| {
        let kid = kid.replace('\n', "\n    ");
        format!("from a import Base\nimport d\n\n\n{scope}\n    {kid}")
    };
    for (source, implemented) in [
        (within("def make(Base):"), vec![]),
        (within("def make():\n    Base = d.Base"), vec![]),
        (within("def make(*, Base=None):"), vec![]),
        (within("class Outer:\n    Base = d.Base"), vec![]),
        (within("def make(Other):"), vec!["a.Base"]),
        (within("class Outer:"), vec!["a.Base"]),
        (
            within("class Outer:\n    class Base:\n        def ping(self): pass\n"),
            vec!["b.Outer.Base"],
        ),
    ] {
        let (_tree, engine) = build(&[("a.py", base), ("d.py", base), ("b.py", &source)]);

        let found: Vec<&str> = ["a.Base", "d.Base", "b.Outer.Base"]
            .into_iter()
            .filter(|name| source.contains("class Base") || !name.starts_with("b."))
            .filter(|name| !implementors(&engine, name).is_empty())
            .collect();
        assert_eq!(found, implemented, "{source}");
        for name in implemented {
            let ping = format!("{name}.ping");
            assert!(
                (callers(&engine, &ping).iter())
                    .any(|(caller, _, _)| caller.ends_with("Child.run")),
                "{source}"
            );
        }
    }
}

#[test]
fn a_member_of_a_base_two_arms_leave_open_is_a_guess() {
    let base = "class Base:\n    def ping(self):\n        pass\n";
    let kid = "\n\nclass Child(Base):\n    def run(self):\n        self.ping()\n\n\nclass Low(Child):\n    \
               def go(self):\n        self.ping()\n\n\ndef make():\n    made = Low()\n    made.ping()\n";
    let either = |first: &str, second: &str| {
        format!(
            "if CHECKING:\n    from {first} import Base\nelse:\n    from {second} import Base\n{kid}"
        )
    };
    let through = |source: &str| {
        let (_tree, engine) = build(&[
            ("a.py", base),
            ("z.py", base),
            ("c.py", "from a import Base\n"),
            (
                "near.py",
                "class Base:\n    def ping(self):\n        pass\n\n\ndef aid():\n    pass\n",
            ),
            ("b.py", source),
        ]);
        assert_eq!(callers(&engine, "near.Base.ping"), [], "{source}");
        let mut found: Vec<(String, u8)> = (callers(&engine, "z.Base.ping").into_iter())
            .map(|(caller, _, confidence)| (caller, confidence))
            .collect();
        found.sort();
        found
    };
    let all = |confidence: u8| {
        ["b.Child.run", "b.Low.go", "b.make"].map(|caller| (caller.to_owned(), confidence))
    };

    let near = "from near import aid\n";
    assert_eq!(through(&format!("{near}{}", either("z", "a"))), all(15));
    assert_eq!(through(&format!("{near}{}", either("z", "gone"))), all(15));
    assert_eq!(through(&format!("{near}{}", either("a", "z"))), []);
    assert_eq!(through(&format!("{near}{}", either("z", "z"))), all(85));
}

#[test]
fn a_call_on_a_class_with_a_nearer_namesake_that_lacks_the_member_is_no_guess() {
    let (_tree, engine) = build(&[
        ("a.py", ""),
        (
            "z.py",
            "class Field:\n    @staticmethod\n    def preprocess():\n        pass\n",
        ),
        ("kit/near.py", "class Field:\n    pass\n"),
        (
            "kit/call.py",
            "from z import Field\n\n\ndef run():\n    Field.preprocess()\n",
        ),
    ]);

    assert_eq!(
        callers(&engine, "z.Field.preprocess"),
        [("kit.call.run".to_owned(), None, 85)]
    );
}

#[test]
fn a_read_of_a_field_only_an_open_base_holds_is_a_guess() {
    let base = "class Base:\n    size = 1\n";
    let kid = "\n\nclass Child(Base):\n    def run(self):\n        return self.size\n";
    let read = |other: &str| {
        let (_tree, engine) = build(&[
            ("a.py", base),
            ("z.py", base),
            (
                "b.py",
                &format!(
                    "try:\n    from z import Base\nexcept ImportError:\n    from {other} import Base\n{kid}"
                ),
            ),
        ]);
        let (_, graph) = engine.graph_of("a.py").expect("Python claims the file");
        let references = graph
            .references(
                Selector::new("z.Base.size", None),
                SiteQuery::new(usize::MAX),
            )
            .expect("the field is defined");
        (references.sites.iter())
            .map(|site| site.confidence)
            .collect::<Vec<_>>()
    };

    assert_eq!(read("gone"), [confidence::FIRST_PARTY]);
    assert_eq!(read("z"), [confidence::SAME_FILE]);
    assert_eq!(read("a"), Vec::<u8>::new());
}

#[test]
fn a_parent_an_import_leads_to_a_class_of_the_tree_is_no_outside_type() {
    let (_tree, engine) = build(&[
        ("a.py", DISPATCHER),
        (
            "b.py",
            "from a import Dispatcher as Base\n\n\nclass Child(Base):\n    pass\n",
        ),
        (
            "c.py",
            "from outside import Base\n\n\nclass Other(Base):\n    pass\n",
        ),
    ]);
    let (_, graph) = engine.graph_of("a.py").expect("Python claims the file");

    let outside = graph.implementations_outside("Base", 10);

    let found: Vec<&str> = (outside.found.iter())
        .map(|definition| definition.qualified_name)
        .collect();
    assert_eq!(found, ["c.Other"]);
    assert_eq!(implementors(&engine, "a.Dispatcher"), ["b.Child"]);
}

#[test]
fn a_base_in_a_class_body_is_the_one_that_body_binds_later() {
    let own = "class Base:\n    def ping(self):\n        pass\n";
    let nested = "    class Base:\n        def ping(self):\n            pass\n\n";
    let import = "    from a import Base\n\n";
    let kid = "    class Child(Base):\n        def run(self):\n            self.ping()\n";
    for (body, base, other) in [
        (format!("{nested}{import}{kid}"), "a.Base", "b.Outer.Base"),
        (format!("{import}{nested}{kid}"), "b.Outer.Base", "a.Base"),
    ] {
        let source = format!("class Outer:\n{body}");
        let (_tree, engine) = build(&[("a.py", own), ("b.py", &source)]);

        assert_eq!(implementors(&engine, base), ["b.Outer.Child"], "{source}");
        assert_eq!(implementors(&engine, other), Vec::<String>::new());
        assert_eq!(
            callers(&engine, &format!("{base}.ping")),
            [("b.Outer.Child.run".to_owned(), None, 85)],
            "{source}"
        );
    }
}

#[test]
fn a_registration_below_an_import_reads_the_imported_class() {
    let iface = "import abc\n\n\nclass Iface(abc.ABC):\n    pass\n";
    let own = "class Impl:\n    pass\n";
    let import = "from a import Impl\n";
    let registered = "from i import Iface\n\nIface.register(Impl)\n";
    for (source, class) in [
        (format!("{own}\n\n{import}{registered}"), "a.Impl"),
        (format!("{import}\n\n{own}\n\n{registered}"), "b.Impl"),
        (
            format!("{own}\n\nif CHECKS:\n    {import}{registered}"),
            "b.Impl",
        ),
    ] {
        let (_tree, engine) = build(&[("a.py", own), ("i.py", iface), ("b.py", &source)]);

        assert_eq!(implementors(&engine, "i.Iface"), [class], "{source}");
    }
}

#[test]
fn a_registration_of_a_name_a_function_binds_to_a_value_registers_no_imported_class() {
    let classes = "class Impl:\n    pass\n";
    let iface = "import abc\n\n\nclass Iface(abc.ABC):\n    pass\n";
    for (body, registered) in [
        (
            "def fill(other):\n    Iface.register(Impl)\n",
            vec!["a.Impl"],
        ),
        ("def fill(Impl):\n    Iface.register(Impl)\n", vec![]),
        (
            "def fill():\n    Impl = d.Impl\n    Iface.register(Impl)\n",
            vec![],
        ),
        (
            "def fill():\n    with d.Impl as Impl:\n        Iface.register(Impl)\n",
            vec![],
        ),
        (
            "def fill(Impl):\n    def late():\n        Iface.register(Impl)\n",
            vec![],
        ),
        ("def fill(Iface):\n    Iface.register(Impl)\n", vec![]),
    ] {
        let source = format!("import d\nfrom a import Impl\nfrom i import Iface\n\n\n{body}");
        let (_tree, engine) = build(&[
            ("a.py", classes),
            ("d.py", classes),
            ("i.py", iface),
            ("b.py", &source),
        ]);

        assert_eq!(implementors(&engine, "i.Iface"), registered, "{source}");
    }
}

#[test]
fn a_base_an_import_and_the_file_bind_is_the_one_bound_later() {
    let own = "class Base:\n    def ping(self):\n        pass\n";
    let import = "from a import Base\n";
    let kid = "class Child(Base):\n    def run(self):\n        self.ping()\n";
    for (source, base, other) in [
        (format!("{own}\n\n{import}\n\n{kid}"), "a.Base", "b.Base"),
        (format!("{import}\n\n{own}\n\n{kid}"), "b.Base", "a.Base"),
        (
            format!("{own}\n\nif CHECKS:\n    {import}\n\n{kid}"),
            "b.Base",
            "a.Base",
        ),
    ] {
        let (_tree, engine) = build(&[("a.py", own), ("b.py", &source)]);

        assert_eq!(implementors(&engine, base), ["b.Child"], "{source}");
        assert_eq!(implementors(&engine, other), Vec::<String>::new());
        assert_eq!(
            callers(&engine, &format!("{base}.ping")),
            [("b.Child.run".to_owned(), None, 85)],
            "{source}"
        );
        assert_eq!(callers(&engine, &format!("{other}.ping")), []);
    }
}

#[test]
fn a_base_an_import_in_a_function_binds_is_read_in_that_function_alone() {
    let (_tree, engine) = build(&[
        ("a.py", DISPATCHER),
        ("d.py", "class Dispatcher:\n    pass\n"),
        (
            "b.py",
            "from a import Dispatcher\n\n\ndef make():\n    from d import Dispatcher\n\n    \
             class Near(Dispatcher):\n        pass\n\n    return Near\n\n\n\
             class Chat(Dispatcher):\n    pass\n",
        ),
    ]);

    assert_eq!(implementors(&engine, "a.Dispatcher"), ["b.Chat"]);
    assert_eq!(implementors(&engine, "d.Dispatcher"), ["b.Near"]);
}

#[test]
fn a_base_no_import_binds_that_is_a_builtin_names_no_class_an_imported_module_holds() {
    let own = "class property:\n    def readable(self):\n        pass\n";
    let kid = "class Kid(property):\n    def write(self):\n        self.readable()\n";
    let (_tree, engine) = build(&[
        ("a.py", own),
        ("d.py", "import a\n"),
        ("b.py", &format!("import a\n\n\n{kid}")),
        ("c.py", &format!("import d\n\n\n{kid}")),
        ("e.py", &format!("from a import property\n\n\n{kid}")),
        ("f.py", &format!("import a\n\n\n{own}\n\n{kid}")),
    ]);

    assert_eq!(implementors(&engine, "a.property"), ["e.Kid"]);
    assert_eq!(implementors(&engine, "f.property"), ["f.Kid"]);
    let tiers: Vec<_> = callers(&engine, "a.property.readable")
        .into_iter()
        .filter(|&(_, _, tier)| tier >= 85)
        .map(|(caller, _, _)| caller)
        .collect();
    assert_eq!(tiers, ["e.Kid.write"]);
}

#[test]
fn a_base_the_imports_lead_outside_the_repository_names_no_class_they_reach() {
    let (_tree, engine) = build(&[
        ("a.py", DISPATCHER),
        ("kit.py", "import a\nfrom gone import Dispatcher\n"),
        (
            "b.py",
            "from kit import Dispatcher\n\n\nclass Chat(Dispatcher):\n    pass\n",
        ),
    ]);

    assert_eq!(implementors(&engine, "a.Dispatcher"), Vec::<String>::new());
}

#[test]
fn a_base_the_file_gives_a_value_lends_the_members_of_the_class_its_imports_reach() {
    let (_tree, engine) = build(&[
        ("a.py", DISPATCHER),
        (
            "far.py",
            "class Far:\n    def readable(self):\n        pass\n",
        ),
        (
            "b.py",
            "import a\nimport far\n\nDispatcher = a.Dispatcher\n\n\nclass Chat(Dispatcher):\n    \
             def write(self):\n        self.readable()\n",
        ),
    ]);

    let callers = callers(&engine, "a.Dispatcher.readable");
    assert!(
        (callers.iter()).any(|(caller, _, tier)| caller == "b.Chat.write" && *tier == 85),
        "{callers:?}"
    );
}

#[test]
fn a_call_on_an_instance_reads_by_its_name_alone_where_a_base_is_a_value_the_import_leads_to() {
    let (_tree, engine) = build(&[
        (
            "a.py",
            "class Dispatcher:\n    def readable(self):\n        pass\n\n\nPen = Dispatcher\n",
        ),
        (
            "b.py",
            "from a import Pen\n\n\nclass Kid(Pen):\n    pass\n\n\ndef work():\n    kid = Kid()\n    \
             kid.readable()\n",
        ),
    ]);

    let callers = callers(&engine, "a.Dispatcher.readable");
    assert!(
        (callers.iter()).any(|(caller, _, _)| caller == "b.work"),
        "{callers:?}"
    );
}

#[test]
fn a_registration_reads_the_interface_and_the_class_through_the_imports_that_bind_them() {
    let (_tree, engine) = build(&[
        ("a.py", ""),
        (
            "m.py",
            "class Concrete:\n    pass\n\n\nclass Plain:\n    pass\n",
        ),
        (
            "impl.py",
            "class Alias:\n    pass\n\n\ndef aid():\n    return 1\n",
        ),
        (
            "app.py",
            "import abc\n\nfrom impl import aid\nfrom m import Concrete as Alias\nfrom m import Plain\n\n\n\
             class Shape(abc.ABC):\n    pass\n\n\nclass Flat(abc.ABC):\n    pass\n\n\nShape.register(Alias)\n\
             Flat.register(Plain)\n",
        ),
        (
            "far.py",
            "from app import Flat as Level\n\n\nclass Board:\n    pass\n\n\nLevel.register(Board)\n",
        ),
    ]);

    assert_eq!(implementors(&engine, "app.Shape"), ["m.Concrete"]);
    assert_eq!(implementors(&engine, "app.Flat"), ["far.Board", "m.Plain"]);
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
