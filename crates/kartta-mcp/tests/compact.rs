//! The compact tool set, served under `KARTTA_TOOLS=compact`, driven over stdio as an agent's client drives it.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and an integration test crate is built \
              without cfg(test), so the client's helpers fail the test by a failed expectation"
)]

#[expect(
    dead_code,
    reason = "the helpers serve every test crate, and this one calls some of them"
)]
mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use common::{Client, go_module, read_from, rooted};

/// The most bytes the compact `tools/list` result takes, as compact JSON, for the whole set once it is complete.
const LIST_BYTES: usize = 5 * 1024;
/// The most characters the compact instructions hold.
const INSTRUCTIONS_CHARACTERS: usize = 2000;

/// The server with `arguments`, serving the compact set.
fn compact(arguments: &[&Path]) -> Client {
    Client::serving(Some("compact"), arguments)
}

/// The tools the server lists.
fn tools(client: &mut Client) -> Vec<Value> {
    client.request("tools/list", &json!({}))["tools"]
        .as_array()
        .expect("a tool list")
        .clone()
}

/// The compact `glob` answer for `arguments` read from `root`, past the line that names it.
fn glob(client: &mut Client, root: &Path, arguments: &Value) -> String {
    read_from(&client.answer("glob", arguments), root).to_owned()
}

/// Polls the compact `index_stats` until no root it lists is building.
fn built(client: &mut Client) -> String {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let answer = client.answer("index_stats", &json!({}));
        if !answer.contains(": building") {
            return answer;
        }
        assert!(Instant::now() < deadline, "still building: {answer}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_compact_set_lists_its_tools_loaded_upfront_and_read_only_within_its_budget() {
    let mut client = compact(&[]);

    let listed = tools(&mut client);
    let marked: Vec<String> = listed
        .iter()
        .map(|tool| format!("{} {} {}", tool["name"], tool["annotations"], tool["_meta"]))
        .collect();
    let bytes = json!({"tools": listed}).to_string().len();

    assert_eq!(
        marked,
        [
            r#""find_call_path" {"readOnlyHint":true} {"anthropic/alwaysLoad":true}"#,
            r#""find_usages" {"readOnlyHint":true} {"anthropic/alwaysLoad":true}"#,
            r#""glob" {"readOnlyHint":true} {"anthropic/alwaysLoad":true}"#,
            r#""grep" {"readOnlyHint":true} {"anthropic/alwaysLoad":true}"#,
            r#""index_stats" {"readOnlyHint":true} {"anthropic/alwaysLoad":true}"#,
            r#""read_definitions" {"readOnlyHint":true} {"anthropic/alwaysLoad":true}"#,
        ]
    );
    assert!(bytes <= LIST_BYTES, "tools/list takes {bytes} bytes");
    assert!(
        client.instructions.chars().count() <= INSTRUCTIONS_CHARACTERS,
        "the instructions take {} characters",
        client.instructions.chars().count()
    );
}

#[test]
fn compact_index_stats_refreshes_a_named_index_with_the_watch_off() {
    let tree = common::tree(&[("a.go", "package a\n")]);
    let mut command = Client::command(&[], "off");
    command.env("KARTTA_TOOLS", "compact");
    let mut client = Client::launch(command);
    let args = json!({"root": tree.path(), "pattern": "*.go"});
    let before = glob(&mut client, tree.path(), &args);
    std::fs::write(tree.path().join("b.go"), "package a\n").expect("add a file");

    let missing = client.answer("index_stats", &json!({"refresh": true}));
    assert!(missing.contains("pass root"), "{missing}");
    for request in [
        json!({"root": tree.path()}),
        json!({"root": tree.path(), "refresh": false}),
        json!({"root": tree.path(), "refresh": "true"}),
    ] {
        let listed = client.answer("index_stats", &request);
        assert!(listed.contains(": built, 1 file, watch off:"), "{listed}");
    }
    assert_eq!(glob(&mut client, tree.path(), &args), before);

    let stats = client.answer(
        "index_stats",
        &json!({"root": tree.path(), "refresh": true}),
    );
    let after = glob(&mut client, tree.path(), &args);

    assert_eq!(before, "== *.go\na.go");
    assert_eq!(after, "== *.go\na.go\nb.go");
    assert!(stats.contains(": built, 2 files, watch off:"), "{stats}");
    assert!(stats.ends_with("\nrefreshed, 0 errors"), "{stats}");
}

#[test]
fn an_edit_that_keeps_the_size_marks_the_file_in_each_answer_that_shows_its_lines() {
    let code = "def alpha():\n    return beta()\n\n\ndef beta():\n    return gamma()\n\n\ndef gamma():\n    return 1\n";
    let tree = common::tree(&[("a.py", code), ("b.py", "def delta():\n    return 2\n")]);
    let mut command = Client::command(&[tree.path()], "off");
    command.env("KARTTA_TOOLS", "compact");
    let mut client = Client::launch(command);
    let asked = [
        ("find_call_path", json!({"from": "alpha", "to": "gamma"})),
        ("find_usages", json!({"name": "beta"})),
        ("read_definitions", json!({"name": "alpha"})),
        ("grep", json!({"pattern": "return"})),
    ];
    let mut answers = || {
        asked
            .each_ref()
            .map(|(tool, arguments)| client.answer(tool, arguments))
    };

    let before = answers();
    // constraint: a filesystem may give two writes within one tick of its clock the same time
    std::thread::sleep(Duration::from_millis(50));
    std::fs::write(
        tree.path().join("a.py"),
        code.replace("beta()\n\n", "zeta()\n\n"),
    )
    .expect("the file is written");
    let [path, usages, definitions, grep] = answers();

    for answer in before {
        assert!(!answer.contains("changed since"), "{answer}");
    }
    assert!(
        path.contains("\n  2 - the file changed since it was indexed\n"),
        "{path}"
    );
    assert!(
        usages.contains("\na.py (changed since indexed)\n"),
        "{usages}"
    );
    assert!(
        definitions
            .contains(" - its file changed since it was indexed, so these lines may have moved"),
        "{definitions}"
    );
    assert!(
        grep.contains("\na.py (changed since indexed)\n") && grep.contains("\nb.py\n"),
        "{grep}"
    );
}

#[test]
fn the_compact_index_stats_lists_each_root_in_plain_lines() {
    let tree = go_module();
    let mut client = compact(&[tree.path()]);

    let listed = rooted(&built(&mut client), tree.path());
    let named = client.answer("index_stats", &json!({"root": tree.path()}));

    assert_eq!(
        listed,
        "<root> (default): built, 4 files, watch on\n  go: 2 files, 5 symbols"
    );
    assert_eq!(rooted(&named, tree.path()), listed);
}

#[test]
fn the_compact_index_stats_counts_the_files_a_graph_claims_and_holds_no_record_of() {
    let tree = common::tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        ("a.go", "package app\n\nfunc A() {}\n"),
        ("x.go", "\0\0\0"),
        ("y.go", "\0\0"),
    ]);
    let mut client = compact(&[tree.path()]);

    let answer = built(&mut client);

    assert!(
        answer.ends_with(", 2 binary or unreadable files left out"),
        "{answer}"
    );
}

