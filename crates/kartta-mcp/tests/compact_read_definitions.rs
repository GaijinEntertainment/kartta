//! The compact `read_definitions`, driven over stdio as an agent's client drives it.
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
use std::path::Path;

use serde_json::{Value, json};

use common::{Client, go_module, read_from, rooted, tree};

/// The most bytes a compact `read_definitions` answer takes.
const ANSWER_BYTES: usize = 40_000;

/// The line that ends an answer showing a line cut at 1,024 bytes.
const LINE_CUT: &str = "(a line marked [... omitted N bytes] shows at most 1024 of its bytes, and no excerpt shows it \
                        whole: grep shows up to 1024 bytes around each pattern's first match on a line)";

/// The server with `arguments`, serving the compact set.
fn compact(arguments: &[&Path]) -> Client {
    Client::serving(Some("compact"), arguments)
}

/// The text `read_definitions` answers `arguments` with past its repository line, the fixture's root spelled `<root>`;
/// a tool error or a missing repository line fails.
fn read(client: &mut Client, root: &Path, arguments: &Value) -> String {
    let answer = client.call("read_definitions", arguments);
    assert!(!answer.is_error, "{}", answer.text);
    rooted(read_from(&answer.text, root), root)
}

/// A Go module whose five packages each define a `Run`, and a file that defines a `Close` on two types.
fn namesakes() -> tempfile::TempDir {
    let runs: Vec<(String, String)> = ["a", "b", "c", "d", "e"]
        .iter()
        .enumerate()
        .map(|(at, package)| {
            (
                format!("{package}/run.go"),
                format!("package {package}\n\n// Run runs {package}.\nfunc Run() int {{\n\treturn {at}\n}}\n"),
            )
        })
        .collect();
    let mut files: Vec<(&str, &str)> = runs
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    files.push(("go.mod", "module example.com/app\n\ngo 1.22\n"));
    files.push((
        "pkg/two.go",
        "package pkg\n\ntype A struct{}\n\nfunc (A) Close() {}\n\ntype B struct{}\n\nfunc (B) Close() {}\n",
    ));
    tree(&files)
}

/// The section of the `Run` of `package`, numbered `at`, as `namesakes` writes it.
fn run_of(package: &str, at: usize) -> String {
    format!(
        "{package}/run.go:4-6 (go func {package}.Run)\n3\t// Run runs {package}.\n4\tfunc Run() int {{\n5\t\treturn \
         {at}\n6\t}}"
    )
}

#[test]
fn a_list_of_names_answers_each_definition_under_its_place_with_the_files_own_lines() {
    let tree = go_module();
    let mut client = compact(&[tree.path()]);

    let answer = read(
        &mut client,
        tree.path(),
        &json!({"names": ["Greet", "New"]}),
    );

    assert_eq!(
        answer,
        "pkg/service.go:12-14 (go method pkg.Service.Greet)\n11\t// Greet greets name.\n\
         12\tfunc (s *Service) Greet(name string) string {\n13\t\treturn \"hi \" + name\n14\t}\n\n\
         pkg/service.go:7-9 (go func pkg.New)\n6\t// New builds a Service.\n7\tfunc New() *Service {\n\
         8\t\treturn &Service{}\n9\t}"
    );
}

#[test]
fn a_name_read_with_the_other_separator_names_the_reading() {
    let tree = go_module();
    let mut client = compact(&[tree.path()]);

    let answer = read(
        &mut client,
        tree.path(),
        &json!({"names": "Service::Greet"}),
    );

    assert_eq!(
        answer,
        "== Service::Greet (read as Service.Greet): 1 definition\n\
         pkg/service.go:12-14 (go method pkg.Service.Greet)\n11\t// Greet greets name.\n\
         12\tfunc (s *Service) Greet(name string) string {\n13\t\treturn \"hi \" + name\n14\t}"
    );
}

