//! How a Python extraction resolves against its file's path and the repository: the module that qualifies its
//! symbols, the files its imports include, and the test and generated code a path marks.

use kartta_lang::{Extraction, Language, MemoryRepository};
use kartta_lang_python::Python;

fn resolve(files: &MemoryRepository, source: &[u8], path: &str) -> Extraction {
    let python = Python::new();
    let resolver = python.resolver(files);

    resolver.resolve(python.extract(source), path, files)
}

fn includes(files: &[&str], source: &[u8], path: &str) -> Vec<String> {
    let files = MemoryRepository::of_paths(files.iter().copied());
    resolve(&files, source, path)
        .includes
        .into_iter()
        .map(|include| include.target)
        .collect()
}

const DEFINITION: &[u8] = b"def anchor():\n    pass\n";

#[test]
fn every_symbol_is_qualified_by_the_module_its_path_names() {
    let extraction = resolve(
        &MemoryRepository::default(),
        b"VERSION = 1\nclass Service:\n    def greet(self):\n        pass\n",
        "pkg/service.py",
    );
    let names: Vec<&str> = extraction
        .symbols
        .iter()
        .map(|symbol| symbol.qualified_name.as_str())
        .collect();

    assert_eq!(
        names,
        [
            "pkg.service.VERSION",
            "pkg.service.Service",
            "pkg.service.Service.greet"
        ]
    );
    assert_eq!(extraction.symbols[2].owner.as_deref(), Some("Service"));
}

#[test]
fn an_overload_joins_no_definition_of_another_file() {
    let source = b"from typing import overload\n@overload\ndef f(a): ...\ndef f(a):\n    pass\n";
    let keys = |path| -> Vec<String> {
        (resolve(&MemoryRepository::default(), source, path).callables)
            .into_iter()
            .map(|callable| callable.key)
            .collect()
    };

    assert_eq!(keys("a/api.py"), ["a/api.py#1", "a/api.py#1"]);
    assert_eq!(keys("b/api.py"), ["b/api.py#1", "b/api.py#1"]);
}

#[test]
fn a_stub_names_the_module_of_its_source() {
    let extraction = resolve(&MemoryRepository::default(), DEFINITION, "pkg/api.pyi");

    assert_eq!(extraction.symbols[0].qualified_name, "pkg.api.anchor");
}

#[test]
fn a_claimed_extension_in_any_case_is_no_part_of_the_module_name() {
    for path in ["pkg/stub.PYI", "pkg/stub.Py"] {
        let extraction = resolve(&MemoryRepository::default(), DEFINITION, path);

        assert_eq!(
            extraction.symbols[0].qualified_name, "pkg.stub.anchor",
            "{path}"
        );
    }
}

#[test]
fn a_package_initializer_names_the_module_of_its_directory() {
    let package = resolve(
        &MemoryRepository::default(),
        DEFINITION,
        "pkg/sub/__init__.py",
    );
    let root = resolve(&MemoryRepository::default(), DEFINITION, "__init__.pyi");
    let lookalike = resolve(
        &MemoryRepository::default(),
        DEFINITION,
        "pkg/my__init__.py",
    );

    assert_eq!(package.symbols[0].qualified_name, "pkg.sub.anchor");
    assert_eq!(root.symbols[0].qualified_name, "anchor");
    assert_eq!(lookalike.symbols[0].qualified_name, "pkg.my__init__.anchor");
}

#[test]
fn an_import_that_names_a_file_is_an_include_and_any_other_is_kept_as_written() {
    let extraction = resolve(
        &MemoryRepository::of_paths([
            "pkg/service.py",
            "pkg/name.py",
            "pkg/sibling.py",
            "app/config.py",
        ]),
        b"import os\nimport app.config\nfrom . import sibling, name as aliased\n",
        "pkg/service.py",
    );
    let imports: Vec<(&str, Vec<&str>, u32)> = extraction
        .imports
        .iter()
        .map(|import| {
            (
                import.module.as_str(),
                import.names.iter().map(String::as_str).collect(),
                import.line,
            )
        })
        .collect();
    let targets: Vec<&str> = extraction
        .includes
        .iter()
        .map(|include| include.target.as_str())
        .collect();

    assert_eq!(imports, [("os", vec![], 1)]);
    assert_eq!(targets, ["app/config.py", "pkg/sibling.py", "pkg/name.py"]);
}

