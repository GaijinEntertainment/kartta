use std::borrow::Cow;
use std::collections::HashMap;
use std::{iter, slice};

use kartta_lang::path::{base, child, dir, has_component, join, sole};
use kartta_lang::{
    Extraction, ImportBinding, ImportRef, IncludeRef, RawDirective, RawExtraction, Repository,
    Resolver, Symbol, SymbolFlags, SymbolId, SymbolKind,
};

use crate::MODULE_FALLBACK;
use crate::walk::{
    CONDITIONAL_IMPORT_FORM, FUTURE_FORM, IMPORT_FORM, MODULE_FORM, OPEN_FORM, REBOUND_FORM,
};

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
            defined: last_definitions(&extraction.symbols),
        };
        for mut directive in directives {
            if directive.form == OPEN_FORM {
                imports.open(&directive.spec, &module);
                continue;
            }
            let found = imports.includes.len();
            let taken = taken(&directive);
            let imported = match directive.form {
                FUTURE_FORM => directive.names.len(),
                _ => taken.len(),
            };
            let file = if directive.form == FUTURE_FORM {
                None
            } else {
                imports.resolve(&directive, &taken)
            };
            let is_inside = imports.includes.len() > found;
            if is_inside && taken.iter().any(|name| name.bound() == MODULE_FALLBACK) {
                imports.open("", &module);
            }
            match directive.form {
                IMPORT_FORM | CONDITIONAL_IMPORT_FORM => {
                    imports.take(&directive, &taken, (file, is_inside));
                }
                MODULE_FORM if !is_inside => imports.bind_module_outside(&directive),
                _ => {}
            }
            if is_inside {
                continue;
            }
            directive.names.truncate(imported);
            extraction.imports.push(ImportRef::new(
                directive.spec,
                directive.names,
                directive.line,
            ));
        }
        imports.bind_local_names_outside();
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
    /// The line of the last function or class of each name in the body of each definition, or of the module for `None`.
    defined: HashMap<(Option<SymbolId>, &'a str), u32>,
}

/// A name a from-import takes from a module.
struct Taken<'n> {
    name: &'n str,
    /// The name it is bound under where that is another one, else empty.
    alias: &'n str,
    /// The definition whose body alone it is bound in, or `None` where the module holds it.
    scope: Option<SymbolId>,
}

impl<'n> Taken<'n> {
    const fn bound(&self) -> &'n str {
        if self.alias.is_empty() {
            self.name
        } else {
            self.alias
        }
    }

    fn binding(&self, module: Option<String>, item: &str) -> ImportBinding {
        let mut binding =
            ImportBinding::new(Some(self.bound().to_owned()), module, item.to_owned());
        binding.scope = self.scope;
        binding
    }
}

