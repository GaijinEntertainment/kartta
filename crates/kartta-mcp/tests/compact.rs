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

use common::{Client, go_module, rooted};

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
        [r#""index_stats" {"readOnlyHint":true} {"anthropic/alwaysLoad":true}"#]
    );
    assert!(bytes <= LIST_BYTES, "tools/list takes {bytes} bytes");
    assert!(
        client.instructions.chars().count() <= INSTRUCTIONS_CHARACTERS,
        "the instructions take {} characters",
        client.instructions.chars().count()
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