#[test]
fn a_name_several_definitions_carry_shows_the_first_three_and_places_the_rest() {
    let tree = namesakes();
    let mut client = compact(&[tree.path()]);

    let answer = read(&mut client, tree.path(), &json!({"names": "Run"}));

    assert_eq!(
        answer,
        format!(
            "== Run: 5 definitions, the first 3 shown\n{}\n\n{}\n\n{}\n\nthe other 2:\n\
             \x20 d/run.go:4-6 (go func d.Run)\n  e/run.go:4-6 (go func e.Run)",
            run_of("a", 0),
            run_of("b", 1),
            run_of("c", 2)
        )
    );
}

#[test]
fn a_name_of_many_definitions_places_twenty_and_counts_the_rest() {
    let runs: Vec<(String, String)> = (0..25)
        .map(|at| {
            (
                format!("p{at:02}/run.go"),
                format!("package p{at:02}\n\nfunc Run() {{}}\n"),
            )
        })
        .collect();
    let files: Vec<(&str, &str)> = runs
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let tree = tree(&files);
    let mut client = compact(&[tree.path()]);

    let answer = read(&mut client, tree.path(), &json!({"names": "Run"}));

    let (head, places) = answer
        .split_once("\n\n20 of the other 22:\n")
        .expect("a placed list");
    assert!(
        head.starts_with("== Run: 25 definitions, the first 3 shown\n"),
        "{head}"
    );
    assert_eq!(places.lines().count(), 20, "{places}");
    assert!(
        places.starts_with("  p03/run.go:3 (go func p03.Run)\n"),
        "{places}"
    );
    assert!(
        places.ends_with("  p22/run.go:3 (go func p22.Run)"),
        "{places}"
    );
}

#[test]
fn the_places_of_a_name_stop_at_their_byte_bound_and_count_the_rest() {
    let deep = "d".repeat(150);
    let runs: Vec<(String, String)> = (0..25)
        .map(|at| {
            (
                format!("{deep}{at:02}/{deep}/run.go"),
                format!("package p{at:02}\n\nfunc Run() {{}}\n"),
            )
        })
        .collect();
    let mut files: Vec<(&str, &str)> = runs
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    files.push(("go.mod", "module example.com/app\n\ngo 1.22\n"));
    let tree = tree(&files);
    let mut client = compact(&[tree.path()]);

    let answer = read(&mut client, tree.path(), &json!({"names": "Run"}));

    let (_, list) = answer.rsplit_once("\n\n").expect("a list of places");
    let (heading, places) = list.split_once('\n').expect("a heading");
    let listed = places.lines().count();
    assert_eq!(heading, format!("{listed} of the other 22:"), "{answer}");
    assert!((1..20).contains(&listed), "{answer}");
    assert!(places.len() < 2_000, "{answer}");
}

#[test]
fn a_path_after_the_name_picks_a_file_or_a_directory_and_a_line_one_definition_in_it() {
    let tree = namesakes();
    let mut client = compact(&[tree.path()]);
    let absolute = tree.path().join("e").join("run.go");

    let in_file = read(&mut client, tree.path(), &json!({"names": "Run@d/run.go"}));
    let in_dir = read(
        &mut client,
        tree.path(),
        &json!({"names": "Run", "path": "a"}),
    );
    let spelled = read(
        &mut client,
        tree.path(),
        &json!({"names": format!("Run@{}:4", absolute.display())}),
    );
    let on_line = read(
        &mut client,
        tree.path(),
        &json!({"names": "Close@pkg/two.go:9"}),
    );
    let off_line = read(
        &mut client,
        tree.path(),
        &json!({"names": "Close@pkg/two.go:4"}),
    );

    assert_eq!(in_file, run_of("d", 3));
    assert_eq!(in_dir, run_of("a", 0));
    assert_eq!(spelled, run_of("e", 4));
    assert_eq!(
        on_line,
        "pkg/two.go:9 (go method pkg.B.Close)\n9\tfunc (B) Close() {}"
    );
    assert_eq!(
        off_line,
        "== Close@pkg/two.go:4: no definition starts on line 4 of pkg/two.go; 2 start elsewhere:\n\
         \x20 pkg/two.go:5 (go method pkg.A.Close)\n  pkg/two.go:9 (go method pkg.B.Close)"
    );
}

