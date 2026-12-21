//! The compact `grep`, served under `KARTTA_TOOLS=compact`, driven over stdio as an agent's client drives it.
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

use std::fmt::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use common::{Client, go_module};

/// The line that ends an answer showing a line cut at 1,024 bytes.
const LINE_CUT: &str = "(a line marked [... omitted N bytes] shows at most 1024 of its bytes, and no excerpt shows it \
                        whole: grep shows up to 1024 bytes around each pattern's first match on a line)";

/// A server serving the compact set on one repository, and that repository.
struct Served {
    client: Client,
    root: PathBuf,
}

/// The server on `root`, serving the compact set.
fn compact(root: &Path) -> Served {
    Served {
        client: Client::serving(Some("compact"), &[root]),
        root: root.to_path_buf(),
    }
}

/// What the compact `grep` answers `arguments` past its repository line, failing on a tool error.
fn grep(served: &mut Served, arguments: &Value) -> String {
    let answer = served.client.call("grep", arguments);
    assert!(!answer.is_error, "grep answered an error: {}", answer.text);
    common::read_from(&answer.text, &served.root).to_owned()
}

/// A Go package whose lines sit in two functions and at file scope, each file indented by tabs.
fn package() -> tempfile::TempDir {
    common::tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "pkg/a.go",
            "package pkg\n\nfunc Load() {\n\tname := \"key\"\n\tuse(name)\n}\n\nfunc Save() {\n\tuse(\"key\")\n}\n\n\
             var table = \"key\"\n",
        ),
        ("pkg/b.go", "package pkg\n\nfunc use(s string) {}\n"),
        ("docs/notes.md", "the key is \"key\"\n"),
    ])
}

#[test]
fn grep_answers_a_section_per_pattern_with_the_file_s_lines_under_their_definitions() {
    let tree = package();
    let mut client = compact(tree.path());

    let answer = grep(
        &mut client,
        &json!({"pattern": ["\"key\"", "func use"], "context": 1}),
    );

    assert_eq!(
        answer,
        "== \"\\\"key\\\"\": 4 lines in 2 files\n\
         docs/notes.md\n\
         1:the key is \"key\"\n\
         \n\
         pkg/a.go\n\
         in pkg.Load (3-6)\n\
         3-func Load() {\n\
         4:\tname := \"key\"\n\
         5-\tuse(name)\n\
         --\n\
         in pkg.Save (8-10)\n\
         8-func Save() {\n\
         9:\tuse(\"key\")\n\
         10-}\n\
         11-\n\
         in no named definition\n\
         12:var table = \"key\"\n\
         \n\
         == func use: 1 line in 1 file\n\
         pkg/b.go\n\
         2-\n\
         3:func use(s string) {}"
    );
}

#[test]
fn grep_shows_no_context_unless_asked_and_lists_the_files_alone_when_asked() {
    let tree = package();
    let mut client = compact(tree.path());

    let bare = grep(&mut client, &json!({"pattern": "use\\("}));
    let files = grep(
        &mut client,
        &json!({"patterns": "[\"key\"]", "output_mode": "files_with_matches"}),
    );

    assert_eq!(
        bare,
        "== use\\(: 3 lines in 2 files\npkg/a.go\nin pkg.Load (3-6)\n5:\tuse(name)\nin pkg.Save (8-10)\n\
         9:\tuse(\"key\")\n\npkg/b.go\n3:func use(s string) {}"
    );
    assert_eq!(files, "== key: 2 files\ndocs/notes.md\npkg/a.go");
}

#[test]
fn grep_searches_a_pattern_in_its_own_quotes_without_them_when_no_line_holds_them() {
    let tree = package();
    let mut client = compact(tree.path());

    let answer = grep(
        &mut client,
        &json!({"pattern": "'func Save'", "context": 0}),
    );
    let quoted = grep(&mut client, &json!({"pattern": "'nowhere'"}));

    assert_eq!(
        answer,
        "== 'func Save', matched without its quotes: 1 line in 1 file\npkg/a.go\n8:func Save() {"
    );
    assert_eq!(quoted, "== 'nowhere': no line matches");
}

