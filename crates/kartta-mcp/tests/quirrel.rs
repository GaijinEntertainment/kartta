//! What the graph tools say of a Quirrel field, whose graph misses some of its uses.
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

use serde_json::json;

use common::{Client, read_from, tree};

const FILES: &[(&str, &str)] = &[(
    "a.nut",
    "class Counter {
  idle = 0
}
function idle() {}
",
)];

#[test]
fn find_usages_calls_no_field_dead_code() {
    let tree = tree(FILES);
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let answer = client.call("find_usages", &json!({"of": "Counter.idle"}));

    assert_eq!(
        read_from(&answer.text, tree.path()),
        "== Counter.idle (quirrel field) a.nut:2: no bound use\n\
         the quirrel graph records only some uses of a field, so grep finds the rest"
    );
}

#[test]
fn a_passed_over_field_says_beside_its_count_that_the_graph_misses_some_of_its_uses() {
    let tree = tree(FILES);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    let passed_over = client.answer("find_references", &json!({"name": "idle"}));

    assert!(
        passed_over.contains(r#"sites="0" unrecorded="some uses"/>"#),
        "{passed_over}"
    );
}
