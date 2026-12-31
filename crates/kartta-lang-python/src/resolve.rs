use std::borrow::Cow;
use std::iter;

use kartta_lang::path::{base, child, dir, has_component, join, sole};
use kartta_lang::{
    Extraction, ImportBinding, ImportRef, IncludeRef, RawDirective, RawExtraction, Repository,
    Resolver, SymbolFlags,
};

use crate::MODULE_FALLBACK;
use crate::walk::{FUTURE_FORM, IMPORT_FORM, MODULE_FORM, OPEN_FORM, REBOUND_FORM};

pub(crate) struct Modules;

impl Resolver for Modules {
    fn resolve(&self, raw: RawExtraction, path: &str, repository: &dyn Repository) -> Extraction {
        let (mut extraction, mut directives) = raw.into_extraction(path);
        let rebound = directives.pop_if(|directive| directive.form == REBOUND_FORM);

        let module = module_name(path);
        let flags = SymbolFlags::empty()
            .with_test(is_test_file(path))
            .with_generated(is_generated_path(path));
        for symbol in &mut extraction.symbols {
            if !module.is_empty() {
                symbol.qualified_name = format!("{module}.{}", symbol.qualified_name);
            }
            symbol.flags = symbol.flags.union(flags);
        }
        for callable in &mut extraction.callables {
            callable.key = format!("{path}#{}", callable.key);
        }

        let mut imports = Imports {
            repository,
            path,
            includes: Vec::new(),
            bindings: Vec::new(),
            rebound: rebound.map_or_else(Vec::new, |directive| directive.names),
        };
        for mut directive in directives {
            if directive.form == OPEN_FORM {
                imports.open(&directive.spec, &module);
                continue;
            }
            let found = imports.includes.len();
            let imported = match directive.form {
                IMPORT_FORM => directive.names.len() / 2,
                MODULE_FORM => 0,
                _ => directive.names.len(),
            };
            if directive.form != FUTURE_FORM {
                imports.resolve(&directive, imported);
            }
            let is_inside = imports.includes.len() > found;
            if is_inside
                && bound_names(&directive.names, imported).any(|name| name == MODULE_FALLBACK)
            {
                imports.open("", &module);
            }
            if is_inside {
                continue;
            }
            if directive.form != FUTURE_FORM {
                imports.bind_outside(&directive, imported);
            }
            directive.names.truncate(imported);
            extraction.imports.push(ImportRef::new(
                directive.spec,
                directive.names,
                directive.line,
            ));
        }
        extraction.includes = imports.includes;
        extraction.bindings = imports.bindings;

        extraction
    }
}

struct Imports<'a> {
    repository: &'a dyn Repository,
    path: &'a str,
    includes: Vec<IncludeRef>,
    bindings: Vec<ImportBinding>,
    /// The names an import of the file binds that the file binds to something else too.
    rebound: Vec<String>,
}

/// The names a from-import writes, each with the alias it is bound under, empty where it is bound under its own name.
type Names<'n> = (&'n [String], &'n [String]);

