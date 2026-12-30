//! `find_existing`, driven over stdio as an agent's client drives it.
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

use common::{Client, tree};

const FRYING: [&str; 3] = ["fry", "fry it", "to fry"];

fn pan() -> tempfile::TempDir {
    tree(&[
        ("go.mod", "module example.com/pan\n\ngo 1.22\n"),
        (
            "pan.go",
            "package pan\n\n// FryA fries \"well\".\nfunc FryA(\n\tgrams int,\n) {\n}\n\nfunc FryB() {}\n\n\
             func FryC() {}\n\nfunc FryD() {}\n",
        ),
        (
            "web/vendor/fryer.js",
            "/** Fries. */\nexport function fry() {}\n",
        ),
        ("web/oil.ts", "/** Oil to fry in. */\nexport class Oil {}\n"),
    ])
}

#[test]
fn an_answer_holds_a_record_per_place_and_symbol_and_counts_what_it_left_out() {
    let tree = pan();
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let all = client.answer("find_existing", &json!({"phrasings": FRYING}));
    let one = client.answer("find_existing", &json!({"phrasings": FRYING, "limit": 1}));

    let package = [
        r#"<place path=".">"#,
        concat!(
            r#"<symbol name="FryA" qn="pan.FryA" kind="function" loc="pan.go:4-7" "#,
            r#"sig="func FryA( grams int, )" doc="FryA fries \"well\"."/>"#
        ),
        r#"<symbol name="FryB" qn="pan.FryB" kind="function" loc="pan.go:9" sig="func FryB()"/>"#,
        r#"<symbol name="FryC" qn="pan.FryC" kind="function" loc="pan.go:11" sig="func FryC()"/>"#,
        "</place>",
    ]
    .join("\n");
    let symbols_cut =
        "a place lists its best symbols alone - file_outline of its files lists the others";
    assert_eq!(
        all,
        [
            r#"<existing total="3" definitions="at least 6" definitions_shown="5">"#,
            &package,
            r#"<place path="web/oil.ts">"#,
            r#"<symbol name="Oil" kind="class" loc="web/oil.ts:2" doc="Oil to fry in."/>"#,
            "</place>",
            r#"<place path="web/vendor/fryer.js" vendored="true">"#,
            r#"<symbol name="fry" kind="function" loc="web/vendor/fryer.js:2" sig="function fry()" doc="Fries."/>"#,
            "</place>",
            symbols_cut,
            "</existing>",
        ]
        .join("\n")
    );
    assert_eq!(
        one,
        [
            concat!(
                r#"<existing total="at least 3" shown="1" truncated="true" "#,
                r#"definitions="at least 6" definitions_shown="3">"#
            ),
            &package,
            symbols_cut,
            "the limit cut this list - a limit up to 12 lists more",
            "</existing>",
        ]
        .join("\n")
    );
}

#[test]
fn an_answer_lists_ten_places_by_default_and_twelve_at_most() {
    let files: Vec<(String, String)> = (10..24)
        .map(|n| {
            let package = format!("package p{n}\n\nfunc Fry() {{}}\n");
            (format!("cup{n}/pan.go"), package)
        })
        .collect();
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let tree = tree(&files);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    for (limit, places) in [(None, 10), (Some(1), 1), (Some(12), 12), (Some(50), 12)] {
        let arguments = json!({"phrasings": FRYING, "limit": limit});
        let answer = client.answer("find_existing", &arguments);

        assert_eq!(answer.matches("<place path=").count(), places, "{answer}");
        assert_eq!(
            answer.contains("a fixed cap cut this list - no parameter or call lists the rest"),
            places == 12,
            "{answer}"
        );
    }
}

#[test]
fn the_schema_requires_three_phrasings_and_a_call_with_fewer_is_refused() {
    let tree = pan();
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let listed = client.request("tools/list", &json!({}));
    let schema = listed["tools"]
        .as_array()
        .expect("a tool list")
        .iter()
        .find(|tool| tool["name"] == "find_existing")
        .map(|tool| &tool["inputSchema"])
        .expect("find_existing is listed");
    let refused = client.call(
        "find_existing",
        &json!({"phrasings": ["fry", "fry it", "?"]}),
    );

    assert_eq!(schema["required"], json!(["root", "phrasings"]));
    assert_eq!(schema["properties"]["phrasings"]["minItems"], 3);
    assert!(refused.is_error, "{}", refused.text);
    assert_eq!(
        refused.text,
        "find_existing needs phrasings, a list of at least 3 descriptions of what the code does, each in other words"
    );
}

#[test]
fn a_need_the_tree_has_no_word_of_answers_zero_and_the_languages_built() {
    let tree = pan();
    let mut client = Client::start(&[]);
    client.answer(
        "index_root",
        &json!({"root": tree.path(), "languages": ["go"]}),
    );

    let answer = client.answer(
        "find_existing",
        &json!({"phrasings": ["zebra", "stripes", "savanna"]}),
    );

    assert_eq!(
        answer,
        "<existing total=\"0\" index_languages=\"go\">no definition other code can use shares a word with the \
         phrasings - describe the need in other words</existing>"
    );
}

#[test]
fn documentation_that_cannot_be_kept_on_disk_is_a_tool_error_naming_its_directory() {
    let tree = pan();
    let gone = tree.path().join("gone");
    let mut client = Client::grep_indexed_in(&gone);
    client.index(tree.path());

    let refused = client.call("find_existing", &json!({"phrasings": FRYING}));

    assert!(refused.is_error, "{}", refused.text);
    let reason = format!("cannot record it in {}: ", gone.display());
    assert!(refused.text.contains(&reason), "{}", refused.text);
}
