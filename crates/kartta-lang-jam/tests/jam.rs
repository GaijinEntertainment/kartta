//! What a Jam build file extracts to.

use kartta_lang::{Language, RawExtraction, SymbolKind};
use kartta_lang_jam::Jam;

fn extract(source: &str) -> RawExtraction {
    Jam::new().extract(source.as_bytes())
}

fn symbols(raw: &RawExtraction) -> Vec<(&str, SymbolKind, u32, u32)> {
    raw.symbols
        .iter()
        .map(|symbol| {
            (
                symbol.name.as_str(),
                symbol.kind,
                symbol.line,
                symbol.end_line,
            )
        })
        .collect()
}

#[test]
fn a_rule_and_an_actions_block_are_functions_spanning_their_bodies() {
    let raw = extract(concat!(
        "rule BuildApp target : sources\n",
        "{\n",
        "  Main $(target) : $(sources) ;\n",
        "}\n",
        "actions together piecemeal Link bind NEEDLIBS\n",
        "{\n",
        "  $(LINK) -o $(<) $(>) { braces }\n",
        "}\n",
    ));

    assert_eq!(
        symbols(&raw),
        [
            ("BuildApp", SymbolKind::Function, 1, 4),
            ("Link", SymbolKind::Function, 5, 8),
        ]
    );
    let signatures: Vec<Option<&str>> = raw
        .symbols
        .iter()
        .map(|symbol| symbol.signature.as_deref())
        .collect();
    assert_eq!(
        signatures,
        [
            Some("rule BuildApp target : sources"),
            Some("actions together piecemeal Link bind NEEDLIBS"),
        ]
    );
    assert!(raw.symbols.iter().all(|symbol| symbol.exported));
}

#[test]
fn a_global_is_a_variable_at_its_first_assignment_outside_every_rule() {
    let raw = extract(concat!(
        "Root ?= ../.. ;\n",
        "Sources =\n",
        "  main.cpp\n",
        "  util.cpp\n",
        ";\n",
        "Sources += extra.cpp ;\n",
        "if $(Platform) = windows { Libs default = user32 ; }\n",
        "rule Setup { Inner = 1 ; }\n",
        "Flags on $(target) = -O2 ;\n",
        "$(computed) = 1 ;\n",
        "local Hidden = 1 ;\n",
        "Hidden = 2 ;\n",
        "for Each in a b { Each = c ; }\n",
        "if $(x) { local Scoped ; Scoped = 1 ; }\n",
        "Each = d ;\n",
        "Scoped = 2 ;\n",
    ));

    assert_eq!(
        symbols(&raw),
        [
            ("Root", SymbolKind::Variable, 1, 1),
            ("Sources", SymbolKind::Variable, 2, 5),
            ("Libs", SymbolKind::Variable, 7, 7),
            ("Setup", SymbolKind::Function, 8, 8),
            ("Each", SymbolKind::Variable, 15, 15),
            ("Scoped", SymbolKind::Variable, 16, 16),
        ],
        "a local and a loop's variable hold to the end of their block"
    );
}

#[test]
fn a_keyword_is_one_only_at_the_head_of_a_statement_and_written_apart() {
    let raw = extract(concat!(
        "Echo rule include \"actions\" ;\n",
        "rule{ }\n",
        "Echo [ on $(t) Get rule ] ;\n",
        "rule After { }\n",
    ));

    assert_eq!(
        symbols(&raw),
        [("After", SymbolKind::Function, 4, 4)],
        "a keyword in a list is an argument, and `rule{{` is one word"
    );
}

#[test]
fn a_rule_left_open_ends_at_the_last_line_and_a_stray_brace_closes_nothing() {
    let raw = extract("}\nrule Open {\n  Echo x ;\n");

    assert_eq!(symbols(&raw), [("Open", SymbolKind::Function, 2, 4)]);
}

#[test]
fn deeply_nested_brackets_and_blocks_read_without_recursion() {
    let depth = 100_000;
    let source = format!(
        "x = {}y{} ;\n{}{}\nrule Last {{ }}\n",
        "[ ".repeat(depth),
        " ]".repeat(depth),
        "{ ".repeat(depth),
        "} ".repeat(depth),
    );

    let raw = extract(&source);

    assert_eq!(
        symbols(&raw),
        [
            ("x", SymbolKind::Variable, 1, 1),
            ("Last", SymbolKind::Function, 3, 3)
        ]
    );
}
