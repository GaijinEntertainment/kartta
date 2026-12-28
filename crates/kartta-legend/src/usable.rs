use std::cell::OnceCell;
use std::cmp::Reverse;

use kartta::{Definition, Graph, Index, SymbolKind};
use kartta_lang::IncludeReach;
use kartta_lang::path::has_extension;

use crate::place::directory;

/// The definitions of the file at `path` that code elsewhere can use, by line.
pub(crate) fn usable<'e>(graph: &'e Graph, path: &str) -> Vec<Definition<'e>> {
    if is_in_test_directory(path) {
        return Vec::new();
    }
    let conventions = graph.conventions();
    let is_pasted = conventions.include_reach == IncludeReach::Transitive;
    let is_included = is_pasted && !is_compiled_alone(graph, path);
    let mut definitions = graph.outline(path).unwrap_or_default();
    let mut function: Option<Definition<'e>> = None;
    let mut local: Vec<&str> = Vec::new();
    definitions.retain(|definition| {
        // constraint: a C or C++ function holds no other, only the methods of a class in its body (MSVC 19.44: C2143 in
        // C, C2601 in C++), so one listed in the lines of another shows that the parser read the first past its end
        let ends_the_last = is_pasted
            && is_function(definition)
            && !definition.owner.is_some_and(|owner| local.contains(&owner));
        if !ends_the_last && function.is_some_and(|function| is_in_body(definition, &function)) {
            local.push(definition.qualified_name);
            return false;
        }
        if is_function(definition) {
            function = Some(*definition);
        }
        // constraint: no Go package imports a package `main`, whatever it exports
        let of_a_command =
            conventions.directory_packages && definition.qualified_name.starts_with("main.");
        let is_part = matches!(
            definition.kind,
            SymbolKind::Namespace | SymbolKind::Field | SymbolKind::EnumVariant
        );
        (definition.exported || is_included)
            && !of_a_command
            && !is_part
            && !definition.flags.is_test()
            && !definition.flags.is_generated()
            && !definition.flags.is_label()
    });
    definitions
}

const fn is_function(definition: &Definition<'_>) -> bool {
    matches!(definition.kind, SymbolKind::Function | SymbolKind::Method)
        && !definition.flags.is_label()
}

/// Whether the body of `function`, listed before `definition` in the outline of their file, holds it. Two functions on
/// the same lines are neighbors.
fn is_in_body(definition: &Definition<'_>, function: &Definition<'_>) -> bool {
    let lines = |of: &Definition<'_>| (of.line, of.end_line);
    definition.end_line <= function.end_line
        && !(is_function(definition) && lines(definition) == lines(function))
}

fn is_in_test_directory(path: &str) -> bool {
    directory(path).split('/').any(|name| {
        ["test", "tests", "__tests__"]
            .iter()
            .any(|test| name.eq_ignore_ascii_case(test))
    })
}

/// Whether the file at `path` is C or C++ that a compiler is handed and no file includes.
pub(crate) fn is_compiled_alone(graph: &Graph, path: &str) -> bool {
    has_extension(path, &["c", "cc", "cpp", "cxx", "m", "mm"])
        && graph.direct_includers(path).is_empty()
}

