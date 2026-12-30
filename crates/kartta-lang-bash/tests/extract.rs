//! What a Bash file extracts to from its bytes alone: its symbols, the calls its functions make, and the directives
//! its `source` commands leave for the resolver; and where the doc comment above a definition starts.
#![expect(
    clippy::panic,
    reason = "clippy's allow-panic-in-tests covers #[test] functions and #[cfg(test)] modules, and the lookup \
              helpers of an integration test crate are neither; a failed lookup is the assertion"
)]

use kartta_lang::{
    Access, FILE_SCOPE, Language, RawExtraction, Receiver, Symbol, SymbolId, SymbolKind,
};
use kartta_lang_bash::Bash;

const SAMPLE: &[u8] = br#"#!/usr/bin/env bash

TOP_LEVEL="value"
export EXPORTED_VAR="x"
declare -r CONST_VAR=5
alias gs='git status'

greet() {
    local name="$1"
    echo "hello $name"
}

deploy() {
    greet "world"
    rsync -a ./src/ ./dst/
}

greet "startup"
"#;

fn extract(source: &[u8]) -> RawExtraction {
    Bash::new().extract(source)
}

fn names(raw: &RawExtraction) -> Vec<&str> {
    raw.symbols
        .iter()
        .map(|symbol| symbol.name.as_str())
        .collect()
}

fn named<'r>(raw: &'r RawExtraction, name: &str) -> &'r Symbol {
    raw.symbols
        .iter()
        .find(|symbol| symbol.name == name)
        .unwrap_or_else(|| panic!("no symbol {name}"))
}

fn id_of(raw: &RawExtraction, name: &str) -> SymbolId {
    let at = raw
        .symbols
        .iter()
        .position(|symbol| symbol.name == name)
        .unwrap_or_else(|| panic!("no symbol {name}"));
    SymbolId(u32::try_from(at).unwrap_or(u32::MAX))
}

fn specs(raw: &RawExtraction) -> Vec<&str> {
    raw.directives
        .iter()
        .map(|directive| directive.spec.as_str())
        .collect()
}

#[test]
fn top_level_globals_aliases_and_functions_are_symbols_in_source_order() {
    let raw = extract(SAMPLE);

    assert_eq!(
        names(&raw),
        [
            "TOP_LEVEL",
            "EXPORTED_VAR",
            "CONST_VAR",
            "gs",
            "greet",
            "deploy"
        ]
    );
    assert_eq!(named(&raw, "TOP_LEVEL").kind, SymbolKind::Variable);
    assert_eq!(named(&raw, "EXPORTED_VAR").kind, SymbolKind::Variable);
    let greet = named(&raw, "greet");
    assert_eq!(
        (greet.kind, greet.exported, greet.owner.as_deref()),
        (SymbolKind::Function, true, None)
    );
    assert_eq!(greet.qualified_name, "greet");
    assert!(raw.symbols.iter().all(|symbol| symbol.exported));
}

#[test]
fn an_alias_defines_a_function_and_is_no_call() {
    let raw = extract(SAMPLE);

    assert_eq!(named(&raw, "gs").kind, SymbolKind::Function);
    assert!(raw.calls.iter().all(|call| call.callee != "alias"));
}

#[test]
fn a_quoted_alias_definition_names_what_its_quotes_hold() {
    let raw = extract(
        b"alias 'drm!'='docker rm -f'\nalias \"whole=ls -l\"\nalias q'uot'\"ed\"=ls e=$EDITOR ..='cd ..' \\ls=ls\n",
    );

    assert_eq!(names(&raw), ["drm!", "whole", "quoted", "e", "..", "ls"]);
}

#[test]
fn an_alias_whose_name_no_command_can_spell_is_no_symbol_and_no_call() {
    let raw = extract(
        br#"alias -g '${1+"$@"}'='"$@"'
alias 'a b'=ls 'a/b'=ls
alias "$name=$command" "${prefix}tail=$command" "head$name=ls" $prefix"ls=ls"
"#,
    );

    assert_eq!(names(&raw), Vec::<&str>::new());
    assert!(raw.calls.is_empty(), "{:?}", raw.calls);
}

