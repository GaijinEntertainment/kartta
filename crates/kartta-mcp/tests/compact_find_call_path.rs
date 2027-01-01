//! The compact `find_call_path`, driven over stdio as an agent's client drives it.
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

use common::{Client, read_from, rooted};

/// A Go module whose command reaches a method through a closure and an interface, a second command with a function
/// of the same name, and a JavaScript call bound by the name alone.
fn services() -> tempfile::TempDir {
    common::tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "pkg/service.go",
            "package pkg\n\ntype Greeter interface {\n\tGreet(name string) string\n}\n\ntype Service struct{}\n\n\
             func New() *Service {\n\treturn &Service{}\n}\n\nfunc (s *Service) Greet(name string) string {\n\
             \treturn \"hi \" + name\n}\n\nfunc Use(g Greeter) {\n\tg.Greet(\"x\")\n}\n",
        ),
        (
            "cmd/app/main.go",
            "package main\n\nimport (\n\t\"fmt\"\n\t\"example.com/app/pkg\"\n)\n\nfunc main() {\n\ts := pkg.New()\n\
             \trun(s)\n\tfmt.Println(\"done\")\n}\n\nfunc run(s *pkg.Service) {\n\tdefer func() { pkg.Use(s) }()\n}\n",
        ),
        (
            "cmd/two/main.go",
            "package main\n\nfunc main() {\n\thelper()\n}\n\nfunc helper() {}\n",
        ),
        ("web/k.js", "export class K {\n  ping() {}\n}\n"),
        ("web/run.js", "export function go(x) {\n  x.ping();\n}\n"),
    ])
}

/// The compact `find_call_path` answer for `arguments` read from `root`, past the line that names it, with the root
/// spelled `<root>`.
fn path_of(client: &mut Client, root: &std::path::Path, arguments: &Value) -> String {
    let answer = client.call("find_call_path", arguments);
    assert!(!answer.is_error, "{}", answer.text);
    rooted(read_from(&answer.text, root), root)
}

#[test]
fn an_end_passed_over_on_the_line_of_the_one_searched_says_that_a_path_and_a_line_cannot_pick_it() {
    let tree = common::tree(&[(
        "a.js",
        "function one() { function twin() {} return twin(); } function two() { function twin() {} return twin(); }\n",
    )]);
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    for (end, arguments) in [
        ("to", json!({"from": "one", "to": "twin"})),
        ("from", json!({"from": "twin", "to": "one"})),
    ] {
        let answer = path_of(&mut client, tree.path(), &arguments);

        assert!(
            answer.ends_with(&format!(
                "\n{end} also names 1 definition not searched, none with more callers - pick one as {end}: \
                 twin@a.js:1\n\
                 \x20 a.js:1 twin (1 caller)\n\
                 \x20 a path and a line cannot tell the symbol answered from the candidate that has its qualified name \
                 and its line"
            )),
            "{answer}"
        );
    }
}

#[test]
fn the_pin_of_a_passed_over_end_picks_it_beside_a_method_of_its_name_on_its_line() {
    let tree = common::tree(&[(
        "a.js",
        "class A { run() {} } class B { run() {} }\nfunction one() {}\n",
    )]);
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let named = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "one", "to": "run"}),
    );
    let (_, rest) = (named.split_once("pick one as to: ")).expect("the answer offers a pin");
    let pin = rest.lines().next().expect("a pin");
    let pinned = path_of(&mut client, tree.path(), &json!({"from": "one", "to": pin}));

    assert_eq!(pin, "B.run@a.js:1");
    assert_eq!(
        [named.lines().next(), pinned.lines().next()],
        [
            Some("no chain within 12 calls from a.js:2 one to a.js:1 A.run"),
            Some("no chain within 12 calls from a.js:2 one to a.js:1 B.run"),
        ]
    );
}