/// What other code includes to use `definition`: itself, or for one in a file no other includes, its declaration in a
/// header the file reaches through includes, the nearest to it, and of its overloads there the one its parameters agree
/// with. `None` where no such header declares it. `namesakes` keeps the definitions of its name that other files can
/// include, for its other definitions.
pub(crate) fn declaration<'e>(
    graph: &'e Graph,
    definition: Definition<'e>,
    namesakes: &OnceCell<Vec<Definition<'e>>>,
) -> Option<Definition<'e>> {
    if graph.conventions().include_reach != IncludeReach::Transitive
        || !is_compiled_alone(graph, definition.file)
    {
        return Some(definition);
    }
    let namesakes = namesakes.get_or_init(|| {
        let named = graph.definitions(definition.qualified_name, None, usize::MAX);
        (named.found.into_iter())
            .map(|found| found.definition)
            .filter(|namesake| {
                namesake.qualified_name == definition.qualified_name
                    && !is_compiled_alone(graph, namesake.file)
            })
            .collect()
    });
    if namesakes.is_empty() {
        return None;
    }
    let reached = graph.reached_through_includes(definition.file);
    (namesakes.iter().copied())
        .filter(|declared| {
            reached.contains(&declared.file) && usable(graph, declared.file).contains(declared)
        })
        .max_by_key(|declared| {
            let shared = directory(declared.file)
                .split('/')
                .zip(directory(definition.file).split('/'))
                .take_while(|(left, right)| left == right)
                .count();
            let is_its_header = stem(declared.file) == stem(definition.file);
            (
                is_its_header,
                shared,
                agreement(parameters(declared), parameters(&definition)),
                Reverse((declared.file, declared.line)),
            )
        })
}

fn parameters<'e>(definition: &Definition<'e>) -> &'e str {
    let signature = definition.signature.and_then(|text| text.split_once('('));
    signature.map_or("", |(_, parameters)| parameters)
}

/// How well two parameter lists agree: first whether they are as long, then how many words of the second the first
/// holds.
fn agreement(declared: &str, defined: &str) -> (bool, usize) {
    fn words(parameters: &str) -> impl Iterator<Item = &str> {
        parameters
            .split(|letter: char| !letter.is_alphanumeric() && letter != '_')
            .filter(|word| !word.is_empty())
    }
    let commas = |parameters: &str| parameters.matches(',').count();
    let shared = words(defined).filter(|word| words(declared).any(|other| other == *word));
    (commas(declared) == commas(defined), shared.count())
}

fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.split('.').next().unwrap_or(name)
}

/// Whether `definition`, as its whole file, is code of other projects, which goes after the tree's own.
pub(crate) fn is_vendored(index: &Index, definition: &Definition<'_>) -> bool {
    definition.flags.is_vendored()
        || has_vendored_name(definition.file)
        || is_unity_package(index, definition.file)
}

/// Whether `path` is in what a Unity project takes from others: the `Plugins` of its `Assets`, or the `Packages`
/// beside them.
fn is_unity_package(index: &Index, path: &str) -> bool {
    let above = |directory: &'static str| {
        path.match_indices(directory)
            .map(|(at, _)| &path[..at])
            .filter(|above| above.is_empty() || above.ends_with('/'))
    };
    above("Assets/Plugins/").next().is_some()
        || above("Packages/").any(|project| index.entry(&format!("{project}Assets")).is_some())
}

/// Whether `path` runs through a directory that holds other projects' code, by the names such directories go by.
fn has_vendored_name(path: &str) -> bool {
    const NAMES: [&str; 6] = [
        "vendor",
        "vendored",
        "nodemodules",
        "external",
        "externals",
        "extern",
    ];
    const STARTS: [&str; 2] = ["thirdparty", "3rdparty"];
    directory(path).split('/').any(|name| {
        let letters = || {
            name.bytes()
                .filter(u8::is_ascii_alphanumeric)
                .map(|letter| letter.to_ascii_lowercase())
        };
        NAMES.iter().any(|name| letters().eq(name.bytes()))
            || STARTS
                .iter()
                .any(|start| letters().take(start.len()).eq(start.bytes()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_named_for_other_projects_holds_vendored_code() {
        for path in [
            "src/3rdPartyZip/zip.h",
            "third_party/zip.h",
            "src/thirdParty/zip.h",
            "node_modules/zip/index.js",
            "a/Externals/zip.h",
            "vendor/zip.go",
        ] {
            assert!(has_vendored_name(path), "{path}");
        }
        for path in [
            "src/vendor.go",
            "vendoring/sync.go",
            "third/party.h",
            "zip.h",
        ] {
            assert!(!has_vendored_name(path), "{path}");
        }
    }
}