#[test]
fn a_file_path_answers_its_outline_and_a_directory_says_how_to_ask_for_it() {
    let tree = go_module();
    let mut client = compact(&[tree.path()]);
    let outline = "== pkg/service.go (go): 3 definitions\n4 struct pkg.Service\n7-9 func New() *Service\n\
                   12-14 func (s *Service) Greet(name string) string - in Service\n\n\
                   (the go graph records no embedded field - grep for one)";

    let named = read(
        &mut client,
        tree.path(),
        &json!({"names": "pkg/service.go"}),
    );
    let alone = read(&mut client, tree.path(), &json!({"file": "pkg/service.go"}));
    let absolute = read(
        &mut client,
        tree.path(),
        &json!({"names": [tree.path().join("pkg").join("service.go")]}),
    );
    let dir = read(&mut client, tree.path(), &json!({"names": "pkg/"}));

    assert_eq!(named, outline);
    assert_eq!(alone, outline);
    assert_eq!(absolute, outline);
    assert_eq!(
        dir,
        "pkg/: a directory - pass it as path, or as Name@pkg/, with the names it defines"
    );
}

#[test]
fn an_outline_counts_the_locals_of_a_function_and_lists_none_of_them() {
    let tree = tree(&[(
        "e.go",
        "package e\n\nconst Top = 1\n\nfunc f() int {\n\tconst y = 2\n\tvar z = 3\n\treturn y + z\n}\n",
    )]);
    let mut client = compact(&[tree.path()]);

    let answer = read(&mut client, tree.path(), &json!({"names": "e.go"}));

    assert_eq!(
        answer,
        "== e.go (go): 4 definitions, 2 locals inside functions not listed\n3 const e.Top\n5-9 func f() int\n\n\
         (the go graph records no embedded field - grep for one)"
    );
}

#[test]
fn an_outline_that_lists_nothing_says_whether_the_file_is_empty_unread_or_unsettled() {
    let tree = tree(&[
        ("empty.das", ""),
        ("comment.das", "// nothing here yet\n"),
        (
            "broken.das",
            "options gen2\n\ndef total_sides(shapes : array<int> : int {\n  return length(shapes)\n\ndef other( {\n",
        ),
        (
            "first_generation.das",
            "require math\n\nstruct Shape\n  sides : int\n\ndef total(shape : Shape) : int\n  return shape.sides\n",
        ),
        (
            "second_generation.das",
            "options gen2\nrequire math\n\nstruct Shape {\n  sides : int\n}\n",
        ),
    ]);
    let mut client = compact(&[tree.path()]);

    let answer = read(
        &mut client,
        tree.path(),
        &json!({"names": ["empty.das", "comment.das", "broken.das", "first_generation.das", "second_generation.das"]}),
    );

    assert_eq!(
        answer,
        "== empty.das (daslang): the file is empty\n\n\
         == comment.das (daslang): not read - it does not opt into `options gen2`, and kartta reads no other daslang \
         syntax; grep finds its text\n\n\
         == broken.das (daslang): no definitions - its language found none in it, or could not parse it\n\n\
         == first_generation.das (daslang): not read - it does not opt into `options gen2`, and kartta reads no other \
         daslang syntax; grep finds its text\n\n\
         == second_generation.das (daslang): 2 definitions\n4-6 struct Shape\n5 field Shape.sides"
    );
}

#[test]
fn a_miss_answers_the_nearest_names_and_names_no_tool() {
    let tree = go_module();
    let mut client = compact(&[tree.path()]);

    let answer = read(
        &mut client,
        tree.path(),
        &json!({"names": ["Gret", "Greet@cmd/", "Zzzzzzzzzz"], "path": "."}),
    );

    assert_eq!(
        answer,
        "== Gret: no definition; 1 name one edit from it:\n  pkg/service.go:12-14 (go method pkg.Service.Greet)\n\n\
         == Greet@cmd/: no definition under cmd/; 1 elsewhere:\n\
         \x20 pkg/service.go:12-14 (go method pkg.Service.Greet)\n\n\
         == Zzzzzzzzzz: no definition, and no name near it"
    );
}

