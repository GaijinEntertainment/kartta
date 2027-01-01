//! The graph tools over a small Go module, their answers pinned in full.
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

use serde_json::{Value, json};

use common::{AN_INCLUDE_TWO_HEADERS_MATCH, Client, go_module, rooted, tree, unsearched_names};

const NOT_HELD: &str =
    "no indexed language claims this file, so no code graph holds it - read or grep it";

const LINE_CUT: &str = "a fixed cap cut each line marked [... omitted N bytes] to 1024 bytes - no call shows it \
                        whole, and a grep that matches a line shows up to 1024 bytes around its first match";

const GO_COUNTS: &str = "<note>the go graph counts the files whose import names this file's package, the same ones \
                         for every file of the package and none for a _test.go file</note>";

fn answers(calls: &[(&str, Value)]) -> Vec<String> {
    let tree = go_module();
    let mut client = Client::start(&[]);
    client.index(tree.path());
    calls
        .iter()
        .map(|(tool, arguments)| client.answer(tool, arguments))
        .collect()
}

fn lines(lines: &[&str]) -> String {
    lines.join("\n")
}

#[test]
fn find_symbols_ranks_the_named_symbol_first_and_counts_what_the_limit_cut() {
    let answers = answers(&[
        ("find_symbols", json!({"query": "Greet"})),
        ("find_symbols", json!({"query": "service", "limit": 1})),
        ("find_symbols", json!({"query": "nothing here"})),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<symbols of="Greet" total="1">"#,
                concat!(
                    r#"<hit name="Greet" qn="pkg.Service.Greet" owner="Service" kind="method" lang="go" "#,
                    r#"loc="pkg/service.go:12-14" sig="func (s *Service) Greet(name string) string"/>"#,
                ),
                "</symbols>",
            ]),
            lines(&[
                r#"<symbols of="service" total="3" shown="1" truncated="true">"#,
                r#"<hit name="Service" qn="pkg.Service" kind="struct" lang="go" loc="pkg/service.go:4"/>"#,
                LIMIT_CUT,
                "</symbols>",
            ]),
            lines(&[concat!(
                r#"<symbols of="nothing here" total="0" unmatched="nothing, here">no match - if the language is "#,
                "absent from the index, index_stats lists what is indexed</symbols>",
            )]),
        ]
    );
}

#[test]
fn find_callers_and_find_references_mark_a_call_inside_a_function_literal() {
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "main.go",
            "package main\n\nimport \"sync\"\n\nfunc parse(s string) int { return len(s) }\n\n\
             func direct() int {\n\treturn parse(\"a\")\n}\n\n\
             func deferred() func() int {\n\treturn sync.OnceValue(func() int {\n\t\treturn parse(\"b\")\n\t})\n}\n\n\
             func both() {\n\tgo func() { parse(\"c\") }()\n\tparse(\"d\")\n}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let callers = client.answer("find_callers", &json!({"name": "parse", "hops": 1}));
    let references = client.answer("find_references", &json!({"name": "parse"}));

    let direct = r#"<ref name="direct" qn="main.direct" loc="main.go:7-9" role="consumer" hops="1" at="8"/>"#;
    let deferred = concat!(
        r#"<ref name="deferred" qn="main.deferred" loc="main.go:11-15" role="consumer" in_closure="true" "#,
        r#"hops="1" at="13"/>"#,
    );
    assert!(callers.contains(direct), "{callers}");
    assert!(callers.contains(deferred), "{callers}");
    assert!(
        references.contains(r#"<ref name="direct" qn="main.direct" lines="7-9" role="consumer" site="call" at="8"/>"#),
        "{references}"
    );
    assert!(
        references.contains(concat!(
            r#"<ref name="deferred" qn="main.deferred" lines="11-15" role="consumer" site="call" at="13" "#,
            r#"in_closure="true"/>"#,
        )),
        "{references}"
    );
    assert!(
        references.contains(
            r#"<ref name="both" qn="main.both" lines="17-20" role="consumer" site="call" at="19"/>"#
        ),
        "a caller that also calls outside every closure is one unmarked site at that call: {references}"
    );
    assert!(
        callers.contains(
            r#"<ref name="both" qn="main.both" loc="main.go:17-20" role="consumer" hops="1" at="19"/>"#
        ),
        "{callers}"
    );
}

/// The line of `answer` that records the symbol `name`, or an empty one where none does.
fn record<'a>(answer: &'a str, name: &str) -> &'a str {
    let needle = format!(r#"name="{name}""#);
    (answer.lines())
        .find(|line| line.contains(&needle))
        .unwrap_or_default()
}

#[test]
fn find_references_marks_a_go_read_inside_a_function_literal() {
    let tree = tree(&[
        ("go.mod", "module example.com/fx\n"),
        (
            "a.go",
            "package fx\n\ntype T struct {\n\tn int\n}\n\nfunc (t *T) m() int {\n\treturn 1\n}\n\n\
             func f(t *T) func() int {\n\treturn func() int {\n\t\t_ = t.m()\n\t\treturn t.n\n\t}\n}\n\n\
             func g(t *T) int {\n\treturn t.n\n}\n",
        ),
        (
            "b.go",
            "package fx\n\nfunc h(t *T) func() int {\n\t_ = t.n\n\treturn func() int { return t.n }\n}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let references = client.answer("find_references", &json!({"name": "T.n"}));

    let inside = record(&references, "f");
    assert!(inside.contains(r#"site="read" at="14""#), "{references}");
    assert!(inside.contains(r#"in_closure="true""#), "{references}");
    let outside = record(&references, "g");
    assert!(outside.contains(r#"site="read" at="19""#), "{references}");
    assert!(!outside.contains("in_closure"), "{references}");
    assert!(
        references.contains(concat!(
            r#"<ref name="h" qn="fx.h" lines="3-6" role="consumer" site="read" at="4"/>"#,
            "\n",
            r#"<ref name="h" qn="fx.h" lines="3-6" role="consumer" site="read" at="5" in_closure="true"/>"#,
        )),
        "a symbol that reads inside a literal and outside one has a record for each: {references}"
    );
}

#[test]
fn find_callers_marks_a_typescript_getter_read_inside_an_arrow_function() {
    let tree = tree(&[(
        "ts/a.ts",
        "export class C {\n  get size(): number {\n    return 1;\n  }\n\n\
         later(): () => number {\n    return () => this.size;\n  }\n\n\
         now(): number {\n    return this.size;\n  }\n}\n",
    )]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let callers = client.answer("find_callers", &json!({"name": "C.size", "hops": 1}));

    let later = record(&callers, "later");
    assert!(
        later.contains(r#"at="7""#) && later.contains(r#"in_closure="true""#),
        "{callers}"
    );
    let now = record(&callers, "now");
    assert!(
        now.contains(r#"at="11""#) && !now.contains("in_closure"),
        "{callers}"
    );
}

#[test]
fn find_callers_marks_a_csharp_property_read_inside_a_lambda() {
    let tree = tree(&[(
        "C.cs",
        "class C\n{\n    int P { get { return 1; } }\n\n\
         System.Func<int> Later()\n    {\n        return () => P;\n    }\n\n\
         int Now()\n    {\n        return P;\n    }\n}\n",
    )]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let callers = client.answer("find_callers", &json!({"name": "C.P", "hops": 1}));

    let later = record(&callers, "Later");
    assert!(
        later.contains(r#"at="7""#) && later.contains(r#"in_closure="true""#),
        "{callers}"
    );
    let now = record(&callers, "Now");
    assert!(
        now.contains(r#"at="12""#) && !now.contains("in_closure"),
        "{callers}"
    );
}

#[test]
fn read_definitions_names_vendored_code_as_its_scope() {
    let tree = go_module();
    let vendored = tree.path().join("vendor/lib");
    std::fs::create_dir_all(&vendored).expect("the directory");
    std::fs::write(
        vendored.join("lib.go"),
        "package lib\n\nfunc Carried() {}\n",
    )
    .expect("the file");
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("read_definitions", &json!({"names": ["Carried"]}));

    assert!(answer.contains(r#"scope="vendored""#), "{answer}");
}

#[test]
fn read_definitions_shows_the_repository_s_own_definition_in_any_graph_before_vendored_code() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/app\n\ngo 1.22\n"),
            ("vendor/lib/parse.go", "package lib\n\nfunc parse() {}\n"),
            ("tools/parse.py", "def parse():\n    pass\n"),
        ],
        &[
            ("read_definitions", json!({"names": ["parse"]})),
            ("read_definitions", json!({"names": ["parse"], "limit": 1})),
        ],
    );

    let python = [
        concat!(
            r#"<definition name="parse" qn="tools.parse.parse" kind="function" lang="python" "#,
            r#"loc="tools/parse.py:1-2" scope="other">"#,
        ),
        "     1\tdef parse():",
        "     2\t    pass",
        "</definition>",
    ];
    let mut whole = vec![
        r#"<definitions total="1">"#,
        r#"<name of="parse" total="2">"#,
    ];
    whole.extend(python);
    whole.extend([
        concat!(
            r#"<definition name="parse" qn="lib.parse" kind="function" lang="go" "#,
            r#"loc="vendor/lib/parse.go:3" scope="vendored">"#,
        ),
        "     3\tfunc parse() {}",
        "</definition>",
        "</name>",
        "</definitions>",
    ]);
    let mut cut = vec![
        r#"<definitions total="1">"#,
        r#"<name of="parse" total="2" shown="1" truncated="true">"#,
    ];
    cut.extend(python);
    cut.extend([
        r#"<candidate name="parse" qn="lib.parse" kind="function" loc="vendor/lib/parse.go:3" lang="go"/>"#,
        LIMIT_CUT,
        "</name>",
        "</definitions>",
    ]);
    assert_eq!(answers, [lines(&whole), lines(&cut)]);
}

#[test]
fn read_definitions_marks_each_line_it_cut_and_counts_them() {
    let tree = go_module();
    let first = format!("\ts := \"{}\"", "a".repeat(1092));
    let second = format!("\treturn s + \"{}\"", "b".repeat(1100));
    std::fs::create_dir_all(tree.path().join("long")).expect("the directory");
    std::fs::write(
        tree.path().join("long/long.go"),
        format!("package long\n\nfunc Long() string {{\n{first}\n\ts += \"c\"\n{second}\n}}\n"),
    )
    .expect("the file");
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("read_definitions", &json!({"names": ["Long"]}));

    assert_eq!(
        answer,
        lines(&[
            r#"<definitions total="1">"#,
            r#"<name of="Long" total="1">"#,
            concat!(
                r#"<definition name="Long" qn="long.Long" kind="function" lang="go" loc="long/long.go:3-7" "#,
                r#"scope="other" cut_lines="2">"#,
            ),
            "     3\tfunc Long() string {",
            &format!("     4\t{} [... omitted 76 bytes]", &first[..1024]),
            "     5\t\ts += \"c\"",
            &format!("     6\t{} [... omitted 90 bytes]", &second[..1024]),
            "     7\t}",
            "</definition>",
            "</name>",
            LINE_CUT,
            "</definitions>",
        ])
    );
}

#[test]
fn read_definitions_names_no_way_past_a_cut_line_its_size_left_out() {
    let tree = go_module();
    let body = |long_at: usize| {
        let mut body = String::new();
        for at in 0..400 {
            let fill = if at == long_at { 1100 } else { 100 };
            writeln!(body, "\t_ = \"{}\"", "f".repeat(fill)).expect("a string takes the text");
        }
        body
    };
    std::fs::create_dir_all(tree.path().join("long")).expect("the directory");
    std::fs::write(
        tree.path().join("long/long.go"),
        format!(
            "package long\n\nfunc Kept() {{\n{}}}\n\nfunc Hidden() {{\n{}}}\n",
            body(5),
            body(390)
        ),
    )
    .expect("the file");
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let kept = client.answer("read_definitions", &json!({"names": ["Kept"]}));
    let hidden = client.answer("read_definitions", &json!({"names": ["Hidden"]}));

    for answer in [&kept, &hidden] {
        assert!(answer.contains("truncated=\"true\""), "{answer}");
        assert!(
            answer.contains("the answer's size cut this body"),
            "{answer}"
        );
    }
    assert!(kept.contains("cut_lines=\"1\""), "{kept}");
    assert!(
        kept.ends_with(&format!("</name>\n{LINE_CUT}\n</definitions>")),
        "{kept}"
    );
    assert!(!hidden.contains("cut_lines="), "{hidden}");
    assert!(!hidden.contains("[... omitted"), "{hidden}");
    assert!(!hidden.contains(LINE_CUT), "{hidden}");
}

#[test]
fn read_definitions_names_the_lines_past_its_500_line_cap() {
    let tree = go_module();
    let mut source = String::from("package long\n\nfunc Long() {\n");
    for at in 0..600 {
        writeln!(source, "\t_ = {at}").expect("a string takes the text");
    }
    source.push_str("}\n");
    std::fs::create_dir_all(tree.path().join("long")).expect("the directory");
    std::fs::write(tree.path().join("long/long.go"), source).expect("the file");
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("read_definitions", &json!({"names": ["Long"]}));

    assert!(
        answer.contains(r#"loc="long/long.go:3-604" scope="other" truncated="true">"#),
        "{answer}"
    );
    assert!(
        answer.contains(
            "\n   502\t\t_ = 498\na fixed cap cut this body - a read of lines 503-604 of its file lists the rest\n\
             </definition>"
        ),
        "{answer}"
    );
}

/// A Go module whose `long/long.go` holds `Short` on line 3 and four functions `Long0` to `Long3` of 400 lines of
/// `filler` each, the last a line past the byte cap, which together pass the size of a `read_definitions` answer;
/// the function `Long{n}` starts on line `5 + 403 * n`.
fn long_bodies(filler: &str) -> tempfile::TempDir {
    let mut source = String::from("package long\n\nfunc Short() {}\n");
    for name in 0..4 {
        let _ = write!(source, "\nfunc Long{name}() {{\n");
        for _ in 0..399 {
            let _ = writeln!(source, "{filler}");
        }
        let _ = writeln!(source, "\t_ = \"{}\"", "y".repeat(1100));
        source.push_str("}\n");
    }
    let tree = go_module();
    std::fs::create_dir_all(tree.path().join("long")).expect("the directory");
    std::fs::write(tree.path().join("long/long.go"), source).expect("the file");
    tree
}

const LONG_BODIES: [&str; 5] = ["Short", "Long0", "Long1", "Long2", "Long3"];

#[test]
fn read_definitions_cuts_each_body_to_the_same_lines_where_the_answer_would_pass_its_size() {
    let filler = format!("\t_ = \"{}\"", "x".repeat(40));
    let tree = long_bodies(&filler);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("read_definitions", &json!({"names": LONG_BODIES}));

    assert!(
        !answer.contains("cut_lines"),
        "a line the byte cap cut is counted only where the answer shows it: {answer}"
    );
    assert!(
        answer.contains(concat!(
            r#"<definition name="Short" qn="long.Short" kind="function" lang="go" loc="long/long.go:3" "#,
            "scope=\"other\">\n     3\tfunc Short() {}\n</definition>"
        )),
        "a short body stays whole: {answer}"
    );
    let shown = answer
        .lines()
        .filter(|line| line.ends_with(&filler))
        .count()
        / 4;
    let cut: Vec<&str> = (answer.lines())
        .filter(|line| line.starts_with("the answer's size cut this body"))
        .collect();
    let lines: Vec<String> = (0..4)
        .map(|at| {
            let start = 5 + 403 * at;
            format!(
                "the answer's size cut this body - a read of lines {}-{} of its file lists the rest",
                start + 1 + shown,
                start + 401
            )
        })
        .collect();
    assert_eq!(
        cut, lines,
        "each long body shows its first {shown} lines: {answer}"
    );
    let marks = cut.iter().map(|line| line.len() + 1).sum::<usize>()
        + answer.matches(r#" truncated="true""#).count() * r#" truncated="true""#.len();
    let line = format!("   406{filler}").len() + 1;
    assert!(
        answer.len() - marks <= 40_000 && answer.len() - marks + 4 * line > 40_000,
        "the answer fills 40,000 bytes past its cut marks, and one more line of each long body would pass them: {}",
        answer.len() - marks
    );
}

#[test]
fn read_definitions_names_fewer_names_for_the_rest_of_a_body_its_size_cut_in_a_resized_file() {
    let tree = long_bodies(&format!("\t_ = \"{}\"", "x".repeat(40)));
    let mut client = Client::start(&[]);
    client.index(tree.path());
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(tree.path().join("long/long.go"))
        .expect("the file");
    std::io::Write::write_all(&mut file, b"// grown\n").expect("the file takes a line");

    let answer = client.answer("read_definitions", &json!({"names": LONG_BODIES}));

    let cut: Vec<&str> = (answer.lines())
        .filter(|line| line.starts_with("the answer's size cut this body"))
        .collect();
    assert_eq!(
        cut,
        ["the answer's size cut this body - read_definitions of fewer names lists the rest"; 4],
        "{answer}"
    );
}

#[test]
fn read_definitions_names_no_read_past_the_end_of_a_file_that_ends_before_the_span() {
    let original = "package a\n\nfunc Long() int {\n\tx := 1\n\tx++\n\tx++\n\treturn x\n}\n";
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        ("a/a.go", original),
    ]);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());
    let path = tree.path().join("a/a.go");
    let one_line = "func Long() int { x := 1; x++; x++; return x }";
    let width = original.len() - 1;
    let rewrites = [
        format!("{:<width$}\n", format!("package a\n\n{one_line}")),
        format!("{:<width$}\n", "package a"),
        format!("package a\n\n{one_line}\n"),
    ];

    let answers: Vec<String> = rewrites
        .iter()
        .map(|text| {
            std::fs::write(&path, text).expect("the file is rewritten");
            client.answer("read_definitions", &json!({"names": ["Long"]}))
        })
        .collect();

    let answer = |flags: &str, body: &[&str]| {
        let open = format!(
            r#"<definition name="Long" qn="a.Long" kind="function" lang="go" loc="a/a.go:3-8" scope="other" {flags}>"#
        );
        let mut all = vec![
            r#"<definitions total="1">"#,
            r#"<name of="Long" total="1">"#,
            &open,
        ];
        all.extend_from_slice(body);
        all.extend(["</definition>", "</name>", "</definitions>"]);
        lines(&all)
    };
    let kept = format!("     3\t{one_line} ");
    assert_eq!(
        answers,
        [
            answer(r#"truncated="true" resized="true""#, &[&kept]),
            lines(&[
                r#"<definitions total="1">"#,
                r#"<name of="Long" total="1">"#,
                concat!(
                    r#"<definition name="Long" qn="a.Long" kind="function" lang="go" loc="a/a.go:3-8" scope="other" "#,
                    r#"truncated="true" resized="true" sig="func Long() int"/>"#,
                ),
                "</name>",
                "</definitions>",
            ]),
            answer(
                r#"truncated="true" resized="true""#,
                &[&format!("     3\t{one_line}")]
            ),
        ]
    );
}

#[test]
fn read_definitions_answers_each_body_with_its_doc_comment() {
    let answers = answers(&[
        (
            "read_definitions",
            json!({"names": ["Greet", "Missing"], "from": "pkg/service.go"}),
        ),
        ("read_definitions", json!({"names": ["New"], "limit": 1})),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<definitions total="2">"#,
                r#"<name of="Greet" total="1">"#,
                concat!(
                    r#"<definition name="Greet" qn="pkg.Service.Greet" owner="Service" kind="method" lang="go" "#,
                    r#"loc="pkg/service.go:12-14" scope="same-directory">"#,
                ),
                "    11\t// Greet greets name.",
                "    12\tfunc (s *Service) Greet(name string) string {",
                "    13\t\treturn \"hi \" + name",
                "    14\t}",
                "</definition>",
                "</name>",
                r#"<name of="Missing" total="0">no symbol matches - find_symbols can pin the exact name</name>"#,
                "</definitions>",
            ]),
            lines(&[
                r#"<definitions total="1">"#,
                r#"<name of="New" total="1">"#,
                concat!(
                    r#"<definition name="New" qn="pkg.New" kind="function" lang="go" loc="pkg/service.go:7-9" "#,
                    r#"scope="other">"#,
                ),
                "     6\t// New builds a Service.",
                "     7\tfunc New() *Service {",
                "     8\t\treturn &Service{}",
                "     9\t}",
                "</definition>",
                "</name>",
                "</definitions>",
            ]),
        ]
    );
}

#[test]
fn read_definitions_ends_each_name_its_limit_cut_with_the_line_that_names_limit() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/app\n\ngo 1.22\n"),
            ("a/a.go", "package a\n\nfunc Open() {}\n"),
            ("b/b.go", "package b\n\nfunc Open() {}\n"),
            ("c/c.go", "package c\n\nfunc Shut() {}\n"),
        ],
        &[
            (
                "read_definitions",
                json!({"names": ["Open", "Shut"], "limit": 1}),
            ),
            ("read_definitions", json!({"names": ["Open"], "limit": 2})),
        ],
    );

    let (cut, whole) = (&answers[0], &answers[1]);
    assert!(
        cut.contains(r#"<name of="Open" total="2" shown="1" truncated="true">"#),
        "{cut}"
    );
    assert_eq!(cut.matches("<definition ").count(), 2, "{cut}");
    assert!(
        cut.contains(&format!(
            "</definition>\n<candidate name=\"Open\" qn=\"b.Open\" kind=\"function\" loc=\"b/b.go:3\" \
             lang=\"go\"/>\n{LIMIT_CUT}\n</name>\n<name of=\"Shut\" total=\"1\">"
        )),
        "{cut}"
    );
    assert_eq!(
        cut.matches(LIMIT_CUT).count(),
        1,
        "the name the limit did not cut ends with no line: {cut}"
    );
    assert!(
        whole.contains(r#"<name of="Open" total="2">"#) && !whole.contains(LIMIT_CUT),
        "{whole}"
    );
}

#[test]
fn read_definitions_locates_the_definitions_it_does_not_show_and_reads_one_by_path_prefix_and_line()
{
    let mut files = vec![("go.mod", "module example.com/app\n\ngo 1.22\n")];
    let packages = ["a", "b", "c", "d", "e", "f", "g", "h", "i"].map(|name| {
        (
            format!("{name}/{name}.go"),
            format!("package {name}\n\nfunc Open() {{}}\n"),
        )
    });
    files.extend(
        packages
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str())),
    );
    let answers = answers_over(
        &files,
        &[
            ("read_definitions", json!({"names": ["Open"]})),
            (
                "read_definitions",
                json!({"names": ["Open"], "path_prefix": "g/g.go", "line": 3}),
            ),
            (
                "read_definitions",
                json!({"names": ["Open"], "path_prefix": "g/", "line": 4}),
            ),
            ("read_definitions", json!({"names": ["Open"], "line": 4})),
        ],
    );

    let candidate = |name: &str| {
        format!(
            r#"<candidate name="Open" qn="{name}.Open" kind="function" loc="{name}/{name}.go:3" lang="go"/>"#
        )
    };
    let shown: Vec<String> = ["a", "b", "c"]
        .map(|name| format!("loc=\"{name}/{name}.go:3\""))
        .into();
    let (cut, picked, missed, off_line) = (&answers[0], &answers[1], &answers[2], &answers[3]);
    assert!(
        cut.contains(r#"<name of="Open" total="9" shown="3" truncated="true">"#),
        "{cut}"
    );
    assert!(shown.iter().all(|loc| cut.contains(loc.as_str())), "{cut}");
    assert!(
        cut.contains(&format!(
            "</definition>\n{}\na fixed cap cut these candidates - find_symbols of this name with limit 9 lists \
             the rest\n{LIMIT_CUT}\n</name>",
            ["d", "e", "f", "g", "h"].map(candidate).join("\n")
        )),
        "{cut}"
    );
    assert!(
        picked.contains(r#"<name of="Open" total="1">"#)
            && picked.contains(r#"loc="g/g.go:3""#)
            && !picked.contains("<candidate"),
        "{picked}"
    );
    assert!(
        missed.contains(
            "no definition of this name under path_prefix starts on line 4 - 9 are elsewhere:"
        ),
        "{missed}"
    );
    assert!(
        off_line.contains("no definition of this name starts on line 4 - 9 are elsewhere:"),
        "{off_line}"
    );
}

#[test]
fn read_definitions_reads_one_of_two_definitions_of_a_name_in_one_file_by_its_line() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/app\n\ngo 1.22\n"),
            (
                "j/j.go",
                "package j\n\ntype A struct{}\n\nfunc (A) Open() {}\n\ntype B struct{}\n\nfunc (B) Open() {}\n",
            ),
        ],
        &[
            (
                "read_definitions",
                json!({"names": ["Open"], "path_prefix": "j/j.go", "line": 5}),
            ),
            (
                "read_definitions",
                json!({"names": ["Open"], "path_prefix": "j/j.go", "line": 9}),
            ),
        ],
    );

    let (first, second) = (&answers[0], &answers[1]);
    assert!(
        first.contains(r#"<name of="Open" total="1">"#) && first.contains(r#"loc="j/j.go:5""#),
        "{first}"
    );
    assert!(
        second.contains(r#"<name of="Open" total="1">"#) && second.contains(r#"loc="j/j.go:9""#),
        "{second}"
    );
}

#[test]
fn read_definitions_answers_an_unknown_name_with_close_alternatives() {
    let answers = answers(&[
        ("read_definitions", json!({"names": ["Gret", "New"]})),
        (
            "read_definitions",
            json!({"names": ["Gret"], "languages": ["python"]}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<definitions total="2">"#,
                r#"<name of="Gret" total="0" one_edit="1">"#,
                "no symbol matches - did you mean:",
                concat!(
                    r#"<suggestion name="Greet" qn="pkg.Service.Greet" kind="method" lang="go" "#,
                    r#"loc="pkg/service.go:12-14"/>"#,
                ),
                "</name>",
                r#"<name of="New" total="1">"#,
                concat!(
                    r#"<definition name="New" qn="pkg.New" kind="function" lang="go" loc="pkg/service.go:7-9" "#,
                    r#"scope="other">"#,
                ),
                "     6\t// New builds a Service.",
                "     7\tfunc New() *Service {",
                "     8\t\treturn &Service{}",
                "     9\t}",
                "</definition>",
                "</name>",
                "</definitions>",
            ]),
            lines(&[
                r#"<definitions languages="python" total="1">"#,
                concat!(
                    r#"<name of="Gret" total="0">no symbol matches - find_symbols can pin the exact "#,
                    "name</name>",
                ),
                "</definitions>",
            ]),
        ]
    );
}

#[test]
fn file_outline_find_importers_and_find_implementations_answer_for_the_module() {
    let answers = answers(&[
        ("file_outline", json!({"file": "pkg/service.go"})),
        ("file_outline", json!({"file": "README.md"})),
        ("find_importers", json!({"file": "pkg/service.go"})),
        ("find_importers", json!({"file": "README.md"})),
        ("find_implementations", json!({"name": "Service"})),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<outline of="pkg/service.go" total="3">"#,
                r#"<symbol name="Service" qn="pkg.Service" kind="struct" lines="4"/>"#,
                r#"<symbol name="New" qn="pkg.New" kind="function" lines="7-9" sig="func New() *Service"/>"#,
                concat!(
                    r#"<symbol name="Greet" qn="pkg.Service.Greet" owner="Service" kind="method" lines="12-14" "#,
                    r#"sig="func (s *Service) Greet(name string) string"/>"#,
                ),
                "<note>the go graph records no embedded field - grep for one</note>",
                "</outline>",
            ]),
            format!(r#"<outline of="README.md" total="0">{NOT_HELD}</outline>"#),
            lines(&[
                r#"<importers of="pkg/service.go" total="1">"#,
                GO_COUNTS,
                r#"<file path="cmd/app/main.go"/>"#,
                "</importers>",
            ]),
            format!(r#"<importers of="README.md" total="0">{NOT_HELD}</importers>"#),
            concat!(
                r#"<implementations of="Service" total="0">the symbol is indexed but nothing implements or "#,
                "extends it</implementations>",
            )
            .to_owned(),
        ]
    );
}

#[test]
fn find_symbols_answers_fuzzy_hits_only_when_no_keyword_matches_and_counts_them_apart() {
    let tree = go_module();
    std::fs::write(tree.path().join("x.py"), "def sxerxvice():\n    pass\n")
        .expect("the file is written");
    let mut client = Client::start(&[]);
    client.index(tree.path());

    assert_eq!(
        client.answer("find_symbols", &json!({"query": "service", "limit": 1})),
        lines(&[
            r#"<symbols of="service" total="3" shown="1" truncated="true">"#,
            r#"<hit name="Service" qn="pkg.Service" kind="struct" lang="go" loc="pkg/service.go:4"/>"#,
            LIMIT_CUT,
            "</symbols>",
        ])
    );
    let underfilled = client.answer("find_symbols", &json!({"query": "service", "limit": 5}));
    assert!(
        underfilled.starts_with(r#"<symbols of="service" total="3">"#)
            && underfilled.matches("<hit ").count() == 3
            && !underfilled.contains(r#"fuzzy="true""#),
        "{underfilled}"
    );
    let fuzzy = client.answer("find_symbols", &json!({"query": "srvc", "limit": 1}));
    assert!(
        fuzzy.starts_with(r#"<symbols of="srvc" total="0" fuzzy_hits="3" fuzzy_hits_shown="1""#)
            && fuzzy.matches("<hit ").count() == 1
            && fuzzy.contains(r#"fuzzy="true""#)
            && fuzzy.contains(LIMIT_CUT),
        "{fuzzy}"
    );
}

#[test]
fn find_symbols_lists_every_keyword_match_a_limit_leaves_whatever_names_spell_the_query() {
    let tree = tree(&[(
        "x.py",
        "def run_a():\n    pass\n\ndef run_b():\n    pass\n\ndef ruN():\n    pass\n\ndef rUn():\n    pass\n",
    )]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_symbols", &json!({"query": "run", "limit": 3}));

    assert!(
        answer.starts_with(r#"<symbols of="run" total="2">"#)
            && answer.matches("<hit ").count() == 2
            && !answer.contains(r#"fuzzy="true""#),
        "{answer}"
    );
}

/// The end of a `find_implementations` answer whose list the 500-type cap cut.
const TYPES_CUT: &str = "/>\na fixed cap cut this list - types_under, or a narrower one, lists the first 500 \
                         under a path\n</implementations>";

#[test]
fn find_implementations_lists_at_most_500_across_every_graph() {
    let mut python = String::from("class Base:\n    pass\n");
    let mut typescript = String::from("class Base {}\n");
    for at in 0..300 {
        let _ = writeln!(python, "class P{at}(Base):\n    pass");
        let _ = writeln!(typescript, "class T{at} extends Base {{}}");
    }
    let tree = tree(&[("base.py", &python), ("base.ts", &typescript)]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_implementations", &json!({"name": "Base"}));

    assert_eq!(
        answer.lines().next(),
        Some(r#"<implementations of="Base" total="600" shown="500" truncated="true">"#)
    );
    assert_eq!(
        answer
            .lines()
            .filter(|line| line.starts_with("<type "))
            .count(),
        500
    );
    assert!(answer.ends_with(TYPES_CUT), "{answer}");
}

/// A Go module whose package `wide` declares the interface `Wide`, which 520 types of package `a` and 30 of package
/// `z` implement and assert.
fn wide_over_two_packages() -> tempfile::TempDir {
    let package = |name: &str, types: usize| {
        let mut text = format!("package {name}\n\nimport \"example.com/m/wide\"\n");
        for at in 0..types {
            let _ = write!(
                text,
                "\ntype T{at} struct{{}}\n\nfunc (T{at}) Run() {{}}\n\nvar _ wide.Wide = T{at}{{}}\n"
            );
        }
        text
    };
    tree(&[
        ("go.mod", "module example.com/m\n\ngo 1.22\n"),
        (
            "wide/wide.go",
            "package wide\n\ntype Wide interface{ Run() }\n",
        ),
        ("a/a.go", &package("a", 520)),
        ("z/z.go", &package("z", 30)),
    ])
}

#[test]
fn find_implementations_types_under_lists_the_implementors_past_the_cap_under_a_path() {
    let tree = wide_over_two_packages();
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let whole = client.answer("find_implementations", &json!({"name": "wide.Wide"}));
    let under = client.answer(
        "find_implementations",
        &json!({"name": "wide.Wide", "types_under": "z/"}),
    );
    let none = client.answer(
        "find_implementations",
        &json!({"name": "wide.Wide", "types_under": "wide/"}),
    );
    let capped = client.answer(
        "find_implementations",
        &json!({"name": "wide.Wide", "types_under": "a/"}),
    );

    assert!(
        whole.starts_with(
            r#"<implementations of="wide.Wide" total="550" shown="500" truncated="true">"#
        ) && !whole.contains(r#"loc="z/"#)
            && whole.ends_with(TYPES_CUT),
        "{whole}"
    );
    let listed: Vec<&str> = (under.lines())
        .filter(|line| line.starts_with("<type "))
        .collect();
    assert!(
        under.starts_with(
            r#"<implementations of="wide.Wide" types_under="z/" total="550" shown="30" excluded="520">"#
        ) && listed.len() == 30
            && listed.iter().all(|line| line.contains(r#"loc="z/z.go:"#))
            && under.ends_with("/>\n</implementations>"),
        "{under}"
    );
    assert!(
        none.starts_with(
            r#"<implementations of="wide.Wide" types_under="wide/" total="550" shown="0" excluded="550">"#
        ) && none.contains(
            "no implementor is under types_under - excluded= counts them, and a call without types_under \
             lists them as far as its cap and size allow - a Go type that holds one of its methods through an \
             embedded field is not listed"
        ) && !none.contains("<type "),
        "{none}"
    );
    let listed: Vec<&str> = (capped.lines())
        .filter(|line| line.starts_with("<type "))
        .collect();
    assert!(
        capped.starts_with(concat!(
            r#"<implementations of="wide.Wide" types_under="a/" total="550" shown="500" truncated="true" "#,
            r#"excluded="30">"#
        )) && listed.len() == 500
            && listed.iter().all(|line| line.contains(r#"loc="a/a.go:"#))
            && capped.ends_with(TYPES_CUT),
        "{capped}"
    );
}

#[test]
fn find_implementations_lists_the_implementors_of_a_wide_interface_up_to_the_answer_s_size() {
    let mut wide = String::from("package wide\n\ntype Wide interface{ Run() }\n");
    for at in 0..450 {
        let _ = write!(
            wide,
            "\ntype AnImplementationOfTheWideInterface{at:03} struct{{}}\n\n\
             func (AnImplementationOfTheWideInterface{at:03}) Run() {{}}\n"
        );
    }
    let tree = tree(&[
        ("go.mod", "module example.com/wide\n\ngo 1.22\n"),
        ("wide.go", &wide),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_implementations", &json!({"name": "wide.Wide"}));

    let records: Vec<&str> = (answer.lines())
        .filter(|line| line.starts_with("<type "))
        .collect();
    let shown = records.len();
    assert_eq!(
        answer.lines().next(),
        Some(
            format!(
                r#"<implementations of="wide.Wide" total="450" shown="{shown}" truncated="true">"#
            )
            .as_str()
        )
    );
    assert!(
        records[0].starts_with(r#"<type name="AnImplementationOfTheWideInterface000" "#),
        "the nearest implementors come first, in path order: {answer}"
    );
    let spent: usize = records.iter().map(|line| line.len() + 1).sum();
    assert!(
        spent <= 40_000 && spent + records[shown - 1].len() + 1 > 40_000,
        "the records fill the 40,000 bytes, and one more implementor would pass them: {spent}"
    );
    assert!(
        answer.ends_with(
            "/>\nthe answer's size cut this list - types_under, or a narrower one, lists the types under a path up \
             to the same size, and find_implementations of a listed type lists the types that implement it\n\
             </implementations>"
        ),
        "{answer}"
    );
}

#[test]
fn each_symbol_tool_names_find_symbols_for_the_candidates_past_its_5() {
    let packages: Vec<(String, String)> = (0..7)
        .map(|at| {
            (
                format!("p{at}/p.go"),
                format!(
                    "package p{at}\n\ntype Shape interface{{}}\n\ntype Box struct{{}}\n\nvar _ Shape = Box{{}}\n\n\
                     func Parse() {{}}\n\nfunc Run() {{\n\tParse()\n}}\n"
                ),
            )
        })
        .collect();
    let mut files = vec![
        ("go.mod", "module example.com/m\n\ngo 1.22\n"),
        ("z/z.go", "package z\n"),
    ];
    files.extend(
        packages
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str())),
    );
    let answers = answers_over(
        &files,
        &[
            ("find_callers", json!({"name": "Parse"})),
            ("find_callees", json!({"name": "Run"})),
            ("find_references", json!({"name": "Parse"})),
            ("find_implementations", json!({"name": "Shape"})),
            ("find_call_path", json!({"from": "Run", "to": "Parse"})),
            (
                "find_callers",
                json!({"name": "Parse", "path_prefix": "z/"}),
            ),
            ("find_symbols", json!({"query": "Parse", "limit": 7})),
            ("find_callers", json!({"name": "Parsx"})),
            ("find_symbols", json!({"query": "Parsx"})),
        ],
    );

    let cut = |name: &str, over: &str| {
        format!(
            "/>\na fixed cap cut these candidates - find_symbols of {name} with {over}limit 7 lists the rest\n"
        )
    };
    let go = r#"languages ["go"] and "#;
    for answer in &answers[..4] {
        assert!(answer.contains(r#"passed_over="6""#), "{answer}");
        assert!(answer.contains(&cut("this name", go)), "{answer}");
    }
    let path = &answers[4];
    for end in ["the from name", "the to name"] {
        assert!(path.contains(&cut(end, go)), "{path}");
    }
    let elsewhere = &answers[5];
    assert!(
        elsewhere.contains("7 are elsewhere:") && elsewhere.contains(&cut("this name", "")),
        "{elsewhere}"
    );
    assert!(
        answers[6].starts_with(r#"<symbols of="Parse" total="7">"#),
        "{}",
        answers[6]
    );
    for (near, tag) in answers[7..].iter().zip(["callers", "symbols"]) {
        assert!(
            near.contains(r#"one_edit="7">"#) && near.contains(r#"<suggestion name="Parse" "#),
            "{near}"
        );
        assert!(
            near.ends_with(&format!(
                "/>\na fixed cap cut these suggestions - find_symbols of a suggested name with limit 7 lists its \
                 namesakes, and no call lists the other names\n</{tag}>"
            )),
            "{near}"
        );
    }
}

/// The answers to `calls` over a tree that defines a function `Node` in seven Go packages and three Rust modules.
fn answers_over_node_namesakes(calls: &[(&str, Value)]) -> Vec<String> {
    let packages: Vec<(String, String)> = (0..7)
        .map(|at| {
            (
                format!("p{at}/p.go"),
                format!("package p{at}\n\nfunc Node() {{}}\n"),
            )
        })
        .collect();
    let mut files = vec![
        ("go.mod", "module example.com/m\n\ngo 1.22\n"),
        ("z/z.go", "package z\n"),
        ("Cargo.toml", "[package]\nname = \"r\"\n"),
        (
            "src/lib.rs",
            "mod a {\n    pub fn Node() {}\n}\nmod b {\n    pub fn Node() {}\n}\nmod c {\n    pub fn Node() {}\n}\n",
        ),
    ];
    files.extend(
        packages
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str())),
    );
    answers_over(&files, calls)
}

#[test]
fn the_candidates_line_names_the_family_whose_namesakes_its_limit_counts() {
    let answers = answers_over_node_namesakes(&[
        ("find_callers", json!({"name": "Node"})),
        (
            "find_symbols",
            json!({"query": "Node", "languages": ["go"], "limit": 7}),
        ),
        ("find_symbols", json!({"query": "Node", "limit": 7})),
        (
            "find_callers",
            json!({"name": "Node", "path_prefix": "z/", "languages": ["go"]}),
        ),
        ("find_callers", json!({"name": "Node", "path_prefix": "z/"})),
        (
            "find_call_path",
            json!({"from": "Node", "from_path_prefix": "z/", "to": "Node", "languages": ["go"]}),
        ),
    ]);

    let cut = |way: &str| {
        format!(
            "/>\na fixed cap cut these candidates - find_symbols of this name {way} lists the rest\n"
        )
    };
    for (answer, way) in [
        (&answers[0], r#"with languages ["go"] and limit 7"#),
        (&answers[3], r#"with languages ["go"] and limit 7"#),
        (&answers[4], "with limit 10"),
        (&answers[5], r#"with languages ["go"] and limit 7"#),
    ] {
        assert!(answer.contains(&cut(way)), "{answer}");
    }
    let go_namesakes = |answer: &str| {
        (0..7)
            .filter(|at| answer.contains(&format!(r#"loc="p{at}/p.go:3""#)))
            .count()
    };
    assert_eq!(go_namesakes(&answers[1]), 7, "{}", answers[1]);
    assert!(go_namesakes(&answers[2]) < 7, "{}", answers[2]);
}

#[test]
fn the_suggestions_line_names_the_languages_a_filtered_call_searched() {
    let answers = answers_over_node_namesakes(&[
        ("find_callers", json!({"name": "Nodf", "languages": ["go"]})),
        ("find_callers", json!({"name": "Nodf"})),
        (
            "find_callers",
            json!({"name": "Nodf", "languages": ["rust", "go"]}),
        ),
    ]);

    for (near, way) in [
        (&answers[0], r#"with languages ["go"] and limit 7"#),
        (&answers[1], "with limit 10"),
        (&answers[2], r#"with languages ["rust", "go"] and limit 10"#),
    ] {
        assert!(
            near.contains(&format!(
                "/>\na fixed cap cut these suggestions - find_symbols of a suggested name {way} lists its \
                 namesakes, and no call lists the other names\n"
            )),
            "{near}"
        );
    }
}

#[test]
fn find_implementations_of_a_parent_outside_the_graph_lists_the_types_past_500_under_types_under() {
    let mut python = String::from("from lib import External\n");
    for at in 0..501 {
        let _ = writeln!(python, "class P{at}(External):\n    pass");
    }
    let tree = tree(&[
        ("many/app.py", &python),
        (
            "sub/more.py",
            "from lib import External\n\nclass Q(External):\n    pass\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let whole = client.answer("find_implementations", &json!({"name": "External"}));
    let under = client.answer(
        "find_implementations",
        &json!({"name": "External", "types_under": "sub/"}),
    );
    let capped = client.answer(
        "find_implementations",
        &json!({"name": "External", "types_under": "many/"}),
    );
    let listed: Vec<&str> = (capped.lines())
        .filter(|line| line.starts_with("<type "))
        .collect();

    assert!(
        whole.starts_with(
            r#"<implementations of="External" total="502" shown="500" truncated="true" outside_graph="true">"#
        ) && !whole.contains(r#"name="Q""#)
            && whole.ends_with(TYPES_CUT),
        "{whole}"
    );
    assert!(
        under.starts_with(concat!(
            r#"<implementations of="External" types_under="sub/" total="502" shown="1" excluded="501" "#,
            r#"outside_graph="true">"#
        )) && under.lines().filter(|line| line.starts_with("<type ")).count() == 1
            && under.contains(r#"loc="sub/more.py:3"#)
            && under.ends_with("/>\n</implementations>"),
        "{under}"
    );
    assert!(
        capped.starts_with(concat!(
            r#"<implementations of="External" types_under="many/" total="502" shown="500" truncated="true" "#,
            r#"excluded="1" outside_graph="true">"#
        )) && listed.len() == 500
            && listed.iter().all(|line| line.contains(r#"loc="many/app.py:"#))
            && capped.ends_with(TYPES_CUT),
        "{capped}"
    );
}

#[test]
fn find_implementations_of_a_parent_outside_the_graph_lists_its_types_up_to_the_answer_s_size() {
    let mut python = String::from("from lib import External\n");
    for at in 0..450 {
        let _ = writeln!(
            python,
            "class AnImplementationOfTheExternalParent{at:03}(External):\n    pass"
        );
    }
    let tree = tree(&[("app.py", &python)]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_implementations", &json!({"name": "External"}));

    let records: Vec<&str> = (answer.lines())
        .filter(|line| line.starts_with("<type "))
        .collect();
    let shown = records.len();
    assert!(
        answer.starts_with(&format!(
            r#"<implementations of="External" total="450" shown="{shown}" truncated="true" outside_graph="true">"#
        )),
        "{answer}"
    );
    let spent: usize = records.iter().map(|line| line.len() + 1).sum();
    assert!(
        spent <= 40_000 && spent + records[shown - 1].len() + 1 > 40_000,
        "the records fill the 40,000 bytes, and one more type would pass them: {spent}"
    );
    assert!(
        answer.ends_with(
            "/>\nthe answer's size cut this list - types_under, or a narrower one, lists the types under a path up \
             to the same size, and find_implementations of a listed type lists the types that implement it\n\
             </implementations>"
        ),
        "{answer}"
    );
}

/// A Go module whose packages import each other in a chain: `e` imports `d`, ..., `b` imports `a`.
fn import_chain() -> tempfile::TempDir {
    tree(&[
        ("go.mod", "module example.com/chain\n\ngo 1.22\n"),
        ("a/a.go", "package a\n\nfunc A() {}\n"),
        (
            "b/b.go",
            "package b\n\nimport \"example.com/chain/a\"\n\nfunc B() { a.A() }\n",
        ),
        (
            "c/c.go",
            "package c\n\nimport \"example.com/chain/b\"\n\nfunc C() { b.B() }\n",
        ),
        (
            "d/d.go",
            "package d\n\nimport \"example.com/chain/c\"\n\nfunc D() { c.C() }\n",
        ),
        (
            "e/e.go",
            "package e\n\nimport \"example.com/chain/d\"\n\nfunc E() { d.D() }\n",
        ),
    ])
}

#[test]
fn find_importers_counts_the_importers_it_did_not_follow_past_three_hops() {
    let chain = import_chain();
    let mut client = Client::start(&[]);
    client.index(chain.path());

    assert_eq!(
        client.answer("find_importers", &json!({"file": "a/a.go"})),
        lines(&[
            r#"<importers of="a/a.go" total="3" unexpanded="1">"#,
            GO_COUNTS,
            r#"<file path="b/b.go"/>"#,
            r#"<file path="c/c.go" hops="2"/>"#,
            r#"<file path="d/d.go" hops="3"/>"#,
            "</importers>",
        ])
    );
}

#[test]
fn find_importers_follows_the_importers_as_many_hops_as_asked() {
    let chain = import_chain();
    let mut client = Client::start(&[]);
    client.index(chain.path());

    assert_eq!(
        [
            client.answer("find_importers", &json!({"file": "a/a.go", "hops": 1})),
            client.answer("find_importers", &json!({"file": "a/a.go", "hops": 5})),
        ],
        [
            lines(&[
                r#"<importers of="a/a.go" total="1" unexpanded="1">"#,
                GO_COUNTS,
                r#"<file path="b/b.go"/>"#,
                "</importers>",
            ]),
            lines(&[
                r#"<importers of="a/a.go" total="4">"#,
                GO_COUNTS,
                r#"<file path="b/b.go"/>"#,
                r#"<file path="c/c.go" hops="2"/>"#,
                r#"<file path="d/d.go" hops="3"/>"#,
                r#"<file path="e/e.go" hops="4"/>"#,
                "</importers>",
            ]),
        ]
    );
}

const CPP_COUNTS: &str = "<note>the cpp graph counts the files whose #include names this file, and none through a \
                          #include of a macro</note>";

/// A tree of `a.h` and the `count` files `i000.c`, `i001.c`, ... that each include it.
fn included_by(count: usize) -> tempfile::TempDir {
    let includers: Vec<(String, &str)> = (0..count)
        .map(|at| (format!("i{at:03}.c"), "#include \"a.h\"\n"))
        .collect();
    let mut files = vec![("a.h", "int a(void);\n")];
    files.extend(includers.iter().map(|(path, text)| (path.as_str(), *text)));
    tree(&files)
}

#[test]
fn find_importers_lists_its_nearest_importers_up_to_the_limit_and_counts_every_one() {
    let tree = included_by(3);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    assert_eq!(
        [
            client.answer("find_importers", &json!({"file": "a.h", "limit": 2})),
            client.answer("find_importers", &json!({"file": "a.h", "limit": 3})),
        ],
        [
            lines(&[
                r#"<importers of="a.h" total="3" shown="2" truncated="true">"#,
                CPP_COUNTS,
                r#"<file path="i000.c"/>"#,
                r#"<file path="i001.c"/>"#,
                "the limit cut this list - a higher limit lists the rest",
                "</importers>",
            ]),
            lines(&[
                r#"<importers of="a.h" total="3">"#,
                CPP_COUNTS,
                r#"<file path="i000.c"/>"#,
                r#"<file path="i001.c"/>"#,
                r#"<file path="i002.c"/>"#,
                "</importers>",
            ]),
        ]
    );
}

#[test]
fn find_importers_lists_200_importers_by_default() {
    let tree = included_by(201);
    let mut client = Client::start(&[]);
    client.index(tree.path());
    let answer = client.answer("find_importers", &json!({"file": "a.h"}));

    assert!(
        answer.starts_with(r#"<importers of="a.h" total="201" shown="200" truncated="true">"#),
        "{answer}"
    );
    assert_eq!(answer.matches("<file ").count(), 200, "{answer}");
    assert!(answer.contains(r#"path="i199.c""#), "{answer}");
    assert!(!answer.contains(r#"path="i200.c""#), "{answer}");
}

#[test]
fn find_importers_says_what_the_language_counts_as_an_importer() {
    const COUNTS: &str = "the rust graph counts the files whose bodiless mod declaration loads this file, so a \
                          crate root has none, and not a file that only names its items in a use declaration or a \
                          path";
    let crate_tree = tree(&[
        ("Cargo.toml", "[package]\nname = \"app\"\n"),
        ("src/lib.rs", "mod render;\nmod server;\n"),
        ("src/render.rs", "pub fn draw() {}\n"),
        (
            "src/server.rs",
            "use crate::render::draw;\n\npub fn serve() { draw() }\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(crate_tree.path());

    assert_eq!(
        [
            client.answer("find_importers", &json!({"file": "src/render.rs"})),
            client.answer("find_importers", &json!({"file": "src/lib.rs"})),
        ],
        [
            lines(&[
                r#"<importers of="src/render.rs" total="1">"#,
                &format!("<note>{COUNTS}</note>"),
                r#"<file path="src/lib.rs"/>"#,
                "</importers>",
            ]),
            format!(r#"<importers of="src/lib.rs" total="0">{COUNTS}</importers>"#),
        ]
    );
}

#[test]
fn find_importers_lists_the_scripts_that_import_a_stylesheet_or_an_image() {
    let web = tree(&[
        (
            "src/app.ts",
            "import './app.css';\nimport logo from './logo.svg';\n\nexport const icon = logo;\n",
        ),
        ("src/app.css", "body { margin: 0; }\n"),
        ("src/logo.svg", "<svg/>\n"),
    ]);
    let mut client = Client::start(&[]);
    client.index(web.path());
    let jsts = concat!(
        "the jsts graph counts the files whose import, export ... from, require or import() of a string resolves ",
        r#"to this file, listed with lang="jsts""#,
    );

    assert_eq!(
        [
            client.answer("find_importers", &json!({"file": "src/app.css"})),
            client.answer("find_importers", &json!({"file": "src/logo.svg"})),
        ],
        [
            lines(&[
                r#"<importers of="src/app.css" total="1">"#,
                &format!("<note>{NOT_HELD}; {jsts}</note>"),
                r#"<file path="src/app.ts" lang="jsts"/>"#,
                "</importers>",
            ]),
            lines(&[
                r#"<importers of="src/logo.svg" total="1">"#,
                &format!("<note>{NOT_HELD}; {jsts}</note>"),
                r#"<file path="src/app.ts" lang="jsts"/>"#,
                "</importers>",
            ]),
        ]
    );
}

#[test]
fn find_call_path_and_find_references_follow_the_calls() {
    let answers = answers(&[
        ("find_call_path", json!({"from": "main", "to": "Greet"})),
        (
            "find_call_path",
            json!({"from": "main", "to": "Greet", "hops": 1}),
        ),
        ("find_references", json!({"name": "Service"})),
        (
            "find_references",
            json!({"name": "Greet", "min_confidence": "certain"}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<call_path from="main" to="Greet" total="1">"#,
                concat!(
                    r#"<match lang="go" from="main.main" from_loc="cmd/app/main.go:5-8" to="pkg.Service.Greet" "#,
                    r#"to_loc="pkg/service.go:12-14" hops="2" max_hops="8">"#,
                ),
                r#"<ref name="main" qn="main.main" loc="cmd/app/main.go:5-8" role="entry" at="7"/>"#,
                r#"<ref name="run" qn="main.run" loc="cmd/app/main.go:10-12" role="consumer" at="11"/>"#,
                "</match>",
                "</call_path>",
            ]),
            lines(&[
                r#"<call_path from="main" to="Greet" total="1">"#,
                concat!(
                    r#"<match lang="go" from="main.main" from_loc="cmd/app/main.go:5-8" to="pkg.Service.Greet" "#,
                    r#"to_loc="pkg/service.go:12-14" max_hops="1" at_hops_bound="1" callers="1" "#,
                    r#"callees="2" found="false">no call chain within 1 calls - every call "#,
                    "the graph records within 1 calls of from binds a definition it holds</match>",
                ),
                "</call_path>",
            ]),
            lines(&[
                r#"<references of="Service" total="1">"#,
                concat!(
                    r#"<match lang="go" of="Service" qn="pkg.Service" loc="pkg/service.go:4" kind="struct" "#,
                    r#"total="4" files="2" types="4">"#,
                ),
                r#"<file path="pkg/service.go" total="3">"#,
                r#"<ref name="New" qn="pkg.New" lines="7-9" role="consumer" site="type" at="7,8"/>"#,
                r#"<ref name="Greet" qn="pkg.Service.Greet" lines="12-14" role="consumer" site="type" at="12"/>"#,
                "</file>",
                r#"<file path="cmd/app/main.go" total="1">"#,
                r#"<ref name="run" qn="main.run" lines="10-12" role="consumer" site="type" at="10"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="Greet" total="1">"#,
                concat!(
                    r#"<match lang="go" of="Greet" qn="pkg.Service.Greet" loc="pkg/service.go:12-14" kind="method" "#,
                    r#"total="1" files="1" calls="1">"#,
                ),
                concat!(
                    "<note>a call through a value of the owner's type resolves only where the graph can name ",
                    "that type, so some of those calls can be missing</note>",
                ),
                r#"<file path="cmd/app/main.go" total="1">"#,
                r#"<ref name="run" qn="main.run" lines="10-12" role="consumer" site="call" at="11"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ]
    );
}

#[test]
fn find_references_lists_the_reads_and_writes_of_a_field_and_keeps_the_writers_on_request() {
    let module = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "pkg/config.go",
            "package pkg\n\ntype Config struct {\n\tTimeout int\n}\n\nfunc Load() Config {\n\
             \tc := Config{Timeout: 5}\n\tc.Timeout += 1\n\treturn c\n}\n",
        ),
        (
            "cmd/main.go",
            "package main\n\nimport \"example.com/app/pkg\"\n\nfunc main() {\n\tc := pkg.Load()\n\
             \tc.Timeout = 3\n\tprintln(c.Timeout)\n\tprintln(c.Timeout)\n}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(module.path());

    let every = client.answer("find_references", &json!({"name": "pkg.Config.Timeout"}));
    let writers = client.answer(
        "find_references",
        &json!({"name": "pkg.Config.Timeout", "access": "write"}),
    );
    let callers = client.answer("find_callers", &json!({"name": "pkg.Config.Timeout"}));

    let open = concat!(
        r#"<match lang="go" of="Timeout" qn="pkg.Config.Timeout" loc="pkg/config.go:4" kind="field" "#,
        r#"total="{count}" files="2" reads="2" writes="2" updates="1">"#,
    );
    let load = [
        r#"<ref name="Load" qn="pkg.Load" lines="7-11" role="consumer" site="write" at="8"/>"#,
        r#"<ref name="Load" qn="pkg.Load" lines="7-11" role="consumer" site="update" at="9"/>"#,
    ];
    assert_eq!(
        every,
        lines(&[
            r#"<references of="pkg.Config.Timeout" total="1">"#,
            &open.replace("{count}", "5"),
            r#"<file path="cmd/main.go" total="3">"#,
            r#"<ref name="main" qn="main.main" lines="5-10" role="entry" site="write" at="7"/>"#,
            r#"<ref name="main" qn="main.main" lines="5-10" role="entry" site="read" at="8,9"/>"#,
            "</file>",
            r#"<file path="pkg/config.go" total="2">"#,
            load[0],
            load[1],
            "</file>",
            "</match>",
            "</references>",
        ]),
        "a site per enclosing symbol, kind and line, the lines of one kind joined"
    );
    assert_eq!(
        writers,
        lines(&[
            r#"<references of="pkg.Config.Timeout" total="1">"#,
            &open.replace("{count}", "3"),
            r#"<file path="pkg/config.go" total="2">"#,
            load[0],
            load[1],
            "</file>",
            r#"<file path="cmd/main.go" total="1">"#,
            r#"<ref name="main" qn="main.main" lines="5-10" role="entry" site="write" at="7"/>"#,
            "</file>",
            "</match>",
            "</references>",
        ]),
        "an update sets the field too, and the counts still count every site"
    );
    assert!(
        callers.contains(
            "a field is read and written, not called; find_references lists its reads and writes"
        ),
        "{callers}"
    );
}

#[test]
fn find_references_lists_a_read_through_a_package_value_a_sibling_file_declares() {
    let module = tree(&[
        ("go.mod", "module example.com/probe\n\ngo 1.22\n"),
        (
            "cfg.go",
            "package probe\n\ntype Config struct {\n\tTimeout int\n}\n\nvar cfg = Config{Timeout: 5}\n",
        ),
        (
            "use.go",
            "package probe\n\ntype Client struct{}\n\nfunc (Client) Do() {}\n\nvar client Client\n\n\
             func Read() int {\n\treturn cfg.Timeout\n}\n",
        ),
        (
            "call.go",
            "package probe\n\nfunc Call() {\n\tclient.Do()\n}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(module.path());

    let answers = [
        client.answer("find_references", &json!({"name": "probe.cfg"})),
        client.answer("find_references", &json!({"name": "probe.Config.Timeout"})),
        client.answer("find_references", &json!({"name": "probe.client"})),
    ];

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="probe.cfg" total="1">"#,
                concat!(
                    r#"<match lang="go" of="cfg" qn="probe.cfg" loc="cfg.go:7" kind="variable" total="1" "#,
                    r#"files="1" reads="1">"#,
                ),
                r#"<file path="use.go" total="1">"#,
                concat!(
                    r#"<ref name="Read" qn="probe.Read" lines="9-11" role="consumer" site="read" at="10" "#,
                    r#"confidence="likely"/>"#,
                ),
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="probe.Config.Timeout" total="1">"#,
                concat!(
                    r#"<match lang="go" of="Timeout" qn="probe.Config.Timeout" loc="cfg.go:4" kind="field" "#,
                    r#"total="2" files="2" reads="1" writes="1">"#,
                ),
                r#"<file path="cfg.go" total="1">"#,
                r#"<ref name="cfg" qn="probe.cfg" lines="7" role="consumer" site="write" at="7"/>"#,
                "</file>",
                r#"<file path="use.go" total="1">"#,
                r#"<ref name="Read" qn="probe.Read" lines="9-11" role="consumer" site="read" at="10"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="probe.client" total="1">"#,
                concat!(
                    r#"<match lang="go" of="client" qn="probe.client" loc="use.go:7" kind="variable" total="1" "#,
                    r#"files="1" reads="1">"#,
                ),
                r#"<file path="call.go" total="1">"#,
                concat!(
                    r#"<ref name="Call" qn="probe.Call" lines="3-5" role="consumer" site="read" at="4" "#,
                    r#"confidence="likely"/>"#,
                ),
                "</file>",
                "</match>",
                "</references>",
            ]),
        ],
        "a selector on a value another file of the package declares reads the value and its member, and a call \
         through it reads the value"
    );
}

#[test]
fn find_references_lists_a_hot_field_by_file_most_sites_first_and_counts_what_it_leaves_out() {
    let readers: Vec<(String, String)> = (0..130)
        .map(|file| {
            let reads = if file == 30 { 9 } else { 4 };
            let body: String = (0..reads).map(|_| "\t_ = c.Timeout\n").collect();
            (
                format!("pkg/use{file:03}.go"),
                format!("package pkg\n\nfunc use{file:03}(c Config) {{\n{body}}}\n"),
            )
        })
        .collect();
    let mut files: Vec<(&str, &str)> = vec![
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "pkg/config.go",
            "package pkg\n\ntype Config struct {\n\tTimeout int\n}\n",
        ),
    ];
    files.extend(
        readers
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str())),
    );
    let module = tree(&files);
    let mut client = Client::start(&[]);
    client.index(module.path());

    let answer = client.answer("find_references", &json!({"name": "pkg.Config.Timeout"}));

    let records: Vec<&str> = answer.lines().collect();
    assert_eq!(
        records[1],
        concat!(
            r#"<match lang="go" of="Timeout" qn="pkg.Config.Timeout" loc="pkg/config.go:4" kind="field" "#,
            r#"total="525" shown="100" truncated="true" files="130" files_shown="74" reads="525">"#,
        ),
        "past the 500 sites the answer once listed, the counts still cover every site: {answer}"
    );
    assert_eq!(
        records[2..5],
        [
            r#"<file path="pkg/use030.go" total="9">"#,
            concat!(
                r#"<ref name="use030" qn="pkg.use030" lines="3-13" role="consumer" site="read" "#,
                r#"at="4,5,6,7,8,9,10,11,12"/>"#,
            ),
            "</file>",
        ],
        "the file with the most sites comes first, its sites listed: {answer}"
    );
    assert_eq!(
        records[5..8],
        [
            r#"<file path="pkg/use000.go" total="4">"#,
            r#"<ref name="use000" qn="pkg.use000" lines="3-8" role="consumer" site="read" at="4,5,6,7"/>"#,
            "</file>",
        ],
        "files of one count follow in path order: {answer}"
    );
    let partial = records
        .iter()
        .position(|record| record.contains(r#"shown="3" truncated="true">"#))
        .expect("the file where the listed sites run out says how many it lists");
    assert_eq!(
        records[partial..partial + 4],
        [
            r#"<file path="pkg/use022.go" total="4" shown="3" truncated="true">"#,
            r#"<ref name="use022" qn="pkg.use022" lines="3-8" role="consumer" site="read" at="4,5,6"/>"#,
            "</file>",
            r#"<file path="pkg/use023.go" total="4"/>"#,
        ],
        "past the listed sites, a file carries its count alone: {answer}"
    );
    assert_eq!(
        records
            .iter()
            .filter(|record| record.starts_with("<file "))
            .count(),
        74,
        "the files holding the listed sites and 50 more are named: {answer}"
    );
}

#[test]
fn find_references_sites_under_lists_the_sites_past_the_named_files_and_counts_what_it_left_out() {
    let readers: Vec<(String, String)> = (0..130)
        .map(|file| {
            (
                format!("pkg/use{file:03}.go"),
                format!("package pkg\n\nfunc use{file:03}(c Config) {{\n\t_ = c.Timeout\n\t_ = c.Timeout\n}}\n"),
            )
        })
        .collect();
    let mut files: Vec<(&str, &str)> = vec![
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "pkg/config.go",
            "package pkg\n\ntype Config struct {\n\tTimeout int\n}\n",
        ),
    ];
    files.extend(
        readers
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str())),
    );
    let answers = answers_over(
        &files,
        &[
            ("find_references", json!({"name": "pkg.Config.Timeout"})),
            (
                "find_references",
                json!({"name": "pkg.Config.Timeout", "sites_under": "pkg/use12"}),
            ),
        ],
    );

    assert!(
        !answers[0].contains("pkg/use120.go"),
        "the default answer names no file past its 100 sites and 50 more files: {}",
        answers[0]
    );
    let records: Vec<&str> = answers[1].lines().collect();
    assert_eq!(
        records[..2],
        [
            r#"<references of="pkg.Config.Timeout" sites_under="pkg/use12" total="1">"#,
            concat!(
                r#"<match lang="go" of="Timeout" qn="pkg.Config.Timeout" loc="pkg/config.go:4" kind="field" "#,
                r#"total="260" shown="20" files="130" files_shown="10" excluded="240" files_excluded="120" "#,
                r#"reads="260">"#,
            ),
        ],
        "the counts cover every site, and excluded= and files_excluded= count what sites_under left out: {}",
        answers[1]
    );
    let listed: Vec<&str> = records
        .iter()
        .filter_map(|record| record.strip_prefix(r#"<file path=""#))
        .filter_map(|record| record.split('"').next())
        .collect();
    let under: Vec<String> = (120..130).map(|file| format!("pkg/use{file}.go")).collect();
    assert_eq!(
        listed, under,
        "only the files under sites_under are listed: {}",
        answers[1]
    );
    assert_eq!(
        records[2..5],
        [
            r#"<file path="pkg/use120.go" total="2">"#,
            r#"<ref name="use120" qn="pkg.use120" lines="3-6" role="consumer" site="read" at="4,5"/>"#,
            "</file>",
        ],
        "each file under sites_under lists its sites: {}",
        answers[1]
    );
}

#[test]
fn find_references_sites_under_filters_the_file_scope_users_and_says_when_it_keeps_nothing() {
    let scripts: Vec<(String, &str)> = (0..51)
        .map(|at| (format!("bin/run{at:02}.sh"), ". lib/common.sh\nshared\n"))
        .collect();
    let mut files: Vec<(&str, &str)> = scripts
        .iter()
        .map(|(path, text)| (path.as_str(), *text))
        .collect();
    files.push(("lib/common.sh", "shared() {\n\techo shared\n}\n"));
    files.push(("tools/use.sh", ". lib/common.sh\nuse() {\n\tshared\n}\n"));
    let answers = answers_over(
        &files,
        &[
            (
                "find_references",
                json!({"name": "shared", "sites_under": "tools/"}),
            ),
            (
                "find_references",
                json!({"name": "shared", "sites_under": "bin/run0"}),
            ),
            (
                "find_references",
                json!({"name": "shared", "sites_under": "lib/"}),
            ),
        ],
    );

    let file_scope = |answer: &str| -> Vec<String> {
        answer
            .lines()
            .filter_map(|line| line.strip_prefix(r#"<file_scope path=""#))
            .filter_map(|line| line.split('"').next())
            .map(str::to_owned)
            .collect()
    };
    assert!(
        answers[0].contains(r#"file_scope="51" file_scope_shown="0" file_scope_excluded="51""#)
            && answers[0].contains(r#"<file path="tools/use.sh" total="1">"#)
            && file_scope(&answers[0]).is_empty(),
        "the site under sites_under is listed, and no file-scope user outside it: {}",
        answers[0]
    );
    let first_ten: Vec<String> = (0..10).map(|at| format!("bin/run{at:02}.sh")).collect();
    assert!(
        answers[1].contains(r#"file_scope="51" file_scope_shown="10" file_scope_excluded="41""#)
            && answers[1].contains(r#"excluded="1" files_excluded="1""#)
            && !answers[1].contains("<file "),
        "the file-scope users under sites_under are listed, the site outside it counted: {}",
        answers[1]
    );
    assert_eq!(file_scope(&answers[1]), first_ten, "{}", answers[1]);
    assert!(
        answers[2].contains(
            "no recorded site and no file_scope file is under sites_under - excluded= and file_scope_excluded= \
             count them, and a call without sites_under lists them"
        ),
        "a sites_under that keeps nothing says so: {}",
        answers[2]
    );
}

#[test]
fn a_go_field_read_binds_through_the_type_its_own_function_declares_and_not_a_namesake_elsewhere() {
    let first_and_second = "package app\n\nfunc First() int {\n\ttype fields struct {\n\t\tSize int\n\t}\n\
                            \tf := fields{Size: 1}\n\treturn f.Size\n}\n\nfunc Second() int {\n\
                            \ttype fields struct {\n\t\tLimit int\n\t}\n\tf := fields{Limit: 2}\n\
                            \treturn f.Limit\n}\n";
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/app\n\ngo 1.22\n"),
            ("app/app.go", first_and_second),
        ],
        &[
            ("find_references", json!({"name": "Limit"})),
            ("find_references", json!({"name": "Size"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="Limit" total="1">"#,
                concat!(
                    r#"<match lang="go" of="Limit" qn="app.fields.Limit" loc="app/app.go:13" kind="field" "#,
                    r#"total="2" files="1" reads="1" writes="1">"#,
                ),
                r#"<file path="app/app.go" total="2">"#,
                r#"<ref name="Second" qn="app.Second" lines="11-17" role="consumer" site="write" at="15"/>"#,
                r#"<ref name="Second" qn="app.Second" lines="11-17" role="consumer" site="read" at="16"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="Size" total="1">"#,
                concat!(
                    r#"<match lang="go" of="Size" qn="app.fields.Size" loc="app/app.go:5" kind="field" "#,
                    r#"total="2" files="1" reads="1" writes="1">"#,
                ),
                r#"<file path="app/app.go" total="2">"#,
                r#"<ref name="First" qn="app.First" lines="3-9" role="consumer" site="write" at="7"/>"#,
                r#"<ref name="First" qn="app.First" lines="3-9" role="consumer" site="read" at="8"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ],
        "each function's read and write bind the field of the type that function declares"
    );
}

#[test]
fn a_go_type_defined_over_an_interface_has_the_interface_s_methods() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/p\n\ngo 1.22\n"),
            (
                "internal/logger.go",
                "package internal\n\ntype Logger interface {\n\tInfo()\n}\n\n\
                 type Other interface {\n\tInfo()\n}\n",
            ),
            (
                "log/log.go",
                "package log\n\nimport \"example.com/p/internal\"\n\ntype DepthLogger internal.Logger\n\n\
                 func viaDefined(l DepthLogger) {\n\tl.Info()\n}\n\n\
                 func viaNamed(l internal.Logger) {\n\tl.Info()\n}\n\n\
                 func viaConversion(l internal.Logger) {\n\tDepthLogger(l).Info()\n}\n",
            ),
        ],
        &[
            ("find_callees", json!({"name": "viaDefined"})),
            ("find_callees", json!({"name": "viaConversion"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="viaDefined" total="1">"#,
                concat!(
                    r#"<match lang="go" of="viaDefined" qn="log.viaDefined" loc="log/log.go:7-9" total="1" "#,
                    r#"unexpanded="1">"#,
                ),
                concat!(
                    r#"<ref name="Info" qn="internal.Logger.Info" loc="internal/logger.go:4" role="consumer" "#,
                    r#"hops="1" at="8"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="viaConversion" total="1">"#,
                concat!(
                    r#"<match lang="go" of="viaConversion" qn="log.viaConversion" loc="log/log.go:15-17" total="2" "#,
                    r#"unexpanded="2">"#,
                ),
                concat!(
                    r#"<ref name="Info" qn="internal.Logger.Info" loc="internal/logger.go:4" role="consumer" "#,
                    r#"hops="1" at="16"/>"#,
                ),
                r#"<ref name="DepthLogger" qn="log.DepthLogger" loc="log/log.go:5" role="consumer" hops="1" at="16"/>"#,
                "</match>",
                "</callees>",
            ]),
        ],
        "a call through the defined type or a conversion to it binds the interface's method"
    );
}

#[test]
fn a_go_type_defined_over_a_struct_takes_none_of_the_struct_s_methods() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/p\n\ngo 1.22\n"),
            (
                "p.go",
                "package p\n\ntype S struct{}\n\nfunc (S) M() {}\n\ntype T S\n\n\
                 func use(t T) {\n\tt.M()\n}\n\nfunc convert(s S) {\n\tT(s).M()\n}\n",
            ),
        ],
        &[
            ("find_callees", json!({"name": "use"})),
            ("find_callees", json!({"name": "convert"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="use" total="1">"#,
                r#"<match lang="go" of="use" qn="p.use" loc="p.go:9-11" total="0" unresolved="1">"#,
                "no callees - no call in its body binds a definition the graph holds; each unresolved record is a call \
                 that binds none, and its miss says why",
                r#"<unresolved name="M" receiver="T" at="10" miss="not_admitted"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="convert" total="1">"#,
                concat!(
                    r#"<match lang="go" of="convert" qn="p.convert" loc="p.go:13-15" total="1" unexpanded="1" "#,
                    r#"unresolved="1">"#,
                ),
                r#"<ref name="T" qn="p.T" loc="p.go:7" role="consumer" hops="1" at="14"/>"#,
                r#"<unresolved name="M" receiver="T()" at="14" miss="not_admitted"/>"#,
                "</match>",
                "</callees>",
            ]),
        ],
        "neither a value of the defined type nor a conversion to it reaches the struct's method"
    );
}

#[test]
fn a_go_type_defined_over_a_struct_keeps_its_fields_and_what_they_promote() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/p\n\ngo 1.22\n"),
            (
                "a.go",
                "package p\n\ntype Inner struct{}\n\nfunc (Inner) Promoted() {}\n\ntype S struct {\n\tInner\n\
                 \tX int\n}\n\ntype T S\n\nfunc viaStruct(s S) int {\n\ts.Promoted()\n\treturn s.X\n}\n\n\
                 func viaDefined(t T) int {\n\tt.Promoted()\n\treturn t.X\n}\n",
            ),
        ],
        &[
            ("find_callees", json!({"name": "viaDefined"})),
            ("find_references", json!({"name": "S.X"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="viaDefined" total="1">"#,
                r#"<match lang="go" of="viaDefined" qn="p.viaDefined" loc="a.go:19-22" total="1" unexpanded="1">"#,
                concat!(
                    r#"<ref name="Promoted" qn="p.Inner.Promoted" loc="a.go:5" role="consumer" hops="1" "#,
                    r#"at="20"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<references of="S.X" total="1">"#,
                r#"<match lang="go" of="X" qn="p.S.X" loc="a.go:9" kind="field" total="2" files="1" reads="2">"#,
                r#"<file path="a.go" total="2">"#,
                r#"<ref name="viaStruct" qn="p.viaStruct" lines="14-17" role="consumer" site="read" at="16"/>"#,
                r#"<ref name="viaDefined" qn="p.viaDefined" lines="19-22" role="consumer" site="read" at="21"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ],
        "a defined type holds the struct's fields and what its embedded fields promote"
    );
}

/// The `M` each of `callers` of package `a` binds, read from `find_callees` over `source`.
fn methods_bound_by(source: &str, callers: &[&str]) -> Vec<(String, Vec<String>)> {
    let tree = tree(&[
        ("go.mod", "module example.com/a\n\ngo 1.22\n"),
        ("a.go", source),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());
    callers
        .iter()
        .map(|caller| {
            let answer = client.answer("find_callees", &json!({"name": format!("a.{caller}")}));
            let bound = answer
                .split(r#"<ref name="M" qn=""#)
                .skip(1)
                .filter_map(|rest| rest.split('"').next())
                .map(str::to_owned)
                .collect();
            ((*caller).to_owned(), bound)
        })
        .collect()
}

fn each_binds(cases: &[(&str, &str)]) -> Vec<(String, Vec<String>)> {
    cases
        .iter()
        .map(|&(caller, method)| (caller.to_owned(), vec![method.to_owned()]))
        .collect()
}

const GO_DECLARATIONS: &str = "package a

type E struct{}

func (E) M() {}

type Z struct{}

func (Z) M() {}

type L []E
type T L

func (L) M() {}

type F func() E
type G F

func (F) M() {}
func (G) M() {}
";

#[test]
fn a_go_value_reads_through_a_type_defined_over_a_slice_or_a_function() {
    let source = format!(
        "{GO_DECLARATIONS}
func index(t T) {{ t[0].M() }}
func direct(l L) {{ l[0].M() }}
func call(g G) {{ g().M() }}
func plain(f F) {{ f().M() }}
func dropped(t T) {{ t.M() }}
"
    );

    let mut expected = each_binds(&[
        ("index", "a.E.M"),
        ("direct", "a.E.M"),
        ("call", "a.E.M"),
        ("plain", "a.E.M"),
    ]);
    expected.push(("dropped".to_owned(), Vec::new()));
    assert_eq!(
        methods_bound_by(&source, &["index", "direct", "call", "plain", "dropped"]),
        expected,
    );
}

#[test]
fn a_go_conversion_to_a_function_type_yields_that_type() {
    let source = format!(
        "{GO_DECLARATIONS}
type A = F

func defined(f F) {{ G(f).M() }}
func plain(f func() E) {{ F(f).M() }}
func aliased(f func() E) {{ A(f).M() }}
func held(f F) {{
\tconverted := G(f)
\tconverted.M()
}}
func calledAfter(f F) {{
\tconverted := G(f)
\tconverted().M()
}}
"
    );

    assert_eq!(
        methods_bound_by(
            &source,
            &["defined", "plain", "aliased", "held", "calledAfter"]
        ),
        each_binds(&[
            ("defined", "a.G.M"),
            ("plain", "a.F.M"),
            ("aliased", "a.F.M"),
            ("held", "a.G.M"),
            ("calledAfter", "a.E.M"),
        ]),
    );
}

#[test]
fn a_go_conversion_to_a_type_its_function_declares_yields_that_type() {
    let source = "package a

type E struct{}

func (E) M() {}

type Z struct{}

func (Z) M() {}

type P struct{ E }

func useP(s struct{ E }) { P(s).M() }

func useL(s struct{ E }) {
\ttype L struct{ E }
\tL(s).M()
}

func held(s struct{ E }) {
\ttype L struct{ E }
\tconverted := L(s)
\tconverted.M()
}
";

    assert_eq!(
        methods_bound_by(source, &["useP", "useL", "held"]),
        each_binds(&[("useP", "a.E.M"), ("useL", "a.E.M"), ("held", "a.E.M")]),
    );
}

#[test]
fn a_go_conversion_to_a_parenthesized_type_binds_as_the_bare_one() {
    let source = "package a

import \"unsafe\"

type E struct{ Data int }

func (E) M() {}

type Z struct{}

func (Z) M() {}

func plain(s struct{ Data int }) { E(s).M() }

func pointer(p unsafe.Pointer) { (*E)(p).M() }

func local(p unsafe.Pointer) {
\ttype L struct{ E }
\t(*L)(p).M()
}

func held(p unsafe.Pointer) {
\tconverted := (*E)(p)
\tconverted.M()
}
";

    assert_eq!(
        methods_bound_by(source, &["plain", "pointer", "local", "held"]),
        each_binds(&[
            ("plain", "a.E.M"),
            ("pointer", "a.E.M"),
            ("local", "a.E.M"),
            ("held", "a.E.M"),
        ]),
    );
}

const GO_ITERATORS: &str = "type Each func(yield func(E) bool)
type Over iter.Seq2[Z, E]
type Alias = Over

type Tree struct{ each iter.Seq[E] }

func (Tree) All() iter.Seq[E] { return nil }
func (Tree) Pairs() iter.Seq2[Z, E] { return nil }
func (Tree) Walk(yield func(E) bool) {}
func (Tree) Chunks() iter.Seq[[]E] { return nil }

func Free(yield func(Z, E) bool) {}

type Source interface { All() iter.Seq[E] }

func result(t Tree) {
\tfor e := range t.All() {
\t\te.M()
\t}
}
func first(t Tree) {
\tfor z, _ := range t.Pairs() {
\t\tz.M()
\t}
}
func second(t Tree) {
\tfor _, e := range t.Pairs() {
\t\te.M()
\t}
}
func containers(t Tree) {
\tfor es := range t.Chunks() {
\t\tes[0].M()
\t}
}
func method(t Tree) {
\tfor e := range t.Walk {
\t\te.M()
\t}
}
func free() {
\tfor _, e := range Free {
\t\te.M()
\t}
}
func field(t Tree) {
\tfor e := range t.each {
\t\te.M()
\t}
}
func named(each Each) {
\tfor e := range each {
\t\te.M()
\t}
}
func overAlias(pairs Alias) {
\tfor z := range pairs {
\t\tz.M()
\t}
}
func dispatched(s Source) {
\tfor e := range s.All() {
\t\te.M()
\t}
}
func closure() {
\tyields := func(yield func(E) bool) {}
\tfor e := range yields {
\t\te.M()
\t}
}
";

#[test]
fn a_go_range_over_a_function_reads_the_values_the_function_yields() {
    let declarations = GO_DECLARATIONS.replacen("package a", "package a\n\nimport \"iter\"", 1);
    let source = format!("{declarations}\n{GO_ITERATORS}");

    let cases = [
        ("result", "a.E.M"),
        ("first", "a.Z.M"),
        ("second", "a.E.M"),
        ("containers", "a.E.M"),
        ("method", "a.E.M"),
        ("free", "a.E.M"),
        ("field", "a.E.M"),
        ("named", "a.E.M"),
        ("overAlias", "a.Z.M"),
        ("dispatched", "a.E.M"),
        ("closure", "a.E.M"),
    ];
    assert_eq!(
        methods_bound_by(&source, &cases.map(|(caller, _)| caller)),
        each_binds(&cases),
    );
}

const GO_BODY_TYPES: &str = "package a

type E struct{}

func (E) M() {}

type Z struct{}

func (Z) M() {}

type P struct{ E }

func shadowed(s struct{ Z }) {
\ttype P struct{ Z }
\tP(s).M()
}

func declared() {
\ttype P struct{ Z }
\tvar p P
\tp.M()
}

func literal() {
\ttype P struct{ Z }
\tP{}.M()
}

func allocated() {
\ttype P struct{ Z }
\tnew(P).M()
}

func expression() {
\ttype P struct{ Z }
\tP.M(P{})
}

func before(s struct{ E }) {
\tP(s).M()
\ttype P struct{ Z }
\t_ = P{}
}

func past() {
\t{
\t\ttype P struct{ Z }
\t\t_ = P{}
\t}
\tP{}.M()
}

func siblings() {
\t{
\t\ttype B struct{ E }
\t\tB{}.M()
\t}
\t{
\t\ttype B struct{ Z }
\t\tB{}.M()
\t}
}

func embedded() {
\ttype I struct{ Z }
\ttype O struct{ I }
\tO{}.M()
}
";

#[test]
fn a_go_type_a_body_declares_reads_as_the_scope_at_the_site_gives_it() {
    let mut expected = each_binds(&[
        ("shadowed", "a.Z.M"),
        ("declared", "a.Z.M"),
        ("literal", "a.Z.M"),
        ("allocated", "a.Z.M"),
        ("expression", "a.Z.M"),
        ("before", "a.E.M"),
        ("past", "a.E.M"),
    ]);
    expected.push((
        "siblings".to_owned(),
        vec!["a.E.M".to_owned(), "a.Z.M".to_owned()],
    ));
    expected.push(("embedded".to_owned(), vec!["a.Z.M".to_owned()]));
    assert_eq!(
        methods_bound_by(
            GO_BODY_TYPES,
            &[
                "shadowed",
                "declared",
                "literal",
                "allocated",
                "expression",
                "before",
                "past",
                "siblings",
                "embedded",
            ]
        ),
        expected,
    );
}

#[test]
fn a_go_value_of_a_function_type_is_called_wherever_it_is_held() {
    let source = format!(
        "{GO_DECLARATIONS}
type A = F
type AG = G
type Literal = func() E
type LiteralTwo = func() (Z, E)

type S struct {{
\tG
\tNamed G
}}

type Two func() (Z, E)
type TwoDefined Two

var held G

func source() E {{ return E{{}} }}

func packageValue() {{ held().M() }}
func embedded(s S) {{ s.G().M() }}
func field(s S) {{ s.Named().M() }}
func alias(a A) {{ a().M() }}
func aliasOfDefined(a AG) {{ a().M() }}
func literal(l Literal) {{ l().M() }}
func literalSecond(l LiteralTwo) {{
\t_, e := l()
\te.M()
}}
func second(t TwoDefined) {{
\t_, e := t()
\te.M()
}}
func first(t TwoDefined) {{
\tz, _ := t()
\tz.M()
}}
func viaFunction() {{
\tf := source
\tf().M()
}}
"
    );

    assert_eq!(
        methods_bound_by(
            &source,
            &[
                "packageValue",
                "embedded",
                "field",
                "alias",
                "aliasOfDefined",
                "literal",
                "literalSecond",
                "second",
                "first",
                "viaFunction",
            ]
        ),
        each_binds(&[
            ("packageValue", "a.E.M"),
            ("embedded", "a.E.M"),
            ("field", "a.E.M"),
            ("alias", "a.E.M"),
            ("aliasOfDefined", "a.E.M"),
            ("literal", "a.E.M"),
            ("literalSecond", "a.E.M"),
            ("second", "a.E.M"),
            ("first", "a.Z.M"),
            ("viaFunction", "a.E.M"),
        ]),
    );
}

#[test]
fn a_go_call_of_a_function_type_with_unspelled_results_binds_none_of_its_own_methods() {
    let source = "package a

type E struct{}

func (E) M() {}

type F func() interface{ M() }

func (F) M() {}

type G func() E

func (G) M() {}

type Over F

func (Over) M() {}

type Generic[T interface{ M() }] func() T

func (Generic[T]) M() {}

type Literal func() struct{ E }

func (Literal) M() {}

type Funcs []func() E

func (Funcs) M() {}

type N func()

func (N) M() {}

func useF(f F) { f().M() }
func useG(g G) { g().M() }
func over(o Over) { o().M() }
func generic(g Generic[E]) { g().M() }
func literal(l Literal) { l().M() }
func element(c Funcs) { c[0]().M() }
func noResults(n N) {
\tn()
\tn.M()
}
";

    assert_eq!(
        methods_bound_by(
            source,
            &[
                "useF",
                "useG",
                "over",
                "generic",
                "literal",
                "element",
                "noResults",
            ]
        ),
        vec![
            ("useF".to_owned(), Vec::new()),
            ("useG".to_owned(), vec!["a.E.M".to_owned()]),
            ("over".to_owned(), Vec::new()),
            ("generic".to_owned(), Vec::new()),
            ("literal".to_owned(), Vec::new()),
            ("element".to_owned(), Vec::new()),
            ("noResults".to_owned(), vec!["a.N.M".to_owned()]),
        ],
    );
}

#[test]
fn a_go_function_type_s_results_read_past_an_alias_and_a_first_container() {
    let source = format!(
        "{GO_DECLARATIONS}
type AliasOfFunction = func() F
type AliasOfAlias = AliasOfFunction
type DefinedOverAlias AliasOfFunction

type Containers func() ([]E, Z)
type OverContainers Containers
type AliasOfContainers = func() ([]E, Z)
type OneContainer func() []E

func aliasOfFunction(a AliasOfFunction) {{ a().M() }}
func aliasOfAlias(a AliasOfAlias) {{ a().M() }}
func overAlias(d DefinedOverAlias) {{ d().M() }}
func laterResult(c Containers) {{
\t_, z := c()
\tz.M()
}}
func firstResult(c Containers) {{
\te, _ := c()
\te[0].M()
}}
func laterThroughDefined(c OverContainers) {{
\t_, z := c()
\tz.M()
}}
func laterThroughAlias(c AliasOfContainers) {{
\t_, z := c()
\tz.M()
}}
func oneContainer(c OneContainer) {{ c()[0].M() }}
"
    );

    assert_eq!(
        methods_bound_by(
            &source,
            &[
                "aliasOfFunction",
                "aliasOfAlias",
                "overAlias",
                "laterResult",
                "firstResult",
                "laterThroughDefined",
                "laterThroughAlias",
                "oneContainer",
            ]
        ),
        each_binds(&[
            ("aliasOfFunction", "a.F.M"),
            ("aliasOfAlias", "a.F.M"),
            ("overAlias", "a.F.M"),
            ("laterResult", "a.Z.M"),
            ("firstResult", "a.E.M"),
            ("laterThroughDefined", "a.Z.M"),
            ("laterThroughAlias", "a.Z.M"),
            ("oneContainer", "a.E.M"),
        ]),
    );
}

#[test]
fn a_go_element_reads_through_a_map_a_channel_an_array_and_an_alias_under_a_defined_type() {
    let source = format!(
        "{GO_DECLARATIONS}
type Mapped map[Z]E
type MappedDefined Mapped
type Chan chan E
type ChanDefined Chan
type Array [1]E
type ArrayDefined Array
type AliasOfDefined = T
type AliasOfSlice = []E
type OverAlias AliasOfSlice

func mapped(n MappedDefined) {{ n[Z{{}}].M() }}
func ranged(n MappedDefined) {{
\tfor _, value := range n {{
\t\tvalue.M()
\t}}
}}
func received(d ChanDefined) {{ (<-d).M() }}
func array(a ArrayDefined) {{ a[0].M() }}
func pointer(a *ArrayDefined) {{ a[0].M() }}
func alias(a AliasOfDefined) {{ a[0].M() }}
func overAlias(a OverAlias) {{ a[0].M() }}
func converted(l L) {{ T(l)[0].M() }}
"
    );

    assert_eq!(
        methods_bound_by(
            &source,
            &[
                "mapped",
                "ranged",
                "received",
                "array",
                "pointer",
                "alias",
                "overAlias",
                "converted",
            ]
        ),
        each_binds(&[
            ("mapped", "a.E.M"),
            ("ranged", "a.E.M"),
            ("received", "a.E.M"),
            ("array", "a.E.M"),
            ("pointer", "a.E.M"),
            ("alias", "a.E.M"),
            ("overAlias", "a.E.M"),
            ("converted", "a.E.M"),
        ]),
    );
}

#[test]
fn a_go_closure_reads_a_field_through_the_type_its_enclosing_function_declares() {
    let source = "package app\n\nfunc First() int {\n\ttype fields struct {\n\t\tSize int\n\t}\n\
                  \treturn fields{Size: 1}.Size\n}\n\nfunc Second() func() int {\n\ttype fields struct {\n\
                  \t\tSize int\n\t}\n\treturn func() int {\n\t\tf := fields{Size: 2}\n\t\tf.Size++\n\
                  \t\treturn f.Size\n\t}\n}\n";
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/app\n\ngo 1.22\n"),
            ("app/app.go", source),
        ],
        &[("find_references", json!({"name": "app.fields.Size"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<references of="app.fields.Size" total="1">"#,
            concat!(
                r#"<match lang="go" of="Size" qn="app.fields.Size" loc="app/app.go:12" kind="field" "#,
                r#"total="3" files="1" reads="1" writes="1" updates="1" passed_over="1">"#,
            ),
            r#"<file path="app/app.go" total="3">"#,
            concat!(
                r#"<ref name="Second" qn="app.Second" lines="10-19" role="consumer" "#,
                r#"site="write" at="15" in_closure="true"/>"#,
            ),
            concat!(
                r#"<ref name="Second" qn="app.Second" lines="10-19" role="consumer" "#,
                r#"site="update" at="16" in_closure="true"/>"#,
            ),
            concat!(
                r#"<ref name="Second" qn="app.Second" lines="10-19" role="consumer" "#,
                r#"site="read" at="17" in_closure="true"/>"#,
            ),
            "</file>",
            r#"<candidate name="Size" qn="app.fields.Size" kind="field" loc="app/app.go:5" sites="2"/>"#,
            "</match>",
            "</references>",
        ])],
        "the closure's sites bind Second's field, and First's two sites stay on its own"
    );
}

#[test]
fn find_references_lists_a_typescript_field_s_sites_and_says_what_an_untyped_access_leaves_out() {
    let module = tree(&[
        (
            "src/config.ts",
            "export class Config {\n  timeout = 0;\n  grow(by: number) {\n    this.timeout += by;\n  }\n}\n",
        ),
        (
            "src/main.ts",
            "import { Config } from './config';\nimport { LIMIT } from './index';\n\
             export function run(cfg: Config, raw: any) {\n  cfg.timeout = 5;\n  return cfg.timeout + raw.timeout;\n}\n\
             export const cap = () => LIMIT;\n",
        ),
        ("src/index.ts", "export { LIMIT } from './limits';\n"),
        ("src/limits.ts", "export const LIMIT = 5;\n"),
    ]);
    let mut client = Client::start(&[]);
    client.index(module.path());

    let answer = client.answer("find_references", &json!({"name": "Config.timeout"}));
    let limit = client.answer("find_references", &json!({"name": "LIMIT"}));

    assert_eq!(
        answer,
        lines(&[
            r#"<references of="Config.timeout" total="1">"#,
            concat!(
                r#"<match lang="jsts" of="timeout" qn="Config.timeout" loc="src/config.ts:2" kind="field" "#,
                r#"total="3" files="2" reads="1" writes="1" updates="1" ambiguous="1">"#,
            ),
            concat!(
                "<note>a member access on a value whose declaration spells no one type binds nothing; ambiguous ",
                "counts those</note>",
            ),
            r#"<file path="src/main.ts" total="2">"#,
            r#"<ref name="run" lines="3-6" role="consumer" site="write" at="4"/>"#,
            r#"<ref name="run" lines="3-6" role="consumer" site="read" at="5"/>"#,
            "</file>",
            r#"<file path="src/config.ts" total="1">"#,
            r#"<ref name="grow" qn="Config.grow" lines="3-5" role="consumer" site="update" at="4"/>"#,
            "</file>",
            r#"<ambiguous name="run" loc="src/main.ts:3-6" at="5" site="read"/>"#,
            "</match>",
            "</references>",
        ]),
        "this and an annotated parameter bind the field; a member of an untyped value does not"
    );
    assert_eq!(
        limit,
        lines(&[
            r#"<references of="LIMIT" total="1">"#,
            concat!(
                r#"<match lang="jsts" of="LIMIT" loc="src/limits.ts:1" kind="constant" total="1" files="1" "#,
                r#"reads="1">"#,
            ),
            r#"<file path="src/main.ts" total="1">"#,
            r#"<ref name="cap" lines="7" role="consumer" site="read" at="7"/>"#,
            "</file>",
            "</match>",
            "</references>",
        ]),
        "an imported value binds through the barrel that re-exports it"
    );
}

#[test]
fn find_references_lists_a_python_attribute_s_sites_and_a_module_value_read_through_its_module() {
    let module = tree(&[
        (
            "pkg/config.py",
            "LIMIT = 3\n\n\nclass Config:\n    def __init__(self):\n        self.timeout = 0\n\n    \
             def grow(self, by):\n        self.timeout += by\n",
        ),
        (
            "main.py",
            "from pkg import config\n\n\ndef run(cfg, other):\n    cfg.timeout = 5\n    \
             return config.LIMIT + other.timeout\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(module.path());

    let field = client.answer(
        "find_references",
        &json!({"name": "pkg.config.Config.timeout"}),
    );
    let value = client.answer("find_references", &json!({"name": "pkg.config.LIMIT"}));

    assert_eq!(
        field,
        lines(&[
            r#"<references of="pkg.config.Config.timeout" total="1">"#,
            concat!(
                r#"<match lang="python" of="timeout" qn="pkg.config.Config.timeout" loc="pkg/config.py:6" "#,
                r#"kind="field" total="2" files="1" writes="1" updates="1" ambiguous="2">"#,
            ),
            concat!(
                "<note>an attribute of a value whose class the extraction cannot name binds only where one field ",
                "of the name is in its own file; ambiguous counts the rest</note>",
            ),
            r#"<file path="pkg/config.py" total="2">"#,
            r#"<ref name="__init__" qn="pkg.config.Config.__init__" lines="5-6" role="entry" site="write" at="6"/>"#,
            r#"<ref name="grow" qn="pkg.config.Config.grow" lines="8-9" role="consumer" site="update" at="9"/>"#,
            "</file>",
            r#"<ambiguous name="run" qn="main.run" loc="main.py:4-6" at="5" site="write"/>"#,
            r#"<ambiguous name="run" qn="main.run" loc="main.py:4-6" at="6" site="read"/>"#,
            "</match>",
            "</references>",
        ]),
        "the attribute a method assigns is a field its methods set; an attribute of a parameter does not bind"
    );
    assert_eq!(
        value,
        lines(&[
            r#"<references of="pkg.config.LIMIT" total="1">"#,
            concat!(
                r#"<match lang="python" of="LIMIT" qn="pkg.config.LIMIT" loc="pkg/config.py:1" kind="variable" "#,
                r#"total="1" files="1" reads="1">"#,
            ),
            r#"<file path="main.py" total="1">"#,
            r#"<ref name="run" qn="main.run" lines="4-6" role="consumer" site="read" at="6"/>"#,
            "</file>",
            "</match>",
            "</references>",
        ]),
        "a module the file imports names its own value"
    );
}

#[test]
fn find_references_lists_the_read_a_python_class_body_makes_of_its_own_attribute() {
    let module = tree(&[(
        "devices.py",
        "class Devices:\n    ONE = \"one\"\n    TWO = \"two\"\n    KNOWN = (ONE, TWO)\n\n\n\
         def known():\n    return Devices.KNOWN\n\n\nMODULE = 1\n\n\ndef read_module():\n    return MODULE\n",
    )]);
    let mut client = Client::start(&[]);
    client.index(module.path());

    for (name, line) in [("ONE", 2), ("TWO", 3)] {
        assert_eq!(
            client.answer("find_references", &json!({"name": name})),
            lines(&[
                &format!(r#"<references of="{name}" total="1">"#),
                &format!(
                    "<match lang=\"python\" of=\"{name}\" qn=\"devices.Devices.{name}\" loc=\"devices.py:{line}\" \
                     kind=\"field\" total=\"1\" files=\"1\" reads=\"1\">"
                ),
                concat!(
                    "<note>an attribute of a value whose class the extraction cannot name binds only where one field ",
                    "of the name is in its own file; ambiguous counts the rest</note>",
                ),
                r#"<file path="devices.py" total="1">"#,
                r#"<ref name="Devices" qn="devices.Devices" lines="1-4" role="consumer" site="read" at="4"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            "the class body reads {name}"
        );
    }
}

#[test]
fn find_references_lists_a_cpp_field_s_sites_and_says_what_an_untyped_access_leaves_out() {
    let module = tree(&[
        (
            "widget.h",
            "struct Widget {\n  int width;\n  void grow();\n};\nstruct Pane {\n  int width;\n};\n",
        ),
        (
            "widget.cpp",
            "#include \"widget.h\"\n\nvoid Widget::grow() {\n  width += 1;\n}\n\n\
             void paint(Widget &widget) {\n  widget.width = 3;\n  draw(widget.width);\n  draw(make().width);\n}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(module.path());

    let answer = client.answer("find_references", &json!({"name": "Widget::width"}));

    assert_eq!(
        answer,
        lines(&[
            r#"<references of="Widget::width" total="1">"#,
            concat!(
                r#"<match lang="cpp" of="width" qn="Widget::width" loc="widget.h:2" kind="field" total="3" "#,
                r#"files="1" reads="1" writes="1" updates="1" ambiguous="1">"#,
            ),
            concat!(
                "<note>a member access on a value whose type the graph cannot name binds only where one field of the ",
                "name is in the file or the files it includes; ambiguous counts the rest</note>",
            ),
            r#"<file path="widget.cpp" total="3">"#,
            r#"<ref name="grow" qn="Widget::grow" lines="3-5" role="consumer" site="update" at="4"/>"#,
            r#"<ref name="paint" lines="7-11" role="consumer" site="write" at="8"/>"#,
            r#"<ref name="paint" lines="7-11" role="consumer" site="read" at="9"/>"#,
            "</file>",
            r#"<ambiguous name="paint" loc="widget.cpp:7-11" at="10" site="read"/>"#,
            "</match>",
            "</references>",
        ]),
        "the own class's field and one on a declared value bind; one on a returned value two structs offer does not, \
         and is listed as ambiguous"
    );
}

#[test]
fn find_references_says_the_rust_graph_records_no_use_of_a_type_as_one() {
    let answers = answers_over(
        &[
            ("Cargo.toml", "[package]\nname = \"app\"\n"),
            ("src/lib.rs", "mod run;\nmod watch;\n"),
            (
                "src/watch.rs",
                "pub struct Watcher {\n    pub id: u32,\n}\n\npub struct Point(pub u32);\n",
            ),
            (
                "src/run.rs",
                "use crate::watch::{Point, Watcher};\n\npub fn start(watcher: &Watcher) -> Point {\n    \
                 Point(watcher.id)\n}\n",
            ),
        ],
        &[
            ("find_references", json!({"name": "Watcher"})),
            ("find_references", json!({"name": "Point"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="Watcher" total="1">"#,
                concat!(
                    r#"<match lang="rust" of="Watcher" loc="src/watch.rs:1-3" kind="struct" total="0">no recorded "#,
                    "site - the rust graph records no use of a type where code names it as one, such as a ",
                    "declaration, a signature, a generic argument or an import, so this does not show that nothing ",
                    "uses the type; grep finds where code names it</match>",
                ),
                "</references>",
            ]),
            lines(&[
                r#"<references of="Point" total="1">"#,
                concat!(
                    r#"<match lang="rust" of="Point" loc="src/watch.rs:5" kind="struct" total="1" files="1" "#,
                    r#"calls="1">"#,
                ),
                concat!(
                    "<note>the rust graph records no use of a type where code names it as one, such as a ",
                    "declaration, a signature, a generic argument or an import, so every such use is missing from ",
                    "this answer</note>",
                ),
                r#"<file path="src/run.rs" total="1">"#,
                r#"<ref name="start" lines="3-5" role="consumer" site="call" at="4"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ],
        "a type named only in a signature and an import has no recorded site, and a tuple struct's constructor call \
         is one, certain through the import"
    );
}

fn sites_of_each(source: &str, names: &[&str]) -> Vec<Vec<String>> {
    let calls: Vec<_> = names
        .iter()
        .map(|&name| ("find_references", json!({ "name": name })))
        .collect();
    answers_over(
        &[
            ("Cargo.toml", "[package]\nname = \"probe\"\n"),
            ("src/lib.rs", source),
        ],
        &calls,
    )
    .iter()
    .map(|answer| {
        answer
            .lines()
            .filter(|line| line.starts_with("<ref "))
            .map(str::to_owned)
            .collect()
    })
    .collect()
}

fn read_site(qualified: &str, lines: &str, at: u32) -> String {
    let name = qualified.rsplit("::").next().unwrap_or(qualified);
    format!(
        r#"<ref name="{name}" qn="{qualified}" lines="{lines}" role="consumer" site="read" at="{at}"/>"#
    )
}

#[test]
fn find_references_credits_a_rust_bare_read_to_the_item_of_its_own_inline_module() {
    let declares = |module: &str, value: u8| {
        format!("pub mod {module} {{\n    pub static X: i32 = {value};\n}}\n")
    };
    let reads = |module: &str, value: u8| {
        let read = "    pub fn read() -> i32 {\n        X\n    }\n";
        format!("pub mod {module} {{\n    pub static X: i32 = {value};\n\n{read}}}\n")
    };
    let second_last = format!("{}\n{}", declares("first", 1), reads("second", 2));
    let second_first = format!("{}\n{}", reads("second", 2), declares("first", 1));
    let in_first = format!("{}\n{}", reads("first", 1), declares("second", 2));
    let names = ["first::X", "second::X"];

    assert_eq!(
        sites_of_each(&second_last, &names),
        [Vec::new(), vec![read_site("second::read", "8-10", 9)]],
        "the read binds its own module's item, written last"
    );
    assert_eq!(
        sites_of_each(&second_first, &names),
        [Vec::new(), vec![read_site("second::read", "4-6", 5)]],
        "the read binds its own module's item, written first"
    );
    assert_eq!(
        sites_of_each(&in_first, &names),
        [vec![read_site("first::read", "4-6", 5)], Vec::new()],
        "a read in the first module binds the first"
    );
}

#[test]
fn find_references_credits_a_rust_bare_read_to_the_nearest_module_that_holds_it_and_no_other() {
    let root_first = "static X: i32 = 0;

mod inner {
    pub static X: i32 = 1;
    pub fn read() -> i32 {
        X
    }
}
";
    let module_first = "mod inner {
    pub static X: i32 = 1;
}

static X: i32 = 0;

fn read() -> i32 {
    X
}
";
    let beside = "mod outer {
    pub static X: i32 = 1;
    pub mod inner {
        pub static X: i32 = 2;
    }
    pub fn read() -> i32 {
        X
    }
}
";
    let undeclared = "pub mod first {
    pub static X: i32 = 1;
}

pub mod third {
    pub fn read() -> i32 {
        X
    }
}
";

    assert_eq!(
        sites_of_each(root_first, &["inner::X"]),
        [vec![read_site("inner::read", "5-7", 6)]],
        "a module's item hides the file root's, written before it"
    );
    assert_eq!(
        sites_of_each(module_first, &["inner::X"]),
        [Vec::<String>::new()],
        "a read at the file root reaches no inline module's item"
    );
    assert_eq!(
        sites_of_each(beside, &["outer::X", "outer::inner::X"]),
        [vec![read_site("outer::read", "6-8", 7)], Vec::new()],
        "a module the read is outside of holds no item it reaches"
    );
    assert_eq!(
        sites_of_each(undeclared, &["first::X"]),
        [Vec::<String>::new()],
        "a module that declares no item of the name keeps no read of it"
    );
}

#[test]
fn find_references_credits_a_rust_bare_read_past_a_module_of_its_name_and_within_its_cfg_block() {
    let module_of_the_name = "fn handler() {}

mod test {
    use super::*;

    fn run() {
        let _ = handler;
    }

    mod handler {}
}
";
    assert_eq!(
        sites_of_each(module_of_the_name, &["handler"]),
        [vec![read_site("test::run", "6-8", 7)]],
        "a module is no value, so the item a glob brings in binds"
    );

    let blocks = "#[cfg(unix)]
mod gate {
    pub static X: i32 = 1;
    pub fn read() -> i32 {
        X
    }
}

#[cfg(not(unix))]
mod gate {
    pub static X: i32 = 2;
    pub fn read() -> i32 {
        X
    }
}
";
    let answers = answers_over(
        &[
            ("Cargo.toml", "[package]\nname = \"probe\"\n"),
            ("src/lib.rs", blocks),
        ],
        &[
            ("find_references", json!({"name": "gate::X", "line": 3})),
            ("find_references", json!({"name": "gate::X", "line": 11})),
        ],
    );
    let of_block = |answer: &str| {
        (answer.lines())
            .filter(|line| line.starts_with("<ref "))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        [of_block(&answers[0]), of_block(&answers[1])],
        [
            vec![read_site("gate::read", "4-6", 5)],
            vec![read_site("gate::read", "12-14", 13)]
        ],
        "a read binds the item of the block of its module that holds it"
    );
}

#[test]
fn find_references_keeps_its_answer_for_a_type_where_go_and_python_record_type_uses() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/app\n\ngo 1.22\n"),
            ("pkg/kinds.go", "package pkg\n\ntype Spare struct{}\n"),
            (
                "models.py",
                "class Config:\n    pass\n\n\nclass Spare:\n    pass\n\n\ndef load(path):\n    \
                 config: Config = path\n    return config\n",
            ),
        ],
        &[
            ("find_references", json!({"name": "Spare"})),
            ("find_references", json!({"name": "Config"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="Spare" total="2">"#,
                concat!(
                    r#"<match lang="go" of="Spare" qn="pkg.Spare" loc="pkg/kinds.go:3" kind="struct" "#,
                    r#"total="0">no recorded site - resolved calls can omit dynamic or unresolved ones, and uses "#,
                    "other than calls are recorded only where the graph records them, so this does not show that ",
                    "nothing uses the symbol</match>",
                ),
                concat!(
                    r#"<match lang="python" of="Spare" qn="models.Spare" loc="models.py:5-6" kind="class" "#,
                    r#"total="0">no recorded site - resolved calls can omit dynamic or unresolved ones, and uses "#,
                    "other than calls are recorded only where the graph records them, so this does not show that ",
                    "nothing uses the symbol</match>",
                ),
                "</references>",
            ]),
            lines(&[
                r#"<references of="Config" total="1">"#,
                concat!(
                    r#"<match lang="python" of="Config" qn="models.Config" loc="models.py:1-2" kind="class" "#,
                    r#"total="1" files="1" types="1">"#,
                ),
                r#"<file path="models.py" total="1">"#,
                r#"<ref name="load" qn="models.load" lines="9-11" role="consumer" site="type" at="10"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ],
        "a language that records uses as a type keeps the caveat that fits any language, and lists the uses"
    );
}

#[test]
fn find_references_labels_a_member_read_through_a_type_a_read_and_not_a_use_as_a_type() {
    let answers = answers_over(
        &[
            ("events.ts", "export enum EventType {\n    Created,\n}\n"),
            (
                "card.ts",
                "import { EventType } from \"./events\";\n\nexport function kind() {\n    \
                 return EventType.Created;\n}\n",
            ),
            (
                "palette.py",
                "class Palette:\n    default = 1\n\n\ndef pick(palette: Palette):\n    \
                 return Palette.default\n",
            ),
        ],
        &[
            ("find_references", json!({"name": "EventType"})),
            ("find_references", json!({"name": "Palette"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="EventType" total="1">"#,
                concat!(
                    r#"<match lang="jsts" of="EventType" loc="events.ts:1-3" kind="enum" total="1" files="1" "#,
                    r#"reads="1">"#,
                ),
                concat!(
                    "<note>the jsts graph records no use of a type where code names it as one, such as a ",
                    "declaration, a signature, a generic argument or an import, so every such use is missing from ",
                    "this answer</note>",
                ),
                r#"<file path="card.ts" total="1">"#,
                r#"<ref name="kind" lines="3-5" role="consumer" site="read" at="4"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="Palette" total="1">"#,
                concat!(
                    r#"<match lang="python" of="Palette" qn="palette.Palette" loc="palette.py:1-2" kind="class" "#,
                    r#"total="2" files="1" types="1" reads="1">"#,
                ),
                r#"<file path="palette.py" total="2">"#,
                r#"<ref name="pick" qn="palette.pick" lines="5-6" role="consumer" site="type" at="5"/>"#,
                r#"<ref name="pick" qn="palette.pick" lines="5-6" role="consumer" site="read" at="6"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ],
        "a member taken through a type reads the type as a value, and an annotation names it as a type"
    );
}

#[test]
fn find_references_keeps_the_uses_as_a_type_alone_or_among_the_reads() {
    let answers = answers_over(
        &[(
            "palette.py",
            "class Palette:\n    default = 1\n\n\ndef pick(palette: Palette):\n    return Palette.default\n",
        )],
        &[
            (
                "find_references",
                json!({"name": "Palette", "access": "type"}),
            ),
            (
                "find_references",
                json!({"name": "Palette", "access": "read"}),
            ),
        ],
    );
    let site = |lines: &str, kind: &str, at: u32| {
        format!(
            r#"<ref name="pick" qn="palette.pick" lines="{lines}" role="consumer" site="{kind}" at="{at}"/>"#
        )
    };
    let counts = r#"files="1" types="1" reads="1">"#;
    let head = r#"<match lang="python" of="Palette" qn="palette.Palette" loc="palette.py:1-2" kind="class" "#;

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="Palette" total="1">"#,
                &format!(r#"{head}total="1" {counts}"#),
                r#"<file path="palette.py" total="1">"#,
                &site("5-6", "type", 5),
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="Palette" total="1">"#,
                &format!(r#"{head}total="2" {counts}"#),
                r#"<file path="palette.py" total="2">"#,
                &site("5-6", "type", 5),
                &site("5-6", "read", 6),
                "</file>",
                "</match>",
                "</references>",
            ]),
        ],
        "type keeps the annotation alone, and read keeps it beside the read through the class"
    );
}

#[test]
fn find_references_names_the_language_that_records_no_read_or_write_of_the_symbol_s_kind() {
    let answers = answers_over(
        &[
            ("Cargo.toml", "[package]\nname = \"app\"\n"),
            ("src/lib.rs", "mod shapes;\n"),
            (
                "src/shapes.rs",
                "pub struct Point {\n    pub x: u32,\n}\n\npub fn shift(p: &mut Point) {\n    p.x += 1;\n}\n",
            ),
            (
                "tools/run.sh",
                "LOG=/tmp/log\nrun() {\n  echo \"$LOG\"\n}\n",
            ),
            (
                "tools/clean.sh",
                "TMP=/tmp/work\nclean() {\n  rm -rf \"$TMP\"\n  trap TMP EXIT\n}\n",
            ),
        ],
        &[
            ("find_references", json!({"name": "Point::x"})),
            ("find_references", json!({"name": "LOG"})),
            ("find_references", json!({"name": "TMP"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="Point::x" total="1">"#,
                concat!(
                    r#"<match lang="rust" of="x" qn="Point::x" loc="src/shapes.rs:2" kind="field" total="0">no "#,
                    "recorded site - the rust graph records no read or write of a field, so this does not show that ",
                    "nothing uses the field; grep finds where code names it</match>",
                ),
                "</references>",
            ]),
            lines(&[
                r#"<references of="LOG" total="1">"#,
                concat!(
                    r#"<match lang="bash" of="LOG" loc="tools/run.sh:1" kind="variable" total="0">no recorded "#,
                    "site - the bash graph records no read or write of a variable, so this does not show that ",
                    "nothing uses the variable; grep finds where code names it</match>",
                ),
                "</references>",
            ]),
            lines(&[
                r#"<references of="TMP" total="1">"#,
                concat!(
                    r#"<match lang="bash" of="TMP" loc="tools/clean.sh:1" kind="variable" total="1" files="1" "#,
                    r#"reads="1">"#,
                ),
                concat!(
                    "<note>the bash graph records no read or write of a variable, so every such use is missing from ",
                    "this answer</note>",
                ),
                r#"<file path="tools/clean.sh" total="1">"#,
                r#"<ref name="clean" lines="2-5" role="consumer" site="read" at="4"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ],
        "a field or a variable its language records no read or write of has no recorded site, and the answer says why; \
         a handler word that spells the name lists under a note that every read and write is missing"
    );
}

#[test]
fn a_find_references_candidate_names_the_uses_its_language_records_none_of() {
    let answers = answers_over(
        &[
            ("Cargo.toml", "[package]\nname = \"app\"\n"),
            (
                "src/lib.rs",
                "pub struct S {\n    pub value: u32,\n}\n\npub fn value() -> u32 {\n    1\n}\n\n\
                 pub fn f(s: &S) -> u32 {\n    s.value\n}\n",
            ),
            (
                "stat.c",
                "struct stat {\n    int size;\n};\n\nint stat(const char *path, struct stat *buf) {\n    \
                 return 0;\n}\n\nint file_size(const char *path) {\n    struct stat buf;\n    stat(path, &buf);\n    \
                 return buf.size;\n}\n",
            ),
        ],
        &[
            ("find_references", json!({"name": "value"})),
            ("find_references", json!({"name": "stat"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="value" total="1">"#,
                concat!(
                    r#"<match lang="rust" of="value" loc="src/lib.rs:5-7" kind="function" total="0" "#,
                    r#"passed_over="1">"#,
                ),
                concat!(
                    "no recorded site - resolved calls can omit dynamic or unresolved ones, and uses other than calls ",
                    "are recorded only where the graph records them, so this does not show that nothing uses the ",
                    "symbol",
                ),
                concat!(
                    r#"<candidate name="value" qn="S::value" kind="field" loc="src/lib.rs:2" sites="0" "#,
                    r#"unrecorded="reads and writes"/>"#,
                ),
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="stat" total="1">"#,
                concat!(
                    r#"<match lang="cpp" of="stat" loc="stat.c:5-7" kind="function" total="1" files="1" calls="1" "#,
                    r#"passed_over="1">"#,
                ),
                r#"<file path="stat.c" total="1">"#,
                r#"<ref name="file_size" lines="9-13" role="consumer" site="call" at="11"/>"#,
                "</file>",
                r#"<candidate name="stat" kind="struct" loc="stat.c:1-3" sites="0" unrecorded="uses as a type"/>"#,
                "</match>",
                "</references>",
            ]),
        ],
        "a passed-over field or type whose language records none of those uses says so beside its count of sites"
    );
}

#[test]
fn find_references_says_that_no_read_of_a_function_s_local_is_recorded() {
    let answers = answers_over(
        &[(
            "src/useSearch.ts",
            "export async function useSearch(url: string) {\n    const resp = await fetch(url);\n    \
             const done = make();\n    done();\n    return resp.ok;\n}\n",
        )],
        &[
            ("find_references", json!({"name": "resp"})),
            ("find_references", json!({"name": "done"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="resp" total="1">"#,
                concat!(
                    r#"<match lang="jsts" of="resp" loc="src/useSearch.ts:2" kind="constant" total="0">no "#,
                    "recorded site - the jsts graph records no read or write of a constant local to a function ",
                    "body, so this does not show that nothing uses the constant; grep finds where code names it",
                    "</match>",
                ),
                "</references>",
            ]),
            lines(&[
                r#"<references of="done" total="1">"#,
                concat!(
                    r#"<match lang="jsts" of="done" loc="src/useSearch.ts:3" kind="constant" total="1" "#,
                    r#"files="1" calls="1">"#,
                ),
                concat!(
                    "<note>the jsts graph records no read or write of a constant local to a function body, so every ",
                    "such use is missing from this answer</note>",
                ),
                r#"<file path="src/useSearch.ts" total="1">"#,
                r#"<ref name="useSearch" lines="1-6" role="consumer" site="call" at="4"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ],
        "a body's local lists no read, and the answer says that no read of a function's local is recorded"
    );
}

#[test]
fn find_references_says_that_no_use_of_a_function_s_local_function_as_a_value_is_recorded() {
    let answers = answers_over(
        &[
            (
                "src/lib.rs",
                "pub fn outer(v: Vec<i32>) -> Vec<i32> {\n    fn double(x: i32) -> i32 {\n        x * 2\n    }\n    \
                 let first = double(1);\n    v.into_iter().map(double).chain([first]).collect()\n}\n\n\
                 fn triple(x: i32) -> i32 {\n    x * 3\n}\n\n\
                 pub fn control(v: Vec<i32>) -> Vec<i32> {\n    let first = triple(1);\n    \
                 v.into_iter().map(triple).chain([first]).collect()\n}\n",
            ),
            (
                "m.py",
                "def outer(v):\n    def double(x):\n        return x * 2\n\n    first = double(1)\n    \
                 return list(map(double, v)) + [first]\n",
            ),
        ],
        &[
            ("find_references", json!({"name": "double"})),
            ("find_references", json!({"name": "triple"})),
        ],
    );

    let note = |family: &str| {
        format!(
            "<note>the {family} graph records no use as a value of this function, so every such use is missing from \
             this answer</note>"
        )
    };
    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="double" total="2">"#,
                r#"<match lang="rust" of="double" loc="src/lib.rs:2-4" kind="function" total="1" files="1" calls="1">"#,
                &note("rust"),
                r#"<file path="src/lib.rs" total="1">"#,
                r#"<ref name="outer" lines="1-7" role="consumer" site="call" at="5"/>"#,
                "</file>",
                "</match>",
                concat!(
                    r#"<match lang="python" of="double" qn="m.double" loc="m.py:2-3" kind="function" total="1" "#,
                    r#"files="1" calls="1">"#,
                ),
                &note("python"),
                r#"<file path="m.py" total="1">"#,
                r#"<ref name="outer" qn="m.outer" lines="1-6" role="consumer" site="call" at="5"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="triple" total="1">"#,
                concat!(
                    r#"<match lang="rust" of="triple" loc="src/lib.rs:9-11" kind="function" total="2" files="1" "#,
                    r#"calls="1" reads="1">"#,
                ),
                r#"<file path="src/lib.rs" total="2">"#,
                r#"<ref name="control" lines="13-16" role="consumer" site="call" at="14"/>"#,
                r#"<ref name="control" lines="13-16" role="consumer" site="read" at="15"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ],
        "a body's local function lists its calls and says that its uses as a value are not recorded, where a module's \
         function lists its read"
    );
}

/// The answers to `calls` over a function local to a body in each language that lists one, a local function a
/// sibling calls, a module's function, a body's class and a function of a module-level object literal.
fn answers_over_body_local_functions(calls: &[(&str, Value)]) -> Vec<String> {
    answers_over(
        &[
            (
                "l.js",
                "export function outer(run) {\n  function helper() { return 1; }\n  return run(helper);\n}\n\n\
                 export function caller() {\n  function used() { return 2; }\n  return used();\n}\n\n\
                 export function lonely() { return 3; }\n\n\
                 export const route = make({\n  loader: async () => 1,\n});\n",
            ),
            (
                "m.py",
                "def outer(run):\n    class Box:\n        pass\n\n    def helper():\n        return 1\n    \
                 return run(helper)\n",
            ),
            (
                "src/lib.rs",
                "pub fn outer(run: fn(fn(u32) -> u32) -> u32) -> u32 {\n    fn helper(n: u32) -> u32 {\n        \
                 if n == 0 { 0 } else { helper(n - 1) }\n    }\n    run(helper)\n}\n",
            ),
            (
                "spec/s_spec.rb",
                "RSpec.describe \"x\" do\n  let(:helper) { 1 }\nend\n",
            ),
        ],
        calls,
    )
}

#[test]
fn find_callers_says_that_no_use_of_a_body_s_local_function_as_a_value_is_recorded() {
    let answers = answers_over_body_local_functions(&[
        ("find_callers", json!({"name": "helper"})),
        ("find_callers", json!({"name": "used"})),
        ("find_callers", json!({"name": "lonely"})),
        ("find_callers", json!({"name": "Box"})),
        ("find_callers", json!({"name": "loader"})),
    ]);

    let note = |none: &str, family: &str| {
        format!(
            "{none} - the {family} graph records no use as a value of this function, so this does not show that \
             nothing uses it; grep finds where code names it"
        )
    };
    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="helper" total="4">"#,
                &format!(
                    r#"<match lang="jsts" of="helper" loc="l.js:2" total="0">{}</match>"#,
                    note("no callers", "jsts")
                ),
                r#"<match lang="rust" of="helper" loc="src/lib.rs:2-4" total="0">"#,
                &note("no callers but itself", "rust"),
                r#"<self_call at="3"/>"#,
                "</match>",
                &format!(
                    r#"<match lang="python" of="helper" qn="m.helper" loc="m.py:5-6" total="0">{}</match>"#,
                    note("no callers", "python")
                ),
                &format!(
                    r#"<match lang="ruby" of="helper" loc="spec/s_spec.rb:2" total="0">{}</match>"#,
                    note("no callers", "ruby")
                ),
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="used" total="1">"#,
                r#"<match lang="jsts" of="used" loc="l.js:7" total="1" consumers="1">"#,
                r#"<ref name="caller" loc="l.js:6-9" role="consumer" hops="1" at="8"/>"#,
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="lonely" total="1">"#,
                concat!(
                    r#"<match lang="jsts" of="lonely" loc="l.js:11" total="0">"#,
                    "no callers - entry point, dead code, or dynamic dispatch</match>",
                ),
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="Box" total="1">"#,
                concat!(
                    r#"<match lang="python" of="Box" qn="m.Box" loc="m.py:2-3" total="0">"#,
                    "no callers - the graph holds no call that names this class; find_references lists its recorded \
                     uses</match>",
                ),
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="loader" total="1">"#,
                &format!(
                    r#"<match lang="jsts" of="loader" loc="l.js:14" total="0">{}</match>"#,
                    note("no callers", "jsts")
                ),
                "</callers>",
            ]),
        ]
    );
}

#[test]
fn find_references_names_no_function_body_for_a_module_object_literal_s_function() {
    let answers =
        answers_over_body_local_functions(&[("find_references", json!({"name": "loader"}))]);

    assert_eq!(
        answers,
        [lines(&[
            r#"<references of="loader" total="1">"#,
            concat!(
                r#"<match lang="jsts" of="loader" loc="l.js:14" kind="function" total="0">no recorded site - the "#,
                "jsts graph records no use as a value of this function, so this does not show that nothing uses the \
                 function; grep finds where code names it</match>",
            ),
            "</references>",
        ])],
        "a function of a module-level object literal is listed as a local, and its statement names no function body"
    );
}

/// The answers to `calls` over JavaScript functions passed as a value, called, and neither, a JavaScript function read
/// twice in its own file and called from another below `certain`, and a Python function passed as a value whose name a
/// bare call that binds none also calls.
fn answers_over_functions_read_as_values(calls: &[(&str, Value)]) -> Vec<String> {
    answers_over(
        &[
            (
                "m.js",
                "function handler() { return 1; }\nfunction called() { return 2; }\n\
                 function lonely() { return 3; }\nexport function outer(run) {\n  called();\n  \
                 return run(handler);\n}\n",
            ),
            ("a.py", "def helper():\n    return 1\n"),
            ("b.py", "def helper():\n    return 2\n"),
            ("c.py", "def go():\n    return helper()\n"),
            (
                "d.py",
                "import a\n\n\ndef take(run):\n    return run(a.helper)\n",
            ),
            (
                "t.js",
                "export function tick() {\n  return 1;\n}\n\nexport function hold(schedule) {\n  \
                 schedule(tick);\n  return [tick];\n}\n",
            ),
            ("u.js", "export function now() {\n  return tick();\n}\n"),
        ],
        calls,
    )
}

/// The answers to `calls` over two Python modules that define `helper`, 22 functions under `app/` and one under
/// `lib/` that call it bare, which binds neither.
fn answers_over_many_ambiguous_calls(calls: &[(&str, Value)]) -> Vec<String> {
    let callers = (0..22)
        .map(|at| format!("def go{at}():\n    return helper()\n\n\n"))
        .collect::<Vec<_>>()
        .concat();
    answers_over(
        &[
            ("a.py", "def helper():\n    return 1\n"),
            ("b.py", "def helper():\n    return 2\n"),
            ("app/c.py", &callers),
            ("lib/d.py", "def run():\n    return helper()\n"),
        ],
        calls,
    )
}

#[test]
fn find_callers_and_find_references_list_the_first_20_ambiguous_calls_and_name_the_way_to_the_rest()
{
    let answers = answers_over_many_ambiguous_calls(&[
        ("find_callers", json!({"name": "a.helper", "hops": 1})),
        ("find_references", json!({"name": "a.helper"})),
        (
            "find_references",
            json!({"name": "a.helper", "sites_under": "lib/"}),
        ),
    ]);
    let records = |answer: &str| -> Vec<String> {
        (answer.lines())
            .filter(|line| line.starts_with("<ambiguous "))
            .map(str::to_owned)
            .collect()
    };

    for (answer, cut) in [
        (
            &answers[0],
            "a fixed cap cut these ambiguous records, and no parameter raises it - find_references of the symbol \
             with sites_under lists the first 20 under a path",
        ),
        (
            &answers[1],
            "a fixed cap cut these ambiguous records, and no parameter raises it - a narrower sites_under lists the \
             first 20 under it",
        ),
    ] {
        assert!(
            answer.contains(r#"ambiguous="23" ambiguous_shown="20""#),
            "{answer}"
        );
        let listed = records(answer);
        let heads: Vec<&str> = (listed.iter())
            .map(|record| {
                record
                    .trim_end_matches("/>")
                    .trim_end_matches(r#" site="call""#)
            })
            .collect();
        let expected: Vec<String> = (0..20)
            .map(|at| {
                let line = 4 * at + 2;
                let span = format!("{}-{line}", line - 1);
                format!(r#"<ambiguous name="go{at}" qn="app.c.go{at}" loc="app/c.py:{span}" at="{line}""#)
            })
            .collect();
        assert_eq!(heads, expected, "the first 20 calls by file and line");
        let after = answer.split(listed[19].as_str()).nth(1).unwrap_or_default();
        assert!(after.starts_with(&format!("\n{cut}\n")), "{answer}");
    }
    assert!(
        answers[2].contains(r#"ambiguous="23" ambiguous_shown="1" ambiguous_excluded="22""#),
        "{}",
        answers[2]
    );
    assert_eq!(
        records(&answers[2]),
        [r#"<ambiguous name="run" qn="lib.d.run" loc="lib/d.py:1-2" at="2" site="call"/>"#],
        "sites_under keeps the ambiguous calls under it, and cuts none past the cap"
    );
}

/// What a function no caller reaches answers beside its one recorded use as a value.
const HELD_AS_A_VALUE: &str =
    "find_references lists 1 recorded use of it as a value, through which code may call it";

#[test]
fn find_callers_names_the_recorded_uses_of_a_function_as_a_value() {
    let answers = answers_over_functions_read_as_values(&[
        ("find_callers", json!({"name": "handler"})),
        ("find_callers", json!({"name": "called"})),
        ("find_callers", json!({"name": "lonely"})),
        (
            "find_callers",
            json!({"name": "helper", "path_prefix": "a.py"}),
        ),
        (
            "find_callers",
            json!({"name": "tick", "min_confidence": "certain"}),
        ),
        ("find_callers", json!({"name": "tick"})),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="handler" total="1">"#,
                &format!(
                    r#"<match lang="jsts" of="handler" loc="m.js:1" total="0">no callers - {HELD_AS_A_VALUE}</match>"#
                ),
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="called" total="1">"#,
                r#"<match lang="jsts" of="called" loc="m.js:2" total="1" consumers="1">"#,
                r#"<ref name="outer" loc="m.js:4-7" role="consumer" hops="1" at="5"/>"#,
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="lonely" total="1">"#,
                concat!(
                    r#"<match lang="jsts" of="lonely" loc="m.js:3" total="0">"#,
                    "no callers - entry point, dead code, or dynamic dispatch</match>",
                ),
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="helper" total="1">"#,
                r#"<match lang="python" of="helper" qn="a.helper" loc="a.py:1-2" total="0" ambiguous="1">"#,
                &format!(
                    "no call binds it - ambiguous counts the calls of its name that bound none because several \
                     definitions of the name may be meant, and any of them may call this function; the ambiguous \
                     records name them, and {HELD_AS_A_VALUE}"
                ),
                r#"<ambiguous name="go" qn="c.go" loc="c.py:1-2" at="2"/>"#,
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="tick" total="1">"#,
                concat!(
                    r#"<match lang="jsts" of="tick" loc="t.js:1-3" total="0" below_confidence="1">no callers at "#,
                    r#"this floor - 1 caller binds weakly, maybe another symbol: try min_confidence "any"; "#,
                    "find_references lists 2 recorded uses of it as a value, through which code may call it</match>",
                ),
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="tick" total="1">"#,
                r#"<match lang="jsts" of="tick" loc="t.js:1-3" total="1" consumers="1">"#,
                r#"<ref name="now" loc="u.js:1-3" role="consumer" confidence="likely" hops="1" at="2"/>"#,
                concat!(
                    "total counts callers alone - find_references of this symbol with path_prefix its file and line 1 ",
                    "lists 2 recorded uses of it as a value, through which code may call it",
                ),
                "</match>",
                "</callers>",
            ]),
        ]
    );
}

#[test]
fn the_impact_tools_name_the_recorded_uses_of_a_function_as_a_value_beside_its_reach() {
    let answers = answers_over_functions_read_as_values(&[
        (
            "impact_of_edit",
            json!({"file": "m.js", "start_line": 1, "end_line": 3}),
        ),
        (
            "impact_of_change",
            json!({"regions": [{"file": "m.js", "start_line": 1, "end_line": 1}]}),
        ),
        (
            "impact_of_edit",
            json!({"file": "t.js", "start_line": 1, "end_line": 3}),
        ),
        (
            "impact_of_change",
            json!({"regions": [{"file": "t.js", "start_line": 1, "end_line": 1}]}),
        ),
    ]);

    let reach_is_callers = |reach: usize, noun: &str, file: &str, uses: &str| {
        format!(
            "reach={reach} counts callers alone - find_references of this {noun} with path_prefix {file} and line 1 \
             lists {uses} of it as a value, through which code may call it"
        )
    };
    assert!(
        answers[0].contains(&format!(
            "reach_band=\"low\" sig=\"function handler()\">\n{}\n</symbol>",
            reach_is_callers(0, "symbol", "this file", "1 recorded use")
        )),
        "{}",
        answers[0]
    );
    assert_eq!(
        answers[0].matches("counts callers alone").count(),
        1,
        "no function that nothing reads as a value names such uses, whether a call reaches it or not: {}",
        answers[0]
    );
    assert!(
        answers[1].contains(&reach_is_callers(0, "seed", "its file", "1 recorded use")),
        "{}",
        answers[1]
    );
    assert!(
        answers[2].contains(&format!(
            "</callers>\n{}\n</symbol>",
            reach_is_callers(1, "symbol", "this file", "2 recorded uses")
        )),
        "a function a caller reaches names its uses as a value beside its reach: {}",
        answers[2]
    );
    assert!(
        answers[3].contains(&reach_is_callers(1, "seed", "its file", "2 recorded uses")),
        "{}",
        answers[3]
    );
}

/// The answers to `calls` over types that code names without a call, in Go, Python and C#, and a type of Rust, whose
/// graph records no use of one.
fn answers_over_named_types(calls: &[(&str, Value)]) -> Vec<String> {
    answers_over(
        &[
            ("go.mod", "module example.com/app\n\ngo 1.22\n"),
            (
                "x/a.go",
                "package x\n\ntype Conf struct{ Limit int }\n\nfunc take(c Conf) int { return c.Limit }\n\n\
                 func run(c Conf) int { return take(c) }\n\nfunc made() Conf { return Conf{Limit: 1} }\n",
            ),
            (
                "x/b.go",
                "package x\n\ntype Node struct {\n\tNext *Node\n}\n\ntype Name = string\n\n\
                 func say(n Name) {}\n",
            ),
            (
                "m.py",
                "class Made:\n    pass\n\n\ndef build():\n    made: Made = Made()\n    return made\n",
            ),
            (
                "Kind.cs",
                "enum Kind { A }\n\nclass Reader { bool Is(Kind kind) { return true; } }\n",
            ),
            (
                "src/lib.rs",
                "pub struct Held;\n\npub struct Other;\n\npub fn take(held: Held) {}\n",
            ),
        ],
        calls,
    )
}

#[test]
fn the_impact_tools_count_the_uses_of_a_type_that_its_reach_leaves_out_and_grade_no_such_reach() {
    let edit = |file: &str, line: u32| {
        (
            "impact_of_edit",
            json!({"file": file, "start_line": line, "end_line": line}),
        )
    };
    let answers = answers_over_named_types(&[
        edit("x/a.go", 3),
        (
            "impact_of_change",
            json!({"regions": [{"file": "x/a.go", "start_line": 3, "end_line": 3}]}),
        ),
        edit("x/b.go", 3),
        edit("x/b.go", 7),
        edit("m.py", 1),
        edit("Kind.cs", 1),
    ]);

    let beside = |reach: usize, noun: &str, file: &str, line: u32, uses: &str| {
        format!(
            "reach={reach} counts callers alone - find_references of this {noun} with path_prefix {file} and line \
             {line} finds {uses} of it beside calls, outside its own lines"
        )
    };
    assert_eq!(
        answers[0],
        lines(&[
            r#"<impact of="x/a.go" start_line="3" end_line="3" total="2">"#,
            concat!(
                r#"<symbol name="Conf" qn="x.Conf" kind="struct" lines="3" callers="0" callees="0" reach="0" "#,
                r#"reach_files="0">"#,
            ),
            &beside(0, "symbol", "this file", 3, "3 recorded uses"),
            "</symbol>",
            concat!(
                r#"<symbol name="Limit" qn="x.Conf.Limit" kind="field" lines="3" callers="0" users="2" callees="0" "#,
                r#"reach="3" reach_files="0" reach_band="low">"#,
            ),
            r#"<users total="2">"#,
            r#"<ref name="take" qn="x.take" loc="x/a.go:5" role="consumer" at="5"/>"#,
            r#"<ref name="made" qn="x.made" loc="x/a.go:9" role="consumer" at="9"/>"#,
            "</users>",
            "</symbol>",
            r#"<includes total="0"/>"#,
            r#"<included-by total="0"/>"#,
            "</impact>",
        ]),
        "a field keeps its users and its band"
    );
    assert!(
        answers[1].contains(&format!(
            "loc=\"x/a.go:3\" callers=\"0\" reach=\"0\">\n{}\n</seed>",
            beside(0, "seed", "its file", 3, "3 recorded uses")
        )),
        "{}",
        answers[1]
    );
    assert!(
        answers[2].contains(r#"reach="0" reach_files="0" reach_band="low"/>"#),
        "a type that its own lines alone name has no use that an edit of it reaches: {}",
        answers[2]
    );
    for (answer, line, reach, name) in [
        (&answers[3], 7, 0, "an alias"),
        (&answers[4], 1, 1, "a class that a call constructs"),
        (&answers[5], 1, 0, "an enum"),
    ] {
        assert!(
            answer.contains(&beside(
                reach,
                "symbol",
                "this file",
                line,
                "1 recorded use"
            )),
            "{name}: {answer}"
        );
        let (tag, _) = answer.split_once("counts callers alone").expect("counted");
        assert!(!tag.contains("reach_band"), "{name}: {answer}");
    }
}

/// The answers to `calls` over definitions that the top level of a file uses, of the same file or of another, alone or
/// beside a use in a definition.
fn answers_over_top_level_uses(calls: &[(&str, Value)]) -> Vec<String> {
    answers_over(
        &[
            (
                "a.py",
                "def boot():\n    return 1\n\n\ndef quiet():\n    return 2\n\n\ndef shared():\n    return 3\n\n\n\
                 LIMIT = 4\n\n\nclass Kit:\n    def run(self):\n        return 5\n\n\ndef own():\n    return 6\n\n\n\
                 own()\n",
            ),
            (
                "b.py",
                "from a import LIMIT, Kit, boot, shared\n\nboot()\nboot()\nprint(LIMIT)\nKit().run()\nshared()\n\n\n\
                 def hold():\n    return [shared, shared()]\n",
            ),
            (
                "c.py",
                "from a import Kit, shared\n\nshared()\nKit()\n\n\ndef take(kit: Kit):\n    pass\n",
            ),
            ("d.py", "from a import shared\n\nshared()\n"),
            ("go.mod", "module example.com/app\n\ngo 1.22\n"),
            (
                "s.go",
                "package app\n\ntype Lone struct {\n\tSize int\n}\n\nvar _ = Lone{Size: 1}\n",
            ),
            ("t.ts", "export class Top {}\n"),
            (
                "u.ts",
                "import { Top } from \"./t\";\n\nexport const vals = [Top];\n",
            ),
        ],
        calls,
    )
}

#[test]
fn the_impact_tools_name_the_files_whose_top_level_uses_a_symbol_and_grade_no_such_reach() {
    let subjects = [
        ("a.py", 1),
        ("a.py", 5),
        ("a.py", 9),
        ("a.py", 13),
        ("a.py", 16),
        ("a.py", 21),
        ("s.go", 3),
        ("t.ts", 1),
    ];
    let edits = subjects.map(|(file, line)| {
        (
            "impact_of_edit",
            json!({"file": file, "start_line": line, "end_line": line}),
        )
    });
    let changes = subjects.map(|(file, line)| {
        (
            "impact_of_change",
            json!({"regions": [{"file": file, "start_line": line, "end_line": line}]}),
        )
    });

    for (noun, file, answers) in [
        ("symbol", "this file", answers_over_top_level_uses(&edits)),
        ("seed", "its file", answers_over_top_level_uses(&changes)),
    ] {
        let beside = |answer: &str, line: &str| {
            assert!(
                answer.contains(&format!("\n{line}\n</{noun}>")),
                "{line}: {answer}"
            );
            assert!(!answer.contains("reach_band"), "{answer}");
        };
        beside(
            &answers[0],
            "reach=0 counts definitions alone - the top level of b.py:3 likely uses it",
        );
        assert!(
            answers[1].contains("reach_band=\"low\"") && !answers[1].contains("top level"),
            "a function that nothing uses reads as before: {}",
            answers[1]
        );
        beside(
            &answers[2],
            &format!(
                "reach=1 counts callers alone - find_references of this {noun} with path_prefix {file} and line 9 \
                 lists 1 recorded use of it as a value, through which code may call it, and 3 files whose top level \
                 likely uses it"
            ),
        );
        beside(
            &answers[3],
            "reach=0 counts definitions alone - the top level of b.py:5 likely uses it",
        );
        beside(
            &answers[4],
            &format!(
                "reach=0 counts callers alone - find_references of this {noun} with path_prefix {file} and line 16 \
                 finds 1 recorded use of it beside calls, outside its own lines, and 2 files whose top level \
                 likely uses it"
            ),
        );
        beside(
            &answers[5],
            "reach=0 counts definitions alone - the top level of a.py:25 uses it",
        );
        beside(
            &answers[6],
            "reach=0 counts definitions alone - the top level of s.go:7 uses it",
        );
        beside(
            &answers[7],
            "reach=0 counts definitions alone - the top level of u.ts:3 likely uses it",
        );
    }
}

#[test]
fn the_impact_tools_name_a_file_whose_top_level_spells_a_method_s_name_as_one_that_may_use_it() {
    let answers = answers_over_top_level_uses(&[
        (
            "impact_of_edit",
            json!({"file": "a.py", "start_line": 17, "end_line": 17}),
        ),
        (
            "impact_of_edit",
            json!({"file": "s.go", "start_line": 4, "end_line": 4}),
        ),
        (
            "find_references",
            json!({"name": "Size", "path_prefix": "s.go", "line": 4}),
        ),
    ]);

    assert!(
        answers[0].contains(
            "\nreach=0 counts definitions alone - the top level of b.py:6 may use it\n</symbol>"
        ),
        "{}",
        answers[0]
    );
    assert!(
        answers[2].contains(r#"file_scope="1""#)
            && answers[1].contains(
                r#"kind="field" lines="4" callers="0" callees="0" reach="0" reach_files="0" reach_band="low"/>"#,
            ),
        "a field keeps its band, since its name alone finds such a file: {}",
        answers[1]
    );
}

#[test]
fn the_impact_tools_name_no_top_level_use_on_a_symbol_s_own_lines() {
    let answers = answers_over(
        &[(
            "a.spec.ts",
            "beforeEach(() => {\n  reset();\n});\n\nfunction reset() {}\n",
        )],
        &[
            (
                "find_references",
                json!({"name": "beforeEach", "path_prefix": "a.spec.ts"}),
            ),
            (
                "impact_of_edit",
                json!({"file": "a.spec.ts", "start_line": 1, "end_line": 1}),
            ),
        ],
    );

    assert!(answers[0].contains(r#"file_scope="1""#), "{}", answers[0]);
    assert!(
        answers[1].contains(r#"<symbol name="beforeEach""#)
            && answers[1].contains("reach_band=\"low\"")
            && !answers[1].contains("top level"),
        "the call on its line takes the function and does not use it: {}",
        answers[1]
    );
}

#[test]
fn the_impact_tools_count_the_files_whose_top_level_uses_a_symbol_where_naming_them_is_longer() {
    let long = format!("{}/use.py", "d".repeat(100));
    let used = "from a import many, one, two\n\none()\ntwo()\nmany()\n";
    let answers = answers_over(
        &[
            (
                "a.py",
                "def one():\n    pass\n\n\ndef two():\n    pass\n\n\ndef many():\n    pass\n",
            ),
            (&long, used),
            ("b.py", "from a import many, two\n\ntwo()\nmany()\n"),
            ("c.py", "from a import many\n\nmany()\n"),
        ],
        &[(
            "impact_of_edit",
            json!({"file": "a.py", "start_line": 1, "end_line": 10}),
        )],
    );

    let listed = |line: u32, files: &str| {
        format!(
            "\nreach=0 counts definitions alone - find_references of this symbol with path_prefix this file and line \
             {line} lists {files} whose top level likely uses it\n"
        )
    };
    for line in [
        listed(1, "1 file"),
        listed(5, "2 files"),
        listed(9, "3 files"),
    ] {
        assert!(answers[0].contains(&line), "{line}: {}", answers[0]);
    }
}

#[test]
fn the_impact_tools_say_once_that_a_graph_records_no_use_of_a_type() {
    let answers = answers_over_named_types(&[
        (
            "impact_of_edit",
            json!({"file": "src/lib.rs", "start_line": 1, "end_line": 5}),
        ),
        (
            "impact_of_change",
            json!({"regions": [
                {"file": "src/lib.rs", "start_line": 1, "end_line": 5},
                {"file": "x/a.go", "start_line": 5, "end_line": 5},
            ]}),
        ),
        (
            "impact_of_edit",
            json!({"file": "src/lib.rs", "start_line": 5, "end_line": 5}),
        ),
    ]);

    let statement = "the rust graph records no use of a type where code names it as one, such as a declaration, a \
                     signature, a generic argument or an import, so no reach here counts one; grep finds where code \
                     names a type";
    assert!(
        answers[0].contains(&format!("\n{statement}\n<includes ")),
        "{}",
        answers[0]
    );
    assert!(
        answers[1].contains(&format!("\n{statement}\n</seeds>")),
        "{}",
        answers[1]
    );
    for (answer, graded) in [(&answers[0], 1), (&answers[1], 2)] {
        assert_eq!(answer.matches(statement).count(), 1, "{answer}");
        assert_eq!(
            answer.matches("reach_band").count(),
            graded,
            "the functions alone take a band: {answer}"
        );
    }
    assert!(!answers[2].contains(statement), "{}", answers[2]);
}

#[test]
fn a_type_counts_its_reads_as_a_value_beside_the_note_that_its_graph_records_no_use_of_a_type() {
    let change = |file: &str| {
        (
            "impact_of_change",
            json!({"regions": [{"file": file, "start_line": 1, "end_line": 1}]}),
        )
    };
    let edit = |file: &str, line: u32| {
        (
            "impact_of_edit",
            json!({"file": file, "start_line": line, "end_line": line}),
        )
    };
    let answers = answers_over(
        &[
            ("a.ts", "export class Conf { x = 1; }\n"),
            (
                "b.ts",
                "import { Conf } from \"./a\";\nexport function reg() { return [Conf]; }\n",
            ),
            (
                "src/lib.rs",
                "pub struct Unit;\n\npub struct Pair(pub u8);\n\npub fn units() -> [Unit; 1] {\n    [Unit]\n}\n\n\
                 pub fn pairs(of: Vec<u8>) -> Vec<Pair> {\n    of.into_iter().map(Pair).collect()\n}\n",
            ),
        ],
        &[
            edit("a.ts", 1),
            edit("src/lib.rs", 1),
            edit("src/lib.rs", 3),
            change("a.ts"),
            change("src/lib.rs"),
        ],
    );

    for (answer, family, header) in [
        (&answers[0], "jsts", "<symbol name=\"Conf\""),
        (&answers[1], "rust", "<symbol name=\"Unit\""),
        (&answers[2], "rust", "<symbol name=\"Pair\""),
        (&answers[3], "jsts", "<seed name=\"Conf\""),
        (&answers[4], "rust", "<seed name=\"Unit\""),
    ] {
        let graded = (answer.lines())
            .find(|line| line.starts_with(header))
            .map(|line| line.contains("reach_band"));
        assert_eq!(graded, Some(false), "{header}: {answer}");
        assert!(
            answer.contains(" finds 1 recorded use of it beside calls, outside its own lines"),
            "{answer}"
        );
        assert!(
            answer.contains(&format!("\nthe {family} graph records no use of a type")),
            "{answer}"
        );
    }
}

#[test]
fn find_references_says_that_no_use_of_a_function_s_local_type_is_recorded() {
    let answers = answers_over(
        &[(
            "m.py",
            "def outer():\n    class Inner:\n        def __init__(self):\n            self.depth = 1\n\n        \
                 def size(self):\n            return self.depth\n\n    p = Inner()\n    q: Inner = p\n    \
                 if isinstance(q, Inner):\n        return p.size()\n    return 0\n\n\n\
                 class Outer:\n    def __init__(self):\n        self.width = 1\n\n\n\
                 def control():\n    p = Outer()\n    q: Outer = p\n    if isinstance(q, Outer):\n        \
                 return p.width\n    return 0\n",
        )],
        &[
            ("find_references", json!({"name": "Inner"})),
            ("find_references", json!({"name": "Outer"})),
            ("find_references", json!({"name": "size"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="Inner" total="1">"#,
                concat!(
                    r#"<match lang="python" of="Inner" qn="m.Inner" loc="m.py:2-7" kind="class" total="1" files="1" "#,
                    r#"calls="1">"#,
                ),
                concat!(
                    "<note>the python graph records no use as a type or a value of a type local to a function body, ",
                    "so every such use is missing from this answer</note>",
                ),
                r#"<file path="m.py" total="1">"#,
                r#"<ref name="outer" qn="m.outer" lines="1-13" role="consumer" site="call" at="9"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="Outer" total="1">"#,
                concat!(
                    r#"<match lang="python" of="Outer" qn="m.Outer" loc="m.py:16-18" kind="class" total="3" "#,
                    r#"files="1" "#,
                    r#"calls="1" types="1" reads="1">"#,
                ),
                r#"<file path="m.py" total="3">"#,
                r#"<ref name="control" qn="m.control" lines="21-26" role="consumer" site="call" at="22"/>"#,
                r#"<ref name="control" qn="m.control" lines="21-26" role="consumer" site="type" at="23"/>"#,
                r#"<ref name="control" qn="m.control" lines="21-26" role="consumer" site="read" at="24"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="size" total="1">"#,
                concat!(
                    r#"<match lang="python" of="size" qn="m.Inner.size" loc="m.py:6-7" kind="method" total="1" "#,
                    r#"files="1" calls="1">"#,
                ),
                concat!(
                    "<note>a call through a value of the owner's type resolves only where the graph can name that ",
                    "type, so some of those calls can be missing</note>",
                ),
                r#"<file path="m.py" total="1">"#,
                r#"<ref name="outer" qn="m.outer" lines="1-13" role="consumer" site="call" at="12"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ],
        "a body's local class lists its calls and says that its uses as a type or a value are not recorded, where a \
         module's class lists them, and the local class's method keeps its call with no such statement"
    );
}

#[test]
fn find_references_states_a_go_body_s_local_type_and_a_rust_body_s_local_struct() {
    let answers = answers_over(
        &[
            (
                "m.go",
                "package m\n\nfunc outer() int {\n\ttype Shape struct{ depth int }\n\tvar s Shape\n\t\
                 return s.depth\n}\n",
            ),
            (
                "src/lib.rs",
                "pub fn outer() -> i32 {\n    struct Shape {\n        depth: i32,\n    }\n    \
                 let s: Shape = Shape { depth: 1 };\n    s.depth\n}\n",
            ),
        ],
        &[("find_references", json!({"name": "Shape"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<references of="Shape" total="2">"#,
            concat!(
                r#"<match lang="go" of="Shape" qn="m.Shape" loc="m.go:4" kind="struct" total="0">no recorded "#,
                "site - the go graph records no use as a type or a value of a type local to a function body, so ",
                "this does not show that nothing uses the type; grep finds where code names it</match>",
            ),
            concat!(
                r#"<match lang="rust" of="Shape" loc="src/lib.rs:2-4" kind="struct" total="0">no recorded site - "#,
                "the rust graph records no use as a type or a value of a type local to a function body, so this ",
                "does not show that nothing uses the type; grep finds where code names it</match>",
            ),
            "</references>",
        ])],
        "a Go body's local struct states that its uses are not recorded, and so does a Rust one, which the extraction \
         does not tell from a unit or a tuple struct"
    );
}

#[test]
fn find_references_states_both_gaps_of_a_rust_body_s_value_struct_and_the_type_gap_of_a_module_s() {
    let answers = answers_over(
        &[(
            "src/lib.rs",
            "pub struct Unit;\n\npub fn module() -> Unit {\n    let made = Unit;\n    made\n}\n\n\
             pub fn local() -> usize {\n    struct Inner;\n    let made = Inner;\n    \
             std::mem::size_of_val(&made)\n}\n\n\
             pub fn pair() -> u8 {\n    struct Pair(u8);\n    enum Mode {\n        On,\n    }\n    \
             let _ = Mode::On;\n    let make = Pair;\n    make(1).0 + Pair(2).0\n}\n",
        )],
        &[
            ("find_references", json!({"name": "Inner"})),
            ("find_references", json!({"name": "Unit"})),
            ("find_references", json!({"name": "Pair"})),
            ("find_references", json!({"name": "Mode"})),
        ],
    );

    let type_statement = "the rust graph records no use of a type where code names it as one, such as a declaration, \
                          a signature, a generic argument or an import";
    let local_statement =
        "the rust graph records no use as a type or a value of a type local to a function body";
    let no_site = |statement: &str| {
        format!(
            "no recorded site - {statement}, so this does not show that nothing uses the type; grep finds where code \
             names it</match>"
        )
    };
    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="Inner" total="1">"#,
                &format!(
                    r#"<match lang="rust" of="Inner" loc="src/lib.rs:9" kind="struct" total="0">{}"#,
                    no_site(local_statement)
                ),
                "</references>",
            ]),
            lines(&[
                r#"<references of="Unit" total="1">"#,
                r#"<match lang="rust" of="Unit" loc="src/lib.rs:1" kind="struct" total="1" files="1" reads="1">"#,
                &format!(
                    "<note>{type_statement}, so every such use is missing from this answer</note>"
                ),
                r#"<file path="src/lib.rs" total="1">"#,
                r#"<ref name="module" lines="3-6" role="consumer" site="read" at="4"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="Pair" total="1">"#,
                r#"<match lang="rust" of="Pair" loc="src/lib.rs:15" kind="struct" total="1" files="1" calls="1">"#,
                &format!(
                    "<note>{local_statement}, so every such use is missing from this answer</note>"
                ),
                r#"<file path="src/lib.rs" total="1">"#,
                r#"<ref name="pair" lines="14-22" role="consumer" site="call" at="21"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="Mode" total="1">"#,
                &format!(
                    r#"<match lang="rust" of="Mode" loc="src/lib.rs:16-18" kind="enum" total="0">{}"#,
                    no_site(type_statement)
                ),
                "</references>",
            ]),
        ],
        "a body's unit or tuple struct names its uses as a type and as a value, a module's unit struct lists its read \
         under the statement every Rust type takes, and a body's enum, which is no value, keeps that statement"
    );
}

#[test]
fn impact_of_edit_answers_the_symbols_a_range_overlaps() {
    let answers = answers(&[
        (
            "impact_of_edit",
            json!({"file": "pkg/service.go", "start_line": 12}),
        ),
        (
            "impact_of_edit",
            json!({"file": "pkg/service.go", "start_line": 1, "end_line": 2}),
        ),
        (
            "impact_of_edit",
            json!({"file": "README.md", "start_line": 1}),
        ),
        (
            "impact_of_edit",
            json!({"file": "pkg/service.go", "start_line": 12, "end_line": null}),
        ),
    ]);

    assert_eq!(
        answers[3], answers[0],
        "a null end_line reads as the end of the file"
    );
    assert_eq!(
        answers[..3],
        [
            lines(&[
                r#"<impact of="pkg/service.go" start_line="12" end_line="end" total="1">"#,
                concat!(
                    r#"<symbol name="Greet" qn="pkg.Service.Greet" kind="method" lines="12-14" callers="1" "#,
                    r#"callees="0" reach="2" reach_files="1" reach_band="low" "#,
                    r#"sig="func (s *Service) Greet(name string) string">"#,
                ),
                r#"<callers total="1">"#,
                r#"<ref name="run" qn="main.run" loc="cmd/app/main.go:10-12" role="consumer" at="11"/>"#,
                "</callers>",
                "</symbol>",
                r#"<includes total="0"/>"#,
                r#"<included-by total="1">"#,
                r#"<file path="cmd/app/main.go"/>"#,
                "</included-by>",
                "</impact>",
            ]),
            lines(&[
                r#"<impact of="pkg/service.go" start_line="1" end_line="2" total="0">"#,
                concat!(
                    "no symbols defined in this range - it may cover only file-scope code (imports, comments); ",
                    "zero symbols is not proof the edit is safe",
                ),
                r#"<includes total="0"/>"#,
                r#"<included-by total="1">"#,
                r#"<file path="cmd/app/main.go"/>"#,
                "</included-by>",
                "</impact>",
            ]),
            format!(
                r#"<impact of="README.md" start_line="1" end_line="end" total="0">{NOT_HELD}</impact>"#
            ),
        ]
    );
}

#[test]
fn impact_of_edit_lists_10_symbols_by_default_the_first_among_equal_reaches() {
    let mut source = String::from("package lib\n");
    for at in 0..11 {
        write!(source, "\nfunc F{at:02}() {{}}\n").expect("a string takes the text");
    }
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/m\n\ngo 1.22\n"),
            ("lib.go", &source),
        ],
        &[("impact_of_edit", json!({"file": "lib.go", "start_line": 1}))],
    );

    let answer = &answers[0];
    assert!(
        answer.contains(r#"total="11" shown="10" truncated="true">"#),
        "{answer}"
    );
    let listed: Vec<&str> = answer
        .lines()
        .filter_map(|line| line.strip_prefix(r#"<symbol name=""#))
        .filter_map(|line| line.split('"').next())
        .collect();
    let first: Vec<String> = (0..10).map(|at| format!("F{at:02}")).collect();
    assert_eq!(listed, first, "the first ten in source order: {answer}");
}

#[test]
fn impact_of_edit_names_the_call_that_lists_the_callers_and_callees_past_its_50() {
    let mut source = String::from("package lib\n\nfunc hub() {\n");
    for at in 0..51 {
        writeln!(source, "\tdone{at:02}()").expect("a string takes the text");
    }
    source.push_str("}\n");
    for at in 0..51 {
        write!(
            source,
            "\nfunc done{at:02}() {{}}\n\nfunc call{at:02}() {{\n\thub()\n}}\n"
        )
        .expect("a string takes the text");
    }
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/m\n\ngo 1.22\n"),
            ("lib.go", &source),
        ],
        &[
            (
                "impact_of_edit",
                json!({"file": "lib.go", "start_line": 3, "end_line": 3}),
            ),
            (
                "find_callers",
                json!({"name": "hub", "path_prefix": "lib.go", "line": 3, "hops": 1, "limit": 51}),
            ),
            (
                "find_callees",
                json!({"name": "hub", "path_prefix": "lib.go", "line": 3}),
            ),
        ],
    );

    let impact = &answers[0];
    assert!(
        impact.contains(
            "\na fixed cap cut this list - find_callers of this symbol with path_prefix this file, line 3, hops 1 \
             and limit 51 lists the rest\n</callers>"
        ),
        "{impact}"
    );
    assert!(
        impact.contains(
            "\na fixed cap cut this list - find_callees of this symbol with path_prefix this file and line 3 lists \
             the rest\n</callees>"
        ),
        "{impact}"
    );
    for (rest, tag) in [(&answers[1], "callers"), (&answers[2], "callees")] {
        assert!(rest.contains(r#"total="51""#), "{rest}");
        assert!(!rest.contains("shown="), "{tag} past the cap: {rest}");
    }
}

#[test]
fn impact_of_edit_names_the_call_that_lists_a_variable_s_users_past_its_50() {
    let mut source = String::from("package lib\n\nvar Limit = 1\n");
    for at in 0..51 {
        write!(source, "\nfunc read{at:02}() int {{\n\treturn Limit\n}}\n")
            .expect("a string takes the text");
    }
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/m\n\ngo 1.22\n"),
            ("lib.go", &source),
        ],
        &[
            (
                "impact_of_edit",
                json!({"file": "lib.go", "start_line": 3, "end_line": 3}),
            ),
            (
                "find_references",
                json!({"name": "Limit", "path_prefix": "lib.go", "line": 3}),
            ),
        ],
    );

    let (impact, rest) = (&answers[0], &answers[1]);
    assert!(
        impact.contains(
            "\na fixed cap cut this list - find_references of this symbol with path_prefix this file and line 3 \
             lists the rest\n</users>"
        ),
        "{impact}"
    );
    assert!(
        rest.contains(r#"total="51""#) && !rest.contains("shown="),
        "{rest}"
    );
}

#[test]
fn impact_of_edit_holds_a_whole_file_under_50_000_characters_by_cutting_every_list_alike() {
    let mut source = String::from("package lib\n");
    for hub in 0..10 {
        write!(source, "\nfunc Hub{hub}() {{}}\n").expect("a string takes the text");
    }
    let padding = "x".repeat(120);
    for hub in 0..10 {
        for at in 0..50 {
            write!(
                source,
                "\nfunc caller{hub}_{at:02}_{padding}() {{\n\tHub{hub}()\n}}\n"
            )
            .expect("a string takes the text");
        }
    }
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/m\n\ngo 1.22\n"),
            ("lib.go", &source),
        ],
        &[("impact_of_edit", json!({"file": "lib.go", "start_line": 1}))],
    );

    let answer = &answers[0];
    assert!(
        answer.chars().count() < 50_000,
        "{} characters",
        answer.chars().count()
    );
    let shown: Vec<&str> = answer
        .lines()
        .filter_map(|line| line.strip_prefix(r#"<callers total="50" shown=""#))
        .filter_map(|line| line.strip_suffix(r#"" truncated="true">"#))
        .collect();
    assert_eq!(shown.len(), 10, "every hub lists its callers: {answer}");
    assert!(
        shown
            .iter()
            .all(|&count| count == shown[0] && count != "50"),
        "the same cut for every list: {shown:?}"
    );
    assert!(
        answer.contains(
            "\nthe answer's size cut this list - find_callers of this symbol with path_prefix this file, line 3, \
             hops 1 and limit 50 lists the rest\n</callers>"
        ),
        "{answer}"
    );
}

#[test]
fn impact_of_change_names_the_call_that_lists_a_seed_s_callers_past_its_10() {
    let mut lib = String::from("package lib\n\nfunc Few() {}\n\nfunc Many() {}\n");
    for at in 0..11 {
        write!(lib, "\nfunc few{at:02}() {{\n\tFew()\n}}\n").expect("a string takes the text");
    }
    let packages: Vec<(String, String)> = (0..11)
        .map(|at| {
            let mut text = format!("package p{at:02}\n\nimport \"example.com/m/lib\"\n");
            for caller in 0..3 {
                write!(text, "\nfunc Call{caller}() {{\n\tlib.Many()\n}}\n")
                    .expect("a string takes the text");
            }
            (format!("p{at:02}/p.go"), text)
        })
        .collect();
    let mut files = vec![
        ("go.mod", "module example.com/m\n\ngo 1.22\n"),
        ("lib/lib.go", lib.as_str()),
    ];
    files.extend(
        packages
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str())),
    );
    let answers = answers_over(
        &files,
        &[(
            "impact_of_change",
            json!({"regions": [{"file": "lib/lib.go", "start_line": 3, "end_line": 5}]}),
        )],
    );

    let change = &answers[0];
    assert!(
        change.contains(
            "\na fixed cap cut this list - find_callers of this seed with path_prefix its file, line 3, hops 1 and \
             limit 11 lists the rest\n</callers>"
        ),
        "{change}"
    );
    assert!(
        change.contains(
            "\na fixed cap cut this list - find_callers of this seed with path_prefix its file, line 5, hops 1 and \
             limit 33 lists the rest\n</caller_dirs>"
        ),
        "{change}"
    );
}

#[test]
fn impact_of_edit_lists_the_symbols_of_widest_reach_and_the_first_files_up_to_its_limit() {
    let importer = |package: &str, calls: &str| {
        format!("package {package}\n\nimport \"example.com/m/lib\"\n\nfunc Run() {{\n{calls}}}\n")
    };
    let (x, y, z) = (
        importer("x", "\tlib.A()\n\tlib.B()\n\tlib.C()\n"),
        importer("y", "\tlib.B()\n\tlib.C()\n"),
        importer("z", "\tlib.C()\n"),
    );
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/m\n\ngo 1.22\n"),
            (
                "lib/lib.go",
                "package lib\n\nfunc A() {}\n\nfunc B() {}\n\nfunc C() {}\n",
            ),
            ("x/x.go", &x),
            ("y/y.go", &y),
            ("z/z.go", &z),
        ],
        &[
            (
                "impact_of_edit",
                json!({"file": "lib/lib.go", "start_line": 1, "limit": 2}),
            ),
            (
                "impact_of_edit",
                json!({"file": "lib/lib.go", "start_line": 1}),
            ),
        ],
    );

    let (cut, whole) = (&answers[0], &answers[1]);
    let listed = |answer: &str| -> Vec<String> {
        answer
            .lines()
            .filter_map(|line| line.strip_prefix(r#"<symbol name=""#))
            .filter_map(|line| line.split('"').next())
            .map(str::to_owned)
            .collect()
    };
    assert!(
        cut.starts_with(
            r#"<impact of="lib/lib.go" start_line="1" end_line="end" total="3" shown="2" truncated="true">"#
        ),
        "{cut}"
    );
    assert_eq!(
        listed(cut),
        ["B", "C"],
        "the widest reach, in source order: {cut}"
    );
    assert!(
        cut.contains(&format!("</symbol>\n{LIMIT_CUT}\n<includes")),
        "{cut}"
    );
    assert!(
        cut.contains(&format!(
            "<included-by total=\"3\" shown=\"2\" truncated=\"true\">\n<file path=\"x/x.go\"/>\n\
             <file path=\"y/y.go\"/>\n{LIMIT_CUT}\n</included-by>"
        )),
        "{cut}"
    );
    assert_eq!(listed(whole), ["A", "B", "C"], "{whole}");
    assert!(
        whole.contains(r#"total="3">"#)
            && whole.contains(r#"<included-by total="3">"#)
            && !whole.contains(LIMIT_CUT),
        "{whole}"
    );
}

#[test]
fn find_callers_lists_the_calling_symbols_before_the_files_whose_top_level_calls() {
    let answers = answers_over(
        &[(
            "bin/run.sh",
            "#!/bin/sh\nhelper() {\n\techo help\n}\n\nmain() {\n\thelper\n}\n\nhelper\nmain\n",
        )],
        &[("find_callers", json!({"name": "helper"}))],
    );

    let answer = &answers[0];
    let symbol = answer.find("<ref ").expect("main calls helper");
    let file = answer
        .find("<file_scope ")
        .expect("the top level calls helper");
    assert!(
        symbol < file,
        "the calling symbols come before the file-scope records: {answer}"
    );
    assert!(
        answer.contains(r#"total="1""#) && answer.contains(r#"file_scope="1""#),
        "{answer}"
    );
}

#[test]
fn find_callers_lists_the_files_whose_top_level_calls_the_function() {
    let answers = answers_over(
        &[
            (
                "bin/run.sh",
                "#!/bin/sh\n. lib/common.sh\n\nsetup() {\n\techo ready\n}\n\nsetup\nshared\n",
            ),
            ("lib/common.sh", "shared() {\n\techo shared\n}\n"),
        ],
        &[
            ("find_callers", json!({"name": "setup"})),
            ("find_callers", json!({"name": "shared"})),
            (
                "find_callers",
                json!({"name": "shared", "min_confidence": "certain"}),
            ),
            ("find_callers", json!({"name": "setup", "role": "entry"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="setup" total="1">"#,
                concat!(
                    r#"<match lang="bash" of="setup" loc="bin/run.sh:4-6" total="0" "#,
                    r#"file_scope="1">"#,
                ),
                r#"<file_scope path="bin/run.sh" hops="1" at="8"/>"#,
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="shared" total="1">"#,
                concat!(
                    r#"<match lang="bash" of="shared" loc="lib/common.sh:1-3" total="0" "#,
                    r#"file_scope="1">"#,
                ),
                r#"<file_scope path="bin/run.sh" confidence="likely" hops="1" at="9"/>"#,
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="shared" total="1">"#,
                concat!(
                    r#"<match lang="bash" of="shared" loc="lib/common.sh:1-3" total="0" "#,
                    r#"below_confidence="1">no callers at this floor - 1 caller binds weakly, maybe another "#,
                    r#"symbol: try min_confidence "any"</match>"#,
                ),
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="setup" role="entry" total="1">"#,
                concat!(
                    r#"<match lang="bash" of="setup" loc="bin/run.sh:4-6" total="0" "#,
                    r#"file_scope="1"/>"#,
                ),
                "</callers>",
            ]),
        ]
    );
}

#[test]
fn find_callers_lists_the_files_whose_top_level_calls_a_caller_at_the_hop_past_it() {
    let answers = answers_over(
        &[
            (
                "lib.nut",
                "function target(x) {\n  return x\n}\n\nreturn { target }\n",
            ),
            (
                "main.nut",
                "from \"lib.nut\" import target\n\nfunction named() {\n  return target(1)\n}\n\nreturn { named }\n",
            ),
            (
                "third.nut",
                "from \"main.nut\" import named\n\neventbus_subscribe(\"later\", @(_) named())\n",
            ),
        ],
        &[
            ("find_callers", json!({"name": "target", "hops": 3})),
            ("find_callers", json!({"name": "target", "hops": 1})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="target" total="1">"#,
                concat!(
                    r#"<match lang="quirrel" of="target" loc="lib.nut:1-3" total="1" file_scope="3" "#,
                    r#"consumers="1">"#,
                ),
                r#"<ref name="named" loc="main.nut:3-5" role="consumer" confidence="likely" hops="1" at="4"/>"#,
                r#"<file_scope path="lib.nut" hops="1" at="5"/>"#,
                r#"<file_scope path="main.nut" hops="2" at="7"/>"#,
                r#"<file_scope path="third.nut" confidence="likely" hops="2" at="3"/>"#,
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="target" total="1">"#,
                concat!(
                    r#"<match lang="quirrel" of="target" loc="lib.nut:1-3" total="1" unexpanded="1" "#,
                    r#"file_scope="1" consumers="1">"#,
                ),
                r#"<ref name="named" loc="main.nut:3-5" role="consumer" confidence="likely" hops="1" at="4"/>"#,
                r#"<file_scope path="lib.nut" hops="1" at="5"/>"#,
                "</match>",
                "</callers>",
            ]),
        ],
        "the top level of third.nut calls named, which calls target, and a walk of one hop leaves named unexpanded"
    );
}

const LIMIT_CUT: &str = "the limit cut this list - a higher limit lists the rest";

const CALLERS_FILE_SCOPE_CUT: &str = ", nearest first - no parameter lists the rest, and grep of the last segment of \
                                      this symbol's name, or of a caller's one hop nearer than a record, finds them \
                                      among its other uses";

#[test]
fn find_callers_and_find_references_list_the_first_50_file_scope_users_and_count_every_one() {
    let scripts: Vec<(String, &str)> = (0..51)
        .map(|at| (format!("bin/run{at:02}.sh"), ". lib/common.sh\nshared\n"))
        .collect();
    let mut files: Vec<(&str, &str)> = scripts
        .iter()
        .map(|(path, text)| (path.as_str(), *text))
        .collect();
    files.push(("lib/common.sh", "shared() {\n\techo shared\n}\n"));
    let answers = answers_over(
        &files,
        &[
            ("find_callers", json!({"name": "shared"})),
            ("find_references", json!({"name": "shared"})),
            ("find_callers", json!({"name": "shared", "role": "entry"})),
            (
                "find_references",
                json!({"name": "shared", "sites_under": "bin/run5"}),
            ),
        ],
    );

    let first: Vec<&str> = scripts[..50]
        .iter()
        .map(|(path, _)| path.as_str())
        .collect();
    let cuts = [
        (r#" hops="1""#, CALLERS_FILE_SCOPE_CUT),
        ("", " - a narrower sites_under lists the rest under it"),
    ];
    for (answer, (hops, way)) in answers[..2].iter().zip(cuts) {
        assert!(
            answer.contains(r#"file_scope="51" file_scope_shown="50""#),
            "{answer}"
        );
        let listed: Vec<&str> = answer
            .lines()
            .filter_map(|line| line.strip_prefix(r#"<file_scope path=""#))
            .filter_map(|line| line.split('"').next())
            .collect();
        assert_eq!(listed, first, "the first 50 in path order: {answer}");
        assert!(
            answer.contains(&format!(
                "<file_scope path=\"bin/run49.sh\" confidence=\"likely\"{hops} at=\"2\"/>\na fixed cap cut \
                 these file_scope records{way}\n"
            )),
            "{answer}"
        );
    }
    assert!(
        answers[3].contains(r#"file_scope="51""#)
            && answers[3].contains(r#"file_scope_excluded="50""#)
            && answers[3].contains(r#"<file_scope path="bin/run50.sh""#),
        "the sites_under the cut line names lists the user past 50: {}",
        answers[3]
    );
    assert!(
        answers[2].contains(r#"file_scope="51"/>"#),
        "{}",
        answers[2]
    );
    assert!(
        !answers[2].contains("file_scope_shown") && !answers[2].contains("<file_scope "),
        "a role lists no file-scope record: {}",
        answers[2]
    );

    let at_the_cap = answers_over(
        &files[1..],
        &[
            ("find_callers", json!({"name": "shared"})),
            ("find_references", json!({"name": "shared"})),
        ],
    );
    for answer in &at_the_cap {
        assert!(
            answer.contains(r#"file_scope="50""#)
                && answer.contains(r#"<file_scope path="bin/run50.sh""#)
                && !answer.contains("file_scope_shown")
                && !answer.contains("a fixed cap cut these file_scope records"),
            "50 users fit the cap whole: {answer}"
        );
    }
}

#[test]
fn find_callers_lists_the_nearest_callers_up_to_its_limit_and_counts_every_one() {
    let mut callers =
        String::from("package lib\n\nfunc helper() {}\n\nfunc Top() {\n\tc000()\n}\n");
    for at in 0..101 {
        write!(callers, "\nfunc c{at:03}() {{\n\thelper()\n}}\n").expect("a string takes the text");
    }
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/lib\n\ngo 1.22\n"),
            ("lib.go", &callers),
        ],
        &[
            ("find_callers", json!({"name": "helper"})),
            ("find_callers", json!({"name": "helper", "limit": 102})),
        ],
    );

    let (cut, whole) = (&answers[0], &answers[1]);
    assert!(
        cut.contains(r#"total="102" shown="100" truncated="true""#),
        "{cut}"
    );
    assert_eq!(cut.matches("<ref ").count(), 100, "{cut}");
    assert!(
        !cut.contains(r#"hops="2""#),
        "the nearest callers come first: {cut}"
    );
    assert!(
        cut.ends_with(&format!("\n{LIMIT_CUT}\n</match>\n</callers>")),
        "{cut}"
    );
    assert!(whole.contains(r#"total="102""#), "{whole}");
    assert!(
        !cut.contains("reach_band") && !whole.contains("reach_band"),
        "{cut}\n{whole}"
    );
    assert_eq!(whole.matches("<ref ").count(), 102, "{whole}");
    assert!(whole.contains(r#"hops="2""#), "{whole}");
    assert!(!whole.contains(LIMIT_CUT), "{whole}");
}

#[test]
fn a_walk_the_node_cap_stops_counts_what_it_turned_away_and_cuts_no_list() {
    let mut callers = String::from("package lib\n\nfunc helper() {}\n");
    for at in 0..503 {
        write!(callers, "\nfunc c{at:03}() {{\n\thelper()\n}}\n").expect("a string takes the text");
    }
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/lib\n\ngo 1.22\n"),
            ("lib.go", &callers),
        ],
        &[
            (
                "find_callers",
                json!({"name": "helper", "hops": 1, "limit": 600}),
            ),
            (
                "impact_of_edit",
                json!({"file": "lib.go", "start_line": 3, "end_line": 3}),
            ),
            (
                "impact_of_change",
                json!({"regions": [{"file": "lib.go", "start_line": 3, "end_line": 3}]}),
            ),
        ],
    );

    let line = |answer: &str, at: usize| answer.lines().nth(at).unwrap_or_default().to_owned();
    assert_eq!(
        [
            line(&answers[0], 1),
            line(&answers[1], 1),
            line(&answers[2], 0),
            line(&answers[2], 2),
        ],
        [
            concat!(
                r#"<match lang="go" of="helper" qn="lib.helper" loc="lib.go:3" total="499" turned_away="4" "#,
                r#"unexpanded="499" consumers="499">"#,
            ),
            concat!(
                r#"<symbol name="helper" qn="lib.helper" kind="function" lines="3" callers="503" callees="0" "#,
                r#"reach="499" reach_files="0" reach_band="critical" turned_away="4" unexpanded="499" "#,
                r#"sig="func helper()">"#,
            ),
            concat!(
                r#"<change regions="1" changed_symbols="1" changed_files="1" footprint="499" footprint_files="1" "#,
                r#"stopped_walks="1">"#,
            ),
            concat!(
                r#"<seed name="helper" qn="lib.helper" kind="function" loc="lib.go:3" callers="503" reach="499" "#,
                r#"reach_band="critical" turned_away="4" unexpanded="499">"#,
            ),
        ],
        "{}",
        answers.join("\n")
    );
}

/// The answers to `calls` over a Go package whose walks reach past the 500-symbol cap one call from where they start:
/// `Root` has 10 callers that each have 60, `Top` calls 10 functions that each call 60, and the variable `Shared` on
/// line 5 is read by 10 functions that each have 60 callers.
fn answers_over_a_fan_two_calls_deep(calls: &[(&str, Value)]) -> Vec<String> {
    let mut lib = String::from("package lib\n\nfunc Root() {}\n\nvar Shared = 1\n\nfunc Top() {\n");
    for at in 0..10 {
        writeln!(lib, "\tt{at:02}()").expect("a string takes the text");
    }
    lib.push_str("}\n");
    for at in 0..10 {
        write!(
            lib,
            "\nfunc m{at:02}() {{\n\tRoot()\n}}\n\nfunc u{at:02}() {{\n\t_ = Shared\n}}\n\nfunc t{at:02}() {{\n"
        )
        .expect("a string takes the text");
        for leaf in 0..60 {
            writeln!(lib, "\tl{at:02}x{leaf:02}()").expect("a string takes the text");
        }
        lib.push_str("}\n");
        for leaf in 0..60 {
            write!(
                lib,
                "\nfunc c{at:02}x{leaf:02}() {{\n\tm{at:02}()\n}}\n\nfunc v{at:02}x{leaf:02}() {{\n\tu{at:02}()\n}}\n\n\
                 func l{at:02}x{leaf:02}() {{}}\n"
            )
            .expect("a string takes the text");
        }
    }
    answers_over(
        &[
            ("go.mod", "module example.com/lib\n\ngo 1.22\n"),
            ("lib.go", &lib),
        ],
        calls,
    )
}

#[test]
fn a_walk_the_node_cap_stopped_past_the_first_hop_names_the_hops_that_list_it_whole_and_the_call_past_them()
 {
    let root = json!({"regions": [{"file": "lib.go", "start_line": 3, "end_line": 3}]});
    let shared = json!({"regions": [{"file": "lib.go", "start_line": 5, "end_line": 5}]});
    let answers = answers_over_a_fan_two_calls_deep(&[
        ("find_callers", json!({"name": "Root"})),
        ("find_callers", json!({"name": "Root", "hops": 1})),
        ("find_callees", json!({"name": "Top", "hops": 2})),
        ("find_callees", json!({"name": "Top"})),
        (
            "impact_of_edit",
            json!({"file": "lib.go", "start_line": 3, "end_line": 3}),
        ),
        (
            "impact_of_edit",
            json!({"file": "lib.go", "start_line": 5, "end_line": 5}),
        ),
        ("impact_of_change", root),
        ("impact_of_change", shared),
    ]);

    let up_callers = "a fixed cap cut this walk at hop 2 - the same call with hops 1 and limit 499 lists every \
                      caller up to hop 1, and find_callers of each hop-1 caller the rest";
    let down_callees = "a fixed cap cut this walk at hop 2 - the same call with hops 1 lists every callee up to hop \
                        1, and find_callees of each hop-1 callee the rest";
    let way = |noun: &str, file: &str, line: u32, users: bool| {
        let way = if users {
            format!(
                "find_references of this {noun} with path_prefix {file} and line {line} lists its users by file \
                 within its own caps, and find_callers of each user the callers past them"
            )
        } else {
            format!(
                "find_callers of this {noun} with path_prefix {file}, line {line}, hops 1 and limit 499 lists every \
                 caller up to hop 1, and of each hop-1 caller the rest"
            )
        };
        format!("a fixed cap cut this walk at hop 2 - {way}")
    };
    let ends = [
        (0, format!("{LIMIT_CUT}\n{up_callers}\n</match>")),
        (2, format!("{down_callees}\n</match>")),
        (
            4,
            format!(
                "</callers>\n{}\n</symbol>",
                way("symbol", "this file", 3, false)
            ),
        ),
        (
            5,
            format!(
                "</users>\n{}\n</symbol>",
                way("symbol", "this file", 5, true)
            ),
        ),
        (
            6,
            format!("</callers>\n{}\n</seed>", way("seed", "its file", 3, false)),
        ),
        (
            7,
            format!("</users>\n{}\n</seed>", way("seed", "its file", 5, true)),
        ),
    ];
    for (at, end) in ends {
        assert!(answers[at].contains(&end), "{end}\n---\n{}", answers[at]);
    }
    for at in [1, 3] {
        assert!(
            !answers[at].contains("a fixed cap cut this walk"),
            "a walk the cap did not stop names no way past it: {}",
            answers[at]
        );
    }
}

/// The answers to `calls` over a Go package whose walks reach past the 500-symbol cap at their first call: `helper`
/// has 503 callers, the variable `Hot` on line 5 is read by 503 functions, and `wide` calls 503 functions.
fn answers_over_a_fan_one_call_deep(calls: &[(&str, Value)]) -> Vec<String> {
    let mut lib = String::from("package lib\n\nfunc helper() {}\n\nvar Hot = 1\n\nfunc wide() {\n");
    for at in 0..503 {
        writeln!(lib, "\tw{at:03}()").expect("a string takes the text");
    }
    lib.push_str("}\n");
    for at in 0..503 {
        write!(
            lib,
            "\nfunc c{at:03}() {{\n\thelper()\n}}\n\nfunc u{at:03}() {{\n\t_ = Hot\n}}\n\nfunc w{at:03}() {{}}\n"
        )
        .expect("a string takes the text");
    }
    answers_over(
        &[
            ("go.mod", "module example.com/lib\n\ngo 1.22\n"),
            ("lib.go", &lib),
        ],
        calls,
    )
}

#[test]
fn a_walk_the_node_cap_stopped_at_the_first_hop_names_the_call_that_lists_the_rest_or_that_none_does()
 {
    let answers = answers_over_a_fan_one_call_deep(&[
        ("find_callers", json!({"name": "helper"})),
        ("find_callees", json!({"name": "wide"})),
        (
            "impact_of_edit",
            json!({"file": "lib.go", "start_line": 3, "end_line": 3}),
        ),
        (
            "impact_of_edit",
            json!({"file": "lib.go", "start_line": 5, "end_line": 5}),
        ),
        (
            "impact_of_change",
            json!({"regions": [{"file": "lib.go", "start_line": 3, "end_line": 3}]}),
        ),
        (
            "impact_of_change",
            json!({"regions": [{"file": "lib.go", "start_line": 5, "end_line": 5}]}),
        ),
    ]);

    let cut = "a fixed cap cut this walk at hop 1";
    let calls = |noun: &str, file: &str| {
        format!(
            "{cut} - find_references of this {noun} with path_prefix {file} and line 3 counts every call that \
             binds it and lists them by file within its own caps"
        )
    };
    let users = |noun: &str, file: &str| {
        format!(
            "{cut} - find_references of this {noun} with path_prefix {file} and line 5 counts its users and lists \
             them by file within its own caps"
        )
    };
    let ends = [
        (
            0,
            format!(
                "{LIMIT_CUT}\n{cut} - no parameter lists the rest, and find_references of this symbol with \
                 path_prefix its file and line 3 counts every call that binds it and lists them by file within its \
                 own caps\n</match>"
            ),
        ),
        (
            1,
            format!(
                "{cut} - no parameter lists the rest, and read_definitions of this symbol with path_prefix its file \
                 and line 7 reads the body that calls them\n</match>"
            ),
        ),
        (
            2,
            format!("</callers>\n{}\n</symbol>", calls("symbol", "this file")),
        ),
        (
            3,
            format!("</users>\n{}\n</symbol>", users("symbol", "this file")),
        ),
        (
            4,
            format!("</caller_dirs>\n{}\n</seed>", calls("seed", "its file")),
        ),
        (
            5,
            format!("</user_dirs>\n{}\n</seed>", users("seed", "its file")),
        ),
    ];
    for (at, end) in ends {
        assert!(answers[at].contains(&end), "{end}\n---\n{}", answers[at]);
    }
}

#[test]
fn impact_of_change_lists_as_many_seeds_and_hotspots_as_its_limit_asks_for() {
    let mut app = String::from("package app\n\nfunc A() {}\n\nfunc B() {}\n");
    for at in 0..301 {
        write!(app, "\nfunc X{at:03}() {{\n\tA()\n\tB()\n}}\n").expect("a string takes the text");
    }
    let whole = json!([{"file": "app.go"}]);
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/app\n\ngo 1.22\n"),
            ("app.go", &app),
        ],
        &[
            ("impact_of_change", json!({"regions": whole, "limit": 400})),
            ("impact_of_change", json!({"regions": whole, "limit": 20})),
        ],
    );

    let (all, cut) = (&answers[0], &answers[1]);
    assert!(
        all.contains(r#"<seeds total="303">"#) && all.contains(r#"<hotspots total="301">"#),
        "{all}"
    );
    assert_eq!(
        [
            all.matches("<seed ").count(),
            all.matches("<hotspot ").count()
        ],
        [303, 301],
        "{all}"
    );
    assert!(!all.contains("cut this list"), "{all}");
    assert!(
        cut.contains(r#"<seeds total="303" shown="20" truncated="true">"#)
            && cut.contains(r#"<hotspots total="301" shown="20" truncated="true">"#)
            && cut.matches(LIMIT_CUT).count() == 2,
        "{cut}"
    );
}

#[test]
fn find_callers_spends_its_limit_on_the_callers_its_role_keeps() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/lib\n\ngo 1.22\n"),
            (
                "lib.go",
                "package lib\n\nfunc helper() {}\n\nfunc A() {\n\thelper()\n}\n\nfunc B() {\n\thelper()\n}\n",
            ),
            (
                "lib_test.go",
                "package lib\n\nimport \"testing\"\n\nfunc TestOne(t *testing.T) {\n\thelper()\n}\n\n\
                 func TestTwo(t *testing.T) {\n\thelper()\n}\n",
            ),
        ],
        &[(
            "find_callers",
            json!({"name": "helper", "role": "test", "limit": 1}),
        )],
    );

    let answer = &answers[0];
    assert!(
        answer.contains(r#"total="4" shown="1" truncated="true""#)
            && answer.contains(r#"consumers="2" tests="2""#),
        "{answer}"
    );
    let refs: Vec<&str> = answer
        .lines()
        .filter(|line| line.starts_with("<ref "))
        .collect();
    assert!(
        refs.len() == 1 && refs[0].contains(r#" role="test""#),
        "{answer}"
    );
    assert!(answer.contains(LIMIT_CUT), "{answer}");
}

#[test]
fn find_callers_counts_every_role_and_lists_consumers_and_entries_ahead_of_tests_within_a_hop() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/lib\n\ngo 1.22\n"),
            (
                "lib.go",
                "package lib\n\nfunc helper() {}\n\nfunc Top() {\n\tB()\n}\n",
            ),
            (
                "a_gen.go",
                "// Code generated by hand. DO NOT EDIT.\n\npackage lib\n\nfunc G() {\n\thelper()\n}\n",
            ),
            (
                "a_test.go",
                "package lib\n\nimport \"testing\"\n\nfunc TestOne(t *testing.T) {\n\thelper()\n}\n",
            ),
            ("b.go", "package lib\n\nfunc B() {\n\thelper()\n}\n"),
            ("c.go", "package lib\n\nfunc init() {\n\thelper()\n}\n"),
        ],
        &[
            ("find_callers", json!({"name": "helper"})),
            (
                "find_callers",
                json!({"name": "helper", "hops": 1, "limit": 2}),
            ),
        ],
    );

    let listed = |answer: &str| -> Vec<String> {
        answer
            .lines()
            .filter_map(|line| line.strip_prefix(r#"<ref name=""#))
            .map(|line| line.split('"').next().unwrap_or_default().to_owned())
            .collect()
    };
    let (whole, cut) = (&answers[0], &answers[1]);
    assert!(
        whole.contains(r#"consumers="2" tests="1" entries="1" generated="1""#),
        "{whole}"
    );
    assert_eq!(
        listed(whole),
        ["B", "init", "G", "TestOne", "Top"],
        "{whole}"
    );
    assert!(
        cut.contains(r#"total="4" shown="2" truncated="true""#),
        "{cut}"
    );
    assert_eq!(listed(cut), ["B", "init"], "{cut}");
}

#[test]
fn a_caller_below_the_floor_can_call_a_library_s_function_and_the_note_says_so() {
    let answers = answers_over(
        &[
            (
                "cli.py",
                "class Cli:\n    def parse_args(self, words):\n        return \"tree\"\n",
            ),
            (
                "use.py",
                "import argparse\n\n\ndef library():\n    return argparse.ArgumentParser().parse_args([])\n",
            ),
        ],
        &[
            (
                "find_callers",
                json!({"name": "Cli.parse_args", "min_confidence": "certain"}),
            ),
            ("find_callers", json!({"name": "Cli.parse_args"})),
        ],
    );

    assert!(
        answers[0].contains(concat!(
            ">no callers at this floor - 1 caller binds weakly, maybe another symbol: ",
            "try min_confidence \"any\"</match>"
        )),
        "{}",
        answers[0]
    );
    assert!(
        answers[1].contains(r#"<ref name="library" qn="use.library""#),
        "the one caller the note counts calls argparse's parse_args: {}",
        answers[1]
    );
}

#[test]
fn find_callers_says_how_many_callers_bind_below_the_floor_in_place_of_a_verdict() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/lib\n\ngo 1.22\n"),
            ("helper.go", "package lib\n\nfunc helper() {}\n"),
            ("run.go", "package lib\n\nfunc Run() {\n\thelper()\n}\n"),
            ("stop.go", "package lib\n\nfunc Stop() {\n\thelper()\n}\n"),
        ],
        &[(
            "find_callers",
            json!({"name": "helper", "min_confidence": "certain"}),
        )],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<callers of="helper" total="1">"#,
            concat!(
                r#"<match lang="go" of="helper" qn="lib.helper" loc="helper.go:3" total="0" "#,
                r#"below_confidence="2">no callers at this floor - 2 callers bind weakly, maybe another "#,
                r#"symbol: try min_confidence "any"</match>"#,
            ),
            "</callers>",
        ])]
    );
}

/// The answers to `calls` over a Go package whose `walk` calls itself and is called by `Run`, and whose `spin` calls
/// itself alone.
fn answers_over_recursion(calls: &[(&str, Value)]) -> Vec<String> {
    answers_over(
        &[
            ("go.mod", "module example.com/lib\n\ngo 1.22\n"),
            (
                "walk.go",
                "package lib\n\nfunc walk(n int) int {\n\tif n == 0 {\n\t\treturn 0\n\t}\n\treturn walk(n - 1)\n}\n\n\
                 func Run() {\n\twalk(3)\n}\n\nfunc spin() {\n\tspin()\n}\n",
            ),
        ],
        calls,
    )
}

#[test]
fn find_callers_find_callees_and_find_references_agree_on_a_function_that_calls_itself() {
    let answers = answers_over_recursion(&[
        ("find_callers", json!({"name": "walk", "hops": 1})),
        ("find_callees", json!({"name": "walk"})),
        ("find_references", json!({"name": "walk"})),
        ("find_callers", json!({"name": "walk"})),
    ]);

    let callers = |unexpanded: &str| {
        lines(&[
            r#"<callers of="walk" total="1">"#,
            &format!(
                r#"<match lang="go" of="walk" qn="lib.walk" loc="walk.go:3-8" total="1"{unexpanded} consumers="1">"#
            ),
            r#"<self_call at="7"/>"#,
            r#"<ref name="Run" qn="lib.Run" loc="walk.go:10-12" role="consumer" hops="1" at="11"/>"#,
            "</match>",
            "</callers>",
        ])
    };
    assert_eq!(
        answers,
        [
            callers(r#" unexpanded="1""#),
            lines(&[
                r#"<callees of="walk" total="1">"#,
                r#"<match lang="go" of="walk" qn="lib.walk" loc="walk.go:3-8" total="0">"#,
                concat!(
                    "no callees but itself - no other call in its body binds a definition the graph holds; a call ",
                    "into a library or a builtin, through a function value, or by dynamic dispatch binds none",
                ),
                r#"<self_call at="7"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<references of="walk" total="1">"#,
                concat!(
                    r#"<match lang="go" of="walk" qn="lib.walk" loc="walk.go:3-8" kind="function" total="2" "#,
                    r#"files="1" calls="2">"#,
                ),
                r#"<file path="walk.go" total="2">"#,
                r#"<ref name="walk" qn="lib.walk" lines="3-8" role="consumer" site="call" at="7"/>"#,
                r#"<ref name="Run" qn="lib.Run" lines="10-12" role="consumer" site="call" at="11"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            callers(""),
        ]
    );
}

#[test]
fn a_function_that_calls_itself_alone_has_no_caller_and_no_callee_but_itself() {
    let answers = answers_over_recursion(&[
        ("find_callers", json!({"name": "spin"})),
        ("find_callees", json!({"name": "spin"})),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="spin" total="1">"#,
                r#"<match lang="go" of="spin" qn="lib.spin" loc="walk.go:14-16" total="0">"#,
                "no callers but itself - entry point, dead code, or dynamic dispatch",
                r#"<self_call at="15"/>"#,
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callees of="spin" total="1">"#,
                r#"<match lang="go" of="spin" qn="lib.spin" loc="walk.go:14-16" total="0">"#,
                concat!(
                    "no callees but itself - no other call in its body binds a definition the graph holds; a call ",
                    "into a library or a builtin, through a function value, or by dynamic dispatch binds none",
                ),
                r#"<self_call at="15"/>"#,
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn find_callers_says_where_the_no_callers_note_of_a_function_a_field_and_an_enum_variant_points() {
    let tree = tree(&[
        ("Cargo.toml", "[package]\nname = \"app\"\n"),
        (
            "src/lib.rs",
            "pub struct Config {\n    pub timeout: u32,\n}\n\npub enum Mode {\n    Fast,\n}\n\npub fn idle() {}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());
    let listed = client.request("tools/list", &json!({}));
    let description = listed["tools"]
        .as_array()
        .expect("a tool list")
        .iter()
        .find(|tool| tool["name"] == "find_callers")
        .and_then(|tool| tool["description"].as_str())
        .expect("find_callers is described")
        .to_owned();

    for (name, pointer, kind) in [
        ("idle", "dynamic dispatch", "a callable"),
        ("Config::timeout", "find_references", "a field"),
        ("Mode::Fast", "grep", "an enum variant"),
    ] {
        let answer = client.answer("find_callers", &json!({"name": name}));
        let note = answer
            .split_once(">no callers - ")
            .and_then(|(_, note)| note.split_once("</match>"))
            .map(|(note, _)| note);
        assert!(
            note.is_some_and(|note| note.contains(pointer))
                && description.contains(&format!("{pointer} for {kind}")),
            "the description names {pointer} for {kind}, as the note of {name} does: {answer}\n{description}"
        );
    }
}

/// The answers to `calls` over one interface's method called through the interface in PHP, Go and TypeScript, each
/// implemented by `Kernel`, and in PHP by `Other` too, beside a `Plain` whose `boot` implements nothing.
fn answers_over_an_interface(calls: &[(&str, Value)]) -> Vec<String> {
    answers_over(
        &[
            (
                "composer.json",
                r#"{"autoload": {"psr-4": {"App\\": "src/"}}}"#,
            ),
            (
                "src/A.php",
                "<?php\nnamespace App;\ninterface Runs {\n    public function boot();\n}\n\
                 class Kernel implements Runs {\n    public function boot() {}\n}\n\
                 class Other implements Runs {\n    public function boot() {}\n}\n\
                 class Plain {\n    public function boot() {}\n}\n\
                 class Holder {\n    private Runs $k;\n    public function start() { $this->k->boot(); }\n}\n",
            ),
            ("go/go.mod", "module example.com/runs\n\ngo 1.22\n"),
            (
                "go/runs.go",
                "package runs\n\ntype Runs interface{ Boot() }\n\ntype Kernel struct{}\n\nfunc (Kernel) Boot() {}\n\n\
                 type Wide interface {\n\tBoot()\n\tHalt()\n}\n\nfunc start(r Runs) { r.Boot() }\n\n\
                 func stop(w Wide) { w.Boot() }\n",
            ),
            (
                "ts/runs.ts",
                "interface Runs { boot(): void }\nclass Kernel implements Runs { boot() {} }\n\
                 function start(r: Runs) { r.boot(); }\n",
            ),
        ],
        calls,
    )
}

#[test]
fn find_callers_lists_a_call_through_an_interface_the_owner_implements() {
    let answers = answers_over_an_interface(&[
        ("find_callers", json!({"name": "App\\Kernel::boot"})),
        ("find_callers", json!({"name": "runs.Kernel.Boot"})),
        (
            "find_callers",
            json!({"name": "Kernel.boot", "languages": ["jsts"]}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="App\\Kernel::boot" total="1">"#,
                r#"<match lang="php" of="boot" qn="App\\Kernel::boot" loc="src/A.php:7" total="1" consumers="1">"#,
                concat!(
                    r#"<ref name="start" qn="App\\Holder::start" loc="src/A.php:17" role="consumer" "#,
                    r#"through="App\\Runs::boot" hops="1" at="17"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="runs.Kernel.Boot" total="1">"#,
                r#"<match lang="go" of="Boot" qn="runs.Kernel.Boot" loc="go/runs.go:7" total="1" consumers="1">"#,
                concat!(
                    r#"<ref name="start" qn="runs.start" loc="go/runs.go:14" role="consumer" "#,
                    r#"through="runs.Runs.Boot" hops="1" at="14"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="Kernel.boot" languages="jsts" total="1">"#,
                r#"<match lang="jsts" of="boot" qn="Kernel.boot" loc="ts/runs.ts:2" total="1" consumers="1">"#,
                concat!(
                    r#"<ref name="start" loc="ts/runs.ts:3" role="consumer" through="Runs.boot" hops="1" "#,
                    r#"at="3"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
        ]
    );
}

#[test]
fn a_language_of_a_family_echoes_the_family_it_searched() {
    let answers = answers_over_an_interface(&[(
        "find_callers",
        json!({"name": "Kernel.boot", "languages": ["javascript"]}),
    )]);

    assert!(
        answers[0].starts_with(r#"<callers of="Kernel.boot" languages="jsts" total="1">"#),
        "javascript searches the jsts graph, which holds ts/runs.ts: {}",
        answers[0]
    );
}

#[test]
fn find_callers_lists_no_call_through_an_interface_the_owner_does_not_implement() {
    let answers = answers_over_an_interface(&[
        ("find_callers", json!({"name": "App\\Plain::boot"})),
        ("find_callers", json!({"name": "App\\Runs::boot"})),
    ]);

    assert!(
        answers[0].contains(r#"total="0""#) && !answers[0].contains("through="),
        "Plain implements no interface: {}",
        answers[0]
    );
    assert!(
        answers[1].contains(r#"total="1""#) && !answers[1].contains("through="),
        "the interface's own callers bind it: {}",
        answers[1]
    );
}

#[test]
fn find_callees_goes_on_from_an_interface_method_into_the_methods_that_implement_it() {
    let answers = answers_over_an_interface(&[
        ("find_callees", json!({"name": "App\\Holder::start"})),
        ("find_callees", json!({"name": "runs.start"})),
        ("find_callees", json!({"name": "runs.stop"})),
        (
            "find_callees",
            json!({"name": "start", "languages": ["jsts"]}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="App\\Holder::start" total="1">"#,
                concat!(
                    r#"<match lang="php" of="start" qn="App\\Holder::start" loc="src/A.php:17" total="3" "#,
                    r#"unexpanded="3">"#,
                ),
                r#"<ref name="boot" qn="App\\Runs::boot" loc="src/A.php:4" role="consumer" hops="1" at="17"/>"#,
                concat!(
                    r#"<ref name="boot" qn="App\\Kernel::boot" loc="src/A.php:7" role="consumer" "#,
                    r#"through="App\\Runs::boot" hops="1" at="17"/>"#,
                ),
                concat!(
                    r#"<ref name="boot" qn="App\\Other::boot" loc="src/A.php:10" role="consumer" "#,
                    r#"through="App\\Runs::boot" hops="1" at="17"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="runs.start" total="1">"#,
                concat!(
                    r#"<match lang="go" of="start" qn="runs.start" loc="go/runs.go:14" total="2" "#,
                    r#"unexpanded="2">"#,
                ),
                r#"<ref name="Boot" qn="runs.Runs.Boot" loc="go/runs.go:3" role="consumer" hops="1" at="14"/>"#,
                concat!(
                    r#"<ref name="Boot" qn="runs.Kernel.Boot" loc="go/runs.go:7" role="consumer" "#,
                    r#"through="runs.Runs.Boot" hops="1" at="14"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="runs.stop" total="1">"#,
                concat!(
                    r#"<match lang="go" of="stop" qn="runs.stop" loc="go/runs.go:16" total="1" "#,
                    r#"unexpanded="1">"#,
                ),
                r#"<ref name="Boot" qn="runs.Wide.Boot" loc="go/runs.go:10" role="consumer" hops="1" at="16"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="start" languages="jsts" total="1">"#,
                r#"<match lang="jsts" of="start" loc="ts/runs.ts:3" total="2" unexpanded="2">"#,
                r#"<ref name="boot" qn="Runs.boot" loc="ts/runs.ts:1" role="consumer" hops="1" at="3"/>"#,
                concat!(
                    r#"<ref name="boot" qn="Kernel.boot" loc="ts/runs.ts:2" role="consumer" through="Runs.boot" "#,
                    r#"hops="1" at="3"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

/// The answers to `calls` over a PHP class whose `boot` a child and a sibling override, called on `$this` from the
/// class, from a cousin and from the child, and called by a holder on a value of the class and on one of the sibling.
fn answers_over_a_class_hierarchy(calls: &[(&str, Value)]) -> Vec<String> {
    answers_over(
        &[
            (
                "composer.json",
                r#"{"autoload": {"psr-4": {"App\\": "src/"}}}"#,
            ),
            (
                "src/B.php",
                "<?php\nnamespace App;\nclass Base {\n    public function __construct() {}\n    \
                 public function boot() {}\n    public function run() { $this->boot(); }\n}\n\
                 class Child extends Base {\n    public function __construct() { parent::__construct(); }\n    \
                 public function boot() { parent::boot(); }\n}\n\
                 class Sibling extends Base {\n    public function boot() {}\n}\n\
                 class Cousin extends Base {\n    public function go() { $this->boot(); }\n}\n\
                 class Holder {\n    public function start(Base $base, Sibling $sibling) {\n        \
                 $base->boot();\n        $sibling->boot();\n    }\n}\n",
            ),
        ],
        calls,
    )
}

/// The qualified name of each `<ref/>` record of `answer`, in its order.
fn ref_names(answer: &str) -> Vec<String> {
    (answer.lines())
        .filter_map(|line| {
            line.strip_prefix("<ref ")?
                .split(r#"qn=""#)
                .nth(1)?
                .split('"')
                .next()
        })
        .map(str::to_owned)
        .collect()
}

#[test]
fn find_callees_reaches_through_a_parent_only_the_methods_the_caller_may_run() {
    let answers = answers_over_a_class_hierarchy(&[
        ("find_callees", json!({"name": "App\\Base::run"})),
        ("find_callees", json!({"name": "App\\Cousin::go"})),
        ("find_callees", json!({"name": "App\\Child::boot"})),
        ("find_callees", json!({"name": "App\\Child::__construct"})),
        ("find_callees", json!({"name": "App\\Holder::start"})),
    ]);

    assert_eq!(
        ref_names(&answers[0]),
        [
            r"App\\Base::boot",
            r"App\\Child::boot",
            r"App\\Sibling::boot"
        ],
        "$this in Base may be any class below it: {}",
        answers[0]
    );
    assert_eq!(
        ref_names(&answers[1]),
        [r"App\\Base::boot"],
        "$this in Cousin is a Cousin, never a Child or a Sibling: {}",
        answers[1]
    );
    assert!(
        ref_names(&answers[2]) == [r"App\\Base::boot"] && !answers[2].contains("<self_call"),
        "Child's boot reaches neither itself nor another branch through Base's: {}",
        answers[2]
    );
    assert_eq!(
        ref_names(&answers[3]),
        [r"App\\Base::__construct"],
        "a construction names its class: {}",
        answers[3]
    );
    assert!(
        ref_names(&answers[4])
            == [
                r"App\\Base::boot",
                r"App\\Sibling::boot",
                r"App\\Child::boot"
            ]
            && answers[4].matches("through=").count() == 1,
        "a method the body also calls itself is listed once, as the callee its call binds: {}",
        answers[4]
    );
}

#[test]
fn a_call_reaches_through_a_parent_only_the_classes_its_caller_constructs() {
    let answers = answers_over(
        &[
            (
                "a.php",
                "<?php\nnamespace App;\nclass Base { public function process() {} }\n\
                 class Pass extends Base {\n    public function process() {}\n    \
                 public function relay() { $this->process(); return new Pass(); }\n}\n\
                 class Sub extends Pass { public function process() {} }\n\
                 class Leaf extends Pass {}\n\
                 function fixed() { (new Pass())->process(); }\n\
                 function viaPass(Pass $p) { $p->process(); }\n\
                 function leafy(Base $b) { $b->process(); return new Leaf(); }\n",
            ),
            (
                "passes.cpp",
                "struct Pass {\n    virtual void run() {}\n};\n\
                 struct Blur : Pass {\n    void run() override {}\n};\n\
                 struct Fog : Pass {\n    void run() override {}\n};\n\
                 struct Glow : Pass {\n    void run() override {}\n};\n\
                 void registerPasses() {\n    Pass* passes[] = {new Blur(), new Fog()};\n    \
                 for (int i = 0; i < 2; ++i) {\n        passes[i]->run();\n    }\n}\n\
                 void runOne(Pass* pass) {\n    pass->run();\n}\n",
            ),
        ],
        &[
            ("find_callers", json!({"name": "App\\Sub::process"})),
            ("find_callees", json!({"name": "App\\fixed"})),
            ("find_callers", json!({"name": "Glow::run"})),
            ("find_callers", json!({"name": "Blur::run"})),
            ("find_callees", json!({"name": "registerPasses"})),
            ("find_callers", json!({"name": "App\\Pass::process"})),
        ],
    );

    assert_eq!(
        ref_names(&answers[0]),
        [r"App\\Pass::relay", r"App\\viaPass"],
        "a new Pass runs Pass's process, and a new Leaf Leaf's own, never Sub's, while $this in Pass may be a Sub: {}",
        answers[0]
    );
    assert!(
        !answers[1].contains(r"App\\Sub::process"),
        "fixed constructs no Sub: {}",
        answers[1]
    );
    assert!(
        !answers[2].contains(r#"name="registerPasses""#) && answers[2].contains(r#"name="runOne""#),
        "registerPasses constructs no Glow, and a pass handed to runOne may be one: {}",
        answers[2]
    );
    assert!(
        answers[3].contains(r#"name="registerPasses""#),
        "registerPasses constructs a Blur: {}",
        answers[3]
    );
    assert!(
        !answers[4].contains("Glow::run")
            && answers[4].contains("Blur::run")
            && answers[4].contains("Fog::run"),
        "registerPasses reaches the passes it constructs: {}",
        answers[4]
    );
    assert!(
        answers[5].contains(r#"name="leafy""#),
        "a Leaf runs the process it inherits from Pass: {}",
        answers[5]
    );
}

#[test]
fn a_call_that_names_the_class_whose_member_runs_reaches_no_override() {
    let answers = answers_over(
        &[
            (
                "map.php",
                "<?php\nnamespace App;\nclass BaseMap {\n    public function goBack() {}\n    \
                 public static function make() {}\n}\n\
                 class DetailMap extends BaseMap {\n    public function goBack() {}\n    \
                 public static function make() {}\n    public function doQuit() { parent::goBack(); }\n    \
                 public function doSelf() { self::goBack(); }\n    public function doLate() { static::goBack(); }\n}\n\
                 class LeafMap extends DetailMap {\n    public function goBack() {}\n}\n\
                 function build() { BaseMap::make(); }\nfunction buildQualified() { \\App\\BaseMap::make(); }\n",
            ),
            (
                "a.py",
                "class Base:\n    def boot(self):\n        pass\n\n    def start(self):\n        self.boot()\n\n\n\
                 class Mid(Base):\n    def boot(self):\n        pass\n\n    def go(self):\n        Base.boot(self)\n",
            ),
            (
                "passes.cpp",
                "struct Base {\n    virtual void f() {}\n    void start() { f(); }\n};\n\
                 struct Mid : Base {\n    void f() override {}\n    void g() { Base::f(); }\n};\n",
            ),
            (
                "a.nut",
                "class Widget {\n  function draw() {}\n  function start() { this.draw() }\n}\n\
                 class Hud(Widget) {\n  function draw() {}\n  function show() { base.draw() }\n}\n",
            ),
        ],
        &[
            ("find_callers", json!({"name": "App\\DetailMap::goBack"})),
            ("find_callers", json!({"name": "App\\LeafMap::goBack"})),
            ("find_callers", json!({"name": "App\\DetailMap::make"})),
            ("find_callees", json!({"name": "App\\DetailMap::doQuit"})),
            ("find_callers", json!({"name": "a.Mid.boot"})),
            ("find_callers", json!({"name": "Mid::f"})),
            ("find_callees", json!({"name": "Mid::g"})),
            ("find_callers", json!({"name": "Hud.draw"})),
            ("find_callees", json!({"name": "Hud.show"})),
        ],
    );

    assert_eq!(
        ref_names(&answers[0]),
        [r"App\\DetailMap::doSelf", r"App\\DetailMap::doLate"],
        "parent::goBack() runs BaseMap's goBack, never DetailMap's: {}",
        answers[0]
    );
    assert_eq!(
        ref_names(&answers[1]),
        [r"App\\DetailMap::doLate"],
        "self::goBack() runs DetailMap's goBack, and static::goBack() may run LeafMap's: {}",
        answers[1]
    );
    assert!(
        ref_names(&answers[2]).is_empty(),
        "BaseMap::make() runs BaseMap's make, by its bare name and by its qualified one: {}",
        answers[2]
    );
    assert_eq!(
        ref_names(&answers[3]),
        [r"App\\BaseMap::goBack"],
        "find_callees reads the same pairs from the caller's end: {}",
        answers[3]
    );
    assert_eq!(
        [4, 5, 6, 7, 8].map(|at| ref_names(&answers[at])),
        [
            vec!["a.Base.start"],
            vec!["Base::start"],
            vec!["Base::f"],
            vec!["Widget.start"],
            vec!["Widget.draw"]
        ],
        "Python's Base.boot(self), C++'s Base::f() and Quirrel's base.f() run the base's method, read from either end, \
         and a call on the value in the base's own method runs the value's: {answers:?}"
    );
}

#[test]
fn a_call_on_an_interface_or_on_a_value_still_reaches_overrides() {
    let answers = answers_over(
        &[
            (
                "queue.php",
                "<?php\nnamespace App\\Contracts;\ninterface Queue { public function push(); }\n",
            ),
            (
                "sync.php",
                "<?php\nnamespace App;\nclass SyncQueue implements Contracts\\Queue { public function push() {} }\n",
            ),
            (
                "facade.php",
                "<?php\nnamespace App\\Facades;\nclass Queue { public static function __callStatic($m, $a) {} }\n",
            ),
            (
                "work.php",
                "<?php\nnamespace App\\Cloud;\n\
                 class Queue implements \\App\\Contracts\\Queue { public function push() {} }\n",
            ),
            (
                "job.php",
                "<?php\nnamespace App\\Jobs;\nuse App\\Facades\\Queue;\nfunction dispatch() { Queue::push(); }\n",
            ),
            (
                "container.php",
                "<?php\nnamespace App;\nclass Container {\n    public function ids() {}\n    \
                 private static function make(self $c) { $c->ids(); }\n}\n\
                 class Compiled extends Container {\n    public function ids() {}\n}\n",
            ),
            (
                "loop.py",
                "class Dispatcher:\n    def readable(self):\n        pass\n\n\ndef poll(obj):\n    obj.readable()\n",
            ),
            (
                "chat.py",
                "import loop\n\n\nclass Chat(loop.Dispatcher):\n    def readable(self):\n        pass\n\n\n\
                 class obj:\n    pass\n",
            ),
        ],
        &[
            ("find_callers", json!({"name": "App\\SyncQueue::push"})),
            ("find_callers", json!({"name": "App\\Compiled::ids"})),
            ("find_callers", json!({"name": "chat.Chat.readable"})),
        ],
    );

    assert_eq!(
        ref_names(&answers[0]),
        [r"App\\Jobs\\dispatch"],
        "a facade's Queue::push() binds the interface it forwards to, whose push holds no body, though a class of \
         that name implements it: {}",
        answers[0]
    );
    assert_eq!(
        ref_names(&answers[1]),
        [r"App\\Container::make"],
        "a value typed self is of Container or of any class below it: {}",
        answers[1]
    );
    assert_eq!(
        ref_names(&answers[2]),
        ["loop.poll"],
        "a value that a class's name spells is no call on that class: {}",
        answers[2]
    );
}

#[test]
fn a_static_call_on_a_trait_s_self_or_on_a_facade_still_reaches_overrides() {
    let answers = answers_over(
        &[
            (
                "vite.php",
                "<?php\nnamespace App;\nclass Vite { public function asset() {} }\n\
                 class FakeVite extends Vite { public function asset() {} }\n",
            ),
            (
                "facade_vite.php",
                "<?php\nnamespace App\\Facades;\n\
                 class Vite { public static function __callStatic($m, $a) {} }\n",
            ),
            (
                "page.php",
                "<?php\nnamespace App\\Pages;\nuse App\\Facades\\Vite;\nfunction show() { Vite::asset(); }\n",
            ),
            (
                "flips.php",
                "<?php\nnamespace App;\ntrait Flips {\n    public function flip() {}\n    \
                 public function turn() { self::flip(); }\n}\n\
                 class Coin {\n    use Flips;\n    public function flip() {}\n}\n",
            ),
        ],
        &[
            ("find_callers", json!({"name": "App\\Coin::flip"})),
            ("find_callers", json!({"name": "App\\FakeVite::asset"})),
        ],
    );

    assert_eq!(
        ref_names(&answers[0]),
        [r"App\\Flips::turn"],
        "a trait's self is each class that uses the trait: {}",
        answers[0]
    );
    assert_eq!(
        ref_names(&answers[1]),
        [r"App\\Pages\\show"],
        "a facade named as the class it forwards to is another class: {}",
        answers[1]
    );
}

#[test]
fn a_static_call_written_on_a_class_reaches_no_override_and_one_on_this_or_on_a_value_does() {
    let base = "class Base {\n  static make() {}\n  static ofThis() { this.make(); }\n  \
                static ofBase() { Base.make(); }\n  run() {}\n  go() { this.run(); }\n}\n\
                class Sub extends Base {\n  static make() {}\n  run() {}\n}\n\
                class Use {\n  onBase() { Base.make(); }\n";
    let script = format!("{base}  onSub() {{ Sub.make(); }}\n}}\n");
    let typed = format!("{base}  onValue(b: Base) {{ b.run(); }}\n}}\n");
    let calls = |sub: &str, value: &str, caller: &str| {
        [
            ("find_callers", json!({"name": sub})),
            ("find_callers", json!({"name": value})),
            ("find_callees", json!({"name": caller})),
        ]
    };
    let read = |file: (&str, &str), calls: [(&str, Value); 3]| {
        let answers = answers_over(&[file], &calls);
        [0, 1, 2].map(|at| ref_names(&answers[at]))
    };

    assert_eq!(
        read(
            ("a.js", &script),
            calls("Sub.make", "Sub.run", "Use.onBase")
        ),
        [
            vec!["Base.ofThis", "Use.onSub"],
            vec!["Base.go"],
            vec!["Base.make"]
        ],
    );
    assert_eq!(
        read(("a.ts", &typed), calls("Sub.make", "Sub.run", "Use.onBase")),
        [
            vec!["Base.ofThis"],
            vec!["Base.go", "Use.onValue"],
            vec!["Base.make"]
        ],
    );
    assert_eq!(
        read(
            (
                "a.rb",
                "class Base\n  def self.make\n  end\n\n  def self.of_self\n    self.make\n  end\n\n  \
                 def of_class\n    self.class.make\n  end\n\n  def run\n  end\n\n  def go\n    run\n  end\nend\n\n\
                 class Sub < Base\n  def self.make\n  end\n\n  def run\n  end\nend\n\n\
                 def on_base\n  Base.make\n  ::Base.make\nend\n",
            ),
            calls("Sub.make", "Sub#run", "on_base"),
        ),
        [
            vec!["Base.of_self", "Base#of_class"],
            vec!["Base#go"],
            vec!["Base.make"]
        ],
    );
}

#[test]
fn a_call_on_a_value_of_a_declared_class_reaches_only_the_overrides_that_class_runs() {
    let answers = answers_over(
        &[
            (
                "a.php",
                "<?php\nnamespace App;\nclass A { public function f() {} }\nclass B extends A {}\n\
                 class C extends A { public function f() {} }\nclass D extends B { public function f() {} }\n\
                 function useB(B $b) { $b->f(); }\nfunction useA(A $a) { $a->f(); }\n\
                 function useBoth(B $b, A $a) { $b->f(); $a->f(); }\n\
                 function twice(B $b, B $c) { $b->f(); $c->f(); }\n",
            ),
            (
                "a.cpp",
                "namespace n {\nclass A {\npublic:\n  virtual int f() { return 1; }\n};\nclass B : public A {};\n\
                 class C : public A {\npublic:\n  int f() override { return 2; }\n};\n\
                 class D : public B {\npublic:\n  int f() override { return 3; }\n};\n\
                 int useB(B *b) { return b->f(); }\nint useA(A *a) { return a->f(); }\n}\n",
            ),
        ],
        &[
            ("find_callees", json!({"name": "App\\useB"})),
            (
                "find_callers",
                json!({"name": "App\\C::f", "path_prefix": "a.php"}),
            ),
            (
                "find_callers",
                json!({"name": "App\\D::f", "path_prefix": "a.php"}),
            ),
            ("find_callees", json!({"name": "n::useB"})),
            (
                "find_callers",
                json!({"name": "C::f", "path_prefix": "a.cpp"}),
            ),
            (
                "find_callers",
                json!({"name": "D::f", "path_prefix": "a.cpp"}),
            ),
        ],
    );

    assert_eq!(
        [0, 3].map(|at| ref_names(&answers[at])),
        [vec![r"App\\A::f", r"App\\D::f"], vec!["A::f", "D::f"]],
        "a value of B is a B or of a class below it, so its call runs no override in C: {answers:?}"
    );
    assert_eq!(
        [1, 2, 4, 5].map(|at| ref_names(&answers[at])),
        [
            vec![r"App\\useA", r"App\\useBoth"],
            vec![r"App\\useB", r"App\\useA", r"App\\useBoth", r"App\\twice"],
            vec!["n::useA"],
            vec!["n::useB", "n::useA"]
        ],
        "find_callers reads the same pairs from the override's end, and a value of A may be any of them, beside a \
         value of B too, and two values of B are both of B: {answers:?}"
    );
}

/// The qualified name and the line of the call of each reference `answer` lists, and the parent's member it is reached
/// through, if any.
fn refs_at(answer: &str) -> Vec<String> {
    let attribute = |line: &str, name: &str| -> Option<String> {
        let value = line.split(&format!(r#" {name}=""#)).nth(1)?;
        Some(value.split('"').next()?.to_owned())
    };
    (answer.lines().filter(|line| line.starts_with("<ref ")))
        .filter_map(|line| {
            let through = attribute(line, "through").map(|parent| format!(" through {parent}"));
            Some(format!(
                "{} {}{}",
                attribute(line, "qn").or_else(|| attribute(line, "name"))?,
                attribute(line, "at")?,
                through.unwrap_or_default()
            ))
        })
        .collect()
}

#[test]
fn each_of_several_calls_through_one_parent_reaches_the_methods_its_own_receiver_runs() {
    let answers = answers_over(
        &[(
            "a.cpp",
            "struct Base { virtual void m() {} };\nstruct Mid1 : Base {};\nstruct Mid2 : Base {};\n\
             struct L1 : Mid1 { void m() override {} };\nstruct L2 : Mid2 { void m() override {} };\n\
             struct L3 : Base { void m() override {} };\n\
             void both(Mid1* a, Mid2* b) {\n    a->m();\n    b->m();\n}\n\
             void one(Mid1* a) { a->m(); }\nvoid any(Mid1* a, Base* b) {\n    a->m();\n    b->m();\n}\n",
        )],
        &[
            ("find_callees", json!({"name": "both"})),
            ("find_callees", json!({"name": "one"})),
            ("find_callees", json!({"name": "any"})),
            ("find_callers", json!({"name": "L1::m"})),
            ("find_callers", json!({"name": "L2::m"})),
            ("find_callers", json!({"name": "L3::m"})),
            ("find_call_path", json!({"from": "any", "to": "L2::m"})),
            ("find_call_path", json!({"from": "both", "to": "L3::m"})),
        ],
    );

    assert_eq!(
        answers
            .iter()
            .map(|answer| refs_at(answer))
            .collect::<Vec<_>>(),
        [
            vec![
                "Base::m 8",
                "L1::m 8 through Base::m",
                "L2::m 9 through Base::m"
            ],
            vec!["Base::m 11", "L1::m 11 through Base::m"],
            vec![
                "Base::m 13",
                "L1::m 13 through Base::m",
                "L2::m 14 through Base::m",
                "L3::m 14 through Base::m"
            ],
            vec![
                "both 8 through Base::m",
                "one 11 through Base::m",
                "any 13 through Base::m"
            ],
            vec!["both 9 through Base::m", "any 14 through Base::m"],
            vec!["any 14 through Base::m"],
            vec!["any 14 through Base::m"],
            vec![],
        ],
        "no Mid1 and no Mid2 is an L3, and each line is that of a call whose receiver may be the method's: {answers:?}"
    );
}

#[test]
fn each_of_several_calls_on_nominal_types_reaches_the_classes_its_own_type_and_arguments_admit() {
    let answers = answers_over(
        &[
            (
                "p/I.java",
                "package p;\npublic interface I { void m(); }\ninterface J1 extends I {}\ninterface J2 extends I {}\n\
                 class X implements J1 { public void m() {} }\nclass Y implements J2 { public void m() {} }\n\
                 class Z implements I { public void m() {} }\n",
            ),
            (
                "p/Box.java",
                "package p;\npublic interface Box<T> { T get(); }\nclass Payload {}\n\
                 class PayBox implements Box<Payload> { public Payload get() { return null; } }\n\
                 class StrBox implements Box<String> { public String get() { return null; } }\n\
                 class IntBox implements Box<Integer> { public Integer get() { return null; } }\n",
            ),
            (
                "p/A.java",
                "package p;\npublic class A {\n\
                 \x20   void types(J1 a, J2 b) { a.m(); b.m(); }\n\
                 \x20   void arguments(Box<Payload> a, Box<String> b) { a.get(); b.get(); }\n}\n",
            ),
            (
                "k/K.kt",
                "package p\n\nclass K {\n    fun arguments(a: Box<Payload>, b: Box<String>) {\n\
                 \x20       a.get()\n        b.get()\n    }\n}\n",
            ),
        ],
        &[
            ("find_callees", json!({"name": "p.A.types"})),
            ("find_callers", json!({"name": "p.Z.m"})),
            ("find_callees", json!({"name": "p.A.arguments"})),
            ("find_callees", json!({"name": "p.K.arguments"})),
            ("find_callers", json!({"name": "p.IntBox.get"})),
            ("find_callers", json!({"name": "p.StrBox.get"})),
        ],
    );

    assert_eq!(
        answers
            .iter()
            .map(|answer| refs_at(answer))
            .collect::<Vec<_>>(),
        [
            vec!["p.I.m 3", "p.X.m 3 through p.I.m", "p.Y.m 3 through p.I.m"],
            vec![],
            vec![
                "p.Box.get 4",
                "p.PayBox.get 4 through p.Box.get",
                "p.StrBox.get 4 through p.Box.get"
            ],
            vec![
                "p.Box.get 5",
                "p.PayBox.get 5 through p.Box.get",
                "p.StrBox.get 6 through p.Box.get"
            ],
            vec![],
            vec![
                "p.K.arguments 6 through p.Box.get",
                "p.A.arguments 4 through p.Box.get"
            ],
        ],
        "neither a J1 nor a J2 is a Z, and neither box holds an Integer: {answers:?}"
    );
}

#[test]
fn each_of_several_reads_of_a_property_on_one_line_reaches_the_properties_its_own_receiver_runs() {
    let answers = answers_over(
        &[(
            "a.cs",
            "namespace P;\npublic interface I { int Size { get; } }\npublic interface J1 : I {}\n\
             public interface J2 : I {}\npublic class X : J1 { public int Size { get { return 1; } } }\n\
             public class Y : J2 { public int Size { get { return 2; } } }\n\
             public class Z : I { public int Size { get { return 3; } } }\n\
             public class A { public int Both(J1 a, J2 b) { return a.Size + b.Size; } }\n\
             public interface K { int Cap { get; set; } }\npublic interface L1 : K {}\npublic interface L2 : K {}\n\
             public class Set1 : L1 { public int Cap { get; set { } } }\n\
             public class Get1 : L1 { public int Cap { get { return 1; } set; } }\n\
             public class Set2 : L2 { public int Cap { get; set { } } }\n\
             public class Get2 : L2 { public int Cap { get { return 2; } set; } }\n\
             public class B { public void Copy(L1 to, L2 from) { to.Cap = from.Cap; } }\n",
        )],
        &[
            ("find_callees", json!({"name": "P.A.Both"})),
            ("find_callers", json!({"name": "P.X.Size"})),
            ("find_callers", json!({"name": "P.Y.Size"})),
            ("find_callers", json!({"name": "P.Z.Size"})),
            ("find_callees", json!({"name": "P.B.Copy"})),
            ("find_callers", json!({"name": "P.Set1.Cap"})),
            ("find_callers", json!({"name": "P.Get1.Cap"})),
            ("find_callers", json!({"name": "P.Set2.Cap"})),
            ("find_callers", json!({"name": "P.Get2.Cap"})),
        ],
    );

    assert_eq!(
        answers
            .iter()
            .map(|answer| refs_at(answer))
            .collect::<Vec<_>>(),
        [
            vec!["P.X.Size 8 through P.I.Size", "P.Y.Size 8 through P.I.Size"],
            vec!["P.A.Both 8 through P.I.Size"],
            vec!["P.A.Both 8 through P.I.Size"],
            vec![],
            vec![
                "P.Set1.Cap 16 through P.K.Cap",
                "P.Get2.Cap 16 through P.K.Cap"
            ],
            vec!["P.B.Copy 16 through P.K.Cap"],
            vec![],
            vec![],
            vec!["P.B.Copy 16 through P.K.Cap"],
        ],
        "neither a J1 nor a J2 is a Z, and the L1 is written alone and the L2 read alone, from either end: {answers:?}"
    );
}

#[test]
fn a_caller_s_line_is_that_of_its_surest_call_outside_a_closure_whichever_receiver_makes_it() {
    let answers = answers_over(
        &[
            (
                "p/S.kt",
                "package p\n\nopen class S {\n    fun url(at: String): String = at\n}\n\nclass S1 : S()\n\n\
                 class S2 : S()\n\nfun make(): S = S()\n",
            ),
            (
                "q/T.kt",
                "package q\n\nimport p.S1\nimport p.S2\nimport p.make\n\nclass T {\n    fun run(a: S1, b: S2) {\n\
                 \x20       val later = { a.url(\"\") }\n        make().url(\"\")\n        b.url(\"\")\n    }\n}\n",
            ),
        ],
        &[
            ("find_callees", json!({"name": "q.T.run"})),
            ("find_callers", json!({"name": "p.S.url"})),
        ],
    );

    assert!(
        refs_at(&answers[0]).contains(&"p.S.url 11".to_owned()),
        "{answers:?}"
    );
    assert_eq!(refs_at(&answers[1]), ["q.T.run 11"], "{answers:?}");
}

#[test]
fn a_call_that_names_a_base_s_method_leaves_the_reach_of_a_call_on_a_value_beside_it() {
    let answers = answers_over(
        &[
            (
                "a.php",
                "<?php\nnamespace App;\nclass A { public function f() {} }\n\
                 class B extends A { public function f() {} }\n\
                 class C extends A {\n    public function f() {}\n    public function go(A $a) {\n\
                 \x20       parent::f();\n        $a->f();\n    }\n}\n",
            ),
            (
                "a.cpp",
                "struct Base { virtual void m() {} };\nstruct Mid : Base {\n    void go() {\n\
                 \x20       Base::m();\n        m();\n    }\n};\n\
                 struct Low : Mid { void m() override {} };\n",
            ),
        ],
        &[
            ("find_callees", json!({"name": "App\\C::go"})),
            ("find_callers", json!({"name": "App\\B::f"})),
            ("find_callees", json!({"name": "Mid::go"})),
            ("find_callers", json!({"name": "Low::m"})),
        ],
    );

    assert_eq!(
        answers
            .iter()
            .map(|answer| refs_at(answer))
            .collect::<Vec<_>>(),
        [
            vec![
                r"App\\A::f 8",
                r"App\\B::f 9 through App\\A::f",
                r"App\\C::f 9 through App\\A::f"
            ],
            vec![r"App\\C::go 9 through App\\A::f"],
            vec!["Base::m 4", "Low::m 5 through Base::m"],
            vec!["Mid::go 5 through Base::m"],
        ],
        "a call written on the base runs its own method alone, and the value the next line calls may be of any class \
         below its type: {answers:?}"
    );
}

#[test]
fn find_callees_lists_an_implementation_after_the_callees_the_calls_bind() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/runs\n\ngo 1.22\n"),
            (
                "a.go",
                "package runs\n\ntype Kernel struct{}\n\nfunc (Kernel) Boot() {}\n",
            ),
            (
                "z.go",
                "package runs\n\ntype Runs interface{ Boot() }\n\nfunc start(r Runs) { r.Boot() }\n",
            ),
        ],
        &[("find_callees", json!({"name": "runs.start"}))],
    );

    assert_eq!(
        ref_names(&answers[0]),
        ["runs.Runs.Boot", "runs.Kernel.Boot"],
        "Kernel's file sorts first, and its Boot still follows the interface's: {}",
        answers[0]
    );
}

#[test]
fn a_call_on_a_type_outside_the_graph_names_that_type_in_every_walk() {
    let answers = answers_over(
        &[(
            "app.php",
            "<?php\nuse Psr\\Log\\LoggerInterface;\n\
             class FileLogger implements LoggerInterface {\n    function error() {}\n}\n\
             function run(LoggerInterface $log) { $log->error(); }\n",
        )],
        &[
            ("find_callers", json!({"name": "FileLogger::error"})),
            ("find_callees", json!({"name": "run"})),
            (
                "find_call_path",
                json!({"from": "run", "to": "FileLogger::error"}),
            ),
        ],
    );

    for answer in &answers {
        assert!(
            answer.contains(r#" through_outside="Psr\\Log\\LoggerInterface""#),
            "{answer}"
        );
        assert!(!answer.contains(" unresolved="), "{answer}");
    }
}

#[test]
fn find_callees_counts_the_methods_it_cuts_of_the_classes_below_a_type_outside_the_graph() {
    let mut source = String::from(
        "<?php\nuse Vendor\\Job;\nfunction start(Job $job) { $job->run(); helper(); }\nfunction helper() {}\n",
    );
    for at in 0..450 {
        writeln!(
            source,
            "class T{at:03} implements Job {{ function run() {{}} }}"
        )
        .expect("a string takes the text");
    }
    let answers = answers_over(
        &[("app.php", &source)],
        &[("find_callees", json!({"name": "start"}))],
    );

    let answer = &answers[0];
    let mut records = answer.lines().filter(|line| line.starts_with("<ref "));
    assert!(
        records
            .next()
            .is_some_and(|line| line.contains(r#" name="helper""#)),
        "{answer}"
    );
    assert!(
        answer.contains(r#"<through outside="Vendor\\Job" total="450"/>"#),
        "{answer}"
    );
    let spent: usize = records.map(|line| line.len() + 1).sum();
    assert!(spent <= 40_000, "{spent}");
}

#[test]
fn find_callees_lists_the_implementations_of_a_wide_interface_method_up_to_the_answer_s_size() {
    let mut types = String::from("package wide\n");
    for at in 0..450 {
        write!(
            types,
            "\ntype T{at:03} struct{{}}\n\nfunc (T{at:03}) Run() {{}}\n"
        )
        .expect("a string takes the text");
    }
    let exits = "\tos.Exit(1)\n".repeat(10);
    let wide = format!(
        "package wide\n\nimport \"os\"\n\ntype Wide interface{{ Run() }}\n\nfunc helper() {{}}\n\n\
         func start(w Wide) {{\n\tw.Run()\n\thelper()\n{exits}}}\n"
    );
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/wide\n\ngo 1.22\n"),
            ("wide.go", &wide),
            ("types.go", &types),
        ],
        &[("find_callees", json!({"name": "wide.start"}))],
    );

    let answer = &answers[0];
    let names = ref_names(answer);
    let shown = names.len() - 2;
    assert_eq!(
        names[..3],
        ["wide.Wide.Run", "wide.helper", "wide.T000.Run"],
        "the callees the calls bind come first, whole: {answer}"
    );
    assert!(
        answer.contains(&format!(
            r#" total="452" shown="{}" truncated="true" "#,
            shown + 2
        )),
        "{answer}"
    );
    assert!(
        answer.contains(&format!(
            "\n<through name=\"Run\" qn=\"wide.Wide.Run\" kind=\"method\" loc=\"wide.go:5\" total=\"450\"/>\n\
             the answer's size cut the callees reached through each method, field or outside type a through record \
             names to their first {shown} - find_implementations of the method's type or the outside one, or \
             find_references of the field, finds the rest\n<unresolved "
        )),
        "{answer}"
    );
    let records = (answer.lines())
        .filter(|line| line.starts_with("<ref ") || line.starts_with("<unresolved "));
    let spent: usize = records.map(|line| line.len() + 1).sum();
    let next = (answer.lines())
        .rfind(|line| line.contains(r#" through="wide.Wide.Run" "#))
        .expect("the answer lists a callee through the method")
        .len();
    assert!(
        spent <= 40_000 && spent + next + 1 > 40_000,
        "the records fill the 40,000 bytes, and one more callee of the method would pass them: {spent}"
    );
}

#[test]
fn find_callees_keeps_room_under_the_node_cap_for_the_callees_the_calls_bind() {
    let mut types = String::from("package x\n");
    for at in 0..600 {
        write!(
            types,
            "\ntype T{at:03} struct{{}}\n\nfunc (T{at:03}) Run() {{ leaf{}() }}\n",
            at % 3
        )
        .expect("a string takes the text");
    }
    let answers = answers_over(
        &[
            ("go.mod", "module x\n\ngo 1.22\n"),
            (
                "a.go",
                "package x\n\nimport \"os\"\n\ntype Runner interface{ Run() }\n\n\
                 func Top(r Runner) {\n\tr.Run()\n\thelper(r)\n}\n\n\
                 func helper(r Runner) {\n\tr.Run()\n\tdeep()\n\tos.Exit(1)\n}\n\nfunc deep() {}\n\n\
                 func leaf0() {}\nfunc leaf1() {}\nfunc leaf2() {}\n",
            ),
            ("impls.go", &types),
        ],
        &[("find_callees", json!({"name": "x.Top", "hops": 2}))],
    );

    let answer = &answers[0];
    assert!(
        answer.contains(r#" total="499" "#) && answer.contains(r#" turned_away="104" "#),
        "the cap turns away the implementations past the room the bound callees keep, each once, though helper's call \
         reaches them again: {answer}"
    );
    let deep = (answer.lines())
        .find(|line| line.contains(r#" qn="x.deep" "#))
        .unwrap_or_else(|| {
            panic!("helper's call binds deep, which the cap keeps room for: {answer}")
        });
    assert!(deep.contains(r#" hops="2""#), "{deep}");
    assert_eq!(
        (answer.lines())
            .filter(|line| line.starts_with("<unresolved "))
            .count(),
        1,
        "helper's call that binds nothing is listed once: {answer}"
    );
    assert!(
        answer.contains(r#" unresolved="1""#),
        "and counted once: {answer}"
    );
    assert!(
        answer.contains("a fixed cap cut this walk at hop 1 - "),
        "the cap turned implementations away at hop 1, though it reached deep at hop 2: {answer}"
    );
}

#[test]
fn find_call_path_counts_in_a_miss_the_methods_from_reaches_through_an_interface() {
    let answers = answers_over_an_interface(&[(
        "find_call_path",
        json!({"from": "App\\Holder::start", "to": "App\\Plain::boot"}),
    )]);

    assert!(
        answers[0].contains(r#"callees="3""#) && answers[0].contains(r#"found="false""#),
        "start reaches the interface's method and both its implementations: {}",
        answers[0]
    );
}

#[test]
fn find_callers_reads_a_go_interface_as_implemented_only_by_a_type_with_its_every_method() {
    let answers =
        answers_over_an_interface(&[("find_callers", json!({"name": "runs.Kernel.Boot"}))]);

    assert!(
        !answers[0].contains(r#"name="stop""#),
        "Kernel has no Halt, so it is no Wide: {}",
        answers[0]
    );
}

#[test]
fn find_callers_reads_a_go_interface_that_embeds_one_as_implemented_by_a_type_with_both_method_sets()
 {
    let answers = answers_over(
        &[
            ("go.mod", "module m\n\ngo 1.22\n"),
            (
                "p/p.go",
                "package p\n\ntype Runner interface {\n\tRun()\n}\n\n\
                 type Service interface {\n\tRunner\n\tStop()\n}\n\n\
                 type T struct{}\n\nfunc (T) Run() {}\n\nfunc (T) Stop() {}\n\n\
                 type Half struct{}\n\nfunc (Half) Stop() {}\n\n\
                 func shut(s Service) {\n\ts.Stop()\n}\n",
            ),
        ],
        &[
            ("find_callers", json!({"name": "p.T.Stop"})),
            ("find_callers", json!({"name": "p.Half.Stop"})),
        ],
    );

    assert!(
        answers[0].contains(r#"name="shut""#) && answers[0].contains(r#"through="p.Service.Stop""#),
        "{}",
        answers[0]
    );
    assert!(
        answers[1].contains(r#"total="0""#),
        "Half has no Run, so it is no Runner and no Service: {}",
        answers[1]
    );
}

#[test]
fn find_callers_reads_a_go_interface_only_from_a_package_near_the_types() {
    let answers = answers_over(
        &[
            ("go.mod", "module m\n\ngo 1.22\n"),
            (
                "b/b.go",
                "package b\n\ntype Runner interface {\n\tRun() error\n}\n",
            ),
            (
                "c/c.go",
                "package c\n\nimport \"m/b\"\n\nfunc Start(r b.Runner) error {\n\treturn r.Run()\n}\n",
            ),
            (
                "d/d.go",
                "package d\n\nimport \"m/b\"\n\nvar _ b.Runner = U{}\n\ntype U struct{}\n\n\
                 func (U) Run() error { return nil }\n",
            ),
            (
                "e/e.go",
                "package e\n\ntype T struct{}\n\nfunc (T) Run() error { return nil }\n",
            ),
        ],
        &[
            ("find_callers", json!({"name": "d.U.Run"})),
            ("find_callers", json!({"name": "e.T.Run"})),
        ],
    );

    assert!(
        answers[0].contains(r#"name="Start""#) && answers[0].contains(r#"through="b.Runner.Run""#),
        "d imports b: {}",
        answers[0]
    );
    assert!(
        answers[1].contains(r#"total="0""#),
        "e and b import neither the other: {}",
        answers[1]
    );
}

#[test]
fn find_callers_and_find_callees_bind_a_go_call_on_a_field_to_the_method_assigned_to_it() {
    let answers = answers_over(
        &[
            ("go.mod", "module m\n\ngo 1.22\n"),
            (
                "fx/fx.go",
                "package fx\n\ntype Scheduler struct {\n\tSchedulePod func(n int) int\n}\n\n\
                 func (s *Scheduler) schedulePod(n int) int { return n }\n\n\
                 func (s *Scheduler) applyDefaults() {\n\ts.SchedulePod = s.schedulePod\n}\n\n\
                 func (s *Scheduler) cycle() int {\n\treturn s.SchedulePod(1)\n}\n\n\
                 func (s *Scheduler) direct() int {\n\treturn s.schedulePod(1)\n}\n",
            ),
        ],
        &[
            (
                "find_callers",
                json!({"name": "Scheduler.schedulePod", "hops": 1}),
            ),
            ("find_callees", json!({"name": "Scheduler.cycle"})),
            (
                "find_call_path",
                json!({"from": "Scheduler.cycle", "to": "Scheduler.schedulePod"}),
            ),
        ],
    );

    assert!(
        answers[0].contains(r#"name="cycle""#)
            && answers[0].contains(r#"through="fx.Scheduler.SchedulePod""#)
            && answers[0].contains(r#"name="direct""#),
        "{}",
        answers[0]
    );
    assert!(
        answers[1].contains(r#"name="schedulePod""#)
            && answers[1].contains(r#"through="fx.Scheduler.SchedulePod""#)
            && !answers[1].contains("unresolved="),
        "{}",
        answers[1]
    );
    assert!(answers[2].contains(r#"hops="1""#), "{}", answers[2]);
}

#[test]
fn find_callees_reads_a_go_field_s_values_from_lines_of_one_write_in_its_package() {
    let answers = answers_over(
        &[
            ("go.mod", "module m\n\ngo 1.22\n"),
            (
                "fx/fx.go",
                "package fx\n\ntype S struct {\n\tRun  func()\n\tStop func()\n\tHalt func()\n}\n\n\
                 func (s *S) run() {}\n\nfunc stop() {}\n\nfunc halt() {}\n\nfunc stop2() {}\n\n\
                 func (s *S) wire() {\n\ts.Run = s.run\n\ts.Stop = s.Run\n}\n\n\
                 func New() *S {\n\treturn &S{\n\t\tRun: stop,\n\t}\n}\n\n\
                 func Pair() *S {\n\treturn &S{Stop: halt, Run: nil}\n}\n\n\
                 func (s *S) a() { s.Halt = halt }; func (s *S) b() { s.Run = nil }; func c() { _ = stop2 }\n\n\
                 func (s *S) cycle() {\n\ts.Run()\n\ts.Stop()\n\ts.Halt()\n}\n",
            ),
            (
                "other/other.go",
                "package other\n\nimport \"m/fx\"\n\nfunc elsewhere() {}\n\n\
                 func Wire(s *fx.S) {\n\ts.Run = elsewhere\n}\n\nfunc Start(s *fx.S) {\n\ts.Run()\n}\n",
            ),
        ],
        &[
            ("find_callees", json!({"name": "S.cycle"})),
            ("find_callees", json!({"name": "other.Start"})),
            ("find_callers", json!({"name": "other.elsewhere"})),
        ],
    );

    assert!(
        answers[0].contains(r#"name="run""#) && answers[0].contains(r#"name="stop""#),
        "{}",
        answers[0]
    );
    assert!(
        answers[0].contains(r#"name="halt""#)
            && answers[0].contains(r#"through="fx.S.Halt""#)
            && !answers[0].contains(r#"through="fx.S.Stop""#),
        "the literal that writes Stop writes Run too, so it pairs neither with halt, and the line that writes Halt \
         writes Run in another function: {}",
        answers[0]
    );
    assert!(
        !answers[0].contains(r#"name="Run""#)
            && !answers[0].contains(r#"name="stop2""#)
            && answers[0].contains(r#"unresolved="1""#),
        "a field that copies another holds no function the graph names, and another function's read on the line of \
         a write pairs with none: {}",
        answers[0]
    );
    assert!(
        !answers[0].contains(r#"name="elsewhere""#),
        "another package assigns elsewhere: {}",
        answers[0]
    );
    assert!(
        answers[1].contains(r#"name="elsewhere""#) && !answers[1].contains(r#"name="stop""#),
        "{}",
        answers[1]
    );
    assert!(
        answers[2].contains(r#"name="Start""#) && !answers[2].contains(r#"name="cycle""#),
        "{}",
        answers[2]
    );
}

#[test]
fn find_callers_lists_a_caller_that_also_calls_the_method_itself_once_as_a_direct_caller() {
    let answers = answers_over(
        &[
            (
                "composer.json",
                r#"{"autoload": {"psr-4": {"App\\": "src/"}}}"#,
            ),
            (
                "src/A.php",
                "<?php\nnamespace App;\ninterface Runs {\n    public function boot();\n}\n\
                 class Kernel implements Runs {\n    public function boot() {}\n}\n\
                 class Holder {\n    public function start(Runs $runs, Kernel $kernel) {\n        \
                 $runs->boot();\n        $kernel->boot();\n    }\n}\n",
            ),
        ],
        &[
            ("find_callers", json!({"name": "App\\Kernel::boot"})),
            (
                "impact_of_edit",
                json!({"file": "src/A.php", "start_line": 7, "end_line": 7}),
            ),
        ],
    );

    for answer in &answers {
        assert!(
            answer.matches(r#"name="start""#).count() == 1 && !answer.contains("through="),
            "{answer}"
        );
    }
}

#[test]
fn find_callers_lists_no_call_on_this_from_a_class_the_member_walk_sets_below_the_parent() {
    let answers = answers_over(
        &[
            (
                "base.nut",
                "let Base = class {\n  function close() {}\n}\n\n\
                 local Page = class (Base) {\n  function show() {}\n}\n\n\
                 return {\n  Base\n  Page\n}\n",
            ),
            (
                "form.nut",
                "let base = require(\"base.nut\")\n\n\
                 local Page = class (base.Page) {\n  function submit() {\n    this.close()\n  }\n}\n\n\
                 return { Page }\n",
            ),
            (
                "other.nut",
                "let { Base } = require(\"base.nut\")\n\n\
                 local Page = class (Base) {\n  function close() {}\n}\n\n\
                 return { Page }\n",
            ),
        ],
        &[(
            "find_callers",
            json!({"name": "close", "path_prefix": "other.nut"}),
        )],
    );

    assert!(
        !answers[0].contains(r#"name="submit""#),
        "this in form's Page is a Base below base's Page, never other's: {}",
        answers[0]
    );
}

#[test]
fn find_callers_reads_a_cpp_member_as_reached_only_through_the_virtual_one_it_overrides() {
    let answers = answers_over(
        &[(
            "runs.cpp",
            "struct Runs {\n    virtual void boot(int n) = 0;\n    virtual void visit(int* n) {}\n    \
             void plain() {}\n};\n\n\
             struct Kernel : Runs {\n    void boot(int count) override {}\n    void visit(char* c) {}\n    \
             void plain() {}\n};\n\n\
             void start(Runs& runs) {\n    runs.boot(1);\n    runs.visit(nullptr);\n    runs.plain();\n}\n",
        )],
        &[
            ("find_callers", json!({"name": "Kernel::boot"})),
            ("find_callers", json!({"name": "Kernel::visit"})),
            ("find_callers", json!({"name": "Kernel::plain"})),
        ],
    );

    assert!(
        answers[0].contains(r#"name="start""#) && answers[0].contains(r#"through="Runs::boot""#),
        "{}",
        answers[0]
    );
    for answer in &answers[1..] {
        assert!(
            answer.contains(r#"total="0""#),
            "another parameter list, or no virtual, overrides nothing: {answer}"
        );
    }
}

#[test]
fn find_callers_lists_no_call_from_within_another_branch_of_the_hierarchy_or_of_a_constructor() {
    let answers = answers_over(
        &[
            (
                "composer.json",
                r#"{"autoload": {"psr-4": {"App\\": "src/"}}}"#,
            ),
            (
                "src/B.php",
                "<?php\nnamespace App;\nclass Base {\n    public function __construct() {}\n    \
                 public function boot() {}\n    public function run() { $this->boot(); }\n}\n\
                 class Child extends Base {\n    public function __construct() { parent::__construct(); }\n    \
                 public function boot() { parent::boot(); }\n}\n\
                 class Sibling extends Base {\n    public function boot() {}\n}\n\
                 class Cousin extends Base {\n    public function go() { $this->boot(); }\n}\n\
                 class User {\n    public function make() { return new Base(); }\n}\n",
            ),
            (
                "py/app.py",
                "class Base:\n    def __init__(self):\n        pass\n\n    def boot(self):\n        pass\n\n\
                 class Child(Base):\n    def __init__(self):\n        Base.__init__(self)\n\n    \
                 def boot(self):\n        Base.boot(self)\n\n\
                 class Sibling(Base):\n    def __init__(self):\n        pass\n\n    def boot(self):\n        pass\n",
            ),
        ],
        &[
            ("find_callers", json!({"name": "App\\Sibling::boot"})),
            ("find_callers", json!({"name": "App\\Child::__construct"})),
            ("find_callers", json!({"name": "py.app.Sibling.boot"})),
            ("find_callers", json!({"name": "py.app.Sibling.__init__"})),
        ],
    );

    assert!(
        answers[0].contains(r#"name="run""#) && !answers[0].contains(r#"qn="App\\Child::boot""#),
        "parent::boot() runs Base's own boot: {}",
        answers[0]
    );
    assert!(
        !answers[0].contains(r#"name="go""#),
        "$this in Cousin is a Cousin, never a Sibling: {}",
        answers[0]
    );
    assert!(
        !answers[1].contains(r#"name="make""#),
        "new Base() constructs a Base: {}",
        answers[1]
    );
    for answer in &answers[2..] {
        assert!(
            answer.contains(r#"total="0""#),
            "Base.boot(self) and Base.__init__(self) run Base's own: {answer}"
        );
    }
}

#[test]
fn find_callers_reads_a_rust_impl_as_implementing_a_trait_and_no_namesake_struct() {
    let answers = answers_over(
        &[
            ("x/Cargo.toml", "[package]\nname = \"x\"\n"),
            (
                "x/src/lib.rs",
                "pub struct Module;\n\nimpl Module {\n    pub fn new() -> Self {\n        Module\n    }\n}\n\n\
                 pub fn build() -> Module {\n    Module::new()\n}\n",
            ),
            ("y/Cargo.toml", "[package]\nname = \"y\"\n"),
            (
                "y/src/lib.rs",
                "pub trait Module {\n    fn new() -> Self;\n    fn run(&self);\n}\n\npub struct Object;\n\n\
                 impl Module for Object {\n    fn new() -> Self {\n        Object\n    }\n\n    fn run(&self) {}\n}\n\n\
                 pub fn start(m: &dyn Module) {\n    m.run();\n}\n",
            ),
        ],
        &[
            ("find_callers", json!({"name": "Object::new"})),
            ("find_callers", json!({"name": "Object::run"})),
        ],
    );

    assert!(
        answers[0].contains(r#"total="0""#),
        "x's struct Module is no trait Object implements: {}",
        answers[0]
    );
    assert!(
        answers[1].contains(r#"name="start""#) && answers[1].contains(r#"through="Module::run""#),
        "{}",
        answers[1]
    );
}

#[test]
fn the_impact_tools_and_find_call_path_reach_a_method_through_an_interface() {
    let answers = answers_over_an_interface(&[
        (
            "impact_of_edit",
            json!({"file": "src/A.php", "start_line": 7}),
        ),
        (
            "find_call_path",
            json!({"from": "App\\Holder::start", "to": "App\\Kernel::boot"}),
        ),
    ]);

    assert!(
        answers[0].contains(r#"callers="1""#)
            && answers[0].contains(r#"through="App\\Runs::boot""#),
        "{}",
        answers[0]
    );
    assert!(
        answers[1].contains(r#"hops="1""#) && answers[1].contains(r#"through="App\\Runs::boot""#),
        "{}",
        answers[1]
    );
}

/// What a method that no call binds answers while calls of its name that several methods may answer bound none.
const NO_CALL_BINDS: &str = "no call binds it - ambiguous counts the calls of its name that bound none because \
                             several definitions of the name may be meant, and any of them may call this method; \
                             the ambiguous records name them, and if none of them calls it, it is an entry point, \
                             dead code, or reached by dynamic dispatch";

/// The answers to `calls` over a Rust crate whose methods share names: calls on a value of a type the graph does not
/// follow, an element a slice parameter holds, and calls split between two methods of one name.
fn answers_over_shared_method_names(calls: &[(&str, Value)]) -> Vec<String> {
    answers_over(
        &[
            ("Cargo.toml", "[package]\nname = \"app\"\n"),
            (
                "src/lib.rs",
                "mod cancel;\nmod engine;\nmod handle;\nmod index;\nmod run;\nmod scan;\nmod state;\n",
            ),
            (
                "src/cancel.rs",
                "pub struct CancelToken;\n\nimpl CancelToken {\n    pub fn cancel(&self) {}\n\n    \
                 pub fn is_cancelled(&self) -> bool {\n        false\n    }\n}\n",
            ),
            (
                "src/handle.rs",
                "pub struct Handle;\n\nimpl Handle {\n    pub fn cancel(&self) {}\n\n    \
                 pub fn close(&self) {\n        self.cancel();\n    }\n}\n",
            ),
            (
                "src/run.rs",
                "use crate::cancel::CancelToken;\n\npub fn stop(tokens: &[CancelToken]) -> bool { \
                 let token = &tokens[0];\n    token.cancel();\n    token.is_cancelled()\n}\n",
            ),
            (
                "src/index.rs",
                "pub struct Index;\n\nimpl Index {\n    \
                 pub fn refresh_paths(&mut self, paths: &[&str]) -> usize {\n        paths.len()\n    }\n}\n",
            ),
            (
                "src/engine.rs",
                "pub struct Engine;\n\nimpl Engine {\n    \
                 pub fn refresh_paths(&mut self, paths: &[&str]) -> usize {\n        paths.len()\n    }\n\n    \
                 pub fn refresh_paths_limit(&self) -> usize {\n        8\n    }\n}\n",
            ),
            (
                "src/state.rs",
                "use crate::engine::Engine;\n\npub fn refresh(engines: &mut [Engine], paths: &[&str]) -> usize { \
                 let engine = &mut engines[0];\n    \
                 if paths.len() > engine.refresh_paths_limit() {\n        return 0;\n    }\n    \
                 engine.refresh_paths(paths)\n}\n",
            ),
            (
                "src/scan.rs",
                "use crate::index::Index;\n\npub fn scan(indexes: &mut [Index]) -> usize { \
                 let index = &mut indexes[0];\n    \
                 index.refresh_paths(&[\"a.rs\"])\n}\n",
            ),
        ],
        calls,
    )
}

/// The `<ambiguous>` record of the call of `token.cancel()` in `stop`.
const STOP: &str = r#"<ambiguous name="stop" loc="src/run.rs:3-6" at="4"/>"#;

/// The `<ambiguous>` records of the calls of `refresh_paths` on the elements of slices of `Index` and `Engine`.
const REFRESHES: [&str; 2] = [
    r#"<ambiguous name="scan" loc="src/scan.rs:3-5" at="4"/>"#,
    r#"<ambiguous name="refresh" loc="src/state.rs:3-8" at="7"/>"#,
];

/// The `find_callers` answer of the Rust method `qn` at `loc` that no call binds, with the `<ambiguous>` records of
/// the calls of its name that bound none.
fn no_call_binds(qn: &str, loc: &str, ambiguous: &[&str]) -> String {
    let of = qn.rsplit("::").next().unwrap_or(qn);
    let head = [
        format!(r#"<callers of="{qn}" total="1">"#),
        format!(
            "<match lang=\"rust\" of=\"{of}\" qn=\"{qn}\" loc=\"{loc}\" total=\"0\" ambiguous=\"{}\">",
            ambiguous.len()
        ),
        NO_CALL_BINDS.to_owned(),
    ];
    let tail = ["</match>".to_owned(), "</callers>".to_owned()];
    let records = ambiguous.iter().map(|&record| record.to_owned());
    head.into_iter()
        .chain(records)
        .chain(tail)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn find_callers_counts_the_calls_of_a_shared_method_name_it_could_not_bind() {
    let answers = answers_over_shared_method_names(&[
        (
            "find_callers",
            json!({"name": "CancelToken::cancel", "hops": 1}),
        ),
        (
            "find_callers",
            json!({"name": "Index::refresh_paths", "hops": 1}),
        ),
        ("find_callers", json!({"name": "Engine::refresh_paths"})),
        (
            "find_callers",
            json!({"name": "CancelToken::is_cancelled", "hops": 1}),
        ),
        (
            "find_callers",
            json!({"name": "Engine::refresh_paths_limit"}),
        ),
        ("find_callers", json!({"name": "Handle::cancel", "hops": 1})),
    ]);

    assert_eq!(
        answers,
        [
            no_call_binds("CancelToken::cancel", "src/cancel.rs:4", &[STOP]),
            no_call_binds("Index::refresh_paths", "src/index.rs:4-6", &REFRESHES),
            no_call_binds("Engine::refresh_paths", "src/engine.rs:4-6", &REFRESHES),
            lines(&[
                r#"<callers of="CancelToken::is_cancelled" total="1">"#,
                concat!(
                    r#"<match lang="rust" of="is_cancelled" qn="CancelToken::is_cancelled" loc="src/cancel.rs:6-8" "#,
                    r#"total="1" unexpanded="1" consumers="1">"#,
                ),
                concat!(
                    r#"<ref name="stop" loc="src/run.rs:3-6" role="consumer" confidence="likely" hops="1" "#,
                    r#"at="5"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="Engine::refresh_paths_limit" total="1">"#,
                concat!(
                    r#"<match lang="rust" of="refresh_paths_limit" qn="Engine::refresh_paths_limit" "#,
                    r#"loc="src/engine.rs:8-10" total="1" consumers="1">"#,
                ),
                concat!(
                    r#"<ref name="refresh" loc="src/state.rs:3-8" role="consumer" confidence="likely" hops="1" "#,
                    r#"at="4"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="Handle::cancel" total="1">"#,
                concat!(
                    r#"<match lang="rust" of="cancel" qn="Handle::cancel" loc="src/handle.rs:4" total="1" "#,
                    r#"unexpanded="1" ambiguous="1" consumers="1">"#,
                ),
                concat!(
                    r#"<ref name="close" qn="Handle::close" loc="src/handle.rs:6-8" role="consumer" hops="1" "#,
                    r#"at="7"/>"#,
                ),
                STOP,
                "</match>",
                "</callers>",
            ]),
        ]
    );
}

#[test]
fn find_callers_kept_to_one_role_still_counts_every_call_of_the_name_it_could_not_bind() {
    let answers = answers_over_shared_method_names(&[(
        "find_callers",
        json!({"name": "Index::refresh_paths", "hops": 1, "role": "consumer"}),
    )]);

    assert_eq!(
        answers,
        [lines(&[
            r#"<callers of="Index::refresh_paths" role="consumer" total="1">"#,
            concat!(
                r#"<match lang="rust" of="refresh_paths" qn="Index::refresh_paths" loc="src/index.rs:4-6" "#,
                r#"total="0" ambiguous="2">"#,
            ),
            NO_CALL_BINDS,
            r#"<ambiguous name="scan" loc="src/scan.rs:3-5" at="4"/>"#,
            r#"<ambiguous name="refresh" loc="src/state.rs:3-8" at="7"/>"#,
            "</match>",
            "</callers>",
        ])],
        "a role keeps the callers it lists, not the ambiguous calls"
    );
}

#[test]
fn find_references_counts_the_calls_find_callers_could_not_bind() {
    let answers = answers_over_shared_method_names(&[
        ("find_references", json!({"name": "CancelToken::cancel"})),
        (
            "find_references",
            json!({"name": "CancelToken::cancel", "access": "write"}),
        ),
    ]);

    assert_eq!(
        answers[1..],
        [lines(&[
            r#"<references of="CancelToken::cancel" total="1">"#,
            concat!(
                r#"<match lang="rust" of="cancel" qn="CancelToken::cancel" loc="src/cancel.rs:4" kind="method" "#,
                r#"total="0" ambiguous="1" ambiguous_shown="0">no recorded site - resolved calls can omit dynamic "#,
                "or unresolved ones, and uses other than calls are recorded only where the graph records them, so ",
                "this does not show that nothing uses the symbol; a call through a value of the owner's type ",
                "resolves only where the graph can name that type, so some of those calls can be missing</match>",
            ),
            "</references>",
        ])],
        "an access keeps the ambiguous uses of its kind, and a call is none"
    );
    assert_eq!(
        answers[..1],
        [lines(&[
            r#"<references of="CancelToken::cancel" total="1">"#,
            concat!(
                r#"<match lang="rust" of="cancel" qn="CancelToken::cancel" loc="src/cancel.rs:4" kind="method" "#,
                r#"total="0" ambiguous="1">"#,
            ),
            concat!(
                "no recorded site - resolved calls can omit dynamic or unresolved ones, and uses other than calls ",
                "are recorded only where the graph records them, so this does not show that nothing uses the ",
                "symbol; a call through a value of the owner's type resolves only where the graph can name that ",
                "type, so some of those calls can be missing",
            ),
            r#"<ambiguous name="stop" loc="src/run.rs:3-6" at="4" site="call"/>"#,
            "</match>",
            "</references>",
        ])]
    );
}

/// The answers to `calls` over a Rust crate where `imports` makes two calls of `cancel` on one line and
/// `two_lines` makes them on two, each on a value whose type the graph does not follow.
fn answers_over_ambiguous_calls_on_one_line(calls: &[(&str, Value)]) -> Vec<String> {
    answers_over(
        &[
            ("Cargo.toml", "[package]\nname = \"app\"\n"),
            ("src/lib.rs", "mod a;\nmod b;\nmod zz;\n"),
            ("src/a/mod.rs", "mod token;\n"),
            ("src/b/mod.rs", "mod other;\n"),
            (
                "src/a/token.rs",
                "pub struct Token;\nimpl Token {\n    pub fn cancel(&self) {}\n}\n",
            ),
            (
                "src/b/other.rs",
                "pub struct Other;\nimpl Other {\n    pub fn cancel(&self) {}\n}\n",
            ),
            (
                "src/zz/mod.rs",
                "pub fn made() -> impl Sized {\n    0\n}\npub fn imports() {\n    \
                 made().cancel(); made().cancel();\n}\npub fn two_lines() {\n    made().cancel();\n    \
                 made().cancel();\n}\n",
            ),
        ],
        calls,
    )
}

#[test]
fn ambiguous_calls_of_one_holder_on_one_line_list_as_one_record_that_counts_them() {
    let answers = answers_over_ambiguous_calls_on_one_line(&[
        ("find_callers", json!({"name": "Token::cancel", "hops": 1})),
        ("find_references", json!({"name": "Token::cancel"})),
    ]);
    let records = |answer: &str| -> Vec<String> {
        (answer.lines())
            .filter(|line| line.starts_with("<ambiguous "))
            .map(str::to_owned)
            .collect()
    };

    for (answer, site) in [(&answers[0], ""), (&answers[1], r#" site="call""#)] {
        assert!(answer.contains(r#"ambiguous="4">"#), "{answer}");
        assert_eq!(
            records(answer),
            [
                format!(
                    r#"<ambiguous name="imports" loc="src/zz/mod.rs:4-6" at="5"{site} calls="2"/>"#
                ),
                format!(r#"<ambiguous name="two_lines" loc="src/zz/mod.rs:7-10" at="8"{site}/>"#),
                format!(r#"<ambiguous name="two_lines" loc="src/zz/mod.rs:7-10" at="9"{site}/>"#),
            ],
            "the two calls on one line list as one record that counts them"
        );
    }
}

#[test]
fn ambiguous_uses_of_one_holder_on_one_line_list_as_one_record_that_counts_them() {
    let answers = answers_over(
        &[
            (
                "config.py",
                "class Config:\n    def __init__(self):\n        self.timeout = 0\n",
            ),
            (
                "main.py",
                "def run(cfg, other):\n    return cfg.timeout + other.timeout\n",
            ),
        ],
        &[("find_references", json!({"name": "config.Config.timeout"}))],
    );

    assert!(answers[0].contains(r#"ambiguous="2">"#), "{}", answers[0]);
    assert!(
        answers[0].contains(concat!(
            r#"<ambiguous name="run" qn="main.run" loc="main.py:1-2" at="2" site="read" uses="2"/>"#,
            "\n</match>",
        )),
        "the two reads on one line list as one record that counts them: {}",
        answers[0]
    );
}

#[test]
fn find_callers_and_find_references_count_the_ambiguous_calls_a_count_of_arguments_turned_away() {
    let answers = answers_over(
        &[
            (
                "src/box.ts",
                "export class Box {\n  size(): number {\n    return 1;\n  }\n}\n",
            ),
            (
                "src/grid.ts",
                "export class Grid {\n  size(rows: number, cols: number): number {\n    return rows * cols;\n  }\n}\n",
            ),
            (
                "src/pad.ts",
                "export class Pad {\n  size(rows: number, cols?: number): number {\n    return rows;\n  }\n}\n",
            ),
            (
                "src/use.ts",
                "export function measure(u: any, xs: number[]) {\n  return u.size(2, 3) + u.size(...xs);\n}\n",
            ),
        ],
        &[
            ("find_callers", json!({"name": "Box.size", "hops": 1})),
            ("find_references", json!({"name": "Box.size"})),
            ("find_callers", json!({"name": "Grid.size", "hops": 1})),
        ],
    );
    let head = |kind: &str| {
        format!(
            "<match lang=\"jsts\" of=\"size\" qn=\"Box.size\" loc=\"src/box.ts:2-4\"{kind} total=\"0\" \
             ambiguous=\"1\" ambiguous_other_arity=\"1\">\n"
        )
    };

    assert!(answers[0].contains(&head("")), "{}", answers[0]);
    assert!(
        answers[1].contains(&head(" kind=\"method\"")),
        "{}",
        answers[1]
    );
    assert!(
        answers[2].contains(
            "<match lang=\"jsts\" of=\"size\" qn=\"Grid.size\" loc=\"src/grid.ts:2-4\" total=\"0\" ambiguous=\"2\">\n"
        ),
        "a call whose count Grid.size takes is one of its ambiguous calls: {}",
        answers[2]
    );
}

#[test]
fn find_callers_and_find_references_name_the_calls_that_no_include_of_their_file_lets_bind() {
    let answers = answers_over(
        AN_INCLUDE_TWO_HEADERS_MATCH,
        &[
            ("find_callers", json!({"name": "refreshLayouts"})),
            ("find_references", json!({"name": "refreshLayouts"})),
            ("find_callees", json!({"name": "onTheme"})),
        ],
    );

    for answer in &answers[..2] {
        assert!(
            answer.contains(" total=\"0\" ambiguous=\"2\" ambiguous_not_included=\"2\">\n"),
            "{answer}"
        );
        for (holder, line) in [("onResize", 5), ("onTheme", 10)] {
            assert!(
                answer.contains(&format!(
                    "<ambiguous name=\"{holder}\" loc=\"game/resize.cpp:"
                )) && answer.contains(&format!(" at=\"{line}\"")),
                "{answer}"
            );
        }
    }
    assert!(
        answers[0].contains(
            "no call binds it - ambiguous counts the calls of its name that bound none because no include of their \
             file reaches the method, and any of them may call this method; the ambiguous records name them, and if \
             none of them calls it, it is an entry point, dead code, or reached by dynamic dispatch"
        ),
        "{}",
        answers[0]
    );
    assert!(
        answers[2].contains(
            "<unresolved name=\"refreshLayouts\" receiver=\"WidgetManager\" at=\"10\" miss=\"not_admitted\"/>"
        ),
        "{}",
        answers[2]
    );
}

#[test]
fn find_callers_gives_both_reasons_the_calls_of_a_method_bound_none() {
    let answers = answers_over(
        &[
            ("canvas.h", "@interface Canvas\n- (void)paint;\n@end\n"),
            ("other.h", "struct Other { void paint() {} };\n"),
            ("app.mm", "void run(Canvas *x) { [x paint]; }\n"),
            ("q.cpp", "void two() { q.paint(); }\n"),
        ],
        &[("find_callers", json!({"name": "Canvas::paint"}))],
    );

    assert!(
        answers[0].contains(" ambiguous=\"2\" ambiguous_not_included=\"1\">\n")
            && answers[0].contains(
                "because several definitions of the name may be meant or no include of their file reaches the method, \
                 and any of them may call this method"
            ),
        "{}",
        answers[0]
    );
}

#[test]
fn the_impact_tools_count_the_calls_find_callers_could_not_bind() {
    let answers = answers_over_shared_method_names(&[
        (
            "impact_of_edit",
            json!({"file": "src/cancel.rs", "start_line": 4, "end_line": 4}),
        ),
        (
            "impact_of_change",
            json!({"regions": [{"file": "src/index.rs", "start_line": 4, "end_line": 6}]}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<impact of="src/cancel.rs" start_line="4" end_line="4" total="1">"#,
                concat!(
                    r#"<symbol name="cancel" qn="CancelToken::cancel" kind="method" lines="4" callers="0" "#,
                    r#"ambiguous="1" callees="0" reach="0" reach_files="1" reach_band="low" "#,
                    r#"sig="pub fn cancel(&self)"/>"#,
                ),
                r#"<includes total="0"/>"#,
                r#"<included-by total="1">"#,
                r#"<file path="src/lib.rs"/>"#,
                "</included-by>",
                "</impact>",
            ]),
            lines(&[
                concat!(
                    r#"<change regions="1" changed_symbols="1" changed_files="1" footprint="0" "#,
                    r#"footprint_files="0">"#,
                ),
                r#"<seeds total="1">"#,
                concat!(
                    r#"<seed name="refresh_paths" qn="Index::refresh_paths" kind="method" loc="src/index.rs:4-6" "#,
                    r#"callers="0" ambiguous="2" reach="0" reach_band="low"/>"#,
                ),
                "</seeds>",
                "</change>",
            ]),
        ]
    );
}

#[test]
fn the_impact_tools_reach_the_symbols_that_read_or_write_a_field() {
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "wire/errors.go",
            "package wire\n\ntype Error struct {\n\tCode string\n}\n\nfunc (e *Error) Error() string {\n\t\
             return e.Code\n}\n\nfunc (e *Error) Unwrap() string {\n\treturn e.Code\n}\n",
        ),
        (
            "wire/call.go",
            "package wire\n\nfunc call() error {\n\treturn &Error{Code: \"x\"}\n}\n\nfunc Run() {\n\tcall()\n}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answers = [
        client.answer(
            "impact_of_edit",
            &json!({"file": "wire/errors.go", "start_line": 4, "end_line": 4}),
        ),
        client.answer(
            "impact_of_change",
            &json!({"regions": [{"file": "wire/errors.go", "start_line": 4, "end_line": 4}]}),
        ),
    ];

    let impact = [
        &[
            r#"<impact of="wire/errors.go" start_line="4" end_line="4" total="2">"#,
            concat!(
                r#"<symbol name="Error" qn="wire.Error" kind="struct" lines="3-5" callers="0" callees="0" "#,
                r#"reach="0" reach_files="0">"#,
            ),
            concat!(
                "reach=0 counts callers alone - find_references of this symbol with path_prefix this file and line 3 ",
                "finds 3 recorded uses of it beside calls, outside its own lines",
            ),
            "</symbol>",
            concat!(
                r#"<symbol name="Code" qn="wire.Error.Code" kind="field" lines="4" callers="0" users="3" "#,
                r#"callees="0" reach="4" reach_files="1" reach_band="low">"#,
            ),
        ][..],
        &CODE_USERS,
        &[
            "</symbol>",
            r#"<includes total="0"/>"#,
            r#"<included-by total="0"/>"#,
            "</impact>",
        ],
    ];
    let change = [
        &[
            concat!(
                r#"<change regions="1" changed_symbols="2" changed_files="1" footprint="4" "#,
                r#"footprint_files="2">"#,
            ),
            r#"<seeds total="2">"#,
            concat!(
                r#"<seed name="Code" qn="wire.Error.Code" kind="field" loc="wire/errors.go:4" callers="0" "#,
                r#"users="3" reach="4" reach_band="low">"#,
            ),
        ][..],
        &CODE_USERS,
        &[
            "</seed>",
            concat!(
                r#"<seed name="Error" qn="wire.Error" kind="struct" loc="wire/errors.go:3-5" callers="0" "#,
                r#"reach="0">"#,
            ),
            concat!(
                "reach=0 counts callers alone - find_references of this seed with path_prefix its file and line 3 ",
                "finds 3 recorded uses of it beside calls, outside its own lines",
            ),
            "</seed>",
            "</seeds>",
            "</change>",
        ],
    ];

    assert_eq!(answers, [lines(&impact.concat()), lines(&change.concat())]);
}

/// The users of `wire.Error.Code` the impact tools list: the function that writes it and the two methods that read it.
const CODE_USERS: [&str; 5] = [
    r#"<users total="3">"#,
    r#"<ref name="call" qn="wire.call" loc="wire/call.go:3-5" role="consumer" at="4"/>"#,
    r#"<ref name="Error" qn="wire.Error.Error" loc="wire/errors.go:7-9" role="consumer" at="8"/>"#,
    r#"<ref name="Unwrap" qn="wire.Error.Unwrap" loc="wire/errors.go:11-13" role="consumer" at="12"/>"#,
    "</users>",
];

#[test]
fn impact_of_edit_lists_a_called_variable_s_callers_once_among_its_users() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/app\n\ngo 1.22\n"),
            (
                "hook/hook.go",
                "package hook\n\nvar onDone func()\n\nfunc Set(f func()) {\n\tonDone = f\n}\n\nfunc Fire() {\n\t\
                 onDone()\n}\n",
            ),
        ],
        &[(
            "impact_of_edit",
            json!({"file": "hook/hook.go", "start_line": 3, "end_line": 3}),
        )],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<impact of="hook/hook.go" start_line="3" end_line="3" total="1">"#,
            concat!(
                r#"<symbol name="onDone" qn="hook.onDone" kind="variable" lines="3" callers="1" users="2" "#,
                r#"callees="0" reach="2" reach_files="0" reach_band="low">"#,
            ),
            r#"<users total="2">"#,
            r#"<ref name="Set" qn="hook.Set" loc="hook/hook.go:5-7" role="consumer" at="6"/>"#,
            r#"<ref name="Fire" qn="hook.Fire" loc="hook/hook.go:9-11" role="consumer" at="10"/>"#,
            "</users>",
            "</symbol>",
            r#"<includes total="0"/>"#,
            r#"<included-by total="0"/>"#,
            "</impact>",
        ])]
    );
}

#[test]
fn find_callees_binds_nothing_through_a_package_level_cycle() {
    const RUN: &str = "\nfunc run() {\n\ta.Set()\n}\n";

    let one_file = format!("package x\n\nvar a = b\nvar b = a\n{RUN}");
    let self_read = format!("package x\n\nvar a = a\n{RUN}");
    let first_of_two = format!("package x\n\nvar a = b\n{RUN}");
    let three_steps = format!("package x\n\nvar a = b\nvar b = c\nvar c = a\n{RUN}");
    let element = format!("package x\n\nvar a = b[0]\nvar b = a\n{RUN}");
    let trees: [&[(&str, &str)]; 5] = [
        &[("x.go", &one_file)],
        &[("x.go", &self_read)],
        &[
            ("x.go", &first_of_two),
            ("y.go", "package x\n\nvar b = a\n"),
        ],
        &[("x.go", &three_steps)],
        &[("x.go", &element)],
    ];
    let namesake = (
        "u.go",
        "package x\n\ntype U struct{}\n\nfunc (U) Set() {}\n",
    );

    for files in trees {
        let tree = tree(
            &[
                files,
                &[("go.mod", "module example.com/x\n\ngo 1.26\n"), namesake],
            ]
            .concat(),
        );
        let mut client = Client::start(&[]);
        client.index(tree.path());

        let answer = client.answer("find_callees", &json!({"name": "run"}));

        assert!(
            answer.contains(r#"total="0" unresolved="1""#),
            "{files:?} answered {answer}"
        );
    }
}

#[test]
fn find_callees_binds_nothing_through_a_cycle_across_packages() {
    let tree = tree(&[
        ("go.mod", "module example.com/x\n\ngo 1.26\n"),
        (
            "p/p.go",
            "package p\n\nimport \"example.com/x/q\"\n\nvar A = q.B\n\nfunc run() {\n\tA.Set()\n}\n",
        ),
        (
            "q/q.go",
            "package q\n\nimport \"example.com/x/p\"\n\nvar B = p.A\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_callees", &json!({"name": "run"}));

    assert!(answer.contains(r#"total="0" unresolved="1""#), "{answer}");
}

#[test]
fn find_callees_walks_forward_with_the_line_of_each_direct_call() {
    let answers = answers(&[
        ("find_callees", json!({"name": "main"})),
        ("find_callees", json!({"name": "main", "hops": 2})),
        ("find_callees", json!({"name": "Greet"})),
        ("find_callees", json!({"name": "Gret"})),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="main" total="1">"#,
                concat!(
                    r#"<match lang="go" of="main" qn="main.main" loc="cmd/app/main.go:5-8" total="2" "#,
                    r#"unexpanded="2">"#,
                ),
                concat!(
                    r#"<ref name="run" qn="main.run" loc="cmd/app/main.go:10-12" role="consumer" hops="1" "#,
                    r#"at="7"/>"#,
                ),
                concat!(
                    r#"<ref name="New" qn="pkg.New" loc="pkg/service.go:7-9" role="consumer" hops="1" "#,
                    r#"at="6"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="main" total="1">"#,
                concat!(
                    r#"<match lang="go" of="main" qn="main.main" loc="cmd/app/main.go:5-8" total="3" "#,
                    r#"unexpanded="1">"#,
                ),
                concat!(
                    r#"<ref name="run" qn="main.run" loc="cmd/app/main.go:10-12" role="consumer" hops="1" "#,
                    r#"at="7"/>"#,
                ),
                concat!(
                    r#"<ref name="New" qn="pkg.New" loc="pkg/service.go:7-9" role="consumer" hops="1" "#,
                    r#"at="6"/>"#,
                ),
                r#"<ref name="Greet" qn="pkg.Service.Greet" loc="pkg/service.go:12-14" role="consumer" hops="2"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Greet" total="1">"#,
                concat!(
                    r#"<match lang="go" of="Greet" qn="pkg.Service.Greet" loc="pkg/service.go:12-14" total="0">"#,
                    "no callees - no call in its body binds a definition the graph holds; a call into a library or a ",
                    "builtin, through a function value, or by dynamic dispatch binds none</match>",
                ),
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Gret" total="0" one_edit="1">"#,
                "no symbol matches - did you mean:",
                concat!(
                    r#"<suggestion name="Greet" qn="pkg.Service.Greet" kind="method" lang="go" "#,
                    r#"loc="pkg/service.go:12-14"/>"#,
                ),
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn find_callees_counts_the_calls_that_bound_nothing_and_the_callees_below_the_floor() {
    let tree = tree(&[
        ("go.mod", "module example.com/lib\n\ngo 1.22\n"),
        (
            "run.go",
            "package lib\n\nimport \"fmt\"\n\nfunc Run() {\n\tfmt.Println(\"x\")\n\thelper()\n}\n",
        ),
        ("helper.go", "package lib\n\nfunc helper() {}\n"),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    assert_eq!(
        [
            client.answer("find_callees", &json!({"name": "Run"})),
            client.answer(
                "find_callees",
                &json!({"name": "Run", "min_confidence": "certain"})
            ),
            client.answer(
                "find_callees",
                &json!({"name": "helper", "min_confidence": "certain"})
            ),
        ],
        [
            lines(&[
                r#"<callees of="Run" total="1">"#,
                concat!(
                    r#"<match lang="go" of="Run" qn="lib.Run" loc="run.go:5-8" total="1" unexpanded="1" "#,
                    r#"unresolved="1">"#,
                ),
                concat!(
                    r#"<ref name="helper" qn="lib.helper" loc="helper.go:3" role="consumer" confidence="likely" "#,
                    r#"hops="1" at="7"/>"#,
                ),
                r#"<unresolved name="Println" receiver="fmt" at="6" miss="external_import"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="Run" total="1">"#,
                concat!(
                    r#"<match lang="go" of="Run" qn="lib.Run" loc="run.go:5-8" total="0" below_confidence="1" "#,
                    r#"unresolved="1">"#,
                ),
                r#"no callees at this floor - 1 callee binds weakly, maybe another symbol: try min_confidence "any""#,
                r#"<unresolved name="Println" receiver="fmt" at="6" miss="external_import"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="helper" total="1">"#,
                concat!(
                    r#"<match lang="go" of="helper" qn="lib.helper" loc="helper.go:3" total="0">no callees - no "#,
                    "call in its body binds a definition the graph holds; a call into a library or a builtin, ",
                    "through a function value, or by dynamic dispatch binds none</match>",
                ),
                "</callees>",
            ]),
        ],
        "the floor is named only where it dropped a callee"
    );
}

#[test]
fn find_callees_lists_each_call_that_bound_nothing_with_why_it_missed() {
    let tree = tree(&[
        ("go.mod", "module example.com/fx\n\ngo 1.26\n"),
        (
            "fx.go",
            concat!(
                "package fx\n\nimport (\n\t\"fmt\"\n\t\"os\"\n)\n\ntype Token struct{ V int }\n\n",
                "type Box struct{ T Token }\n\nvar g Token\n\nfunc mk() Token { return Token{V: 1} }\n\n",
                "func use(t Token) int {\n\tfmt.Println(t.V)\n\treturn t.V\n}\n\n",
                "func env() string { return os.Getenv(\"X\") }\n\nfunc a() { b() }\n\nfunc b() {}\n\n",
                "func c() {}\n\ntype Runner interface{ Run() }\n\nfunc viaIface(r Runner) { r.Run() }\n\n",
                "func top() { viaIface(nil) }\n\nfunc both() {\n\tenv()\n\tos.Exit(1)\n}\n",
            ),
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answers = [
        json!({"name": "env"}),
        json!({"name": "use"}),
        json!({"name": "viaIface"}),
        json!({"name": "both", "hops": 2}),
    ]
    .map(|arguments| client.answer("find_callees", &arguments));

    let note = "no callees - no call in its body binds a definition the graph holds; each unresolved record is a call \
                that binds none, and its miss says why";
    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="env" total="1">"#,
                r#"<match lang="go" of="env" qn="fx.env" loc="fx.go:21" total="0" unresolved="1">"#,
                note,
                r#"<unresolved name="Getenv" receiver="os" at="21" miss="external_import"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="use" total="1">"#,
                r#"<match lang="go" of="use" qn="fx.use" loc="fx.go:16-19" total="0" unresolved="1">"#,
                note,
                r#"<unresolved name="Println" receiver="fmt" at="17" miss="external_import"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="viaIface" total="1">"#,
                r#"<match lang="go" of="viaIface" qn="fx.viaIface" loc="fx.go:31" total="1" unexpanded="1">"#,
                r#"<ref name="Run" qn="fx.Runner.Run" loc="fx.go:29" role="consumer" hops="1" at="31"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="both" total="1">"#,
                r#"<match lang="go" of="both" qn="fx.both" loc="fx.go:35-38" total="1" unresolved="2">"#,
                r#"<ref name="env" qn="fx.env" loc="fx.go:21" role="consumer" hops="1" at="36"/>"#,
                r#"<unresolved name="Exit" receiver="os" at="37" miss="external_import"/>"#,
                concat!(
                    r#"<unresolved name="Getenv" receiver="os" at="21" caller_loc="fx.go:21" "#,
                    r#"miss="external_import"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn find_call_path_states_what_from_reaches_and_each_call_a_miss_could_not_follow() {
    let tree = tree(&[
        ("go.mod", "module example.com/fx\n\ngo 1.26\n"),
        (
            "fx.go",
            concat!(
                "package fx\n\nimport (\n\t\"fmt\"\n\t\"os\"\n)\n\ntype Token struct{ V int }\n\n",
                "type Box struct{ T Token }\n\nvar g Token\n\nfunc mk() Token { return Token{V: 1} }\n\n",
                "func use(t Token) int {\n\tfmt.Println(t.V)\n\treturn t.V\n}\n\n",
                "func env() string { return os.Getenv(\"X\") }\n\nfunc a() { b() }\n\nfunc b() {}\n\n",
                "func c() {}\n\ntype Runner interface{ Run() }\n\nfunc viaIface(r Runner) { r.Run() }\n\n",
                "func top() { viaIface(nil) }\n\nfunc both() {\n\tenv()\n\tos.Exit(1)\n}\n",
            ),
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answers = [
        json!({"from": "a", "to": "c"}),
        json!({"from": "top", "to": "c"}),
        json!({"from": "both", "to": "c"}),
    ]
    .map(|arguments| client.answer("find_call_path", &arguments));

    let records = "no call chain within 8 calls - each unresolved record is a call within 8 calls of from that the \
                   graph could not follow, where a chain it does not hold can pass: miss= says why the call bound \
                   nothing, through= names an interface method that no method of the graph implements";
    assert_eq!(
        answers,
        [
            lines(&[
                r#"<call_path from="a" to="c" total="1">"#,
                concat!(
                    r#"<match lang="go" from="fx.a" from_loc="fx.go:23" to="fx.c" to_loc="fx.go:27" max_hops="8" "#,
                    r#"callees="1" found="false">no call chain within 8 calls - every call the graph records "#,
                    "within 8 calls of from binds a definition it holds</match>",
                ),
                "</call_path>",
            ]),
            lines(&[
                r#"<call_path from="top" to="c" total="1">"#,
                concat!(
                    r#"<match lang="go" from="fx.top" from_loc="fx.go:33" to="fx.c" to_loc="fx.go:27" "#,
                    r#"max_hops="8" callees="2" unresolved="1" found="false">"#,
                ),
                records,
                r#"<unresolved name="Run" at="31" caller_loc="fx.go:31" through="fx.Runner.Run"/>"#,
                "</match>",
                "</call_path>",
            ]),
            lines(&[
                r#"<call_path from="both" to="c" total="1">"#,
                concat!(
                    r#"<match lang="go" from="fx.both" from_loc="fx.go:35-38" to="fx.c" to_loc="fx.go:27" "#,
                    r#"max_hops="8" callees="1" unresolved="2" found="false">"#,
                ),
                records,
                r#"<unresolved name="Exit" receiver="os" at="37" miss="external_import"/>"#,
                concat!(
                    r#"<unresolved name="Getenv" receiver="os" at="21" caller_loc="fx.go:21" "#,
                    r#"miss="external_import"/>"#,
                ),
                "</match>",
                "</call_path>",
            ]),
        ]
    );
}

#[test]
fn find_call_path_counts_in_a_miss_the_callers_that_reach_to() {
    let tree = tree(&[
        ("go.mod", "module example.com/fx\n\ngo 1.26\n"),
        (
            "fx.go",
            "package fx\n\nfunc a() { b() }\n\nfunc top() { a() }\n\nfunc b() {}\n\nfunc c() {}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answers = [
        json!({"from": "c", "to": "b"}),
        json!({"from": "c", "to": "b", "hops": 1}),
    ]
    .map(|arguments| client.answer("find_call_path", &arguments));

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<call_path from="c" to="b" total="1">"#,
                concat!(
                    r#"<match lang="go" from="fx.c" from_loc="fx.go:9" to="fx.b" to_loc="fx.go:7" max_hops="8" "#,
                    r#"callers="2" found="false">no call chain within 8 calls - every call the graph records "#,
                    "within 8 calls of from binds a definition it holds</match>",
                ),
                "</call_path>",
            ]),
            lines(&[
                r#"<call_path from="c" to="b" total="1">"#,
                concat!(
                    r#"<match lang="go" from="fx.c" from_loc="fx.go:9" to="fx.b" to_loc="fx.go:7" max_hops="1" "#,
                    r#"at_hops_bound="1" callers="1" found="false">no call chain within 1 calls - every call the "#,
                    "graph records within 1 calls of from binds a definition it holds</match>",
                ),
                "</call_path>",
            ]),
        ]
    );
}

#[test]
fn find_call_path_lists_the_first_50_calls_a_miss_could_not_follow_and_names_the_read_past_them() {
    let calls = "\tos.Exit(1)\n".repeat(51);
    let tree = tree(&[
        ("go.mod", "module example.com/fx\n\ngo 1.26\n"),
        (
            "fx.go",
            &format!("package fx\n\nimport \"os\"\n\nfunc run() {{\n{calls}}}\n\nfunc c() {{}}\n"),
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_call_path", &json!({"from": "run", "to": "c"}));

    let listed = (6..56).map(|line| {
        format!(r#"<unresolved name="Exit" receiver="os" at="{line}" miss="external_import"/>"#)
    });
    let expected: Vec<String> = [
        r#"<call_path from="run" to="c" total="1">"#.to_owned(),
        concat!(
            r#"<match lang="go" from="fx.run" from_loc="fx.go:5-57" to="fx.c" to_loc="fx.go:59" max_hops="8" "#,
            r#"unresolved="51" unresolved_shown="50" found="false">"#,
        )
        .to_owned(),
        "no call chain within 8 calls - each unresolved record is a call within 8 calls of from that the graph could \
         not follow, where a chain it does not hold can pass: miss= says why the call bound nothing, through= names \
         an interface method that no method of the graph implements"
            .to_owned(),
    ]
    .into_iter()
    .chain(listed)
    .chain([
        "a fixed cap cut these unresolved records - read_definitions of the symbols find_callees of from walks with \
         these hops lists the rest"
            .to_owned(),
        "</match>".to_owned(),
        "</call_path>".to_owned(),
    ])
    .collect();
    assert_eq!(answer, expected.join("\n"));
}

#[test]
fn find_callees_lists_the_first_50_calls_that_bound_nothing_and_names_the_read_past_them() {
    let calls = "\tos.Exit(1)\n".repeat(51);
    let tree = tree(&[
        ("go.mod", "module example.com/fx\n\ngo 1.26\n"),
        (
            "fx.go",
            &format!("package fx\n\nimport \"os\"\n\nfunc run() {{\n{calls}}}\n"),
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_callees", &json!({"name": "run"}));

    let listed = (6..56).map(|line| {
        format!(r#"<unresolved name="Exit" receiver="os" at="{line}" miss="external_import"/>"#)
    });
    let expected: Vec<String> = [
        r#"<callees of="run" total="1">"#.to_owned(),
        concat!(
            r#"<match lang="go" of="run" qn="fx.run" loc="fx.go:5-57" total="0" unresolved="51" "#,
            r#"unresolved_shown="50">"#,
        )
        .to_owned(),
        "no callees - no call in its body binds a definition the graph holds; each unresolved record is a call that \
         binds none, and its miss says why"
            .to_owned(),
    ]
    .into_iter()
    .chain(listed)
    .chain([
        "a fixed cap cut these unresolved records - read_definitions of the symbols walked lists the rest".to_owned(),
        "</match>".to_owned(),
        "</callees>".to_owned(),
    ])
    .collect();
    assert_eq!(answer, expected.join("\n"));
}

#[test]
fn find_references_counts_the_sites_below_the_floor_and_names_it_only_where_it_dropped_some() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/lib\n\ngo 1.22\n"),
            (
                "helper.go",
                "package lib\n\nvar limit = 3\n\nfunc helper() {}\n",
            ),
            (
                "run.go",
                "package lib\n\nfunc Run() int {\n\thelper()\n\treturn limit\n}\n",
            ),
            ("stop.go", "package lib\n\nfunc Stop() {\n\thelper()\n}\n"),
        ],
        &[
            (
                "find_references",
                json!({"name": "helper", "min_confidence": "certain"}),
            ),
            (
                "find_references",
                json!({"name": "limit", "min_confidence": "certain", "access": "read"}),
            ),
            (
                "find_references",
                json!({"name": "limit", "min_confidence": "certain", "access": "write"}),
            ),
            (
                "find_references",
                json!({"name": "Stop", "min_confidence": "certain"}),
            ),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="helper" total="1">"#,
                concat!(
                    r#"<match lang="go" of="helper" qn="lib.helper" loc="helper.go:5" kind="function" total="0" "#,
                    r#"below_confidence="2">no recorded site at this floor - 2 uses bind weakly, maybe another "#,
                    r#"symbol: try min_confidence "any"</match>"#,
                ),
                "</references>",
            ]),
            lines(&[
                r#"<references of="limit" total="1">"#,
                concat!(
                    r#"<match lang="go" of="limit" qn="lib.limit" loc="helper.go:3" kind="variable" total="0" "#,
                    r#"below_confidence="1">no recorded site at this floor - 1 use binds weakly, maybe another "#,
                    r#"symbol: try min_confidence "any"</match>"#,
                ),
                "</references>",
            ]),
            lines(&[
                r#"<references of="limit" total="1">"#,
                concat!(
                    r#"<match lang="go" of="limit" qn="lib.limit" loc="helper.go:3" kind="variable" total="0">no "#,
                    "recorded site - resolved calls can omit dynamic or unresolved ones, and uses other than calls ",
                    "are recorded only where the graph records them, so this does not show that nothing uses the ",
                    "symbol</match>",
                ),
                "</references>",
            ]),
            lines(&[
                r#"<references of="Stop" total="1">"#,
                concat!(
                    r#"<match lang="go" of="Stop" qn="lib.Stop" loc="stop.go:3-5" kind="function" total="0">no "#,
                    "recorded site - resolved calls can omit dynamic or unresolved ones, and uses other than calls ",
                    "are recorded only where the graph records them, so this does not show that nothing uses the ",
                    "symbol</match>",
                ),
                "</references>",
            ]),
        ]
    );
}

#[test]
fn find_callers_names_the_floor_only_where_it_dropped_callers() {
    let answers = answers_over_shared_method_names(&[
        (
            "find_callers",
            json!({"name": "CancelToken::cancel", "min_confidence": "certain"}),
        ),
        (
            "find_callers",
            json!({"name": "CancelToken", "min_confidence": "certain"}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="CancelToken::cancel" total="1">"#,
                concat!(
                    r#"<match lang="rust" of="cancel" qn="CancelToken::cancel" loc="src/cancel.rs:4" total="0" "#,
                    r#"ambiguous="1">"#,
                ),
                NO_CALL_BINDS,
                r#"<ambiguous name="stop" loc="src/run.rs:3-6" at="4"/>"#,
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="CancelToken" total="1">"#,
                concat!(
                    r#"<match lang="rust" of="CancelToken" loc="src/cancel.rs:1" total="0">no "#,
                    "callers - the graph holds no call that names this struct; find_references lists its recorded ",
                    "uses</match>",
                ),
                "</callers>",
            ]),
        ]
    );
}

/// A Go package whose `Run` and `Stop` each call `helper`, and whose `Start` calls `Stop`, each from another file, a
/// call that binds `likely`.
const HELPER_CALLERS: [(&str, &str); 5] = [
    ("go.mod", "module example.com/lib\n\ngo 1.22\n"),
    ("helper.go", "package lib\n\nfunc helper() {}\n"),
    ("run.go", "package lib\n\nfunc Run() {\n\thelper()\n}\n"),
    ("start.go", "package lib\n\nfunc Start() {\n\tStop()\n}\n"),
    ("stop.go", "package lib\n\nfunc Stop() {\n\thelper()\n}\n"),
];

#[test]
fn find_call_path_counts_the_callers_below_the_floor_that_it_did_not_follow() {
    let answers = answers_over(
        &HELPER_CALLERS,
        &[
            (
                "find_call_path",
                json!({"from": "Run", "to": "helper", "min_confidence": "certain"}),
            ),
            (
                "find_call_path",
                json!({"from": "Run", "to": "Stop", "min_confidence": "certain"}),
            ),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<call_path from="Run" to="helper" total="1">"#,
                concat!(
                    r#"<match lang="go" from="lib.Run" from_loc="run.go:3-5" to="lib.helper" to_loc="helper.go:3" "#,
                    r#"max_hops="8" below_confidence="2" "#,
                    r#"found="false">no call chain within 8 calls at this floor - 2 callers bind weakly, maybe "#,
                    r#"another symbol: try min_confidence "any" - every call the graph records within 8 calls of "#,
                    "from binds a definition it holds</match>",
                ),
                "</call_path>",
            ]),
            lines(&[
                r#"<call_path from="Run" to="Stop" total="1">"#,
                concat!(
                    r#"<match lang="go" from="lib.Run" from_loc="run.go:3-5" to="lib.Stop" to_loc="stop.go:3-5" "#,
                    r#"max_hops="8" below_confidence="1" "#,
                    r#"found="false">no call chain within 8 calls at this floor - 1 caller binds weakly, maybe "#,
                    r#"another symbol: try min_confidence "any" - every call the graph records within 8 calls of "#,
                    "from binds a definition it holds</match>",
                ),
                "</call_path>",
            ]),
        ]
    );
}

#[test]
fn find_call_path_writes_hops_for_a_chain_alone_and_zero_for_one_symbol() {
    let answers = answers(&[
        ("find_call_path", json!({"from": "Greet", "to": "Greet"})),
        ("find_call_path", json!({"from": "Greet", "to": "main"})),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<call_path from="Greet" to="Greet" total="1">"#,
                concat!(
                    r#"<match lang="go" from="pkg.Service.Greet" from_loc="pkg/service.go:12-14" "#,
                    r#"to="pkg.Service.Greet" to_loc="pkg/service.go:12-14" hops="0" max_hops="8"/>"#,
                ),
                "</call_path>",
            ]),
            lines(&[
                r#"<call_path from="Greet" to="main" total="1">"#,
                concat!(
                    r#"<match lang="go" from="pkg.Service.Greet" from_loc="pkg/service.go:12-14" to="main.main" "#,
                    r#"to_loc="cmd/app/main.go:5-8" max_hops="8" found="false">no call chain within 8 calls - "#,
                    "every call the graph records within 8 calls of from binds a definition it holds</match>",
                ),
                "</call_path>",
            ]),
        ]
    );
}

#[test]
fn find_call_path_names_the_floor_only_where_it_dropped_callers() {
    let answers = answers_over(
        &HELPER_CALLERS,
        &[(
            "find_call_path",
            json!({"from": "helper", "to": "Run", "min_confidence": "certain"}),
        )],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<call_path from="helper" to="Run" total="1">"#,
            concat!(
                r#"<match lang="go" from="lib.helper" from_loc="helper.go:3" to="lib.Run" to_loc="run.go:3-5" "#,
                r#"max_hops="8" found="false">no call "#,
                "chain within 8 calls - every call the graph records within 8 calls of from binds a definition it ",
                "holds</match>",
            ),
            "</call_path>",
        ])]
    );
}

const GREET_SEED: [&str; 5] = [
    concat!(
        r#"<seed name="Greet" qn="pkg.Service.Greet" kind="method" loc="pkg/service.go:12-14" callers="1" "#,
        r#"reach="2" reach_band="low">"#,
    ),
    r#"<callers total="1">"#,
    r#"<ref name="run" qn="main.run" loc="cmd/app/main.go:10-12" role="consumer" at="11"/>"#,
    "</callers>",
    "</seed>",
];

const MAIN_HOTSPOT: [&str; 3] = [
    r#"<hotspots total="1">"#,
    concat!(
        r#"<hotspot name="main" qn="main.main" kind="function" loc="cmd/app/main.go:5-8" role="entry" "#,
        r#"reached_by="2" hops="1"/>"#,
    ),
    "</hotspots>",
];

#[test]
fn impact_of_change_lists_the_changed_symbols_and_where_their_reaches_meet() {
    let answers = answers(&[(
        "impact_of_change",
        json!({"regions": [{"file": "pkg/service.go", "start_line": 7, "end_line": 14}]}),
    )]);

    let new_seed = [
        concat!(
            r#"<seed name="New" qn="pkg.New" kind="function" loc="pkg/service.go:7-9" callers="1" "#,
            r#"reach="1" reach_band="low">"#,
        ),
        r#"<callers total="1">"#,
        r#"<ref name="main" qn="main.main" loc="cmd/app/main.go:5-8" role="entry" at="6"/>"#,
        "</callers>",
        "</seed>",
    ];
    assert_eq!(
        answers,
        [lines(
            &[
                &[
                    concat!(
                        r#"<change regions="1" changed_symbols="2" changed_files="1" footprint="2" "#,
                        r#"footprint_files="1">"#,
                    ),
                    r#"<seeds total="2">"#,
                ][..],
                &GREET_SEED,
                &new_seed,
                &["</seeds>"],
                &MAIN_HOTSPOT,
                &["</change>"],
            ]
            .concat()
        )]
    );
}

#[test]
fn impact_of_change_reads_a_diff_and_counts_the_regions_no_symbol_holds() {
    let diff = "\
diff --git a/pkg/service.go b/pkg/service.go
--- a/pkg/service.go
+++ b/pkg/service.go
@@ -8 +8 @@ func New() *Service {
-\treturn nil
+\treturn &Service{}
@@ -13 +13 @@ func (s *Service) Greet(name string) string {
-\treturn name
+\treturn \"hi \" + name
diff --git a/README.md b/README.md
--- a/README.md
+++ b/README.md
@@ -1 +1 @@
-# old
+# app
";
    let answers = answers(&[
        ("impact_of_change", json!({"diff": diff, "limit": 1})),
        (
            "impact_of_change",
            json!({"regions": [{"file": "README.md"}]}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(
                &[
                    &[
                        concat!(
                            r#"<change regions="3" changed_symbols="2" changed_files="1" footprint="2" "#,
                            r#"footprint_files="1" unheld_regions="1" unclaimed_regions="1">"#,
                        ),
                        r#"<seeds total="2" shown="1" truncated="true">"#,
                    ][..],
                    &GREET_SEED,
                    &[LIMIT_CUT, "</seeds>"],
                    &MAIN_HOTSPOT,
                    &["</change>"],
                ]
                .concat()
            ),
            concat!(
                r#"<change regions="1" changed_symbols="0" changed_files="0" footprint="0" footprint_files="0" "#,
                r#"unheld_regions="1" unclaimed_regions="1">no symbols in these regions - they cover only "#,
                "file-scope code (imports, comments) or files no code graph holds (counted in unheld_regions); zero ",
                "symbols is not proof the change is safe, and find_importers lists the files that include a changed ",
                "file</change>",
            )
            .to_owned(),
        ]
    );
}

/// The line of an `impact_of_change` answer that says why it leaves hunks out.
const UNMATCHED_HUNKS: &str = "the indexed tree does not hold the lines of the unmatched hunks at the numbers their \
                               headers give, so the answer leaves these hunks out - apply the change to the tree and \
                               refresh, or index_root a tree that holds the change";

#[test]
fn impact_of_change_names_no_symbol_for_a_hunk_the_tree_does_not_hold() {
    let before = "def alpha():\n    return beta()\n\n\ndef beta():\n    return gamma()\n\n\n\
                  def gamma():\n    return 1\n\n\ndef omega():\n    return 2\n";
    let after = format!(
        "W = 1\nX = 2\nY = 3\nZ = 4\n{}",
        before.replace("gamma()\n\n", "gamma() + 1\n\n")
    );
    let diff = "\
--- a/a.py
+++ b/a.py
@@ -0,0 +1,4 @@
+W = 1
+X = 2
+Y = 3
+Z = 4
@@ -6 +10 @@ def beta():
-    return gamma()
+    return gamma() + 1
";
    let tree = tree(&[("a.py", before), ("b.py", "def held():\n    return 3\n")]);
    let mut client = Client::start(&[]);
    client.index(tree.path());
    let mut ask = |diff: &str| client.answer("impact_of_change", &json!({"diff": diff}));

    let unmatched = [
        UNMATCHED_HUNKS,
        r#"<unmatched_files total="1">"#,
        r#"<file path="a.py"/>"#,
        "</unmatched_files>",
        "</change>",
    ];
    assert_eq!(
        ask(diff),
        lines(
            &[
                &[concat!(
                    r#"<change regions="2" changed_symbols="0" changed_files="0" footprint="0" footprint_files="0" "#,
                    r#"unmatched_hunks="2">"#,
                )][..],
                &unmatched,
            ]
            .concat()
        )
    );
    assert_eq!(
        ask(&format!(
            "{diff}--- a/b.py\n+++ b/b.py\n@@ -2 +2 @@\n-    return 0\n+    return 3\n{diff}"
        )),
        lines(
            &[
                &[
                    concat!(
                        r#"<change regions="5" changed_symbols="1" changed_files="1" footprint="0" "#,
                        r#"footprint_files="0" unmatched_hunks="4">"#,
                    ),
                    r#"<seeds total="1">"#,
                    concat!(
                        r#"<seed name="held" qn="b.held" kind="function" loc="b.py:1-2" callers="0" reach="0" "#,
                        r#"reach_band="low"/>"#,
                    ),
                    "</seeds>",
                ][..],
                &unmatched,
            ]
            .concat()
        )
    );

    std::fs::write(tree.path().join("a.py"), after).unwrap();
    client.answer("refresh", &json!({}));
    assert_eq!(
        client.answer("impact_of_change", &json!({"diff": diff})),
        client.answer(
            "impact_of_change",
            &json!({"regions": [
                {"file": "a.py", "start_line": 1, "end_line": 4},
                {"file": "a.py", "start_line": 10, "end_line": 10},
            ]}),
        ),
    );
}

#[test]
fn impact_of_change_ends_the_hotspots_its_limit_cut_with_the_line_that_names_limit() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/app\n\ngo 1.22\n"),
            (
                "app.go",
                "package app\n\nfunc A() {}\n\nfunc B() {}\n\nfunc X() {\n\tA()\n\tB()\n}\n\n\
                 func Y() {\n\tA()\n\tB()\n}\n\nfunc Z() {\n\tA()\n\tB()\n}\n",
            ),
        ],
        &[
            (
                "impact_of_change",
                json!({"regions": [{"file": "app.go", "start_line": 3, "end_line": 5}], "limit": 2}),
            ),
            (
                "impact_of_change",
                json!({"regions": [{"file": "app.go", "start_line": 3, "end_line": 5}], "limit": 3}),
            ),
        ],
    );

    let (cut, whole) = (&answers[0], &answers[1]);
    assert!(
        cut.contains(r#"<seeds total="2">"#)
            && cut.contains(r#"<hotspots total="3" shown="2" truncated="true">"#),
        "{cut}"
    );
    assert!(
        cut.contains(&format!("/>\n{LIMIT_CUT}\n</hotspots>")),
        "{cut}"
    );
    assert_eq!(
        cut.matches(LIMIT_CUT).count(),
        1,
        "the seeds the limit did not cut end with no line: {cut}"
    );
    assert!(
        whole.contains(r#"<hotspots total="3">"#) && !whole.contains(LIMIT_CUT),
        "{whole}"
    );
}

#[test]
fn impact_of_change_names_the_language_that_leaves_a_region_s_file_out_and_counts_the_paths_it_lacks()
 {
    let files = [
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        ("a.go", "package app\n\nfunc A() {}\n"),
        ("_skip.go", "package app\n\nfunc Skipped() {}\n"),
        (".hidden.go", "package app\n\nfunc Hidden() {}\n"),
        ("notes.txt", "notes\n"),
    ];
    let diff = "\
diff --git a/_skip.go b/_skip.go
--- a/_skip.go
+++ b/_skip.go
@@ -3 +3 @@
-func Skipped() {}
+func Skipped() { _ = 1 }
diff --git a/gone.go b/gone.go
--- a/gone.go
+++ b/gone.go
@@ -1 +1 @@
-package app
+package gone
";
    let answers = answers_over(
        &files,
        &[
            ("impact_of_change", json!({"diff": diff})),
            (
                "impact_of_change",
                json!({"regions": [
                    {"file": "a.go"},
                    {"file": "_skip.go"},
                    {"file": ".hidden.go"},
                    {"file": "notes.txt"},
                ]}),
            ),
        ],
    );
    let declined = |regions: usize| {
        format!(
            "<declined language=\"go\" regions=\"{regions}\">the go language leaves these regions' files out of its \
             graph: no Go build reads a file whose name starts with _ or . - read or grep them</declined>"
        )
    };

    assert_eq!(
        answers,
        [
            lines(&[
                concat!(
                    r#"<change regions="2" changed_symbols="0" changed_files="0" footprint="0" footprint_files="0" "#,
                    r#"unheld_regions="2" missing_regions="1">"#,
                ),
                concat!(
                    "no symbols in these regions - they cover only file-scope code (imports, comments) or files no ",
                    "code graph holds (counted in unheld_regions); zero symbols is not proof the change is safe, and ",
                    "find_importers lists the files that include a changed file",
                ),
                &declined(1),
                "</change>",
            ]),
            lines(&[
                concat!(
                    r#"<change regions="4" changed_symbols="1" changed_files="1" footprint="0" footprint_files="0" "#,
                    r#"unheld_regions="3" unclaimed_regions="1">"#,
                ),
                r#"<seeds total="1">"#,
                r#"<seed name="A" qn="app.A" kind="function" loc="a.go:3" callers="0" reach="0" reach_band="low"/>"#,
                "</seeds>",
                &declined(2),
                "</change>",
            ]),
        ]
    );
}

#[test]
fn find_unused_lists_what_nothing_reaches_and_counts_what_it_did_not_judge() {
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "main.go",
            "package main\n\nfunc main() {\n\tused()\n\tHelper()\n}\n\nfunc used() {}\n\nfunc unused() {}\n\n\
             func Helper() {}\n",
        ),
        ("pkg/pkg.go", "package pkg\n\nfunc Helper() {}\n"),
        (
            "pkg/pkg_test.go",
            "package pkg\n\nimport \"testing\"\n\nfunc TestHelper(t *testing.T) {}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    assert_eq!(
        [
            client.answer("find_unused", &json!({})),
            client.answer("find_unused", &json!({"limit": 1})),
            client.answer("find_unused", &json!({"path_prefix": "pkg/"})),
            client.answer("find_unused", &json!({"path_prefix": "pkg/pkg_test.go"})),
            client.answer("find_unused", &json!({"path_prefix": "go."})),
            client.answer("find_unused", &json!({"languages": []})),
        ],
        [
            lines(&[
                r#"<unused total="2" exported="1" live="2">"#,
                r#"<unjudged test="1" entry="1"/>"#,
                r#"<symbol name="unused" qn="main.unused" kind="function" lang="go" loc="main.go:10"/>"#,
                concat!(
                    r#"<symbol name="Helper" qn="pkg.Helper" kind="function" lang="go" loc="pkg/pkg.go:3" "#,
                    r#"exported="true" name_used_elsewhere="true"/>"#,
                ),
                &unsearched_names(1),
                "</unused>",
            ]),
            lines(&[
                r#"<unused total="2" shown="1" truncated="true" exported="1" live="2">"#,
                r#"<unjudged test="1" entry="1"/>"#,
                r#"<symbol name="unused" qn="main.unused" kind="function" lang="go" loc="main.go:10"/>"#,
                &unsearched_names(1),
                LIMIT_CUT,
                "</unused>",
            ]),
            lines(&[
                r#"<unused path_prefix="pkg/" total="1" exported="1" live="0">"#,
                r#"<unjudged test="1"/>"#,
                concat!(
                    r#"<symbol name="Helper" qn="pkg.Helper" kind="function" lang="go" loc="pkg/pkg.go:3" "#,
                    r#"exported="true" name_used_elsewhere="true"/>"#,
                ),
                "</unused>",
            ]),
            lines(&[
                r#"<unused path_prefix="pkg/pkg_test.go" total="0" live="0">"#,
                r#"<unjudged test="1"/>"#,
                "no unused definition among those judged - what was not judged is counted in <unjudged>",
                "</unused>",
            ]),
            concat!(
                r#"<unused path_prefix="go." total="0" live="0">no definition in a code graph lies under "#,
                "path_prefix - the paths it starts are in no graph, or define nothing</unused>",
            )
            .to_owned(),
            concat!(
                r#"<unused languages="[]" total="0" live="0">no language selected - an empty languages list "#,
                "searches no graph; omit languages to search every indexed language</unused>",
            )
            .to_owned(),
        ]
    );
}

#[test]
fn a_quirrel_function_its_file_keeps_private_ranks_high_from_a_wider_reach_than_one_it_hands_out() {
    let mut script = String::from("function hidden() {}\n::shown <- function() {}\n");
    for at in 0..20 {
        writeln!(script, "function user{at}() {{ hidden(); shown() }}")
            .expect("a string takes the text");
    }
    let edit_of = |line: u32| {
        let edit = json!({"file": "hud.nut", "start_line": line, "end_line": line});
        ("impact_of_edit", edit)
    };

    let answers = answers_over(&[("hud.nut", &script)], &[edit_of(1), edit_of(2)]);

    assert!(
        answers[0].contains(r#"reach="20" reach_files="0" reach_band="medium""#),
        "{}",
        answers[0]
    );
    assert!(
        answers[1].contains(r#"reach="20" reach_files="0" reach_band="high""#),
        "{}",
        answers[1]
    );
}

#[test]
fn find_unused_marks_what_a_language_exports_and_counts_it_past_the_limit() {
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "pkg/pkg.go",
            "package pkg\n\nfunc Exported() {}\n\nfunc internal() {}\n\nfunc Tail() {}\n",
        ),
        (
            "ui/hud.nut",
            "function hidden() {}\n\nreturn { hud = @() null }\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    assert_eq!(
        [
            client.answer("find_unused", &json!({})),
            client.answer("find_unused", &json!({"languages": ["go"], "limit": 1})),
            client.answer("find_unused", &json!({"path_prefix": "pkg/"})),
        ],
        [
            lines(&[
                r#"<unused total="5" exported="3" live="0">"#,
                concat!(
                    r#"<symbol name="Exported" qn="pkg.Exported" kind="function" lang="go" loc="pkg/pkg.go:3" "#,
                    r#"exported="true"/>"#,
                ),
                r#"<symbol name="internal" qn="pkg.internal" kind="function" lang="go" loc="pkg/pkg.go:5"/>"#,
                concat!(
                    r#"<symbol name="Tail" qn="pkg.Tail" kind="function" lang="go" loc="pkg/pkg.go:7" "#,
                    r#"exported="true"/>"#,
                ),
                r#"<symbol name="hidden" kind="function" lang="quirrel" loc="ui/hud.nut:1"/>"#,
                r#"<symbol name="hud" kind="function" lang="quirrel" loc="ui/hud.nut:3" exported="true"/>"#,
                &unsearched_names(5),
                "</unused>",
            ]),
            lines(&[
                r#"<unused languages="go" total="3" shown="1" truncated="true" exported="2" live="0">"#,
                concat!(
                    r#"<symbol name="Exported" qn="pkg.Exported" kind="function" lang="go" loc="pkg/pkg.go:3" "#,
                    r#"exported="true"/>"#,
                ),
                &unsearched_names(1),
                LIMIT_CUT,
                "</unused>",
            ]),
            lines(&[
                r#"<unused path_prefix="pkg/" total="3" exported="2" live="0">"#,
                concat!(
                    r#"<symbol name="Exported" qn="pkg.Exported" kind="function" lang="go" loc="pkg/pkg.go:3" "#,
                    r#"exported="true"/>"#,
                ),
                r#"<symbol name="internal" qn="pkg.internal" kind="function" lang="go" loc="pkg/pkg.go:5"/>"#,
                concat!(
                    r#"<symbol name="Tail" qn="pkg.Tail" kind="function" lang="go" loc="pkg/pkg.go:7" "#,
                    r#"exported="true"/>"#,
                ),
                &unsearched_names(3),
                "</unused>",
            ]),
        ]
    );
}

#[test]
fn find_unused_marks_a_name_that_stands_outside_its_definition_or_that_a_macro_builds() {
    let tree = tree(&[
        (
            "a.py",
            "def busy():\n    # busy\n    return \"busy\"\n\n\ndef alone():\n    return \"alone\"\n\n\n\
             def cmd_start():\n    return globals()[\"cmd_\" + WORD(start)]\n",
        ),
        (
            "c.c",
            "#define SHOW(name) name##_show\nstatic int speed_show(void) { return 1; }\n\
             static int rtc_speed_store(void) { return 2; }\nstatic int depth_show(void) { return 3; }\n\
             int main(void) { return SHOW(speed)() + half(depth); }\n",
        ),
        (
            "notes.md",
            "It is busy, and neither standalone nor one of the alones.\n",
        ),
    ]);
    let grep_index = tempfile::tempdir().expect("a directory for the index");
    let mut client = Client::grep_indexed_in(grep_index.path());
    client.index(tree.path());

    assert_eq!(
        client.answer("find_unused", &json!({})),
        lines(&[
            r#"<unused total="6" exported="3" live="0">"#,
            r#"<unjudged entry="1"/>"#,
            concat!(
                r#"<symbol name="busy" qn="a.busy" kind="function" lang="python" loc="a.py:1-3" "#,
                r#"exported="true" name_used_elsewhere="true"/>"#,
            ),
            concat!(
                r#"<symbol name="alone" qn="a.alone" kind="function" lang="python" loc="a.py:6-7" "#,
                r#"exported="true"/>"#,
            ),
            concat!(
                r#"<symbol name="cmd_start" qn="a.cmd_start" kind="function" lang="python" loc="a.py:10-11" "#,
                r#"exported="true"/>"#,
            ),
            r#"<symbol name="speed_show" kind="function" lang="cpp" loc="c.c:2" name_used_elsewhere="true"/>"#,
            r#"<symbol name="rtc_speed_store" kind="function" lang="cpp" loc="c.c:3" name_used_elsewhere="true"/>"#,
            r#"<symbol name="depth_show" kind="function" lang="cpp" loc="c.c:4"/>"#,
            "</unused>",
        ])
    );
}

#[test]
fn find_unused_marks_a_name_that_holds_punctuation_only_where_the_tree_writes_it_so() {
    let tree = tree(&[
        (
            "a.rb",
            "def open?\n  true\nend\n\ndef ready?\n  true\nend\n\ndef level=(value)\n  @value = value\nend\n\n\
             def depth=(value)\n  @value = value\nend\n\ndef stop!\n  true\nend\n\ndef ==(other)\n  true\nend\n\n\
             def <=(other)\n  true\nend\n",
        ),
        ("b.kt", "fun `rate=`() {}\n"),
        (
            "view.erb",
            "It is ready to stop.\n<% tank.level = tank.rate if door.open? || door == gate %>\n",
        ),
    ]);
    let grep_index = tempfile::tempdir().expect("a directory for the index");
    let mut client = Client::grep_indexed_in(grep_index.path());
    client.index(tree.path());

    assert_eq!(
        client.answer("find_unused", &json!({})),
        lines(&[
            r#"<unused total="8" exported="8" live="0">"#,
            concat!(
                r#"<symbol name="open?" kind="function" lang="ruby" loc="a.rb:1-3" "#,
                r#"exported="true" name_used_elsewhere="true"/>"#,
            ),
            r#"<symbol name="ready?" kind="function" lang="ruby" loc="a.rb:5-7" exported="true"/>"#,
            concat!(
                r#"<symbol name="level=" kind="function" lang="ruby" loc="a.rb:9-11" "#,
                r#"exported="true" name_used_elsewhere="true"/>"#,
            ),
            r#"<symbol name="depth=" kind="function" lang="ruby" loc="a.rb:13-15" exported="true"/>"#,
            r#"<symbol name="stop!" kind="function" lang="ruby" loc="a.rb:17-19" exported="true"/>"#,
            concat!(
                r#"<symbol name="==" kind="function" lang="ruby" loc="a.rb:21-23" "#,
                r#"exported="true" name_used_elsewhere="true"/>"#,
            ),
            r#"<symbol name="<=" kind="function" lang="ruby" loc="a.rb:25-27" exported="true"/>"#,
            r#"<symbol name="rate=" kind="function" lang="jvm" loc="b.kt:1" exported="true"/>"#,
            "</unused>",
        ])
    );
}

#[test]
fn find_unused_counts_the_records_whose_names_it_did_not_search_the_tree_for() {
    let functions = (0..102).fold(String::from("package p\n"), |mut source, at| {
        writeln!(source, "\nfunc f{at:03}() {{}}").expect("a string takes the text");
        source
    });
    let tree = tree(&[
        ("go.mod", "module example.com/p\n\ngo 1.22\n"),
        ("notes.md", "f099 and f101\n"),
        ("p.go", &functions),
    ]);
    let grep_index = tempfile::tempdir().expect("a directory for the index");
    let mut client = Client::grep_indexed_in(grep_index.path());
    client.index(tree.path());

    let answer = client.answer("find_unused", &json!({"limit": 200}));

    let marked: Vec<&str> = (answer.lines())
        .filter(|line| line.contains(r#"name_used_elsewhere="true""#))
        .collect();
    assert_eq!(
        marked,
        [concat!(
            r#"<symbol name="f099" qn="p.f099" kind="function" lang="go" loc="p.go:201" "#,
            r#"name_used_elsewhere="true"/>"#,
        )]
    );
    assert!(answer.contains(&unsearched_names(2)), "{answer}");
}

#[test]
fn find_unused_that_judged_everything_and_found_it_reached_points_at_no_exclusion() {
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "pkg/a.go",
            "package pkg\n\nfunc A() {\n\tb()\n}\n\nfunc b() {}\n",
        ),
        ("pkg/c.go", "package pkg\n\nfunc C() {\n\tA()\n}\n"),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_unused", &json!({"path_prefix": "pkg/a.go"}));

    assert_eq!(
        answer,
        concat!(
            r#"<unused path_prefix="pkg/a.go" total="0" live="2">no unused definition - every definition was "#,
            "judged, and a call or a use reaches each</unused>",
        )
    );
}

#[test]
fn find_unused_judges_go_fields_by_their_uses_and_counts_those_a_struct_tag_hands_to_reflection() {
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "main.go",
            "package main\n\ntype Seed struct {\n\tName string\n\tCount int `json:\"count\"`\n\t\
             Skipped int `json:\"-\"`\n\tSpare int\n}\n\nfunc main() {\n\ts := Seed{Name: \"a\"}\n\t_ = s.Name\n}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    assert_eq!(
        client.answer("find_unused", &json!({})),
        lines(&[
            r#"<unused total="2" exported="2" live="2">"#,
            r#"<unjudged entry="1" reflected="1"/>"#,
            concat!(
                r#"<symbol name="Skipped" qn="main.Seed.Skipped" kind="field" lang="go" loc="main.go:6" "#,
                r#"exported="true"/>"#,
            ),
            concat!(
                r#"<symbol name="Spare" qn="main.Seed.Spare" kind="field" lang="go" loc="main.go:7" "#,
                r#"exported="true"/>"#,
            ),
            &unsearched_names(2),
            "</unused>",
        ])
    );
}

#[test]
fn find_unused_counts_a_go_field_that_only_a_decoder_writes_as_reflected() {
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "live/live.go",
            "package live\n\nimport \"encoding/json\"\n\ntype Info struct {\n\tIssued string\n\tToken  string\n}\n\n\
             func Parse(data []byte) string {\n\tvar info Info\n\t_ = json.Unmarshal(data, &info)\n\t\
             return info.Token\n}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    assert_eq!(
        client.answer("find_unused", &json!({})),
        lines(&[
            r#"<unused total="1" exported="1" live="2">"#,
            r#"<unjudged unobservable="1" reflected="1"/>"#,
            concat!(
                r#"<symbol name="Parse" qn="live.Parse" kind="function" lang="go" loc="live/live.go:10-14" "#,
                r#"exported="true"/>"#,
            ),
            &unsearched_names(1),
            "</unused>",
        ])
    );
}

#[test]
fn find_unused_lists_a_go_field_a_marshal_call_meets_only_through_a_func_type() {
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "b/a.go",
            "package b\n\nimport \"encoding/json\"\n\ntype S struct {\n\tName string\n}\n\n\
             type H func() S\n\nfunc run(h H) ([]byte, error) { return json.Marshal(h) }\n",
        ),
        (
            "b/c.go",
            "package b\n\ntype C struct {\n\tTag string\n}\n\ntype K func() C\n",
        ),
        (
            "b/d.go",
            "package b\n\nimport \"encoding/json\"\n\ntype D struct {\n\tKept string\n}\n\n\
             func show(d D) ([]byte, error) { return json.Marshal(d) }\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    assert_eq!(
        client.answer("find_unused", &json!({})),
        lines(&[
            r#"<unused total="5" exported="3" live="4">"#,
            r#"<unjudged reflected="1"/>"#,
            r#"<symbol name="Name" qn="b.S.Name" kind="field" lang="go" loc="b/a.go:6" exported="true"/>"#,
            r#"<symbol name="run" qn="b.run" kind="function" lang="go" loc="b/a.go:11"/>"#,
            r#"<symbol name="Tag" qn="b.C.Tag" kind="field" lang="go" loc="b/c.go:4" exported="true"/>"#,
            r#"<symbol name="K" qn="b.K" kind="defined-type" lang="go" loc="b/c.go:7" exported="true"/>"#,
            r#"<symbol name="show" qn="b.show" kind="function" lang="go" loc="b/d.go:9"/>"#,
            &unsearched_names(5),
            "</unused>",
        ])
    );
}

#[test]
fn find_unused_lists_a_go_field_a_marshal_call_meets_only_through_a_channel() {
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "b/a.go",
            "package b\n\nimport \"encoding/json\"\n\ntype S struct {\n\tName string\n}\n\n\
             func run(h chan S) ([]byte, error) { return json.Marshal(h) }\n",
        ),
        (
            "b/c.go",
            "package b\n\ntype C struct {\n\tTag string\n}\n\nvar Keep chan C\n",
        ),
        (
            "b/d.go",
            "package b\n\nimport \"encoding/json\"\n\ntype D struct {\n\tKept string\n}\n\n\
             func show(d []D) ([]byte, error) { return json.Marshal(d) }\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    assert_eq!(
        client.answer("find_unused", &json!({})),
        lines(&[
            r#"<unused total="5" exported="3" live="3">"#,
            r#"<unjudged reflected="1"/>"#,
            r#"<symbol name="Name" qn="b.S.Name" kind="field" lang="go" loc="b/a.go:6" exported="true"/>"#,
            r#"<symbol name="run" qn="b.run" kind="function" lang="go" loc="b/a.go:9"/>"#,
            r#"<symbol name="Tag" qn="b.C.Tag" kind="field" lang="go" loc="b/c.go:4" exported="true"/>"#,
            r#"<symbol name="Keep" qn="b.Keep" kind="variable" lang="go" loc="b/c.go:7" exported="true"/>"#,
            r#"<symbol name="show" qn="b.show" kind="function" lang="go" loc="b/d.go:9"/>"#,
            &unsearched_names(5),
            "</unused>",
        ])
    );
}

#[test]
fn a_go_range_over_a_channel_reads_its_value_as_the_element() {
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "b/a.go",
            "package b\n\nimport \"encoding/json\"\n\ntype S struct {\n\tName string\n}\n\n\
             func (s S) Run() {}\n\n\
             func run(h chan S) {\n\tfor v := range h {\n\t\t_, _ = json.Marshal(v)\n\t\tv.Run()\n\t}\n}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    assert_eq!(
        client.answer("find_unused", &json!({})),
        lines(&[
            r#"<unused total="1" live="2">"#,
            r#"<unjudged reflected="1"/>"#,
            r#"<symbol name="run" qn="b.run" kind="function" lang="go" loc="b/a.go:11-16"/>"#,
            &unsearched_names(1),
            "</unused>",
        ])
    );
    let callers = client.answer("find_callers", &json!({"name": "b.S.Run"}));
    assert!(callers.contains(r#"qn="b.run""#), "{callers}");
}

#[test]
fn find_unused_counts_the_exports_a_go_plugin_s_host_looks_up_by_name_as_reflected() {
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "lib/adder/adder.go",
            "package main\n\nvar Selector = 1\n\nfunc Add(a, b int) int {\n\treturn a + b\n}\n\nfunc spare() {}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    assert_eq!(
        client.answer("find_unused", &json!({})),
        lines(&[
            r#"<unused total="1" live="0">"#,
            r#"<unjudged reflected="2"/>"#,
            r#"<symbol name="spare" qn="main.spare" kind="function" lang="go" loc="lib/adder/adder.go:9"/>"#,
            &unsearched_names(1),
            "</unused>",
        ])
    );
}

#[test]
fn index_stats_counts_how_the_calls_bind_when_asked_for_coverage() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module example.com/lib\n\ngo 1.22\n"),
        (
            "run.go",
            "package lib\n\nimport \"fmt\"\n\nfunc Run() {\n\tfmt.Println(\"x\")\n\thelper()\n\tmissing()\n}\n",
        ),
        ("helper.go", "package lib\n\nfunc helper() {}\n"),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let root = tree.path();
    let index = r#"<index root="<root>" files="3" gitignore="in-tree" watch="following" symbols="2" calls="3">"#;
    let language = r#"<language name="go" files="2" symbols="2" calls="3" uses="0" includes="0"/>"#;
    assert_eq!(
        [
            rooted(&client.answer("index_stats", &json!({})), root),
            rooted(
                &client.answer("index_stats", &json!({"coverage": true})),
                root
            ),
        ],
        [
            lines(&[index, language, "</index>"]),
            lines(&[
                index,
                language,
                concat!(
                    r#"<coverage lang="go" sites="3" bound="1" likely="1" edges="1" external_import="1" "#,
                    r#"undefined="1"/>"#,
                ),
                "</index>",
            ]),
        ]
    );
}

#[test]
fn coverage_counts_a_call_through_a_type_over_an_import_as_external() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module example.com/b\n\ngo 1.22\n"),
        (
            "b.go",
            "package b\n\nimport \"net/http\"\n\ntype H http.Handler\n\n\
             func viaDefinedExternal(h H) {\n\th.ServeHTTP(nil, nil)\n}\n",
        ),
        (
            "held.go",
            "package b\n\ntype S struct{}\n\nfunc (S) M() {}\n\ntype T S\n\n\
             func viaDefinedHeld(t T) {\n\tt.M()\n}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("index_stats", &json!({"coverage": true}));

    assert!(
        answer.contains(
            r#"<coverage lang="go" sites="2" bound="0" edges="0" external_import="1" not_admitted="1" "#
        ),
        "the imported type's member lies outside the graph, and the held type refuses its own: {answer}"
    );
}

#[test]
fn coverage_counts_a_read_past_its_bound_under_a_reason_of_its_own() {
    let tree = tree(&[
        ("go.mod", "module example.com/x\n\ngo 1.26\n"),
        (
            "x.go",
            "package x\n\nvar a = b\nvar b = a\n\nfunc run() {\n\ta.Set()\n}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("index_stats", &json!({"coverage": true}));

    assert!(
        answer.contains(r#"<coverage lang="go" sites="1" bound="0" edges="0" past_bound="1"/>"#),
        "the graph stopped reading, which says nothing of what the call reaches: {answer}"
    );
}

fn go_coverage(source: &str) -> String {
    let tree = tree(&[
        ("go.mod", "module example.com/a\n\ngo 1.26\n"),
        ("a.go", source),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());
    client.answer("index_stats", &json!({"coverage": true}))
}

#[test]
fn coverage_counts_a_read_that_closes_a_cycle_of_aliases_as_a_stopped_read() {
    for source in [
        "package a\n\ntype A = B\ntype B = A\n\nfunc run(v A) { v.M() }\n",
        "package a\n\ntype A = A\n\nfunc run(v A) { v.M() }\n",
        "package a\n\ntype T = A\ntype A = B\ntype B = A\n\nfunc run(v T) { v.M() }\n",
        "package a\n\ntype A = B\ntype B = A\ntype S struct {\n\tA\n}\n\nfunc run(v S) { v.M() }\n",
        "package a\n\ntype A = B\ntype B = A\ntype T = A\ntype U = T\ntype S struct {\n\tA\n\tU\n}\n\n\
         func run(v S) { v.M() }\n",
        "package a\n\ntype A = B\ntype B = A\nfunc g() {}\ntype S struct {\n\tA\n\tg.x\n}\n\n\
         func run(v S) { v.M() }\n",
    ] {
        let answer = go_coverage(source);

        assert!(
            answer
                .contains(r#"<coverage lang="go" sites="1" bound="0" edges="0" past_bound="1"/>"#),
            "the cycle gives the read no type to judge the call by: {source}\n{answer}"
        );
    }
}

#[test]
fn coverage_keeps_a_cycle_a_defined_type_breaks_and_aliases_that_meet_as_not_admitted() {
    for source in [
        "package a\n\ntype Link = Node\ntype Node struct {\n\t*Link\n}\n\nfunc run(v Link) { v.M() }\n",
        "package a\n\ntype Top = Mid\ntype Mid = Base\ntype Side = Mid\ntype Base struct{}\n\
         type D struct {\n\tTop\n\tSide\n}\n\nfunc run(v D) { v.M() }\n",
    ] {
        let answer = go_coverage(source);

        assert!(
            answer.contains(r#"not_admitted="1" through_receiver="1""#)
                && !answer.contains("past_bound"),
            "the type holds no member of the name: {source}\n{answer}"
        );
    }
}

#[test]
fn coverage_counts_a_cycle_of_aliases_beside_an_import_as_external() {
    let answer = go_coverage(
        "package a\n\nimport \"net/http\"\n\ntype A = B\ntype B = A\n\
         type S struct {\n\tA\n\thttp.Client\n}\n\nfunc run(v S) { v.M() }\n",
    );

    assert!(
        answer.contains(r#"external_import="1""#) && !answer.contains("past_bound"),
        "the import may give the member: {answer}"
    );
}

#[test]
fn a_selector_past_a_cycle_of_aliases_binds_no_namesake() {
    let answer = go_coverage(
        "package a\n\ntype A = B\ntype B = A\ntype U struct{}\n\nfunc (U) M() {}\n\n\
         func run(v A) { v.f.M() }\n",
    );

    assert!(
        answer.contains(r#"<coverage lang="go" sites="1" bound="0" edges="0" past_bound="1"/>"#),
        "a selector the cycle stops is left to no tier that reads no type: {answer}"
    );
}

#[test]
fn find_callees_binds_a_call_through_a_field_embedded_beside_an_import() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module example.com/b\n\ngo 1.22\n"),
        (
            "b.go",
            "package b\n\nimport \"net/http\"\n\ntype Base struct{}\n\nfunc (Base) M() {}\n\n\
             type Outer struct {\n\thttp.Client\n\tBase\n}\n\n\
             type Plain struct {\n\tBase\n}\n\n\
             func run(o Outer) { o.Base.M() }\n\nfunc ctl(p Plain) { p.Base.M() }\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    for caller in ["run", "ctl"] {
        let answer = client.answer("find_callees", &json!({"name": caller}));

        assert!(
            answer.contains(r#"total="1""#) && answer.contains("b.Base.M"),
            "{caller} binds the embedded field's method: {answer}"
        );
    }
}

#[test]
fn find_callees_takes_no_member_from_an_interface_a_file_asserts() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module example.com/a\n\ngo 1.22\n"),
        (
            "a.go",
            "package a\n\ntype I interface{ M() }\n\ntype Deep struct{}\n\nfunc (Deep) M() {}\n\n\
             type Mid struct{ Deep }\n\ntype T struct{ Mid }\n\nvar _ I = (*T)(nil)\n\n\
             func run(t T) { t.M() }\n\ntype U struct{ Mid }\n\nfunc ctl(u U) { u.M() }\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    for caller in ["run", "ctl"] {
        let answer = client.answer("find_callees", &json!({"name": caller}));

        assert!(
            answer.contains(r#"total="1""#) && answer.contains("a.Deep.M"),
            "{caller} binds the method Go selects: {answer}"
        );
    }
}

#[test]
fn a_selector_reads_no_embedded_field_from_an_interface_a_file_asserts() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module m\n\ngo 1.22\n"),
        ("base/b.go", "package base\n\ntype Named interface{ M() }\n"),
        (
            "a/a.go",
            "package a\n\nimport \"m/base\"\n\n\
             type Mid struct{ Named string }\n\ntype T struct{ Mid }\n\n\
             func (T) M() {}\n\nvar _ base.Named = T{}\n\n\
             func read(t T) string { return t.Named }\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let field = client.answer("find_references", &json!({"name": "a.Mid.Named"}));
    let interface = client.answer("find_references", &json!({"name": "base.Named"}));

    assert!(
        field.contains("a.read"),
        "the promoted field answers the read: {field}"
    );
    assert!(
        !interface.contains("a.read"),
        "an assertion names no field: {interface}"
    );
}

#[test]
fn coverage_reads_no_import_from_an_interface_a_file_asserts() {
    let answer = go_coverage(
        "package a\n\nimport \"io\"\n\ntype T struct{}\n\nvar _ io.Closer = T{}\n\n\
         func run(v T) { v.Close() }\n",
    );

    assert!(
        !answer.contains("external_import"),
        "an assertion embeds no imported type: {answer}"
    );
}

#[test]
fn find_implementations_keeps_a_type_asserted_where_it_is_declared_beside_a_namesake() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module m\n\ngo 1.22\n"),
        (
            "a/a.go",
            "package a\n\ntype I interface{ M() }\n\ntype T struct{}\n\nfunc (T) M() {}\n",
        ),
        (
            "a/a_test.go",
            "package a_test\n\nimport \"m/a\"\n\ntype T struct{}\n\nfunc (T) M() {}\n\nvar _ a.I = T{}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_implementations", &json!({"name": "a.I"}));

    assert!(
        answer.contains("a/a_test.go") && !answer.contains("a/a.go\""),
        "the asserting file's own type implements the interface: {answer}"
    );
}

#[test]
fn find_implementations_of_a_trait_outside_the_graph_lists_the_types_whose_parents_name_it() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("Cargo.toml", "[package]\nname = \"app\"\n"),
        ("src/lib.rs", "mod show;\nmod held;\n"),
        (
            "src/show.rs",
            "use std::fmt;\n\npub struct Module;\n\nimpl fmt::Display for Module {\n    fn fmt(&self, f: &mut \
             fmt::Formatter<'_>) -> fmt::Result { Ok(()) }\n}\n\npub struct Path;\n\nimpl std::fmt::Display for \
             Path {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { Ok(()) }\n}\n",
        ),
        (
            "src/held.rs",
            "pub trait Shown {}\n\npub struct Plain;\n\nimpl Shown for Plain {}\n\npub fn Write() {}\n\npub struct \
             Sink;\n\nimpl std::io::Write for Sink {\n    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { \
             Ok(b.len()) }\n    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }\n}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let bare = client.answer("find_implementations", &json!({"name": "Display"}));
    let path = client.answer(
        "find_implementations",
        &json!({"name": "std::fmt::Display"}),
    );
    let narrowed = client.answer(
        "find_implementations",
        &json!({"name": "Display", "path_prefix": "src/"}),
    );
    let on_a_line = client.answer(
        "find_implementations",
        &json!({"name": "Display", "line": 3}),
    );
    let unwritten = client.answer("find_implementations", &json!({"name": "Debug"}));
    let a_function = client.answer("find_implementations", &json!({"name": "Write"}));

    assert!(
        bare.contains("outside_graph=\"true\"")
            && bare.contains("total=\"2\"")
            && bare.contains("name=\"Module\"")
            && bare.contains("name=\"Path\""),
        "the types whose impls name Display: {bare}"
    );
    assert!(
        path.contains("outside_graph=\"true\"")
            && path.contains("total=\"1\"")
            && path.contains("name=\"Path\""),
        "only the impl that writes the whole path: {path}"
    );
    assert!(
        !narrowed.contains("outside_graph")
            && !on_a_line.contains("outside_graph")
            && !unwritten.contains("outside_graph"),
        "a path prefix and a line look among definitions, and no parent writes Debug: {narrowed} {on_a_line} \
         {unwritten}"
    );
    assert!(
        a_function.contains("outside_graph=\"true\"") && a_function.contains("name=\"Sink\""),
        "a name the tree holds only as a function still lists the parent's implementors: {a_function}"
    );
}

#[test]
fn find_implementations_of_an_interface_outside_the_graph_lists_the_type_an_assertion_names() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module m\n\ngo 1.22\n"),
        (
            "a/a.go",
            "package a\n\nimport \"io\"\n\ntype R struct{}\n\nfunc (R) Read(p []byte) (int, error) { return 0, nil \
             }\n\nvar _ io.Reader = R{}\n\ntype Reader struct{}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_implementations", &json!({"name": "io.Reader"}));

    assert!(
        answer.contains("outside_graph=\"true\" namesakes=\"1\"")
            && answer.contains("name=\"R\" qn=\"a.R\"")
            && !answer.contains("name=\"Reader\""),
        "the type the assertion names, beside the package's own Reader: {answer}"
    );
}

/// The answer to `find_implementations` of `Tr` over a crate whose `src/tr.rs` declares the trait, `src/t.rs` the types
/// `T` and `E`, `src/other.rs` a namesake `T` and `src/alias.rs` an associated type `Assoc`, with `implementing` as
/// `src/i.rs` and `src/nested.rs` re-exporting what `src/nested/inner.rs` declares and holding an inline module.
fn implementors_of_a_trait_a_third_file_implements(implementing: &str) -> String {
    implementors_over_a_third_file(implementing, &json!({"name": "Tr"}))
}

fn implementors_over_a_third_file(implementing: &str, arguments: &Value) -> String {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("Cargo.toml", "[package]\nname = \"app\"\n"),
        (
            "src/lib.rs",
            "mod alias;\nmod i;\nmod nested;\nmod other;\nmod t;\nmod tr;\n",
        ),
        ("src/tr.rs", "pub trait Tr {\n    fn start(&self) {}\n}\n"),
        ("src/t.rs", "pub struct T;\npub enum E {}\n"),
        ("src/other.rs", "pub struct T;\npub struct Vec;\n"),
        (
            "src/alias.rs",
            "pub struct Holder;\n\npub trait Has {\n    type Assoc;\n}\n\nimpl Has for Holder {\n    \
             type Assoc = u8;\n}\n",
        ),
        (
            "src/nested.rs",
            "mod inner;\npub use inner::{Below, Deep};\n\npub mod inline {\n    pub struct Held;\n}\n",
        ),
        (
            "src/nested/inner.rs",
            "pub struct Below;\npub enum Deep {}\n",
        ),
        ("src/i.rs", implementing),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    client.answer("find_implementations", arguments)
}

#[test]
fn find_implementations_lists_a_rust_impl_in_a_file_that_does_not_declare_its_type() {
    for (implementing, (name, file)) in [
        (
            "use crate::t::T;\nuse crate::tr::Tr;\n\nimpl Tr for T {}\n",
            ("T", "src/t.rs"),
        ),
        (
            "use crate::t::T as Renamed;\nuse crate::tr::Tr;\n\nimpl Tr for &Renamed {}\n",
            ("T", "src/t.rs"),
        ),
        ("impl crate::tr::Tr for crate::t::E {}\n", ("E", "src/t.rs")),
        (
            "use crate::t::*;\nuse crate::tr::*;\n\nimpl Tr for T {}\n",
            ("T", "src/t.rs"),
        ),
        (
            "use crate::other::T;\nuse crate::tr::Tr;\n\nimpl Tr for T {}\n",
            ("T", "src/other.rs"),
        ),
        (
            "mod inside {\n    use crate::t::T;\n    use crate::tr::Tr;\n\n    impl Tr for T {}\n}\n",
            ("T", "src/t.rs"),
        ),
        (
            "use crate::nested::Below;\nuse crate::tr::Tr;\n\nimpl Tr for Below {}\n",
            ("Below", "src/nested/inner.rs"),
        ),
        (
            "use crate::nested::Deep;\nuse crate::tr::Tr;\n\nimpl Tr for Deep {}\n",
            ("Deep", "src/nested/inner.rs"),
        ),
        (
            "use crate::nested::inline::Held;\nuse crate::tr::Tr;\n\nimpl Tr for Held {}\n",
            ("Held", "src/nested.rs"),
        ),
    ] {
        let answer = implementors_of_a_trait_a_third_file_implements(implementing);
        let (named, located) = (format!("name=\"{name}\""), format!("loc=\"{file}:"));

        assert!(
            answer.contains("total=\"1\"") && answer.contains(&named) && answer.contains(&located),
            "{implementing} implements the trait for {name} of {file}: {answer}"
        );
    }
}

#[test]
fn find_implementations_names_a_rust_impl_in_another_file_for_a_type_outside_the_graph() {
    for (implementing, outside) in [
        (
            "use crate::tr::Tr;

impl Tr for u32 {}
",
            "src/i.rs:3",
        ),
        (
            "impl crate::tr::Tr for String {}
",
            "src/i.rs:1",
        ),
        (
            "use std::collections::HashMap;
use crate::tr::Tr;

impl<K, V> Tr for HashMap<K, V> {}
",
            "src/i.rs:4",
        ),
    ] {
        let answer = implementors_of_a_trait_a_third_file_implements(implementing);
        let note = format!(
            "a type outside the graph that an impl gives it is not listed: the impl at {outside}<"
        );

        assert!(
            answer.contains("total=\"0\"") && answer.contains(&note),
            "{implementing} implements the trait for a type outside the graph: {answer}"
        );
    }
    let own = implementors_of_a_trait_a_third_file_implements(
        "use crate::other::Vec;
use crate::tr::Tr;

impl Tr for Vec {}
",
    );

    assert!(
        own.contains(r#"name="Vec" lang="rust" loc="src/other.rs:2""#)
            && !own.contains("outside the graph"),
        "{own}"
    );
}

#[test]
fn find_implementations_of_a_rust_trait_a_blanket_impl_gives_names_where_the_impl_is() {
    let answers = answers_over(
        &[
            ("Cargo.toml", "[package]\nname = \"app\"\n"),
            (
                "src/lib.rs",
                "use std::fmt::Display;\n\npub trait Tr {}\n\nimpl<T: Display> Tr for T {}\n\n\
                 pub trait Both {}\n\npub struct Listed;\n\nimpl Both for Listed {}\n\n\
                 impl<T: Tr> Both for &T {}\n\nimpl<T: Tr + ?Sized> Both for Box<T> {}\n\n\
                 pub trait Named {}\n\npub struct Plain;\n\nimpl Named for Plain {}\n\n\
                 impl<T: Named> Named for [T] {}\n",
            ),
        ],
        &[
            ("find_implementations", json!({"name": "Tr"})),
            ("find_implementations", json!({"name": "Both"})),
            ("find_implementations", json!({"name": "Named"})),
        ],
    );

    assert_eq!(
        answers,
        [
            concat!(
                r#"<implementations of="Tr" total="0">the symbol is indexed but no type names it as a parent - a "#,
                "type that a blanket impl gives it is not listed: the blanket impl at src/lib.rs:5</implementations>",
            )
            .to_owned(),
            lines(&[
                r#"<implementations of="Both" total="1">"#,
                concat!(
                    "<note>a type that a blanket impl gives it is not listed: the blanket impls at src/lib.rs:13, ",
                    "src/lib.rs:15</note>",
                ),
                r#"<type name="Listed" lang="rust" loc="src/lib.rs:9"/>"#,
                "</implementations>",
            ]),
            lines(&[
                r#"<implementations of="Named" total="1">"#,
                "<note>a type outside the graph that an impl gives it is not listed: the impl at src/lib.rs:23</note>",
                r#"<type name="Plain" lang="rust" loc="src/lib.rs:19"/>"#,
                "</implementations>",
            ]),
        ]
    );
}

#[test]
fn find_implementations_of_a_rust_trait_implemented_for_a_type_outside_the_graph_names_where_the_impl_is()
 {
    let answers = answers_over(
        &[
            ("Cargo.toml", "[package]\nname = \"app\"\n"),
            (
                "src/lib.rs",
                "pub trait Tr {}\n\nimpl Tr for u32 {}\n\nimpl<T> Tr for Vec<T> {}\n\n\
                 pub trait Local {}\n\npub struct Held;\n\nimpl Local for Held {}\n\n\
                 impl Local for String {}\n",
            ),
        ],
        &[
            ("find_implementations", json!({"name": "Tr"})),
            ("find_implementations", json!({"name": "Local"})),
        ],
    );

    assert_eq!(
        answers,
        [
            concat!(
                r#"<implementations of="Tr" total="0">the symbol is indexed but no type names it as a parent - a "#,
                "type outside the graph that an impl gives it is not listed: the impls at src/lib.rs:3, ",
                "src/lib.rs:5</implementations>",
            )
            .to_owned(),
            lines(&[
                r#"<implementations of="Local" total="1">"#,
                concat!(
                    "<note>a type outside the graph that an impl gives it is not listed: the impl at ",
                    "src/lib.rs:13</note>",
                ),
                r#"<type name="Held" lang="rust" loc="src/lib.rs:9"/>"#,
                "</implementations>",
            ]),
        ]
    );
}

#[test]
fn find_implementations_names_a_rust_blanket_impl_in_another_file_and_not_one_of_a_namesake() {
    let elsewhere = implementors_of_a_trait_a_third_file_implements(
        "use crate::tr::Tr;\nuse std::fmt::Display;\n\nimpl<T: Display> Tr for T {}\n",
    );
    let namesake = implementors_over_a_third_file(
        "pub trait Tr {}\n\nimpl<T> Tr for T {}\n",
        &json!({"name": "Tr", "path_prefix": "src/tr.rs"}),
    );

    assert!(
        elsewhere.contains("the blanket impl at src/i.rs:4"),
        "{elsewhere}"
    );
    assert!(!namesake.contains("blanket"), "{namesake}");
}

#[test]
fn find_implementations_names_only_the_blanket_impls_of_the_inline_module_whose_trait_is_asked() {
    let answers = answers_over(
        &[
            ("Cargo.toml", "[package]\nname = \"app\"\n"),
            (
                "src/lib.rs",
                "pub mod a {\n    pub trait Host {}\n\n    impl<T: Host> Host for &mut T {}\n}\n\n\
                 pub mod b {\n    pub trait Host {}\n\n    impl<T: Host> Host for &mut T {}\n}\n",
            ),
        ],
        &[
            ("find_implementations", json!({"name": "a::Host"})),
            ("find_implementations", json!({"name": "b::Host"})),
        ],
    );

    assert!(
        answers[0].contains("the blanket impl at src/lib.rs:4<")
            && !answers[0].contains("src/lib.rs:10"),
        "{}",
        answers[0]
    );
    assert!(
        answers[1].contains("the blanket impl at src/lib.rs:10<")
            && !answers[1].contains("src/lib.rs:4<"),
        "{}",
        answers[1]
    );
}

#[test]
fn find_implementations_lists_no_type_a_rust_impl_does_not_reach() {
    for implementing in [
        "use crate::tr::Tr;\n\nimpl Tr for u32 {}\n",
        "use crate::t::*;\nuse crate::tr::Tr;\n\nimpl<T> Tr for T {}\n",
        "use crate::tr::Tr;\n\nimpl<V> Tr for Vec<V> {}\n",
        "use outside::Held;\nuse crate::tr::Tr;\n\nimpl Tr for Held {}\n",
        "use crate::nested::Below;\n\nmod inside {\n    use crate::tr::Tr;\n\n    impl Tr for super::Below {}\n}\n",
        "use crate::tr::Tr;\n\nimpl Tr for std::path::T {}\n",
        "use crate::alias::Assoc;\nuse crate::tr::Tr;\n\nimpl Tr for Assoc {}\n",
        "use crate::t::T;\n\nimpl outside::Tr for T {}\n",
        "use crate::t::T;\n\nimpl Tr for T {}\n",
        "use crate::t::T;\n\nimpl crate::nested::inline::Tr for T {}\n",
        "use crate::tr::Tr;\n\npub struct Held;\n\nimpl Tr for crate::nested::inline::Held {}\n",
    ] {
        let answer = implementors_of_a_trait_a_third_file_implements(implementing);

        assert!(
            answer.contains("total=\"0\""),
            "{implementing} implements the trait for no type of the tree: {answer}"
        );
    }
}

#[test]
fn find_implementations_reads_a_trait_a_rust_file_declares_past_a_glob_that_holds_a_namesake() {
    let implementing = "use crate::tr::*;\n\npub trait Tr {}\n\nimpl Tr for crate::t::T {}\n";

    let globbed = implementors_over_a_third_file(
        implementing,
        &json!({"name": "Tr", "path_prefix": "src/tr.rs"}),
    );
    let declared = implementors_over_a_third_file(
        implementing,
        &json!({"name": "Tr", "path_prefix": "src/i.rs"}),
    );

    assert!(
        globbed.contains("total=\"0\"") && declared.contains("total=\"1\""),
        "the file's own item shadows the glob's: {globbed} {declared}"
    );
}

#[test]
fn find_implementations_lists_no_type_past_the_crates_a_rust_impl_is_built_with() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
        ("crates/app/Cargo.toml", "[package]\nname = \"app\"\n"),
        (
            "crates/app/src/lib.rs",
            "pub mod inline {\n    pub trait Tr {}\n}\n\npub trait Own {}\n\n\
             impl Own for crate::inline::Far {}\n",
        ),
        ("crates/far/Cargo.toml", "[package]\nname = \"far\"\n"),
        ("crates/far/src/lib.rs", "pub struct Far;\n"),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_implementations", &json!({"name": "Own"}));

    assert!(
        answer.contains("total=\"0\""),
        "the crate is not built with the one type of the name: {answer}"
    );
}

#[test]
fn find_unused_counts_a_method_of_an_interface_outside_the_graph_its_file_asserts_as_dispatched() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module m\n\ngo 1.22\n"),
        (
            "a.go",
            "package a\n\nimport \"example.com/lib\"\n\ntype handler struct{}\n\n\
             func (*handler) Serve() {}\n\n\
             var _ lib.Server = (*handler)(nil)\n\n\
             type other struct{}\n\nfunc (*other) stale() {}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_unused", &json!({}));

    assert!(
        !answer.contains("Serve") && answer.contains(r#"dispatched="1""#),
        "the assertion says what dispatches the method: {answer}"
    );
    assert!(
        answer.contains("stale"),
        "it says nothing of the file's other types: {answer}"
    );
}

#[test]
fn find_unused_counts_a_method_asserted_on_a_generic_interface_or_through_a_plain_conversion() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module a\n\ngo 1.24\n"),
        (
            "a.go",
            "package a\n\nimport (\n\t\"example.com/ext\"\n\t\"io\"\n)\n\n\
             type Y []int\n\nfunc (Y) Close() error { return nil }\n\n\
             var _ io.Closer = (Y)(nil)\n\n\
             type X struct{}\n\nfunc (*X) Get() int { return 0 }\n\n\
             var _ ext.I[int] = (*X)(nil)\n\n\
             type Z []int\n\nfunc (Z) Write(p []byte) (int, error) { return 0, nil }\n\n\
             var _ io.Writer = Z(nil)\n\n\
             type Ctl struct{}\n\nfunc (*Ctl) Read(p []byte) (int, error) { return 0, nil }\n\n\
             var _ io.Reader = (*Ctl)(nil)\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_unused", &json!({"languages": ["go"]}));

    assert!(
        answer.contains(r#"dispatched="4""#),
        "each assertion says what dispatches its method: {answer}"
    );
    for method in ["a.Y.Close", "a.X.Get", "a.Z.Write", "a.Ctl.Read"] {
        assert!(!answer.contains(method), "{method}: {answer}");
    }
}

#[test]
fn find_unused_counts_the_method_each_value_of_a_blank_spec_asserts() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module a\n\ngo 1.24\n"),
        (
            "a.go",
            "package a\n\nimport \"example.com/ext\"\n\n\
             type A struct{}\n\nfunc (A) Put() {}\n\n\
             type B struct{}\n\nfunc (B) Take() {}\n\n\
             var _, _ ext.Pair = A{}, B{}\n\n\
             type C struct{}\n\nfunc (C) Hold() {}\n\n\
             type D struct{}\n\nfunc (D) Keep() {}\n\n\
             var kept, _ ext.Named = C{}, D{}\n\n\
             type E struct{}\n\nfunc (E) Plain() {}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_unused", &json!({"languages": ["go"]}));

    for asserted in ["a.A.Put", "a.B.Take", "a.D.Keep"] {
        assert!(!answer.contains(asserted), "{asserted}: {answer}");
    }
    for unread in ["a.C.Hold", "a.E.Plain"] {
        assert!(
            answer.contains(unread),
            "{unread}: a value given to a named variable asserts nothing: {answer}"
        );
    }
}

const GO_HANDLER: &str = "package a\n\nimport \"example.com/lib\"\n\ntype handler struct{}\n\n\
     func (*handler) Serve() {}\n";

#[test]
fn find_unused_counts_a_method_another_file_of_its_package_asserts_as_dispatched() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module m\n\ngo 1.22\n"),
        ("a/a.go", GO_HANDLER),
        (
            "a/b.go",
            "package a\n\nimport \"example.com/lib\"\n\nvar _ lib.Server = (*handler)(nil)\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_unused", &json!({}));

    assert!(
        !answer.contains("Serve") && answer.contains(r#"dispatched="1""#),
        "a package's files say the same thing: {answer}"
    );
}

#[test]
fn find_unused_lists_a_method_whose_namesake_type_in_another_package_is_asserted() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module m\n\ngo 1.22\n"),
        ("a/a.go", GO_HANDLER),
        (
            "b/b.go",
            "package b\n\nimport \"example.com/lib\"\n\ntype handler struct{}\n\n\
             func (*handler) Serve() {}\n\n\
             var _ lib.Server = (*handler)(nil)\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_unused", &json!({}));

    assert!(
        answer.contains(r#"loc="a/a.go:7""#) && answer.contains(r#"dispatched="1""#),
        "only b's method is the one its package asserts: {answer}"
    );
}

#[test]
fn find_unused_lists_a_method_whose_namesake_an_external_test_package_asserts() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module m\n\ngo 1.22\n"),
        ("a/a.go", GO_HANDLER),
        (
            "a/a_test.go",
            "package a_test\n\nimport \"example.com/lib\"\n\ntype handler struct{}\n\n\
             func (*handler) Serve() {}\n\n\
             var _ lib.Server = (*handler)(nil)\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_unused", &json!({}));

    assert!(
        answer.contains(r#"loc="a/a.go:7""#),
        "the external test package's handler is its own: {answer}"
    );
}

#[test]
fn find_unused_lists_a_method_no_interface_declares_whatever_its_type_is_named() {
    for name in ["Storage", "Store"] {
        let tree = tree(&[
            (".git/HEAD", "ref: refs/heads/main\n"),
            ("go.mod", "module x\n\ngo 1.22\n"),
            (
                "storage/s.go",
                "package storage\n\ntype Storage interface{ Read() }\n",
            ),
            (
                "impl/i.go",
                &format!(
                    "package impl\n\nimport \"x/storage\"\n\ntype {name} struct{{}}\n\n\
                     func (*{name}) Read()  {{}}\nfunc (*{name}) Extra() {{}}\n\n\
                     var _ storage.Storage = (*{name})(nil)\n"
                ),
            ),
            (
                "other/o.go",
                "package other\n\ntype Other struct{}\n\nfunc (*Other) Extra() {}\n",
            ),
        ]);
        let mut client = Client::start(&[]);
        client.index(tree.path());

        let answer = client.answer("find_unused", &json!({}));

        assert!(
            answer.contains(&format!(r#"qn="impl.{name}.Extra""#)),
            "the interface the assertion names declares no Extra: {answer}"
        );
        assert!(
            !answer.contains(r#"loc="impl/i.go:7""#),
            "it declares Read: {answer}"
        );
        assert!(
            answer.contains(r#"qn="storage.Storage.Read""#),
            "a struct is no second interface that declares Read: {answer}"
        );
        assert!(
            answer.contains(r#"qn="other.Other.Extra""#),
            "a struct's method counts for no interface: {answer}"
        );
        assert!(answer.contains(r#"dispatched="1""#), "{answer}");
    }
}

#[test]
fn find_unused_counts_a_method_a_library_interface_declares_as_dispatched() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module m\n\ngo 1.22\n"),
        (
            "a/a.go",
            "package a\n\nimport \"sort\"\n\ntype L []int\n\n\
             func (l L) Len() int           { return len(l) }\n\
             func (l L) Less(i, j int) bool { return l[i] < l[j] }\n\
             func (l L) Swap(i, j int)      { l[i], l[j] = l[j], l[i] }\n\
             func (l L) Own()               {}\n\n\
             type E struct{ cause error }\n\n\
             func (e *E) Error() string { return \"e\" }\n\
             func (e *E) Unwrap() error { return e.cause }\n\n\
             type I interface{ Close() error }\n\n\
             func Run(l L) error {\n\tsort.Sort(l)\n\treturn &E{}\n}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_unused", &json!({}));

    assert!(answer.contains(r#"dispatched="5""#), "{answer}");
    assert!(
        answer.contains(r#"qn="a.L.Own""#),
        "no interface declares Own: {answer}"
    );
    assert!(
        answer.contains(r#"qn="a.I.Close""#),
        "a library interface runs what implements it, not another interface's declaration: {answer}"
    );
}

#[test]
fn find_unused_lists_a_method_whose_namesake_embeds_a_type_outside_the_graph() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module m\n\ngo 1.22\n"),
        (
            "a/a.go",
            "package a\n\nimport \"net/http\"\n\ntype T struct{ http.Server }\n\nfunc (*T) One() {}\n",
        ),
        (
            "b/b.go",
            "package b\n\ntype T struct{}\n\nfunc (*T) Two() {}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_unused", &json!({}));

    assert!(
        answer.contains(r#"qn="b.T.Two""#) && !answer.contains(r#"qn="a.T.One""#),
        "only a's T embeds what the graph does not hold: {answer}"
    );
}

#[test]
fn find_unused_lists_a_method_whose_namesake_embeds_a_type_that_declares_it() {
    let tree = tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module m\n\ngo 1.22\n"),
        (
            "a/a.go",
            "package a\n\ntype Base struct{}\n\nfunc (*Base) Run() {}\n\n\
             type T struct{ Base }\n\nfunc (*T) Run() {}\n",
        ),
        (
            "b/b.go",
            "package b\n\ntype Base struct{}\n\ntype T struct{ Base }\n\nfunc (*T) Run() {}\n",
        ),
    ]);
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_unused", &json!({}));

    assert!(
        answer.contains(r#"qn="b.T.Run""#) && !answer.contains(r#"qn="a.T.Run""#),
        "only a's Base declares Run: {answer}"
    );
}

#[test]
fn find_unused_reads_what_an_asserted_interface_may_hold_past_the_graph() {
    for declared in [
        "type I interface{ lib.Fetcher }",
        "type Inner interface{ lib.Fetcher }\n\ntype I interface{ Inner }",
        "type I = lib.Fetcher",
        "type I lib.Fetcher",
    ] {
        let tree = tree(&[
            (".git/HEAD", "ref: refs/heads/main\n"),
            ("go.mod", "module m\n\ngo 1.22\n"),
            (
                "a/a.go",
                &format!(
                    "package a\n\nimport \"example.com/lib\"\n\n{declared}\n\ntype T struct{{}}\n\n\
                     func (*T) Fetch() {{}}\n\nvar _ I = (*T)(nil)\n"
                ),
            ),
        ]);
        let mut client = Client::start(&[]);
        client.index(tree.path());

        let answer = client.answer("find_unused", &json!({}));

        assert!(
            !answer.contains("a.T.Fetch") && answer.contains(r#"dispatched="1""#),
            "{declared} may declare Fetch: {answer}"
        );
    }
}

fn embedded_field_named_like_a_promoted_member() -> tempfile::TempDir {
    tree(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("go.mod", "module m\n\ngo 1.22\n"),
        (
            "base/b.go",
            "package base\n\ntype Config struct {\n\tConfig string\n\tName   string\n}\n\n\
             type Run func() int\n\n\
             type Plain struct{}\n\nfunc (Plain) Run() int { return 0 }\n\n\
             type Named interface {\n\tNamed() string\n}\n",
        ),
        (
            "a/c.go",
            "package a\n\nimport \"m/base\"\n\n\
             type C struct {\n\tbase.Config\n}\n\n\
             type Both struct {\n\tbase.Run\n\tbase.Plain\n}\n\n\
             type Embedding interface {\n\tbase.Named\n}\n\n\
             func use(c *C) *base.Config { return &c.Config }\n\n\
             func set(c *C, v base.Config) { c.Config = v }\n\n\
             func read(c *C) string { return c.Name }\n\n\
             func run(b Both) int { return b.Run() }\n\n\
             func name(e Embedding) string { return e.Named() }\n",
        ),
    ])
}

#[test]
fn find_references_reads_an_embedded_field_over_a_promoted_field_of_its_name() {
    let tree = embedded_field_named_like_a_promoted_member();
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let promoted = client.answer("find_references", &json!({"name": "base.Config.Config"}));
    assert!(
        promoted.contains(r#"total="0""#) && !promoted.contains("<ref "),
        "the embedded field shadows the promoted one: {promoted}"
    );

    let control = client.answer("find_references", &json!({"name": "base.Config.Name"}));
    assert!(
        control.contains(r#"name="read""#),
        "a promoted field no embedded field shadows binds: {control}"
    );

    let named_type = client.answer("find_references", &json!({"name": "base.Config"}));
    for expected in [
        r#"name="use" qn="a.use" lines="18" role="consumer" site="read""#,
        r#"name="set" qn="a.set" lines="20" role="consumer" site="write""#,
    ] {
        assert!(
            named_type.contains(expected),
            "the type that names the field holds the use: {named_type}"
        );
    }
}

#[test]
fn find_callees_calls_no_type_through_an_embedded_field() {
    let tree = embedded_field_named_like_a_promoted_member();
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_callees", &json!({"name": "a.run"}));

    assert!(
        answer.contains(r#"total="0""#) && !answer.contains("<ref "),
        "the embedded func field shadows Plain.Run, and its type is no callee: {answer}"
    );
}

#[test]
fn find_callees_reads_no_field_of_an_interface_embedded_in_an_interface() {
    let tree = embedded_field_named_like_a_promoted_member();
    let mut client = Client::start(&[]);
    client.index(tree.path());

    let answer = client.answer("find_callees", &json!({"name": "a.name"}));

    assert!(
        answer.contains("base.Named.Named"),
        "an interface holds no fields, so its embedded interface's method answers: {answer}"
    );
}

#[test]
fn a_wrong_call_answers_a_tool_error() {
    let tree = go_module();
    let mut client = Client::start(&[]);
    client.index(tree.path());

    for (tool, arguments) in [
        ("read_definitions", json!({"names": []})),
        ("read_definitions", json!({"names": [""]})),
        ("find_callees", json!({"name": "main", "hops": 0})),
        (
            "impact_of_edit",
            json!({"file": "pkg/service.go", "start_line": 0}),
        ),
        (
            "impact_of_edit",
            json!({"file": "pkg/service.go", "start_line": 5, "end_line": 2}),
        ),
        (
            "impact_of_edit",
            json!({"file": "pkg/service.go", "start_line": 1, "end_line": 0}),
        ),
        ("find_symbols", json!({"query": "x", "languages": ["nut"]})),
        ("impact_of_change", json!({})),
        (
            "impact_of_change",
            json!({"regions": [{"file": "pkg/service.go", "start_line": 5, "end_line": 2}]}),
        ),
        (
            "impact_of_change",
            json!({"regions": [{"file": "pkg/service.go", "start_line": 1, "end_line": 0}]}),
        ),
        ("impact_of_change", json!({"diff": "not a diff"})),
        (
            "impact_of_change",
            json!({"diff": "+++ b/x\n@@ -1 +x @@\n"}),
        ),
    ] {
        assert!(client.call(tool, &arguments).is_error, "{tool} {arguments}");
    }
}

#[test]
fn a_call_path_lists_each_ends_passed_over_symbols_and_what_an_unselected_end_matches() {
    let answers = answers_over_copies(&[
        ("find_call_path", json!({"from": "One", "to": "util.Parse"})),
        (
            "find_call_path",
            json!({"from": "One", "to": "util.Parse", "to_path_prefix": "a/alpha/"}),
        ),
        (
            "find_call_path",
            json!({"from": "Store.Close", "to": "util.Parse"}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<call_path from="One" to="util.Parse" total="1">"#,
                concat!(
                    r#"<match lang="go" from="util.One" from_loc="a/util/util.go:5" to="util.Parse" "#,
                    r#"to_loc="a/util/util.go:3" hops="1" max_hops="8" "#,
                    r#"passed_over_to="1">"#,
                ),
                r#"<ref name="One" qn="util.One" loc="a/util/util.go:5" role="consumer" at="5"/>"#,
                concat!(
                    r#"<candidate name="Parse" qn="util.Parse" kind="function" loc="b/util/util.go:3" end="to" "#,
                    r#"callers="1"/>"#,
                ),
                "</match>",
                "</call_path>",
            ]),
            lines(&[
                r#"<call_path from="One" to="util.Parse" total="0">"#,
                "<to>",
                "no definition of this name is under to_path_prefix - 2 are elsewhere:",
                r#"<candidate name="Parse" qn="util.Parse" kind="function" loc="a/util/util.go:3" lang="go"/>"#,
                r#"<candidate name="Parse" qn="util.Parse" kind="function" loc="b/util/util.go:3" lang="go"/>"#,
                "</to>",
                "</call_path>",
            ]),
            lines(&[
                r#"<call_path from="Store.Close" to="util.Parse" total="0">"#,
                "<from>",
                concat!(
                    "2 definitions end with this name and it picks none of them - a longer name, or ",
                    "from_path_prefix with one's file and from_line with its line, picks one:",
                ),
                r#"<candidate name="Close" qn="alpha.Store.Close" kind="method" loc="a/alpha/store.go:9" lang="go"/>"#,
                r#"<candidate name="Close" qn="beta.Store.Close" kind="method" loc="b/beta/store.go:7" lang="go"/>"#,
                "</from>",
                "</call_path>",
            ]),
        ]
    );
}

/// The answers to `calls` over a tree of `files`.
fn answers_over(files: &[(&str, &str)], calls: &[(&str, Value)]) -> Vec<String> {
    let tree = tree(files);
    let mut client = Client::start(&[]);
    client.index(tree.path());
    calls
        .iter()
        .map(|(tool, arguments)| client.answer(tool, arguments))
        .collect()
}

/// The answers to `calls` over two copies of a package, and two packages whose types and methods share names.
fn answers_over_copies(calls: &[(&str, Value)]) -> Vec<String> {
    answers_over(
        &[
            ("go.mod", "module example.com/m\n\ngo 1.22\n"),
            (
                "a/util/util.go",
                "package util\n\nfunc Parse() {}\n\nfunc One() { Parse() }\n\nfunc Two() { Parse() }\n",
            ),
            (
                "b/util/util.go",
                "package util\n\nfunc Parse() {}\n\nfunc Three() { Parse() }\n",
            ),
            (
                "a/alpha/store.go",
                "package alpha\n\ntype Base interface{}\n\ntype Impl interface{ Base }\n\ntype Store struct{}\n\n\
             func (s *Store) Close() {}\n",
            ),
            (
                "b/beta/store.go",
                "package beta\n\ntype Base interface{}\n\ntype Store struct{}\n\nfunc (s *Store) Close() {}\n",
            ),
        ],
        calls,
    )
}

#[test]
fn a_name_several_symbols_share_lists_the_others_and_a_path_prefix_picks_one() {
    let answers = answers_over_copies(&[
        ("find_callers", json!({"name": "util.Parse", "hops": 1})),
        (
            "find_callers",
            json!({"name": "util.Parse", "hops": 1, "path_prefix": "b/"}),
        ),
        (
            "find_callers",
            json!({"name": "util.Parse", "path_prefix": "a/alpha/"}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callers of="util.Parse" total="1">"#,
                concat!(
                    r#"<match lang="go" of="Parse" qn="util.Parse" loc="a/util/util.go:3" total="2" "#,
                    r#"unexpanded="2" passed_over="1" consumers="2">"#,
                ),
                r#"<ref name="One" qn="util.One" loc="a/util/util.go:5" role="consumer" hops="1" at="5"/>"#,
                r#"<ref name="Two" qn="util.Two" loc="a/util/util.go:7" role="consumer" hops="1" at="7"/>"#,
                r#"<candidate name="Parse" qn="util.Parse" kind="function" loc="b/util/util.go:3" callers="1"/>"#,
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="util.Parse" total="1">"#,
                concat!(
                    r#"<match lang="go" of="Parse" qn="util.Parse" loc="b/util/util.go:3" total="1" "#,
                    r#"unexpanded="1" consumers="1">"#,
                ),
                concat!(
                    r#"<ref name="Three" qn="util.Three" loc="b/util/util.go:5" role="consumer" hops="1" "#,
                    r#"at="5"/>"#,
                ),
                "</match>",
                "</callers>",
            ]),
            lines(&[
                r#"<callers of="util.Parse" total="0">"#,
                "no definition of this name is under path_prefix - 2 are elsewhere:",
                r#"<candidate name="Parse" qn="util.Parse" kind="function" loc="a/util/util.go:3" lang="go"/>"#,
                r#"<candidate name="Parse" qn="util.Parse" kind="function" loc="b/util/util.go:3" lang="go"/>"#,
                "</callers>",
            ]),
        ]
    );
}

/// The answers to `calls` over one C++ file and one Rust file, each defining a name twice: `ns::f` overloads, of which
/// the first calls `a` and the second `b`, and two `S::m` methods.
fn answers_over_overloads(calls: &[(&str, Value)]) -> Vec<String> {
    answers_over(
        &[
            (
                "o.cpp",
                "void a() {}\nvoid b() {}\nnamespace ns {\nvoid f(int x) { a(); }\nvoid f(double x) { b(); }\n}\n\
                 namespace p {\nstruct S {\nvoid m() {}\n};\n}\nnamespace q {\nstruct S {\nvoid m() {}\n};\n}\n",
            ),
            (
                "src/lib.rs",
                "pub mod a { pub struct S; impl S { pub fn m(&self) {} } }\n\
                 pub mod b { pub struct S; impl S { pub fn m(&self) {} } }\n",
            ),
        ],
        calls,
    )
}

#[test]
fn a_line_picks_one_of_several_symbols_of_a_name_in_one_file() {
    let answers = answers_over_overloads(&[
        (
            "find_callees",
            json!({"name": "ns::f", "path_prefix": "o.cpp"}),
        ),
        (
            "find_callees",
            json!({"name": "ns::f", "path_prefix": "o.cpp", "line": 5}),
        ),
        (
            "find_callees",
            json!({"name": "ns::f", "path_prefix": "o.cpp", "line": 3}),
        ),
        ("find_callees", json!({"name": "ns::f", "line": 5})),
        (
            "find_callers",
            json!({"name": "S::m", "languages": ["cpp"], "path_prefix": "o.cpp", "line": 14}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="ns::f" total="1">"#,
                concat!(
                    r#"<match lang="cpp" of="f" qn="ns::f" loc="o.cpp:4" total="1" unexpanded="1" "#,
                    r#"passed_over="1">"#,
                ),
                r#"<ref name="a" loc="o.cpp:1" role="consumer" hops="1" at="4"/>"#,
                r#"<candidate name="f" qn="ns::f" kind="function" loc="o.cpp:5" callers="0"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="ns::f" total="1">"#,
                r#"<match lang="cpp" of="f" qn="ns::f" loc="o.cpp:5" total="1" unexpanded="1">"#,
                r#"<ref name="b" loc="o.cpp:2" role="consumer" hops="1" at="5"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="ns::f" total="0">"#,
                "no definition of this name under path_prefix starts on line 3 - 2 are elsewhere:",
                r#"<candidate name="f" qn="ns::f" kind="function" loc="o.cpp:4" lang="cpp"/>"#,
                r#"<candidate name="f" qn="ns::f" kind="function" loc="o.cpp:5" lang="cpp"/>"#,
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="ns::f" total="1">"#,
                r#"<match lang="cpp" of="f" qn="ns::f" loc="o.cpp:5" total="1" unexpanded="1">"#,
                r#"<ref name="b" loc="o.cpp:2" role="consumer" hops="1" at="5"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callers of="S::m" languages="cpp" total="1">"#,
                concat!(
                    r#"<match lang="cpp" of="m" qn="S::m" loc="o.cpp:14" total="0">"#,
                    "no callers - entry point, dead code, or dynamic dispatch</match>",
                ),
                "</callers>",
            ]),
        ]
    );
}

#[test]
fn a_line_picks_the_symbol_of_each_tool_that_selects_one() {
    let answers = answers_over_overloads(&[
        (
            "find_references",
            json!({"name": "ns::f", "path_prefix": "o.cpp", "line": 5}),
        ),
        (
            "find_implementations",
            json!({"name": "S", "languages": ["cpp"], "path_prefix": "o.cpp", "line": 13}),
        ),
        (
            "find_call_path",
            json!({"from": "ns::f", "from_path_prefix": "o.cpp", "from_line": 5, "to": "b", "to_line": 2}),
        ),
        (
            "find_call_path",
            json!({"from": "ns::f", "from_path_prefix": "o.cpp", "from_line": 5, "to": "b", "to_line": 3}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="ns::f" total="1">"#,
                concat!(
                    r#"<match lang="cpp" of="f" qn="ns::f" loc="o.cpp:5" kind="function" total="0">no recorded "#,
                    "site - resolved calls can omit dynamic or unresolved ones, and uses other than calls are ",
                    "recorded only where the graph records them, so this does not show that nothing uses the ",
                    "symbol</match>",
                ),
                "</references>",
            ]),
            concat!(
                r#"<implementations of="S" languages="cpp" total="0">the symbol is indexed but nothing "#,
                "implements or extends it</implementations>",
            )
            .to_owned(),
            lines(&[
                r#"<call_path from="ns::f" to="b" total="1">"#,
                r#"<match lang="cpp" from="ns::f" from_loc="o.cpp:5" to="b" to_loc="o.cpp:2" hops="1" max_hops="8">"#,
                r#"<ref name="f" qn="ns::f" loc="o.cpp:5" role="consumer" at="5"/>"#,
                "</match>",
                "</call_path>",
            ]),
            lines(&[
                r#"<call_path from="ns::f" to="b" total="0">"#,
                "<to>",
                "no definition of this name starts on to_line 3 - 2 are elsewhere:",
                r#"<candidate name="b" kind="function" loc="o.cpp:2" lang="cpp"/>"#,
                r#"<candidate name="b" kind="namespace" loc="src/lib.rs:2" lang="rust"/>"#,
                "</to>",
                "</call_path>",
            ]),
        ]
    );
}

#[test]
fn a_name_several_symbols_of_one_file_end_with_names_the_line_that_picks_one() {
    let answers = answers_over_overloads(&[(
        "find_callers",
        json!({"name": "S::m", "languages": ["rust"]}),
    )]);

    assert_eq!(
        answers,
        [lines(&[
            r#"<callers of="S::m" languages="rust" total="0">"#,
            concat!(
                "2 definitions end with this name and it picks none of them - a longer name, or path_prefix ",
                "with one's file and line with its line, picks one:",
            ),
            r#"<candidate name="m" qn="a::S::m" kind="method" loc="src/lib.rs:1" lang="rust"/>"#,
            r#"<candidate name="m" qn="b::S::m" kind="method" loc="src/lib.rs:2" lang="rust"/>"#,
            "</callers>",
        ])]
    );
}

#[test]
fn a_candidate_on_the_line_of_a_definition_of_its_name_says_that_a_path_and_a_line_cannot_pick_it()
{
    let twin = json!({"name": "twin", "path_prefix": "a.js", "line": 1});

    let answers = answers_over(
        &[
            (
                "a.js",
                "function one() { function twin() { return 1; } return twin(); } \
                 function two() { function twin() { return 2; } return twin(); }\n",
            ),
            (
                "b.ts",
                "function three() { class Base { run() {} } class Left extends Base { run() {} } } \
                 function four() { class Base { run() {} } class Right extends Base { run() {} } }\n",
            ),
        ],
        &[
            ("find_callers", twin.clone()),
            ("find_callees", twin.clone()),
            ("find_references", twin),
            ("find_call_path", json!({"from": "one", "to": "twin"})),
            ("find_implementations", json!({"name": "Base"})),
            ("find_implementations", json!({"name": "Base.run"})),
        ],
    );

    assert_eq!(
        answers[0],
        lines(&[
            r#"<callers of="twin" total="1">"#,
            r#"<match lang="jsts" of="twin" loc="a.js:1" total="1" passed_over="1" consumers="1">"#,
            r#"<ref name="one" loc="a.js:1" role="consumer" hops="1" at="1"/>"#,
            r#"<candidate name="twin" kind="function" loc="a.js:1" callers="1"/>"#,
            "a path and a line cannot tell the symbol answered from the candidate that has its qualified name and its \
             line",
            "</match>",
            "</callers>",
        ])
    );
    let after_the_candidate = |answer: &String| {
        let mut lines = answer.lines();
        lines.find(|line| line.starts_with("<candidate "))?;
        lines.next().map(str::to_owned)
    };
    let said: Vec<_> = answers.iter().map(after_the_candidate).collect();
    assert_eq!(
        said,
        vec![
            Some(
                "a path and a line cannot tell the symbol answered from the candidate that has its qualified name and \
                 its line"
                    .to_owned()
            );
            6
        ]
    );
}

/// The answers to `calls` over two copies of a package: `a`'s `Run` has a caller and reads `Limit` once, `b`'s `Run`
/// has none and `b` reads its `Limit` on two lines.
fn answers_over_run_and_limit_copies(calls: &[(&str, Value)]) -> Vec<String> {
    answers_over(
        &[
            ("go.mod", "module example.com/m\n\ngo 1.22\n"),
            (
                "a/util/util.go",
                "package util\n\nvar Limit = 1\n\nfunc Helper() {}\n\nfunc Run() { Helper(); _ = Limit }\n\n\
                 func Caller() { Run() }\n",
            ),
            (
                "b/util/util.go",
                "package util\n\nvar Limit = 2\n\nfunc Check() {}\n\nfunc Run() { Check() }\n\n\
                 func Other() {\n\t_ = Limit\n\t_ = Limit\n}\n",
            ),
        ],
        calls,
    )
}

#[test]
fn callees_of_a_shared_name_list_the_other_copy_and_a_path_prefix_picks_it() {
    let answers = answers_over_run_and_limit_copies(&[
        ("find_callees", json!({"name": "util.Run", "hops": 1})),
        (
            "find_callees",
            json!({"name": "util.Run", "hops": 1, "path_prefix": "b/"}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<callees of="util.Run" total="1">"#,
                concat!(
                    r#"<match lang="go" of="Run" qn="util.Run" loc="a/util/util.go:7" total="1" unexpanded="1" "#,
                    r#"passed_over="1">"#,
                ),
                concat!(
                    r#"<ref name="Helper" qn="util.Helper" loc="a/util/util.go:5" role="consumer" hops="1" "#,
                    r#"at="7"/>"#,
                ),
                r#"<candidate name="Run" qn="util.Run" kind="function" loc="b/util/util.go:7" callers="0"/>"#,
                "</match>",
                "</callees>",
            ]),
            lines(&[
                r#"<callees of="util.Run" total="1">"#,
                r#"<match lang="go" of="Run" qn="util.Run" loc="b/util/util.go:7" total="1" unexpanded="1">"#,
                concat!(
                    r#"<ref name="Check" qn="util.Check" loc="b/util/util.go:5" role="consumer" hops="1" "#,
                    r#"at="7"/>"#,
                ),
                "</match>",
                "</callees>",
            ]),
        ]
    );
}

#[test]
fn references_of_a_shared_name_list_the_other_copy_and_a_path_prefix_picks_it() {
    let answers = answers_over_run_and_limit_copies(&[
        ("find_references", json!({"name": "util.Limit"})),
        (
            "find_references",
            json!({"name": "util.Limit", "path_prefix": "a/"}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="util.Limit" total="1">"#,
                concat!(
                    r#"<match lang="go" of="Limit" qn="util.Limit" loc="b/util/util.go:3" kind="variable" "#,
                    r#"total="2" files="1" reads="2" passed_over="1">"#,
                ),
                r#"<file path="b/util/util.go" total="2">"#,
                r#"<ref name="Other" qn="util.Other" lines="9-12" role="consumer" site="read" at="10,11"/>"#,
                "</file>",
                r#"<candidate name="Limit" qn="util.Limit" kind="variable" loc="a/util/util.go:3" sites="1"/>"#,
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="util.Limit" total="1">"#,
                concat!(
                    r#"<match lang="go" of="Limit" qn="util.Limit" loc="a/util/util.go:3" kind="variable" "#,
                    r#"total="1" files="1" reads="1">"#,
                ),
                r#"<file path="a/util/util.go" total="1">"#,
                r#"<ref name="Run" qn="util.Run" lines="7" role="consumer" site="read" at="7"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ]
    );
}

#[test]
fn a_c_typedef_of_a_struct_to_its_own_name_answers_as_the_struct_alone() {
    let answers = answers_over(
        &[(
            "s.h",
            "typedef struct S { int x; } S;\nstruct Child : S {};\n",
        )],
        &[
            ("find_implementations", json!({"name": "S"})),
            ("find_symbols", json!({"query": "S"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<implementations of="S" total="1">"#,
                r#"<type name="Child" lang="cpp" loc="s.h:2"/>"#,
                "</implementations>",
            ]),
            lines(&[
                r#"<symbols of="S" total="3">"#,
                r#"<hit name="S" kind="struct" lang="cpp" loc="s.h:1"/>"#,
                r#"<hit name="x" qn="S::x" owner="S" kind="field" lang="cpp" loc="s.h:1" sig="int x"/>"#,
                r#"<hit name="Child" kind="struct" lang="cpp" loc="s.h:2"/>"#,
                "</symbols>",
            ]),
        ]
    );
}

#[test]
fn find_implementations_of_an_interface_a_type_implements_unnamed_says_that_type_is_not_listed() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/m\n\ngo 1.22\n"),
            (
                "g/shape.go",
                "package g\n\ntype Shape interface{ Area() float64 }\n\ntype Sq struct{}\n\n\
                 func (Sq) Area() float64 { return 1 }\n\ntype Named interface{ Shape }\n\n\
                 type Plain interface{ Other() }\n\ntype Base struct{}\n\ntype Boxed struct{ Base }\n",
            ),
            (
                "t/shape.ts",
                "export interface Shape { area(): number }\n\nexport interface Drawn { draw(): void }\n\n\
                 export class Canvas { draw(): void {} }\n\nexport interface Pen { x: number }\n\n\
                 export class Ink implements Pen { x = 1 }\n",
            ),
            (
                "src/A.php",
                "<?php\ninterface Runs {\n    public function boot();\n}\n\
                 class Kernel implements Runs {\n    public function boot() {}\n}\n",
            ),
        ],
        &[
            ("find_implementations", json!({"name": "Shape"})),
            ("find_implementations", json!({"name": "Plain"})),
            ("find_implementations", json!({"name": "Drawn"})),
            ("find_implementations", json!({"name": "Pen"})),
            ("find_implementations", json!({"name": "Base"})),
            ("find_implementations", json!({"name": "Runs"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<implementations of="Shape" total="2">"#,
                concat!(
                    "<note>a Go type that holds one of its methods through an embedded field is not listed; a ",
                    "TypeScript type that implements it by its members alone, without naming it, is not listed</note>",
                ),
                r#"<type name="Sq" qn="g.Sq" lang="go" loc="g/shape.go:5" by="method_set"/>"#,
                r#"<type name="Named" qn="g.Named" lang="go" loc="g/shape.go:9"/>"#,
                "</implementations>",
            ]),
            concat!(
                r#"<implementations of="Plain" total="0">the symbol is indexed but no type names it as a parent or "#,
                "implements it by its method set - a Go type that holds one of its methods through an embedded ",
                "field is not listed</implementations>",
            )
            .to_owned(),
            concat!(
                r#"<implementations of="Drawn" total="0">the symbol is indexed but no type names it as a parent - a "#,
                "TypeScript type that implements it by its members alone, without naming it, is not listed",
                "</implementations>",
            )
            .to_owned(),
            lines(&[
                r#"<implementations of="Pen" total="1">"#,
                concat!(
                    "<note>a TypeScript type that implements it by its members alone, without naming it, is not ",
                    "listed</note>",
                ),
                r#"<type name="Ink" lang="jsts" loc="t/shape.ts:9"/>"#,
                "</implementations>",
            ]),
            lines(&[
                r#"<implementations of="Base" total="1">"#,
                r#"<type name="Boxed" qn="g.Boxed" lang="go" loc="g/shape.go:15"/>"#,
                "</implementations>",
            ]),
            lines(&[
                r#"<implementations of="Runs" total="1">"#,
                r#"<type name="Kernel" lang="php" loc="src/A.php:5-7"/>"#,
                "</implementations>",
            ]),
        ]
    );
}

#[test]
fn find_implementations_lists_a_go_type_that_implements_an_interface_by_its_method_set_marked_so() {
    let answers = answers_over(
        &[
            ("go.mod", "module m\n\ngo 1.22\n"),
            (
                "p/p.go",
                "package p\n\ntype Runner interface{ Run() }\n\ntype T struct{}\n\nfunc (T) Run() {}\n\n\
                 type Ptr struct{}\n\nfunc (*Ptr) Run() {}\n\ntype Named struct{}\n\nfunc (Named) Run() {}\n\n\
                 var _ Runner = Named{}\n\ntype Other struct{}\n\nfunc (Other) Run(int) {}\n\n\
                 type Wide interface {\n\tRun()\n\tStop()\n}\n\ntype Only interface{ Runner }\n\n\
                 func use(r Runner) { r.Run() }\n",
            ),
            (
                "q/q.go",
                "package q\n\ntype Far struct{}\n\nfunc (Far) Run() {}\n",
            ),
            (
                "r/r.go",
                "package r\n\nimport \"m/p\"\n\ntype Near struct{}\n\nfunc (Near) Run() {}\n\n\
                 func start(r p.Runner) { r.Run() }\n",
            ),
        ],
        &[
            ("find_implementations", json!({"name": "p.Runner"})),
            ("find_implementations", json!({"name": "p.Only"})),
            ("find_implementations", json!({"name": "p.Wide"})),
            ("find_implementations", json!({"name": "p.T"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<implementations of="p.Runner" total="5">"#,
                "<note>a Go type that holds one of its methods through an embedded field is not listed</note>",
                r#"<type name="T" qn="p.T" lang="go" loc="p/p.go:5" by="method_set"/>"#,
                r#"<type name="Ptr" qn="p.Ptr" lang="go" loc="p/p.go:9" by="method_set"/>"#,
                r#"<type name="Named" qn="p.Named" lang="go" loc="p/p.go:13"/>"#,
                r#"<type name="Only" qn="p.Only" lang="go" loc="p/p.go:28"/>"#,
                r#"<type name="Near" qn="r.Near" lang="go" loc="r/r.go:5" by="method_set"/>"#,
                "</implementations>",
            ]),
            lines(&[
                r#"<implementations of="p.Only" total="4">"#,
                "<note>a Go type that holds one of its methods through an embedded field is not listed</note>",
                r#"<type name="T" qn="p.T" lang="go" loc="p/p.go:5" by="method_set"/>"#,
                r#"<type name="Ptr" qn="p.Ptr" lang="go" loc="p/p.go:9" by="method_set"/>"#,
                r#"<type name="Named" qn="p.Named" lang="go" loc="p/p.go:13" by="method_set"/>"#,
                r#"<type name="Near" qn="r.Near" lang="go" loc="r/r.go:5" by="method_set"/>"#,
                "</implementations>",
            ]),
            concat!(
                r#"<implementations of="p.Wide" total="0">the symbol is indexed but no type names it as a parent or "#,
                "implements it by its method set - a Go type that holds one of its methods through an embedded ",
                "field is not listed</implementations>",
            )
            .to_owned(),
            concat!(
                r#"<implementations of="p.T" total="0">the symbol is indexed but nothing implements or extends "#,
                "it</implementations>",
            )
            .to_owned(),
        ]
    );
}

#[test]
fn find_implementations_of_a_python_protocol_says_a_class_implementing_it_unnamed_is_not_listed() {
    let answers = answers_over(
        &[(
            "p/shape.py",
            "import asyncio, typing, typing_extensions\nfrom typing import Protocol\n\n\
             class Shape(Protocol):\n    def area(self) -> float: ...\n\n\
             class Sq:\n    def area(self) -> float:\n        return 1.0\n\nclass Named(Shape):\n    pass\n\n\
             class Drawn(typing.Protocol):\n    def draw(self) -> None: ...\n\nclass Base:\n    pass\n\n\
             class Child(Base):\n    pass\n\nclass Echo(asyncio.Protocol):\n    pass\n\n\
             class Sized(typing_extensions.Protocol):\n    def size(self) -> int: ...\n\n\
             class Holder(Protocol[T]):\n    def get(self) -> T: ...\n\nclass IntHolder(Holder[int]):\n    pass\n",
        )],
        &[
            ("find_implementations", json!({"name": "Shape"})),
            ("find_implementations", json!({"name": "Drawn"})),
            ("find_implementations", json!({"name": "Named"})),
            ("find_implementations", json!({"name": "Base"})),
            ("find_implementations", json!({"name": "Echo"})),
            ("find_implementations", json!({"name": "Sized"})),
            ("find_implementations", json!({"name": "Holder"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<implementations of="Shape" total="1">"#,
                concat!(
                    "<note>a Python type that implements it by its members alone, without naming it, is not ",
                    "listed</note>",
                ),
                r#"<type name="Named" qn="p.shape.Named" lang="python" loc="p/shape.py:11-12"/>"#,
                "</implementations>",
            ]),
            concat!(
                r#"<implementations of="Drawn" total="0">the symbol is indexed but no type names it as a parent - a "#,
                "Python type that implements it by its members alone, without naming it, is not listed",
                "</implementations>",
            )
            .to_owned(),
            concat!(
                r#"<implementations of="Named" total="0">the symbol is indexed but nothing implements or "#,
                "extends it</implementations>",
            )
            .to_owned(),
            lines(&[
                r#"<implementations of="Base" total="1">"#,
                r#"<type name="Child" qn="p.shape.Child" lang="python" loc="p/shape.py:20-21"/>"#,
                "</implementations>",
            ]),
            concat!(
                r#"<implementations of="Echo" total="0">the symbol is indexed but nothing implements or "#,
                "extends it</implementations>",
            )
            .to_owned(),
            concat!(
                r#"<implementations of="Sized" total="0">the symbol is indexed but no type names it as a parent - a "#,
                "Python type that implements it by its members alone, without naming it, is not listed",
                "</implementations>",
            )
            .to_owned(),
            lines(&[
                r#"<implementations of="Holder" total="1">"#,
                concat!(
                    "<note>a Python type that implements it by its members alone, without naming it, is not ",
                    "listed</note>",
                ),
                r#"<type name="IntHolder" qn="p.shape.IntHolder" lang="python" loc="p/shape.py:32-33"/>"#,
                "</implementations>",
            ]),
        ]
    );
}

#[test]
fn find_implementations_of_a_class_of_any_typescript_extension_notes_its_members() {
    let names = ["Upper", "Tsx", "Mts", "Cts"];
    let answers = answers_over(
        &[
            ("u/Upper.TS", "export class Upper { draw(): void {} }\n"),
            ("u/tsx.tsx", "export class Tsx { draw(): void {} }\n"),
            ("u/mts.mts", "export class Mts { draw(): void {} }\n"),
            ("u/cts.cts", "export class Cts { draw(): void {} }\n"),
        ],
        &names.map(|name| ("find_implementations", json!({"name": name}))),
    );

    let typed = |name: &str| {
        format!(
            r#"<implementations of="{name}" total="0">{}{}</implementations>"#,
            "the symbol is indexed but no type names it as a parent - ",
            "a TypeScript type that implements it by its members alone, without naming it, is not listed"
        )
    };
    assert_eq!(answers, names.map(typed));
}

#[test]
fn find_implementations_of_a_typescript_class_or_alias_or_a_go_alias_says_which_types_it_does_not_list()
 {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/m\n\ngo 1.22\n"),
            (
                "g/alias.go",
                "package g\n\ntype Reader interface{ Read() }\n\ntype R = Reader\n\ntype Box struct{ R }\n",
            ),
            (
                "t/shape.ts",
                "export type Shape = { area(): number };\n\nexport type Id = string;\n\n\
                 export interface Pen { x: number }\n\nexport type PenAlias = Pen;\n\n\
                 export class Open { draw(): void {} }\n\n\
                 export class Closed { private secret = 1; draw(): void {} }\n\n\
                 export class Hashed { #secret = 1; draw(): void {} }\n\n\
                 export class Ink implements Shape { area() { return 1; } }\n\nexport class Sub extends Open {}\n",
            ),
            ("j/plain.js", "export class Plain { draw() {} }\n"),
        ],
        &[
            ("find_implementations", json!({"name": "Shape"})),
            ("find_implementations", json!({"name": "Id"})),
            ("find_implementations", json!({"name": "PenAlias"})),
            ("find_implementations", json!({"name": "Open"})),
            ("find_implementations", json!({"name": "Closed"})),
            ("find_implementations", json!({"name": "Hashed"})),
            ("find_implementations", json!({"name": "Plain"})),
            ("find_implementations", json!({"name": "g.R"})),
        ],
    );

    let alias = "a type that implements or extends the type it aliases, without naming this alias, is not listed: \
                 read_definitions of this alias names that type, and find_implementations of it lists them";
    let members = "a TypeScript type that implements it by its members alone, without naming it, is not listed";
    let none = |name: &str| {
        format!(
            r#"<implementations of="{name}" total="0">{}</implementations>"#,
            "the symbol is indexed but nothing implements or extends it"
        )
    };
    let unnamed = |name: &str| {
        format!(
            r#"<implementations of="{name}" total="0">{}{alias}</implementations>"#,
            "the symbol is indexed but no type names it as a parent - "
        )
    };
    assert_eq!(
        answers,
        [
            lines(&[
                r#"<implementations of="Shape" total="1">"#,
                &format!("<note>{members}</note>"),
                r#"<type name="Ink" lang="jsts" loc="t/shape.ts:15"/>"#,
                "</implementations>",
            ]),
            unnamed("Id"),
            unnamed("PenAlias"),
            lines(&[
                r#"<implementations of="Open" total="1">"#,
                &format!("<note>{members}</note>"),
                r#"<type name="Sub" lang="jsts" loc="t/shape.ts:17"/>"#,
                "</implementations>",
            ]),
            none("Closed"),
            none("Hashed"),
            none("Plain"),
            lines(&[
                r#"<implementations of="g.R" total="1">"#,
                &format!("<note>{alias}</note>"),
                r#"<type name="Box" qn="g.Box" lang="go" loc="g/alias.go:7"/>"#,
                "</implementations>",
            ]),
        ]
    );
}

#[test]
fn find_implementations_outside_the_graph_says_a_type_implementing_it_unnamed_is_not_listed() {
    let answers = answers_over(
        &[
            ("go.mod", "module m\n\ngo 1.22\n"),
            (
                "a/a.go",
                "package a\n\nimport \"io\"\n\ntype ReadCloser interface {\n\tio.Reader\n\tClose() error\n}\n",
            ),
            (
                "t/comp.ts",
                "export class Comp implements OnInit { ngOnInit(): void {} }\n",
            ),
            ("j/em.js", "export class Em extends EventEmitter {}\n"),
            ("Cargo.toml", "[package]\nname = \"app\"\n"),
            (
                "src/lib.rs",
                "pub struct T;\n\nimpl std::fmt::Display for T {}\n",
            ),
        ],
        &[
            ("find_implementations", json!({"name": "io.Reader"})),
            ("find_implementations", json!({"name": "OnInit"})),
            ("find_implementations", json!({"name": "EventEmitter"})),
            ("find_implementations", json!({"name": "Display"})),
            (
                "find_implementations",
                json!({"name": "io.Reader", "types_under": "t/"}),
            ),
            (
                "find_implementations",
                json!({"name": "OnInit", "types_under": "j/"}),
            ),
        ],
    );

    assert!(
        answers[4].contains("a Go type that implements it by its method set alone is not listed")
    );
    assert!(
        answers[5]
            .contains("a TypeScript type that implements it by its members alone is not listed")
    );
    assert!(!answers[4].contains("<type ") && !answers[5].contains("<type "));
    let answer = |name: &str, unnamed: &str, ty: &str| {
        lines(&[
            &format!(r#"<implementations of="{name}" total="1" outside_graph="true">"#),
            &format!(
                "no indexed type answers to this name - these types name it as a parent, and find_implementations of \
                 each lists its own implementors{unnamed}"
            ),
            ty,
            "</implementations>",
        ])
    };
    assert_eq!(
        answers[..4],
        [
            answer(
                "io.Reader",
                "; where it is an interface, a Go type that implements it by its method set alone is not listed",
                r#"<type name="ReadCloser" qn="a.ReadCloser" lang="go" loc="a/a.go:5-8"/>"#,
            ),
            answer(
                "OnInit",
                "; where it is an interface or a class, a TypeScript type that implements it by its members alone \
                 is not listed",
                r#"<type name="Comp" lang="jsts" loc="t/comp.ts:1"/>"#,
            ),
            answer(
                "EventEmitter",
                "",
                r#"<type name="Em" lang="jsts" loc="j/em.js:1"/>"#,
            ),
            answer(
                "Display",
                "",
                r#"<type name="T" lang="rust" loc="src/lib.rs:1"/>"#,
            ),
        ]
    );
}

#[test]
fn find_implementations_outside_the_graph_cut_by_size_says_a_typescript_type_may_be_unlisted() {
    let mut classes = String::new();
    for at in 0..450 {
        writeln!(
            classes,
            "export class Emitter{at:03}WithANameLongEnoughToFillTheAnswer extends Lib {{}}"
        )
        .expect("a string takes the text");
    }
    let answers = answers_over(
        &[("j/many.js", &classes)],
        &[("find_implementations", json!({"name": "Lib"}))],
    );

    assert!(
        answers[0].contains("the answer's size cut this list"),
        "{}",
        answers[0]
    );
    assert!(
        answers[0]
            .contains("a TypeScript type that implements it by its members alone is not listed"),
        "{}",
        answers[0]
    );
}

#[test]
fn find_implementations_of_a_python_abc_lists_the_classes_registered_with_it_and_notes_those_outside_the_graph()
 {
    let answers = answers_over(
        &[
            (
                "p/abcs.py",
                "from abc import ABCMeta\nfrom _io import FileIO\n\n\
             class Sized(metaclass=ABCMeta):\n    pass\n\nclass Plain:\n    pass\n\nclass Sub(Sized):\n    pass\n\n\
             class Router:\n    def register(self, handler):\n        pass\n\nclass Handler:\n    pass\n\n\
             @Sized.register\nclass Decorated:\n    pass\n\ndef setup():\n    class Local:\n        pass\n    \
             Sized.register(Local)\n\nSized.register(Plain)\nSized.register(tuple)\nSized.register(FileIO)\n\
             Router.register(Handler)\n\nclass Lonely(metaclass=ABCMeta):\n    pass\n\nLonely.register(int)\n",
            ),
            ("p/pyio.py", "class FileIO:\n    pass\n"),
        ],
        &[
            ("find_implementations", json!({"name": "Sized"})),
            ("find_implementations", json!({"name": "Router"})),
            ("find_implementations", json!({"name": "Lonely"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<implementations of="Sized" total="4">"#,
                concat!(
                    "<note>a class registered with it or with one of its implementors that binds to no one type ",
                    "of the graph is not listed: the registrations at p/abcs.py:30, p/abcs.py:31</note>",
                ),
                r#"<type name="Plain" qn="p.abcs.Plain" lang="python" loc="p/abcs.py:7-8" by="register"/>"#,
                r#"<type name="Sub" qn="p.abcs.Sub" lang="python" loc="p/abcs.py:10-11"/>"#,
                concat!(
                    r#"<type name="Decorated" qn="p.abcs.Decorated" lang="python" loc="p/abcs.py:20-22" "#,
                    r#"by="register"/>"#,
                ),
                r#"<type name="Local" qn="p.abcs.Local" lang="python" loc="p/abcs.py:25-26" by="register"/>"#,
                "</implementations>",
            ]),
            concat!(
                r#"<implementations of="Router" total="0">the symbol is indexed but nothing implements or "#,
                "extends it</implementations>",
            )
            .to_owned(),
            concat!(
                r#"<implementations of="Lonely" total="0">the symbol is indexed but no type names it as a parent - a "#,
                "class registered with it or with one of its implementors that binds to no one type of the graph is ",
                "not listed: the registration at p/abcs.py:37</implementations>",
            )
            .to_owned(),
        ]
    );
}

#[test]
fn find_implementations_of_a_python_protocol_reads_where_an_import_binds_its_base() {
    let answers = answers_over(
        &[(
            "p/shape.py",
            "import typing as t\nimport typing_extensions as te\nfrom asyncio import Protocol\n\n\
             class Shape(t.Protocol):\n    def area(self) -> float: ...\n\n\
             class Sized(te.Protocol[T]):\n    def size(self) -> int: ...\n\n\
             class Echo(Protocol):\n    pass\n",
        )],
        &[
            ("find_implementations", json!({"name": "Shape"})),
            ("find_implementations", json!({"name": "Sized"})),
            ("find_implementations", json!({"name": "Echo"})),
        ],
    );

    let unnamed = |name: &str| {
        format!(
            r#"<implementations of="{name}" total="0">{}{}</implementations>"#,
            "the symbol is indexed but no type names it as a parent - a Python type that implements it by its ",
            "members alone, without naming it, is not listed"
        )
    };
    assert_eq!(
        answers,
        [
            unnamed("Shape"),
            unnamed("Sized"),
            concat!(
                r#"<implementations of="Echo" total="0">the symbol is indexed but nothing implements or "#,
                "extends it</implementations>",
            )
            .to_owned(),
        ]
    );
}

#[test]
fn implementations_of_a_cpp_enum_answer_that_nothing_implements_it() {
    let answers = answers_over(
        &[(
            "e.cpp",
            "enum Plain { A };\nenum class Scoped { B };\ntypedef enum Pair { C } Pair;\nstruct Child : Plain {};\n",
        )],
        &[
            ("find_implementations", json!({"name": "Plain"})),
            ("find_implementations", json!({"name": "Scoped"})),
            ("find_implementations", json!({"name": "Pair"})),
            ("find_implementations", json!({"name": "Unheld"})),
        ],
    );

    assert_eq!(
        answers,
        [
            concat!(
                r#"<implementations of="Plain" total="0">"#,
                "the symbol is indexed but nothing implements or extends it</implementations>",
            ),
            concat!(
                r#"<implementations of="Scoped" total="0">"#,
                "the symbol is indexed but nothing implements or extends it</implementations>",
            ),
            concat!(
                r#"<implementations of="Pair" total="0">"#,
                "the symbol is indexed but nothing implements or extends it</implementations>",
            ),
            concat!(
                r#"<implementations of="Unheld" total="0">"#,
                "no symbol matches - find_symbols can pin the exact name</implementations>",
            ),
        ]
    );
}

#[test]
fn a_name_held_only_as_kinds_a_tool_refuses_names_its_kinds_and_definitions() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/m\n\ngo 1.22\n"),
            (
                "g/g.go",
                "package g\n\ntype Celsius float64\n\ntype Base struct{}\n\ntype Boxed struct{ Base }\n\n\
                 func shared() {}\n",
            ),
            ("f.cpp", "void cfree() {}\nint cvar;\nint shared;\n"),
            ("Cargo.toml", "[package]\nname = \"r\"\n"),
            ("src/lib.rs", "pub enum Colour {\n    Crimson,\n}\n"),
            ("d/1.cpp", "void dup() {}\n"),
            ("d/2.cpp", "void dup() {}\n"),
            ("d/3.cpp", "void dup() {}\n"),
            ("d/4.cpp", "void dup() {}\n"),
            ("d/5.cpp", "void dup() {}\n"),
            ("d/6.cpp", "void dup() {}\n"),
        ],
        &[
            ("find_implementations", json!({"name": "cfree"})),
            (
                "find_implementations",
                json!({"name": "Celsius", "path_prefix": "f.cpp"}),
            ),
            ("find_implementations", json!({"name": "shared"})),
            ("find_references", json!({"name": "Crimson"})),
            ("find_implementations", json!({"name": "dup"})),
            ("find_implementations", json!({"name": "Base"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<implementations of="cfree" total="0">"#,
                "the name is held only as function (1) - this tool takes no root of that kind:",
                r#"<candidate name="cfree" kind="function" loc="f.cpp:1" lang="cpp"/>"#,
                "</implementations>",
            ]),
            lines(&[
                r#"<implementations of="Celsius" total="0">"#,
                "the name is held only as defined-type (1) - this tool takes no root of that kind:",
                r#"<candidate name="Celsius" qn="g.Celsius" kind="defined-type" loc="g/g.go:3" lang="go"/>"#,
                "</implementations>",
            ]),
            lines(&[
                r#"<implementations of="shared" total="0">"#,
                "the name is held only as function (1), variable (1) - this tool takes no root of those kinds:",
                r#"<candidate name="shared" qn="g.shared" kind="function" loc="g/g.go:9" lang="go"/>"#,
                r#"<candidate name="shared" kind="variable" loc="f.cpp:3" lang="cpp"/>"#,
                "</implementations>",
            ]),
            lines(&[
                r#"<references of="Crimson" total="0">"#,
                "the name is held only as enum-variant (1) - this tool takes no root of that kind:",
                "<candidate name=\"Crimson\" qn=\"Colour::Crimson\" kind=\"enum-variant\" \
                 loc=\"src/lib.rs:2\" lang=\"rust\"/>",
                "</references>",
            ]),
            lines(&[
                r#"<implementations of="dup" total="0">"#,
                concat!(
                    "the name is held only as function (6) - this tool takes no root of that kind, the first 5 of 6 ",
                    "listed:",
                ),
                r#"<candidate name="dup" kind="function" loc="d/1.cpp:1" lang="cpp"/>"#,
                r#"<candidate name="dup" kind="function" loc="d/2.cpp:1" lang="cpp"/>"#,
                r#"<candidate name="dup" kind="function" loc="d/3.cpp:1" lang="cpp"/>"#,
                r#"<candidate name="dup" kind="function" loc="d/4.cpp:1" lang="cpp"/>"#,
                r#"<candidate name="dup" kind="function" loc="d/5.cpp:1" lang="cpp"/>"#,
                "a fixed cap cut these candidates - find_symbols of this name with limit 6 lists the rest",
                "</implementations>",
            ]),
            lines(&[
                r#"<implementations of="Base" total="1">"#,
                r#"<type name="Boxed" qn="g.Boxed" lang="go" loc="g/g.go:7"/>"#,
                "</implementations>",
            ]),
        ]
    );
}

#[test]
fn find_implementations_of_a_method_lists_the_methods_that_override_it_nearest_first() {
    let answers = answers_over(
        &[
            (
                "shapes.py",
                "class Shape:\n    def area(self):\n        return 0\n\n\nclass Circle(Shape):\n    \
                 def area(self):\n        return 1\n\n\nclass Ring(Circle):\n    def area(self):\n        \
                 return 2\n\n\nclass Lone:\n    def area(self):\n        return 3\n",
            ),
            ("other/x.py", "x = 1\n"),
        ],
        &[
            ("find_implementations", json!({"name": "Shape.area"})),
            ("find_implementations", json!({"name": "area"})),
            ("find_implementations", json!({"name": "Ring.area"})),
            (
                "find_implementations",
                json!({"name": "Shape.area", "types_under": "other/"}),
            ),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<overrides of="Shape.area" total="2">"#,
                r#"<method name="area" qn="shapes.Circle.area" lang="python" loc="shapes.py:7-8"/>"#,
                r#"<method name="area" qn="shapes.Ring.area" lang="python" loc="shapes.py:12-13" depth="2"/>"#,
                "</overrides>",
            ]),
            lines(&[
                r#"<overrides of="area" total="2" passed_over="3">"#,
                r#"<root name="area" qn="shapes.Shape.area" lang="python" loc="shapes.py:2-3"/>"#,
                concat!(
                    r#"<candidate name="area" qn="shapes.Circle.area" kind="method" loc="shapes.py:7-8" "#,
                    r#"lang="python" overrides="1"/>"#,
                ),
                concat!(
                    r#"<candidate name="area" qn="shapes.Ring.area" kind="method" loc="shapes.py:12-13" "#,
                    r#"lang="python" overrides="0"/>"#,
                ),
                concat!(
                    r#"<candidate name="area" qn="shapes.Lone.area" kind="method" loc="shapes.py:17-18" "#,
                    r#"lang="python" overrides="0"/>"#,
                ),
                r#"<method name="area" qn="shapes.Circle.area" lang="python" loc="shapes.py:7-8"/>"#,
                r#"<method name="area" qn="shapes.Ring.area" lang="python" loc="shapes.py:12-13" depth="2"/>"#,
                "</overrides>",
            ]),
            concat!(
                r#"<overrides of="Ring.area" total="0">the method is indexed but no type below its own declares a "#,
                "method of its name that overrides or implements it</overrides>",
            )
            .to_owned(),
            concat!(
                r#"<overrides of="Shape.area" types_under="other/" total="2" shown="0" excluded="2">no override is "#,
                "under types_under - excluded= counts them, and a call without types_under lists them as far as its \
                 cap and size allow</overrides>",
            )
            .to_owned(),
        ]
    );
}

#[test]
fn find_implementations_of_a_method_ends_a_list_its_cap_or_its_size_cut_with_the_line_that_says_so()
{
    let mut short = String::from("class B:\n    def r(self):\n        pass\n");
    let mut long = String::from("class L:\n    def run(self):\n        pass\n");
    for at in 0..=500 {
        let _ = write!(
            short,
            "\n\nclass J{at}(B):\n    def r(self):\n        pass\n"
        );
        let _ = write!(
            long,
            "\n\nclass AnOverridingClassWithALongDescriptiveName{at:04}(L):\n    def run(self):\n        pass\n"
        );
    }
    let answers = answers_over(
        &[("s.py", short.as_str()), ("l.py", long.as_str())],
        &[
            ("find_implementations", json!({"name": "B.r"})),
            ("find_implementations", json!({"name": "L.run"})),
        ],
    );

    assert_eq!(
        answers[0].matches("<method ").count(),
        500,
        "{}",
        answers[0]
    );
    assert!(
        answers[0].starts_with(r#"<overrides of="B.r" total="501" shown="500" truncated="true">"#)
            && answers[0].ends_with(
                "a fixed cap cut this list - types_under, or a narrower one, lists the first 500 under a path\n\
                 </overrides>"
            ),
        "{}",
        answers[0]
    );
    let shown = answers[1].matches("<method ").count();
    assert!(shown < 500, "{}", answers[1]);
    assert!(
        answers[1].starts_with(&format!(
            r#"<overrides of="L.run" total="501" shown="{shown}" truncated="true">"#
        )) && answers[1].ends_with(
                "the answer's size cut this list - types_under, or a narrower one, lists the overrides under a path \
                 up to the same size\n</overrides>"
            ),
        "{}",
        answers[1]
    );
}

#[test]
fn find_implementations_of_a_method_picks_one_of_several_by_path_prefix_and_line() {
    let base = "class Base:\n    def run(self):\n        pass\n\n\n";
    let answers = answers_over(
        &[
            (
                "a.py",
                &format!("{base}class A(Base):\n    def run(self):\n        pass\n"),
            ),
            (
                "b.py",
                &format!("{base}class B(Base):\n    def run(self):\n        pass\n"),
            ),
        ],
        &[
            (
                "find_implementations",
                json!({"name": "Base.run", "path_prefix": "a.py", "line": 2}),
            ),
            (
                "find_implementations",
                json!({"name": "Base.run", "path_prefix": "b.py"}),
            ),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<overrides of="Base.run" total="1">"#,
                r#"<method name="run" qn="a.A.run" lang="python" loc="a.py:7-8"/>"#,
                "</overrides>",
            ]),
            lines(&[
                r#"<overrides of="Base.run" total="1">"#,
                r#"<method name="run" qn="b.B.run" lang="python" loc="b.py:7-8"/>"#,
                "</overrides>",
            ]),
        ]
    );
}

#[test]
fn find_implementations_of_a_method_says_the_types_its_type_s_answer_cannot_list_and_wins_over_an_outside_parent()
 {
    let answers = answers_over(
        &[(
            "p.py",
            "from typing import Protocol\nfrom lib import Handler\n\n\nclass Shape(Protocol):\n    \
             def area(self):\n        ...\n\n\nclass Square(Shape):\n    def area(self):\n        return 1\n\n\n\
             class H(Handler):\n    pass\n\n\nclass Router:\n    def Handler(self):\n        pass\n\n\n\
             class Sub(Router):\n    def Handler(self):\n        pass\n",
        )],
        &[
            ("find_implementations", json!({"name": "Shape.area"})),
            ("find_implementations", json!({"name": "Handler"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<overrides of="Shape.area" total="1">"#,
                concat!(
                    "<note>the methods of these types are not listed either: a Python type that implements it by its ",
                    "members alone, without naming it, is not listed</note>",
                ),
                r#"<method name="area" qn="p.Square.area" lang="python" loc="p.py:11-12"/>"#,
                "</overrides>",
            ]),
            lines(&[
                r#"<overrides of="Handler" total="1" passed_over="1">"#,
                r#"<root name="Handler" qn="p.Router.Handler" lang="python" loc="p.py:20-21"/>"#,
                concat!(
                    r#"<candidate name="Handler" qn="p.Sub.Handler" kind="method" loc="p.py:25-26" lang="python" "#,
                    r#"overrides="0"/>"#,
                ),
                r#"<method name="Handler" qn="p.Sub.Handler" lang="python" loc="p.py:25-26"/>"#,
                "</overrides>",
            ]),
        ]
    );
}

#[test]
fn an_impl_of_an_outside_trait_does_not_implement_an_enum_of_its_name() {
    let answers = answers_over(
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"r\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            ),
            ("src/lib.rs", "pub mod policy;\nmod surface;\n"),
            ("src/policy.rs", "pub enum Visit {\n    Keep,\n}\n"),
            (
                "src/surface.rs",
                "use syn::visit::Visit;\n\nstruct Surface;\n\nimpl<'ast> Visit<'ast> for Surface {}\n",
            ),
        ],
        &[("find_implementations", json!({"name": "Visit"}))],
    );

    assert_eq!(
        answers,
        [concat!(
            r#"<implementations of="Visit" total="0">"#,
            "the symbol is indexed but nothing implements or extends it</implementations>",
        )]
    );
}

#[test]
fn a_cpp_base_names_a_class_past_a_nearer_enum_of_its_name() {
    let answers = answers_over(
        &[(
            "b.cpp",
            "struct Base {};\nnamespace ns {\nenum Base { A };\nstruct Child : Base {};\n}\n",
        )],
        &[(
            "find_implementations",
            json!({"name": "Base", "path_prefix": "b.cpp", "line": 1}),
        )],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<implementations of="Base" total="1">"#,
            r#"<type name="Child" qn="ns::Child" lang="cpp" loc="b.cpp:4"/>"#,
            "</implementations>",
        ])]
    );
}

#[test]
fn implementations_of_a_shared_name_list_the_other_type_and_a_path_prefix_picks_it() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/m\n\ngo 1.22\n"),
            (
                "a/alpha/base.go",
                "package alpha\n\ntype Base interface{}\n\ntype Wide interface{ Base }\n\n\
                 type Deep interface{ Base }\n",
            ),
            (
                "b/beta/base.go",
                "package beta\n\ntype Base interface{}\n\ntype Narrow interface{ Base }\n",
            ),
        ],
        &[
            ("find_implementations", json!({"name": "Base"})),
            (
                "find_implementations",
                json!({"name": "Base", "path_prefix": "b/"}),
            ),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<implementations of="Base" total="2" passed_over="1">"#,
                "<note>a Go type that holds one of its methods through an embedded field is not listed</note>",
                r#"<root name="Base" qn="alpha.Base" lang="go" loc="a/alpha/base.go:3"/>"#,
                concat!(
                    r#"<candidate name="Base" qn="beta.Base" kind="interface" loc="b/beta/base.go:3" lang="go" "#,
                    r#"implementors="1"/>"#,
                ),
                r#"<type name="Wide" qn="alpha.Wide" lang="go" loc="a/alpha/base.go:5"/>"#,
                r#"<type name="Deep" qn="alpha.Deep" lang="go" loc="a/alpha/base.go:7"/>"#,
                "</implementations>",
            ]),
            lines(&[
                r#"<implementations of="Base" total="1">"#,
                "<note>a Go type that holds one of its methods through an embedded field is not listed</note>",
                r#"<type name="Narrow" qn="beta.Narrow" lang="go" loc="b/beta/base.go:5"/>"#,
                "</implementations>",
            ]),
        ]
    );
}

#[test]
fn a_call_path_from_a_shared_name_starts_where_from_path_prefix_picks() {
    let answers = answers_over_run_and_limit_copies(&[
        (
            "find_call_path",
            json!({"from": "util.Run", "to": "util.Check"}),
        ),
        (
            "find_call_path",
            json!({"from": "util.Run", "to": "util.Check", "from_path_prefix": "b/"}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<call_path from="util.Run" to="util.Check" total="1">"#,
                concat!(
                    r#"<match lang="go" from="util.Run" from_loc="a/util/util.go:7" to="util.Check" "#,
                    r#"to_loc="b/util/util.go:5" max_hops="8" passed_over_from="1" callers="1" callees="1" "#,
                    r#"found="false">"#,
                ),
                concat!(
                    "no call chain within 8 calls - every call the graph records within 8 calls of from binds a ",
                    "definition it holds; only from_loc to to_loc was searched - from_path_prefix and ",
                    "from_line, or to_path_prefix and to_line, pick a candidate",
                ),
                concat!(
                    r#"<candidate name="Run" qn="util.Run" kind="function" loc="b/util/util.go:7" end="from" "#,
                    r#"callers="0"/>"#,
                ),
                "</match>",
                "</call_path>",
            ]),
            lines(&[
                r#"<call_path from="util.Run" to="util.Check" total="1">"#,
                concat!(
                    r#"<match lang="go" from="util.Run" from_loc="b/util/util.go:7" to="util.Check" "#,
                    r#"to_loc="b/util/util.go:5" hops="1" max_hops="8">"#,
                ),
                r#"<ref name="Run" qn="util.Run" loc="b/util/util.go:7" role="consumer" at="7"/>"#,
                "</match>",
                "</call_path>",
            ]),
        ]
    );
}

#[test]
fn a_name_several_types_end_with_lists_them_in_callers_and_in_implementations_alike() {
    let answers = answers_over(
        &[
            ("a.h", "namespace a { namespace ns { class Node {}; } }\n"),
            (
                "b.h",
                "namespace b { namespace ns {\nclass Node {};\nclass Leaf : public Node {};\n} }\n",
            ),
        ],
        &[
            ("find_callers", json!({"name": "ns::Node"})),
            ("find_implementations", json!({"name": "ns::Node"})),
            (
                "find_implementations",
                json!({"name": "ns::Node", "path_prefix": "b.h"}),
            ),
        ],
    );

    let listing = [
        concat!(
            "2 definitions end with this name and it picks none of them - a longer name, or path_prefix ",
            "with one's file and line with its line, picks one:",
        ),
        r#"<candidate name="Node" qn="a::ns::Node" kind="class" loc="a.h:1" lang="cpp"/>"#,
        r#"<candidate name="Node" qn="b::ns::Node" kind="class" loc="b.h:2" lang="cpp"/>"#,
    ]
    .join("\n");
    assert_eq!(
        answers,
        [
            format!("<callers of=\"ns::Node\" total=\"0\">\n{listing}\n</callers>"),
            format!("<implementations of=\"ns::Node\" total=\"0\">\n{listing}\n</implementations>"),
            lines(&[
                r#"<implementations of="ns::Node" total="1">"#,
                r#"<type name="Leaf" qn="b::ns::Leaf" lang="cpp" loc="b.h:3"/>"#,
                "</implementations>",
            ]),
        ]
    );
}

#[test]
fn a_name_that_picks_no_one_of_several_lists_them_and_implementations_name_the_type_they_took() {
    let answers = answers_over_copies(&[
        ("find_references", json!({"name": "Store.Close"})),
        ("find_implementations", json!({"name": "Base"})),
        (
            "find_call_path",
            json!({"from": "Three", "to": "util.Parse", "to_path_prefix": "b/"}),
        ),
    ]);

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="Store.Close" total="0">"#,
                concat!(
                    "2 definitions end with this name and it picks none of them - a longer name, or path_prefix ",
                    "with one's file and line with its line, picks one:",
                ),
                r#"<candidate name="Close" qn="alpha.Store.Close" kind="method" loc="a/alpha/store.go:9" lang="go"/>"#,
                r#"<candidate name="Close" qn="beta.Store.Close" kind="method" loc="b/beta/store.go:7" lang="go"/>"#,
                "</references>",
            ]),
            lines(&[
                r#"<implementations of="Base" total="1" passed_over="1">"#,
                "<note>a Go type that holds one of its methods through an embedded field is not listed</note>",
                r#"<root name="Base" qn="alpha.Base" lang="go" loc="a/alpha/store.go:3"/>"#,
                concat!(
                    r#"<candidate name="Base" qn="beta.Base" kind="interface" loc="b/beta/store.go:3" lang="go" "#,
                    r#"implementors="0"/>"#,
                ),
                r#"<type name="Impl" qn="alpha.Impl" lang="go" loc="a/alpha/store.go:5"/>"#,
                "</implementations>",
            ]),
            lines(&[
                r#"<call_path from="Three" to="util.Parse" total="1">"#,
                concat!(
                    r#"<match lang="go" from="util.Three" from_loc="b/util/util.go:5" to="util.Parse" "#,
                    r#"to_loc="b/util/util.go:3" hops="1" max_hops="8">"#,
                ),
                r#"<ref name="Three" qn="util.Three" loc="b/util/util.go:5" role="consumer" at="5"/>"#,
                "</match>",
                "</call_path>",
            ]),
        ]
    );
}

#[test]
fn find_references_names_the_files_whose_top_level_reads_a_constant_and_sees_it() {
    let answers = answers_over(
        &[
            ("ts/a.ts", "export const LIMIT = 3;\n"),
            (
                "ts/b.ts",
                "const { LIMIT } = require('./a');\nconsole.log(LIMIT);\n\nexport function f() {\n  return LIMIT;\n}\n",
            ),
            ("ts/c.ts", "console.log(LIMIT);\n"),
        ],
        &[
            ("find_references", json!({"name": "LIMIT"})),
            (
                "find_references",
                json!({"name": "LIMIT", "access": "write"}),
            ),
            (
                "find_references",
                json!({"name": "LIMIT", "min_confidence": "certain"}),
            ),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="LIMIT" total="1">"#,
                concat!(
                    r#"<match lang="jsts" of="LIMIT" loc="ts/a.ts:1" kind="constant" total="1" files="1" "#,
                    r#"reads="1" file_scope="1">"#,
                ),
                r#"<file path="ts/b.ts" total="1">"#,
                r#"<ref name="f" lines="4-6" role="consumer" site="read" at="5" confidence="likely"/>"#,
                "</file>",
                r#"<file_scope path="ts/b.ts" confidence="likely" at="2"/>"#,
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="LIMIT" total="1">"#,
                concat!(
                    r#"<match lang="jsts" of="LIMIT" loc="ts/a.ts:1" kind="constant" total="0" reads="1" "#,
                    r#"file_scope="1">"#,
                ),
                r#"<file_scope path="ts/b.ts" confidence="likely" at="2"/>"#,
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="LIMIT" total="1">"#,
                concat!(
                    r#"<match lang="jsts" of="LIMIT" loc="ts/a.ts:1" kind="constant" total="0" "#,
                    r#"below_confidence="2">no recorded site at this floor - 2 uses bind weakly, maybe another "#,
                    r#"symbol: try min_confidence "any"</match>"#,
                ),
                "</references>",
            ]),
        ],
        "b.ts requires LIMIT and reads it at its top level, which no access filters and the floor counts with f's \
         read; c.ts sees no LIMIT"
    );
}

#[test]
fn find_implementations_locates_each_type_by_its_span() {
    let answers = answers_over(
        &[(
            "shapes.ts",
            "interface Shape {\n  area(): number;\n}\n\nclass Square implements Shape {\n  area() {\n    return 1;\n  \
             }\n}\n\nclass Widget extends HTMLElement {\n  connect() {}\n}\n",
        )],
        &[
            ("find_implementations", json!({"name": "Shape"})),
            ("find_implementations", json!({"name": "HTMLElement"})),
        ],
    );

    let types: Vec<Vec<&str>> = answers
        .iter()
        .map(|answer| {
            answer
                .lines()
                .filter(|line| line.starts_with("<type "))
                .collect()
        })
        .collect();
    assert_eq!(
        types,
        [
            vec![r#"<type name="Square" lang="jsts" loc="shapes.ts:5-9"/>"#],
            vec![r#"<type name="Widget" lang="jsts" loc="shapes.ts:11-13"/>"#],
        ],
        "an implementor in the graph and one of a parent outside it each carry its span: {answers:?}"
    );
}