#[test]
fn a_future_import_is_recorded_and_never_probes_the_repository() {
    let extraction = resolve(
        &MemoryRepository::of_paths(["__future__.py", "pkg/api.py"]),
        b"from __future__ import annotations\n\ndef anchor():\n    pass\n",
        "pkg/api.py",
    );

    assert_eq!(extraction.imports.len(), 1);
    assert_eq!(extraction.imports[0].module, "__future__");
    assert_eq!(extraction.imports[0].names, ["annotations"]);
    assert_eq!(extraction.includes.len(), 0);
}

#[test]
fn a_module_outside_the_repository_adds_no_include() {
    let targets = includes(
        &["pkg/service.py", "pkg/other.py"],
        b"import os\nfrom collections import OrderedDict\n",
        "pkg/service.py",
    );

    assert_eq!(targets, Vec::<String>::new());
}

#[test]
fn an_absolute_import_of_a_module_the_repository_does_not_hold_binds_its_names_outside_it() {
    let extraction = resolve(
        &MemoryRepository::of_paths([
            "pkg/service.py",
            "app/__init__.py",
            "app/config.py",
            "tools/envflags.py",
            "vendor/code_index/search.py",
        ]),
        b"import json\nimport os.path\nimport xml.etree as tree\n\
          from sphinx.util import Field, Typed as T\nfrom outside import *\nfrom . import missing\n\
          import app.config\nimport app.native\nfrom envflags import envbool\n\
          from code_index import search\n",
        "pkg/service.py",
    );
    let bindings: Vec<(Option<&str>, &str)> = (extraction.bindings.iter())
        .filter(|binding| binding.target_dir.is_none())
        .map(|binding| (binding.alias.as_deref(), binding.last_segment.as_str()))
        .collect();

    assert_eq!(
        bindings,
        [
            (None, "json"),
            (None, "os"),
            (Some("tree"), "etree"),
            (Some("Field"), "util"),
            (Some("T"), "util"),
        ]
    );
    let modules: Vec<&str> = (extraction.bindings.iter())
        .filter(|binding| binding.alias.is_none())
        .filter_map(|binding| binding.target_dir.as_deref())
        .collect();
    assert_eq!(modules, ["app/__init__.py"]);
}

/// The definition whose body alone binds a name, the name, the module it is taken from and its name there.
type Item = (Option<u32>, String, Option<String>, String);

/// Each name the from-imports of the file `pkg/service.py` holding `source` take, in a repository of `files`.
fn items(files: &[&str], source: &str) -> Vec<Item> {
    let files = MemoryRepository::of_paths(files.iter().copied().chain(["pkg/service.py"]));
    let extraction = resolve(&files, source.as_bytes(), "pkg/service.py");
    (extraction.bindings.into_iter())
        .filter_map(|binding| {
            let scope = binding.scope.map(|scope| scope.0);
            Some((
                scope,
                binding.alias?,
                binding.target_dir,
                binding.last_segment,
            ))
        })
        .collect()
}

fn item(scope: Option<u32>, name: &str, module: &str) -> Item {
    (
        scope,
        name.to_owned(),
        Some(module.to_owned()),
        name.to_owned(),
    )
}

