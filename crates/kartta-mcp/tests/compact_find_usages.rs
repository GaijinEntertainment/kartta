//! `find_usages` of the compact set, served under `KARTTA_TOOLS=compact`, driven over stdio as an agent's client drives
//! it.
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

use std::fmt::Write as _;
use std::path::Path;

use serde_json::{Value, json};

use common::{AN_INCLUDE_TWO_HEADERS_MATCH, Client, read_from, rooted, tree};

/// A Go module: an interface, a type that implements it by its methods, a constructor and a method, and a command
/// that calls them, one call in a closure and one through the interface, with a test that calls the command's
/// function.
fn module() -> tempfile::TempDir {
    tree(&[
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "pkg/service.go",
            "package pkg\n\n// Greeter greets.\ntype Greeter interface {\n\tGreet(name string) string\n}\n\n\
             // Service greets.\ntype Service struct {\n\tCount int\n}\n\n// New builds a Service.\n\
             func New() *Service {\n\treturn &Service{}\n}\n\n// Greet greets name.\n\
             func (s *Service) Greet(name string) string {\n\ts.Count++\n\treturn \"hi \" + name\n}\n",
        ),
        (
            "cmd/app/main.go",
            "package main\n\nimport \"example.com/app/pkg\"\n\nfunc main() {\n\ts := pkg.New()\n\trun(s)\n\
             \tvar g pkg.Greeter = s\n\tg.Greet(\"y\")\n\tgo func() {\n\t\ts.Greet(\"z\")\n\t}()\n}\n\n\
             func run(s *pkg.Service) {\n\ts.Greet(\"x\")\n}\n",
        ),
        (
            "cmd/app/main_test.go",
            "package main\n\nimport \"testing\"\n\nfunc TestRun(t *testing.T) {\n\trun(nil)\n}\n",
        ),
    ])
}

/// The server, launched on `root`, serving the compact set.
fn compact(root: &Path) -> Client {
    Client::serving(Some("compact"), &[root])
}

/// What `find_usages` answers for `arguments`, failing on a tool error.
fn usages(client: &mut Client, root: &Path, arguments: &Value) -> String {
    let answer = client.call("find_usages", arguments);
    assert!(
        !answer.is_error,
        "find_usages answered an error: {}",
        answer.text
    );
    read_from(&answer.text, root).to_owned()
}

#[test]
fn a_symbol_lists_each_place_that_calls_it_with_its_line_its_holder_and_its_marks() {
    let tree = module();
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "Greet"}));
    let run = usages(&mut client, tree.path(), &json!({"of": "run"}));

    assert_eq!(
        answer,
        "== pkg.Service.Greet (go method) pkg/service.go:19-22: 2 calls in 1 file\n\
         cmd/app/main.go\n\
         \x20 11: s.Greet(\"z\")  [call in a closure in main.main]\n\
         \x20 16: s.Greet(\"x\")  [call in main.run]\n\
         \n\
         == pkg.Greeter.Greet (go method) pkg/service.go:5: 1 call, 1 implementation in 2 files\n\
         cmd/app/main.go\n\
         \x20 9: g.Greet(\"y\")  [call in main.main]\n\
         pkg/service.go\n\
         \x20 19: func (s *Service) Greet(name string) string {  [implemented by pkg.Service.Greet]\n\
         a closure runs when it is called, not necessarily when the definition that holds it runs"
    );
    assert_eq!(
        run,
        "== main.run (go function) cmd/app/main.go:15-17: 2 calls in 2 files\n\
         cmd/app/main.go\n\
         \x20 7: run(s)  [call in main.main]\n\
         cmd/app/main_test.go [test]\n\
         \x20 6: run(nil)  [call in main.TestRun] ~package\n\
         ~package bound in the caller's package; unmarked bound exactly, and exact: true lists those alone"
    );
}

/// A TS/JS tree where a `require` reaches one of two `helper` definitions, and a call of `once` that no import names
/// binds its one definition.
fn imports() -> tempfile::TempDir {
    tree(&[
        (
            "a/util.ts",
            "export function helper(x: number): number {\n  return x + 1;\n}\n",
        ),
        (
            "b/util.ts",
            "export function helper(x: number): number {\n  return x + 2;\n}\n",
        ),
        (
            "c/once.ts",
            "export function once(): number {\n  return 1;\n}\n",
        ),
        (
            "main.ts",
            "const { helper } = require('./a/util');\n\nexport function run(x: number): number {\n  \
             return helper(x) + once();\n}\n\nexport function twice(x: number): number {\n  \
             return run(run(x));\n}\n",
        ),
    ])
}

#[test]
fn a_loosely_bound_use_is_marked_with_what_bound_it() {
    let tree = imports();
    let mut client = compact(tree.path());

    let answer = usages(
        &mut client,
        tree.path(),
        &json!({"of": ["helper@a/util.ts", "once"]}),
    );

    assert_eq!(
        answer,
        "== helper (jsts function) a/util.ts:1-3: 1 call in 1 file\n\
         main.ts\n\
         \x20 4: return helper(x) + once();  [call in run] ~import\n\
         \n\
         == once (jsts function) c/once.ts:1-3: 1 call in 1 file\n\
         main.ts\n\
         \x20 4: return helper(x) + once();  [call in run] ~unique\n\
         ~import bound through what the caller's file imports or includes, or to one of several overloads; \
         ~unique bound to its name's one definition; unmarked bound exactly, and exact: true lists those alone"
    );
}

#[test]
fn exact_lists_the_uses_bound_exactly_and_counts_the_ones_it_left_out() {
    let tree = imports();
    let mut client = compact(tree.path());

    let symbols = usages(
        &mut client,
        tree.path(),
        &json!({"of": ["helper@a/util.ts", "run"], "depth": 2, "exact": true}),
    );
    let file = usages(
        &mut client,
        tree.path(),
        &json!({"of": ["c/once.ts", "c/once.ts:1-3"], "exact": true}),
    );

    assert_eq!(
        symbols,
        "== helper (jsts function) a/util.ts:1-3: no bound use\n\
         exact left out 1 use bound loosely; a call without it lists every use\n\
         \n\
         == run (jsts function) main.ts:3-5: 1 call in 1 file\n\
         main.ts\n\
         \x20 8: return run(run(x));  [call in twice]",
        "the walk follows no loose call, so twice is no caller of helper"
    );
    assert_eq!(
        file,
        "== c/once.ts (jsts): 1 definition, used from 0 other files; imported or included by 0 files\n\
         the jsts graph counts the files whose import, export ... from, require or import() of a string resolves to \
         this file\n\
         exact left out 1 use bound loosely; a call without it lists every use\n\
         \n\
         == c/once.ts:1-3 (jsts): 1 definition overlaps; imported or included by 0 files\n\
         the jsts graph counts the files whose import, export ... from, require or import() of a string resolves to \
         this file\n\
         exact left out 1 use bound loosely; a call without it lists every use\n\
         -- once (function) c/once.ts:1-3: 0 direct callers; a change reaches 2 within 3 calls (1, 1 by level) in 1 \
         other file",
        "a span's reach counts every bound call"
    );
}

#[test]
fn the_schema_declares_exact_as_a_boolean() {
    let tree = imports();
    let mut client = compact(tree.path());

    let listed = client.request("tools/list", &json!({}));
    let tools = listed["tools"].as_array().expect("a tool list");
    let declared = (tools.iter())
        .find(|tool| tool["name"] == "find_usages")
        .map(|tool| &tool["inputSchema"]["properties"]["exact"]["type"]);

    assert_eq!(declared, Some(&json!("boolean")));
}

#[test]
fn a_type_lists_its_uses_as_a_type_and_its_implementors_and_a_field_its_writes() {
    let tree = module();
    let mut client = compact(tree.path());

    let answer = usages(
        &mut client,
        tree.path(),
        &json!({"of": ["Greeter", "Count"]}),
    );

    assert_eq!(
        answer,
        "== pkg.Greeter (go interface) pkg/service.go:4-6: 1 type use, 1 implementor in 2 files\n\
         cmd/app/main.go\n\
         \x20 8: var g pkg.Greeter = s  [type use in main.main]\n\
         pkg/service.go\n\
         \x20 9: type Service struct {  [implementor by its methods]\n\
         \n\
         == pkg.Service.Count (go field) pkg/service.go:10: 1 update in 1 file\n\
         pkg/service.go\n\
         \x20 20: s.Count++  [update in pkg.Service.Greet]"
    );
}

#[test]
fn a_python_abc_lists_a_class_registered_with_it_and_counts_those_outside_the_graph() {
    let tree = tree(&[
        (
            "p/abcs.py",
            "from abc import ABCMeta\nfrom _io import FileIO\n\n\
             class Sized(metaclass=ABCMeta):\n    pass\n\nclass Plain:\n    pass\n\nclass Sub(Sized):\n    pass\n\n\
             class Router:\n    def register(self, handler):\n        pass\n\nclass Handler:\n    pass\n\n\
             @Sized.register\nclass Decorated:\n    pass\n\ndef setup():\n    class Local:\n        pass\n    \
             Sized.register(Local)\n\nSized.register(Plain)\nSized.register(tuple)\nSized.register(FileIO)\n\
             Router.register(Handler)\n\nclass Deep:\n    pass\n\nSub.register(Deep)\n",
        ),
        ("p/pyio.py", "class FileIO:\n    pass\n"),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": ["Sized"]}));

    assert_eq!(
        answer,
        "== p.abcs.Sized (python class) p/abcs.py:4-5: 1 read, 1 type use, 5 implementors in 1 file; file-level code \
         of 1 file\n\
         p/abcs.py\n\
         \x20 7: class Plain:  [implementor by register]\n\
         \x20 10: class Sub(Sized):  [type use in p.abcs.Sub]\n\
         \x20 10: class Sub(Sized):  [implementor]\n\
         \x20 20: @Sized.register  [implementor by register]\n\
         \x20 25: class Local:  [implementor by register]\n\
         \x20 27: Sized.register(Local)  [read in p.abcs.setup]\n\
         \x20 34: class Deep:  [implementor by register, 2 parents away]\n\
         file-level code of 1 file uses it:\n\
         p/abcs.py\n\
         \x20 20: @Sized.register  [first use in file-level code]\n\
         2 registrations register classes that bind to no one type of the graph"
    );
}

#[test]
fn a_method_lists_the_methods_that_override_it_with_how_far_below_their_types_lie() {
    let tree = tree(&[(
        "shapes.py",
        "class Shape:\n    def area(self):\n        return 0\n\n\nclass Circle(Shape):\n    def area(self):\n        \
         return 1\n\n\nclass Ring(Circle):\n    def area(self):\n        return 2\n",
    )]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "Shape.area"}));

    assert_eq!(
        answer,
        "== shapes.Shape.area (python method) shapes.py:2-3: 2 overrides in 1 file\n\
         shapes.py\n\
         \x20 7: def area(self):  [overridden by shapes.Circle.area]\n\
         \x20 12: def area(self):  [overridden by shapes.Ring.area, 2 parents away]"
    );
}

#[test]
fn a_method_lists_the_calls_made_on_a_type_outside_the_graph_its_class_implements() {
    let tree = tree(&[(
        "app.php",
        "<?php\nuse Psr\\Log\\LoggerInterface;\nclass FileLogger implements LoggerInterface {\n    \
         function error() {}\n}\nfunction run(LoggerInterface $log) { $log->error(); }\n",
    )]);
    let mut client = compact(tree.path());

    let named = usages(
        &mut client,
        tree.path(),
        &json!({"of": "FileLogger::error"}),
    );

    assert_eq!(
        named,
        "== FileLogger::error (php method) app.php:4: 1 call in 1 file\n\
         app.php\n\
         \x20 6: function run(LoggerInterface $log) { $log->error(); }  \
         [call through outside type Psr\\Log\\LoggerInterface in run]"
    );
}

