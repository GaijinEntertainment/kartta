use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use kartta_lang::{CallRef, SymbolKind};

use super::blocks::block_use;
use super::calls::value_receiver;
use super::declared::DeclaredReceiver;
use super::{Emitter, GLOB_FORM};

// constraint: the crates of the toolchain, whose types no crate of a tree declares, so a namesake the graph holds is
// another type
const SYSROOT: [&str; 5] = ["std", "core", "alloc", "test", "proc_macro"];

// constraint: the types the standard prelude names, which no glob brings into a file, so a namesake the tree holds,
// `allocator_api2::vec::Vec`, is another type
const PRELUDE: [&str; 5] = ["Box", "Option", "Result", "String", "Vec"];

// constraint: the types of the toolchain that hand a method call to what they point to, which the tree may declare, as
// their `Deref` impls in `core`, `alloc` and `std` at 1.100.0 with a type parameter for a `Target` say
const POINTERS: [&str; 25] = [
    "Arc",
    "AssertUnwindSafe",
    "Box",
    "Cow",
    "Deref",
    "DerefMut",
    "DropGuard",
    "LazyCell",
    "LazyLock",
    "ManuallyDrop",
    "MappedMutexGuard",
    "MappedRwLockReadGuard",
    "MappedRwLockWriteGuard",
    "MutexGuard",
    "PeekMut",
    "Pin",
    "Rc",
    "Ref",
    "RefMut",
    "ReentrantLockGuard",
    "RwLockReadGuard",
    "RwLockWriteGuard",
    "ThinBox",
    "UniqueArc",
    "UniqueRc",
];

// constraint: a receiver that starts so is a value whose type the file shows to lie outside the tree: the last segment
// of the type's path follows where the value is of that type, and nothing where a call or a variant gives the value or
// no item declares its type
pub(super) const OUTSIDE: &str = "..";

// constraint: where a type lies, as far as its file shows: in the tree, perhaps; in the toolchain; or nowhere it tells
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Shown,
    Outside,
    Untold,
}