#[test]
fn a_bare_alias_lookup_stays_a_call() {
    let raw = extract(b"run() {\n    alias ll\n}\n");

    assert!(raw.calls.iter().any(|call| call.callee == "alias"));
}

#[test]
fn a_function_local_assignment_is_no_symbol() {
    let raw = extract(SAMPLE);

    assert!(raw.symbols.iter().all(|symbol| symbol.name != "name"));
}

#[test]
fn declare_defines_a_global_only_at_the_top_of_the_script() {
    let raw =
        extract(b"declare -r TOP=1\nsetup() {\n    declare -r inner=2\n    local also=3\n}\n");

    assert_eq!(names(&raw), ["TOP", "setup"]);
}

#[test]
fn an_assignment_in_a_top_level_compound_command_is_a_global_and_a_command_prefix_is_not() {
    let raw = extract(
        b"if [ -z \"$MODE\" ]; then\n    MODE=default\nfi\nfor f in a b; do COUNT=1; done\n\
          LANG=C sort file\nrun() {\n    if true; then INNER=1; fi\n}\n",
    );

    assert_eq!(names(&raw), ["MODE", "COUNT", "run"]);
}

#[test]
fn each_variable_of_a_line_that_sets_several_and_runs_nothing_is_a_global() {
    for (source, expected, calls) in [
        (
            "x=0\na=1 b=2\nls x\nlast=1\n",
            vec!["x", "a", "b", "last"],
            vec!["ls"],
        ),
        (
            "one=1\nfive=5 six=6 seven=7\nexport e1=1 e2=2\ntwo=2\n",
            vec!["one", "five", "six", "seven", "e1", "e2", "two"],
            vec![],
        ),
        (
            "x=0\na= b=$(id) # why\n\n# more\n[ -n \"$x\" ] && run\n",
            vec!["x", "a", "b"],
            vec!["id", "run"],
        ),
        (
            "x=0\na=1 b=2\nc=3\nd=4 \\\n  e=5\nf=6 \\\n  g=7 ls\n",
            vec!["x", "a", "b", "c", "d", "e"],
            vec!["ls"],
        ),
        ("x=0\r\na=1 b=2\r\nls\r\n", vec!["x", "a", "b"], vec!["ls"]),
        ("x=0\na=1 b=2\n\\ls\n", vec!["x", "a", "b"], vec!["ls"]),
        ("x=0\na=1 b=2\n  \\ls\n", vec!["x", "a", "b"], vec!["ls"]),
        (
            "x=0\na=1 b=2 # why\n\n# more\n\\ls\n",
            vec!["x", "a", "b"],
            vec!["ls"],
        ),
        (
            "x=0\na=1 b=2\nif test -n \"$x\"; then run; fi\n",
            vec!["x", "a", "b"],
            vec!["test", "run"],
        ),
        (
            "x=0\na=1 b=2\nfor f in x; do run; done\n",
            vec!["x", "a", "b"],
            vec!["run"],
        ),
        ("a=1 b=2 \\\r\n  ls\r\n", vec![], vec!["ls"]),
        ("x=0\na=1 b=2 ls x\n", vec!["x"], vec!["ls"]),
        ("x=0\na=1 b=2 \\\n  ls x\n", vec!["x"], vec!["ls"]),
    ] {
        let raw = extract(source.as_bytes());

        assert_eq!(names(&raw), expected, "{source}");
        let lines: Vec<&str> = source.lines().collect();
        assert!(
            raw.symbols.iter().all(
                |symbol| lines[symbol.line as usize - 1].contains(&format!("{}=", symbol.name))
            ),
            "{source}"
        );
        let commands: Vec<&str> = raw.calls.iter().map(|call| call.callee.as_str()).collect();
        assert_eq!(commands, calls, "{source}");
    }
}

#[test]
fn a_command_is_a_call_from_the_function_around_it() {
    let raw = extract(SAMPLE);
    let deploy = id_of(&raw, "deploy");

    let greet = raw
        .calls
        .iter()
        .find(|call| call.callee == "greet" && call.site_of == deploy)
        .expect("greet inside deploy");
    let rsync = raw
        .calls
        .iter()
        .find(|call| call.callee == "rsync")
        .expect("rsync");

    assert_eq!(greet.receiver, None);
    assert_eq!(rsync.site_of, deploy);
}

