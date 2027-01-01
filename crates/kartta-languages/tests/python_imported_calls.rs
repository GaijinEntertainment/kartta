//! What a Python call through a name that a from-import takes binds, a bare one, one on a module that took the name and
//! one on what the name makes: the definition the import names, through each module that hands the name on, and no
//! namesake above a guess where the name cannot be followed to one.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;
use std::path::Path;

use kartta::{BuildOptions, Engine, Limits, SiteQuery, SymbolKind};

fn write(root: &Path, (path, source): (&str, &str)) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().expect("a file has a directory"))
        .expect("the directory is made");
    fs::write(path, source).expect("the file is written");
}

fn build(root: &Path) -> Engine {
    let mut options = BuildOptions::default();
    options.stamps = true;
    let languages = kartta_languages::select(["python"]).expect("the language is known");
    let outcome = Engine::build(root, &options, languages, None).expect("the tree builds");
    assert!(outcome.errors.is_empty());
    outcome.engine
}

/// The qualified name and the confidence of each callee of `caller`, a definition of the file at `path`.
fn callees_in(engine: &Engine, path: &str, caller: &str) -> Vec<(String, u8)> {
    let (_, graph) = engine.graph_of(path).expect("Python claims the file");
    let walk = graph
        .callees(caller, Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| (reached.symbol.qualified_name.to_owned(), reached.confidence))
        .collect()
}

/// As [`callees_in`], for `run` in `app.py`, which holds `source` beside `files`.
fn callees(files: &[(&str, &str)], source: &str) -> Vec<(String, u8)> {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for &file in files.iter().chain([&("app.py", source)]) {
        write(tree.path(), file);
    }
    callees_in(&build(tree.path()), "app.py", "run")
}

fn bound(callee: &str, confidence: u8) -> Vec<(String, u8)> {
    vec![(callee.to_owned(), confidence)]
}

const IMPL: &str = "class Column:\n    def __init__(self, name):\n        self.name = name\n\n\ndef only():\n    \
                    return 1\n";
const TESTING: &str = "def Column(name):\n    return name\n\n\ndef other():\n    return 1\n";

/// A package that hands `Column` on, beside a module of it that defines a namesake.
const PACKAGE: [(&str, &str); 3] = [
    ("pkg/__init__.py", "from .impl import Column\n"),
    ("pkg/impl.py", IMPL),
    ("pkg/testing.py", TESTING),
];

#[test]
fn a_call_of_an_imported_name_binds_the_definition_the_import_names() {
    for (imports, callee) in [
        (
            "from pkg import Column\nfrom pkg.testing import other\n",
            "Column",
        ),
        ("from pkg import Column\n", "Column"),
        (
            "from pkg.impl import Column\nfrom pkg.testing import other\n",
            "Column",
        ),
        ("from pkg.impl import Column\n", "Column"),
        (
            "from pkg.impl import only\nfrom pkg.testing import other\n",
            "only",
        ),
        (
            "from typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    from pkg import Column\n",
            "Column",
        ),
        (
            "try:\n    from pkg import Column\nexcept ImportError:\n    Column = None\n",
            "Column",
        ),
    ] {
        let source = format!("{imports}\n\ndef run():\n    return {callee}('x')\n");

        assert_eq!(
            callees(&PACKAGE, &source),
            bound(&format!("pkg.impl.{callee}"), 95),
            "{source}"
        );
    }
}

#[test]
fn a_use_of_an_imported_name_as_a_value_lists_under_the_definition_the_import_names() {
    let tree = tempfile::tempdir().expect("a temporary directory");
    let app = "from pkg import Column\nfrom pkg.testing import other\n\n\ndef run():\n    return [Column, other]\n";
    for file in PACKAGE.into_iter().chain([("app.py", app)]) {
        write(tree.path(), file);
    }
    let engine = build(tree.path());
    let (_, graph) = engine.graph_of("app.py").expect("Python claims the file");
    let users = |name| -> Vec<(&str, u8)> {
        let references = graph
            .references(name, SiteQuery::new(usize::MAX))
            .expect("the name is defined");
        (references.sites.iter())
            .map(|site| (site.site_of.qualified_name, site.confidence))
            .collect()
    };

    assert_eq!(users("pkg.impl.Column"), [("app.run", 95)]);
    assert_eq!(users("pkg.testing.Column"), []);
}