#[test]
fn a_chain_lists_each_hop_with_its_calling_line_and_the_definitions_passed_over() {
    let tree = services();
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let answer = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "main", "to": "Greet"}),
    );

    assert_eq!(
        answer,
        "reached in 3 calls:\n\
         cmd/app/main.go:8-12 main.main\n  10: run(s)\n\
         cmd/app/main.go:14-16 main.run\n  15 [closure]: defer func() { pkg.Use(s) }()\n\
         pkg/service.go:17-19 pkg.Use\n  18: g.Greet(\"x\")\n\
         pkg/service.go:4 pkg.Greeter.Greet\n\
         from also names 1 definition not searched, none with more callers - pick one as from: \
         main.main@cmd/two/main.go:3\n\
         \x20 cmd/two/main.go:3-5 main.main (0 callers)\n\
         to also names 1 definition not searched, none with more callers - pick one as to: \
         pkg.Service.Greet@pkg/service.go:13\n\
         \x20 pkg/service.go:13-15 pkg.Service.Greet (0 callers)\n\
         marks: closure = made inside a closure, which runs when it is called, not when the function runs"
    );
}

#[test]
fn a_hop_names_the_type_outside_the_graph_its_call_is_made_on() {
    let tree = common::tree(&[(
        "app.php",
        "<?php\nuse Psr\\Log\\LoggerInterface;\nclass FileLogger implements LoggerInterface {\n    \
         function error() {}\n}\nfunction run(LoggerInterface $log) { $log->error(); }\n",
    )]);
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let answer = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "run", "to": "FileLogger::error"}),
    );

    assert_eq!(
        answer,
        "reached in 1 call:\napp.php:6 run\n\
         \x20 6 [through outside type Psr\\Log\\LoggerInterface]: function run(LoggerInterface $log) \
         { $log->error(); }\n\
         app.php:4 FileLogger::error\n\
         marks: through outside type = the call is made on a value of the named type, which the graph does not hold, \
         so another implementation may run"
    );
}

#[test]
fn a_hop_marks_a_call_bound_through_an_interface_or_loosely_and_the_legend_names_each_mark_once() {
    let tree = services();
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let through = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "main@cmd/app/", "to": "Greet@pkg/service.go:13"}),
    );
    let loose = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "go", "to": "ping"}),
    );

    assert_eq!(
        through,
        "reached in 3 calls:\n\
         cmd/app/main.go:8-12 main.main\n  10: run(s)\n\
         cmd/app/main.go:14-16 main.run\n  15 [closure]: defer func() { pkg.Use(s) }()\n\
         pkg/service.go:17-19 pkg.Use\n  18 [through pkg.Greeter.Greet]: g.Greet(\"x\")\n\
         pkg/service.go:13-15 pkg.Service.Greet\n\
         marks: through = the call binds the named interface, trait or base-class method, or Go field of function \
         type, so another implementation may run; closure = made inside a closure, which runs when it is called, not \
         when the function runs"
    );
    assert_eq!(
        loose,
        "reached in 1 call:\nweb/run.js:1-3 go\n  2 [likely]: x.ping();\nweb/k.js:2 K.ping\n\
         marks: likely = bound by the module layout, to a definition a macro writes, to the overload the argument \
         count leaves, or by a name only one function carries"
    );
}

#[test]
fn an_end_a_bare_name_names_is_its_most_called_definition_whatever_its_qualified_name() {
    let tree = common::tree(&[
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        (
            "src/lib.rs",
            "pub struct Limits;\n\nimpl Limits {\n    pub fn new() -> Self {\n        setup();\n        Limits\n\
             \x20   }\n}\n\nfn setup() {}\n\npub fn one() -> Limits {\n    Limits::new()\n}\n\n\
             pub fn two() -> Limits {\n    Limits::new()\n}\n",
        ),
        ("fixtures/other.rs", "pub fn new() {}\n"),
    ]);
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let answer = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "new", "to": "setup"}),
    );

    assert_eq!(
        answer,
        "reached in 1 call:\nsrc/lib.rs:4-7 Limits::new\n  5: setup();\nsrc/lib.rs:10 setup\n\
         from also names 1 definition not searched, none with more callers - pick one as from: \
         new@fixtures/other.rs:1\n\
         \x20 fixtures/other.rs:1 new (0 callers)"
    );
}