#[test]
fn grep_answers_a_pattern_it_cannot_read_in_its_section_and_the_others_in_theirs() {
    let tree = package();
    let mut client = compact(tree.path());

    let answer = grep(
        &mut client,
        &json!({"pattern": ["a(", "nowhere.*else", "func Save"], "context": 0}),
    );

    let sections: Vec<&str> = answer.split("\n\n").collect();
    assert_eq!(sections.len(), 3, "{answer}");
    assert!(
        sections[0].starts_with("== a(\nnot a regex the engine reads: "),
        "{answer}"
    );
    assert_eq!(
        sections[1],
        "== nowhere.*else: no line matches - a match never crosses a line, so search the most distinctive part alone"
    );
    assert_eq!(
        sections[2],
        "== func Save: 1 line in 1 file\npkg/a.go\n8:func Save() {"
    );
}

#[test]
fn grep_reads_its_path_and_globs_under_the_names_an_agent_guesses() {
    let tree = package();
    let mut client = compact(tree.path());
    let only = |client: &mut Served, arguments: Value| {
        let answer = grep(client, &arguments);
        let files: Vec<String> = answer.lines().skip(1).map(str::to_owned).collect();
        files.join(" ")
    };
    let files_only = json!("files_with_matches");

    let typed = only(
        &mut client,
        json!({"query": "key", "type": "md", "output_mode": files_only}),
    );
    let under = only(
        &mut client,
        json!({"regex": "key", "dir": "pkg", "glob": "*.go", "output_mode": files_only}),
    );
    let repeated = only(
        &mut client,
        json!({"pattern": "key", "path": "pkg", "glob": "pkg/**/*.go", "output_mode": files_only}),
    );
    let left = only(
        &mut client,
        json!({"pattern": "key", "include": "!**/*.md, !pkg/b.go", "output_mode": files_only}),
    );
    let named_dir = only(
        &mut client,
        json!({"pattern": "key", "globs": ["docs"], "output_mode": files_only}),
    );
    let file = only(
        &mut client,
        json!({"pattern": "key", "path": "./pkg/a.go", "output_mode": files_only}),
    );
    let absolute = only(
        &mut client,
        json!({"pattern": "key", "path": tree.path().join("docs"), "output_mode": files_only}),
    );
    let globbed = only(
        &mut client,
        json!({"pattern": "key", "path": "pkg/*.go", "output_mode": files_only}),
    );
    let folded = only(
        &mut client,
        json!({"pattern": "KEY", "-i": true, "output_mode": files_only}),
    );
    let guessed = only(
        &mut client,
        json!({
            "patterns": "KEY",
            "root": tree.path(),
            "max_results": 50,
            "case_insensitive": true,
            "output_mode": files_only,
        }),
    );

    assert_eq!(typed, "docs/notes.md");
    assert_eq!(under, "pkg/a.go");
    assert_eq!(repeated, under);
    assert_eq!(left, under);
    assert_eq!(named_dir, typed);
    assert_eq!(file, under);
    assert_eq!(absolute, typed);
    assert_eq!(globbed, under);
    assert_eq!(folded, "docs/notes.md pkg/a.go");
    assert_eq!(guessed, folded);
}