#[test]
fn a_quoted_command_is_called_by_what_its_quotes_hold() {
    let raw =
        extract(b"\"deploy\" prod\n'gre'\"et\" world\n\"source\" lib/util.sh\n'./my tool' -v\n");

    let commands: Vec<&str> = raw.calls.iter().map(|call| call.callee.as_str()).collect();
    assert_eq!(commands, ["deploy", "greet", "./my tool"]);
    assert_eq!(specs(&raw), ["lib/util.sh"]);
}

#[test]
fn a_command_is_called_by_its_name_without_the_backslashes_that_quote_its_characters() {
    let raw = extract(
        br#"run() {
    \. ./lib.sh
    \deploy prod
    de\ploy prod
    'de\ploy' prod
    "de\ploy" prod
    "cost\$x\\y" 1
    back\\slash
    ./my\ tool -v
    \"x\" 1
    \pre'a\b'c"\d$E"
    "${X:-\$}" run
    "$X " run
}
"#,
    );

    let commands: Vec<&str> = raw.calls.iter().map(|call| call.callee.as_str()).collect();
    assert_eq!(
        commands,
        [
            "deploy",
            "deploy",
            r"de\ploy",
            r"de\ploy",
            r"cost$x\y",
            r"back\slash",
            "./my tool",
            r#""x""#,
            r"prea\bc\d$E",
            r"${X:-\$}",
            "$X ",
        ]
    );
    assert_eq!(specs(&raw), ["./lib.sh"]);
}

#[test]
fn a_line_that_starts_with_a_backslash_is_a_command_of_its_own() {
    let raw = extract(
        b"mkdir -p \"$DIR\"\n\n\\. ./lib.sh\nMODE=\\fast\n\\deploy prod\nif \\ready; then\n\\deploy; fi\n\
          cp a \\\n\\*.c\n\\\"x\\\" 1\nlast\n",
    );

    let commands: Vec<(&str, u32)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.line))
        .collect();
    assert_eq!(
        commands,
        [
            ("mkdir", 1),
            ("deploy", 5),
            ("ready", 6),
            ("deploy", 7),
            ("cp", 8),
            ("last", 11)
        ]
    );
    assert_eq!(specs(&raw), ["./lib.sh"]);
    assert_eq!(names(&raw), ["MODE"]);
}

#[test]
fn a_function_keeps_its_calls_where_a_line_of_its_body_starts_with_a_backslash() {
    for (line, calls) in [
        ("\\deploy x", vec![("deploy", 2)]),
        ("mkdir a\n\\deploy x", vec![("mkdir", 2), ("deploy", 3)]),
        ("\\if x", vec![("if", 2)]),
        ("mkdir a\n\\if x", vec![("mkdir", 2)]),
    ] {
        let source = format!("run() {{\n{line}\n}}\nrun\n");
        let raw = extract(source.as_bytes());

        assert_eq!(names(&raw), ["run"], "{source}");
        let run = id_of(&raw, "run");
        let made: Vec<(&str, u32)> = raw
            .calls
            .iter()
            .filter(|call| call.site_of == run)
            .map(|call| (call.callee.as_str(), call.line))
            .collect();
        assert_eq!(made, calls, "{source}");
        assert!(
            raw.calls
                .iter()
                .any(|call| call.callee == "run" && call.site_of == FILE_SCOPE),
            "{source}"
        );
    }
}

#[test]
fn a_command_whose_name_the_script_computes_is_a_call_of_the_expansion_without_its_quotes() {
    let raw = extract(
        br#"run() {
    "${DOCKER[@]}" version
    $CC -o tool tool.c
    "$DIR"/bin/tool
    ./build-"$ARCH".sh
    "$@"
}
"#,
    );
    let run = id_of(&raw, "run");

    let commands: Vec<(&str, SymbolId)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.site_of))
        .collect();
    assert_eq!(
        commands,
        [
            ("${DOCKER[@]}", run),
            ("$CC", run),
            ("$DIR/bin/tool", run),
            ("./build-$ARCH.sh", run),
            ("$@", run),
        ]
    );
}

#[test]
fn a_command_outside_every_function_is_made_from_file_scope() {
    let raw = extract(SAMPLE);

    assert!(
        raw.calls
            .iter()
            .any(|call| call.callee == "greet" && call.site_of == FILE_SCOPE)
    );
}

