//! What a Python call on a name an import binds to a module of the tree binds: what the module holds under the call's
//! name, and no namesake the module does not hold. Beside it, how sure a call on a value binds a member that module
//! declares.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};

/// The qualified name and the confidence of each callee of `run` in `app.py`, which holds `source` beside
/// [`MODULES`].
fn callees(source: &str) -> Vec<(String, u8)> {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for directory in ["package", "scripts"] {
        fs::create_dir(tree.path().join(directory)).expect("the directory is made");
    }
    for (path, source) in MODULES.iter().chain([&("app.py", source)]) {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(["python"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    let (_, graph) = (outcome.engine)
        .graph_of("app.py")
        .expect("Python claims the file");
    let walk = graph
        .callees("run", Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| (reached.symbol.qualified_name.to_owned(), reached.confidence))
        .collect()
}

fn bound(callee: &str, confidence: u8) -> Vec<(String, u8)> {
    vec![(callee.to_owned(), confidence)]
}

const MODULES: [(&str, &str); 19] = [
    ("plain.py", "def helper():\n    pass\n"),
    ("starred.py", "from outside import *\n"),
    (
        "elsewhere.py",
        "class Elsewhere:\n    def namesake(self):\n        pass\n\n    def helper(self):\n        pass\n\n    \
         def handed(self):\n        pass\n",
    ),
    (
        "chooser.py",
        "class Chooser:\n    def choice(self):\n        pass\n\n    def hidden(self):\n        pass\n\n\
         _inst = Chooser()\nchoice = _inst.choice\n",
    ),
    (
        "lazy.py",
        "def __getattr__(name):\n    return resolve(name)\n",
    ),
    (
        "filled.py",
        "for name in ('namesake',):\n    globals()[name] = make(name)\n",
    ),
    (
        "replaced.py",
        "import sys\n\nsys.modules[__name__] = make()\n",
    ),
    ("package/__init__.py", "from ._parts import handed\n"),
    ("package/_parts.py", "def handed():\n    pass\n"),
    ("package/sub.py", "def deep():\n    pass\n"),
    ("stranger.py", "def handed():\n    pass\n"),
    ("native_buf.py", "from _native import Buffer\n"),
    (
        "written.py",
        "class Buffer:\n    def drain(self):\n        pass\n",
    ),
    ("fallback.py", "def only_here():\n    pass\n"),
    (
        "shapes.py",
        "class Shelf:\n    def append(self, row):\n        pass\n",
    ),
    (
        "stubbed.py",
        "class Told:\n    def told(self):\n        pass\n",
    ),
    (
        "stubbed.pyi",
        "class Told:\n    def told(self) -> None: ...\n",
    ),
    ("shared.py", "def ours():\n    pass\n"),
    ("scripts/shared.py", "def theirs():\n    pass\n"),
];

#[test]
fn a_call_on_a_module_binds_no_namesake_the_module_does_not_hold() {
    for source in [
        "import plain\n\ndef run():\n    plain.namesake()\n",
        "import plain as p\n\ndef run():\n    p.namesake()\n",
        "import starred\n\ndef run():\n    starred.namesake()\n",
        "from package import sub\n\ndef run():\n    sub.namesake()\n",
        "import chooser\n\ndef run():\n    chooser.hidden()\n",
    ] {
        assert_eq!(callees(source), Vec::new(), "{source}");
    }
}

#[test]
fn a_call_on_a_module_binds_its_own_definition_over_a_nearer_method_of_the_name() {
    for (source, callee) in [
        (
            "import plain\n\nclass Near:\n    def helper(self):\n        pass\n\ndef run():\n    plain.helper()\n",
            "plain.helper",
        ),
        (
            "from package import sub as s\n\ndef run():\n    s.deep()\n",
            "package.sub.deep",
        ),
        (
            "import package.sub as s\n\ndef run():\n    s.deep()\n",
            "package.sub.deep",
        ),
    ] {
        assert_eq!(callees(source), bound(callee, 95), "{source}");
    }
}

#[test]
fn a_call_on_a_module_binds_what_it_holds_under_a_name_it_does_not_define() {
    for (source, callee, confidence) in [
        (
            "import chooser\n\ndef run():\n    chooser.choice()\n",
            "chooser.Chooser.choice",
            70,
        ),
        (
            "import package\n\ndef run():\n    package.handed()\n",
            "package._parts.handed",
            95,
        ),
        (
            "import package\n\nclass Near:\n    def handed(self):\n        pass\n\ndef run():\n    package.handed()\n",
            "package._parts.handed",
            95,
        ),
        (
            "import package.sub\n\ndef run():\n    package.sub.deep()\n",
            "package.sub.deep",
            70,
        ),
    ] {
        assert_eq!(callees(source), bound(callee, confidence), "{source}");
    }
}

#[test]
fn a_call_on_a_module_that_answers_names_its_file_does_not_show_binds_by_the_name() {
    for module in ["lazy", "filled", "replaced"] {
        let source = format!("import {module}\n\ndef run():\n    {module}.namesake()\n");

        assert_eq!(
            callees(&source),
            bound("elsewhere.Elsewhere.namesake", 60),
            "{module}"
        );
    }
}

#[test]
fn a_call_on_a_module_two_directories_hold_binds_what_the_one_around_the_caller_does() {
    let source = "import shared\n\ndef run():\n    shared.ours()\n";

    assert_eq!(callees(source), bound("shared.ours", 95));
    assert_eq!(callees(&source.replace("ours", "theirs")), Vec::new());
}

#[test]
fn a_call_on_a_value_binds_an_imported_module_s_member_as_a_guess_unless_one_name_tells_its_class()
{
    for (source, callee, confidence) in [
        (
            "import shapes\n\ndef run(rows):\n    rows.append(1)\n",
            "shapes.Shelf.append",
            15,
        ),
        (
            "import shapes\n\ndef run(shelf):\n    shelf.append(1)\n",
            "shapes.Shelf.append",
            70,
        ),
        (
            "import elsewhere\n\ndef run(value):\n    value.helper()\n",
            "elsewhere.Elsewhere.helper",
            15,
        ),
        (
            "import elsewhere\n\ndef run(value):\n    value.namesake()\n",
            "elsewhere.Elsewhere.namesake",
            70,
        ),
        (
            "import shapes\n\nclass Pile:\n    def append(self, row):\n        pass\n\n    def run(self):\n        \
             self.append(1)\n\nclass Heap:\n    def append(self, row):\n        pass\n",
            "app.Pile.append",
            80,
        ),
        (
            "import elsewhere\n\nclass Pile:\n    def helper(self):\n        pass\n\n    def run(self):\n        \
             self.helper()\n\nclass Heap:\n    def helper(self):\n        pass\n",
            "app.Pile.helper",
            80,
        ),
        (
            "import plain\n\nclass Pile:\n    def helper(self):\n        pass\n\n    def run(self):\n        \
             self.helper()\n\nclass Heap:\n    def helper(self):\n        pass\n",
            "app.Pile.helper",
            80,
        ),
        (
            "import plain\n\ndef run(value):\n    value.helper()\n",
            "plain.helper",
            15,
        ),
        (
            "import package._parts\n\ndef run():\n    package._parts.handed()\n",
            "package._parts.handed",
            70,
        ),
        (
            "import stubbed\n\ndef run(value):\n    value.told()\n",
            "stubbed.Told.told",
            70,
        ),
    ] {
        assert_eq!(callees(source), bound(callee, confidence), "{source}");
    }
}

#[test]
fn a_call_on_a_name_bound_to_more_than_one_module_binds_by_the_name() {
    for (source, callee, confidence) in [
        (
            "try:\n    import plain as mod\nexcept ImportError:\n    import fallback as mod\n\n\
             def run():\n    mod.only_here()\n",
            "fallback.only_here",
            70,
        ),
        (
            "try:\n    import plain\nexcept ImportError:\n    plain = None\n\ndef run():\n    plain.namesake()\n",
            "elsewhere.Elsewhere.namesake",
            60,
        ),
        (
            "import plain\n\ndef run(plain):\n    plain.namesake()\n",
            "elsewhere.Elsewhere.namesake",
            60,
        ),
    ] {
        assert_eq!(callees(source), bound(callee, confidence), "{source}");
    }
}

#[test]
fn an_object_a_module_makes_of_a_class_the_graph_does_not_hold_binds_no_member_of_a_namesake() {
    let source =
        "import native_buf\n\ndef run():\n    buffer = native_buf.Buffer()\n    buffer.drain()\n";

    assert_eq!(callees(source), Vec::new());
}
