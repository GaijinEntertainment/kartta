//! `task_files`: the files a task's words rank, sources before tests, across the graphs of several languages.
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

use serde_json::{Value, json};

use common::{Client, tree};

const LIMIT_CUT: &str = "the limit cut this list - a higher limit lists the rest";

const LOADER: (&str, &str) = (
    "cache/loader.go",
    "package cache\n\nfunc LoadCache() {}\n\nfunc cacheKey() {}\n\nfunc Purge() {}\n",
);
const LOADER_TEST: (&str, &str) = (
    "cache/loader_test.go",
    "package cache\n\nimport \"testing\"\n\nfunc TestLoadCache(t *testing.T) { LoadCache() }\n\n\
     func TestLoadCacheTwice(t *testing.T) { LoadCache(); LoadCache() }\n",
);
const CLIENT: (&str, &str) = (
    "net/client.go",
    "package net\n\nfunc Dial() { cache.LoadCache() }\n",
);

fn answers(files: &[(&str, &str)], calls: &[Value]) -> Vec<String> {
    let tree = tree(files);
    let mut client = Client::start(&[]);
    client.index(tree.path());
    calls
        .iter()
        .map(|arguments| client.answer("task_files", arguments))
        .collect()
}

fn lines(lines: &[&str]) -> String {
    lines.join("\n")
}

const LOADER_FILE: [&str; 5] = [
    r#"<file path="cache/loader.go" lang="go" total="3">"#,
    r#"<symbol name="LoadCache" qn="cache.LoadCache" kind="function" lines="3"/>"#,
    r#"<symbol name="cacheKey" qn="cache.cacheKey" kind="function" lines="5"/>"#,
    r#"<symbol name="Purge" qn="cache.Purge" kind="function" lines="7"/>"#,
    "</file>",
];

#[test]
fn task_files_lists_the_files_outside_test_code_first_however_a_test_file_scores() {
    let answers = answers(
        &[LOADER, LOADER_TEST, CLIENT],
        &[
            json!({"task": "load the cache twice"}),
            json!({"task": "load the cache twice", "limit": 1}),
        ],
    );

    let whole = [
        &[r#"<task_files words="load cache twice" total="3">"#][..],
        &LOADER_FILE,
        &[
            r#"<file path="net/client.go" lang="go"/>"#,
            r#"<file path="cache/loader_test.go" lang="go" role="test"/>"#,
            "</task_files>",
        ],
    ]
    .concat();
    let cut = [
        &[r#"<task_files words="load cache twice" total="3" shown="1" truncated="true">"#][..],
        &LOADER_FILE,
        &[LIMIT_CUT, "</task_files>"],
    ]
    .concat();
    assert_eq!(answers, [lines(&whole), lines(&cut)]);
}

#[test]
fn task_files_ranks_the_files_of_every_graph_by_score_and_cuts_a_file_s_symbols_at_three() {
    let keys = (
        "cache/keys.go",
        "package cache\n\nfunc KeyOne() {}\n\nfunc KeyTwo() {}\n\nfunc KeyThree() {}\n\nfunc KeyFour() {}\n",
    );
    let store = (
        "store/cache.py",
        "def load_cache():\n    pass\n\ndef cache_size():\n    pass\n",
    );
    let disk = ("store/disk.py", "def write():\n    load_cache()\n");

    let answer = answers(
        &[LOADER, LOADER_TEST, CLIENT, keys, store, disk],
        &[json!({"task": "cache keys"})],
    )
    .remove(0);

    let files: Vec<&str> = (answer.lines())
        .filter_map(|line| line.strip_prefix(r#"<file path=""#)?.split('"').next())
        .collect();
    assert_eq!(
        files,
        [
            "cache/keys.go",
            "cache/loader.go",
            "store/cache.py",
            "store/disk.py",
            "net/client.go",
            "cache/loader_test.go",
        ]
    );
    assert!(
        answer.contains(&lines(&[
            r#"<file path="cache/keys.go" lang="go" total="4" shown="3" truncated="true">"#,
            r#"<symbol name="KeyOne" qn="cache.KeyOne" kind="function" lines="3"/>"#,
            r#"<symbol name="KeyTwo" qn="cache.KeyTwo" kind="function" lines="5"/>"#,
            r#"<symbol name="KeyThree" qn="cache.KeyThree" kind="function" lines="7"/>"#,
            "a fixed cap cut these symbols - file_outline of the file lists the rest",
            "</file>",
        ])),
        "{answer}"
    );
}

#[test]
fn task_files_says_why_it_lists_no_file() {
    let answers = answers(
        &[LOADER],
        &[
            json!({"task": "a of the"}),
            json!({"task": "zebra"}),
            json!({"task": "cache", "languages": []}),
        ],
    );

    assert_eq!(
        answers,
        [
            "<task_files total=\"0\">no word to look for - each word of the task is under 3 characters or a common \
             English word such as \"the\" or \"for\"; name what the change touches</task_files>",
            "<task_files words=\"zebra\" total=\"0\" unmatched=\"zebra\">no file's definitions, path or references \
             hold a word of the task - grep searches the text of every file</task_files>",
            "<task_files languages=\"[]\" total=\"0\">no language selected - an empty languages list searches no \
             graph; omit languages to search every indexed language</task_files>",
        ]
    );
}

#[test]
fn task_files_refuses_a_blank_task() {
    let tree = tree(&[LOADER]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let refused = client.call("task_files", &json!({"task": " "}));

    assert!(refused.is_error, "{}", refused.text);
    assert_eq!(
        refused.text,
        "task is blank - describe the change in words, e.g. a commit subject"
    );
}