#[test]
fn grep_says_in_one_line_why_its_path_and_globs_select_no_file() {
    let tree = package();
    let mut client = compact(tree.path());

    let missing = grep(&mut client, &json!({"pattern": "key", "path": "pkg/c"}));
    let extended = grep(
        &mut client,
        &json!({"pattern": "key", "glob": "**/!(*_test).go"}),
    );
    let elsewhere = grep(
        &mut client,
        &json!({"pattern": "key", "path": "docs", "glob": "*.go"}),
    );
    let nowhere = grep(&mut client, &json!({"pattern": "key", "glob": "*.rs"}));
    let excluded = grep(
        &mut client,
        &json!({"pattern": "key", "path": "docs", "glob": "!*.md"}),
    );
    let unselected = grep(
        &mut client,
        &json!({"pattern": "key", "path": "pkg/a.go", "glob": "*.md"}),
    );
    let broken = grep(&mut client, &json!({"pattern": "key", "glob": "src/["}));

    assert!(
        missing.starts_with("path: nothing is indexed at \"pkg/c\" - "),
        "{missing}"
    );
    assert!(
        missing.ends_with("the nearest the index holds:\npkg"),
        "{missing}"
    );
    assert_eq!(
        extended,
        "glob \"**/!(*_test).go\": the !(..) form is a shell's extended glob, which grep does not read - pass the \
         files to leave out as a glob led by !, as !**/*_test.go"
    );
    assert_eq!(
        elsewhere,
        "path \"docs\" with glob \"*.go\" selects no indexed file - without the path, the globs select 2 files, \
         as pkg/a.go"
    );
    assert_eq!(
        nowhere,
        "glob \"*.rs\" selects no indexed file - the globs select none anywhere in the repository"
    );
    assert_eq!(
        excluded,
        "path \"docs\" with glob \"!*.md\" selects only files the globs led by ! leave out (1 file)"
    );
    assert_eq!(
        unselected,
        "path \"pkg/a.go\" with glob \"*.md\" selects no file - the glob does not select the file path names"
    );
    assert_eq!(
        broken,
        "invalid glob \"src/[\": unclosed character class; missing ']'"
    );
}

#[test]
fn grep_counts_what_its_limit_leaves_unsearched() {
    let files: Vec<(String, String)> = (0..40)
        .map(|at| (format!("many/f{at:02}.txt"), "hit\n".repeat(3)))
        .collect();
    let named: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let tree = common::tree(&named);
    let mut client = compact(tree.path());

    let answer = grep(
        &mut client,
        &json!({"pattern": "hit", "max_results": "4", "output_mode": "files"}),
    );

    assert_eq!(
        answer,
        "== hit: the first 4 files\nmany/f00.txt\nmany/f01.txt\nmany/f02.txt\nmany/f03.txt\n(the limit of 4 files \
         stopped the search with 36 files unsearched, the only other files that can match - raise limit, or narrow \
         with path or glob)"
    );
}

#[test]
fn grep_lists_the_files_up_to_its_limit_whatever_lines_each_holds_when_it_lists_files_alone() {
    let mut files: Vec<(String, String)> = (0..4)
        .map(|at| (format!("db/migrations/m{at}.sql"), "user\n".repeat(40)))
        .collect();
    files.extend((0..30).map(|at| (format!("src/f{at:02}.go"), "user\n".to_owned())));
    let named: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let tree = common::tree(&named);
    let mut client = compact(tree.path());

    let every = grep(
        &mut client,
        &json!({"pattern": "user", "limit": 100, "output_mode": "files_with_matches"}),
    );
    let first = grep(
        &mut client,
        &json!({"pattern": "user", "limit": 10, "output_mode": "files_with_matches"}),
    );

    let paths: Vec<&str> = named.iter().map(|(path, _)| *path).collect();
    assert_eq!(
        every,
        format!("== user: 34 files\n{}", paths.join("\n")),
        "four files of 40 matching lines each spend no more of the limit than a file of one"
    );
    assert_eq!(
        first,
        format!(
            "== user: the first 10 files\n{}\n(the limit of 10 files stopped the search with 24 files unsearched, \
             the only other files that can match - raise limit, or narrow with path or glob)",
            paths[..10].join("\n")
        )
    );
}

#[test]
fn grep_names_the_files_its_budget_left_out_without_a_count_when_it_lists_files_alone() {
    let files: Vec<(String, &str)> = (0..60)
        .map(|at| (format!("d{:02}/f{}.txt", at / 3, at % 3), "hit\nhit\n"))
        .collect();
    let named: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), *text))
        .collect();
    let tree = common::tree(&named);
    let mut command = Client::command(&[tree.path()], "off");
    command
        .env("KARTTA_TOOLS", "compact")
        .env("KARTTA_COMPACT_GREP_BUDGET", "600");
    let mut client = Served {
        client: Client::launch(command),
        root: tree.path().to_path_buf(),
    };

    let answer = grep(
        &mut client,
        &json!({"pattern": "hit", "output_mode": "files_with_matches"}),
    );

    let shown: Vec<String> = (0..36)
        .map(|at| format!("d{:02}/f{}.txt", at / 3, at % 3))
        .collect();
    let named: Vec<String> = (12..16)
        .map(|dir| format!("d{dir}/{{f0.txt, f1.txt, f2.txt}}"))
        .collect();
    assert_eq!(
        answer,
        format!(
            "== hit: 60 files\n{}\nalso in: {} and 12 more files",
            shown.join("\n"),
            named.join(", ")
        )
    );
    assert!(answer.len() <= 600, "{} bytes", answer.len());
}