#[test]
fn a_name_an_import_in_a_function_takes_is_that_function_s_alone() {
    let files = [
        ("one.py", "def make():\n    pass\n"),
        ("two.py", "def make():\n    pass\n"),
        ("three.py", "def make():\n    pass\n"),
    ];
    for (source, callee) in [
        (
            "def near():\n    from one import make\n    make()\n\n\ndef run():\n    from two import make\n    make()\n",
            "two.make",
        ),
        (
            "from two import make\n\n\ndef near():\n    from one import make\n    make()\n\n\ndef run():\n    \
             make()\n",
            "two.make",
        ),
        (
            "from one import make\n\n\ndef run():\n    from two import make\n    make()\n",
            "two.make",
        ),
        (
            "from one import make\n\n\ndef run():\n    from two import make\n    return [make() for _ in 'a'], \
             (lambda: make())\n",
            "two.make",
        ),
        (
            "from two import make\n\n\ndef near():\n    from outside import make\n    make()\n\n\ndef run():\n    \
             make()\n",
            "two.make",
        ),
        (
            "def fill():\n    global make\n    from two import make\n\n\ndef near():\n    from one import make\n    \
             make()\n\n\ndef run():\n    make()\n",
            "two.make",
        ),
        (
            "class Holder:\n    from one import make\n\n\nfrom two import make\n\n\ndef run():\n    make()\n",
            "two.make",
        ),
    ] {
        assert_eq!(callees(&files, source), bound(callee, 95), "{source}");
    }
    let module = "from one import make\n\n\ndef near():\n    import make\n    make.up()\n\n\ndef run():\n    make()\n";
    assert_eq!(callees(&files, module), bound("one.make", 95));
    let member = "from one import make\n\n\ndef run():\n    import make\n    make.make()\n";
    assert_eq!(callees(&files, member), vec![]);
    let nested = "from one import make\n\n\ndef around():\n    from two import make\n\n    def run():\n        \
                  make()\n\n    return run\n";
    assert_eq!(callees(&files, nested), bound("two.make", 95));
    let outside =
        "from one import make\n\n\ndef run():\n    from outside import make\n    make()\n";
    assert_eq!(callees(&files, outside), vec![]);
}

#[test]
fn a_definition_beside_the_import_keeps_the_call_where_it_comes_last_or_the_import_may_not_run() {
    for (source, callee, confidence) in [
        (
            "from pkg import Column\n\n\ndef Column(name):\n    pass\n\n\ndef run():\n    Column('x')\n",
            "app.Column",
            80,
        ),
        (
            "try:\n    from pkg import Column\nexcept ImportError:\n    def Column(name):\n        pass\n\n\n\
             def run():\n    Column('x')\n",
            "app.Column",
            80,
        ),
        (
            "def Column(name):\n    pass\n\n\nfrom pkg import Column\n\n\ndef run():\n    Column('x')\n",
            "pkg.impl.Column",
            95,
        ),
        (
            "def Column(name):\n    pass\n\n\nif TYPE_CHECKING:\n    from pkg import Column\n\n\n\
             def run():\n    Column('x')\n",
            "app.Column",
            80,
        ),
        (
            "def run():\n    from pkg import Column\n\n    def Column(name):\n        pass\n\n    Column('x')\n",
            "app.Column",
            80,
        ),
        (
            "def run():\n    def Column(name):\n        pass\n\n    if CHECKS:\n        from pkg import Column\n    \
             Column('x')\n",
            "app.Column",
            80,
        ),
        (
            "def run():\n    def Column(name):\n        pass\n\n    from pkg import Column\n    Column('x')\n",
            "pkg.impl.Column",
            95,
        ),
        (
            "class run:\n    from pkg import Column\n\n    def Column(name):\n        pass\n\n    \
             made = Column('x')\n",
            "app.run.Column",
            80,
        ),
        (
            "def Column(name):\n    pass\n\n\ntry:\n    from outside import Column\nexcept ImportError:\n    pass\n\n\n\
             def run():\n    Column('x')\n",
            "app.Column",
            80,
        ),
        (
            "def Column(name):\n    pass\n\n\ntry:\n    from ._native import Column\nexcept ImportError:\n    \
             pass\n\n\ndef run():\n    Column('x')\n",
            "app.Column",
            80,
        ),
    ] {
        assert_eq!(
            callees(&PACKAGE, source),
            bound(callee, confidence),
            "{source}"
        );
    }
}