#[test]
fn an_answer_past_its_budget_cuts_each_long_body_in_proportion_to_its_size_and_counts_what_it_left_out()
 {
    let padding = "\tx = x + 1 // a line long enough to fill the budget fast\n";
    let big = format!(
        "package p\n\nfunc Big(x int) int {{\n{}\treturn x\n}}\n",
        padding.repeat(3000)
    );
    let small = format!(
        "package p\n\nfunc Small(x int) int {{\n{}\treturn x\n}}\n",
        padding.repeat(1000)
    );
    let tiny = "package p\n\nfunc Tiny() int {\n\treturn 1\n}\n";
    let tree = tree(&[("big.go", &big), ("small.go", &small), ("tiny.go", tiny)]);
    let mut client = compact(&[tree.path()]);

    let answer = read(
        &mut client,
        tree.path(),
        &json!({"names": ["Big", "Small", "Tiny"]}),
    );

    let (big, rest) = answer.split_once("\n\n").expect("three sections");
    let (small, tiny) = rest.split_once("\n\n").expect("three sections");
    let shown = |section: &str| {
        section
            .lines()
            .filter(|line| line.contains("\tx = x + 1"))
            .count()
    };
    let (big_shown, small_shown) = (shown(big), shown(small));
    assert!(answer.len() <= ANSWER_BYTES, "{} bytes", answer.len());
    assert!(answer.len() > ANSWER_BYTES - 200, "{} bytes", answer.len());
    assert!(
        big.ends_with(&format!(
            "\n({} lines left out: {}-3005)",
            3005 - big_shown - 3,
            big_shown + 4
        )),
        "{}",
        &big[big.len() - 200..]
    );
    assert!(
        small.ends_with(&format!(
            "\n({} lines left out: {}-1005)",
            1005 - small_shown - 3,
            small_shown + 4
        )),
        "{}",
        &small[small.len() - 200..]
    );
    assert!(
        (big_shown + 3).abs_diff(3 * (small_shown + 3)) <= 6,
        "{big_shown} lines of the big body against {small_shown} of the small"
    );
    assert_eq!(
        tiny,
        "tiny.go:3-5 (go func p.Tiny)\n3\tfunc Tiny() int {\n4\t\treturn 1\n5\t}"
    );
}

#[test]
fn language_keeps_the_namesakes_of_that_language_alone() {
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        ("run.go", "package app\n\nfunc Run() {}\n"),
        ("run.py", "def Run():\n    pass\n"),
    ]);
    let mut client = compact(&[tree.path()]);

    let both = read(&mut client, tree.path(), &json!({"names": "Run"}));
    let python = read(
        &mut client,
        tree.path(),
        &json!({"names": "Run", "language": "python"}),
    );

    assert!(both.starts_with("== Run: 2 definitions\n"), "{both}");
    assert_eq!(
        python,
        "run.py:1-2 (python func run.Run)\n1\tdef Run():\n2\t    pass"
    );
}

#[test]
fn a_doc_comment_past_the_line_cap_counts_the_head_it_left_out() {
    let mut text = String::from("package pkg\n\n");
    for _ in 0..14_000 {
        text.push_str("// d\n");
    }
    text.push_str("func Long() {}\n");
    let tree = tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        ("pkg/long.go", &text),
    ]);
    let mut client = compact(&[tree.path()]);

    let answer = read(&mut client, tree.path(), &json!({"names": "Long"}));

    assert!(
        answer.starts_with(
            "pkg/long.go:14003 (go func pkg.Long)\n(668 lines left out: 3-670)\n671\t// d\n"
        ),
        "{}",
        &answer[..answer.len().min(300)]
    );
}

#[test]
fn an_outline_past_the_budget_counts_the_definitions_it_left_out() {
    let mut constants = String::new();
    for at in 0..4000 {
        let _ = writeln!(constants, "const C{at} = {at}");
    }
    let tree = tree(&[("c.go", &format!("package p\n\n{constants}"))]);
    let mut client = compact(&[tree.path()]);

    let whole = read(&mut client, tree.path(), &json!({"names": "c.go"}));
    let answer = whole
        .strip_suffix("\n\n(the go graph records no embedded field - grep for one)")
        .expect("the line on the kinds left out ends the answer");

    let listed = answer
        .lines()
        .filter(|line| line.contains(" const p.C"))
        .count();
    assert!(answer.len() <= ANSWER_BYTES, "{} bytes", answer.len());
    assert!(whole.len() > ANSWER_BYTES, "{} bytes", whole.len());
    assert!(
        answer.starts_with("== c.go (go): 4000 definitions\n3 const p.C0\n"),
        "{}",
        &answer[..200]
    );
    assert!(
        answer.ends_with(&format!(
            "\n({} definitions left out, from line {})",
            4000 - listed,
            listed + 3
        )),
        "{}",
        &answer[answer.len() - 200..]
    );
}