// constraint: what a file shows, once its walk ends, of where the types it writes lie: the path each `use` brings a
// name from, by the inline module that holds it, whether a glob from outside the toolchain brings names too, the types
// and the modules it declares, and the aliases it declares once that stand for a type outside the tree with the members
// an `impl` of a trait of the tree for one gives, which the alias's name owns
pub(super) struct FileTypes<'e> {
    file: &'e Emitter<'e>,
    imported: HashMap<(Option<&'e str>, &'e str), &'e str>,
    glob: bool,
    types: HashSet<&'e str>,
    modules: HashSet<&'e str>,
    outside_aliases: HashSet<&'e str>,
    alias_members: HashSet<(&'e str, &'e str)>,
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
                    .or_insert(directive.spec.as_str());
            }
        }
        let (mut types, mut twins) = (HashSet::new(), HashSet::new());
        let mut modules = HashSet::new();
        for symbol in &file.raw.symbols {
            let name = symbol.name.as_str();
            match symbol.kind {
                SymbolKind::Struct
                | SymbolKind::Enum
                | SymbolKind::Interface
                | SymbolKind::TypeAlias
                    if !types.insert(name) =>
                {
                    twins.insert(name);
                }
                SymbolKind::Namespace => {
                    modules.insert(name);
                }
                _ => {}
            }
        }
        let glob = (directives.iter()).any(|directive| directive.form == GLOB_FORM);
        let mut shown = Self {
            file,
            imported,
            glob,
            types,
            modules,
            outside_aliases: HashSet::new(),
            alias_members: HashSet::new(),
        };
        shown.outside_aliases = (file.aliases.iter())
            .filter(|(_, aliased)| {
                aliased.as_ref().is_none_or(|aliased| {
                    let written = shown.path(aliased);
                    shown.place(aliased, &written) == Place::Outside
                        && !shown.is_a_pointer(aliased, &written)
                })
            })
            .filter_map(|(name, _)| std::str::from_utf8(&file.source[name.clone()]).ok())
            .filter(|name| !twins.contains(name))
            .collect();
        if !shown.outside_aliases.is_empty() {
            shown.alias_members = (file.raw.symbols.iter())
                .filter_map(|symbol| {
                    Some((last_segment(symbol.owner.as_deref()?), symbol.name.as_str()))
                })
                .filter(|(owner, _)| shown.outside_aliases.contains(owner))
                .collect();
        }
        shown
    }

    pub(super) fn path(&self, declared: &DeclaredReceiver) -> Cow<'e, str> {
        let written = &self.file.source[declared.written.clone()];
        String::from_utf8_lossy(written.strip_prefix(b"::").unwrap_or(written))
    }

    // constraint: a declared type names its receiver only where the file shows it may be a type of the tree: a `use`
    // brings the name, or the first segment of its path, from outside the toolchain's crates, a path starts at the
    // file's crate or module or a module it declares, the file declares a type of the name no `use` brings, or, for a
    // name neither a `use` nor the prelude brings, a glob the file keeps may, one of its top level from outside the
    // toolchain's crates, for a parameter or a field and never for a `let`; a type of the toolchain, whose names
    // crates of a tree shadow, `File` or `Vec`, lies outside the tree; a `use` in a block around where the type is
    // written decides first, so one inside a function body reaches that body's `let`s and no signature, then one an
    // inline module holds reaches the signatures of that module, and one outside every block the others
    pub(super) fn place(&self, declared: &DeclaredReceiver, written: &str) -> Place {
        let brought = |head: &str| {
            if SYSROOT.contains(&head) {
                Place::Outside
            } else {
                Place::Shown
            }
        };
        if let Some((first, _)) = written.split_once("::") {
            let first = first.trim();
            return if matches!(first, "crate" | "self" | "super") || self.modules.contains(first) {
                Place::Shown
            } else {
                brought(head(self.brought_from(declared, first).unwrap_or(first)))
            };
        }
        match self.brought_from(declared, written) {
            Some(path) => brought(head(path)),
            None if self.types.contains(written) => Place::Shown,
            None if PRELUDE.contains(&written) => Place::Outside,
            None if self.glob && !declared.local => Place::Shown,
            None => Place::Untold,
        }
    }

    fn brought_from(&self, declared: &DeclaredReceiver, name: &str) -> Option<&str> {
        let module = declared.module.as_deref();
        let (at, module_end) = (declared.written.start, declared.module_end);
        block_use(&self.file.block_items, name, at, module_end)
            .map(|directive| self.file.raw.directives[directive].spec.as_str())
            .or_else(|| self.imported.get(&(module, name)).copied())
            .or_else(|| self.imported.get(&(None, name)).copied())
    }

    // constraint: a type a `use` renames, `MutexGuard as Guard`, hands a method call on as it does under its own name
    fn is_a_pointer(&self, declared: &DeclaredReceiver, written: &str) -> bool {
        let named = self.brought_from(declared, written).unwrap_or(written);
        POINTERS.contains(&last_segment(named))
    }

    pub(super) fn keeps_the_path(&self, written: &str) -> bool {
        self.glob || written.contains("::") || self.file.block_items.contains_key(written)
    }

    pub(super) fn settle_receiver(
        &self,
        call: &mut CallRef,
        declared: &DeclaredReceiver,
        (written, place): (&str, Place),
    ) {
        let receiver = call.receiver.get_or_insert_default();
        let returned = receiver.contains("()");
        let may_hand_back = returned && declared.hands_back;
        let outside = match place {
            Place::Outside => !may_hand_back && !self.is_a_pointer(declared, written),
            Place::Shown => {
                !returned
                    && self.outside_aliases.contains(written)
                    && self.brought_from(declared, written).is_none()
                    && !self
                        .alias_members
                        .contains(&(written, call.callee.as_str()))
            }
            Place::Untold => false,
        };
        if outside {
            OUTSIDE.clone_into(receiver);
            if !returned && !declared.payload {
                receiver.push_str(last_segment(written));
            }
        } else if place != Place::Shown || declared.payload {
            *receiver = (declared.value.clone()).map_or_else(String::new, |value| {
                value_receiver(&self.file.source[value])
            });
        } else if may_hand_back && declared.value.is_none() {
            receiver.push('|');
        }
    }
}

fn head(path: &str) -> &str {
    path.split("::").next().unwrap_or(path).trim()
}

fn last_segment(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path).trim()
}
