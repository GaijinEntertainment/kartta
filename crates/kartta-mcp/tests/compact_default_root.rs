//! The repository a compact call answers for when it names none: the launch root, else the git repository of the
//! directory the client launched the server in.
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

use serde_json::json;

use common::{Client, read_from, read_from_resolved};

/// The unwatched server in `dir` with `arguments`, serving the compact set.
fn compact_in(dir: &Path, arguments: &[&Path]) -> Client {
    let mut command = Client::command(arguments, "off");
    command.env("KARTTA_TOOLS", "compact").current_dir(dir);
    Client::launch(command)
}

/// A git repository, its `.git` the file of a worktree, with a Go file two directories down.
fn repository() -> tempfile::TempDir {
    common::tree(&[
        (".git", "gitdir: /elsewhere\n"),
        ("cmd/app/main.go", "package main\n"),
        ("README.md", "# app\n"),
    ])
}

#[test]
fn a_call_that_names_no_repository_answers_for_the_one_the_server_was_launched_in() {
    let tree = repository();
    let mut client = compact_in(&tree.path().join("cmd"), &[]);

    let answer = client.answer("glob", &json!({"pattern": "**/*.go"}));
    let held = client.answer("index_stats", &json!({}));

    assert_eq!(
        read_from_resolved(&answer, tree.path()),
        "== **/*.go\ncmd/app/main.go"
    );
    assert!(held.contains(" (default): built, 2 files"), "{held}");
}

#[test]
fn a_launch_root_answers_before_the_repository_the_server_was_launched_in() {
    let (launched, working) = (common::go_module(), repository());
    let mut client = compact_in(working.path(), &[launched.path()]);

    let answer = client.answer("glob", &json!({"pattern": "**/*.go"}));

    assert_eq!(
        read_from(&answer, launched.path()),
        "== **/*.go\ncmd/app/main.go\npkg/service.go"
    );
}

#[test]
fn a_call_that_names_no_repository_outside_every_repository_answers_how_to_name_one() {
    let outside = common::tree(&[("a.go", "package a\n")]);
    let inside = outside
        .path()
        .ancestors()
        .find(|dir| dir.join(".git").exists());
    assert_eq!(inside, None, "the temporary directory lies in a repository");
    let mut client = compact_in(outside.path(), &[]);

    let answer = client.call("glob", &json!({"pattern": "*"}));

    assert!(!answer.is_error);
    assert_eq!(
        answer.text,
        "no repository to answer for - the server has no default repository; pass root, the absolute path of a \
         repository or a git worktree, or launch kartta-mcp in the repository or with it as its argument"
    );
}

#[test]
fn a_misspelled_path_names_glob_as_the_tool_that_prints_a_path() {
    let tree = common::go_module();
    let mut client = compact_in(tree.path(), &[tree.path()]);

    let answer = client.answer("glob", &json!({"pattern": r"cmd\app/"}));

    let misspelled = r#"== cmd\app/
"cmd\\app" separates its names with \ - pass the path from the repository root"#;
    assert!(
        read_from(&answer, tree.path()).starts_with(&format!(
            "{misspelled}, with / between names, as glob prints it;"
        )),
        "{answer}"
    );
}