#[test]
fn grep_names_the_unsearched_files_the_only_ones_that_can_match() {
    let files: Vec<(String, &str)> = (0..11)
        .map(|at| {
            let text = if at < 10 { "hit\nhit\nhit\n" } else { "miss\n" };
            (format!("many/f{at:02}.txt"), text)
        })
        .collect();
    let named: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), *text))
        .collect();
    let tree = common::tree(&named);
    let mut command = Client::command(&[tree.path()], "off");
    command
        .env("KARTTA_TOOLS", "compact")
        .env("KARTTA_GREP_INDEX", "memory");
    let mut client = Served {
        client: Client::launch(command),
        root: tree.path().to_path_buf(),
    };

    let narrowed = grep(
        &mut client,
        &json!({"pattern": "hit", "limit": 4, "output_mode": "files"}),
    );
    let unnarrowed = grep(
        &mut client,
        &json!({"pattern": "h.t", "limit": 4, "output_mode": "files"}),
    );
    let one_left = grep(
        &mut client,
        &json!({"pattern": "hit", "path": "many", "glob": "f0[789].txt", "limit": 1, "output_mode": "files"}),
    );
    let none_left = grep(
        &mut client,
        &json!({"pattern": "hit", "path": "many/f09.txt", "limit": 2}),
    );

    assert_eq!(
        narrowed,
        "== hit: the first 4 files\nmany/f00.txt\nmany/f01.txt\nmany/f02.txt\nmany/f03.txt\n(the limit of 4 files \
         stopped the search with 6 files unsearched, the only other files that can match - raise limit, or narrow with \
         path or glob)"
    );
    assert_eq!(
        unnarrowed,
        "== h.t: the first 4 files\nmany/f00.txt\nmany/f01.txt\nmany/f02.txt\nmany/f03.txt\n(the limit of 4 files \
         stopped the search with 7 files unsearched, the only other files that can match - raise limit, or narrow with \
         path or glob)",
        "a pattern that needs no trigram rules out no candidate, so every one the search did not read is unsearched"
    );
    assert_eq!(
        one_left,
        "== hit: the first 1 file\nmany/f07.txt\n(the limit of 1 file stopped the search with 2 files unsearched, the \
         only other files that can match - raise limit, or narrow with path or glob)"
    );
    assert_eq!(
        none_left,
        "== hit: the first 2 lines in 1 file\nmany/f09.txt\n1:hit\n2:hit\n(the limit of 2 lines stopped the search \
         with 0 files unsearched - raise limit, or narrow with path or glob)"
    );
}

#[test]
fn grep_counts_the_files_it_did_not_read_beside_the_files_that_can_match() {
    let big = "hit\n".repeat(1_048_577);
    let tree = common::tree(&[
        ("big.txt", big.as_str()),
        ("many/f00.txt", "hit\nhit\nhit\n"),
        ("many/f01.txt", "hit\nhit\nhit\n"),
        ("many/f02.txt", "hit\n"),
        ("many/f03.txt", "hit\n"),
        ("many/f04.txt", "miss\n"),
    ]);
    let mut command = Client::command(&[tree.path()], "off");
    command
        .env("KARTTA_TOOLS", "compact")
        .env("KARTTA_GREP_INDEX", "memory");
    let mut client = Served {
        client: Client::launch(command),
        root: tree.path().to_path_buf(),
    };

    let answer = grep(
        &mut client,
        &json!({"pattern": "hit", "limit": 2, "output_mode": "files"}),
    );

    assert_eq!(
        answer,
        "== hit: the first 2 files\nmany/f00.txt\nmany/f01.txt\n(the limit of 2 files stopped the search with 2 files \
         unsearched, the only other files that can match besides 1 not read - raise limit, or narrow with path or glob)\
         \n\n(files not read: 1 over 4 MiB)"
    );
}