#[test]
fn a_wildcard_import_on_the_way_hands_on_the_public_names_of_its_module() {
    let namesake = (
        "far.py",
        "def make():\n    pass\n\n\ndef _hidden():\n    pass\n",
    );
    let parts = (
        "pkg/parts.py",
        "def make():\n    pass\n\n\ndef _hidden():\n    pass\n",
    );
    let starred = ("pkg/__init__.py", "from .parts import *\n");
    let source = "from pkg import make\n\n\ndef run():\n    make()\n";

    assert_eq!(
        callees(&[starred, parts, namesake], source),
        bound("pkg.parts.make", 70)
    );
    assert_eq!(
        callees(
            &[starred, parts, namesake],
            &source.replace("make", "_hidden")
        ),
        bound("far._hidden", 15),
        "a wildcard import leaves out a name with an underscore, so the call is a guess"
    );
}

#[test]
fn a_name_no_import_can_be_followed_for_binds_a_namesake_as_a_guess() {
    let namesake = ("far/tools.py", "def make():\n    pass\n");
    for (files, imports, callee, reason) in [
        (
            vec![("pkg/__init__.py", "from outside import *\n")],
            "from pkg import make",
            "far.tools.make",
            "a wildcard import of outside code may give the name",
        ),
        (
            vec![("pkg/__init__.py", "globals()['make'] = build()\n")],
            "from pkg import make",
            "far.tools.make",
            "the module computes the name",
        ),
        (
            vec![
                ("pkg/__init__.py", ""),
                ("pkg/make.py", "def make():\n    pass\n"),
            ],
            "from pkg import make",
            "pkg.make.make",
            "the name is a submodule, which no call calls",
        ),
        (
            vec![
                ("pkg/__init__.py", "from . import make\n"),
                ("pkg/make.py", "def make():\n    pass\n"),
            ],
            "from pkg import make",
            "pkg.make.make",
            "the package hands a submodule on",
        ),
        (
            vec![
                ("pkg/__init__.py", "from .loop import make\n"),
                ("pkg/loop.py", "from pkg import make\n"),
            ],
            "from pkg import make",
            "far.tools.make",
            "two modules take the name from each other",
        ),
        (
            vec![
                (
                    "pkg/__init__.py",
                    "try:\n    from outside import make\nexcept ImportError:\n    from .impl import make\n",
                ),
                ("pkg/impl.py", "def make():\n    pass\n"),
            ],
            "from pkg import make",
            "pkg.impl.make",
            "code outside the tree may give the name",
        ),
        (
            vec![],
            "from ._native import make",
            "far.tools.make",
            "no file is the module",
        ),
    ] {
        let files: Vec<(&str, &str)> = files.into_iter().chain([namesake]).collect();
        let source = format!("{imports}\n\n\ndef run():\n    make()\n");

        assert_eq!(callees(&files, &source), bound(callee, 15), "{reason}");
    }
}

#[test]
fn a_name_two_imports_give_one_scope_binds_where_both_name_one_definition() {
    let files = [
        ("pkg/__init__.py", "from .impl import make\n"),
        ("pkg/impl.py", "def make():\n    pass\n"),
        ("pkg/slow.py", "def make():\n    pass\n"),
    ];
    let either = |first: &str, second: &str| {
        format!(
            "try:\n    from {first} import make\nexcept ImportError:\n    from {second} import make\n\n\n\
             def run():\n    make()\n"
        )
    };

    assert_eq!(
        callees(&files, &either("pkg", "pkg.impl")),
        bound("pkg.impl.make", 95)
    );
    assert_eq!(
        callees(&files, &either("pkg.slow", "pkg.impl")),
        bound("pkg.slow.make", 15),
        "one of the two runs, and the source tries the first one first"
    );
    let guess = bound("pkg.impl.make", 15);
    assert_eq!(callees(&files, &either("outside", "pkg.impl")), guess);
    assert_eq!(callees(&files, &either("pkg", "outside")), guess);
    let handed_on = either("outside", "pkg.impl").replace("def run", "def other");
    let two = either("pkg.slow", "pkg.impl").replace("def run", "def other");
    let files: Vec<(&str, &str)> = files
        .into_iter()
        .chain([("app2.py", &*handed_on), ("app3.py", &*two)])
        .chain([("wild.py", "def make():\n    pass\n")])
        .collect();
    assert_eq!(callees(&files, &either("app2", "app2")), guess);
    assert_eq!(
        callees(
            &files,
            "from wild import *\nfrom app3 import make\n\n\ndef run():\n    make()\n"
        ),
        bound("pkg.slow.make", 15),
        "a name an import binds is none of a wildcard import beside it"
    );
}

