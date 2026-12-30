//! What an answer says of the kinds of definition a language leaves out of its graph, in both tool sets, driven over
//! stdio as an agent's client drives it.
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

use common::{Client, read_from, tree};

const PANEL_NUT: &str = "let rowHeight = 10\nlet sizes = [1, 2, 3]\nlocal rowCount = 3\nconst MAX_ROWS = 5\n\n\
                         function drawRows() {\n  return rowHeight * rowCount + MAX_ROWS\n}\n\n\
                         return { rowHeight, drawRows }\n";

const PANEL_LUA: &str = "local line_width = 10\n\nlocal function draw_lines()\n  return line_width\nend\n\n\
                         return { draw_lines = draw_lines }\n";

const QUIRREL: &str = "the quirrel graph records no variable or table slot that holds a plain value, except a slot \
                       written directly in a top-level let or local table";

const LUA: &str = "the lua graph records no variable or table field that holds a plain value";

const MAIN_JAVA: &str = "class Main {\n  int width;\n  void draw() { int depth = width; }\n}\n";

/// A script of each of two languages that leave a variable out, and a class of one that records all it declares.
fn panels() -> tempfile::TempDir {
    tree(&[
        ("ui/panel.nut", PANEL_NUT),
        ("ui/panel.lua", PANEL_LUA),
        ("app/Main.java", MAIN_JAVA),
    ])
}

/// What the set `tools` answers each of `calls` over `tree`, with `content_index` as `KARTTA_GREP_INDEX`.
fn answers(
    tree: &tempfile::TempDir,
    [tools, content_index]: [&str; 2],
    calls: &[(&str, Value)],
) -> Vec<String> {
    answers_on_threads("4", tree, [tools, content_index], calls)
}

/// As [`answers`], from a server with `threads` as `KARTTA_THREADS`.
fn answers_on_threads(
    threads: &str,
    tree: &tempfile::TempDir,
    [tools, content_index]: [&str; 2],
    calls: &[(&str, Value)],
) -> Vec<String> {
    let mut command = Client::command(&[tree.path()], "off");
    command
        .env("KARTTA_TOOLS", tools)
        .env("KARTTA_GREP_INDEX", content_index)
        .env("KARTTA_THREADS", threads);
    let mut client = Client::launch(command);
    (calls.iter())
        .map(|(tool, arguments)| {
            let mut arguments = arguments.clone();
            arguments["root"] = json!(tree.path());
            let answer = client.answer(tool, &arguments);
            if tools == "compact" {
                read_from(&answer, tree.path()).to_owned()
            } else {
                answer
            }
        })
        .collect()
}

#[test]
fn a_compact_answer_ends_with_the_kinds_the_graph_of_an_outline_or_of_a_missed_name_leaves_out() {
    let tree = panels();

    let answers = answers(
        &tree,
        ["compact", "memory"],
        &[
            ("read_definitions", json!({"names": "ui/panel.nut"})),
            (
                "read_definitions",
                json!({"names": ["ui/panel.nut", "rowHeight", "rowCount"]}),
            ),
            ("find_usages", json!({"of": ["rowHeight", "rowCount"]})),
            (
                "find_call_path",
                json!({"from": "rowHeight", "to": "drawRows"}),
            ),
        ],
    );

    let outline =
        "== ui/panel.nut (quirrel): 2 definitions\n4 const MAX_ROWS\n6-8 function drawRows()";
    let both =
        format!("({QUIRREL}, and quirrel files spell rowHeight, rowCount - grep finds them)");
    assert_eq!(
        answers,
        [
            format!("{outline}\n\n({QUIRREL} - grep for one)"),
            format!(
                "{outline}\n\n== rowHeight: no definition, and no name near it\n\n\
                 == rowCount: no definition, and no name near it\n\n{both}"
            ),
            format!(
                "== rowHeight\nno symbol rowHeight, and no name near it - grep finds text that is no symbol\n\n\
                 == rowCount\nno symbol rowCount, and no name near it - grep finds text that is no symbol\n\n{both}"
            ),
            format!(
                "from \"rowHeight\" selects no function: no definition of that name, nor one near it\n\n\
                 ({QUIRREL}, and a quirrel file spells rowHeight - grep finds it)"
            ),
        ]
    );
}