#[test]
fn the_compact_index_stats_names_a_root_it_does_not_hold_and_one_that_is_not_absolute() {
    let tree = go_module();
    let mut client = compact(&[]);

    let nothing = client.call("index_stats", &json!({}));
    let unheld = client.call("index_stats", &json!({"root": tree.path()}));
    let relative = client.call("index_stats", &json!({"root": "app"}));

    assert!(!nothing.is_error && !unheld.is_error && !relative.is_error);
    assert_eq!(
        nothing.text,
        "no repository is indexed - a call indexes the repository it answers for on first use"
    );
    assert_eq!(
        rooted(&unheld.text, tree.path()),
        "<root>: not indexed - a call that names a path in it, or root, indexes it"
    );
    assert_eq!(
        relative.text,
        "root \"app\" is not an absolute path - pass a repository's absolute path, or leave root out to list every \
         repository held"
    );
}

#[test]
fn the_compact_index_stats_names_why_a_build_failed() {
    let gone = tempfile::tempdir().expect("a temporary directory");
    let root = gone.path().join("gone");
    let mut client = compact(&[Path::new(&root)]);

    let answer = built(&mut client);

    assert!(
        rooted(&answer, &root).starts_with("<root> (default): failed: "),
        "{answer}"
    );
    assert!(
        answer.ends_with(" - a call that names it builds it again"),
        "{answer}"
    );
}

#[test]
fn glob_answers_a_section_per_pattern_for_a_glob_a_name_and_a_directory() {
    let tree = go_module();
    let mut client = compact(&[tree.path()]);

    let answer = client.call(
        "glob",
        &json!({"pattern": ["**/*.go", "service", "pkg/", ".", "src/[", "gone/"]}),
    );

    assert!(!answer.is_error);
    assert_eq!(
        read_from(&answer.text, tree.path()),
        "== **/*.go\ncmd/app/main.go\npkg/service.go\n\n\
         == service\npkg/service.go\n\n\
         == pkg/\npkg/service.go\n\n\
         == .\nREADME.md\ncmd/ (2 entries)\ngo.mod\npkg/ (1 entry)\n\n\
         == src/[\ninvalid glob \"src/[\": unclosed character class; missing ']'\n\n\
         == gone/\nnothing is indexed at \"gone\" - the index holds no ignored path unless git tracks it, nor one \
         made since it last read the tree; no indexed path is near it"
    );
}

