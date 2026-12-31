//! What the graph tools say of a Quirrel field, whose graph records its uses through `this` and misses others.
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
  total = 0
  idle = 0
  function bump() { this.total = this.total + 1 }
}
function idle() {}
",
)];

const NOTE: &str = "a field is recorded only where a method of its owner or of a class below it, or an unnamed \
                    function value there with .bindenv(this), names it this.x, so its uses on another value, v.x, in \
                    any other function value, by a computed key and as a call, this.x(), are missing from this answer";

#[test]
fn find_usages_lists_the_uses_of_a_field_through_this_and_calls_no_field_dead_code() {
    let tree = tree(FILES);
    let mut client = Client::serving(Some("compact"), &[tree.path()]);
    let gap = "the quirrel graph records only some uses of a field, so grep finds the rest";

    let answers = ["Counter.total", "Counter.idle"].map(|of| {
        let answer = client.call("find_usages", &json!({"of": of}));
        read_from(&answer.text, tree.path()).to_owned()
    });

    assert_eq!(
        answers,
        [
            [
                "== Counter.total (quirrel field) a.nut:2: 1 read, 1 write in 1 file",
                "a.nut",
                "  4: function bump() { this.total = this.total + 1 }  [read in Counter.bump]",
                "  4: function bump() { this.total = this.total + 1 }  [write in Counter.bump]",
                gap,
            ]
            .join("\n"),
            ["== Counter.idle (quirrel field) a.nut:3: no bound use", gap].join("\n"),
        ]
    );
}

#[test]
fn find_references_names_the_uses_of_a_field_that_the_graph_misses() {
    let tree = tree(FILES);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    let used = client.answer("find_references", &json!({"name": "Counter.total"}));
    let unused = client.answer("find_references", &json!({"name": "Counter.idle"}));

    assert!(used.contains(&format!("<note>{NOTE}</note>")), "{used}");
    assert!(unused.contains(&format!("; {NOTE}</match>")), "{unused}");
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