impl Imports<'_> {
    // constraint: a from-import without names and a wildcard one resolve like a plain import, to the module alone
    /// Includes what `directive` imports, and answers the file of the module it names, where the repository has one.
    fn resolve(&mut self, directive: &RawDirective, names: &[Taken<'_>]) -> Option<String> {
        let spec = directive.spec.as_str();
        if spec.starts_with('.') {
            return self.relative(spec, names);
        }
        let module = dotted_path(spec);
        if module.is_empty() {
            return None;
        }
        let found = self.absolute(&module);
        if directive.form == MODULE_FORM {
            self.bind_imported_module(&module, module_alias(directive));
            return None;
        }
        match &found {
            Some((_, Some(package))) => self.submodules(package, Some(&module), names),
            Some((_, None)) => {}
            None => self.namespace(&module, names),
        }
        found.map(|(file, _)| file)
    }

    // constraint: a from-import binds each name to the attribute the module has under it, and only where it has none to
    // the submodule of that name (`_PyEval_ImportFrom`, `Python/ceval.c:3167-3196` of cpython), so a name binds an
    // item of the module's file beside the submodule it may be; a function or a class that the same body defines under
    // the name after the import is what the name holds, and one it defines before is the stand-in for an import that
    // may not run; a module no file is known to be keeps the name it is written with, which no file has, so the name
    // leads nowhere
    /// Binds the `names` that `directive` takes, the file of its module being `file` where the repository has one, and
    /// `is_inside` where it has the module or a submodule taken from it.
    fn take(
        &mut self,
        directive: &RawDirective,
        names: &[Taken<'_>],
        (file, is_inside): (Option<String>, bool),
    ) {
        if names.is_empty() {
            let wildcard = file
                .map(|file| ImportBinding::new(Some(".".to_owned()), Some(file), String::new()));
            self.bindings.extend(wildcard);
            return;
        }
        let defined = &self.defined;
        let is_conditional = directive.form == CONDITIONAL_IMPORT_FORM;
        let is_defined = |name: &&Taken<'_>| {
            (defined.get(&(name.scope, name.bound())))
                .is_some_and(|&line| is_conditional || line > directive.line)
        };
        let files = if file.is_some() || is_inside || directive.spec.starts_with('.') {
            file.into_iter().collect()
        } else {
            let module = dotted_path(&directive.spec);
            let roots = self.package_roots(top_level(&module));
            let Some(files) = self.unreached(&module, &roots, names) else {
                let outside = names.iter().filter(|name| !is_defined(name));
                let outside = outside.map(|name| name.binding(None, base(&module)));
                self.bindings.extend(outside);
                return;
            };
            files
        };
        for name in names {
            if is_defined(&name) || (files.is_empty() && self.binds(name.bound())) {
                continue;
            }
            let files = if files.is_empty() {
                slice::from_ref(&directive.spec)
            } else {
                &files
            };
            let items = (files.iter()).map(|file| name.binding(Some(file.clone()), name.name));
            self.bindings.extend(items);
        }
    }

    // constraint: a member call reads its receiver through the names of the file, whichever body binds them
    /// Binds each name that only imports in bodies bind to code outside the repository, for the whole file too.
    fn bind_local_names_outside(&mut self) {
        let outside =
            |binding: &&ImportBinding| binding.scope.is_some() && binding.target_dir.is_none();
        let local: Vec<ImportBinding> = self.bindings.iter().filter(outside).cloned().collect();
        for mut binding in local {
            let is_bound = (self.bindings.iter())
                .any(|other| other.scope.is_none() && bound_name(other) == bound_name(&binding));
            if !is_bound {
                binding.scope = None;
                self.bindings.push(binding);
            }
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

    /// Whether the file binds `name` to a module or to code outside the repository.
    fn binds(&self, name: &str) -> bool {
        (self.bindings.iter())
            .filter(|binding| binding.alias.is_none() || binding.target_dir.is_none())
            .any(|binding| bound_name(binding) == name)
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
    /// The files that may be `module`, which no anchor of the file reaches, and whose top-level package `roots` hold;
    /// `None` where the module, with the `names` taken from it, is code outside the repository.
    fn unreached(
        &self,
        module: &str,
        roots: &[String],
        names: &[Taken<'_>],
    ) -> Option<Vec<String>> {
        let mut files = self.files_elsewhere(module);
        for root in roots {
            if let Some((file, _)) = self.probe(&child(root, module))
                && !files.contains(&file)
            {
                files.push(file);
            }
        }
        let is_inside = !files.is_empty()
            || (names.iter())
                .any(|taken| !self.files_elsewhere(&child(module, taken.name)).is_empty());
        is_inside.then_some(files)
    }

    fn bind_module_outside(&mut self, directive: &RawDirective) {
        let module = dotted_path(&directive.spec);
        let head = top_level(&module);
        let roots = self.package_roots(head);
        if module.is_empty() || self.unreached(&module, &roots, &[]).is_some() {
            return;
        }
        let alias = module_alias(directive).cloned();
        if alias.is_none()
            && head.len() < module.len()
            && (!roots.is_empty() || self.holds(head) || !self.files_elsewhere(head).is_empty())
        {
            return;
        }
        let last_segment = if alias.is_some() { base(&module) } else { head }.to_owned();
        let mut binding = ImportBinding::new(alias, None, last_segment);
        binding.scope = directive.names.last().and_then(|scope| definition(scope));
        self.bindings.push(binding);
    }

    fn holds(&self, module: &str) -> bool {
        anchors(self.path).any(|anchor| self.probe(&child(anchor, module)).is_some())
    }

    // constraint: neither a package nor a directory below one is on `sys.path` itself, so `functions/datetime.py` is no
    // `datetime`, but a script puts the directory of a package that holds packages there, so a dotted path that one
    // holds whole counts
    /// The files of the repository that are the module file of `module` under some directory, none that a package is
    /// around where `module` is one name.
    fn files_elsewhere(&self, module: &str) -> Vec<String> {
        let is_one_name = !module.contains('/');
        [".py", ".pyi"]
            .into_iter()
            .flat_map(|extension| {
                let file = format!("{module}{extension}");
                self.under(&file, |dir| {
                    !(is_one_name && anchors(dir).any(|around| self.is_package(around)))
                })
                .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Whether `dir`, with its trailing separator or without one, is a package.
    fn is_package(&self, dir: &str) -> bool {
        let dir = dir.trim_end_matches('/');
        (INITIALIZERS.iter()).any(|name| self.repository.contains(&child(dir, name)))
    }

    /// The files of the repository that are `file` under a directory `admits` takes, written with its trailing
    /// separator and empty at the root.
    fn under(&self, file: &str, admits: impl Fn(&str) -> bool) -> impl Iterator<Item = String> {
        self.repository
            .files_named(base(file))
            .filter(move |found| {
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
        let is_elsewhere = |extension: &str| {
            let file = format!("{module}{extension}");
            (self.under(&file, |other| {
                other != around && (!self.is_package(other) || self.is_package(around))
            }))
            .next()
            .is_some()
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
        (INITIALIZERS.iter())
            .map(|initializer| -> Vec<String> {
                (self.repository.files_in_dirs_named(package, initializer))
                    .map(|file| dir(dir(&file)).to_owned())
                    .filter(|root| {
                        !has_component(root, &TEST_DIRECTORIES) && !self.is_package(root)
                    })
                    .collect()
            })
            .find(|roots| !roots.is_empty())
            .unwrap_or_default()
    }

    // constraint: an absolute module is probed from the repository root first, then from each directory around the
    // importing file, nearest first, as a src layout places it; with `app/db.py` and `src/app/db.py` both present,
    // `import app.db` from under `src/` takes the root one
    fn absolute(&mut self, module: &str) -> Option<(String, Option<String>)> {
        let found =
            (self.search_path(module)).find_map(|anchor| self.probe(&child(&anchor, module)))?;
        self.includes.push(IncludeRef::new(found.0.clone()));
        Some(found)
    }

    // constraint: a module found nowhere may be a namespace package, a directory without an `__init__.py`; its names
    // are probed under the anchors in the order a module is, and the first anchor that holds one of them is the
    // package, so a portion of it under a later anchor is not merged
    fn namespace(&mut self, module: &str, names: &[Taken<'_>]) {
        if names.is_empty() {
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
    fn relative(&mut self, spec: &str, names: &[Taken<'_>]) -> Option<String> {
        let dots = spec.bytes().take_while(|&byte| byte == b'.').count();
        let climbed = join(dir(self.path), &"../".repeat(dots - 1))?;
        let package = child(&climbed, &dotted_path(&spec[dots..]));

        let found = self.probe(&package);
        if let Some((target, _)) = &found {
            self.includes.push(IncludeRef::new(target.clone()));
        }
        if !matches!(found, Some((_, None))) {
            self.submodules(&package, None, names);
        }
        found.map(|(file, _)| file)
    }

    // constraint: an imported name that is no file under the package is a symbol of it and adds no include
    /// Includes each of the names that is a module of `package`, which an absolute import writes as `written`, and
    /// binds it.
    fn submodules(&mut self, package: &str, written: Option<&str>, names: &[Taken<'_>]) {
        for taken in names {
            let name = taken.name;
            let path = child(package, name);
            let Some((target, _)) = self.probe(&path) else {
                continue;
            };
            self.includes.push(IncludeRef::new(target.clone()));
            let is_contested = |written| self.is_contested(&child(written, name), &path, &target);
            if !written.is_some_and(is_contested) {
                self.bind_module(taken.bound(), target);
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

/// The names `directive` takes, none where it is no from-import.
fn taken(directive: &RawDirective) -> Vec<Taken<'_>> {
    if !matches!(directive.form, IMPORT_FORM | CONDITIONAL_IMPORT_FORM) {
        return Vec::new();
    }
    let (names, bound) = directive.names.split_at(directive.names.len() / 3);
    let (aliases, scopes) = bound.split_at(names.len());
    (names.iter().zip(aliases).zip(scopes))
        .map(|((name, alias), scope)| Taken {
            name,
            alias,
            scope: definition(scope),
        })
        .collect()
}

/// The alias the plain import `directive` binds its module under.
fn module_alias(directive: &RawDirective) -> Option<&String> {
    directive.names.first().filter(|alias| !alias.is_empty())
}

/// The definition at `place`, as the walk writes it, or `None` for an empty string.
fn definition(place: &str) -> Option<SymbolId> {
    place.parse().ok().map(SymbolId)
}

fn bound_name(binding: &ImportBinding) -> &String {
    binding.alias.as_ref().unwrap_or(&binding.last_segment)
}

/// The line of the last function or class of each name in the body of each definition, or of the module for `None`,
/// `symbols` being those of a file as the walk met them.
fn last_definitions(symbols: &[Symbol]) -> HashMap<(Option<SymbolId>, &str), u32> {
    let mut around: Vec<(SymbolId, u32)> = Vec::new();
    let mut last = HashMap::new();
    for (id, symbol) in (0..).map(SymbolId).zip(symbols) {
        if matches!(symbol.kind, SymbolKind::Variable | SymbolKind::Field) {
            continue;
        }
        while (around.pop_if(|&mut (_, end)| end < symbol.line)).is_some() {}
        let scope = around.last().map(|&(scope, _)| scope);
        last.insert((scope, symbol.name.as_str()), symbol.line);
        around.push((id, symbol.end_line));
    }
    last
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