#[test]
fn a_from_import_binds_each_name_to_the_item_of_the_module_it_takes_it_from() {
    let files = [
        "app/__init__.py",
        "app/config.py",
        "lib/tool.py",
        "one/kit/__init__.py",
        "one/kit/part.py",
        "two/kit/__init__.py",
        "two/kit/part.py",
        "space/near.py",
    ];
    for (source, bound) in [
        (
            "from app import make, config\n",
            vec![
                item(None, "make", "app/__init__.py"),
                item(None, "config", "app/__init__.py"),
            ],
        ),
        (
            "from app.config import read\n",
            vec![item(None, "read", "app/config.py")],
        ),
        (
            "from ..app import make\n",
            vec![item(None, "make", "app/__init__.py")],
        ),
        (
            "from tool import run\n",
            vec![item(None, "run", "lib/tool.py")],
        ),
        (
            "from kit.part import run\n",
            vec![
                item(None, "run", "one/kit/part.py"),
                item(None, "run", "two/kit/part.py"),
            ],
        ),
        (
            "from ._native import run\n",
            vec![item(None, "run", "._native")],
        ),
        (
            "from space import near, far\n",
            vec![item(None, "far", "space")],
        ),
        (
            "from app.config import *\n",
            vec![(
                None,
                ".".to_owned(),
                Some("app/config.py".to_owned()),
                String::new(),
            )],
        ),
        ("from outside import *\n", vec![]),
    ] {
        assert_eq!(items(&files, source), bound, "{source}");
    }
}

#[test]
fn a_name_a_body_imports_is_bound_in_that_body_and_an_outside_one_for_the_file_too() {
    let files = ["app/__init__.py"];
    let outside = |scope| (scope, "far".to_owned(), None, "outside".to_owned());

    assert_eq!(
        items(
            &files,
            "class Holder:\n    from app import held\n\ndef run():\n    from app import make\n    \
             from outside import far\n",
        ),
        [
            item(Some(0), "held", "app/__init__.py"),
            item(Some(1), "make", "app/__init__.py"),
            outside(Some(1)),
            outside(None),
        ]
    );
    assert_eq!(
        items(
            &files,
            "from app import far\n\ndef run():\n    from outside import far\n"
        ),
        [item(None, "far", "app/__init__.py"), outside(Some(0))],
        "the module holds the name for the rest of the file"
    );
}

#[test]
fn a_definition_of_the_body_that_imports_holds_the_name_after_the_import_or_beside_one_that_may_not_run()
 {
    let files = ["app/__init__.py"];
    let imported = [item(None, "make", "app/__init__.py")];
    let native = [item(None, "make", "._native")];
    let in_a_function = [item(Some(0), "make", "app/__init__.py")];
    for (source, bound) in [
        (
            "from app import make\n\ndef make():\n    pass\n",
            [].as_slice(),
        ),
        ("from app import make\n\nclass make:\n    pass\n", &[]),
        (
            "def make():\n    pass\n\nfrom ._native import make\n",
            &native,
        ),
        (
            "def make():\n    pass\n\ntry:\n    from ._native import make\nexcept ImportError:\n    pass\n",
            &[],
        ),
        (
            "def make():\n    pass\n\nif CHECKS:\n    from app import make\n",
            &[],
        ),
        (
            "if POSIX:\n    def make():\n        pass\nelse:\n    from app import make\n",
            &[],
        ),
        (
            "def make():\n    pass\n\ntry:\n    start()\nfinally:\n    from app import make\n",
            &imported,
        ),
        (
            "try:\n    import fast\nexcept ImportError:\n    from app import make\n\ndef make():\n    pass\n",
            &[],
        ),
        (
            "try:\n    from outside import make\nexcept ImportError:\n    def make():\n        pass\n",
            &[],
        ),
        ("def make():\n    pass\n\nfrom app import make\n", &imported),
        ("from app import make\n\nmake = wrap(make)\n", &imported),
        (
            "from app import make\n\nclass Near:\n    def make(self):\n        pass\n",
            &imported,
        ),
        (
            "from app import make\n\ndef near():\n    def make():\n        pass\n",
            &imported,
        ),
        (
            "def near():\n    from app import make\n\n    def make():\n        pass\n",
            &[],
        ),
        (
            "def near():\n    def make():\n        pass\n\n    if CHECKS:\n        from app import make\n",
            &[],
        ),
        (
            "def near():\n    def make():\n        pass\n\n    from app import make\n",
            &in_a_function,
        ),
        (
            "def near():\n    from app import make\n\ndef make():\n    pass\n",
            &in_a_function,
        ),
        (
            "class Near:\n    from app import make\n\n    def make(self):\n        pass\n",
            &[],
        ),
    ] {
        assert_eq!(items(&files, source), bound, "{source}");
    }
}