#[test]
fn a_call_on_what_a_class_two_arms_leave_open_makes_binds_its_member_as_a_guess() {
    let files = [
        (
            "kit.py",
            "try:\n    from fast.boxes import Box\nexcept ImportError:\n    from slow import Box\n",
        ),
        ("fast/__init__.py", ""),
        ("slow.py", "class Box:\n    def open(self):\n        pass\n"),
        (
            "far.py",
            "class Crate:\n    def open(self):\n        pass\n\n    def close(self):\n        pass\n",
        ),
    ];
    let source =
        "from kit import Box\nimport far, kit\n\n\ndef run():\n    made = Box()\n    made.open()\n";
    for source in [source.to_owned(), source.replace("= Box", "= kit.Box")] {
        assert_eq!(
            callees(&files, &source),
            [
                ("slow.Box".to_owned(), 15),
                ("slow.Box.open".to_owned(), 15)
            ],
            "{source}"
        );
        let by_name = callees(&files, &source.replace("made.open", "made.close"));
        assert!(
            by_name
                .iter()
                .any(|(callee, _)| callee == "far.Crate.close"),
            "a class that may be another one shows no member to be missing: {by_name:?}"
        );
    }
}

#[test]
fn a_name_an_outside_module_gives_binds_no_definition() {
    let files = [
        ("compat.py", "from outside import make\n"),
        ("far/tools.py", "def make():\n    pass\n"),
        ("far/core/__init__.py", ""),
        ("far/core/clock.py", "def make():\n    pass\n"),
    ];
    for source in [
        "from clock import make\n\n\ndef run():\n    make()\n",
        "from compat import make\n\n\ndef run():\n    make()\n",
        "def run():\n    from compat import make\n    make()\n",
        "def run():\n    from outside import make\n    make()\n",
    ] {
        assert_eq!(callees(&files, source), vec![], "{source}");
    }
}

#[test]
fn an_attribute_of_a_package_comes_before_its_submodule_of_that_name() {
    let files = [
        ("pkg/__init__.py", "from .make import make\n"),
        ("pkg/make.py", "def make():\n    pass\n"),
        ("far.py", "def make():\n    pass\n"),
    ];

    assert_eq!(
        callees(&files, "from pkg import make\n\n\ndef run():\n    make()\n"),
        bound("pkg.make.make", 95)
    );
}

#[test]
fn a_function_called_default_binds_as_any_other() {
    let files = [
        ("pkg.py", "def default():\n    pass\n"),
        ("far.py", "def default():\n    pass\n"),
    ];

    assert_eq!(
        callees(
            &files,
            "from pkg import default\n\n\ndef run():\n    default()\n"
        ),
        bound("pkg.default", 95)
    );
}

#[test]
fn a_private_name_and_a_test_helper_bind_as_any_other() {
    let files = [
        ("tests/helpers.py", "def _build():\n    pass\n"),
        ("far.py", "def _build():\n    pass\n"),
    ];

    assert_eq!(
        callees(
            &files,
            "from tests.helpers import _build\n\n\ndef run():\n    _build()\n"
        ),
        bound("tests.helpers._build", 95)
    );
}

#[test]
fn a_module_past_the_import_s_probe_gives_a_name_only_where_it_defines_it() {
    let files = [
        ("lib/tool.py", "def make():\n    pass\n"),
        (
            "far.py",
            "def make():\n    pass\n\n\ndef other():\n    pass\n",
        ),
    ];

    assert_eq!(
        callees(
            &files,
            "from tool import make\n\n\ndef run():\n    make()\n"
        ),
        bound("lib.tool.make", 60)
    );
    assert_eq!(
        callees(
            &files,
            "from tool import other\n\n\ndef run():\n    other()\n"
        ),
        bound("far.other", 15)
    );
}