impl Imports<'_> {
    // constraint: a from-import without names and a wildcard one resolve like a plain import, to the module alone
    fn resolve(&mut self, directive: &RawDirective, imported: usize) {
        let spec = directive.spec.as_str();
        let names = directive.names.split_at(imported);
        if spec.starts_with('.') {
            self.relative(spec, names);
            return;
        }
        let module = dotted_path(spec);
        if module.is_empty() {
            return;
        }
        let found = self.absolute(&module);
        if directive.form == MODULE_FORM {
            self.bind_imported_module(&module, directive.names.first());
            return;
        }
        match found {
            Found::Package(package) => self.submodules(&package, Some(&module), names),
            Found::Module => {}
            Found::Nowhere => self.namespace(&module, names),
        }
    }

    // constraint: a module that code of its file replaces or gives names answers a name as its `__getattr__` does, from
    // code no definition of the file shows, so the file binds that function to code outside the graph
    fn open(&mut self, registered: &str, module: &str) {
        let is_its_own = module.strip_suffix(registered).is_some_and(|around| {
            registered.is_empty() || around.is_empty() || around.ends_with('.')
        });
        if is_its_own && !self.binds(MODULE_FALLBACK) {
            let fallback = MODULE_FALLBACK.to_owned();
            self.bindings.push(ImportBinding::new(None, None, fallback));
        }
    }

    fn binds(&self, name: &str) -> bool {
        (self.bindings.iter())
            .any(|binding| binding.alias.as_ref().unwrap_or(&binding.last_segment) == name)
    }

    // constraint: `import a.b` binds `a`, the package around the module it names, and `import a.b as c` binds `a.b`
    // (`Doc/reference/simple_stmts.rst` of cpython, The import statement)
    fn bind_imported_module(&mut self, module: &str, alias: Option<&String>) {
        let bound = alias.map_or_else(|| top_level(module), |_| module);
        let found = self.search_path(module).find_map(|anchor| {
            let path = child(&anchor, bound);
            self.probe(&path).map(|(target, _)| (path, target))
        });
        let target = found.filter(|(path, target)| !self.is_contested(bound, path, target));
        if let Some((_, target)) = target {
            self.bind_module(alias.map_or(bound, String::as_str), target);
        }
    }

    // constraint: a binding under a name other than its last segment reads as one of an item the file holds, so a
    // module's carries the name it is bound under as its last segment, whatever its file is called
    fn bind_module(&mut self, name: &str, file: String) {
        if !self.rebound.iter().any(|rebound| rebound == name) && !self.binds(name) {
            self.bindings
                .push(ImportBinding::new(None, Some(file), name.to_owned()));
        }
    }

    // constraint: a name an absolute import of a module the repository does not hold binds holds that module's code,
    // so a call through it or of it binds no definition of the repository, as `json.dumps()` after `import json`; a
    // relative import names the package's own code, a wildcard import binds no name it writes, and `import a.b`
    // binds `a`, which the repository can hold where it does not hold `a.b`; a module file of the repository that
    // no anchor reaches, or a submodule file of an imported name, is most often reached through a `sys.path` entry,
    // so its import binds nothing, and neither does one of a package that several directories hold
    fn bind_outside(&mut self, directive: &RawDirective, imported: usize) {
        let spec = directive.spec.as_str();
        let module = dotted_path(spec);
        let names = &directive.names[..imported];
        if spec.starts_with('.')
            || module.is_empty()
            || self.holds_elsewhere(&module)
            || (names.iter()).any(|name| self.holds_elsewhere(&child(&module, name)))
        {
            return;
        }
        let head = top_level(&module);
        let roots = self.package_roots(head);
        if (roots.iter()).any(|root| self.probe(&child(root, &module)).is_some()) {
            return;
        }
        let last_segment = base(&module);
        if directive.form == MODULE_FORM {
            let alias = directive.names.first().cloned();
            if alias.is_none()
                && head.len() < module.len()
                && (!roots.is_empty() || self.holds(head) || self.holds_elsewhere(head))
            {
                return;
            }
            let last_segment = if alias.is_some() { last_segment } else { head }.to_owned();
            self.bindings
                .push(ImportBinding::new(alias, None, last_segment));
            return;
        }
        self.bindings.extend(
            bound_names(&directive.names, imported)
                .map(|name| ImportBinding::new(Some(name.clone()), None, last_segment.to_owned())),
        );
    }

    fn holds(&self, module: &str) -> bool {
        anchors(self.path).any(|anchor| self.probe(&child(anchor, module)).is_some())
    }

    fn holds_elsewhere(&self, module: &str) -> bool {
        [".py", ".pyi"]
            .into_iter()
            .any(|extension| self.is_under(&format!("{module}{extension}"), |_| true))
    }

    /// Whether the repository holds `file` under a directory `admits` takes, written with its trailing separator and
    /// empty at the root.
    fn is_under(&self, file: &str, admits: impl Fn(&str) -> bool) -> bool {
        self.repository.files_named(base(file)).any(|found| {
            (found.strip_suffix(file))
                .is_some_and(|dir| (dir.is_empty() || dir.ends_with('/')) && admits(dir))
        })
    }

    // constraint: `sys.path`, which no file shows, picks the directory an absolute import is read from
    // (`Doc/reference/import.rst` of cpython, The Path Based Finder), so a module file under two directories is known
    // by neither, and a call on it binds by its name; a module inside a package is imported by the package's name, so
    // one contests no module outside every package; an import never runs a stub, so a stub contests only a stub
    /// Whether another directory than the one around `path` holds `module`, the module at `path` as an absolute import
    /// writes it and whose file is `target`, and is as likely to be the one the import reads.
    fn is_contested(&self, module: &str, path: &str, target: &str) -> bool {
        let around = path.strip_suffix(module).unwrap_or_default();
        let is_package = |dir: &str| self.repository.contains(&format!("{dir}__init__.py"));
        let is_elsewhere = |extension: &str| {
            self.is_under(&format!("{module}{extension}"), |other| {
                other != around && (!is_package(other) || is_package(around))
            })
        };
        is_elsewhere(".py") || (target.rsplit('.').next() == Some("pyi") && is_elsewhere(".pyi"))
    }

    /// The directories an absolute import of `module` is probed under, in order: each anchor of the file, then the one
    /// directory elsewhere that holds the top-level package of `module`.
    fn search_path(&self, module: &str) -> impl Iterator<Item = Cow<'_, str>> {
        let package = top_level(module);
        let elsewhere = move || {
            sole(self.package_roots(package).into_iter()).filter(|root| {
                let path = child(root, package);
                !self.is_contested(package, &path, &path)
            })
        };
        (anchors(self.path).map(Cow::Borrowed))
            .chain(iter::once_with(elsewhere).flatten().map(Cow::Owned))
    }

    // constraint: `sys.path` holds the directory around a top-level package, never one that is a package itself, whose
    // packages an import names through it; a package below a test directory is most often a fixture, so it stands for
    // no module that a file past its own directories imports
    /// The directories, at any depth, that hold `package` as a top-level package, by its stub where none holds its
    /// source.
    fn package_roots(&self, package: &str) -> Vec<String> {
        let is_package = |dir: &str| {
            (INITIALIZERS.iter()).any(|name| self.repository.contains(&child(dir, name)))
        };
        (INITIALIZERS.iter())
            .map(|initializer| -> Vec<String> {
                (self.repository.files_in_dirs_named(package, initializer))
                    .map(|file| dir(dir(&file)).to_owned())
                    .filter(|root| !has_component(root, &TEST_DIRECTORIES) && !is_package(root))
                    .collect()
            })
            .find(|roots| !roots.is_empty())
            .unwrap_or_default()
    }

    // constraint: an absolute module is probed from the repository root first, then from each directory around the
    // importing file, nearest first, as a src layout places it; with `app/db.py` and `src/app/db.py` both present,
    // `import app.db` from under `src/` takes the root one
    fn absolute(&mut self, module: &str) -> Found {
        let found =
            (self.search_path(module)).find_map(|anchor| self.probe(&child(&anchor, module)));
        let Some((target, package)) = found else {
            return Found::Nowhere;
        };
        self.includes.push(IncludeRef::new(target));
        package.map_or(Found::Module, Found::Package)
    }

    // constraint: a module found nowhere may be a namespace package, a directory without an `__init__.py`; its names
    // are probed under the anchors in the order a module is, and the first anchor that holds one of them is the
    // package, so a portion of it under a later anchor is not merged
    fn namespace(&mut self, module: &str, names: Names<'_>) {
        if names.0.is_empty() {
            return;
        }
        for anchor in anchors(self.path) {
            let found = self.includes.len();
            self.submodules(&child(anchor, module), Some(module), names);
            if self.includes.len() > found {
                return;
            }
        }
    }

    // constraint: a relative import climbs one directory per leading dot after the first, and the module it names is a
    // dependency whether or not its names are submodules; its names are probed as submodules unless it is a plain
    // module file, because a directory without an `__init__.py` is still a namespace package
    fn relative(&mut self, spec: &str, names: Names<'_>) {
        let dots = spec.bytes().take_while(|&byte| byte == b'.').count();
        let Some(climbed) = join(dir(self.path), &"../".repeat(dots - 1)) else {
            return;
        };
        let package = child(&climbed, &dotted_path(&spec[dots..]));

        let mut plain_module = false;
        if let Some((target, as_package)) = self.probe(&package) {
            plain_module = as_package.is_none();
            self.includes.push(IncludeRef::new(target));
        }
        if !plain_module {
            self.submodules(&package, None, names);
        }
    }

    // constraint: an imported name that is no file under the package is a symbol of it and adds no include
    /// Includes each of the names that is a module of `package`, which an absolute import writes as `written`, and
    /// binds it.
    fn submodules(&mut self, package: &str, written: Option<&str>, (names, aliases): Names<'_>) {
        for (name, alias) in names.iter().zip(aliases) {
            let path = child(package, name);
            let Some((target, _)) = self.probe(&path) else {
                continue;
            };
            self.includes.push(IncludeRef::new(target.clone()));
            let is_contested = |written| self.is_contested(&child(written, name), &path, &target);
            if !written.is_some_and(is_contested) {
                let bound = Some(alias).filter(|alias| !alias.is_empty());
                self.bind_module(bound.unwrap_or(name), target);
            }
        }
    }

    // constraint: a module is its package's `__init__.py` or its `.py` file, and failing both its stub, `__init__.pyi`
    // or `.pyi`, which a repository that ships only the types of a module holds; the path finder takes a package before
    // a module file of its name (cpython `FileFinder.find_spec`)
    fn probe(&self, module: &str) -> Option<(String, Option<String>)> {
        for (initializer, extension) in [("__init__.py", ".py"), ("__init__.pyi", ".pyi")] {
            let init = child(module, initializer);
            if self.repository.contains(&init) {
                return Some((init, Some(module.to_owned())));
            }
            let file = format!("{module}{extension}");
            if self.repository.contains(&file) {
                return Some((file, None));
            }
        }
        None
    }
}