/// Each name the file `pkg/service.py` holding `source` binds to a module, with the file of the module.
fn bound_modules(source: &[u8]) -> Vec<(String, Option<String>)> {
    bound_modules_among(
        &[
            "pkg/__init__.py",
            "pkg/near.py",
            "app/__init__.py",
            "app/config.py",
            "loose/tool.py",
        ],
        source,
    )
}

/// As [`bound_modules`], in a repository of `files` and the file itself.
fn bound_modules_among(files: &[&str], source: &[u8]) -> Vec<(String, Option<String>)> {
    let files = MemoryRepository::of_paths(files.iter().copied().chain(["pkg/service.py"]));
    let extraction = resolve(&files, source, "pkg/service.py");
    (extraction.bindings.into_iter())
        .filter(|binding| binding.alias.is_none())
        .map(|binding| (binding.last_segment, binding.target_dir))
        .collect()
}

fn to_file(name: &str, file: &str) -> (String, Option<String>) {
    (name.to_owned(), Some(file.to_owned()))
}

#[test]
fn an_import_binds_the_name_it_writes_to_the_file_of_the_module() {
    assert_eq!(
        bound_modules(
            b"import app.config\nimport app.config as settings\nfrom app import config, missing\n\
              from app import config as c\nfrom . import near\nfrom loose import tool\n\
              from app.config import read\nimport loose.tool\n",
        ),
        [
            to_file("app", "app/__init__.py"),
            to_file("settings", "app/config.py"),
            to_file("config", "app/config.py"),
            to_file("c", "app/config.py"),
            to_file("near", "pkg/near.py"),
            to_file("tool", "loose/tool.py"),
        ]
    );
}

#[test]
fn a_file_beside_the_importing_one_in_a_package_answers_a_relative_import_alone() {
    let files = ["pkg/__init__.py", "pkg/json.py"];
    let outside = [("json".to_owned(), None)];
    let near = [to_file("json", "pkg/json.py")];

    assert_eq!(bound_modules_among(&files, b"import json\n"), outside);
    assert_eq!(
        bound_modules_among(&["pkg/__init__.pyi", "pkg/json.py"], b"import json\n"),
        outside
    );
    assert_eq!(bound_modules_among(&files, b"from . import json\n"), near);
    assert_eq!(
        bound_modules_among(&["pkg/json.py"], b"import json\n"),
        near,
        "a directory that is no package can be that of a script"
    );
    assert_eq!(
        includes(
            &["__init__.py", "json.py", "main.py"],
            b"import json\n",
            "main.py"
        ),
        ["json.py"],
        "the tree does not hold the directory around a package at its root"
    );
    let among = ["a/pkg/__init__.py", "a/pkg/app/tool.py", "a/app/tool.py"];
    for source in ["import app.tool\n", "from app import tool\n"] {
        assert_eq!(
            includes(&among, source.as_bytes(), "a/pkg/main.py"),
            ["a/app/tool.py"],
            "{source}"
        );
    }
}

#[test]
fn a_module_of_the_nearest_import_root_takes_its_name_whatever_another_directory_holds() {
    for (files, source, bound) in [
        (
            ["tool.py", "pkg/tool.py", "other/tool.py"].as_slice(),
            "import tool\n",
            to_file("tool", "pkg/tool.py"),
        ),
        (
            &["tool.py", "other/tool.py"],
            "import tool as t\n",
            to_file("t", "tool.py"),
        ),
        (
            &["app/tool.py", "pkg/app/tool.py"],
            "import app.tool as t\n",
            to_file("t", "pkg/app/tool.py"),
        ),
        (
            &["pkg/app/tool.py", "other/app/tool.py"],
            "from app import tool\n",
            to_file("tool", "pkg/app/tool.py"),
        ),
        (
            &["tool.py", "other/__init__.py", "other/tool.py"],
            "import tool\n",
            to_file("tool", "tool.py"),
        ),
        (
            &["pkg/tool/__init__.py", "other/tool/__init__.py"],
            "import tool\n",
            to_file("tool", "pkg/tool/__init__.py"),
        ),
        (
            &["pkg/tool.py", "stubs/tool.pyi"],
            "import tool\n",
            to_file("tool", "pkg/tool.py"),
        ),
        (
            &["pkg/tool.pyi", "pkg/tools.pyi"],
            "import tool\n",
            to_file("tool", "pkg/tool.pyi"),
        ),
        (
            &["app/tool.py", "other/tool.py"],
            "from app import tool\n",
            to_file("tool", "app/tool.py"),
        ),
        (
            &["app/tool.py", "myapp/tool.py"],
            "from app import tool\n",
            to_file("tool", "app/tool.py"),
        ),
        (
            &["pkg/tool.py", "other/tool.py"],
            "from . import tool\n",
            to_file("tool", "pkg/tool.py"),
        ),
    ] {
        let modules = bound_modules_among(files, source.as_bytes());

        assert_eq!(modules, [bound], "{source} among {files:?}");
    }
}

