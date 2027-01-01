use std::iter::successors;

use kartta_lang::path::{base, child, dir, has_extension};
use kartta_lang::{
    Extraction, ImportBinding, ImportRef, IncludeRef, RawExtraction, Repository, Resolver,
    SymbolFlags,
};

use crate::walk::{ALIAS_USING, NAMESPACE_USING};

/// The most segments of a namespace whose every split into directory names the lookup tries; past it, only the
/// split into one directory per segment and the split into one dotted directory.
const SPLIT_SEGMENTS: usize = 6;

pub(crate) struct Namespaces;

impl Resolver for Namespaces {
    // constraint: a using directive that names a namespace includes the files of the directories that hold it; one
    // that names a type, static or aliased, includes the file of the type's name there; a directive that reaches no
    // file of the repository is kept as written
    // constraint: the name of a directive is looked up in each namespace around the directive, the innermost first and
    // the global one last, C# standard `basic-concepts.md`:1007, and one after `global::` in the global one alone,
    // `namespaces.md` 14.9.1
    fn resolve(&self, raw: RawExtraction, path: &str, repository: &dyn Repository) -> Extraction {
        let namespace = raw.package.clone();
        let (mut extraction, directives) = raw.into_extraction(path);
        extraction.flag_symbols(SymbolFlags::empty().with_test(is_test_file(path)));

        let directory = match dir(path) {
            "." => "",
            directory => directory,
        };
        // constraint: a type of the file's own namespace is in scope with no using directive, C# standard
        // `basic-concepts.md`:685, and the namespace's other files most often share the file's directory
        extraction.bindings.push(import(".", directory, ""));

        let lookup = Lookup {
            path,
            directory,
            root: namespace
                .as_deref()
                .and_then(|namespace| namespace_root(directory, namespace)),
            repository,
        };
        let mut included: Vec<String> = Vec::new();
        for directive in directives {
            let holder = directive.names.first().map_or("", String::as_str);
            let (around, name) = (directive.spec.strip_prefix("global::"))
                .map_or((holder, directive.spec.as_str()), |name| ("", name));
            let files = match directive.form {
                // constraint: a using directive of a namespace puts the namespace's types in the file's scope, C#
                // standard `namespaces.md` 14.6.3, as a dot import puts a directory's names in it
                NAMESPACE_USING => {
                    let dirs = (outward(around, '.'))
                        .map(|namespace| lookup.namespace_dirs(&within(namespace, name)))
                        .find(|dirs| !dirs.is_empty())
                        .unwrap_or_default();
                    let others = dirs.iter().filter(|dir| *dir != directory);
                    (extraction.bindings).extend(others.map(|dir| import(".", dir, holder)));
                    lookup.files_of(&dirs)
                }
                ALIAS_USING => (outward(around, '.'))
                    .map(|namespace| {
                        lookup.type_file(namespace, name).map_or_else(
                            || lookup.files_of(&lookup.namespace_dirs(&within(namespace, name))),
                            |file| vec![file],
                        )
                    })
                    .find(|files| !files.is_empty())
                    .unwrap_or_default(),
                _ => {
                    // constraint: a static using directive imports the types nested in its type and no other of the
                    // file's, C# standard `namespaces.md` 14.6.4, so its binding names that type; one of the
                    // compilation unit stores none, which the graph reads as standing there
                    let (namespace, file) = (outward(around, '.'))
                        .find_map(|namespace| Some((namespace, lookup.type_file(namespace, name)?)))
                        .unzip();
                    let imported = (directive.names.get(1))
                        .map(|ty| within(namespace.unwrap_or_default(), ty));
                    (extraction.bindings).extend(imported.iter().map(|ty| import("_", ty, holder)));
                    file.into_iter().collect()
                }
            };
            if files.is_empty() {
                extraction
                    .imports
                    .push(ImportRef::new(directive.spec, Vec::new(), directive.line));
            }
            included.extend(files);
        }

        let mut seen = std::collections::HashSet::new();
        included.retain(|file| seen.insert(file.clone()));
        extraction
            .includes
            .extend(included.into_iter().map(IncludeRef::new));
        extraction
    }
}

struct Lookup<'r> {
    path: &'r str,
    /// The directory of the importing file, empty for the root.
    directory: &'r str,
    /// The directory the importing file's namespace starts under, where its directories spell its namespace.
    root: Option<&'r str>,
    repository: &'r dyn Repository,
}