#[test]
fn grep_cuts_a_large_answer_to_its_budget_and_names_the_files_it_left_out() {
    let mut body = String::new();
    for at in 1..=20 {
        let _ = writeln!(body, "hit {at:02} {}", "x".repeat(60));
    }
    let files: Vec<(String, &str)> = (0..30)
        .map(|at| (format!("dir/f{at:02}.txt"), body.as_str()))
        .collect();
    let mut named: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), *text))
        .collect();
    named.push(("one.txt", "rare\n"));
    let tree = common::tree(&named);
    let mut client = compact(tree.path());

    let answer = grep(
        &mut client,
        &json!({"pattern": ["hit", "rare"], "context": 0}),
    );

    let shown: Vec<String> = (0..10)
        .map(|file| {
            let mut block = format!("dir/f{file:02}.txt");
            for (at, hit) in body.lines().take(6).enumerate() {
                let _ = write!(block, "\n{}:{hit}", at + 1);
            }
            block + "\n(+14 more matching lines)"
        })
        .collect();
    let expected = format!(
        "== hit: the first 300 lines in 15 files\n{}\nalso in: dir/{{f10.txt (20), f11.txt (20), f12.txt (20), \
         f13.txt (20), f14.txt (20)}}\n(the limit of 300 lines stopped the search with 16 files \
         unsearched, the only other files that can match - raise limit, or narrow with path or glob)\n\n== rare: 1 \
         line in 1 file\none.txt\n1:rare",
        shown.join("\n\n")
    );
    assert_eq!(answer, expected);
    assert!(answer.len() <= 5000, "{} bytes", answer.len());

    let past = grep(
        &mut client,
        &json!({"pattern": ["hit", "rare", "n1", "n2", "n3", "n4", "n5", "n6", "n7"], "context": 0}),
    );
    assert!(
        past.ends_with("\n\n(1 pattern left out - call again with them: \"n7\")"),
        "{past}"
    );
    assert!(past.len() <= 5000, "{} bytes", past.len());
}

#[test]
fn grep_reads_a_glob_led_by_an_exclamation_mark_under_its_path() {
    let tree = common::tree(&[
        ("src/gen/x.rs", "hit\n"),
        ("src/y.rs", "hit\n"),
        ("gen/z.rs", "hit\n"),
    ]);
    let mut client = compact(tree.path());

    let answer = grep(
        &mut client,
        &json!({"pattern": "hit", "path": "src", "glob": "!gen/*.rs", "output_mode": "files_with_matches"}),
    );

    assert_eq!(answer, "== hit: 1 file\nsrc/y.rs");
}

#[test]
fn grep_fits_one_hit_to_the_budget_by_its_context_and_cuts_a_long_pattern_in_its_header() {
    let mut text = String::new();
    for at in 1..=41 {
        let word = if at == 21 { "hit" } else { "pad" };
        let _ = writeln!(text, "{word} {}", "y".repeat(200));
    }
    let tree = common::tree(&[("long.txt", text.as_str())]);
    let mut client = compact(tree.path());
    let pattern = "z".repeat(300);

    let fitted = grep(
        &mut client,
        &json!({"pattern": ["hit", "pad"], "context": 20}),
    );
    let long = grep(&mut client, &json!({"pattern": pattern}));

    assert!(fitted.len() <= 5000, "{} bytes: {fitted}", fitted.len());
    assert!(fitted.contains("\n21:hit "), "{fitted}");
    assert!(!fitted.contains("\n1-pad "), "{fitted}");
    assert_eq!(
        long,
        format!(
            "== {} [... omitted 100 bytes]: no line matches",
            "z".repeat(200)
        )
    );
}

