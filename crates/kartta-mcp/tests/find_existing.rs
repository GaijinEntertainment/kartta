//! `find_existing` of the explicit set: the records of its answer, and that it names what the compact set names.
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

/// Each place a compact answer names, followed by the `file:line` of each of its definitions.
fn compact_places(answer: &str) -> Vec<Vec<String>> {
    answer
        .split("\n\n")
        .skip(1)
        .filter(|block| !block.starts_with('('))
        .map(|block| {
            let mut lines: Vec<&str> = block
                .lines()
                .filter(|line| !line.starts_with("  ") && *line != "vendored code:")
                .collect();
            let package = lines[0].strip_prefix("package ");
            if package.is_some() {
                lines.remove(0);
            }
            let at: Vec<&str> = lines
                .iter()
                .filter_map(|line| line.split(' ').next())
                .collect();
            let file = at[0].split(':').next().unwrap_or_default();
            std::iter::once(package.unwrap_or(file))
                .chain(at)
                .map(str::to_owned)
                .collect()
        })
        .collect()
}

/// Each place an explicit answer names, followed by the `file:line` of each of its symbols.
fn explicit_places(answer: &str) -> Vec<Vec<String>> {
    let quoted = |text: &str| text.split('"').next().unwrap_or_default().to_owned();
    answer
        .split("<place path=\"")
        .skip(1)
        .map(|place| {
            let symbols = place.split(" loc=\"").skip(1).map(|symbol| {
                let loc = quoted(symbol);
                loc.split('-').next().unwrap_or_default().to_owned()
            });
            std::iter::once(quoted(place)).chain(symbols).collect()
        })
        .collect()
}

#[test]
fn both_sets_name_the_same_places_and_definitions_in_the_same_order() {
    let mut files: Vec<(String, String)> = (10..24)
        .map(|n| {
            let words = "fry ".repeat(n % 5);
            let text = format!(
                "package p{n}\n\n// Heat{n} can {words}it.\nfunc Heat{n}() {{}}\n\nfunc Fry{n}(\n\toil int,\n) {{\n}}\n"
            );
            (format!("cup{n}/pan.go"), text)
        })
        .collect();
    files.push((
        "web/vendor/fryer.js".to_owned(),
        "export function fry() {}\n".to_owned(),
    ));
    files.push((
        "web/oil.ts".to_owned(),
        "/** Oil to fry in. */\nexport class Oil {}\n".to_owned(),
    ));
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let tree = tree(&files);
    let mut compact = Client::serving(Some("compact"), &[tree.path()]);
    let mut explicit = Client::start(&[]);
    explicit.index(tree.path());

    for (limit, places) in [(None, 10), (Some(1), 1), (Some(12), 12), (Some(50), 12)] {
        let arguments = json!({"phrasings": FRYING, "limit": limit});
        let compact = compact.answer("find_existing", &arguments);
        let explicit = explicit.answer("find_existing", &arguments);

        let named = explicit_places(&explicit);
        assert_eq!(named.len(), places, "{explicit}");
        assert_eq!(
            named,
            compact_places(read_from(&compact, tree.path())),
            "{limit:?}"
        );
        assert_eq!(
            explicit.contains("a fixed cap cut this list - no parameter or call lists the rest"),
            places == 12,
            "{explicit}"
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