const RENAMED: [(&str, &str); 3] = [
    (
        "shapes.py",
        "def work():\n    pass\n\n\nclass Box:\n    def __init__(self):\n        pass\n\n    def open(self):\n        \
         pass\n\n    def close(self):\n        pass\n",
    ),
    (
        "kit/__init__.py",
        "from shapes import work as go, Box as Crate\nfrom shapes import work as _start\n",
    ),
    (
        "far.py",
        "def start():\n    pass\n\n\ndef go():\n    pass\n\n\nclass Chest:\n    def open(self):\n        pass\n",
    ),
];

#[test]
fn a_call_of_a_renamed_name_binds_the_definition_the_import_names() {
    for (source, callee, confidence) in [
        (
            "from shapes import work as start\n\n\ndef run():\n    start()\n",
            "shapes.work",
            95,
        ),
        (
            "from shapes import Box as Chest\n\n\ndef run():\n    Chest()\n",
            "shapes.Box",
            95,
        ),
        (
            "from kit import go as start\n\n\ndef run():\n    start()\n",
            "shapes.work",
            95,
        ),
        (
            "def run():\n    from kit import go\n    go()\n",
            "shapes.work",
            95,
        ),
        (
            "import kit\n\n\ndef run():\n    kit.go()\n",
            "shapes.work",
            95,
        ),
        (
            "from kit import *\n\n\ndef run():\n    go()\n",
            "shapes.work",
            70,
        ),
    ] {
        assert_eq!(
            callees(&RENAMED, source),
            bound(callee, confidence),
            "{source}"
        );
    }
}

#[test]
fn the_callers_of_a_definition_hold_the_calls_under_each_name_an_import_gives_it() {
    let tree = tempfile::tempdir().expect("a temporary directory");
    let app = "from kit import go\nfrom shapes import work as start\n\n\ndef near():\n    start()\n\n\ndef far():\n    \
               go()\n\n\ndef inside():\n    from shapes import work as begin\n    begin()\n";
    for file in RENAMED.into_iter().chain([("app.py", app)]) {
        write(tree.path(), file);
    }
    let engine = build(tree.path());
    let (_, graph) = engine
        .graph_of("shapes.py")
        .expect("Python claims the file");

    let walk = graph
        .callers("shapes.work", Limits::new(1))
        .expect("the name is defined");
    let mut callers: Vec<&str> = (walk.reached.iter())
        .map(|reached| reached.symbol.name)
        .collect();
    callers.sort_unstable();

    assert_eq!(callers, ["far", "inside", "near"]);
}

#[test]
fn a_call_on_what_a_renamed_class_makes_binds_the_member_of_that_class() {
    for (imports, made) in [
        ("from shapes import Box as Chest\n", "Chest()"),
        ("from kit import Crate\n", "Crate()"),
        ("import kit\n", "kit.Crate()"),
    ] {
        let source = format!("{imports}\n\ndef run():\n    made = {made}\n    made.open()\n");

        assert_eq!(
            callees(&RENAMED, &source),
            [
                ("shapes.Box".to_owned(), 95),
                ("shapes.Box.open".to_owned(), 85)
            ],
            "{source}"
        );
    }
}

#[test]
fn a_call_of_an_imported_name_of_a_chained_assignment_binds_the_statement() {
    let shapes = "class Dense:\n    pass\n\n\nMutable = Matrix = Dense\nPlain = Dense\n";
    let files = [
        ("shapes.py", shapes),
        ("far.py", "Matrix = None\nPlain = None\n"),
    ];
    for name in ["Mutable", "Matrix", "Plain"] {
        let source = format!("from shapes import {name}\n\n\ndef run():\n    return {name}()\n");

        assert_eq!(
            callees(&files, &source),
            bound(&format!("shapes.{name}"), 95)
        );
    }
}

const FIELD: &str = "class Base:\n    def shared(self):\n        pass\n\n\n\
                     class Field(Base):\n    handler = None\n\n    \
                     @staticmethod\n    def preprocess(value):\n        pass\n";
const NAMESAKE: &str = "class Field:\n    @staticmethod\n    def preprocess(value):\n        pass\n\n    \
                        def shared(self):\n        pass\n\n    def handler(self):\n        pass\n\n    \
                        def spare(self):\n        pass\n\n\n\
                        class Other:\n    def spare(self):\n        pass\n";

