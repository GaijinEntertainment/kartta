//! `grep` with `enclosing`: each run of matches headed by the definition that holds it, its answer pinned in full.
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

use serde_json::json;

use common::{Client, tree};

/// A Go module of one file: a comment, a function on one line, a function that calls it, one whose closure calls it,
/// and a comment after them; and a README no code graph holds.
fn module() -> tempfile::TempDir {
    tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "main.go",
            "package main\n\
             \n\
             // parse(\"x\") counts the bytes of its argument.\n\
             \n\
             func parse(s string) int { return len(s) }\n\
             \n\
             func direct() int {\n\
             \treturn parse(\"a\")\n\
             }\n\
             \n\
             func deferred() func() int {\n\
             \treturn func() int {\n\
             \t\treturn parse(\"b\")\n\
             \t}\n\
             }\n\
             \n\
             // parse(\"y\") is the last word.\n",
        ),
        ("README.md", "Call parse(\"z\").\n"),
    ])
}

fn lines(lines: &[&str]) -> String {
    lines.join("\n")
}

#[test]
fn each_run_of_matches_is_headed_by_the_definition_that_holds_it() {
    let tree = module();
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    assert_eq!(
        client.answer(
            "grep",
            &json!({"patterns": ["parse\\("], "includes": ["main.go"], "enclosing": true})
        ),
        lines(&[
            r#"<grep patterns="parse\\(" candidates="1" files="1" total="5" grep_index="off">"#,
            r#"<file path="main.go" total="5">"#,
            r#"<in definition="none"/>"#,
            r#"3:// parse("x") counts the bytes of its argument."#,
            "--",
            r#"<in name="parse" qn="main.parse" kind="function" lines="5"/>"#,
            "5:func parse(s string) int { return len(s) }",
            "--",
            r#"<in name="direct" qn="main.direct" kind="function" lines="7-9"/>"#,
            "8:\treturn parse(\"a\")",
            "--",
            r#"<in name="deferred" qn="main.deferred" kind="function" lines="11-15"/>"#,
            "13:\t\treturn parse(\"b\")",
            "--",
            r#"<in definition="none"/>"#,
            r#"17:// parse("y") is the last word."#,
            "</file>",
            "</grep>",
        ])
    );
}

#[test]
fn a_record_heads_its_match_inside_the_context_and_a_file_no_graph_holds_says_so() {
    let tree = module();
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    assert_eq!(
        client.answer(
            "grep",
            &json!({
                "patterns": ["parse\\(\"[az]"],
                "includes": ["main.go", "README.md"],
                "context_lines": 1,
                "enclosing": true
            })
        ),
        lines(&[
            r#"<grep patterns="parse\\(\"[az]" candidates="2" files="2" total="2" grep_index="off">"#,
            r#"<file path="README.md" total="1" graph="none">"#,
            r#"1:Call parse("z")."#,
            "</file>",
            r#"<file path="main.go" total="1">"#,
            "7-func direct() int {",
            r#"<in name="direct" qn="main.direct" kind="function" lines="7-9"/>"#,
            "8:\treturn parse(\"a\")",
            "9-}",
            "</file>",
            "</grep>",
        ])
    );
}

#[test]
fn a_record_holds_past_the_break_between_regions_of_one_definition() {
    let tree = tree(&[(
        "main.go",
        "package main\n\nfunc twice() int {\n\tparse(\"a\")\n\n\treturn parse(\"b\")\n}\n",
    )]);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    assert_eq!(
        client.answer(
            "grep",
            &json!({"patterns": ["parse\\("], "enclosing": true})
        ),
        lines(&[
            r#"<grep patterns="parse\\(" candidates="1" files="1" total="2" grep_index="off">"#,
            r#"<file path="main.go" total="2">"#,
            r#"<in name="twice" qn="main.twice" kind="function" lines="3-7"/>"#,
            "4:\tparse(\"a\")",
            "--",
            "6:\treturn parse(\"b\")",
            "</file>",
            "</grep>",
        ])
    );
}

#[test]
fn a_local_the_match_line_declares_leaves_the_match_to_the_function_around_it() {
    let tree = tree(&[(
        "open.ts",
        "export function open(root: string): number {\n\
         \x20 const opened = parse(root);\n\
         \x20 return opened;\n\
         }\n",
    )]);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    assert_eq!(
        client.answer(
            "grep",
            &json!({"patterns": ["parse\\("], "enclosing": true})
        ),
        lines(&[
            r#"<grep patterns="parse\\(" candidates="1" files="1" total="1" grep_index="off">"#,
            r#"<file path="open.ts" total="1">"#,
            r#"<in name="open" kind="function" lines="1-4"/>"#,
            "2:  const opened = parse(root);",
            "</file>",
            "</grep>",
        ])
    );
}

#[test]
fn the_records_count_toward_the_bytes_that_cut_the_context() {
    let mut source = String::from("package main\n");
    for at in 0..300 {
        write!(source, "\nfunc f{at:03}() {{\n").expect("a string takes the text");
        source.push_str(&"\t_ = 1\n".repeat(10));
        source.push_str("\tparse()\n");
        source.push_str(&"\t_ = 1\n".repeat(10));
        source.push_str("}\n");
    }
    let tree = tree(&[("main.go", &source)]);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    let answer = client.answer(
        "grep",
        &json!({"patterns": ["parse\\("], "context_lines": 10, "max_results": 300, "enclosing": true}),
    );

    assert!(answer.contains("context_shown="), "{answer}");
    let shown: usize = answer
        .lines()
        .filter(|line| {
            *line != "--"
                && !line.starts_with("<file")
                && !line.starts_with("</file")
                && !line.starts_with("<grep")
                && !line.starts_with("</grep")
                && !line.starts_with("the answer's size")
        })
        .map(|line| line.len() + 1)
        .sum();
    assert_eq!(answer.matches("<in name=").count(), 300);
    assert!(shown <= 40_000, "{shown} bytes of lines and records");
}

#[test]
fn without_enclosing_the_answer_names_no_definition() {
    let tree = module();
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());
    let asked = json!({"patterns": ["parse\\("], "includes": ["main.go", "README.md"]});
    let mut off = asked.clone();
    off["enclosing"] = json!(false);

    let answer = client.answer("grep", &asked);

    assert!(!answer.contains("<in "), "{answer}");
    assert!(!answer.contains("graph="), "{answer}");
    assert_eq!(client.answer("grep", &off), answer);
}
