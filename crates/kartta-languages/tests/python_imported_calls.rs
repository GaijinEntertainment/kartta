//! What a bare Python call of a name that a from-import takes binds: the definition the import names, through each
//! module that hands the name on, and no namesake above a guess where the name cannot be followed to one.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;
use std::path::Path;

use kartta::{BuildOptions, Engine, Limits, SiteQuery};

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
    assert_eq!(
        callees(&files, source),
        [
            ("slow.Box".to_owned(), 15),
            ("slow.Box.open".to_owned(), 15)
        ]
    );
    let by_name = callees(&files, &source.replace("made.open", "made.close"));
    assert!(
        by_name
            .iter()
            .any(|(callee, _)| callee == "far.Crate.close"),
        "a class that may be another one shows no member to be missing: {by_name:?}"
    );
}

#[test]
fn a_name_an_outside_module_gives_binds_no_definition() {
    let files = [
        ("compat.py", "from outside import make\n"),
        ("far/tools.py", "def make():\n    pass\n"),
    ];
    for source in [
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