#[test]
fn a_command_before_the_first_definition_is_a_call_from_file_scope() {
    let raw = extract(b"echo early\nrun() {\n    :\n}\n");

    assert!(
        raw.calls
            .iter()
            .any(|call| call.callee == "echo" && call.site_of == FILE_SCOPE)
    );
}

#[test]
fn a_command_substitution_opens_no_scope() {
    let raw = extract(b"build() {\n    out=$(compile src)\n}\n");
    let build = id_of(&raw, "build");

    let callers: Vec<SymbolId> = raw
        .calls
        .iter()
        .filter(|call| call.callee == "compile")
        .map(|call| call.site_of)
        .collect();
    assert_eq!(callers, [build]);
}

#[test]
fn source_and_dot_leave_directives_and_no_calls() {
    let raw = extract(b"anchor() { :; }\nsource lib/present.sh\n. lib/absent.sh\n");

    assert_eq!(specs(&raw), ["lib/present.sh", "lib/absent.sh"]);
    assert!(
        raw.calls
            .iter()
            .all(|call| call.callee != "source" && call.callee != ".")
    );
}

#[test]
fn a_source_before_any_definition_still_leaves_its_directive() {
    let raw = extract(b"source lib/util.sh\n");

    assert_eq!(specs(&raw), ["lib/util.sh"]);
}

#[test]
fn a_literal_tail_after_an_expansion_is_salvaged() {
    let raw = extract(
        b"anchor() { :; }\nsource \"$DIR/lib/x.sh\"\nsource $ROOT/lib/y.sh\nsource 'lib/raw.sh'\n",
    );

    assert_eq!(specs(&raw), ["lib/x.sh", "lib/y.sh", "lib/raw.sh"]);
}

#[test]
fn a_tail_after_leading_expansions_names_a_file_and_an_interior_expansion_names_nothing() {
    let raw = extract(
        b"anchor() { :; }\nsource \"$DIR\"/lib/q.sh\nsource \"$A$B/lib/two.sh\"\n\
          source \"prefix$DIR/lib/x.sh\"\nsource prefix$DIR/lib/y.sh\nsource \"$DIR/a/$NAME/z.sh\"\n",
    );

    assert_eq!(specs(&raw), ["lib/q.sh", "lib/two.sh"]);
}

#[test]
fn a_specifier_computed_at_run_time_alone_names_nothing() {
    let raw =
        extract(b"anchor() { :; }\nsource $CONFIG\nsource \"$ONLY_VAR\"\nsource $'lib/c.sh'\n");

    assert_eq!(specs(&raw), Vec::<&str>::new());
    assert!(raw.calls.iter().all(|call| call.callee != "source"));
}

#[test]
fn only_a_top_level_main_function_is_the_entry_point() {
    let raw = extract(
        b"outer() {\n    main() {\n        :\n    }\n}\n\n\
          main() {\n    helper\n}\n\n\
          helper() {\n    :\n}\n",
    );
    let mains: Vec<&Symbol> = raw
        .symbols
        .iter()
        .filter(|symbol| symbol.name == "main")
        .collect();

    assert_eq!(mains.len(), 2);
    assert!(!mains[0].flags.is_entry());
    assert!(mains[1].flags.is_entry());
    assert!(!named(&raw, "helper").flags.is_entry());
}

#[test]
fn a_main_variable_or_alias_is_no_entry_point() {
    let variable = extract(b"main=\"value\"\n");
    let alias = extract(b"alias main='echo hi'\n");

    assert_eq!(named(&variable, "main").kind, SymbolKind::Variable);
    assert!(!named(&variable, "main").flags.is_entry());
    assert_eq!(named(&alias, "main").kind, SymbolKind::Function);
    assert!(!named(&alias, "main").flags.is_entry());
}

