//! The `[repository <root>]` line every compact answer about a repository's index or build opens with, and the
//! answers that read no index and carry none.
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

use common::{Client, read_from_resolved, rooted};

/// The unwatched server in `dir`, launched with no root, serving the compact set.
fn compact_in(dir: &Path) -> Client {
    let mut command = Client::command(&[], "off");
    command.env("KARTTA_TOOLS", "compact").current_dir(dir);
    Client::launch(command)
}

#[test]
fn an_answer_for_the_launch_root_names_it() {
    let tree = common::go_module();
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let globbed = client.answer("glob", &json!({"pattern": "**/*.go"}));
    let path = client.answer("find_call_path", &json!({"from": "main", "to": "Greet"}));

    assert_eq!(
        rooted(&globbed, tree.path()),
        "[repository <root>]\n== **/*.go\ncmd/app/main.go\npkg/service.go"
    );
    assert!(
        rooted(&path, tree.path()).starts_with("[repository <root>]\nreached in "),
        "{path}"
    );
}

#[test]
fn a_session_in_a_worktree_tells_its_answers_from_those_of_the_checkout_it_was_launched_in() {
    let checkout = common::tree(&[(".git", "gitdir: /elsewhere\n"), ("a.go", "package a\n")]);
    let worktree = common::tree(&[
        (".git", "gitdir: /elsewhere\n"),
        ("a.go", "package a\n"),
        ("b.go", "package a\n"),
    ]);
    let mut client = compact_in(checkout.path());

    let unnamed = client.answer("glob", &json!({"pattern": "*.go"}));
    let named = client.answer("glob", &json!({"pattern": "*.go", "root": worktree.path()}));

    assert_eq!(
        read_from_resolved(&unnamed, checkout.path()),
        "== *.go\na.go"
    );
    assert_eq!(
        rooted(&named, worktree.path()),
        "[repository <root>]\n== *.go\na.go\nb.go"
    );
}

#[test]
fn an_answer_that_reads_no_repository_names_none() {
    let tree = common::go_module();
    let mut client = Client::serving(Some("compact"), &[tree.path()]);
    client.answer("glob", &json!({"pattern": "*.md"}));

    let answers = [
        client.answer("glob", &json!({})),
        client.answer("find_call_path", &json!({"from": "main"})),
        client.answer(
            "find_call_path",
            &json!({"from": "main", "to": "run", "language": "cobol"}),
        ),
        client.answer("glob", &json!({"pattern": "*", "root": "lib"})),
        client.answer("index_stats", &json!({})),
    ];

    for answer in answers {
        assert!(!answer.starts_with("[repository"), "{answer}");
    }
}