#[test]
fn a_csharp_property_lists_the_uses_that_reach_it_through_the_property_it_implements() {
    let tree = tree(&[
        (
            "Square.cs",
            "namespace Demo;\n\npublic class Square : IShape\n{\n    \
             public int Area => Compute();\n    int Compute() { return Area; }\n}\n",
        ),
        (
            "Box.cs",
            "namespace Demo;\n\npublic interface IShape { int Area { get; } }\n\npublic class Box\n{\n    \
             public int Through(IShape shape) => shape.Area;\n}\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let named = usages(&mut client, tree.path(), &json!({"of": "Demo.Square.Area"}));
    let edited = usages(&mut client, tree.path(), &json!({"of": "Square.cs:5"}));
    let file = usages(&mut client, tree.path(), &json!({"file": "Square.cs"}));

    assert_eq!(
        named,
        "== Demo.Square.Area (csharp field) Square.cs:5: 1 call, 1 read in 2 files\n\
         Box.cs\n\
         \x20 7: public int Through(IShape shape) => shape.Area;  [call through Demo.IShape.Area in Demo.Box.Through]\n\
         Square.cs\n\
         \x20 6: int Compute() { return Area; }  [read in Demo.Square.Compute]"
    );
    assert!(
        edited.contains("shape.Area;  [call through Demo.IShape.Area in Demo.Box.Through]\n"),
        "{edited}"
    );
    assert!(file.contains("call through Demo.IShape.Area"), "{file}");
}

#[test]
fn a_csharp_property_lists_more_uses_through_a_parent_than_a_walk_over_callers_reaches() {
    let users: Vec<String> = (0..510)
        .map(|at| format!("    public int Read{at}(IShape shape) => shape.Area;\n"))
        .collect();
    let users = users.concat();
    let tree = tree(&[(
        "Shapes.cs",
        &format!(
            "namespace Demo;\n\npublic interface IShape {{ int Area {{ get; }} }}\n\n\
             public class Square : IShape\n{{\n    public int Area => 1;\n}}\n\npublic class Box\n{{\n{users}}}\n"
        ),
    )]);
    let mut client = compact(tree.path());

    let named = usages(&mut client, tree.path(), &json!({"of": "Demo.Square.Area"}));

    assert!(
        named.starts_with("== Demo.Square.Area (csharp field) Shapes.cs:7: 510 calls in 1 file\n"),
        "{}",
        named.lines().next().unwrap_or_default()
    );
}

#[test]
fn a_trait_method_lists_the_methods_of_its_impls_as_implementations() {
    let tree = tree(&[(
        "src/lib.rs",
        "pub trait Shape {\n    fn area(&self) -> u32;\n}\n\npub struct Square;\n\nimpl Shape for Square {\n    \
         fn area(&self) -> u32 {\n        1\n    }\n}\n",
    )]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "Shape::area"}));

    assert_eq!(
        answer,
        "== Shape::area (rust method) src/lib.rs:2: 1 implementation in 1 file\n\
         src/lib.rs\n\
         \x20 8: fn area(&self) -> u32 {  [implemented by Square::area]"
    );
}

#[test]
fn a_method_counts_the_overrides_past_those_it_reads() {
    let mut source = String::from("class Base:\n    def run(self):\n        pass\n");
    for at in 0..=500 {
        let _ = write!(
            source,
            "\n\nclass Job{at}(Base):\n    def run(self):\n        pass\n"
        );
    }
    let tree = tree(&[("jobs.py", source.as_str())]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "Base.run"}));

    assert!(
        answer
            .starts_with("== jobs.Base.run (python method) jobs.py:2-3: 500 overrides in 1 file\n"),
        "{answer}"
    );
    assert!(
        answer.contains("\n1 more overriding or implementing methods not read"),
        "{answer}"
    );
}

#[test]
fn a_file_lists_the_users_of_every_definition_it_holds_from_the_other_files() {
    let tree = module();
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"file": "pkg/service.go"}));

    assert_eq!(
        answer,
        "== pkg/service.go (go): 6 definitions, used from 1 other file; imported or included by 1 file\n\
         the go graph counts the files whose import names this file's package, the same ones for every file of the \
         package and none for a _test.go file\n\
         cmd/app/main.go\n\
         \x20 6: s := pkg.New()  [call of New in main.main]\n\
         \x20 8: var g pkg.Greeter = s  [type use of Greeter in main.main]\n\
         \x20 9: g.Greet(\"y\")  [call of Greet in main.main]\n\
         \x20 11: s.Greet(\"z\")  [call of Greet in a closure in main.main]\n\
         \x20 15: func run(s *pkg.Service) {  [type use of Service in main.run]\n\
         \x20 16: s.Greet(\"x\")  [call of Greet in main.run]\n\
         a closure runs when it is called, not necessarily when the definition that holds it runs"
    );
}

#[test]
fn a_file_names_the_fields_whose_names_more_than_two_thousand_files_use_and_reads_none_of_their_users()
 {
    let header = "struct shared {\n  int wide;\n  int wider;\n  int limit;\n};\n";
    let all = "#include \"../lib/shared.h\"\n\
               int read_all(struct shared *s) { return s->wide + s->wider + s->limit; }\n";
    let both = "#include \"../lib/shared.h\"\nint read_both(struct shared *s) { return s->wide + s->wider; }\n";
    let wider =
        "#include \"../lib/shared.h\"\nint read_wider(struct shared *s) { return s->wider; }\n";
    let users: Vec<String> = (0..2_000).map(|at| format!("all/u{at}.c")).collect();
    let mut files = vec![
        ("lib/shared.h", header),
        ("app/both.c", both),
        ("app/wider.c", wider),
    ];
    files.extend(users.iter().map(|path| (path.as_str(), all)));
    let tree = tree(&files);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "lib/shared.h"}));
    let named = usages(&mut client, tree.path(), &json!({"of": "shared::wide"}));

    let lines: Vec<&str> = answer.lines().take(5).collect();
    assert_eq!(
        lines,
        [
            "== lib/shared.h (cpp): 4 definitions, used from 2000 other files; imported or included by 2002 files",
            "the cpp graph counts the files whose #include names this file, and none through a #include of a macro",
            "the users of 2 definitions whose names more than 2000 files use went unread, each with that count of \
             files: shared::wider 2002, shared::wide 2001; find_usages of one by name lists them",
            "the cpp graph records no use of a type where code names it as one, as a declaration, a signature or an \
             import, so grep finds those",
            "all/u0.c",
        ]
    );
    assert!(
        !answer.contains("[use of wide ") && !answer.contains("[use of wider "),
        "a name past the limit lists no use: {answer}"
    );
    assert!(
        answer.contains("[use of limit in read_all]"),
        "a name 2000 files use keeps its users: {answer}"
    );
    assert!(
        named.starts_with("== shared::wide (cpp field) lib/shared.h:2: 2001 reads in 2001 files\n"),
        "find_usages of a left-out field by name lists its users: {named}"
    );
}

#[test]
fn a_file_asked_past_the_first_depth_says_it_lists_direct_users_alone() {
    let tree = module();
    let mut client = compact(tree.path());
    let deeper = "depth 2 reaches no further for a file, which lists the direct users of each definition; \
                  find_usages of a function, a method or a macro by name follows its callers";

    let first = usages(&mut client, tree.path(), &json!({"of": "pkg/service.go"}));
    let second = usages(
        &mut client,
        tree.path(),
        &json!({"of": "pkg/service.go", "depth": 2}),
    );

    assert!(!first.contains("reaches no further"), "{first}");
    assert_eq!(second.lines().nth(2), Some(deeper), "{second}");
    assert_eq!(
        second.replace(&format!("{deeper}\n"), ""),
        first,
        "the deeper ask lists what the first does"
    );
}

#[test]
fn a_file_of_another_graph_reads_the_users_of_every_field_however_many_files_use_its_name() {
    let users: Vec<(String, String)> = (0..2_001)
        .map(|at| {
            (
                format!("pkg/u{at}.go"),
                format!("package pkg\n\nfunc read{at}(s *Shared) int {{\n\treturn s.Wide\n}}\n"),
            )
        })
        .collect();
    let mut files = vec![
        ("go.mod", "module example.com/app\n\ngo 1.22\n"),
        (
            "pkg/shared.go",
            "package pkg\n\n// Shared is shared.\ntype Shared struct {\n\tWide int\n}\n",
        ),
    ];
    files.extend(
        users
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str())),
    );
    let tree = tree(&files);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "pkg/shared.go"}));

    assert!(
        answer.starts_with("== pkg/shared.go (go): 2 definitions, used from 2001 other files;"),
        "{answer}"
    );
    assert!(!answer.contains("went unread"), "{answer}");
}

#[test]
fn a_span_lists_what_an_edit_of_its_lines_reaches_named_from_the_root_or_absolute() {
    let tree = module();
    let mut client = compact(tree.path());
    let absolute = format!("{}/pkg/service.go:14-16", tree.path().display());

    let answer = usages(
        &mut client,
        tree.path(),
        &json!({"of": "pkg/service.go:14-16"}),
    );
    let spelled = usages(&mut client, tree.path(), &json!({"of": [absolute]}));

    assert_eq!(
        answer,
        "== pkg/service.go:14-16 (go): 1 definition overlaps; imported or included by 1 file\n\
         the go graph counts the files whose import names this file's package, the same ones for every file of the \
         package and none for a _test.go file\n\
         -- pkg.New (function) pkg/service.go:14-16: 1 direct caller; a change reaches 1 within 3 calls (1 by level) \
         in 1 other file\n\
         cmd/app/main.go\n\
         \x20 6: s := pkg.New()  [call in main.main]\n\
         imported or included by: cmd/app/main.go"
    );
    assert_eq!(rooted(&spelled, tree.path()), answer);
}

#[test]
fn a_span_past_the_budget_shows_the_definitions_of_widest_reach_and_counts_the_rest() {
    let (mut library, mut users) = (String::new(), "from lib import *\n".to_owned());
    for at in 0..400 {
        let _ = write!(library, "def spare{at:03}():\n    return {at}\n\n\n");
        if at % 100 == 50 {
            let _ = write!(library, "def used{at:03}():\n    return {at}\n\n\n");
            for user in 0..=at {
                let _ = write!(
                    users,
                    "\n\ndef user{at}_{user}():\n    return used{at:03}()\n"
                );
            }
        }
    }
    let tree = tree(&[("lib.py", &library), ("users.py", &users)]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "lib.py:1-1616"}));
    let shown: Vec<&str> = (answer.lines())
        .filter_map(|line| line.strip_prefix("-- lib.")?.split(' ').next())
        .collect();
    let mut by_line = shown.clone();
    by_line.sort_by_key(|name| {
        let digits = name.trim_start_matches(char::is_alphabetic);
        (digits.to_owned(), name.starts_with("used"))
    });
    let narrower = usages(&mut client, tree.path(), &json!({"of": "lib.py:1601-1616"}));
    let several = usages(
        &mut client,
        tree.path(),
        &json!({"of": ["lib.py:1-1616", "lib.py", "lib.py:1-800", "lib.py:1601-1616", "used350"]}),
    );

    assert!(answer.len() <= 20_000, "{} bytes", answer.len());
    assert!(
        answer.starts_with("== lib.py:1-1616 (python): 404 definitions overlap; "),
        "{answer}"
    );
    for used in ["used050", "used150", "used250", "used350"] {
        assert!(shown.contains(&used), "{used}: {answer}");
    }
    assert!(shown.len() > 50, "{answer}");
    assert_eq!(shown, by_line);
    assert!(
        answer.contains(&format!(
            "\n{} more definitions overlap, none of wider reach than those shown: find_usages of a shorter \
             range or of one by name shows them, and of lib.py the users of the whole file",
            404 - shown.len()
        )),
        "{answer}"
    );
    assert!(!shown.contains(&"spare399"), "{answer}");
    assert!(narrower.contains("\n-- lib.spare399 "), "{narrower}");
    assert!(several.len() <= 20_000, "{} bytes", several.len());
    assert_eq!(several.matches(" more definitions overlap, ").count(), 2);
    assert_eq!(several.matches("-- lib.spare399 ").count(), 1);
}

