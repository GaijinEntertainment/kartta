use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use kartta_lang::SymbolKind;

use super::blocks::block_use;
use super::declared::DeclaredReceiver;
use super::{Emitter, GLOB_FORM};

// constraint: the crates of the toolchain, whose types no crate of a tree declares, so a namesake the graph holds is
// another type
const SYSROOT: [&str; 5] = ["std", "core", "alloc", "test", "proc_macro"];

// constraint: the types the standard prelude names, which no glob brings into a file, so a namesake the tree holds,
// `allocator_api2::vec::Vec`, is another type
const PRELUDE: [&str; 5] = ["Box", "Option", "Result", "String", "Vec"];

// constraint: what a file shows, once its walk ends, of where the types it writes lie: the crate each `use` brings a
// name from, by the inline module that holds it, whether a glob from outside the toolchain brings names too, and the
// types and the modules it declares
pub(super) struct FileTypes<'e> {
    file: &'e Emitter<'e>,
    imported: HashMap<(Option<&'e str>, &'e str), &'e str>,
    glob: bool,
    types: HashSet<&'e str>,
    modules: HashSet<&'e str>,
}

impl<'e> FileTypes<'e> {
    pub(super) fn of(file: &'e Emitter<'e>) -> Self {
        let directives = &file.raw.directives;
        let mut imported = HashMap::new();
        for import in file.imports.iter().filter(|import| !import.in_body) {
            let directive = &directives[import.directive];
            if let Some(name) = directive.names.first() {
                imported
                    .entry((import.module.as_deref(), name.as_str()))
                    .or_insert_with(|| head(&directive.spec));
            }
        }
        let mut types = HashSet::new();
        let mut modules = HashSet::new();
        for symbol in &file.raw.symbols {
            let name = symbol.name.as_str();
            match symbol.kind {
                SymbolKind::Struct
                | SymbolKind::Enum
                | SymbolKind::Interface
                | SymbolKind::TypeAlias => {
                    types.insert(name);
                }
                SymbolKind::Namespace => {
                    modules.insert(name);
                }
                _ => {}
            }
        }
        let glob = (directives.iter()).any(|directive| directive.form == GLOB_FORM);
        Self {
            file,
            imported,
            glob,
            types,
            modules,
        }
    }

    pub(super) fn path(&self, declared: &DeclaredReceiver) -> Cow<'e, str> {
        let written = &self.file.source[declared.written.clone()];
        String::from_utf8_lossy(written.strip_prefix(b"::").unwrap_or(written))
    }

    // constraint: a declared type names its receiver only where the file shows it may be a type of the tree: a `use`
    // brings the name, or the first segment of its path, from outside the toolchain's crates, a path starts at the
    // file's crate or module or a module it declares, the file declares a type of the name no `use` brings, or, for a
    // name neither a `use` nor the prelude brings, a glob the file keeps may, one of its top level from outside the
    // toolchain's crates, for a parameter or a field and never for a `let`; the standard library's types, which crates
    // of a tree shadow by name, `File` or `Vec`, keep the value's receiver; a `use` in a block around where the type is
    // written decides first, so one inside a function body reaches that body's `let`s and no signature, then one an
    // inline module holds reaches the signatures of that module, and one outside every block the others
    pub(super) fn shows(&self, declared: &DeclaredReceiver, written: &str) -> bool {
        let outside_sysroot = |head: &str| !SYSROOT.contains(&head);
        if let Some((first, _)) = written.split_once("::") {
            let first = first.trim();
            return matches!(first, "crate" | "self" | "super")
                || self.modules.contains(first)
                || outside_sysroot(self.brought_from(declared, first).unwrap_or(first));
        }
        self.brought_from(declared, written).map_or_else(
            || {
                self.types.contains(written)
                    || (self.glob && !declared.local && !PRELUDE.contains(&written))
            },
            outside_sysroot,
        )
    }

    fn brought_from(&self, declared: &DeclaredReceiver, name: &str) -> Option<&str> {
        let module = declared.module.as_deref();
        let (at, module_end) = (declared.written.start, declared.module_end);
        block_use(&self.file.block_items, name, at, module_end)
            .map(|directive| head(&self.file.raw.directives[directive].spec))
            .or_else(|| self.imported.get(&(module, name)).copied())
            .or_else(|| self.imported.get(&(None, name)).copied())
    }

    pub(super) fn keeps_the_path(&self, written: &str) -> bool {
        self.glob || written.contains("::") || self.file.block_items.contains_key(written)
    }
}

fn head(path: &str) -> &str {
    path.split("::").next().unwrap_or(path).trim()
}
