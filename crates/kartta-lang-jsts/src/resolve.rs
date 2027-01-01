use std::any::Any;
use std::collections::HashMap;

use kartta_lang::path::{base, has_component};
use kartta_lang::{
    Extraction, ImportBinding, ImportRef, IncludeRef, RawExtraction, Repository, Resolver,
    SymbolFlags,
};

use crate::config::is_vendored;
use crate::generated::name_marks_generated;
use crate::modules::{Configs, Modules};
use crate::walk::{
    DEFAULT_IMPORT_FORM, EVERY_EXPORT, MODULE_FORM, NAMED_IMPORT_FORM, SCRIPT_USES_FORM,
};

#[derive(PartialEq)]
pub(crate) struct JstsResolver {
    configs: Configs,
}

impl JstsResolver {
    pub(crate) fn new(repository: &dyn Repository) -> Self {
        Self {
            configs: Configs::read(repository),
        }
    }
}

impl Resolver for JstsResolver {
    fn resolve(&self, raw: RawExtraction, path: &str, repository: &dyn Repository) -> Extraction {
        let modules = Modules {
            repository,
            configs: &self.configs,
        };
        let (mut extraction, directives) = raw.into_extraction(path);

        let path_flags = SymbolFlags::empty()
            .with_test(is_test_file(path))
            .with_generated(name_marks_generated(base(path)))
            .with_vendored(is_vendored(path));
        extraction.flag_symbols(path_flags);
        for callable in &mut extraction.callables {
            callable.key = format!("{path}#{}", callable.key);
        }

        // constraint: the walk records re-exports in the order of their statements' directives
        let mut re_exports = (extraction.re_exports.iter_mut())
            .filter(|re_export| !re_export.source_path.is_empty())
            .peekable();
        let mut module = false;
        let mut imports_a_file = false;
        for directive in directives {
            if directive.form == MODULE_FORM {
                module = true;
                continue;
            }
            if directive.form == SCRIPT_USES_FORM {
                drop_script_uses(&mut extraction.uses, &directive.names, path);
                continue;
            }
            if directive.form == NAMED_IMPORT_FORM {
                let imported = (extraction.includes.last()).filter(|_| imports_a_file);
                bind_named(&mut extraction.bindings, directive.names, imported);
                continue;
            }
            let target = modules.resolve(&directive.spec, path);
            while let Some(re_export) =
                re_exports.next_if(|re_export| re_export.source_path == directive.spec)
            {
                re_export.source_file.clone_from(&target);
            }

            let mut names = directive.names;
            let default = (directive.form == DEFAULT_IMPORT_FORM)
                .then(|| names.pop())
                .flatten();
            imports_a_file = target.is_some();
            match target {
                Some(target) => {
                    (extraction.bindings).extend(default.map(|name| bind_default(name, &target)));
                    extraction.includes.push(IncludeRef::new(target));
                }
                None if !directive.spec.is_empty() => {
                    bind_outside(&mut extraction.bindings, &directive.spec, names);
                    extraction.imports.push(ImportRef::new(
                        directive.spec,
                        Vec::new(),
                        directive.line,
                    ));
                }
                None => {}
            }
        }

        settle_own_exports(&mut extraction, path);

        // constraint: a bundler wraps a generated script's code in a function, as UMD and webpack do, so what the walk
        // reads at its top level is that function's, and the script hands out only what it assigns
        let generated =
            (extraction.symbols.first()).is_some_and(|symbol| symbol.flags.is_generated());
        extraction.exports_only =
            (module || generated || has_module_extension(path)) && !is_declaration_file(path);
        extraction
    }

    fn resolves_as(&self, kept: &dyn Resolver) -> bool {
        (kept as &dyn Any).downcast_ref::<Self>() == Some(self)
    }
}

// constraint: a default import binds its name to what the module it names exports as `default`, ecma262's ImportEntry
// of an ImportedDefaultBinding (`spec.html:29769-29772`)
fn bind_default(name: String, target: &str) -> ImportBinding {
    let export = ImportBinding::DEFAULT_EXPORT.to_owned();
    ImportBinding::new(Some(name), Some(target.to_owned()), export)
}