#[test]
fn a_chain_of_twelve_calls_is_found_and_one_of_thirteen_is_not() {
    let mut code = String::from("package app\n\n");
    for at in 0..13 {
        let _ = write!(code, "func f{at}() {{\n\tf{}()\n}}\n\n", at + 1);
    }
    code.push_str("func f13() {}\n");
    let tree = common::tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        ("a.go", &code),
    ]);
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let twelve = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "f1", "to": "f13"}),
    );
    let thirteen = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "f0", "to": "f13"}),
    );

    assert!(twelve.starts_with("reached in 12 calls:\n"), "{twelve}");
    assert!(
        twelve.ends_with("\n  52: f13()\na.go:55 app.f13"),
        "{twelve}"
    );
    assert_eq!(
        thirteen,
        "no chain within 12 calls from a.go:3-5 app.f0 to a.go:55 app.f13\n\
         12 functions reach app.f13 within 12 calls\n\
         1 caller 12 calls from the reached function were not searched further - a longer chain can pass through \
         them\n\
         app.f0 reaches 12 functions within 12 calls, and every call on the way binds a function the graph holds"
    );
}

#[test]
fn a_name_at_a_path_picks_one_definition_however_the_path_is_spelled() {
    let tree = services();
    let mut client = Client::serving(Some("compact"), &[tree.path()]);
    let absolute = format!("main@{}/cmd/two/main.go:3", tree.path().display());
    let native = tree.path().join("cmd").join("two").join("main.go");
    let native = format!("main@{}:3", native.display());

    let answers: Vec<String> = [
        "main@cmd/two/main.go",
        "main@./cmd/two/",
        "main@cmd/two/main.go:3-5",
        &absolute,
        &native,
    ]
    .into_iter()
    .map(|from| {
        path_of(
            &mut client,
            tree.path(),
            &json!({"from": from, "to": "helper"}),
        )
    })
    .collect();

    for answer in &answers {
        assert_eq!(
            answer,
            "reached in 1 call:\ncmd/two/main.go:3-5 main.main\n  4: helper()\ncmd/two/main.go:7 main.helper"
        );
    }
}

#[test]
fn a_miss_says_how_far_the_search_went_and_each_call_it_could_not_follow() {
    let tree = services();
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let unfollowed = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "main@cmd/app/", "to": "helper"}),
    );
    let callless = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "Greet@pkg/service.go:4", "to": "New"}),
    );
    let bound = path_of(
        &mut client,
        tree.path(),
        &json!({"source": "run", "target": "New"}),
    );
    let same = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "helper", "to": "helper"}),
    );

    assert_eq!(
        unfollowed,
        "no chain within 12 calls from cmd/app/main.go:8-12 main.main to cmd/two/main.go:7 main.helper\n\
         1 function reaches main.helper within 12 calls\n\
         main.main reaches 5 functions within 12 calls; 1 call on the way binds nothing the graph holds, and none of \
         them names several definitions it could pick from"
    );
    assert_eq!(
        callless,
        "no chain within 12 calls from pkg/service.go:4 pkg.Greeter.Greet to pkg/service.go:9-11 pkg.New\n\
         1 function reaches pkg.New within 12 calls\n\
         pkg.Greeter.Greet makes no call"
    );
    assert_eq!(
        bound,
        "no chain within 12 calls from cmd/app/main.go:14-16 main.run to pkg/service.go:9-11 pkg.New\n\
         1 function reaches pkg.New within 12 calls\n\
         main.run reaches 3 functions within 12 calls, and every call on the way binds a function the graph holds"
    );
    assert_eq!(
        same,
        "from and to are one definition: cmd/two/main.go:7 main.helper"
    );
}

#[test]
fn a_miss_lists_the_calls_on_the_way_that_name_several_definitions_and_pick_none() {
    let calls = "  x.ping();\n".repeat(21);
    let run = format!(
        "export function go(x) {{\n{calls}  console.log(x);\n}}\n\nexport function far() {{}}\n"
    );
    let tree = common::tree(&[
        ("k.js", "export class K {\n  ping() {}\n}\n"),
        ("j.js", "export class J {\n  ping() {}\n}\n"),
        ("run.js", &run),
    ]);
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let answer = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "go", "to": "far"}),
    );

    let mut listed = String::new();
    for line in 2..22 {
        let _ = write!(listed, "\n  run.js:{line} ping");
    }
    assert_eq!(
        answer,
        format!(
            "no chain within 12 calls from run.js:1-24 go to run.js:26 far\n\
             far has no caller the graph binds\n\
             go reaches 0 functions within 12 calls; 22 calls on the way bind nothing the graph holds, and 21 of them \
             name several definitions and pick none, where a chain can pass:{listed}\n  and 1 more"
        )
    );
}