impl Lookup<'_> {
    // constraint: a project's root namespace is most often its project file's name, and a namespace below it most
    // often a directory below the project's, each segment a directory or a dotted part of one, as 6,406 of the 6,865
    // using directives of jellyfin at 9514e36f that name a namespace the tree declares reach exactly its files
    /// The directories that hold the namespace `namespace`: under the directory of the project file named by the
    /// longest of its leading segments that names one, and under the importing file's namespace root.
    fn namespace_dirs(&self, namespace: &str) -> Vec<String> {
        let segments: Vec<&str> = namespace.split('.').collect();
        let mut dirs = Vec::new();
        for end in (1..=segments.len()).rev() {
            let project = format!("{}.csproj", segments[..end].join("."));
            for file in self.repository.files_named(&project) {
                let base = match dir(&file) {
                    "." => "",
                    directory => directory,
                };
                dirs.extend(self.placed(base, &segments[end..]));
            }
            if !dirs.is_empty() {
                break;
            }
        }
        if let Some(root) = self.root {
            dirs.extend(self.placed(root, &segments));
        }
        dirs.sort_unstable();
        dirs.dedup();
        dirs
    }

    /// The directories under `base` that the segments `rest` name, each segment a directory of its own or a dotted
    /// part of one, and that hold a C# file.
    fn placed(&self, base: &str, rest: &[&str]) -> Vec<String> {
        let Some((first, others)) = rest.split_first() else {
            return self
                .holds_sources(base)
                .then(|| base.to_owned())
                .into_iter()
                .collect();
        };
        let splits: Vec<u32> = if others.len() < SPLIT_SEGMENTS {
            (0..1_u32 << others.len()).collect()
        } else {
            vec![0, (1_u32 << others.len()) - 1]
        };
        splits
            .into_iter()
            .map(|dotted| child(base, &joined(first, others, dotted)))
            .filter(|directory| self.holds_sources(directory))
            .collect()
    }

    fn holds_sources(&self, directory: &str) -> bool {
        self.repository
            .files_in_dir(directory)
            .any(|file| has_extension(&file, &["cs"]))
    }

    /// The C# files directly in the directories `dirs`, the importing file aside.
    fn files_of(&self, dirs: &[String]) -> Vec<String> {
        dirs.iter()
            .flat_map(|directory| self.repository.files_in_dir(directory))
            .filter(|file| has_extension(file, &["cs"]) && file != self.path)
            .collect()
    }

    // constraint: a type is most often declared in a file of its name, and a nested type in its outer type's file; no
    // directory spells the global namespace, whose types most often stand at the root of the project around the
    // importing file
    /// The file of the type that `written` names in `namespace`: the file of its name in a directory of its namespace,
    /// or above the importing file for the global one, else that of the type around it.
    fn type_file(&self, namespace: &str, written: &str) -> Option<String> {
        let written = written.split_once('<').map_or(written, |(name, _)| name);
        let qualified = within(namespace, written);
        let segments: Vec<&str> = qualified.split('.').collect();
        let outermost = segments.len() - written.split('.').count();
        (outermost..segments.len()).rev().find_map(|end| {
            let name = format!("{}.cs", segments[end]);
            let held = |directory: &str| {
                Some(child(directory, &name)).filter(|file| self.repository.contains(file))
            };
            if end == 0 {
                return outward(self.directory, '/').find_map(held);
            }
            let dirs = self.namespace_dirs(&segments[..end].join("."));
            dirs.iter().find_map(|directory| held(directory))
        })
    }
}

/// `inner` and each name around it that its `separator` ends, the innermost first and the empty one last, which is the
/// global namespace or the root.
fn outward(inner: &str, separator: char) -> impl Iterator<Item = &str> {
    successors(Some(inner), move |inner| {
        (!inner.is_empty()).then(|| inner.rsplit_once(separator).map_or("", |(outer, _)| outer))
    })
}

/// The qualified name of what `name` names in `namespace`, which is empty for the global one.
fn within(namespace: &str, name: &str) -> String {
    if namespace.is_empty() {
        name.to_owned()
    } else {
        format!("{namespace}.{name}")
    }
}

/// A binding of a directive the declaration of the namespace `holder` holds, or the compilation unit where it is empty:
/// under the alias `.`, one that puts the names the files of the directory `target` declare in scope, and under `_`,
/// one that puts the types nested in the type `target` in scope.
fn import(alias: &str, target: &str, holder: &str) -> ImportBinding {
    ImportBinding::new(
        Some(alias.to_owned()),
        Some(target.to_owned()),
        holder.to_owned(),
    )
}

/// The segments `first` and `others` joined into a relative path, the separator after `first` and before each of
/// `others` a `.` where its bit of `dotted` is set and a `/` elsewhere.
fn joined(first: &str, others: &[&str], dotted: u32) -> String {
    let mut relative = first.to_owned();
    for (at, segment) in others.iter().enumerate() {
        relative.push(if dotted & (1 << at) == 0 { '/' } else { '.' });
        relative.push_str(segment);
    }
    relative
}

/// The directory the namespace `namespace` of a file in `directory` starts under, where the file's directories spell
/// its namespace, each a segment or dotted segments of it: `Src` for `Src/Fx.Core/Models` in `Fx.Core.Models`, and
/// the empty root for `Fx/Models` in `Fx.Models`.
fn namespace_root<'d>(directory: &'d str, namespace: &str) -> Option<&'d str> {
    let dotted = directory.replace('/', ".");
    if dotted == namespace {
        return Some("");
    }
    let start = dotted.strip_suffix(namespace)?.strip_suffix('.')?.len();
    (directory.as_bytes()[start] == b'/').then(|| &directory[..start])
}

// constraint: a .NET test project is most often a directory named `test` or `tests`, or one whose name ends in
// `Test` or `Tests`, as `Fx.Tests` and `Fx.UnitTests`, and a test class most often a file whose name ends so
fn is_test_file(path: &str) -> bool {
    let name = base(path);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let directories = path
        .rsplit_once('/')
        .map_or("", |(directories, _)| directories);
    let test_name = |name: &str| name.ends_with("Test") || name.ends_with("Tests");
    test_name(stem)
        || directories.split('/').any(|directory| {
            directory.eq_ignore_ascii_case("test")
                || directory.eq_ignore_ascii_case("tests")
                || test_name(directory)
        })
}