#[test]
fn a_call_on_an_imported_class_binds_the_member_of_the_class_the_import_names() {
    let files = [
        ("m1.py", NAMESAKE),
        ("m2.py", FIELD),
        ("pkg/__init__.py", "from m2 import Field\n"),
    ];
    for (source, callees_expected) in [
        (
            "from m2 import Field\n\n\ndef run():\n    Field.preprocess(1)\n",
            bound("m2.Field.preprocess", 85),
        ),
        (
            "from pkg import Field as Renamed\n\n\ndef run():\n    Renamed.preprocess(1)\n",
            bound("m2.Field.preprocess", 85),
        ),
        (
            "from m1 import Field\n\n\ndef run():\n    from m2 import Field\n    Field.preprocess(1)\n",
            bound("m2.Field.preprocess", 85),
        ),
        (
            "from m2 import Field\n\n\ndef run():\n    Field.shared(1)\n",
            bound("m2.Base.shared", 85),
        ),
        (
            "from m1 import Field\n\n\ndef run():\n    Field.shared(1)\n",
            bound("m1.Field.shared", 85),
        ),
        (
            "from m2 import Field\n\n\ndef run():\n    Field.handler()\n",
            vec![],
        ),
        (
            "from m2 import Field\n\n\ndef run():\n    Field.spare()\n",
            vec![],
        ),
        (
            "try:\n    from m2 import Field\nexcept ImportError:\n    from m1 import Field\n\n\n\
             def run():\n    Field.preprocess(1)\n",
            bound("m2.Field.preprocess", 15),
        ),
    ] {
        assert_eq!(callees(&files, source), callees_expected, "{source}");
    }
}

#[test]
fn a_call_on_a_class_a_wildcard_import_brings_binds_the_member_of_that_class() {
    let files = [
        ("m1.py", NAMESAKE),
        ("m2.py", FIELD),
        ("pkg/__init__.py", "from m2 import *\n"),
    ];
    for (source, callees_expected) in [
        (
            "from m2 import *\n\n\ndef run():\n    Field.preprocess(1)\n",
            bound("m2.Field.preprocess", 85),
        ),
        (
            "from pkg import *\n\n\ndef run():\n    Field.shared(1)\n",
            bound("m2.Base.shared", 85),
        ),
        (
            "from m2 import *\nfrom m1 import Field\n\n\ndef run():\n    Field.preprocess(1)\n",
            bound("m1.Field.preprocess", 85),
        ),
        (
            "from m2 import *\n\n\nclass Field:\n    def preprocess(value):\n        pass\n\n\n\
             def run():\n    Field.preprocess(1)\n",
            bound("app.Field.preprocess", 85),
        ),
    ] {
        assert_eq!(callees(&files, source), callees_expected, "{source}");
    }
}

#[test]
fn a_call_on_a_name_a_function_binds_is_none_on_the_class_an_import_binds_to_the_name() {
    let lib = (
        "lib.py",
        "class A:\n    @staticmethod\n    def go():\n        pass\n",
    );
    let local = "\n\nclass Local:\n    @staticmethod\n    def go():\n        pass\n\n\n";
    for (run, callee, confidence) in [
        (
            "def run(Alias: Local):\n    Alias.go()\n",
            "app.Local.go",
            80,
        ),
        (
            "def run():\n    Alias = Local\n    Alias.go()\n",
            "app.Local.go",
            80,
        ),
        (
            "def run(items):\n    return [Alias.go() for Alias in items]\n",
            "app.Local.go",
            80,
        ),
        ("def run():\n    Alias.go()\n", "lib.A.go", 85),
        (
            "def run():\n    from lib import A as Alias\n    Alias.go()\n",
            "lib.A.go",
            85,
        ),
        (
            "def run():\n    global Alias\n    Alias.go()\n    Alias = Local\n",
            "lib.A.go",
            85,
        ),
    ] {
        let source = format!("from lib import A as Alias{local}{run}");

        assert_eq!(
            callees(&[lib], &source),
            bound(callee, confidence),
            "{source}"
        );
    }
}