#[test]
fn a_marker_in_the_opening_comments_marks_every_symbol_generated() {
    for source in [
        b"#!/usr/bin/env bash\n# @generated by codegen\n\nrun() {\n    :\n}\n".as_slice(),
        b"#!/usr/bin/env bash\n# DO NOT EDIT - regenerate with make\n\nrun() {\n    :\n}\n",
        b"# Generated by protoc\nrun() {\n    :\n}\n",
        b"\xEF\xBB\xBF# @generated\nrun() {\n    :\n}\n",
    ] {
        let raw = extract(source);

        assert_eq!(raw.symbols.len(), 1);
        assert!(raw.symbols.iter().all(|symbol| symbol.flags.is_generated()));
    }
}

#[test]
fn an_ordinary_header_a_late_marker_or_a_quoted_one_marks_nothing() {
    for source in [
        b"#!/usr/bin/env bash\n# A plain deploy script.\n\nrun() {\n    :\n}\n".as_slice(),
        b"run() {\n    # @generated\n    :\n}\n",
        b"# a `@generated` / `DO NOT EDIT` marker\nf() { :; }\n",
    ] {
        let raw = extract(source);

        assert_eq!(raw.symbols.len(), 1);
        assert!(
            raw.symbols
                .iter()
                .all(|symbol| !symbol.flags.is_generated())
        );
    }
}

#[test]
fn a_zsh_expansion_changes_no_function_around_it() {
    for expansion in [
        r#""${lines[(r)* ${(b)ref}]%% *}""#,
        r#""${lines[(I)$ref]}""#,
        "${+commands[fetch]}",
        "${(s.:.)${ref#*/}:h}",
        "${^ref}",
        "${~ref}",
        "${:-%x}",
        r"${(j:\}(:)ref}",
        "${${ref%/}/(a|b)/c}",
    ] {
        let raw = extract(
            format!(
                "head_of() {{\n  local -a lines=(\"$@\")\n  REPLY={expansion}\n}}\n\n\
                 update() {{\n  head_of \"$1\"\n}}\n"
            )
            .as_bytes(),
        );

        let functions: Vec<(&str, u32, u32)> = raw
            .symbols
            .iter()
            .map(|symbol| (symbol.name.as_str(), symbol.line, symbol.end_line))
            .collect();
        assert_eq!(
            functions,
            [("head_of", 1, 4), ("update", 6, 8)],
            "{expansion}"
        );
        let calls: Vec<(&str, SymbolId, u32)> = raw
            .calls
            .iter()
            .map(|call| (call.callee.as_str(), call.site_of, call.line))
            .collect();
        assert_eq!(
            calls,
            [("head_of", id_of(&raw, "update"), 7)],
            "{expansion}"
        );
    }
}

#[test]
fn the_commands_a_zsh_expansion_runs_are_calls_and_its_text_stays_as_written() {
    let raw = extract(
        br#"run() {
  remote=${"$(remote_of "$1")":-origin}
  lines=("${(@f)$(
    list_all $(mode_of "$1")
  )}")
  ${(z)EDITOR} file
  . "${(%):-%x}/lib/x.sh"
}
eval name=\${$(name_of "$1")}
first=1 second=2
last
"#,
    );
    let run = id_of(&raw, "run");

    let calls: Vec<(&str, SymbolId, u32)> = raw
        .calls
        .iter()
        .map(|call| (call.callee.as_str(), call.site_of, call.line))
        .collect();
    assert_eq!(
        calls,
        [
            ("remote_of", run, 2),
            ("list_all", run, 4),
            ("mode_of", run, 4),
            ("${(z)EDITOR}", run, 6),
            ("eval", FILE_SCOPE, 9),
            ("name_of", FILE_SCOPE, 9),
            ("last", FILE_SCOPE, 11),
        ]
    );
    assert_eq!(names(&raw), ["run", "first", "second"]);
    assert_eq!(specs(&raw), ["lib/x.sh"]);
}