#[test]
fn a_package_no_directory_around_the_file_holds_is_found_by_its_name() {
    for (source, included) in [
        ("import kit\n", ["lib/kit/__init__.py"].as_slice()),
        ("import kit.part\n", &["lib/kit/part.py"]),
        ("from kit import cut\n", &["lib/kit/__init__.py"]),
        (
            "from kit import part\n",
            &["lib/kit/__init__.py", "lib/kit/part.py"],
        ),
        ("from kit.part import run\n", &["lib/kit/part.py"]),
        ("import kit.sub\n", &["lib/kit/sub/__init__.py"]),
        ("import stubs\n", &["typed/stubs/__init__.pyi"]),
        ("import sub\n", &[]),
        ("import json\n", &[]),
        ("import bit\n", &[]),
    ] {
        let files = [
            "lib/kit/__init__.py",
            "lib/kit/__init__.pyi",
            "lib/kit/part.py",
            "lib/kit/sub/__init__.py",
            "lib/kit/sub/kit.py",
            "lib/bit.py",
            "stubs/kit/__init__.pyi",
            "stubs/kit/part.pyi",
            "tests/kit/__init__.py",
            "tests/data/json/__init__.py",
            "typed/stubs/__init__.pyi",
        ];

        let found = includes(&files, source.as_bytes(), "pkg/service.py");

        assert_eq!(found, included, "{source}");
    }
    let files = ["lib/kit/__init__.py", "lib/kit/part.py"];
    let modules = bound_modules_among(
        &files,
        b"import kit\nimport kit.part as p\nfrom kit import part\n",
    );
    assert_eq!(
        modules,
        [
            to_file("kit", "lib/kit/__init__.py"),
            to_file("p", "lib/kit/part.py"),
            to_file("part", "lib/kit/part.py"),
        ]
    );
}

#[test]
fn a_package_that_another_directory_can_hold_as_well_is_neither_found_nor_outside() {
    for files in [
        ["lib/kit/__init__.py", "src/kit/__init__.py"],
        ["lib/kit/__init__.py", "scripts/kit.py"],
    ] {
        for source in [
            "import kit\n",
            "from kit import cut\n",
            "import kit.missing\n",
        ] {
            assert_eq!(
                includes(&files, source.as_bytes(), "pkg/service.py"),
                Vec::<String>::new(),
                "{source} among {files:?}"
            );
            assert_eq!(
                bound_modules_among(&files, source.as_bytes()),
                [],
                "{source} among {files:?}"
            );
        }
    }
}

#[test]
fn a_fixture_package_leaves_the_import_of_its_name_outside() {
    let files = [
        "tests/data/json/__init__.py",
        "app/core/json/__init__.py",
        "app/core/__init__.py",
    ];

    let modules = bound_modules_among(&files, b"import json\n");

    assert_eq!(modules, [("json".to_owned(), None)]);
}

