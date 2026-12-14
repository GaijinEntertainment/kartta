//! `grep` of one word that names a definition: the answer opens with the symbol the reference query selects by that
//! word and the counts it holds of the symbol's uses.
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

/// A TypeScript tree with a class `Box` and a method `size` on it, another class's method `size`, an interface's field
/// `size`, and a module that makes a `Box` in a function and at its top level, names it as a type, and calls `size`
/// on a value of no known type; and a class whose field `capacity` its methods read, set and update.
fn shapes() -> tempfile::TempDir {
    tree(&[
        (
            "shapes.ts",
            "export class Box {\n\
             \x20 size(): number {\n\
             \x20   return 1;\n\
             \x20 }\n\
             }\n\
             \n\
             export class Grid {\n\
             \x20 size(rows: number, cols: number): number {\n\
             \x20   return rows * cols;\n\
             \x20 }\n\
             }\n\
             \n\
             export interface Page {\n\
             \x20 size: number;\n\
             }\n",
        ),
        (
            "use.ts",
            "import { Box } from \"./shapes\";\n\
             \n\
             export function measure(u: any) {\n\
             \x20 const a = u.size();\n\
             \x20 const b = u.size(2, 3);\n\
             \x20 return a + b;\n\
             }\n\
             \n\
             export function make(): Box {\n\
             \x20 return new Box();\n\
             }\n\
             \n\
             console.log(new Box());\n",
        ),
        (
            "store.ts",
            "export class Store {\n\
             \x20 capacity = 0;\n\
             \x20 read(): number {\n\
             \x20   return this.capacity;\n\
             \x20 }\n\
             \x20 reset(): void {\n\
             \x20   this.capacity = 0;\n\
             \x20 }\n\
             \x20 grow(): void {\n\
             \x20   this.capacity += 1;\n\
             \x20 }\n\
             }\n",
        ),
    ])
}

/// The value of `key="..."` on the first line of `answer` that opens with `tag`.
fn attribute<'a>(answer: &'a str, tag: &str, key: &str) -> Option<&'a str> {
    let line = answer.lines().find(|line| line.starts_with(tag))?;
    let (_, value) = line.split_once(&format!(" {key}=\""))?;
    value.split_once('"').map(|(value, _)| value)
}

#[test]
fn a_word_that_names_a_class_opens_the_answer_with_the_class_and_its_counts() {
    let tree = shapes();
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    let answer = client.answer("grep", &json!({"patterns": ["Box"]}));
    let references = client.answer("find_references", &json!({"name": "Box"}));

    assert_eq!(
        answer.lines().nth(1),
        Some(concat!(
            r#"<symbol name="Box" lang="jsts" kind="class" loc="shapes.ts:1-5" total="1" calls="1" file_scope="1">"#,
            r#"find_references name="Box" lists them</symbol>"#
        )),
        "{answer}"
    );
    for key in ["total", "calls", "file_scope"] {
        assert_eq!(
            attribute(&answer, "<symbol ", key),
            attribute(&references, "<match ", key),
            "{key} of {answer}\nagainst {references}"
        );
    }
}

#[test]
fn a_word_several_definitions_share_selects_the_one_find_references_selects_with_its_counts() {
    let tree = shapes();
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    let answer = client.answer("grep", &json!({"patterns": ["size"]}));
    let references = client.answer("find_references", &json!({"name": "size"}));

    assert!(
        answer
            .lines()
            .nth(1)
            .is_some_and(|line| line.starts_with("<symbol ")),
        "{answer}"
    );
    for key in ["loc", "kind", "total", "calls", "ambiguous", "passed_over"] {
        assert_eq!(
            attribute(&answer, "<symbol ", key),
            attribute(&references, "<match ", key),
            "{key} of {answer}\nagainst {references}"
        );
    }
    assert_eq!(attribute(&answer, "<symbol ", "passed_over"), Some("2"));
}

#[test]
fn a_word_that_names_a_field_counts_its_reads_writes_and_updates_as_find_references_does() {
    let tree = shapes();
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    let answer = client.answer("grep", &json!({"patterns": ["capacity"]}));
    let references = client.answer("find_references", &json!({"name": "capacity"}));

    for key in [
        "loc", "total", "calls", "types", "reads", "writes", "updates",
    ] {
        assert_eq!(
            attribute(&answer, "<symbol ", key),
            attribute(&references, "<match ", key),
            "{key} of {answer}\nagainst {references}"
        );
    }
    for key in ["reads", "writes", "updates"] {
        assert_eq!(
            attribute(&answer, "<symbol ", key),
            Some("1"),
            "{key} of {answer}"
        );
    }
}

#[test]
fn a_word_that_names_a_type_counts_its_uses_as_a_type_as_find_references_does() {
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "main.go",
            "package main\n\
             \n\
             type Store struct{}\n\
             \n\
             func open(s *Store) {}\n",
        ),
    ]);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    let answer = client.answer("grep", &json!({"patterns": ["Store"]}));
    let references = client.answer("find_references", &json!({"name": "Store"}));

    assert_eq!(
        attribute(&answer, "<symbol ", "types"),
        attribute(&references, "<match ", "types"),
        "{answer}\nagainst {references}"
    );
    assert_eq!(
        attribute(&answer, "<symbol ", "types"),
        Some("1"),
        "{answer}"
    );
}

#[test]
fn an_answer_that_lists_no_match_but_files_that_would_not_read_opens_with_no_symbol() {
    let tree = shapes();
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());
    for name in ["shapes.ts", "use.ts"] {
        std::fs::remove_file(tree.path().join(name)).expect("the file is removed");
    }

    let answer = client.answer("grep", &json!({"patterns": ["Box"]}));

    assert!(answer.contains("<failures "), "{answer}");
    assert!(!answer.contains("<symbol "), "{answer}");
}

#[test]
fn a_pattern_with_regex_syntax_several_patterns_and_a_word_no_definition_carries_open_with_no_symbol()
 {
    let tree = shapes();
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    for patterns in [
        json!(["\\bBox\\b"]),
        json!(["Box", "Grid"]),
        json!(["return"]),
    ] {
        let answer = client.answer("grep", &json!({"patterns": patterns}));

        assert!(answer.contains("<file "), "{answer}");
        assert!(!answer.contains("<symbol "), "{answer}");
    }
}