#[test]
fn depth_follows_the_callers_of_the_callers_a_level_each() {
    let tree = tree(&[
        ("go.mod", "module example.com/d\n\ngo 1.22\n"),
        (
            "a.go",
            "package d\n\nfunc leaf() {}\n\nfunc mid() {\n\tleaf()\n}\n\nfunc top() {\n\tmid()\n}\n\n\
             func root() {\n\ttop()\n}\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let two = usages(&mut client, tree.path(), &json!({"of": "leaf", "depth": 2}));
    let spelled = usages(&mut client, tree.path(), &json!({"of": "leaf", "hops": 2}));
    let stringed = usages(
        &mut client,
        tree.path(),
        &json!({"of": "leaf", "depth": "2"}),
    );
    let fraction = usages(
        &mut client,
        tree.path(),
        &json!({"of": "leaf", "depth": 2.5}),
    );
    let one = usages(&mut client, tree.path(), &json!({"of": "leaf"}));

    assert_eq!(
        two,
        "== d.leaf (go function) a.go:3: 1 call in 1 file\n\
         a.go\n\
         \x20 6: leaf()  [call in d.mid]\n\
         -- 2 calls away: 1 caller in 1 file\n\
         a.go\n\
         \x20 10: mid()  [call in d.top]\n\
         1 caller 2 calls away not followed further"
    );
    assert_eq!(spelled, two);
    assert_eq!(
        stringed, one,
        "a depth of another type than a number is left out"
    );
    assert_eq!(
        fraction, one,
        "a depth that is not a whole number is left out"
    );
    assert_eq!(
        one,
        "== d.leaf (go function) a.go:3: 1 call in 1 file\na.go\n  6: leaf()  [call in d.mid]"
    );
}

#[test]
fn depth_follows_the_callers_of_a_csharp_property_s_users_as_it_does_a_method_s() {
    let tree = tree(&[(
        "Fx.cs",
        "namespace Fx;\n\npublic class Box\n{\n    public int Size => Measure();\n    \
         public int GetSize() => Measure();\n    private int Measure() => 1;\n}\n\npublic class Use\n{\n    \
         public int Near(Box box) => box.Size;\n    public int Far(Box box) => Near(box);\n    \
         public int NearCall(Box box) => box.GetSize();\n    public int FarCall(Box box) => NearCall(box);\n}\n",
    )]);
    let mut client = compact(tree.path());

    let one = usages(&mut client, tree.path(), &json!({"of": "Box.Size"}));
    let property = usages(
        &mut client,
        tree.path(),
        &json!({"of": "Box.Size", "depth": 2}),
    );
    let method = usages(
        &mut client,
        tree.path(),
        &json!({"of": "Box.GetSize", "depth": 2}),
    );

    assert_eq!(
        one,
        "== Fx.Box.Size (csharp field) Fx.cs:5: 1 read in 1 file\n\
         Fx.cs\n\
         \x20 12: public int Near(Box box) => box.Size;  [read in Fx.Use.Near]"
    );
    assert_eq!(
        property,
        format!(
            "{one}\n\
             -- 2 calls away: 1 caller in 1 file\n\
             Fx.cs\n\
             \x20 13: public int Far(Box box) => Near(box);  [call in Fx.Use.Far]\n\
             1 caller 2 calls away not followed further"
        )
    );
    assert!(
        method.ends_with(
            "-- 2 calls away: 1 caller in 1 file\n\
             Fx.cs\n\
             \x20 15: public int FarCall(Box box) => NearCall(box);  [call in Fx.Use.FarCall]\n\
             1 caller 2 calls away not followed further"
        ),
        "{method}"
    );
}

#[test]
fn a_property_that_reads_itself_is_none_of_the_users_no_level_follows() {
    let tree = tree(&[(
        "Box.cs",
        "public class Box\n{\n    private Box parent;\n    public int Depth => parent.Depth + 1;\n    \
         public int Near() => Depth;\n}\n",
    )]);
    let mut client = compact(tree.path());

    let answer = usages(
        &mut client,
        tree.path(),
        &json!({"of": "Box.Depth", "depth": 2}),
    );

    assert_eq!(
        answer,
        "== Box.Depth (csharp field) Box.cs:4: 2 reads in 1 file\n\
         Box.cs\n\
         \x20 4: public int Depth => parent.Depth + 1;  [read in Box.Depth]\n\
         \x20 5: public int Near() => Depth;  [read in Box.Near]"
    );
}

#[test]
fn depth_follows_the_callers_of_a_user_that_reaches_a_property_through_an_interface() {
    let tree = tree(&[(
        "Shapes.cs",
        "namespace Demo;\n\npublic interface IShape { int Area { get; } }\n\n\
         public class Square : IShape\n{\n    public int Area => 1;\n}\n\npublic class Box\n{\n    \
         public int Through(IShape shape) => shape.Area;\n    public int Above(IShape shape) => Through(shape);\n    \
         public int Top(IShape shape) => Above(shape);\n}\n",
    )]);
    let mut client = compact(tree.path());

    let answer = usages(
        &mut client,
        tree.path(),
        &json!({"of": "Square.Area", "depth": 3}),
    );

    assert_eq!(
        answer,
        "== Demo.Square.Area (csharp field) Shapes.cs:7: 1 call in 1 file\n\
         Shapes.cs\n\
         \x20 12: public int Through(IShape shape) => shape.Area;  \
         [call through Demo.IShape.Area in Demo.Box.Through]\n\
         -- 2 calls away: 1 caller in 1 file\n\
         Shapes.cs\n\
         \x20 13: public int Above(IShape shape) => Through(shape);  [call in Demo.Box.Above]\n\
         -- 3 calls away: 1 caller in 1 file\n\
         Shapes.cs\n\
         \x20 14: public int Top(IShape shape) => Above(shape);  [call in Demo.Box.Top]\n\
         1 caller 3 calls away not followed further"
    );
}

#[test]
fn depth_follows_a_kotlin_property_s_users_that_run_an_accessor_and_counts_the_others() {
    let tree = tree(&[(
        "box.kt",
        "package fx\n\nclass Box {\n    val size: Int get() = measure()\n    var kept: Int = 0\n        \
         set(value) { field = value; measure() }\n    fun measure(): Int = 1\n}\n\n\
         val wide: Int get() = Box().measure()\n\n\
         fun near(box: Box): Int = box.size\nfun far(box: Box): Int = near(box)\n\
         fun load(box: Box): Int = box.kept\nfun aboveLoad(box: Box): Int = load(box)\n\
         fun save(box: Box) { box.kept = 2 }\nfun aboveSave(box: Box) { save(box) }\n\
         fun top(): Int = wide\nfun aboveTop(): Int = top()\n",
    )]);
    let mut client = compact(tree.path());
    let mut ask = |of: &str| usages(&mut client, tree.path(), &json!({"of": of, "depth": 2}));

    let size = ask("Box.size");
    let kept = ask("Box.kept");
    let wide = ask("wide");

    assert!(
        size.contains("[read in fx.near]")
            && size.contains("-- 2 calls away: 1 caller in 1 file\n")
            && size.contains("[call in fx.far]"),
        "{size}"
    );
    assert!(
        kept.contains("[read in fx.load]")
            && kept.contains("[write in fx.save]")
            && kept.contains("-- 2 calls away: 1 caller in 1 file\n")
            && kept.contains("[call in fx.aboveSave]")
            && !kept.contains("[call in fx.aboveLoad]"),
        "{kept}"
    );
    assert!(
        kept.contains(
            "1 direct user does not run it, so depth 2 does not follow that user's callers"
        ),
        "{kept}"
    );
    assert!(
        wide.contains("[read in fx.top]")
            && wide.contains("-- 2 calls away: 1 caller in 1 file\n")
            && wide.contains("[call in fx.aboveTop]"),
        "{wide}"
    );
}

#[test]
fn exact_counts_a_loosely_bound_user_of_a_property_and_its_callers_once_at_a_depth_past_the_first()
{
    let tree = tree(&[
        (
            "Box.cs",
            "namespace A;\n\npublic class Box\n{\n    public int Sized => 1;\n    \
             public int Kept { get; set { field = value; } }\n}\n\npublic class Use\n{\n    \
             public int Loose() { var box = Outside.Make(); return box.Sized; }\n    \
             public int AboveLoose() => Loose();\n    public int Near(Box box) => box.Sized;\n    \
             public int Far(Box box) => Near(box);\n    \
             public int LooseRead() { var box = Outside.Make(); return box.Kept; }\n    \
             public void Save(Box box) { box.Kept = 1; }\n}\n",
        ),
        (
            "Other.cs",
            "namespace B;\n\npublic class Other\n{\n    \
             public int LooseFar(Box box) { var use = Outside.Make(); return use.Near(box); }\n}\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(
        &mut client,
        tree.path(),
        &json!({"of": "Box.Sized", "depth": 2, "exact": true}),
    );
    let set = usages(
        &mut client,
        tree.path(),
        &json!({"of": "Box.Kept", "depth": 2, "exact": true}),
    );

    assert_eq!(
        answer,
        "== A.Box.Sized (csharp field) Box.cs:5: 1 read in 1 file\n\
         Box.cs\n\
         \x20 13: public int Near(Box box) => box.Sized;  [read in A.Use.Near]\n\
         -- 2 calls away: 1 caller in 1 file\n\
         Box.cs\n\
         \x20 14: public int Far(Box box) => Near(box);  [call in A.Use.Far]\n\
         1 caller 2 calls away not followed further\n\
         exact left out 2 uses bound loosely; a call without it lists every use",
        "the loosely bound user and the loosely bound caller of the exact one"
    );
    assert_eq!(
        set,
        "== A.Box.Kept (csharp field) Box.cs:6: 1 write in 1 file\n\
         Box.cs\n\
         \x20 16: public void Save(Box box) { box.Kept = 1; }  [write in A.Use.Save]\n\
         exact left out 1 use bound loosely; a call without it lists every use",
        "a user that exact leaves out is not counted among those no level follows"
    );
}

#[test]
fn exact_counts_a_property_s_loosely_bound_read_of_itself_once_at_every_depth() {
    let tree = tree(&[(
        "Node.cs",
        "namespace A;\n\npublic class Node\n{\n    public Node Parent() => this;\n    \
         public int Height => Parent().Height;\n    public int Root => Parent().Depth;\n    \
         public int Depth => 1;\n}\n",
    )]);
    let mut client = compact(tree.path());

    for name in ["Node.Height", "Node.Depth"] {
        for depth in 1..=3 {
            let answer = usages(
                &mut client,
                tree.path(),
                &json!({"of": name, "depth": depth, "exact": true}),
            );
            assert!(
                answer.contains(
                    "\nexact left out 1 use bound loosely; a call without it lists every use"
                ),
                "{name} at depth {depth}: {answer}"
            );
        }
    }
}

#[test]
fn a_property_with_five_hundred_direct_users_lists_them_all_and_counts_the_callers_its_walk_turned_away()
 {
    let mut users = String::new();
    for at in 0..510 {
        let _ = writeln!(
            users,
            "    public int Read{at}(Square square) => square.Area;"
        );
    }
    let tree = tree(&[(
        "Shapes.cs",
        &format!(
            "namespace Demo;\n\npublic class Square\n{{\n    public int Area => 1;\n}}\n\n\
             public class Box\n{{\n{users}    \
             public int Above(Square square) => Read0(square);\n}}\n"
        ),
    )]);
    let mut client = compact(tree.path());

    let answer = usages(
        &mut client,
        tree.path(),
        &json!({"of": "Demo.Square.Area", "depth": 2}),
    );

    assert!(
        answer.starts_with("== Demo.Square.Area (csharp field) Shapes.cs:5: 510 reads in 1 file\n"),
        "{answer}"
    );
    assert!(
        answer.ends_with(
            "the walk stopped at 511 symbols: levels past 1 are partial, 1 caller turned away"
        ),
        "{answer}"
    );
}

#[test]
fn a_type_and_a_function_count_the_direct_users_that_do_not_run_them_past_the_first_depth() {
    let tree = tree(&[
        (
            "Extra.cs",
            "public class Block { }\n\npublic class Factory\n{\n    public Block Create() => new Block();\n    \
         public Block Above() => Create();\n    public bool Named(Block block) => block != null;\n    \
         public bool AboveNamed() => Named(null);\n    public bool Both(Block block) => new Block() == block;\n}\n",
        ),
        (
            "run.ts",
            "function run() { return 1; }\nfunction calls() { return run(); }\nfunction above() { return calls(); }\n\
             function reads() { return run; }\nfunction aboveReads() { return reads(); }\n\
             function readsToo() { return [run]; }\nfunction callsAndReads() { run(); return run; }\n",
        ),
    ]);
    let mut client = compact(tree.path());
    let mut ask =
        |of: &str, depth: u32| usages(&mut client, tree.path(), &json!({"of": of, "depth": depth}));

    let (named, constructed) = (ask("Block", 1), ask("Block", 2));
    let (read, called) = (ask("run", 1), ask("run", 2));
    let followed = ask("Factory.Create", 2);

    assert_eq!(
        constructed,
        format!(
            "{named}\n\
             -- 2 calls away: 1 caller in 1 file\n\
             Extra.cs\n\
             \x20 6: public Block Above() => Create();  [call in Factory.Above]\n\
             2 direct users do not run it, so depth 2 does not follow those users' callers\n\
             1 caller 2 calls away not followed further"
        ),
        "`Named`, and `Above`, which names the type and calls the method that constructs it"
    );
    assert_eq!(
        called,
        format!(
            "{read}\n\
             -- 2 calls away: 1 caller in 1 file\n\
             run.ts\n\
             \x20 3: function above() {{ return calls(); }}  [call in above]\n\
             2 direct users do not run it, so depth 2 does not follow those users' callers\n\
             1 caller 2 calls away not followed further"
        )
    );
    assert!(!followed.contains("not run it"), "{followed}");
}

#[test]
fn a_user_the_walk_reaches_only_at_the_last_level_is_one_whose_callers_no_level_follows() {
    let tree = tree(&[(
        "run.ts",
        "function target() { return 1; }\nfunction a() { return target(); }\n\
         function x() { a(); return target; }\nfunction aboveX() { return x(); }\n",
    )]);
    let mut client = compact(tree.path());
    let mut ask = |depth: u32| {
        usages(
            &mut client,
            tree.path(),
            &json!({"of": "target", "depth": depth}),
        )
    };

    let (direct, last, followed) = (ask(1), ask(2), ask(3));

    let second = format!(
        "{direct}\n\
         -- 2 calls away: 1 caller in 1 file\n\
         run.ts\n\
         \x20 3: function x() {{ a(); return target; }}  [call in x]\n"
    );
    assert_eq!(
        last,
        format!(
            "{second}1 direct user does not run it, so depth 2 does not follow that user's callers\n\
             1 caller 2 calls away not followed further"
        )
    );
    assert_eq!(
        followed,
        format!(
            "{second}-- 3 calls away: 1 caller in 1 file\n\
             run.ts\n\
             \x20 4: function aboveX() {{ return x(); }}  [call in aboveX]\n\
             1 caller 3 calls away not followed further"
        )
    );
}

#[test]
fn a_function_whose_direct_callers_the_cap_cut_names_none_of_them_as_a_user_that_does_not_run_it() {
    let mut users = String::new();
    for at in 0..510 {
        let _ = writeln!(users, "function call{at}() {{ return run(); }}");
    }
    let tree = tree(&[(
        "run.ts",
        &format!("function run() {{ return 1; }}\n{users}"),
    )]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "run", "depth": 2}));

    assert!(
        answer.ends_with(
            "the walk stopped at 500 symbols: levels past 0 are partial, 11 callers turned away"
        ),
        "{answer}"
    );
    assert!(!answer.contains("not run it"), "{answer}");
}

#[test]
fn a_symbol_no_level_past_the_first_follows_says_it_lists_direct_users_alone() {
    let tree = tree(&[
        (
            "Fx.cs",
            "namespace Fx;\n\npublic interface IBox { }\n\npublic class Box\n{\n    public int Plain;\n    \
             public const int Limit = 3;\n    public int Auto { get; set; }\n}\n\npublic class Use\n{\n    \
             public int Near(Box box) => box.Plain + box.Auto + Box.Limit;\n    \
             public int Far(Box box) => Near(box);\n    public void Takes(IBox box) { }\n}\n",
        ),
        (
            "box.ts",
            "export class Crate {\n  wide = 1;\n  get size(): number { return 1; }\n}\n\
             export function near(box: Crate) { return box.size; }\n\
             export function far(box: Crate) { return near(box); }\n\
             export function plain(box: Crate) { return box.wide; }\n",
        ),
    ]);
    let mut client = compact(tree.path());

    for (of, kind) in [
        ("Fx.Box.Plain", "field"),
        ("Fx.Box.Limit", "field"),
        ("Fx.Box.Auto", "field"),
        ("Fx.IBox", "interface"),
        ("Crate.wide", "field"),
    ] {
        let one = usages(&mut client, tree.path(), &json!({"of": of}));
        let two = usages(&mut client, tree.path(), &json!({"of": of, "depth": 2}));

        assert_eq!(
            two,
            format!(
                "{one}\ndepth 2 reaches no further for this {kind}, which lists its direct users alone; find_usages \
                 of a function, a method or a macro among them by name follows its callers"
            )
        );
    }
    let getter = usages(
        &mut client,
        tree.path(),
        &json!({"of": "Crate.size", "depth": 2}),
    );
    assert!(getter.contains("[call in far]"), "{getter}");
    assert!(!getter.contains("reaches no further"), "{getter}");
}

#[test]
fn past_the_first_level_test_callers_are_counted_and_not_listed() {
    let tree = tree(&[
        ("go.mod", "module example.com/d\n\ngo 1.22\n"),
        (
            "a.go",
            "package d\n\nfunc leaf() {}\n\nfunc mid() {\n\tleaf()\n}\n\nfunc top() {\n\tmid()\n}\n",
        ),
        (
            "a_test.go",
            "package d\n\nimport \"testing\"\n\nfunc TestLeaf(t *testing.T) {\n\tleaf()\n}\n\n\
             func TestMid(t *testing.T) {\n\tmid()\n}\n\nfunc TestTop(t *testing.T) {\n\tmid()\n}\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "leaf", "depth": 2}));

    assert_eq!(
        answer,
        "== d.leaf (go function) a.go:3: 2 calls in 2 files\n\
         a.go\n\
         \x20 6: leaf()  [call in d.mid]\n\
         a_test.go [test]\n\
         \x20 6: leaf()  [call in d.TestLeaf] ~package\n\
         -- 2 calls away: 1 caller in 1 file, and 2 test callers in 1 file not listed\n\
         a.go\n\
         \x20 10: mid()  [call in d.top]\n\
         3 callers 2 calls away not followed further\n\
         ~package bound in the caller's package; unmarked bound exactly, and exact: true lists those alone"
    );
}

#[test]
fn a_file_level_user_lists_its_line_as_a_site_does_at_each_level() {
    let tree = tree(&[
        (
            "lib/common.sh",
            "shared() {\n\techo shared\n}\n\nrun() {\n\tshared\n}\n",
        ),
        ("bin/run.sh", "#!/bin/sh\n. lib/common.sh\n\nshared\nrun\n"),
        ("bin/tool.sh", ". lib/common.sh\nrun\n"),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(
        &mut client,
        tree.path(),
        &json!({"of": "shared", "depth": 2}),
    );

    assert_eq!(
        answer,
        "== shared (bash function) lib/common.sh:1-3: 1 call in 1 file; file-level code of 1 file\n\
         lib/common.sh\n\
         \x20 6: shared  [call in run]\n\
         file-level code of 1 file uses it:\n\
         bin/run.sh\n\
         \x20 4: shared  [first use in file-level code] ~import\n\
         -- 2 calls away: file-level code of 1 file; no bound use inside a definition\n\
         file-level code of 1 file calls one of them:\n\
         bin/tool.sh\n\
         \x20 2: run  [first use in file-level code] ~import\n\
         ~import bound through what the caller's file imports or includes, or to one of several overloads; \
         unmarked bound exactly, and exact: true lists those alone\n\
         file-level code has no caller, so a walk ends at its file, where the chain starts",
        "run.sh's first line that names shared, though it calls run too, and tool.sh's call of run"
    );
}

#[test]
fn a_file_lists_the_files_whose_top_level_uses_its_definitions_each_once_at_its_first_line() {
    let tree = tree(&[
        (
            "users.js",
            "export function listUsers() {}\nexport function saveUser() {}\nexport class Store {\n  save() {}\n  \
             load() {}\n}\n",
        ),
        (
            "app.js",
            "import { listUsers, saveUser } from './users.js';\ndb.save();\napp.post('/users', saveUser);\n\
             listUsers();\n",
        ),
        (
            "calls.js",
            "import { listUsers } from './users.js';\nlistUsers();\n",
        ),
        (
            "member.js",
            "import { Store } from './users.js';\ndb.save();\ndb.load();\n",
        ),
        ("unused.js", "import { listUsers } from './users.js';\n"),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "users.js"}));

    assert_eq!(
        answer,
        "== users.js (jsts): 5 definitions, used from 0 other files; file-level code of 2 files; imported or \
         included by 4 files\n\
         the jsts graph counts the files whose import, export ... from, require or import() of a string resolves to \
         this file\n\
         the jsts graph records no use of a type where code names it as one, as a declaration, a signature or an \
         import, so grep finds those\n\
         file-level code of 2 files uses its definitions:\n\
         app.js\n\
         \x20 3: app.post('/users', saveUser);  [first use in file-level code] ~import\n\
         calls.js\n\
         \x20 2: listUsers();  [first use in file-level code] ~import\n\
         file-level code of 1 more file names only a member of its types or namespaces: unlisted\n\
         imported or included by 2 more files with no use listed: member.js, unused.js\n\
         ~import bound through what the caller's file imports or includes, or to one of several overloads; \
         unmarked bound exactly, and exact: true lists those alone",
        "app.js once, at the first line its top level names a definition no type owns on, calls.js for its call, \
         member.js counted once for its two member names, and unused.js, which imports and uses none"
    );

    let exact = usages(
        &mut client,
        tree.path(),
        &json!({"of": "users.js", "exact": true}),
    );

    assert!(
        exact.contains("exact left out 2 uses bound loosely")
            && !exact.contains("[first use in file-level code]"),
        "exact drops the top-level users bound through the import and counts them: {exact}"
    );
}

#[test]
fn a_caller_level_counts_its_file_level_users_and_the_answer_says_once_the_walk_ends_there() {
    let tree = tree(&[
        (
            "users.js",
            "export function loadUsers() {\n  return [];\n}\n\nexport function listUsers(req, res) {\n  \
             res.send(loadUsers());\n}\n\nexport function saveUser(req, res) {\n  res.send(loadUsers().length);\n}\n",
        ),
        (
            "app.js",
            "import express from 'express';\nimport { listUsers, saveUser } from './users.js';\n\n\
             const app = express();\n\napp.get('/users', (req, res) => {\n  listUsers(req, res);\n});\n\n\
             app.post('/users', saveUser);\n\napp.listen(3000);\n",
        ),
        (
            "routes2.js",
            "import express from 'express';\nimport { saveUser } from './users.js';\n\n\
             const router = express.Router();\n\nrouter.post('/users2', saveUser);\n\nexport default router;\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(
        &mut client,
        tree.path(),
        &json!({"of": ["loadUsers", "saveUser"], "depth": 2}),
    );
    let first_level = usages(
        &mut client,
        tree.path(),
        &json!({"of": "saveUser", "depth": 2}),
    );

    assert_eq!(
        answer,
        "== loadUsers (jsts function) users.js:1-3: 2 calls in 1 file\n\
         users.js\n\
         \x20 6: res.send(loadUsers());  [call in listUsers]\n\
         \x20 10: res.send(loadUsers().length);  [call in saveUser]\n\
         -- 2 calls away: file-level code of 2 files; no bound use inside a definition\n\
         file-level code of 2 files calls one of them:\n\
         app.js\n\
         \x20 7: listUsers(req, res);  [first use in file-level code] ~import\n\
         routes2.js\n\
         \x20 6: router.post('/users2', saveUser);  [first use in file-level code] ~import\n\
         \n\
         == saveUser (jsts function) users.js:9-11: file-level code of 2 files; no bound use inside a definition\n\
         file-level code of 2 files uses it:\n\
         app.js\n\
         \x20 10: app.post('/users', saveUser);  [first use in file-level code] ~import\n\
         routes2.js\n\
         \x20 6: router.post('/users2', saveUser);  [first use in file-level code] ~import\n\
         ~import bound through what the caller's file imports or includes, or to one of several overloads; \
         unmarked bound exactly, and exact: true lists those alone\n\
         file-level code has no caller, so a walk ends at its file, where the chain starts"
    );
    assert_eq!(
        first_level,
        "== saveUser (jsts function) users.js:9-11: file-level code of 2 files; no bound use inside a definition\n\
         file-level code of 2 files uses it:\n\
         app.js\n\
         \x20 10: app.post('/users', saveUser);  [first use in file-level code] ~import\n\
         routes2.js\n\
         \x20 6: router.post('/users2', saveUser);  [first use in file-level code] ~import\n\
         ~import bound through what the caller's file imports or includes, or to one of several overloads; \
         unmarked bound exactly, and exact: true lists those alone",
        "file-level users of the first level alone draw no note: its header counts them"
    );
}

#[test]
fn a_subject_used_only_at_file_level_leads_with_those_files_and_marks_each_row_as_the_first_use() {
    let tree = tree(&[
        ("track.js", "export function track(event) {}\n"),
        (
            "a.js",
            "import { track } from './track.js';\ntrack('open');\ntrack('close');\n",
        ),
        (
            "b.js",
            "import { track } from './track.js';\ntrack('load');\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "track"}));

    assert_eq!(
        answer,
        "== track (jsts function) track.js:1: file-level code of 2 files; no bound use inside a definition\n\
         file-level code of 2 files uses it:\n\
         a.js\n\
         \x20 2: track('open');  [first use in file-level code] ~import\n\
         b.js\n\
         \x20 2: track('load');  [first use in file-level code] ~import\n\
         ~import bound through what the caller's file imports or includes, or to one of several overloads; \
         unmarked bound exactly, and exact: true lists those alone",
        "the header leads with the file-level users it lists, and a.js, which calls track twice, shows its first call \
         marked as the first"
    );
}

#[test]
fn file_level_users_past_the_budget_are_cut_at_a_file_and_named() {
    let scripts: Vec<(String, String)> = (0..300)
        .map(|at| {
            (
                format!("bin/s{at:03}.sh"),
                format!(". lib/common.sh\nshared {}\n", "x".repeat(90)),
            )
        })
        .collect();
    let mut files: Vec<(&str, &str)> = scripts
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    files.push(("lib/common.sh", "shared() {\n\techo shared\n}\n"));
    let tree = tree(&files);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "shared"}));
    let listed = answer
        .lines()
        .filter(|line| line.starts_with("bin/s"))
        .count();
    let cut = (answer.lines())
        .find(|line| line.starts_with("also in "))
        .expect("a cut line");

    assert!(answer.len() <= 20_000, "{} bytes", answer.len());
    assert!(listed > 50 && listed < 300, "{listed} files listed");
    assert!(
        cut.starts_with(&format!(
            "also in {} files: bin/s{listed:03}.sh ~import, ",
            300 - listed
        )),
        "{cut}"
    );
    assert!(
        (answer.lines().last()).is_some_and(|legend| legend.starts_with("~import bound through")),
        "{answer}"
    );
}

#[test]
fn the_legend_explains_only_the_marks_of_the_rows_the_budget_kept() {
    let mut scripts: Vec<(String, String)> = (0..119)
        .map(|at| {
            (
                format!("bin/s{at:03}.sh"),
                format!(
                    ". lib/common.sh\nrun() {{\n\tshared {}\n}}\n",
                    "x".repeat(90)
                ),
            )
        })
        .collect();
    let callers = (0..20)
        .map(|at| format!("f{at}() {{\n\tshared {}\n}}\n", "x".repeat(200)))
        .collect::<Vec<_>>()
        .concat();
    scripts.extend((0..2).map(|at| (format!("bin/t{at:03}.sh"), callers.clone())));
    let mut files: Vec<(&str, &str)> = scripts
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    files.push(("lib/common.sh", "shared() {\n\techo shared\n}\n"));
    let tree = tree(&files);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "shared"}));
    let (rows, legend) = answer.rsplit_once('\n').expect("a legend line");

    assert!(
        rows.ends_with("\nalso in 2 files: bin/t000.sh (20), bin/t001.sh (20)"),
        "{answer}"
    );
    assert!(legend.starts_with("~import bound through"), "{legend}");
    for said in legend
        .split("; ")
        .filter(|said| said.starts_with(['~', '?']))
    {
        let mark = said.split(' ').next().expect("a mark");
        assert!(
            rows.contains(&format!(" {mark}\n")),
            "{mark} explained, none listed: {legend}"
        );
    }
}

#[test]
fn a_function_that_calls_itself_lists_that_call() {
    let tree = tree(&[
        ("go.mod", "module example.com/r\n\ngo 1.22\n"),
        (
            "r.go",
            "package r\n\nfunc count(n int) int {\n\tif n == 0 {\n\t\treturn 0\n\t}\n\treturn count(n - 1)\n}\n\n\
             func start() {\n\tcount(3)\n}\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "count"}));

    assert_eq!(
        answer,
        "== r.count (go function) r.go:3-8: 2 calls in 1 file\n\
         r.go\n\
         \x20 7: return count(n - 1)  [call in r.count]\n\
         \x20 11: count(3)  [call in r.start]"
    );
}

/// Three Python classes of one method name, and calls of it that bind none.
fn shapes() -> tempfile::TempDir {
    tree(&[(
        "shapes.py",
        "class A:\n    def size(self):\n        return 1\n\n\nclass B:\n    def size(self):\n        return 2\n\n\n\
         class C:\n    def size(self):\n        return 3\n\n\ndef measure(x):\n    return x.size()\n\n\n\
         def count():\n    return A().size() + B().size()\n",
    )])
}

#[test]
fn a_name_several_definitions_carry_names_the_rest_to_pin_and_lists_the_calls_that_bound_none() {
    let tree = shapes();
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "size"}));
    let pinned = usages(
        &mut client,
        tree.path(),
        &json!({"of": "size@shapes.py:12"}),
    );

    assert_eq!(
        answer,
        "size names 3 definitions; 1 answered below; pin another as Name@path:line - shapes.B.size (method, 0 \
         sites) shapes.py:7, shapes.C.size (method, 0 sites) shapes.py:12\n\
         == shapes.A.size (python method) shapes.py:2-3: no bound use\n\
         3 calls of the name bound no definition, since several may be meant; nearest the definition first:\n\
         \x20 shapes.py:17: return x.size()  [call in shapes.measure]\n\
         \x20 shapes.py:21: return A().size() + B().size()  [2 calls in shapes.count]"
    );
    assert!(
        pinned.starts_with("== shapes.C.size (python method) shapes.py:12-13: no bound use\n"),
        "{pinned}"
    );
}

#[test]
fn a_namesake_on_the_line_of_another_says_that_no_pin_tells_it_apart_and_gets_no_section() {
    let tree = tree(&[(
        "a.js",
        "function one() { function twin() {} return twin(); } \
         function two() { function twin() {} return twin(); }\n\
         function three() {\n  function twin() {}\n}\n",
    )]);
    let mut client = compact(tree.path());

    let named = usages(&mut client, tree.path(), &json!({"of": "twin"}));
    let pinned = usages(&mut client, tree.path(), &json!({"of": "twin@a.js:1"}));

    let section = "== twin (jsts function) a.js:1: 1 call in 1 file\na.js\n  \
                   1: function one() { function twin() {} return twin(); } \
                   function two() { function twin() {} return twin(); }  [call in one]";
    assert_eq!(
        named,
        format!(
            "twin names 3 definitions; 1 answered below; pin another as Name@path:line - twin (function, 1 site) \
             a.js:1 (no pin tells it from the one below on that line), twin (function, 0 sites) a.js:3\n{section}"
        )
    );
    assert_eq!(
        pinned,
        format!(
            "twin names 2 definitions; 1 answered below; pin another as Name@path:line - twin (function, 1 site) \
             a.js:1 (no pin tells it from the one below on that line)\n{section}"
        )
    );
}

#[test]
fn a_namesake_named_to_pin_says_which_uses_its_language_records_none_of() {
    let tree = tree(&[
        ("Cargo.toml", "[package]\nname = \"app\"\n"),
        (
            "src/lib.rs",
            "pub struct S {\n    pub value: u32,\n}\n\npub fn value() -> u32 {\n    1\n}\n\n\
             pub fn f(s: &S) -> u32 {\n    s.value\n}\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "value"}));

    assert_eq!(
        answer,
        "value names 2 definitions; 1 answered below; pin another as Name@path:line - S::value (field, 0 sites, reads \
         and writes unrecorded) src/lib.rs:2\n\
         == value (rust function) src/lib.rs:5-7: no bound use\n\
         the graph records no use of it: an entry point, dead code, or a use it cannot see, as dynamic dispatch"
    );
}

#[test]
fn the_calls_that_bound_none_count_those_in_vendored_code_apart() {
    let tree = tree(&[
        (
            "src/shapes.js",
            "export class A {\n  size() {\n    return 1;\n  }\n}\n\nexport class B {\n  size() {\n    return 2;\n  \
             }\n}\n\nexport function measure(x) {\n  return x.size();\n}\n",
        ),
        (
            "vendor/lib/v.js",
            "export function use(y) {\n  return y.size();\n}\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "A.size"}));

    assert_eq!(
        answer,
        "== A.size (jsts method) src/shapes.js:2-4: no bound use\n\
         2 calls of the name bound no definition, since several may be meant; nearest the definition first:\n\
         \x20 src/shapes.js:14: return x.size();  [call in measure]\n\
         \x20 +1 in vendored code"
    );
}

#[test]
fn a_method_lists_the_uses_of_its_name_outside_a_call_that_bound_none() {
    let tree = tree(&[(
        "shapes.py",
        "class A:\n    def size(self):\n        return 1\n\n\nclass B:\n    def size(self):\n        return 2\n\n\n\
         def measure(x):\n    return x.size()\n\n\ndef keep(x):\n    return x.size\n\n\ndef put(x):\n    x.size = 3\n",
    )]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "A.size"}));

    assert_eq!(
        answer,
        "== shapes.A.size (python method) shapes.py:2-3: no bound use\n\
         1 call of the name bound no definition, since several may be meant; nearest the definition first:\n\
         \x20 shapes.py:12: return x.size()  [call in shapes.measure]\n\
         2 uses of the name outside a call bound no definition, since several may be meant; nearest the definition \
         first:\n\
         \x20 shapes.py:16: return x.size  [read in shapes.keep]\n\
         \x20 shapes.py:20: x.size = 3  [write in shapes.put]"
    );
}

#[test]
fn the_uses_outside_a_call_list_twenty_lines_and_count_the_rest() {
    use std::fmt::Write;

    let mut keeps = String::new();
    for at in 0..22 {
        let _ = write!(keeps, "\n\ndef keep{at}(x):\n    return x.size\n");
    }
    let source = format!(
        "class A:\n    def size(self):\n        return 1\n\n\nclass B:\n    def size(self):\n        return 2\n{keeps}"
    );
    let tree = tree(&[("shapes.py", source.as_str())]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "A.size"}));

    let lines: Vec<&str> = answer.lines().collect();
    assert!(
        lines[1].starts_with("22 uses of the name outside a call"),
        "{answer}"
    );
    assert_eq!(
        lines[2],
        "  shapes.py:12: return x.size  [read in shapes.keep0]"
    );
    assert_eq!(lines.len(), 23, "{answer}");
    assert_eq!(lines[22], "  +2 more, further from the definition");
}

#[test]
fn a_type_whose_language_records_no_use_of_a_type_says_so() {
    let tree = tree(&[(
        "src/lib.rs",
        "pub struct Writer {\n    items: Vec<u32>,\n}\n\npub fn make() -> Writer {\n    Writer { items: Vec::new() \
         }\n}\n",
    )]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "Writer"}));
    let file = usages(&mut client, tree.path(), &json!({"of": "src/lib.rs"}));

    assert_eq!(
        answer,
        "== Writer (rust struct) src/lib.rs:1-3: no bound use\n\
         the rust graph records no use of a type where code names it as one, as a declaration, a signature or an \
         import, so grep finds those"
    );
    assert!(
        file.contains("\nthe rust graph records no use of a type where code names it as one")
            && file.contains("\nthe rust graph counts "),
        "{file}"
    );
}

#[test]
fn a_span_counts_the_uses_of_a_type_that_the_reach_of_its_edit_leaves_out() {
    let tree = tree(&[
        ("go.mod", "module example.com/d\n\ngo 1.22\n"),
        (
            "a.go",
            "package d\n\ntype Conf struct{}\n\ntype Spare struct{}\n\nfunc take(c Conf) {}\n\nfunc run(c Conf) {}\n",
        ),
        (
            "src/lib.rs",
            "pub struct Writer;\npub struct Spare;\n\npub fn make() {}\n\npub fn list() -> [Writer; 1] {\n    \
             [Writer]\n}\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let go = usages(&mut client, tree.path(), &json!({"of": "a.go:3-5"}));
    let rust = usages(&mut client, tree.path(), &json!({"of": "src/lib.rs:1-2"}));
    let function = usages(&mut client, tree.path(), &json!({"of": "src/lib.rs:4-4"}));

    assert!(
        go.ends_with(
            "\n-- d.Conf (struct) a.go:3: 0 direct callers; a change reaches 0 within 3 calls in 0 other files\n\
             2 uses of it beside calls, outside its own lines, which the reach leaves out\n\
             -- d.Spare (struct) a.go:5: 0 direct callers; a change reaches 0 within 3 calls in 0 other files"
        ),
        "{go}"
    );
    assert_eq!(
        rust.matches("\nthe rust graph records no use of a type where code names it as one")
            .count(),
        1,
        "once for both types: {rust}"
    );
    assert!(
        rust.contains(
            "\n1 use of it beside calls, outside its own lines, which the reach leaves out"
        ) && rust.contains("\n-- Spare (struct) src/lib.rs:2: "),
        "{rust}"
    );
    assert!(!function.contains("no use of a type"), "{function}");
}

#[test]
fn exact_counts_the_uses_beside_the_calls_of_a_span_as_it_lists_them_by_name() {
    let tree = tree(&[
        (
            "a.ts",
            "export class Conf {\n  x = 1;\n}\nexport const LIMIT = 1;\n",
        ),
        (
            "b.js",
            "const { Conf } = require(\"./a\");\n\nexport function reg() {\n  return [Conf];\n}\n",
        ),
        (
            "c.ts",
            "export class Kept {\n  x = 1;\n}\nexport function own() {\n  return [Kept];\n}\n",
        ),
        (
            "d.js",
            "const { Kept } = require(\"./c\");\n\nexport function far() {\n  return [Kept];\n}\n",
        ),
        (
            "e.ts",
            "export function once() {\n  return 1;\n}\nexport function near() {\n  return [once];\n}\n",
        ),
        (
            "f.js",
            "const { once } = require(\"./e\");\n\nexport function off() {\n  return [once];\n}\n",
        ),
    ]);
    let mut client = compact(tree.path());
    let left_out = "\nexact left out 1 use bound loosely; a call without it lists every use";
    let uses = "of it beside calls, outside its own lines, which the reach leaves out";
    let reads = "of it as a value, through which code may call it";

    for (name, span, kept, every_use, beside) in [
        ("Conf", "a.ts:1-3", 0, "\n1 use ", uses),
        ("Kept", "c.ts:1-3", 1, "\n2 uses ", uses),
        ("once", "e.ts:1-3", 1, "\n2 reads ", reads),
    ] {
        let mut ask = |of: &str, exact: bool| {
            let arguments = json!({"of": of, "exact": exact});
            usages(&mut client, tree.path(), &arguments)
        };
        let (named, spanned, every) = (ask(name, true), ask(span, true), ask(span, false));

        assert!(named.contains(left_out), "{named}");
        assert_eq!(named.matches("  [read in ").count(), kept, "{named}");
        assert!(spanned.contains(left_out), "{spanned}");
        assert_eq!(spanned.matches(beside).count(), kept, "{spanned}");
        assert_eq!(
            spanned.matches("\n1 use of it").count() + spanned.matches("\n1 read of it").count(),
            kept,
            "{spanned}"
        );
        assert!(
            every.contains(&format!("{every_use}{beside}")) && !every.contains("exact left out"),
            "{every}"
        );
    }
}

#[test]
fn a_span_names_the_files_whose_file_level_code_uses_a_definition() {
    let tree = tree(&[
        (
            "a.py",
            "def boot():\n    return 1\n\n\ndef quiet():\n    return 2\n\n\ndef shared():\n    return 3\n\n\n\
             class Kit:\n    def run(self):\n        return 4\n\n\nboot()\n",
        ),
        (
            "b.py",
            "from a import Kit, boot, shared\n\nboot()\nshared()\nKit().run()\n\n\ndef hold():\n    return [shared]\n",
        ),
        ("c.py", "from a import shared\n\nshared()\n"),
        ("d.py", "from a import shared\n\nshared()\n"),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "a.py:1-15"}));
    let exact = usages(
        &mut client,
        tree.path(),
        &json!({"of": "a.py:1-15", "exact": true}),
    );

    let head = |name: &str, lines: &str| {
        format!(
            "\n-- a.{name} a.py:{lines}: 0 direct callers; a change reaches 0 within 3 calls in 3 other files"
        )
    };
    let beside = |used: &str| format!("\nfile-level code of {used}, which the reach leaves out");
    assert!(
        answer.contains(&format!(
            "{}{}{}{}\n1 read of it as a value, through which code may call it; file-level code of 3 files likely \
             uses it, which the reach leaves out; find_usages of a.shared@a.py:9 lists them{}{}{}{}\n",
            head("boot (function)", "1-2"),
            beside("a.py:18 and b.py:3 likely uses it"),
            head("quiet (function)", "5-6"),
            head("shared (function)", "9-10"),
            head("Kit (class)", "13-15"),
            beside("b.py:5 likely uses it"),
            head("Kit.run (method)", "14-15"),
            beside("b.py:5 may use it"),
        )),
        "{answer}"
    );
    assert!(
        exact.contains("\nexact left out 6 uses bound loosely; ")
            && exact.contains(&beside("a.py:18 uses it"))
            && exact.matches("file-level code of").count() == 1,
        "{exact}"
    );

    let listed = usages(&mut client, tree.path(), &json!({"of": "a.shared@a.py:9"}));
    assert!(
        listed.contains("\nfile-level code of 3 files uses it:\n"),
        "the call the line names lists the files: {listed}"
    );
}

#[test]
fn a_file_lists_the_reads_of_its_types_as_a_value_beside_their_uses_as_a_type() {
    let tree = tree(&[
        (
            "a.ts",
            "export class Conf {\n  size = 1;\n}\n\nexport const LIMIT = 4;\n\nexport function make() {\n  \
             return 1;\n}\n",
        ),
        (
            "b.ts",
            "import { Conf } from \"./a\";\n\nexport function reg() {\n  return [Conf];\n}\n",
        ),
        (
            "c.ts",
            "import { LIMIT } from \"./a\";\n\nexport function cap() {\n  return LIMIT;\n}\n",
        ),
        (
            "d.ts",
            "import { make } from \"./a\";\n\nexport function list() {\n  return [make];\n}\n",
        ),
        (
            "e.ts",
            "import { Conf } from \"./a\";\n\nexport function build() {\n  return new Conf();\n}\n",
        ),
        ("m.py", "class Made:\n    pass\n"),
        (
            "n.py",
            "from m import Made\n\n\ndef take(made: Made):\n    return made\n\n\ndef kinds():\n    return [Made]\n\n\n\
             def both(made: Made = Made):\n    return made\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let jsts = usages(&mut client, tree.path(), &json!({"of": "a.ts"}));
    let python = usages(&mut client, tree.path(), &json!({"of": "m.py"}));

    assert!(
        jsts.starts_with("== a.ts (jsts): 4 definitions, used from 4 other files; "),
        "{jsts}"
    );
    assert!(
        jsts.contains("\nb.ts\n  4: return [Conf];  [read of Conf in reg]\n"),
        "{jsts}"
    );
    assert!(
        jsts.contains("\ne.ts\n  4: return new Conf();  [call of Conf in build]")
            && jsts.matches("return new Conf();").count() == 1,
        "a read that constructs the class is its call alone: {jsts}"
    );
    assert!(!jsts.contains("with no use listed"), "{jsts}");
    let uses = "\nn.py\n\
                \x20 4: def take(made: Made):  [type use of Made in n.take]\n\
                \x20 9: return [Made]  [read of Made in n.kinds]\n\
                \x20 12: def both(made: Made = Made):  [type use of Made in n.both]";
    assert!(
        python.contains(uses) && !python.contains("~import"),
        "each line once: {python}"
    );
}

#[test]
fn a_file_lists_a_line_that_extends_its_type_and_uses_it_too_as_an_implementor() {
    let tree = tree(&[
        ("a.ts", "export class Parent {}\n"),
        (
            "b.ts",
            "import { Parent } from \"./a\";\nexport class Child extends Parent {}\n",
        ),
        (
            "c.ts",
            "import { Parent } from \"./a\";\nexport class Twin extends Parent { twin() { return [Parent]; } }\n",
        ),
        ("p/Base.java", "package p;\npublic class Base { }\n"),
        (
            "p/Kid.java",
            "package p;\npublic class Kid extends Base { Base other; }\n",
        ),
        (
            "p/Two.java",
            "package p;\npublic class Two extends Base {\n}\n",
        ),
    ]);
    let mut client = compact(tree.path());

    for (file, row) in [
        (
            "a.ts",
            "\nb.ts\n  2: export class Child extends Parent {}  [implementor of Parent]\nc.ts\n  \
             2: export class Twin extends Parent { twin() { return [Parent]; } }  [implementor of Parent]",
        ),
        (
            "p/Base.java",
            "\np/Kid.java\n  2: public class Kid extends Base { Base other; }  [implementor of Base]\n\
             p/Two.java\n  2: public class Two extends Base {  [implementor of Base]",
        ),
    ] {
        for exact in [false, true] {
            let ask = json!({"of": file, "exact": exact});
            let answer = usages(&mut client, tree.path(), &ask);

            assert!(
                answer.contains(row) && !answer.contains("~import"),
                "exact: {exact}: {answer}"
            );
        }
    }
}

#[test]
fn a_rust_trait_counts_the_impls_that_give_it_to_types_outside_the_graph() {
    let tree = tree(&[
        ("Cargo.toml", "[package]\nname = \"app\"\n"),
        (
            "src/lib.rs",
            "mod held;\n\npub trait Tr {}\n\nimpl Tr for u32 {}\n\nimpl<T> Tr for Vec<T> {}\n\npub trait Other {}\n\n\
             impl Other for i64 {}\n",
        ),
        (
            "src/held.rs",
            "use crate::Tr;\n\npub struct Held;\n\nimpl Tr for Held {}\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "Tr"}));
    let file = usages(&mut client, tree.path(), &json!({"of": "src/lib.rs"}));
    let other = usages(&mut client, tree.path(), &json!({"of": "Other"}));

    assert!(
        answer.contains("src/held.rs")
            && answer.contains("\n2 impls give it to types outside the graph"),
        "{answer}"
    );
    assert!(
        file.contains("src/held.rs")
            && file.contains("\n3 impls give its traits to types outside the graph"),
        "{file}"
    );
    assert!(
        other.contains(": no bound use\n1 impl gives it to types outside the graph\n"),
        "{other}"
    );
}

#[test]
fn a_miss_answers_the_names_one_edit_from_it() {
    let tree = module();
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "Gret"}));

    assert_eq!(
        answer,
        "== Gret\n\
         no symbol Gret; names one edit from it: pkg.Greeter.Greet (go method) pkg/service.go:5; pkg.Service.Greet \
         (go method) pkg/service.go:19"
    );
}

#[test]
fn a_call_that_lacks_a_subject_or_names_an_unknown_language_answers_one_line() {
    let tree = module();
    let mut client = compact(tree.path());

    let missing = client.call("find_usages", &json!({"of": [" "]}));
    let unknown = client.call("find_usages", &json!({"of": "run", "language": "cobol"}));
    let long = client.call(
        "find_usages",
        &json!({"of": "run", "language": "x".repeat(5000)}),
    );
    let spelled = usages(
        &mut client,
        tree.path(),
        &json!({"names": "[\"run\"]", "language": "Go"}),
    );

    assert!(!missing.is_error && !unknown.is_error);
    assert!(
        long.text.starts_with("unknown language") && long.text.len() < 2000,
        "{} bytes",
        long.text.len()
    );
    assert_eq!(
        missing.text,
        "find_usages needs of: a symbol name or Owner.name, Name@path or Name@path:line, a file path, or path:10-40"
    );
    assert!(
        unknown
            .text
            .starts_with("unknown language \"cobol\"; valid: go, "),
        "{}",
        unknown.text
    );
    assert!(
        spelled.starts_with("== main.run (go function) "),
        "{spelled}"
    );
}

#[test]
fn a_call_answers_eight_subjects_and_names_the_ones_past_them() {
    let tree = module();
    let mut client = compact(tree.path());
    let subjects: Vec<String> = (0..10).map(|at| format!("none{at}")).collect();

    let answer = usages(&mut client, tree.path(), &json!({"of": subjects}));

    assert_eq!(answer.matches("\n\n== none").count(), 7, "{answer}");
    assert!(
        answer.ends_with("\n\n(2 subjects left out - call again with them: \"none8\", \"none9\")"),
        "{answer}"
    );
}

#[test]
fn a_cut_answer_stays_within_its_budget_and_names_the_files_it_left_out() {
    let calls: Vec<(String, String)> = (0..200)
        .map(|at| {
            (
                format!("use{at:03}/u.go"),
                format!(
                    "package use{at}\n\nimport \"example.com/m/lib\"\n\nfunc Use{at}() string {{\n\treturn \
                     lib.Target(\"{}\")\n}}\n",
                    "x".repeat(90)
                ),
            )
        })
        .collect();
    let mut files: Vec<(&str, &str)> = calls
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    files.push(("go.mod", "module example.com/m\n\ngo 1.22\n"));
    files.push((
        "lib/target.go",
        "package lib\n\nfunc Target(text string) string {\n\treturn text\n}\n",
    ));
    let tree = tree(&files);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "Target"}));
    let (shown, cut) = answer.rsplit_once('\n').expect("a cut line");
    let listed = shown.lines().filter(|line| line.ends_with("/u.go")).count();

    assert!(answer.len() <= 20_000, "{} bytes", answer.len());
    assert!(
        answer
            .starts_with("== lib.Target (go function) lib/target.go:3-5: 200 calls in 200 files\n")
    );
    assert!(listed > 100 && listed < 200, "{listed} files listed");
    assert!(
        cut.starts_with(&format!(
            "also in {} files: use{listed:03}/u.go (1), ",
            200 - listed
        )),
        "{cut}"
    );
    assert!(cut.ends_with(" more"), "{cut}");
}

#[test]
fn a_file_that_does_not_fit_is_named_and_each_later_one_that_fits_is_shown() {
    let users = |package: &str, count: usize| {
        let users = (0..count)
            .map(|at| {
                format!(
                    "func use{at}() {{\n\tlib.Target(\"{}\")\n}}\n",
                    "x".repeat(90)
                )
            })
            .collect::<Vec<_>>()
            .concat();
        format!("package {package}\n\nimport \"example.com/m/lib\"\n\n{users}")
    };
    let tree = tree(&[
        ("go.mod", "module example.com/m\n\ngo 1.22\n"),
        (
            "lib/target.go",
            "package lib\n\nfunc Target(text string) string {\n\treturn text\n}\n",
        ),
        ("a/u.go", &users("a", 1)),
        ("b/u.go", &users("b", 300)),
        ("c/u.go", &users("c", 1)),
        ("d/u.go", &users("d", 1)),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "Target"}));
    let files: Vec<&str> = (answer.lines())
        .filter(|line| line.ends_with("/u.go"))
        .collect();

    assert_eq!(files, ["a/u.go", "c/u.go", "d/u.go"], "{answer}");
    assert!(
        answer.ends_with("\nalso in 1 file: b/u.go (300)"),
        "{answer}"
    );
}

#[test]
fn a_first_file_that_passes_the_budget_alone_is_cut_at_a_row_and_counts_the_rows_past_it() {
    let users = |package: &str, count: usize| {
        let users = (0..count)
            .map(|at| {
                format!(
                    "func use{at}() {{\n\tlib.Target(\"{}\")\n}}\n",
                    "x".repeat(90)
                )
            })
            .collect::<Vec<_>>()
            .concat();
        format!("package {package}\n\nimport \"example.com/m/lib\"\n\n{users}")
    };
    let tree = tree(&[
        ("go.mod", "module example.com/m\n\ngo 1.22\n"),
        (
            "lib/target.go",
            "package lib\n\nfunc Target(text string) string {\n\treturn text\n}\n",
        ),
        ("a/u.go", &users("a", 300)),
        ("b/u.go", &users("b", 2)),
        ("c/u.go", &users("c", 1)),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "Target"}));
    let first_row = format!(
        "\na/u.go\n  6: lib.Target(\"{}\")  [call in a.use0]",
        "x".repeat(90)
    );
    let shown = answer.matches("  [call in a.use").count();

    assert!(answer.len() <= 20_000, "{} bytes", answer.len());
    assert!(answer.contains(&first_row), "{answer}");
    assert!(shown > 100 && shown < 300, "{shown} rows shown");
    assert!(
        answer.contains(&format!("\n  +{} more here\n", 300 - shown)),
        "{answer}"
    );
}

#[test]
fn a_list_that_read_a_hundred_files_that_do_not_fit_leaves_out_the_rest_unread() {
    let users = |package: &str, count: usize| {
        let read = format!("\treturn lib.Target + \"{}\"\n", "x".repeat(200));
        let users = (0..count)
            .map(|at| format!("func use{at}() string {{\n{read}}}\n"))
            .collect::<Vec<_>>()
            .concat();
        format!("package {package}\n\nimport \"example.com/m/lib\"\n\n{users}")
    };
    let large: Vec<(String, String)> = (0..100)
        .map(|at| (format!("b{at:03}/u.go"), users("b", 100)))
        .collect();
    let (first, last) = (users("a", 1), users("c", 1));
    let mut files: Vec<(&str, &str)> = large
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    files.extend([
        ("go.mod", "module example.com/m\n\ngo 1.22\n"),
        ("lib/target.go", "package lib\n\nconst Target = \"t\"\n"),
        ("a/u.go", first.as_str()),
        ("c/u.go", last.as_str()),
    ]);
    let tree = tree(&files);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "Target"}));

    assert!(answer.contains("\na/u.go\n"), "{answer}");
    assert!(!answer.contains("\nc/u.go\n"), "{answer}");
    assert!(answer.contains("\nalso in 101 files: "), "{answer}");
}

#[test]
fn a_file_used_in_and_outside_definitions_past_the_budget_leaves_bytes_for_both_lists() {
    let scripts: Vec<(String, String)> = (0..300)
        .flat_map(|at| {
            let call = format!("target(\"{}\")\n", "x".repeat(90));
            [
                (
                    format!("calls/c{at:03}.py"),
                    format!("from lib import target\n\n\ndef use():\n    {call}"),
                ),
                (
                    format!("tops/t{at:03}.py"),
                    format!("from lib import target\n\n{call}"),
                ),
            ]
        })
        .collect();
    let mut files: Vec<(&str, &str)> = scripts
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    files.push(("lib.py", "def target(text):\n    return text\n"));
    let tree = tree(&files);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "lib.py"}));
    let listed = |directory: &str| {
        (answer.lines())
            .filter(|line| line.starts_with(directory))
            .count()
    };
    let cuts = (answer.lines())
        .filter(|line| line.starts_with("also in "))
        .count();

    assert!(answer.len() <= 20_000, "{} bytes", answer.len());
    assert!(listed("calls/") > 50, "{answer}");
    assert!(listed("tops/") > 0, "{answer}");
    assert_eq!(cuts, 2, "{answer}");
}