#[test]
fn text_that_only_looks_like_a_zsh_expansion_hides_no_command() {
    for (line, calls) in [
        ("echo '${+x'; run; echo '}'", vec!["echo", "run", "echo"]),
        (r"echo \${+x; run; echo }", vec!["echo", "run", "echo"]),
        (
            "echo \"${(k)$(printf ')'; run)}\"",
            vec!["echo", "printf", "run"],
        ),
        (
            r#"echo "${(k)$(printf "\")$(id ")")"; run)}""#,
            vec!["echo", "printf", "id", "run"],
        ),
        (r"echo ${:-\{}; run", vec!["echo", "run"]),
        ("echo \"${:-{}\"; run", vec!["echo", "run"]),
    ] {
        let source = format!("f() {{ {line}; }}\ng() {{ f; }}\necho \"${{ echo hi; }}\"\n");
        let raw = extract(source.as_bytes());

        assert_eq!(names(&raw), ["f", "g"], "{source}");
        let f = id_of(&raw, "f");
        let made: Vec<&str> = raw
            .calls
            .iter()
            .filter(|call| call.site_of == f)
            .map(|call| call.callee.as_str())
            .collect();
        assert_eq!(made, calls, "{source}");
    }
}

#[test]
fn bash_claims_its_extensions_in_any_case() {
    let bash = Bash::new();

    assert!(bash.claims("deploy.sh"));
    assert!(bash.claims("scripts/Run.BASH"));
    assert!(!bash.claims("notes.md"));
    assert!(!bash.claims("sh"));
}

#[test]
fn the_fingerprint_names_the_crate_and_stays_put() {
    let first = Bash::new().fingerprint().to_vec();

    assert!(first.starts_with(b"kartta-lang-bash "));
    assert_eq!(Bash::new().fingerprint(), first.as_slice());
}

const DOCUMENTED: &str = "set -e

# Parses.
# Fails on nothing.
parse() {
  :
}
echo done
after() { :; }
";

fn doc_line(name: &str) -> u32 {
    let lines: Vec<&[u8]> = DOCUMENTED.lines().map(str::as_bytes).collect();
    let line = named(&extract(DOCUMENTED.as_bytes()), name).line;
    Bash::new().doc_comments().first_line(&lines, line)
}

#[test]
fn hash_comments_directly_above_a_function_document_it() {
    assert_eq!(doc_line("parse"), 3);
    assert_eq!(doc_line("after"), 9);
}

#[test]
fn a_trap_handler_and_a_completer_named_as_a_word_are_uses() {
    let raw = extract(
        br#"cleanup() { rm -f "$tmp"; }
_tool() { COMPREPLY=(); }
setup() {
  trap 'cleanup' INT
}
trap cleanup EXIT
trap 'rm -f "$tmp"' TERM
trap - EXIT
complete -o default -F _tool tool
trap "cleanup" HUP
trap "$on_exit" USR1
"#,
    );

    let commands: Vec<&str> = raw.calls.iter().map(|call| call.callee.as_str()).collect();
    assert_eq!(
        commands,
        [
            "rm", "trap", "trap", "trap", "trap", "complete", "trap", "trap"
        ]
    );
    let uses: Vec<(&str, SymbolId, u32)> = raw
        .uses
        .iter()
        .map(|used| {
            assert_eq!(
                (&used.receiver, used.access),
                (&Receiver::Bare, Access::Read),
                "{used:?}"
            );
            (used.name.as_str(), used.site_of, used.line)
        })
        .collect();
    assert_eq!(
        uses,
        [
            ("cleanup", id_of(&raw, "setup"), 4),
            ("cleanup", FILE_SCOPE, 6),
            ("_tool", FILE_SCOPE, 9),
            ("cleanup", FILE_SCOPE, 10),
        ]
    );
}

#[test]
fn an_expansion_or_an_assignment_of_a_variable_is_no_use_of_it() {
    let raw = extract(b"LOG=/tmp/log\nrun() {\n  echo \"$LOG\" >> \"${LOG}\"\n  LOG=other\n}\n");

    assert!(
        raw.symbols
            .iter()
            .any(|symbol| symbol.kind == SymbolKind::Variable && symbol.name == "LOG"),
        "{:?}",
        names(&raw)
    );
    assert!(raw.uses.is_empty(), "{:?}", raw.uses);
    assert_eq!(
        Bash::new().conventions().unrecorded_data,
        [SymbolKind::Variable]
    );
}

#[test]
fn a_command_after_an_assignment_takes_the_line_of_its_name() {
    let raw = extract(b"multi() {\n  LANG=C \\\n    stage\n}\n");

    let lines: Vec<(&str, u32)> = (raw.calls.iter())
        .map(|call| (call.callee.as_str(), call.line))
        .collect();
    assert_eq!(lines, [("stage", 3)]);
}