#[test]
fn a_module_of_a_package_leaves_the_import_of_its_one_name_outside() {
    let files = [
        "app/__init__.py",
        "app/core/__init__.py",
        "app/core/json.py",
        "app/core/feat/parse.py",
        "app/core/data/deep/gc.py",
    ];
    let stubs = ["stubs/__init__.pyi", "stubs/json.pyi"];
    let outside = [("json".to_owned(), None)];

    assert_eq!(bound_modules_among(&files, b"import json\n"), outside);
    assert_eq!(
        bound_modules_among(&files, b"import gc\n"),
        [("gc".to_owned(), None)],
        "a directory with no initializer below a package is no place of a module of one name"
    );
    assert_eq!(bound_modules_among(&stubs, b"import json\n"), outside);
    assert_eq!(
        items(&files, "from json import dumps\n"),
        [(None, "dumps".to_owned(), None, "json".to_owned())]
    );
    assert_eq!(
        items(&files, "from feat.parse import run\n"),
        [item(None, "run", "app/core/feat/parse.py")]
    );
}

#[test]
fn a_name_that_may_hold_something_else_than_the_module_is_bound_to_none() {
    for source in [
        "try:\n    from . import near\nexcept ImportError:\n    near = None\n",
        "try:\n    from app import config as near\nexcept ImportError:\n    from . import near\n",
        "from . import near\n\ndef near():\n    pass\n",
        "from . import near\n\ndef run(near):\n    near.start()\n",
        "from . import near\n\ndef reset():\n    global near\n    near = None\n",
    ] {
        assert_eq!(bound_modules(source.as_bytes()), [], "{source}");
    }
    for source in [
        "if fast:\n    from . import near\nelse:\n    from . import near\n",
        "from . import near\n\ndef run(near):\n    start(near)\n",
        "near = None\n\ndef load():\n    global near\n    from . import near\n",
        "from . import near\n\ndef run():\n    from . import near\n    near.start()\n",
    ] {
        assert_eq!(
            bound_modules(source.as_bytes()),
            [to_file("near", "pkg/near.py")],
            "{source}"
        );
    }
}

#[test]
fn a_module_that_replaces_itself_or_fills_its_namespace_binds_its_fallback_outside() {
    let fallback = [("__getattr__".to_owned(), None)];
    for source in [
        "globals()[name] = make(name)\n",
        "globals().update(make())\n",
        "globals().setdefault('run', None)\n",
        "sys.modules[__name__] = make()\n",
        "setattr(sys.modules[__name__], name, make())\n",
        "sys.modules['service'] = make()\n",
        "sys.modules['pkg.service'] = make()\nglobals()[name] = make(name)\n",
        "from .near import __getattr__\n",
        "from .near import lookup as __getattr__\n",
    ] {
        assert_eq!(bound_modules(source.as_bytes()), fallback, "{source}");
    }
    for source in [
        "value = globals()[name]\n",
        "globals().get(name)\n",
        "sys.modules['pkg.near'] = make()\n",
        "sys.modules['vice'] = make()\n",
        "sys.path[__name__]\n",
        "from .near import __getattr__ as lookup\n",
    ] {
        assert_eq!(bound_modules(source.as_bytes()), [], "{source}");
    }
}

#[test]
fn an_aliased_import_keeps_the_imported_names_as_written() {
    let extraction = resolve(
        &MemoryRepository::default(),
        b"import numpy as np\nfrom sphinx.util import Field as F, Typed\n",
        "pkg/service.py",
    );
    let imports: Vec<(&str, Vec<&str>)> = (extraction.imports.iter())
        .map(|import| {
            let names = import.names.iter().map(String::as_str).collect();
            (import.module.as_str(), names)
        })
        .collect();

    assert_eq!(
        imports,
        [("numpy", vec![]), ("sphinx.util", vec!["Field", "Typed"])]
    );
}

#[test]
fn a_single_dot_imports_from_the_package_of_the_file() {
    let targets = includes(
        &["pkg/service.py", "pkg/name.py", "pkg/__init__.py"],
        b"from . import name\n",
        "pkg/service.py",
    );

    assert_eq!(targets, ["pkg/__init__.py", "pkg/name.py"]);
}

#[test]
fn a_relative_package_probes_its_names_as_submodules() {
    let targets = includes(
        &["pkg/service.py", "pkg/helpers/io.py"],
        b"from .helpers import io\n",
        "pkg/service.py",
    );

    assert_eq!(targets, ["pkg/helpers/io.py"]);
}