// constraint: an import specifier binds its local name to what the module it imports exports under its imported name
// (ECMA-262 ImportEntries, `spec.html:29791-29803`; TypeScript reads the imported name, `checker.ts:4049-4052`
// getExternalModuleMember), so a call of the local name binds that export; a namespace import binds its name to the
// module itself (`:29775-29780`)
fn bind_named(
    bindings: &mut Vec<ImportBinding>,
    names: Vec<String>,
    imported: Option<&IncludeRef>,
) {
    let Some(IncludeRef { target, .. }) = imported else {
        return;
    };
    let mut names = names.into_iter();
    while let (Some(imported), Some(local)) = (names.next(), names.next()) {
        let (alias, last_segment) = if imported == EVERY_EXPORT {
            (None, local)
        } else {
            (Some(local), imported)
        };
        bindings.push(ImportBinding::new(
            alias,
            Some(target.to_owned()),
            last_segment,
        ));
    }
}

// constraint: an export with no `from` of a name an import binds is a re-export of what that import names, and any
// other exports a definition of the file (ECMA-262 ParseModule, `spec.html:29016-29023`), which its own name finds
// without a record
fn settle_own_exports(extraction: &mut Extraction, path: &str) {
    if (extraction.re_exports.iter()).all(|re_export| !re_export.source_path.is_empty()) {
        return;
    }
    let imported: HashMap<&str, &ImportBinding> = (extraction.bindings.iter())
        .map(|binding| {
            (
                binding.alias.as_ref().unwrap_or(&binding.last_segment),
                binding,
            )
        })
        .map(|(name, binding)| (name.as_str(), binding))
        .collect();
    extraction.re_exports.retain_mut(|re_export| {
        if !re_export.source_path.is_empty() {
            return true;
        }
        let Some(binding) = imported.get(re_export.source_name.as_str()) else {
            re_export.source_file = Some(path.to_owned());
            return re_export.local_name != re_export.source_name;
        };
        re_export.source_file.clone_from(&binding.target_dir);
        re_export.source_name = if binding.alias.is_some() {
            binding.last_segment.clone()
        } else {
            EVERY_EXPORT.to_owned()
        };
        true
    });
}

// constraint: a name imported from a module outside the repository holds that module's code, so a member call through
// it, `<Dialog.Footer>` or `z.object()`, binds no definition of the repository
fn bind_outside(bindings: &mut Vec<ImportBinding>, spec: &str, names: Vec<String>) {
    let last_segment = spec.rsplit('/').next().unwrap_or(spec);
    bindings.extend(
        names
            .into_iter()
            .map(|name| ImportBinding::new(Some(name), None, last_segment.to_owned())),
    );
}

// constraint: TypeScript names a declaration file by its `.d.` extension (`parser.ts` getDeclarationFileExtension), and
// exports every declaration of one that holds no export list or assignment (`binder.ts` setExportContextFlag)
#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "TypeScript reads a declaration file's extension case-sensitively"
)]
fn is_declaration_file(path: &str) -> bool {
    let name = base(path);
    (name.ends_with(".ts") && name.contains(".d."))
        || name.ends_with(".d.mts")
        || name.ends_with(".d.cts")
}

// constraint: TypeScript binds every `.mjs`, `.cjs`, `.mts` and `.cts` file as a module under its default module
// detection, reading the extension case-sensitively (`utilities.ts` isFileForcedToBeModuleByFormat, `path.ts`
// fileExtensionIs)
fn has_module_extension(path: &str) -> bool {
    [".mjs", ".cjs", ".mts", ".cts"]
        .iter()
        .any(|extension| path.ends_with(extension))
}

// constraint: TypeScript binds every `.mjs` and `.mts` file as a module in strict mode, reading the extension
// case-sensitively (`utilities.ts` isFileForcedToBeModuleByFormat, `binder.ts` bindInStrictMode), and ECMAScript runs
// module code as strict code (ECMA-262 Strict Mode Code)
fn is_strict_by_extension(path: &str) -> bool {
    [".mjs", ".mts"]
        .iter()
        .any(|extension| path.ends_with(extension))
}

fn drop_script_uses<T>(uses: &mut Vec<T>, dropped: &[String], path: &str) {
    if !is_strict_by_extension(path) {
        return;
    }
    let mut dropped = (dropped.iter())
        .filter_map(|index| index.parse::<usize>().ok())
        .peekable();
    let mut at = 0;
    uses.retain(|_| {
        let keep = dropped.next_if_eq(&at).is_none();
        at += 1;
        keep
    });
}

fn is_test_file(path: &str) -> bool {
    let name = base(path);
    name.contains(".test.")
        || name.contains(".spec.")
        || has_component(path, &["__tests__", "tests"])
}
