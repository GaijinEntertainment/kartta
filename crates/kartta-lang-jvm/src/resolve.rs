use kartta_lang::path::{base, child, dir, has_component, has_extension, shared_segments, sole};
use kartta_lang::{
    Extraction, ImportBinding, ImportRef, IncludeRef, Language, RawExtraction, Repository,
    Resolver, SymbolFlags,
};

use crate::Kotlin;
use crate::walk::{PACKAGE_IMPORT, PACKAGE_MEMBER_IMPORT, STATIC_IMPORT, TYPE_IMPORT};

/// The extensions of the family's source files, of which a type's file takes the first the repository holds.
const SOURCES: [&str; 2] = ["java", "kt"];

pub(crate) struct Packages;

impl Resolver for Packages {
    // constraint: an import that names a type, or a member of one, includes the file that declares the type; one that
    // names a package includes the files of its directory; an import of nothing the repository holds is kept as written
    fn resolve(&self, raw: RawExtraction, path: &str, repository: &dyn Repository) -> Extraction {
        let root = (!raw.directives.is_empty())
            .then(|| source_root(path, raw.package.as_deref()))
            .flatten();
        let (mut extraction, directives) = raw.into_extraction(path);
        extraction.flag_symbols(SymbolFlags::empty().with_test(is_test_file(path)));

        // constraint: a type of the file's own package is in scope with no import, JLS 7.4.1, and the package's other
        // files most often share the file's directory
        let directory = match dir(path) {
            "." => String::new(),
            directory => directory.to_owned(),
        };
        extraction.bindings.push(ImportBinding::new(
            Some(".".to_owned()),
            Some(directory),
            String::new(),
        ));

        let lookup = Lookup {
            path,
            root,
            repository,
        };
        let is_kotlin = Kotlin.claims(path);
        for directive in directives {
            // constraint: a Kotlin source set often leaves its package's first segments out of its directories, so an
            // import's package is not told by a file it includes; a renaming import brings in the new name alone,
            // Kotlin specification `packages.md`:40
            if is_kotlin && directive.names.is_empty() {
                extraction.bindings.push(ImportBinding::new(
                    Some(".".to_owned()),
                    None,
                    directive.spec.clone(),
                ));
            }
            let files = match directive.form {
                PACKAGE_IMPORT => lookup.package_files(&directive.spec),
                PACKAGE_MEMBER_IMPORT => (directive.spec.rsplit_once('.'))
                    .map(|(package, _)| lookup.package_files(package))
                    .unwrap_or_default(),
                STATIC_IMPORT => (directive.spec.rsplit_once('.'))
                    .and_then(|(ty, _)| lookup.type_file(ty))
                    .into_iter()
                    .collect(),
                _ => lookup.type_file(&directive.spec).into_iter().collect(),
            };
            let new_name = directive.names.into_iter().next();
            // constraint: the new name a function takes from an import comes before the package's own function of that
            // name, `ImportingScopes.kt`:107-108 of Kotlin 2.4.21. It names no file, even one the import
            // tells: a call of a name bound to a file that declares no such name goes on to the package's function
            if directive.form == TYPE_IMPORT || new_name.is_some() {
                let target = (directive.form == TYPE_IMPORT)
                    .then(|| files.first().cloned())
                    .flatten();
                let name = directive.spec.rsplit('.').next().unwrap_or_default();
                extraction
                    .bindings
                    .push(ImportBinding::new(new_name, target, name.to_owned()));
            }
            if files.is_empty() {
                extraction
                    .imports
                    .push(ImportRef::new(directive.spec, Vec::new(), directive.line));
            }
            extraction
                .includes
                .extend(files.into_iter().map(IncludeRef::new));
        }

        extraction
    }
}

struct Lookup<'r> {
    path: &'r str,
    root: Option<&'r str>,
    repository: &'r dyn Repository,
}

impl Lookup<'_> {
    // constraint: a public top-level type is declared in a file of its name, which a host that stores packages as
    // directories keeps in its package's directory, JLS 7.2 and 7.6, and a nested type in its top-level type's file; a
    // package may name a segment in upper case, so each split of the name into a package and a type is tried, the
    // longest type name first
    /// The file that declares the type `qualified`: under the importing file's source root, else the one file whose
    /// path ends in the type's package directories, the nearest the importing file of several, else, where the
    /// importing file's own directories do not follow its package, the file of the type's name nearest the importing
    /// file.
    fn type_file(&self, qualified: &str) -> Option<String> {
        let segments: Vec<&str> = qualified.split('.').collect();
        for end in (1..=segments.len()).rev() {
            let stem = segments[..end].join("/");
            let relatives = SOURCES.map(|extension| format!("{stem}.{extension}"));
            if let Some(root) = self.root
                && let Some(file) = relatives
                    .iter()
                    .map(|relative| child(root, relative))
                    .find(|file| self.repository.contains(file))
            {
                return Some(file);
            }
            let placed: Vec<String> = relatives
                .iter()
                .flat_map(|relative| self.placed(relative))
                .collect();
            if !placed.is_empty() {
                return self.nearest(&placed);
            }
        }
        self.root.is_none().then_some(())?;
        let last = segments.last()?;
        SOURCES.iter().find_map(|extension| {
            let name = format!("{last}.{extension}");
            self.nearest(&self.repository.files_named(&name).collect::<Vec<_>>())
        })
    }

    /// Every file whose path ends in `relative`.
    fn placed<'s>(&'s self, relative: &'s str) -> impl Iterator<Item = String> + 's {
        let suffix = format!("/{relative}");
        self.repository
            .files_named(base(relative))
            .filter(move |file| file == relative || file.ends_with(&suffix))
    }

    /// The Java and Kotlin source files directly in the package `package`'s directory under the importing file's source
    /// root.
    fn package_files(&self, package: &str) -> Vec<String> {
        let Some(root) = self.root else {
            return Vec::new();
        };
        let directory = child(root, &package.replace('.', "/"));
        self.repository
            .files_in_dir(&directory)
            .filter(|file| has_extension(file, &SOURCES) && file != self.path)
            .collect()
    }

    fn nearest(&self, files: &[String]) -> Option<String> {
        let shared = |file: &String| shared_segments(file, self.path);
        let most = files.iter().map(shared).max()?;
        sole(files.iter().filter(|file| shared(file) == most).cloned())
    }
}

/// The directory the package `package` of the file at `path` starts under, where the file's directories name its
/// package: `src/main/java` for `src/main/java/fx/app/A.java` in `fx.app`, and the empty root for `A.java` in no
/// package.
fn source_root<'p>(path: &'p str, package: Option<&str>) -> Option<&'p str> {
    let directory = match dir(path) {
        "." => "",
        directory => directory,
    };
    let Some(package) = package else {
        return Some(directory);
    };
    let packaged = package.replace('.', "/");
    if directory == packaged {
        return Some("");
    }
    directory
        .strip_suffix(packaged.as_str())
        .and_then(|root| root.strip_suffix('/'))
}

// constraint: a test source set is `src/test` under Maven's standard layout and `src/androidTest` under the Android
// Gradle plugin's, and Maven Surefire runs the classes named `Test*`, `*Test`, `*Tests` and `*TestCase` by default
fn is_test_file(path: &str) -> bool {
    let name = base(path);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    has_component(path, &["test", "androidTest"])
        || stem.starts_with("Test")
        || ["Test", "Tests", "TestCase"]
            .iter()
            .any(|ending| stem.ends_with(ending))
}