#[test]
fn a_call_on_a_name_a_package_holds_a_class_and_a_submodule_under_binds_the_class_first() {
    let bar = "class bar:\n    @classmethod\n    def make(cls):\n        pass\n\n    @classmethod\n    \
               def only(cls):\n        pass\n\n\ndef make():\n    pass\n\n\ndef loose():\n    pass\n";
    let files = [
        ("pkg/__init__.py", "from .bar import bar\n"),
        ("pkg/bar.py", bar),
    ];
    for (import, callee, callees_expected) in [
        ("from pkg import bar", "make", bound("pkg.bar.bar.make", 85)),
        ("from pkg import bar", "only", bound("pkg.bar.bar.only", 85)),
        ("from pkg import bar", "loose", bound("pkg.bar.loose", 95)),
        (
            "from pkg.bar import bar",
            "make",
            bound("pkg.bar.bar.make", 85),
        ),
    ] {
        let source = format!("{import}\n\n\ndef run():\n    bar.{callee}()\n");

        assert_eq!(callees(&files, &source), callees_expected, "{source}");
    }
}

#[test]
fn a_package_that_takes_a_name_from_itself_reads_the_submodule() {
    let bar = "def make():\n    pass\n";
    for after in [
        "def bar():\n    pass\n",
        "class bar:\n    def make(self):\n        pass\n",
        "from .other import bar\n",
    ] {
        let package =
            format!("from . import bar as _bar\n\n\ndef start():\n    _bar.make()\n\n\n{after}");
        let tree = tempfile::tempdir().expect("a temporary directory");
        for file in [
            ("pkg/__init__.py", package.as_str()),
            ("pkg/bar.py", bar),
            (
                "pkg/other.py",
                "class bar:\n    def make(self):\n        pass\n",
            ),
        ] {
            write(tree.path(), file);
        }

        assert_eq!(
            callees_in(&build(tree.path()), "pkg/__init__.py", "pkg.start"),
            bound("pkg.bar.make", 95),
            "{after}"
        );
    }
}

#[test]
fn a_use_of_a_name_an_outside_module_gives_lists_under_no_namesake() {
    let kit = (
        "kit.py",
        "class Sequence:\n    pass\n\n\ndef aid():\n    return 1\n",
    );
    let rest = "\n\nclass Row(Sequence):\n    pass\n\n\ndef run(items: Sequence):\n    \
                return isinstance(items, Sequence)\n";
    let stand_in = "from kit import aid\n\ntry:\n    from typing import Sequence\nexcept ImportError:\n    \
                    class Sequence:\n        pass\n";
    for (imports, target, uses) in [
        (
            "from typing import Sequence\n\nfrom kit import aid\n",
            "kit.Sequence",
            vec![],
        ),
        (
            "from kit import Sequence, aid\n",
            "kit.Sequence",
            vec![("app.Row", 95), ("app.run", 95), ("app.run", 95)],
        ),
        (
            stand_in,
            "app.Sequence",
            vec![("app.Row", 80), ("app.run", 80), ("app.run", 80)],
        ),
    ] {
        let tree = tempfile::tempdir().expect("a temporary directory");
        for file in [kit, ("app.py", &*format!("{imports}{rest}"))] {
            write(tree.path(), file);
        }
        let engine = build(tree.path());
        let (_, graph) = engine.graph_of("app.py").expect("Python claims the file");
        let references = graph
            .references(target, SiteQuery::new(usize::MAX))
            .expect("the name is defined");
        let found: Vec<(&str, u8)> = (references.sites.iter())
            .map(|site| (site.site_of.qualified_name, site.confidence))
            .collect();

        assert_eq!(found, uses, "{imports}");
    }
}

#[test]
fn a_use_of_a_name_that_held_a_value_before_its_class_lists_under_the_class() {
    let tree = tempfile::tempdir().expect("a temporary directory");
    let app = "Other = Flag = None\n\n\nclass Flag:\n    pass\n\n\ndef run():\n    return [Flag, Other]\n";
    write(tree.path(), ("app.py", app));
    let engine = build(tree.path());
    let (_, graph) = engine.graph_of("app.py").expect("Python claims the file");

    let references = graph
        .references("app.Flag", SiteQuery::new(usize::MAX))
        .expect("the name is defined");

    assert_eq!(references.symbol.kind, SymbolKind::Class);
    assert_eq!(references.total, 1);
}