#[test]
fn grep_answers_eight_patterns_and_counts_the_ones_past_them() {
    let tree = go_module();
    let mut client = compact(tree.path());
    let patterns: Vec<String> = (0..10).map(|at| format!("none{at}")).collect();

    let answer = grep(&mut client, &json!({"pattern": patterns}));

    assert_eq!(answer.matches(": no line matches").count(), 8, "{answer}");
    assert!(
        answer.ends_with("\n\n(2 patterns left out - call again with them: \"none8\", \"none9\")"),
        "{answer}"
    );
}

#[test]
fn grep_without_a_pattern_names_the_argument() {
    let tree = go_module();
    let mut client = compact(tree.path());

    let answer = (client.client).call("grep", &json!({"path": "pkg", "pattern": ["  "]}));

    assert!(!answer.is_error);
    assert_eq!(
        answer.text,
        "grep needs pattern, one regex or a list of them"
    );
}

#[cfg(unix)]
#[test]
fn grep_names_the_symlinks_and_the_files_left_out_when_they_are_all_its_scope_selects() {
    let tree = common::tree(&[("pkg/a.txt", "key\n"), ("docs/notes.md", "key\n")]);
    std::fs::create_dir(tree.path().join("links")).expect("a directory");
    std::os::unix::fs::symlink("../pkg/a.txt", tree.path().join("links/a.txt")).expect("a symlink");
    std::os::unix::fs::symlink("../pkg/a.txt", tree.path().join("docs/a.txt")).expect("a symlink");
    let mut client = compact(tree.path());

    let links = grep(&mut client, &json!({"pattern": "key", "path": "links"}));
    let beside = grep(&mut client, &json!({"pattern": "key", "path": "docs"}));
    let both = grep(
        &mut client,
        &json!({"pattern": "key", "path": "docs", "glob": "!*.md"}),
    );

    assert_eq!(
        links,
        "path \"links\" selects only symlinks, which grep does not read through - name the files they point at"
    );
    assert_eq!(
        both,
        "path \"docs\" with glob \"!*.md\" selects only symlinks, which grep does not read through, and files the \
         globs led by ! leave out (1 file) - name the files the symlinks point at"
    );
    assert_eq!(
        beside,
        "== key: 1 line in 1 file\ndocs/notes.md\n1:key\n\n(files not read: 1 symlink)"
    );
}

#[test]
fn grep_counts_the_binary_files_it_did_not_read_under_the_lines_it_found() {
    let tree = common::tree(&[("a.txt", "key\n"), ("b.bin", "key\0\0\0\n")]);
    let mut client = compact(tree.path());

    let found = grep(&mut client, &json!({"pattern": "key"}));
    let missed = grep(&mut client, &json!({"pattern": "absent"}));

    assert_eq!(
        found,
        "== key: 1 line in 1 file\na.txt\n1:key\n\n(files not read: 1 binary)"
    );
    assert_eq!(
        missed,
        "== absent: no line matches\n\n(files not read: 1 binary)"
    );
}

#[test]
fn grep_ends_an_answer_that_shows_a_cut_line_with_what_shows_the_rest_of_it() {
    let source = format!(
        "package pkg\n\nvar long = \"{}needle{}\"\n",
        "a".repeat(2000),
        "b".repeat(2000)
    );
    let tree = common::tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        ("pkg/long.go", &source),
    ]);
    let mut client = compact(tree.path());

    let answer = grep(&mut client, &json!({"pattern": "needle"}));

    assert!(
        answer.contains(&format!(
            "3:[... omitted 1503 bytes] {}needle{} [... omitted 1492 bytes]",
            "a".repeat(509),
            "b".repeat(509)
        )),
        "{answer}"
    );
    assert!(answer.ends_with(&format!("\n\n{LINE_CUT}")), "{answer}");
}