#[test]
fn each_dot_after_the_first_climbs_one_directory() {
    let shared = includes(
        &["pkg/sub/mod.py", "pkg/shared.py"],
        b"from .. import shared\n",
        "pkg/sub/mod.py",
    );
    let wildcard = includes(
        &["pkg/sub/mod.py", "pkg/util/__init__.py"],
        b"from ..util import *\n",
        "pkg/sub/mod.py",
    );

    assert_eq!(shared, ["pkg/shared.py"]);
    assert_eq!(wildcard, ["pkg/util/__init__.py"]);
}

#[test]
fn a_relative_import_above_the_repository_root_adds_no_include() {
    let targets = includes(
        &["shared.py", "pkg/mod.py"],
        b"from ... import shared\n",
        "pkg/mod.py",
    );

    assert_eq!(targets, Vec::<String>::new());
}

#[test]
fn a_relative_module_is_a_dependency_even_when_its_names_are_symbols() {
    let named = includes(
        &["pkg/service.py", "pkg/helpers.py"],
        b"from .helpers import fn\n",
        "pkg/service.py",
    );
    let wildcard = includes(
        &["pkg/main.py", "pkg/module.py"],
        b"from .module import *\n",
        "pkg/main.py",
    );

    assert_eq!(named, ["pkg/helpers.py"]);
    assert_eq!(wildcard, ["pkg/module.py"]);
}

#[test]
fn a_relative_import_of_a_plain_module_probes_no_submodules() {
    let targets = includes(
        &["pkg/main.py", "pkg/module.py", "pkg/module/thing.py"],
        b"from .module import thing\n",
        "pkg/main.py",
    );

    assert_eq!(targets, ["pkg/module.py"]);
}

#[test]
fn an_absolute_module_resolves_to_its_file_or_its_package() {
    let module = includes(
        &["main.py", "app/config.py"],
        b"import app.config\n",
        "main.py",
    );
    let package = includes(
        &["main.py", "app/pkg/__init__.py"],
        b"import app.pkg\n",
        "main.py",
    );
    let both = includes(
        &["main.py", "app/pkg.py", "app/pkg/__init__.py"],
        b"import app.pkg\n",
        "main.py",
    );

    assert_eq!(module, ["app/config.py"]);
    assert_eq!(package, ["app/pkg/__init__.py"]);
    assert_eq!(both, ["app/pkg/__init__.py"]);
}

#[test]
fn an_absolute_module_falls_back_to_a_directory_around_the_importing_file() {
    let targets = includes(
        &["src/app/main.py", "src/app/db.py"],
        b"import app.db\n",
        "src/app/main.py",
    );

    assert_eq!(targets, ["src/app/db.py"]);
}

#[test]
fn the_nearest_directory_around_the_importing_file_wins_over_the_repository_root() {
    let targets = includes(
        &["app/db.py", "src/app/db.py", "src/app/main.py"],
        b"import app.db\n",
        "src/app/main.py",
    );

    assert_eq!(targets, ["src/app/db.py"]);
}

#[test]
fn a_from_import_of_a_package_includes_the_names_that_are_submodules() {
    let submodule = includes(
        &["main.py", "app/pkg/__init__.py", "app/pkg/child.py"],
        b"from app.pkg import child\n",
        "main.py",
    );
    let symbol = includes(
        &["main.py", "app/module.py"],
        b"from app.module import thing\n",
        "main.py",
    );
    let wildcard = includes(
        &["main.py", "app/module.py"],
        b"from app.module import *\n",
        "main.py",
    );

    assert_eq!(submodule, ["app/pkg/__init__.py", "app/pkg/child.py"]);
    assert_eq!(symbol, ["app/module.py"]);
    assert_eq!(wildcard, ["app/module.py"]);
}

#[test]
fn a_from_import_of_a_namespace_package_includes_the_names_that_are_submodules() {
    let at_root = includes(
        &["main.py", "app/child.py", "app/other.py"],
        b"from app import child, missing\n",
        "main.py",
    );
    let around = includes(
        &["src/main.py", "src/app/child.py", "lib/app/child.py"],
        b"from app import child\n",
        "src/main.py",
    );
    let nowhere = includes(
        &["main.py", "app/child.py"],
        b"from typing import Any\nimport app\n",
        "main.py",
    );

    assert_eq!(at_root, ["app/child.py"]);
    assert_eq!(around, ["src/app/child.py"]);
    assert_eq!(nowhere, Vec::<String>::new());
}

