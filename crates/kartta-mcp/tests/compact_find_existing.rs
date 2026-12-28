//! The compact `find_existing`, driven over stdio as an agent's client drives it.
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

use common::{Client, read_from};

fn kitchen() -> tempfile::TempDir {
    common::tree(&[
        ("go.mod", "module example.com/kitchen\n\ngo 1.22\n"),
        (
            "kettle/kettle.go",
            "package kettle\n\n// Whistle tells the kitchen that the water boils.\nfunc Whistle(times int) {}\n\n\
             func whisper() {}\n\n// Water is what a kettle boils.\ntype Water struct{}\n",
        ),
        (
            "kettle/kettle_test.go",
            "package kettle\n\nfunc TestWaterBoils(t *testing.T) {}\n",
        ),
        (
            "web/steam.ts",
            "/** Lets water go. */\nexport function steam(\n  grams: number,\n): void {}\n",
        ),
        (
            "web/vendor/boiler.js",
            "/** Boils water. */\nexport function boil() {}\n",
        ),
    ])
}

const BOILING: [&str; 3] = ["water boils", "signal of boiling water", "kettle"];

#[test]
fn an_answer_groups_the_definitions_by_place_and_counts_what_its_limit_left_out() {
    let tree = kitchen();
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let all = client.answer("find_existing", &json!({"phrasings": BOILING}));
    let one = client.answer("find_existing", &json!({"phrasings": BOILING, "limit": 1}));

    assert_eq!(
        read_from(&all, tree.path()),
        "3 places that may already do it, the best first, for 3 phrasings\n\n\
         package kettle\n\
         kettle/kettle.go:9 struct kettle.Water\n  Water is what a kettle boils.\n\
         kettle/kettle.go:4 func Whistle(times int)\n  Whistle tells the kitchen that the water boils.\n\n\
         web/steam.ts:2 function steam( grams: number, ): void\n  Lets water go.\n\n\
         vendored code:\n\
         web/vendor/boiler.js:2 function boil()\n  Boils water.\n"
    );
    assert!(
        one.ends_with(
            "\n(not shown: at least 2 places, 2 definitions that share a word with the phrasings)"
        ),
        "{one}"
    );
}

#[test]
fn a_fourth_definition_of_a_place_is_counted() {
    let tree = common::tree(&[
        ("go.mod", "module example.com/pan\n\ngo 1.22\n"),
        (
            "pan.go",
            "package pan\n\nfunc FryA() {}\n\nfunc FryB() {}\n\nfunc FryC() {}\n\nfunc FryD() {}\n",
        ),
    ]);
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let answer = client.answer(
        "find_existing",
        &json!({"phrasings": ["fry", "fry it", "to fry"]}),
    );

    assert_eq!(
        read_from(&answer, tree.path()),
        "1 place that may already do it, the best first, for 3 phrasings\n\n\
         package .\npan.go:3 func FryA()\npan.go:5 func FryB()\npan.go:7 func FryC()\n\n\
         (not shown: at least 1 definition that shares a word with the phrasings)"
    );
}

#[test]
fn the_longest_answer_takes_at_most_20_000_bytes() {
    let oils = "oil, ".repeat(60);
    let functions: Vec<String> = (0..4)
        .map(|n| format!("\n// Fries {oils}.\nfunc Fry{n}(pan struct{{ {oils}fat int }}) {{}}\n"))
        .collect();
    let package = format!("package pan\n{}", functions.concat());
    let paths: Vec<String> = (10..23)
        .map(|n| format!("{}{n}/pan.go", "cupboard/".repeat(9)))
        .collect();
    assert_eq!(paths[0].len(), 90);
    let files: Vec<(&str, &str)> = (paths.iter())
        .map(|path| (path.as_str(), package.as_str()))
        .collect();
    let tree = common::tree(&files);
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let phrasings = json!({"phrasings": ["fry", "fry it", "to fry"], "limit": 50});
    let answer = client.answer("find_existing", &phrasings);

    assert!(answer.contains("\n12 places that may"), "{answer}");
    assert!(
        answer.ends_with(
            "(not shown: at least 1 place, 16 definitions that share a word with the phrasings)"
        ),
        "{answer}"
    );
    assert!(
        (19_000..=20_000).contains(&answer.len()),
        "{} bytes",
        answer.len()
    );
}

#[test]
fn records_that_cannot_be_kept_beside_a_file_index_are_named_with_their_directory() {
    let tree = kitchen();
    let gone = tree.path().join("gone");
    let mut command = Client::command(&[tree.path()], "off");
    command
        .env("KARTTA_TOOLS", "compact")
        .env("KARTTA_GREP_INDEX", "file")
        .env("KARTTA_GREP_INDEX_DIR", &gone);

    let answer = Client::launch(command).answer("find_existing", &json!({"phrasings": BOILING}));

    let reason = format!("cannot record it in {}: ", gone.display());
    assert!(answer.contains(&reason), "{answer}");
}

#[test]
fn a_call_with_fewer_phrasings_than_three_answers_what_it_lacks() {
    let tree = kitchen();
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    for arguments in [json!({}), json!({"phrasings": ["water", "steam"]})] {
        let answer = client.answer("find_existing", &arguments);
        assert!(
            answer.contains("a list of at least 3 descriptions"),
            "{answer}"
        );
    }
}

#[test]
fn a_need_the_tree_has_no_word_of_says_so() {
    let tree = kitchen();
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let phrasings = json!({"phrasings": ["zebra", "stripes", "savanna"]});
    let answer = client.answer("find_existing", &phrasings);

    assert!(
        answer.contains("no definition other code can use shares a word"),
        "{answer}"
    );
}

#[test]
fn an_edit_shows_after_a_refresh() {
    let tree = kitchen();
    let mut client = Client::serving(Some("compact"), &[tree.path()]);
    let phrasings = json!({"phrasings": ["peel fruit", "fruit skin", "remove a rind"]});
    let before = client.answer("find_existing", &phrasings);
    std::fs::write(
        tree.path().join("web/steam.ts"),
        "/** Takes the rind off a fruit. */\nexport function bare() {}\n",
    )
    .expect("edit a file");
    client.answer(
        "index_stats",
        &json!({"root": tree.path(), "refresh": true}),
    );

    let after = client.answer("find_existing", &phrasings);

    assert!(!before.contains("web/steam.ts"), "{before}");
    assert!(
        after.contains("web/steam.ts:2 function bare()\n  Takes the rind off a fruit."),
        "{after}"
    );
}

#[test]
fn the_explicit_set_has_no_such_tool() {
    let mut client = Client::serving(Some("explicit"), &[]);

    let listed = client.request("tools/list", &json!({}));

    let tools = listed["tools"].as_array().expect("a tool list");
    let named = |name: &str| tools.iter().any(|tool| tool["name"] == name);
    assert!(named("find_symbols") && !named("find_existing"));
}