#[test]
fn names_that_files_of_two_languages_spell_get_a_line_for_each_language() {
    let tree = panels();

    let answers = answers(
        &tree,
        ["compact", "memory"],
        &[(
            "read_definitions",
            json!({"names": ["rowHeight", "line_width"]}),
        )],
    );

    let closing = format!(
        "\n\n({QUIRREL}, and a quirrel file spells rowHeight - grep finds it)\n\
         ({LUA}, and a lua file spells line_width - grep finds it)"
    );
    assert!(answers[0].ends_with(&closing), "{}", answers[0]);
}

#[test]
fn a_missed_name_that_no_searched_file_of_a_language_leaving_kinds_out_spells_closes_with_nothing()
{
    let tree = panels();
    let miss = |name: &str| format!("== {name}: no definition, and no name near it");

    let answers = answers(
        &tree,
        ["compact", "memory"],
        &[
            ("read_definitions", json!({"names": "rowHigh_t"})),
            ("read_definitions", json!({"names": "depth"})),
            ("read_definitions", json!({"names": "rowHeight@app/"})),
            (
                "read_definitions",
                json!({"names": "rowHeight", "language": "lua"}),
            ),
        ],
    );

    assert_eq!(
        answers,
        [
            miss("rowHigh_t"),
            miss("depth"),
            miss("rowHeight@app/"),
            "== rowHeight: no definition in lua, and no name near it".to_owned(),
        ]
    );
}

#[test]
fn a_call_reads_1000_files_at_most_to_say_which_languages_spell_the_names_it_misses() {
    let paths: Vec<String> = (0..1001).map(|at| format!("ui/{at}.nut")).collect();
    let files: Vec<(&str, &str)> = (paths.iter())
        .map(|path| (path.as_str(), "let rowHeight = 10\n"))
        .collect();
    let tree = tree(&files);

    let answers = answers(
        &tree,
        ["compact", "memory"],
        &[
            (
                "read_definitions",
                json!({"names": ["rowHeight", "rowHeigh"]}),
            ),
            (
                "read_definitions",
                json!({"names": ["rowHeigh", "rowHeight"]}),
            ),
        ],
    );

    let spelled = format!("\n\n({QUIRREL}, and a quirrel file spells rowHeight - grep finds it)");
    assert!(answers[0].ends_with(&spelled), "{}", answers[0]);
    assert!(!answers[1].contains("(the quirrel graph"), "{}", answers[1]);
}

#[test]
fn the_files_a_call_reads_for_the_names_it_misses_are_the_first_1000_on_any_number_of_threads() {
    let declared = |at: usize| match at {
        999 => "let rowHeight = 10\nlet rowCounts = [3]\n",
        1000 => "let rowHeights = [10]\nlet rowCount = 3\n",
        _ => "let rowHeights = [10]\nlet rowCounts = [3]\n",
    };
    let paths: Vec<String> = (0..2000).map(|at| format!("ui/{at:04}.nut")).collect();
    let files: Vec<(&str, &str)> = (paths.iter().enumerate())
        .map(|(at, path)| (path.as_str(), declared(at)))
        .collect();
    let tree = tree(&files);
    let calls = ["rowHeight", "rowCount"].repeat(3);
    let calls: Vec<(&str, Value)> = (calls.into_iter())
        .map(|name| ("read_definitions", json!({"names": name})))
        .collect();

    for threads in ["1", "2", "3", "8"] {
        let answers = answers_on_threads(threads, &tree, ["compact", "memory"], &calls);

        let spelled =
            format!("\n\n({QUIRREL}, and a quirrel file spells rowHeight - grep finds it)");
        for answer in answers.chunks(2) {
            assert!(answer[0].ends_with(&spelled), "{threads}: {}", answer[0]);
            assert!(
                !answer[1].contains("(the quirrel graph"),
                "{threads}: {}",
                answer[1]
            );
        }
    }
}

