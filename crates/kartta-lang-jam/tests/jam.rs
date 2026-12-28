//! What a Jam build file extracts to.

use kartta_lang::{
    Extraction, FILE_SCOPE, Language, MemoryRepository, RawExtraction, SymbolId, SymbolKind,
};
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
fn a_header_that_announces_generated_code_flags_every_symbol() {
    let body = "Version = 1 ;\nrule Build { }\nactions Link { }\n";
    let flags = |source: String| -> Vec<bool> {
        Jam::new()
            .extract(source.as_bytes())
            .symbols
            .iter()
            .map(|symbol| symbol.flags.is_generated())
            .collect()
    };

    assert_eq!(
        flags(format!("# This file is generated. Do not edit!\n{body}")),
        [true; 3]
    );
    assert_eq!(flags(format!("# The build rules.\n{body}")), [false; 3]);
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

fn includes(files: &[&str], source: &str, path: &str) -> Vec<String> {
    let files = MemoryRepository::of_paths(files);
    let jam = Jam::new();
    let extraction: Extraction =
        jam.resolver(&files)
            .resolve(jam.extract(source.as_bytes()), path, &files);
    extraction
        .includes
        .into_iter()
        .map(|include| include.target)
        .collect()
}

#[test]
fn an_include_after_expansions_names_its_tail_from_the_root_or_the_one_file_ending_in_it() {
    let files = [
        "prog/_build/defaults.jam",
        "libs/shared/setup.jam",
        "a/common.jam",
        "b/common.jam",
    ];

    assert_eq!(
        includes(
            &files,
            concat!(
                "include $(Root)/prog/_build/defaults.jam ;\n",
                "include $(Root)/$(Sdk)/shared/setup.jam ;\n",
                "include $(Root)/common.jam ;\n",
                "include $(Root)/prog/$(Platform)/defaults.jam ;\n",
                "include $(Root)/missing.jam other.jam ;\n",
                "include prefix$(Sdk)/common.jam ;\n",
                "include $(Sdk)x/defaults.jam ;\n",
                "include $(Root)/$(Sdk:D=$(Sub))/prog/_build/defaults.jam ;\n",
            ),
            "game/jamfile",
        ),
        [
            "prog/_build/defaults.jam",
            "libs/shared/setup.jam",
            "prog/_build/defaults.jam"
        ],
        "two files end in common.jam, and an expansion past or beside a literal part names nothing"
    );
}

#[test]
fn a_literal_include_names_the_file_beside_the_includer_or_else_one_from_the_root() {
    let files = ["game/local.jam", "local.jam", "top.jam"];

    assert_eq!(
        includes(
            &files,
            "include local.jam ;\ninclude top.jam ;\ninclude \"../top.jam\" ;\ninclude ./top.jam ;\n",
            "game/jamfile"
        ),
        ["game/local.jam", "top.jam", "top.jam", "top.jam"]
    );
}

#[test]
fn a_word_of_a_dependency_list_includes_the_jamfile_its_build_rules_name() {
    let files = [
        "prog/engine/kernel/jamfile",
        "prog/gameLibs/a/jamfile",
        "prog/app/prog/gameLibs/a/jamfile",
        "prog/tools/kernel/jamfile",
        "3rdParty/zlib/jamfile",
        "vendor/sdk/png/jamfile",
        "prog/tools/x/jamfile-dll",
    ];

    assert_eq!(
        includes(
            &files,
            concat!(
                "UseProgLibs =\n  engine/kernel\n  gameLibs/a\n;\n",
                "if $(x) { ImportProgLibs += tools/kernel engine/missing gameLibs/$(Sub) [ GLOB a ] ; }\n",
                "UseRootLibs ?= 3rdParty/zlib sdk/png ;\n",
                "Dependencies default = $(Root)/prog/tools/x/jamfile-dll ;\n",
                "Sources = engine/kernel ;\n",
                "rule Gather { Dependencies += $(Root)/prog/$(t)/jamfile ; }\n",
            ),
            "prog/app/jamfile",
        ),
        [
            "prog/engine/kernel/jamfile",
            "prog/gameLibs/a/jamfile",
            "prog/tools/kernel/jamfile",
            "3rdParty/zlib/jamfile",
            "vendor/sdk/png/jamfile",
            "prog/tools/x/jamfile-dll",
        ],
        "a word naming no file, an expansion in a word and a list no build rule includes from name nothing"
    );
}

#[test]
fn a_source_word_includes_the_file_below_its_location_or_beside_a_build_file_without_one() {
    let files = [
        "prog/engine/kernel/debug.cpp",
        "prog/engine/kernel/win/cpuFreq.cpp",
        "prog/engine/kernel/build/debug.cpp",
        "prog/engine/kernel/build/local.cpp",
        "prog/engine/kernel/build/other.cpp",
        "prog/engine/kernel/other.cpp",
        "prog/engine/kernel/multi.cpp",
        "prog/unused/local.cpp",
    ];

    assert_eq!(
        includes(
            &files,
            concat!(
                "Location = prog/engine/kernel ;\n",
                "Sources =\n  debug.cpp\n  missing.cpp\n;\n",
                "if $(Platform) = windows { Sources += win/cpuFreq.cpp local.cpp ; }\n",
                "Sources(app) = multi.cpp $(Generated).cpp [ GLOB . : *.c ] ;\n",
                "Location = $(Root)/elsewhere ;\n",
                "Sources += other.cpp ;\n",
                "Location = prog/engine/kernel ;\n",
                "Location = ;\n",
                "Sources += debug.cpp ;\n",
                "Others = debug.cpp ;\n",
                "rule Setup { Location = prog/unused ; }\n",
                "if $(x) { local Location ; Location = prog/unused ; }\n",
                "Sources += local.cpp ;\n",
            ),
            "prog/engine/kernel/build/jamfile",
        ),
        [
            "prog/engine/kernel/debug.cpp",
            "prog/engine/kernel/win/cpuFreq.cpp",
            "prog/engine/kernel/multi.cpp",
            "prog/engine/kernel/build/other.cpp",
            "prog/engine/kernel/build/debug.cpp",
            "prog/engine/kernel/build/local.cpp",
        ],
        "a word naming no file below its Location, a word with an expansion and a list of another name name \
         nothing, and a Location the extraction cannot spell or of no word leaves the build file's directory"
    );
}

#[test]
fn an_include_in_a_rule_or_a_branch_and_only_the_first_file_of_its_list_is_read() {
    assert_eq!(
        includes(
            &["a.jam", "b.jam", "c.jam"],
            "rule Load { include $(TOP)/a.jam ; }\nif $(x) { include $(TOP)/b.jam $(TOP)/c.jam ; }\n",
            "jamfile"
        ),
        ["a.jam", "b.jam"]
    );
}

fn calls(raw: &RawExtraction) -> Vec<(SymbolId, &str, u32)> {
    raw.calls
        .iter()
        .map(|call| (call.site_of, call.callee.as_str(), call.line))
        .collect()
}

fn reads(raw: &RawExtraction) -> Vec<(SymbolId, &str, u32)> {
    raw.uses
        .iter()
        .map(|read| (read.site_of, read.name.as_str(), read.line))
        .collect()
}

#[test]
fn a_statement_and_a_bracket_invoke_the_rule_they_spell_from_the_rule_around_them() {
    let raw = extract(concat!(
        "rule Compile target : sources\n",
        "{\n",
        "  local objects = [ Objects $(sources) ] ;\n",
        "  on $(target) Link $(target) : [ on $(target) Flags ] ;\n",
        "  $(handler) $(target) ;\n",
        "  Echo [ [ Pick ] ] ;\n",
        "}\n",
        "Compile app : main.cpp ;\n",
    ));

    assert_eq!(
        calls(&raw),
        [
            (SymbolId(0), "Objects", 3),
            (SymbolId(0), "Link", 4),
            (SymbolId(0), "Flags", 4),
            (SymbolId(0), "Echo", 6),
            (SymbolId(0), "Pick", 6),
            (FILE_SCOPE, "Compile", 8),
        ],
        "a rule a variable names is no call"
    );
}

#[test]
fn an_expansion_reads_a_global_and_no_argument_local_or_parameter() {
    let raw = extract(concat!(
        "Flags = -O2 ;\n",
        "rule Build target : sources\n",
        "{\n",
        "  local out = $(OutDir)/$(target) ;\n",
        "  for s in $(sources) { Echo $(s) $(Flags:J=,) $(<) $(1) ; }\n",
        "  Echo $(Lib_$(Platform)) $(out[1]) ;\n",
        "}\n",
        "actions Link\n",
        "{\n",
        "  $(LINK) -o $(<) $(>)\n",
        "  $(STRIP) $(<)\n",
        "}\n",
        "include $(Root)/rules.jam ;\n",
        "$(Selected) on app = x ;\n",
    ));

    assert_eq!(
        reads(&raw),
        [
            (SymbolId(1), "OutDir", 4),
            (SymbolId(1), "Flags", 5),
            (SymbolId(1), "Platform", 6),
            (SymbolId(2), "LINK", 10),
            (SymbolId(2), "STRIP", 11),
            (FILE_SCOPE, "Root", 13),
            (FILE_SCOPE, "Selected", 14),
        ]
    );
}