#[test]
fn an_end_that_selects_no_function_names_what_its_name_names_instead() {
    let tree = services();
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let misspelled = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "Gret", "to": "main"}),
    );
    let outside = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "main@pkg/", "to": "Greet"}),
    );
    let off_line = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "main@cmd/app/main.go:3", "to": "Greet"}),
    );
    let unheld = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "main", "to": "Greet@gone/x.go"}),
    );

    assert_eq!(
        misspelled,
        "from \"Gret\" selects no function: no definition of that name - those one edit from it:\n\
         \x20 pkg/service.go:4 pkg.Greeter.Greet (method)\n\
         \x20 pkg/service.go:13-15 pkg.Service.Greet (method)"
    );
    assert_eq!(
        outside,
        "from \"main\" selects no function: none in pkg/ - 2 definitions are elsewhere:\n\
         \x20 cmd/app/main.go:8-12 main.main (function)\n\
         \x20 cmd/two/main.go:3-5 main.main (function)"
    );
    assert_eq!(
        off_line,
        "from \"main\" selects no function: none in cmd/app/main.go starts on line 3 - 2 definitions are \
         elsewhere:\n\
         \x20 cmd/app/main.go:8-12 main.main (function)\n\
         \x20 cmd/two/main.go:3-5 main.main (function)"
    );
    assert_eq!(
        unheld,
        "to Greet: no indexed path starts with \"gone/x.go\" - the index holds no ignored path unless git \
         tracks it, nor one made since it last read the tree; no indexed path is near it"
    );
}

#[test]
fn a_call_that_lacks_an_end_or_names_an_unknown_language_answers_a_line_not_an_error() {
    let tree = services();
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let missing = client.answer("find_call_path", &json!({"from": "main", "to": "@pkg/"}));
    let unknown = client.answer(
        "find_call_path",
        &json!({"from": "main", "to": "Greet", "language": ["Go", "nut"]}),
    );
    let long = client.answer(
        "find_call_path",
        &json!({"from": "main", "to": "Greet", "language": "x".repeat(5000)}),
    );
    let filtered = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "go", "to": "ping", "lang": "[\"GO\"]"}),
    );

    assert_eq!(
        missing,
        "find_call_path needs from and to: each a function's name, as main or Service.Greet, or Name@path, or \
         Name@path:line, to pick one of several definitions"
    );
    assert!(
        unknown.starts_with("unknown language \"nut\"; valid: go, cpp,"),
        "{unknown}"
    );
    assert!(
        long.starts_with(&format!(
            "unknown language \"{}…\"; valid: go, cpp,",
            "x".repeat(200)
        )),
        "{} bytes",
        long.len()
    );
    assert_eq!(
        filtered,
        "from \"go\" selects no function: no definition of that name, nor one near it\n\
         to \"ping\" selects no function: no definition of that name, nor one near it"
    );
}

#[test]
fn a_long_calling_line_is_cut_and_counts_what_it_left_out() {
    let call = format!("\tlong({})\n", "1 + ".repeat(60) + "1");
    let tree = common::tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "a.go",
            &format!("package app\n\nfunc caller() {{\n{call}}}\n\nfunc long(n int) {{}}\n"),
        ),
    ]);
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let answer = path_of(
        &mut client,
        tree.path(),
        &json!({"from": "caller", "to": "long"}),
    );

    let line = call.trim_end();
    assert_eq!(
        answer,
        format!(
            "reached in 1 call:\na.go:3-5 app.caller\n  4: {} [... omitted {} bytes]\na.go:7 app.long",
            line[..200].trim(),
            line.len() - 200
        )
    );
}

#[test]
fn a_function_in_another_repository_answers_for_it_under_its_name() {
    let launch = services();
    let other = common::tree(&[
        (".git", "gitdir: /elsewhere\n"),
        ("go.mod", "module example.com/lib\n\ngo 1.22\n"),
        (
            "lib.go",
            "package lib\n\nfunc A() {\n\tB()\n}\n\nfunc B() {}\n",
        ),
    ]);
    let mut client = Client::serving(Some("compact"), &[launch.path()]);

    let answer = path_of(
        &mut client,
        other.path(),
        &json!({"from": format!("A@{}/lib.go", other.path().display()), "to": "B"}),
    );

    assert_eq!(
        answer,
        "reached in 1 call:\nlib.go:3-5 lib.A\n  4: B()\nlib.go:7 lib.B"
    );
}