#[test]
fn grep_ends_an_answer_its_budget_cut_with_what_shows_the_rest_of_a_cut_line_it_kept() {
    let mut source = format!("package pkg\n\nvar needle = \"{}\"\n", "a".repeat(2000));
    for at in 0..200 {
        writeln!(
            source,
            "var needle{at:03} = 1 // a line that fills the section"
        )
        .expect("a string takes the text");
    }
    let tree = common::tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        ("pkg/long.go", &source),
    ]);
    let mut client = compact(tree.path());

    let answer = grep(&mut client, &json!({"pattern": "needle"}));

    assert!(answer.contains("more matching lines)"), "{answer}");
    assert!(
        answer.contains(&format!(
            "3:var needle = \"{} [... omitted 991 bytes]",
            "a".repeat(1010)
        )),
        "{answer}"
    );
    assert!(answer.ends_with(&format!("\n\n{LINE_CUT}")), "{answer}");
}

#[test]
fn grep_names_no_way_past_a_cut_line_its_budget_left_out() {
    let mut source = String::from("package pkg\n\n");
    for at in 0..200 {
        writeln!(
            source,
            "var needle{at:03} = 1 // a line that fills the section"
        )
        .expect("a string takes the text");
    }
    writeln!(source, "var needle = \"{}\"", "a".repeat(2000)).expect("a string takes the text");
    let tree = common::tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        ("pkg/long.go", &source),
    ]);
    let mut client = compact(tree.path());

    let answer = grep(&mut client, &json!({"pattern": "needle"}));

    assert!(answer.contains("(+195 more matching lines)"), "{answer}");
    assert!(!answer.contains("omitted"), "{answer}");
}

#[test]
fn grep_marks_a_file_whose_size_changed_since_the_build_and_names_the_way_to_read_it_again() {
    let tree = common::tree(&[
        (
            "m.ts",
            "export function aaaa(): string {\n  return 'hit1';\n}\n\nexport function bbbb(): string {\n  return \
             'nope';\n}\n",
        ),
        ("notes.md", "hit1\n"),
    ]);
    let mut command = Client::command(&[tree.path()], "off");
    command.env("KARTTA_TOOLS", "compact");
    let mut client = Served {
        client: Client::launch(command),
        root: tree.path().to_path_buf(),
    };
    let mut command = Client::command(&[tree.path()], "off");
    command
        .env("KARTTA_TOOLS", "compact")
        .env("KARTTA_COMPACT_GREP_BUDGET", "600");
    let mut small = Served {
        client: Client::launch(command),
        root: tree.path().to_path_buf(),
    };
    let before = grep(&mut client, &json!({"pattern": "hit1"}));
    grep(&mut small, &json!({"pattern": "hit1"}));
    for edited in ["m.ts", "notes.md"] {
        let path = tree.path().join(edited);
        let text = std::fs::read_to_string(&path).expect("the file reads");
        std::fs::write(&path, format!("// a\n// b\n// c\n// d\n{text}"))
            .expect("the file is written");
    }

    let after = grep(&mut client, &json!({"pattern": "hit1"}));
    let files = grep(
        &mut client,
        &json!({"pattern": "hit1", "output_mode": "files_with_matches"}),
    );
    let cut = grep(
        &mut small,
        &json!({"pattern": [".", "e", "n", "r", "t", "u", "o", "s"]}),
    );

    assert_eq!(
        before,
        "== hit1: 2 lines in 2 files\nm.ts\nin aaaa (1-3)\n2:  return 'hit1';\n\nnotes.md\n1:hit1"
    );
    assert_eq!(
        after,
        "== hit1: 2 lines in 2 files\n\
         m.ts (changed since indexed)\n\
         in bbbb (5-7)\n\
         6:  return 'hit1';\n\
         \n\
         notes.md\n\
         5:hit1\n\
         \n\
         a file marked (changed since indexed) no longer has the size the index read, so a definition named over its \
         lines may not hold them now; index_stats with root and refresh: true reads it again"
    );
    assert_eq!(files, "== hit1: 2 files\nm.ts\nnotes.md");
    assert!(
        cut.contains("(+") && cut.contains("m.ts (changed since indexed)"),
        "{cut}"
    );
    assert!(
        cut.ends_with(
            "\n\na file marked (changed since indexed) no longer has the size the index read, so a definition named \
             over its lines may not hold them now; index_stats with root and refresh: true reads it again"
        ),
        "{cut}"
    );
}