#[test]
fn a_call_lenient_in_its_arguments_answers_a_line_for_what_it_lacks() {
    let tree = go_module();
    let mut client = compact(&[tree.path()]);
    let mut names = vec!["New"; 10];
    names.extend(["Greet", "Service"]);

    let nothing = client.call("read_definitions", &json!({})).text;
    let unknown = client
        .call(
            "read_definitions",
            &json!({"names": "New", "language": "nut"}),
        )
        .text;
    let unknown_long = client
        .call(
            "read_definitions",
            &json!({"names": "New", "language": "n".repeat(300)}),
        )
        .text;
    let spelled = read(
        &mut client,
        tree.path(),
        &json!({"symbols": "[\"New\"]", "lang": "Go"}),
    );
    let past = read(&mut client, tree.path(), &json!({"names": names}));
    let long = read(&mut client, tree.path(), &json!({"names": "Ä".repeat(101)}));
    let far = read(
        &mut client,
        tree.path(),
        &json!({"names": format!("New@{}", "d/".repeat(150))}),
    );

    assert_eq!(
        nothing,
        "read_definitions needs names: symbol names, Name@path, or a file path for its outline"
    );
    assert!(
        unknown.starts_with("unknown language \"nut\"; valid: go, "),
        "{unknown}"
    );
    assert!(
        unknown_long.starts_with(&format!(
            "unknown language \"{}…\"; valid: go, ",
            "n".repeat(200)
        )),
        "{unknown_long}"
    );
    assert!(
        spelled.starts_with("pkg/service.go:7-9 (go func pkg.New)\n"),
        "{spelled}"
    );
    assert!(
        past.ends_with("\n\n(2 names left out - call again with them: \"Greet\", \"Service\")"),
        "{past}"
    );
    assert!(
        long.starts_with(&format!("== {}…: no definition", "Ä".repeat(100))),
        "{long}"
    );
    assert_eq!(
        far,
        format!(
            "{}…: nothing is indexed at {}…",
            &format!("New@{}", "d/".repeat(150))[..200],
            &"d/".repeat(150)[..200]
        )
    );
}

#[test]
fn an_answer_that_shows_a_cut_line_ends_with_what_shows_the_rest_of_it() {
    let source = format!(
        "package p\n\nfunc Long() string {{\n\treturn \"{}\"\n}}\n",
        "x".repeat(2000)
    );
    let tree = tree(&[("long.go", &source)]);
    let mut client = compact(&[tree.path()]);

    let answer = read(&mut client, tree.path(), &json!({"names": "Long"}));

    assert_eq!(
        answer,
        format!(
            "long.go:3-5 (go func p.Long)\n3\tfunc Long() string {{\n4\t\treturn \"{} [... omitted 986 \
             bytes]\n5\t}}\n\n{LINE_CUT}",
            "x".repeat(1015)
        )
    );
}

#[test]
fn an_answer_whose_budget_left_out_each_cut_line_names_no_way_past_one() {
    let source = format!(
        "package p\n\nfunc Long(x int) string {{\n{}\treturn \"{}\"\n}}\n",
        "\tx = x + 1 // a line long enough to fill the budget fast\n".repeat(3000),
        "x".repeat(2000)
    );
    let tree = tree(&[("long.go", &source)]);
    let mut client = compact(&[tree.path()]);

    let answer = read(&mut client, tree.path(), &json!({"names": "Long"}));

    assert!(answer.contains("lines left out"), "{answer}");
    assert!(!answer.contains("omitted"), "{answer}");
}