#[test]
fn glob_reads_its_patterns_under_path_and_lists_path_when_it_names_no_pattern() {
    let tree = go_module();
    let mut client = compact(&[tree.path()]);

    let under = glob(
        &mut client,
        tree.path(),
        &json!({"path": "cmd", "patterns": "[\"**/*.go\", \"app/\"]"}),
    );
    let beside = glob(
        &mut client,
        tree.path(),
        &json!({"path": "cm", "pattern": "cmd/**/*.go"}),
    );
    let listed = glob(&mut client, tree.path(), &json!({"dir": "./cmd/app/"}));
    let alone = glob(&mut client, tree.path(), &json!({"path": "cmd/app"}));
    let top = glob(&mut client, tree.path(), &json!({"path": "."}));
    let here = glob(
        &mut client,
        tree.path(),
        &json!({"path": "cmd", "pattern": "./"}),
    );
    let missing = client.call("glob", &json!({"pattern": 7}));
    let schema = tools(&mut client)
        .into_iter()
        .find(|tool| tool["name"] == "glob")
        .expect("glob is listed")["inputSchema"]
        .clone();

    assert_eq!(
        under,
        "== **/*.go\ncmd/app/main.go\n\n== app/\ncmd/app/main.go"
    );
    assert_eq!(listed, "== cmd/app/\ncmd/app/main.go");
    assert_eq!(alone, listed);
    assert_eq!(
        top,
        "== ./\nREADME.md\ncmd/ (2 entries)\ngo.mod\npkg/ (1 entry)"
    );
    assert_eq!(here, "== ./\ncmd/app/ (1 entry)");
    assert_eq!(schema.get("required"), None, "{schema}");
    assert_eq!(beside, "== cmd/**/*.go\nno file matches");
    assert!(!missing.is_error);
    assert_eq!(
        missing.text,
        "glob needs pattern, globs as **/*.ts, file names or a directory ending in / to list, or path alone, a \
         directory to list"
    );
}

#[test]
fn glob_lists_the_directories_a_glob_ending_in_a_slash_selects() {
    let tree = common::tree(&[
        ("packages/a/x.ts", ""),
        ("packages/b/y.ts", ""),
        ("packages/b/sub/z.ts", ""),
        ("other/c/w.ts", ""),
    ]);
    let mut client = compact(&[tree.path()]);

    let answer = glob(
        &mut client,
        tree.path(),
        &json!({"pattern": ["packages/*/", "*/", "**/sub/", "zzz*/"]}),
    );
    let under = glob(
        &mut client,
        tree.path(),
        &json!({"path": "packages", "pattern": "*/"}),
    );

    assert_eq!(
        answer,
        "== packages/*/\npackages/a/\npackages/b/\n\n\
         == */\nother/\npackages/\n\n\
         == **/sub/\npackages/b/sub/\n\n\
         == zzz*/\nno directory matches"
    );
    assert_eq!(under, "== */\npackages/a/\npackages/b/");
}

#[test]
fn glob_counts_the_directories_its_cap_leaves_out() {
    let files: Vec<(String, &str)> = (0..160).map(|at| (format!("d/{at:03}/x"), "")).collect();
    let named: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), *text))
        .collect();
    let tree = common::tree(&named);
    let mut client = compact(&[tree.path()]);

    let answer = glob(&mut client, tree.path(), &json!({"pattern": "d/*/"}));
    let (listed, cut) = answer.rsplit_once('\n').expect("a counted cut");

    assert_eq!(listed.lines().nth(1), Some("d/000/"));
    assert_eq!(listed.lines().count() - 1, 150);
    assert_eq!(
        cut,
        "(150 of 160 directories, in path order - narrow the pattern)"
    );
}

#[test]
fn glob_reads_a_file_name_sent_as_query() {
    let tree = go_module();
    let mut client = compact(&[tree.path()]);

    let answer = glob(
        &mut client,
        tree.path(),
        &json!({"query": "service", "root": tree.path()}),
    );

    assert_eq!(answer, "== service\npkg/service.go");
}

#[test]
fn glob_quotes_an_entry_that_opens_with_a_parenthesis_once() {
    let tree = common::tree(&[("(odd)/x.txt", "")]);
    let mut client = compact(&[tree.path()]);

    let answer = glob(&mut client, tree.path(), &json!({"pattern": "./"}));

    assert_eq!(answer, "== ./\n\"(odd)\"/ (1 entry)");
}