#[test]
fn a_call_by_a_second_name_of_a_value_binds_what_the_value_s_own_name_stands_for() {
    let api = ("api.py", "from impl import choice as public\n");
    let kit = ("kit.py", "def choice(items):\n    return items[0]\n");
    let other = (
        "other.py",
        "def public(items):\n    return 3\n\n\ndef helper():\n    return 1\n",
    );
    for (imports, value, callee, confidence) in [
        ("import kit\n", "kit.choice", "kit.choice", 60),
        ("", "build()", "impl.choice", 95),
    ] {
        let source = format!("{imports}from other import helper\n\nchoice = {value}\n");

        assert_eq!(
            callees(
                &[api, kit, other, ("impl.py", &source)],
                "import api\n\n\ndef run():\n    api.public([1])\n"
            ),
            bound(callee, confidence),
            "{source}"
        );
    }
}

#[test]
fn a_call_on_a_module_binds_the_name_the_module_takes_and_no_other_of_a_file_it_imports() {
    let first = (
        "first.py",
        "def work():\n    pass\n\n\ndef helper():\n    pass\n",
    );
    let second = (
        "second.py",
        "def work():\n    pass\n\n\ndef helper():\n    pass\n",
    );
    let through =
        |module: &str, source: &str| callees(&[("mod.py", module), first, second], source);
    let go = "import mod\n\n\ndef run():\n    mod.work()\n";
    let takes_both = "from first import work\nfrom second import helper\n";

    assert_eq!(through(takes_both, go), bound("first.work", 95));
    let beside = format!("from second import helper\n{go}");
    assert_eq!(through(takes_both, &beside), bound("first.work", 95));
    assert_eq!(
        through("from first import *\n", go),
        bound("first.work", 70)
    );
    assert_eq!(through("from first import helper\n", go), vec![]);
    assert_eq!(through("import first\n", go), vec![]);
    assert_eq!(through("from outside import work\n", go), vec![]);
    let either =
        "try:\n    from first import work\nexcept ImportError:\n    from second import work\n";
    assert_eq!(through(either, go), bound("first.work", 15));
}

#[test]
fn a_name_several_packages_hand_on_binds_the_definition_the_last_one_takes() {
    let files = [
        ("db/__init__.py", "from .ops import *\n"),
        (
            "db/ops/__init__.py",
            "from .models import Create, Delete as Drop\n",
        ),
        (
            "db/ops/models.py",
            "class Create:\n    pass\n\n\nclass Delete:\n    pass\n",
        ),
        (
            "db/far.py",
            "class Create:\n    pass\n\n\nclass Drop:\n    pass\n",
        ),
    ];
    for (source, callee, confidence) in [
        (
            "from db import ops\n\n\ndef run():\n    ops.Create()\n",
            "db.ops.models.Create",
            95,
        ),
        (
            "import db\n\n\ndef run():\n    db.Create()\n",
            "db.ops.models.Create",
            70,
        ),
        (
            "import db\n\n\ndef run():\n    db.Drop()\n",
            "db.ops.models.Delete",
            70,
        ),
    ] {
        assert_eq!(
            callees(&files, source),
            bound(callee, confidence),
            "{source}"
        );
    }
}

#[test]
fn a_refresh_of_a_module_that_hands_a_name_on_answers_as_a_build_does() {
    let tree = tempfile::tempdir().expect("a temporary directory");
    let caller = "from pkg import make\n\n\ndef run():\n    make()\n";
    for file in [
        ("pkg/__init__.py", "from .one import make\n"),
        ("pkg/one.py", "def make():\n    pass\n"),
        ("pkg/two.py", "def make():\n    pass\n"),
        ("app.py", caller),
    ] {
        write(tree.path(), file);
    }
    let mut engine = build(tree.path());
    assert_eq!(
        callees_in(&engine, "app.py", "run"),
        bound("pkg.one.make", 95)
    );

    let package = "pkg/__init__.py";
    for (source, callee) in [
        ("from .two import make\n", Some("pkg.two.make")),
        ("from outside import make\n", None),
        ("def make():\n    pass\n", Some("pkg.make")),
    ] {
        write(tree.path(), (package, source));
        engine
            .refresh_paths([package], None)
            .expect("the refresh ends");

        let refreshed = callees_in(&engine, "app.py", "run");
        assert_eq!(
            refreshed,
            callee.map_or_else(Vec::new, |callee| bound(callee, 95)),
            "{source}"
        );
        assert_eq!(
            refreshed,
            callees_in(&build(tree.path()), "app.py", "run"),
            "{source}"
        );
    }
}
