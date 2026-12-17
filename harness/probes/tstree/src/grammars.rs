//! The tree-sitter grammar each kartta language parses its files with, by the language's kartta name, at the version
//! the checkout's `Cargo.lock` pins.

use tree_sitter::Language;

type Make = fn() -> Language;

/// Each language whose files kartta parses through one tree-sitter grammar as they stand, with that grammar.
pub const GRAMMARS: &[(&str, Make)] = &[
    ("bash", || tree_sitter_bash::LANGUAGE.into()),
    ("blk", || tree_sitter_blk::LANGUAGE.into()),
    ("cpp", || tree_sitter_cpp::LANGUAGE.into()),
    ("csharp", || tree_sitter_c_sharp::LANGUAGE.into()),
    ("daslang", || tree_sitter_daslang::LANGUAGE.into()),
    ("dshl", || tree_sitter_dshl::LANGUAGE.into()),
    ("go", || tree_sitter_golang::LANGUAGE.into()),
    ("java", || tree_sitter_java::LANGUAGE.into()),
    ("javascript", || tree_sitter_javascript::LANGUAGE.into()),
    ("kotlin", || tree_sitter_kotlin_ng::LANGUAGE.into()),
    ("lua", || tree_sitter_lua::LANGUAGE.into()),
    ("objc", || tree_sitter_objc::LANGUAGE.into()),
    ("php", || tree_sitter_php::LANGUAGE_PHP.into()),
    ("puppet", || tree_sitter_puppet::LANGUAGE.into()),
    ("python", || tree_sitter_python::LANGUAGE.into()),
    ("quirrel", || tree_sitter_quirrel::LANGUAGE.into()),
    ("ruby", || tree_sitter_ruby::LANGUAGE.into()),
    ("rust", || tree_sitter_rust::LANGUAGE.into()),
    ("tsx", || tree_sitter_typescript::LANGUAGE_TSX.into()),
    ("typescript", || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()),
];

/// The kartta languages with no grammar of their own in [`GRAMMARS`], each with what parses its files instead.
pub const UNPARSED: &[(&str, &str)] = &[
    (
        "hlsl",
        "cpp parses its files once the extraction blanks the syntax C++ lacks",
    ),
    ("jam", "kartta reads its files through no tree-sitter grammar"),
    ("proto", "kartta reads its files through no tree-sitter grammar"),
    (
        "vue",
        "typescript, tsx or javascript parses its script blocks, as their lang attribute names",
    ),
];

/// The grammar of the kartta language `name`, or a line that says why there is none and names the languages there are.
///
/// # Errors
///
/// The line, when `name` is not a language of [`GRAMMARS`].
pub fn grammar(name: &str) -> Result<Language, String> {
    if let Some((_, make)) = GRAMMARS.iter().find(|(known, _)| *known == name) {
        return Ok(make());
    }
    let known = GRAMMARS.iter().map(|(known, _)| *known).collect::<Vec<_>>().join(", ");
    Err(match UNPARSED.iter().find(|(unparsed, _)| *unparsed == name) {
        Some((_, instead)) => {
            format!("{name} has no grammar of its own: {instead}; grammars: {known}")
        }
        None => format!("{name} is not a kartta language; grammars: {known}"),
    })
}

#[cfg(test)]
mod tests {
    use tree_sitter::Parser;

    use super::*;

    #[test]
    fn every_grammar_loads_into_a_parser_of_the_linked_tree_sitter() {
        for (name, make) in GRAMMARS {
            let mut parser = Parser::new();
            assert!(parser.set_language(&make()).is_ok(), "{name}'s grammar does not load");
            assert!(parser.parse("", None).is_some(), "{name} parses no empty file");
        }
    }

    #[test]
    fn every_kartta_language_has_a_grammar_or_says_what_parses_it() {
        let mut ours: Vec<&str> = (GRAMMARS.iter().map(|(name, _)| *name))
            .chain(UNPARSED.iter().map(|(name, _)| *name))
            .collect();
        let mut kartta = kartta_languages::NAMES.to_vec();
        ours.sort_unstable();
        kartta.sort_unstable();
        assert_eq!(ours, kartta);
    }

    #[test]
    fn a_language_without_a_grammar_says_what_parses_it_instead() {
        let error = grammar("hlsl").expect_err("hlsl has no grammar of its own");
        assert!(
            error.starts_with("hlsl has no grammar of its own: cpp parses"),
            "{error}"
        );
        let error = grammar("golang").expect_err("golang is not a kartta name");
        assert!(
            error.starts_with("golang is not a kartta language; grammars: bash, blk"),
            "{error}"
        );
    }
}