/// The names a from-import binds, each the alias or, without one, the name it writes among its first `imported`.
fn bound_names(names: &[String], imported: usize) -> impl Iterator<Item = &String> {
    let (names, aliases) = names.split_at(imported);
    (names.iter().zip(aliases)).map(|(name, alias)| if alias.is_empty() { name } else { alias })
}

enum Found {
    Module,
    Package(String),
    Nowhere,
}

const INITIALIZERS: [&str; 2] = ["__init__.py", "__init__.pyi"];

const TEST_DIRECTORIES: [&str; 2] = ["test", "tests"];

/// The first segment of `module`, a module's path as [`dotted_path`] writes it.
fn top_level(module: &str) -> &str {
    module.split_once('/').map_or(module, |(first, _)| first)
}

fn anchors(path: &str) -> impl Iterator<Item = &str> {
    let around = iter::successors(Some(dir(path)).filter(|from| *from != "."), |from| {
        from.rsplit_once('/').map(|(parent, _)| parent)
    });
    iter::once("").chain(around)
}

fn dotted_path(dotted: &str) -> String {
    let mut path = String::with_capacity(dotted.len());
    for segment in dotted.split('.').filter(|segment| !segment.is_empty()) {
        if !path.is_empty() {
            path.push('/');
        }
        path.push_str(segment);
    }
    path
}

// constraint: a `.pyi` stub takes the module name and the role of the `.py` source it describes; the extension
// matches in any case, as the claim does
fn stem(name: &str) -> &str {
    name.rsplit_once('.')
        .filter(|(_, extension)| crate::is_python_extension(extension))
        .map_or(name, |(stem, _)| stem)
}

// constraint: a package's `__init__` is the module of its directory, so `pkg/__init__.py` names `pkg` and a root
// `__init__.py` names no module
fn module_name(path: &str) -> String {
    let module = stem(path);
    let module = match module.strip_suffix("__init__") {
        Some("") => "",
        Some(package) => package.strip_suffix('/').unwrap_or(module),
        None => module,
    };
    module.replace('/', ".")
}

fn is_test_file(path: &str) -> bool {
    let stem = stem(base(path));
    stem == "conftest"
        || stem.ends_with("_test")
        || stem.starts_with("test_")
        || has_component(path, &TEST_DIRECTORIES)
}

fn is_generated_path(path: &str) -> bool {
    let stem = stem(base(path));
    stem.ends_with("_pb2") || stem.ends_with("_pb2_grpc")
}