#[test]
fn a_module_the_repository_holds_only_as_a_stub_includes_the_stub() {
    let stub = includes(&["main.py", "api.pyi"], b"import api\n", "main.py");
    let package = includes(
        &["main.py", "types/__init__.pyi", "types/child.pyi"],
        b"from types import child\n",
        "main.py",
    );
    let source_first = includes(
        &["main.py", "api.py", "api.pyi"],
        b"import api\n",
        "main.py",
    );

    assert_eq!(stub, ["api.pyi"]);
    assert_eq!(package, ["types/__init__.pyi", "types/child.pyi"]);
    assert_eq!(source_first, ["api.py"]);
}

#[test]
fn a_from_import_of_a_plain_module_probes_no_submodules() {
    let targets = includes(
        &["main.py", "app/module.py", "app/module/thing.py"],
        b"from app.module import thing\n",
        "main.py",
    );

    assert_eq!(targets, ["app/module.py"]);
}

#[test]
fn a_test_path_marks_every_symbol_as_test_code() {
    let source = b"def helper():\n    pass\n\n\ndef test_thing():\n    pass\n";

    for path in [
        "test_foo.py",
        "foo_test.py",
        "pkg/conftest.py",
        "pkg/tests/util.py",
        "svc/test/run.py",
        "AssetViewer/Tests/dag_imgui_te.py",
        "pkg/api_test.pyi",
    ] {
        let extraction = resolve(&MemoryRepository::default(), source, path);

        assert_eq!(extraction.symbols.len(), 2, "{path}");
        assert!(
            extraction
                .symbols
                .iter()
                .all(|symbol| symbol.flags.is_test()),
            "{path}"
        );
    }
    let ordinary = resolve(&MemoryRepository::default(), source, "pkg/foo.py");
    assert!(
        ordinary
            .symbols
            .iter()
            .all(|symbol| !symbol.flags.is_test())
    );
}

#[test]
fn a_protobuf_module_or_its_stub_is_generated_code() {
    for path in [
        "pkg/foo_pb2.py",
        "pkg/foo_pb2_grpc.py",
        "gen/schema_pb2.pyi",
    ] {
        let extraction = resolve(&MemoryRepository::default(), DEFINITION, path);

        assert!(extraction.symbols[0].flags.is_generated(), "{path}");
    }
    assert!(
        !resolve(&MemoryRepository::default(), DEFINITION, "pkg/foo.py").symbols[0]
            .flags
            .is_generated()
    );
}

#[test]
fn a_test_path_keeps_the_flags_the_bytes_gave() {
    let extraction = resolve(
        &MemoryRepository::default(),
        b"# @generated\ndef main():\n    pass\n",
        "tests/gen.py",
    );
    let flags = extraction.symbols[0].flags;

    assert!(flags.is_test() && flags.is_generated() && flags.is_entry());
}

#[test]
fn one_extraction_resolved_at_two_paths_differs_only_by_what_the_paths_show() {
    let python = Python::new();
    let files = MemoryRepository::of_paths(["pkg/util.py", "tests/util.py"]);
    let resolver = python.resolver(&files);
    let raw = python.extract(b"from . import util\ndef run():\n    pass\n");

    let ordinary = resolver.resolve(raw.clone(), "pkg/run.py", &files);
    let test = resolver.resolve(raw, "tests/run.py", &files);

    assert_eq!(ordinary.symbols[0].qualified_name, "pkg.run.run");
    assert_eq!(test.symbols[0].qualified_name, "tests.run.run");
    assert!(!ordinary.symbols[0].flags.is_test());
    assert!(test.symbols[0].flags.is_test());
    assert_eq!(ordinary.includes[0].target, "pkg/util.py");
    assert_eq!(test.includes[0].target, "tests/util.py");
    assert_eq!(ordinary.imports, test.imports);
}