#[test]
fn sections_that_pass_the_budget_at_their_least_name_fewer_of_the_files_they_leave_out() {
    let names: Vec<String> = (0..8).map(|at| format!("target{at}")).collect();
    let imports: String = names.iter().fold(String::new(), |mut text, name| {
        let _ = writeln!(text, "from {name} import {name}");
        text
    });
    let calls = |indent: &str| {
        names.iter().fold(String::new(), |mut text, name| {
            let _ = writeln!(text, "{indent}{name}(\"{}\")", "x".repeat(90));
            text
        })
    };
    let mut files: Vec<(String, String)> = (names.iter())
        .map(|name| {
            (
                format!("{name}.py"),
                format!("def {name}(text):\n    return text\n"),
            )
        })
        .collect();
    for at in 0..100 {
        files.push((
            format!("calls/c{at:03}.py"),
            format!("{imports}\n\ndef use():\n{}", calls("    ")),
        ));
        files.push((
            format!("tops/t{at:03}.py"),
            format!("{imports}\n{}", calls("")),
        ));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let tree = tree(&files);
    let mut client = compact(tree.path());
    let subjects: Vec<String> = names.iter().map(|name| format!("{name}.py")).collect();

    let answer = usages(&mut client, tree.path(), &json!({"of": subjects}));

    assert!(answer.len() <= 20_000, "{} bytes", answer.len());
    assert_eq!(answer.matches("\nalso in ").count(), 16, "{answer}");
}

#[test]
fn a_file_marks_the_read_a_closure_holds_apart_from_the_read_beside_it() {
    let tree = tree(&[
        ("go.mod", "module example.com/v\n\ngo 1.22\n"),
        (
            "pkg/hook.go",
            "package pkg\n\n// Hook runs.\nfunc Hook() {}\n",
        ),
        (
            "main.go",
            "package main\n\nimport \"example.com/v/pkg\"\n\nfunc main() {\n\tf := pkg.Hook\n\tf()\n\
             \tgo func() {\n\t\tg := pkg.Hook\n\t\tg()\n\t}()\n}\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "pkg/hook.go"}));

    assert_eq!(
        answer,
        "== pkg/hook.go (go): 1 definition, used from 1 other file; imported or included by 1 file\n\
         the go graph counts the files whose import names this file's package, the same ones for every file of the \
         package and none for a _test.go file\n\
         main.go\n\
         \x20 6: f := pkg.Hook  [read of Hook in main.main]\n\
         \x20 9: g := pkg.Hook  [read of Hook in a closure in main.main]\n\
         a closure runs when it is called, not necessarily when the definition that holds it runs"
    );
}

#[test]
fn a_file_lists_a_function_read_as_a_value_and_answers_a_language_that_leaves_it_out() {
    let tree = tree(&[
        ("go.mod", "module example.com/v\n\ngo 1.22\n"),
        (
            "pkg/hook.go",
            "package pkg\n\n// Hook runs.\nfunc Hook() {}\n",
        ),
        (
            "main.go",
            "package main\n\nimport \"example.com/v/pkg\"\n\nfunc main() {\n\tf := pkg.Hook\n\tf()\n}\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "pkg/hook.go"}));
    let other = usages(
        &mut client,
        tree.path(),
        &json!({"of": ["pkg/hook.go", "pkg/hook.go:4"], "language": "python"}),
    );

    assert_eq!(
        answer,
        "== pkg/hook.go (go): 1 definition, used from 1 other file; imported or included by 1 file\n\
         the go graph counts the files whose import names this file's package, the same ones for every file of the \
         package and none for a _test.go file\n\
         main.go\n\
         \x20 6: f := pkg.Hook  [read of Hook in main.main]"
    );
    assert_eq!(
        other,
        "== pkg/hook.go\n\
         pkg/hook.go is in the go graph, which language leaves out - drop language, or name go\n\
         \n\
         == pkg/hook.go:4\n\
         pkg/hook.go is in the go graph, which language leaves out - drop language, or name go"
    );
}

#[test]
fn a_file_lists_the_implementors_of_its_parent_types_in_other_files() {
    let tree = tree(&[
        ("go.mod", "module example.com/s\n\ngo 1.22\n"),
        (
            "shape.go",
            "package s\n\ntype Shape interface {\n\tArea() int\n}\n",
        ),
        (
            "square.go",
            "package s\n\ntype Square struct{}\n\nfunc (Square) Area() int {\n\treturn 1\n}\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let answer = usages(&mut client, tree.path(), &json!({"of": "shape.go"}));

    assert!(
        answer.contains(
            "\nsquare.go\n  3: type Square struct{}  [implementor by its methods of Shape"
        ),
        "{answer}"
    );
}

#[test]
fn a_subject_past_two_hundred_bytes_is_echoed_cut() {
    let tree = module();
    let mut client = compact(tree.path());
    let long = "x".repeat(5000);

    let answer = usages(&mut client, tree.path(), &json!({"of": long}));

    let cut = format!("{}…", "x".repeat(200));
    assert_eq!(
        answer,
        format!(
            "== {cut}\nno symbol {cut}, and no name near it - grep finds text that is no symbol"
        )
    );
}

#[test]
fn a_symbol_whose_count_of_arguments_turned_away_every_call_of_its_name_says_none_can_call_it() {
    let tree = tree(&[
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
            "export function measure(u: any) {\n  return u.size(2, 3);\n}\n",
        ),
    ]);
    let mut client = compact(tree.path());

    let symbol = usages(&mut client, tree.path(), &json!({"of": "Box.size"}));

    assert_eq!(
        symbol,
        "== Box.size (jsts method) src/box.ts:2-4: no bound use\n\
         the graph records no use of it: an entry point, dead code, or a use it cannot see, as dynamic dispatch\n\
         1 call of the name bound no definition at a count of arguments it does not take; none of them can call it"
    );
}

#[test]
fn a_symbol_a_file_and_a_span_count_the_calls_of_a_name_whose_count_of_arguments_they_do_not_take()
{
    let tree = tree(&[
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
    ]);
    let mut client = compact(tree.path());

    let symbol = usages(&mut client, tree.path(), &json!({"of": "Box.size"}));
    let file = usages(&mut client, tree.path(), &json!({"of": "src/box.ts"}));
    let span = usages(&mut client, tree.path(), &json!({"of": "src/box.ts:2-4"}));

    assert_eq!(
        symbol,
        "== Box.size (jsts method) src/box.ts:2-4: no bound use\n\
         1 call of the name bound no definition, since several may be meant; nearest the definition first:\n\
         \x20 src/use.ts:2: return u.size(2, 3) + u.size(...xs);  [call in measure]\n\
         1 call of the name bound no definition at a count of arguments it does not take; none of them can call it"
    );
    assert!(
        file.ends_with(
            "\n1 call of these names bound no definition at a count of arguments the definition here does not take, \
             so none calls it: size 1"
        ),
        "{file}"
    );
    assert!(
        span.ends_with(
            "\n1 call of its name bound no definition at a count of arguments it does not take; none of them can \
             call it"
        ),
        "{span}"
    );
}

#[test]
fn a_method_a_file_and_a_span_count_the_calls_that_no_include_of_their_file_lets_bind() {
    let tree = tree(AN_INCLUDE_TWO_HEADERS_MATCH);
    let mut client = compact(tree.path());

    let method = usages(
        &mut client,
        tree.path(),
        &json!({"of": "WidgetManager.refreshLayouts"}),
    );
    let file = usages(&mut client, tree.path(), &json!({"of": "ui/manager.cpp"}));
    let span = usages(&mut client, tree.path(), &json!({"of": "ui/manager.cpp:5"}));

    assert_eq!(
        method,
        "== WidgetManager::refreshLayouts (cpp method) ui/manager.cpp:5: no bound use\n\
         2 calls of the name bound no definition, since no include of their file reaches the method; nearest the \
         definition first:\n\
         \x20 game/resize.cpp:5: g_widgets->refreshLayouts(1);  [call in onResize]\n\
         \x20 game/resize.cpp:10: manager->refreshLayouts(2);  [call in onTheme]"
    );
    assert!(
        file.ends_with(
            "\n2 calls of these names bound no definition, since no include of their file reaches the method: \
             refreshLayouts 2"
        ),
        "{file}"
    );
    assert!(
        span.ends_with(
            "\n2 calls of its name bound no definition, since no include of their file reaches the method"
        ),
        "{span}"
    );
}

/// A TypeScript tree with a call in a definition, a call at file scope and a call of a method name two classes define.
fn edited_tree() -> tempfile::TempDir {
    tree(&[
        (
            "m.ts",
            "export function target(): number {\n  return 1;\n}\n\nexport function caller(): number {\n  target();\n  \
             return 0;\n}\n",
        ),
        ("n.ts", "import { target } from './m';\n\ntarget();\n"),
        ("a.ts", "export class A {\n  run(): void {}\n}\n"),
        ("b.ts", "export class B {\n  run(): void {}\n}\n"),
        (
            "c.ts",
            "export function go(x: any): void {\n  x.run();\n}\n",
        ),
    ])
}

#[test]
fn a_use_in_a_file_whose_size_changed_since_the_build_is_marked_with_the_way_to_read_it_again() {
    let tree = edited_tree();
    let mut command = Client::command(&[tree.path()], "off");
    command.env("KARTTA_TOOLS", "compact");
    let mut client = Client::launch(command);
    let asked = json!({"of": ["target", "A.run"]});
    let before = usages(&mut client, tree.path(), &asked);
    for edited in ["m.ts", "c.ts"] {
        let path = tree.path().join(edited);
        let text = std::fs::read_to_string(&path).expect("the file reads");
        std::fs::write(&path, format!("// moved\n{text}")).expect("the file is written");
    }
    std::fs::remove_file(tree.path().join("n.ts")).expect("the file is removed");

    let after = usages(&mut client, tree.path(), &asked);
    let exact = usages(
        &mut client,
        tree.path(),
        &json!({"of": "target", "exact": true}),
    );

    assert_eq!(
        before,
        "== target (jsts function) m.ts:1-3: 1 call in 1 file; file-level code of 1 file\n\
         m.ts\n\
         \x20 6: target();  [call in caller]\n\
         file-level code of 1 file uses it:\n\
         n.ts\n\
         \x20 3: target();  [first use in file-level code] ~import\n\
         \n\
         == A.run (jsts method) a.ts:2: no bound use\n\
         1 call of the name bound no definition, since several may be meant; nearest the definition first:\n\
         \x20 c.ts:2: x.run();  [call in go]\n\
         ~import bound through what the caller's file imports or includes, or to one of several overloads; unmarked \
         bound exactly, and exact: true lists those alone"
    );
    assert_eq!(
        after,
        "== target (jsts function) m.ts:1-3: 1 call in 1 file; file-level code of 1 file\n\
         m.ts (changed since indexed)\n\
         \x20 6: export function caller(): number {  [call in caller]\n\
         file-level code of 1 file uses it:\n\
         n.ts (changed since indexed)\n\
         \x20 3:   [first use in file-level code] ~import\n\
         \n\
         == A.run (jsts method) a.ts:2: no bound use\n\
         1 call of the name bound no definition, since several may be meant; nearest the definition first:\n\
         \x20 c.ts:2: export function go(x: any): void {  [call in go] (changed since indexed)\n\
         ~import bound through what the caller's file imports or includes, or to one of several overloads; unmarked \
         bound exactly, and exact: true lists those alone\n\
         a file marked (changed since indexed) is not as the index read it, so a use may sit on another line now; \
         index_stats with root and refresh: true reads it again"
    );
    assert!(
        exact.contains("\nm.ts (changed since indexed)\n")
            && !exact.contains("n.ts (changed")
            && exact.ends_with(
                "\na file marked (changed since indexed) is not as the index read it, so a use may sit on another \
                 line now; index_stats with root and refresh: true reads it again"
            ),
        "{exact}"
    );
}