#[test]
fn glob_answers_eight_patterns_and_names_the_ones_past_them() {
    let tree = go_module();
    let mut client = compact(&[tree.path()]);
    let patterns: Vec<String> = (0..10).map(|at| format!("none{at}/*.go")).collect();

    let answer = client.answer("glob", &json!({"pattern": patterns}));

    assert_eq!(answer.matches("\nno file matches").count(), 8, "{answer}");
    assert!(
        answer.ends_with(
            "\n\n(2 patterns left out - call again with them: \"none8/*.go\", \"none9/*.go\")"
        ),
        "{answer}"
    );
}

#[test]
fn glob_counts_the_patterns_left_out_past_what_their_line_holds() {
    let tree = go_module();
    let mut client = compact(&[tree.path()]);
    let mut patterns: Vec<String> = (0..8).map(|at| format!("none{at}/")).collect();
    patterns.push("tail".to_owned());
    patterns.push("x".repeat(2000));
    patterns.push("end".to_owned());

    let answer = client.answer("glob", &json!({"pattern": patterns}));

    assert!(
        answer.ends_with("\n\n(3 patterns left out - call again with them: \"tail\" and 2 more)"),
        "{answer}"
    );
}

#[test]
fn glob_counts_the_entries_a_cut_directory_leaves_out() {
    let many: Vec<(String, &str)> = (0..201).map(|at| (format!("many/f{at:03}"), "")).collect();
    let long: Vec<(String, &str)> = (0..60)
        .map(|at| (format!("long/{at:02}{}", "n".repeat(118)), ""))
        .collect();
    let files: Vec<(&str, &str)> = many
        .iter()
        .chain(&long)
        .map(|(path, text)| (path.as_str(), *text))
        .collect();
    let tree = common::tree(&files);
    let mut client = compact(&[tree.path()]);

    let capped = client.answer("glob", &json!({"pattern": "many/"}));
    let sized = client.answer("glob", &json!({"pattern": "long/"}));

    assert!(
        capped.ends_with(
            "\nmany/f198\n(199 of the first 199 entries shown, more past the cap of 199; the directory holds 201 \
             at every depth - narrow it with a glob)"
        ),
        "{capped}"
    );
    assert!(
        sized.ends_with(
            "\n(47 of 60 entries shown; the directory holds 60 at every depth - narrow it with a glob)"
        ),
        "{sized}"
    );
}

#[test]
fn glob_counts_what_its_cap_and_its_section_size_leave_out() {
    let long = "n".repeat(60);
    let files: Vec<(String, &str)> = (0..160)
        .map(|at| (format!("many/{long}{at:03}.txt"), ""))
        .collect();
    let named: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), *text))
        .collect();
    let tree = common::tree(&named);
    let mut client = compact(&[tree.path()]);

    let answer = glob(&mut client, tree.path(), &json!({"pattern": "many/*.txt"}));
    let (listed, cut) = answer.rsplit_once('\n').expect("a counted cut");
    let shown = listed.lines().count() - 1;

    assert!(listed.len() <= 6000, "{} bytes", listed.len());
    assert!(shown < 150, "{shown} paths shown");
    assert_eq!(
        cut,
        format!("({shown} of 160 paths, in path order - narrow the pattern)")
    );
}

#[test]
fn a_path_in_another_repository_answers_for_it_under_its_name() {
    let first = go_module();
    let second = common::tree(&[
        (".git", "gitdir: /elsewhere\n"),
        ("lib/util.go", "package lib\n"),
    ]);
    let mut client = compact(&[first.path()]);

    let other = client.answer(
        "glob",
        &json!({"pattern": format!("{}/lib/", second.path().display())}),
    );
    let named = client.answer("glob", &json!({"pattern": "util", "root": second.path()}));
    let own = client.answer(
        "glob",
        &json!({"pattern": format!("{}/*.md", first.path().display())}),
    );
    let relative = client.call("glob", &json!({"pattern": "*", "root": "lib"}));
    let held = rooted(&rooted(&built(&mut client), first.path()), second.path());

    assert_eq!(
        rooted(&other, second.path()),
        "[repository <root>]\n== <root>/lib/\nlib/util.go"
    );
    assert_eq!(
        rooted(&named, second.path()),
        "[repository <root>]\n== util\nlib/util.go"
    );
    assert_eq!(
        read_from(&own, first.path()),
        format!("== {}/*.md\nREADME.md", first.path().display())
    );
    assert!(!relative.is_error);
    assert_eq!(
        relative.text,
        "root \"lib\" is not an absolute path - pass the absolute path of a repository or a git worktree"
    );
    assert_eq!(
        held,
        "<root> (default): built, 4 files, watch on\n  go: 2 files, 5 symbols\n<root>: built, 1 file, watch on\n  \
         go: 1 file, 0 symbols"
    );
}