#[test]
fn an_outline_that_lists_nothing_states_the_kinds_left_out_unless_the_file_is_empty_or_unread() {
    let tree = tree(&[
        ("sizes.nut", "let rowHeight = 10\n"),
        ("empty.nut", ""),
        (
            "diagnose.m",
            "% out = diagnose(a)\nfunction out = diagnose(a)\nend\n",
        ),
    ]);
    let unread = "not read - it opens as a MATLAB or Octave script does, not as Objective-C; grep finds its text";

    let compact = ["sizes.nut", "empty.nut", "diagnose.m"]
        .map(|file| ("read_definitions", json!({"names": file})));
    let compact = answers(&tree, ["compact", "memory"], &compact);
    let explicit = answers(
        &tree,
        ["explicit", "memory"],
        &[
            ("index_root", json!({})),
            ("file_outline", json!({"file": "sizes.nut"})),
            ("file_outline", json!({"file": "empty.nut"})),
            ("file_outline", json!({"file": "diagnose.m"})),
        ],
    );

    assert_eq!(
        compact,
        [
            format!(
                "== sizes.nut (quirrel): no definitions - its language found none in it, or could not parse it\n\n\
                 ({QUIRREL} - grep for one)"
            ),
            "== empty.nut (quirrel): the file is empty".to_owned(),
            format!("== diagnose.m (cpp): {unread}"),
        ]
    );
    assert_eq!(
        explicit[1..],
        [
            format!(
                "<outline of=\"sizes.nut\" total=\"0\">\nno definitions recorded - the graph holds this file but \
                 lists none: its parse failed, or it declares none; index_stats reports whether the language has \
                 files without symbols\n<note>{QUIRREL} - grep for one</note>\n</outline>"
            ),
            "<outline of=\"empty.nut\" total=\"0\">the file is empty</outline>".to_owned(),
            format!("<outline of=\"diagnose.m\" total=\"0\">{unread}</outline>"),
        ]
    );
}

#[test]
fn a_missed_name_closes_with_nothing_where_the_index_holds_no_content_index() {
    let tree = panels();

    let answers = answers(
        &tree,
        ["compact", ""],
        &[("read_definitions", json!({"names": "rowHeight"}))],
    );

    assert_eq!(
        answers,
        ["== rowHeight: no definition, and no name near it"]
    );
}

#[test]
fn an_outline_and_a_miss_in_a_tree_of_a_language_that_records_every_kind_say_nothing_of_kinds() {
    let tree = tree(&[("app/Main.java", MAIN_JAVA)]);

    let compact = answers(
        &tree,
        ["compact", "memory"],
        &[
            (
                "read_definitions",
                json!({"names": ["app/Main.java", "depth"]}),
            ),
            ("find_usages", json!({"of": "depth"})),
        ],
    );
    let explicit = answers(
        &tree,
        ["explicit", "memory"],
        &[
            ("index_root", json!({})),
            ("find_references", json!({"name": "depth"})),
            ("file_outline", json!({"file": "app/Main.java"})),
        ],
    );

    assert_eq!(
        compact,
        [
            "== app/Main.java (jvm): 3 definitions\n1-4 class Main\n2 int width - in Main\n3 void draw() - in Main\n\n\
             == depth: no definition, and no name near it",
            "== depth\nno symbol depth, and no name near it - grep finds text that is no symbol",
        ]
    );
    assert_eq!(
        explicit[1],
        "<references of=\"depth\" total=\"0\">no symbol matches - find_symbols can pin the exact name</references>"
    );
    assert!(!explicit[2].contains("<note>"), "{}", explicit[2]);
}

#[test]
fn an_explicit_miss_and_outline_carry_the_kinds_left_out_as_a_note() {
    let tree = panels();
    let spelled =
        format!("<note>{QUIRREL}, and a quirrel file spells rowHeight - grep finds it</note>");

    let answers = answers(
        &tree,
        ["explicit", "memory"],
        &[
            ("index_root", json!({})),
            ("file_outline", json!({"file": "ui/panel.nut"})),
            (
                "read_definitions",
                json!({"names": ["rowHeight", "drawRows"]}),
            ),
            ("find_references", json!({"name": "rowHeight"})),
            ("find_callers", json!({"name": "rowHeight"})),
            ("find_callees", json!({"name": "rowHeight"})),
            ("find_implementations", json!({"name": "rowHeight"})),
            (
                "find_call_path",
                json!({"from": "rowHeight", "to": "drawRows"}),
            ),
        ],
    );

    let closing = |element: &str| format!("\n{spelled}\n</{element}>");
    assert!(
        answers[1].ends_with(&format!(
            "\n<note>{QUIRREL} - grep for one</note>\n</outline>"
        )),
        "{}",
        answers[1]
    );
    for (answer, element) in answers[2..].iter().zip([
        "definitions",
        "references",
        "callers",
        "callees",
        "implementations",
        "call_path",
    ]) {
        assert!(answer.ends_with(&closing(element)), "{answer}");
    }
}
