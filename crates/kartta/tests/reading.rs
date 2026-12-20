//! What a name that selected no symbol names instead, across the graphs a query searched.

use kartta_lang::{LocalCall, SymbolId};

use kartta::{
    Conventions, Extraction, Graph, Limits, Selector, SiteQuery, Symbol, SymbolKind, UnmatchedKind,
    ask_reading, is_parent, namesakes, nearest_definitions, references_of_word, selects_as_callers,
    suggestions, unmatched,
};

fn graph(files: &[(&str, Vec<Symbol>)]) -> Graph {
    let mut graph = Graph::new(Conventions::default());
    for (path, symbols) in files {
        let mut extraction = Extraction::default();
        (*path).clone_into(&mut extraction.file);
        extraction.symbols.clone_from(symbols);
        graph.insert(&extraction);
    }
    graph
}

fn qualified(name: &str, qualified_name: &str, kind: SymbolKind) -> Symbol {
    let mut symbol = Symbol::new(name, kind, 1, 2);
    qualified_name.clone_into(&mut symbol.qualified_name);
    symbol
}

fn close(qualified_name: &str) -> Symbol {
    let mut symbol = qualified("Close", qualified_name, SymbolKind::Method);
    symbol.owner = Some("Store".to_owned());
    symbol
}

#[test]
fn a_suffix_several_definitions_end_with_names_them_all() {
    let go = graph(&[
        ("a/store.go", vec![close("a.Store.Close")]),
        ("b/store.go", vec![close("b.Store.Close")]),
    ]);
    let searched = [("go", &go)];

    let named = unmatched(
        searched.into_iter(),
        Selector::new("Store.Close", None),
        |_| true,
        5,
    )
    .expect("two definitions end with the name");

    assert_eq!(named.kind, UnmatchedKind::Several);
    assert_eq!(named.total, 2);
    let listed: Vec<_> = named
        .listed
        .iter()
        .map(|(family, definition)| (*family, definition.qualified_name))
        .collect();
    assert_eq!(listed, [("go", "a.Store.Close"), ("go", "b.Store.Close")]);
}

#[test]
fn a_name_defined_only_outside_its_path_prefix_counts_the_definitions_in_every_graph() {
    let go = graph(&[(
        "lib/parse.go",
        vec![qualified("parse", "lib.parse", SymbolKind::Function)],
    )]);
    let python = graph(&[
        (
            "tools/parse.py",
            vec![qualified("parse", "tools.parse", SymbolKind::Function)],
        ),
        (
            "tools/more.py",
            vec![qualified("parse", "more.parse", SymbolKind::Function)],
        ),
    ]);
    let searched = [("go", &go), ("python", &python)];

    let named = unmatched(
        searched.into_iter(),
        Selector::new("parse", Some("app/")),
        |_| true,
        2,
    )
    .expect("the definitions lie outside app/");

    assert_eq!(named.kind, UnmatchedKind::OutsidePrefix);
    assert_eq!(named.total, 3, "every definition outside the prefix");
    let families: Vec<&str> = named.listed.iter().map(|(family, _)| *family).collect();
    assert_eq!(families, ["go", "python"], "the first two, graph by graph");
}

#[test]
fn several_definitions_under_the_prefix_come_before_those_outside_it() {
    let go = graph(&[
        ("a/store.go", vec![close("a.Store.Close")]),
        ("a/other.go", vec![close("other.Store.Close")]),
        ("b/store.go", vec![close("b.Store.Close")]),
    ]);

    let named = unmatched(
        [("go", &go)].into_iter(),
        Selector::new("Store.Close", Some("a/")),
        |_| true,
        5,
    )
    .expect("two definitions under a/ end with the name");

    assert_eq!(named.kind, UnmatchedKind::Several);
    assert_eq!(named.total, 2, "only those under the prefix");
    let files: Vec<&str> = named
        .listed
        .iter()
        .map(|(_, definition)| definition.file)
        .collect();
    assert_eq!(files, ["a/other.go", "a/store.go"]);
}

#[test]
fn a_name_that_names_one_definition_under_its_prefix_or_none_names_nothing_instead() {
    let go = graph(&[(
        "app/parse.go",
        vec![qualified("parse", "app.parse", SymbolKind::Function)],
    )]);
    let ask = |name, prefix| {
        unmatched(
            [("go", &go)].into_iter(),
            Selector::new(name, prefix),
            |_| true,
            5,
        )
    };

    assert_eq!(ask("parse", Some("app/")), None, "one under the prefix");
    assert_eq!(ask("parse", None), None, "one, with no prefix");
    assert_eq!(ask("absent", Some("app/")), None, "none at all");
}

#[test]
fn a_name_with_one_definition_under_its_prefix_and_others_outside_names_only_those_outside() {
    let go = graph(&[
        (
            "app/parse.go",
            vec![qualified("parse", "app.parse", SymbolKind::Function)],
        ),
        (
            "lib/parse.go",
            vec![qualified("parse", "lib.parse", SymbolKind::Function)],
        ),
    ]);

    let named = unmatched(
        [("go", &go)].into_iter(),
        Selector::new("parse", Some("app/")),
        |_| true,
        5,
    )
    .expect("one definition lies outside app/");

    assert_eq!(named.kind, UnmatchedKind::OutsidePrefix);
    assert_eq!(named.total, 1, "the one under the prefix is not counted");
    let files: Vec<&str> = named
        .listed
        .iter()
        .map(|(_, definition)| definition.file)
        .collect();
    assert_eq!(files, ["lib/parse.go"]);
}

fn overloads(qualified_name: &str) -> Graph {
    let at = |line| {
        let mut symbol = qualified("parse", qualified_name, SymbolKind::Function);
        (symbol.line, symbol.end_line) = (line, line + 1);
        symbol
    };
    graph(&[("app/parse.cpp", vec![at(1), at(5)])])
}

#[test]
fn a_line_no_definition_starts_on_names_the_definitions_of_its_file_as_off_the_line() {
    let cpp = overloads("app::parse");
    let ask = |line| {
        unmatched(
            [("cpp", &cpp)].into_iter(),
            Selector::new("parse", Some("app/parse.cpp")).with_line(line),
            |_| true,
            5,
        )
    };

    let off = ask(Some(9)).expect("two definitions lie off line 9");
    let beside = ask(Some(5)).expect("one definition lies off line 5");

    assert_eq!((off.kind, off.total), (UnmatchedKind::OffLine, 2));
    assert_eq!(beside.kind, UnmatchedKind::OffLine);
    assert_eq!((beside.total, beside.listed[0].1.line), (1, 1));
}

#[test]
fn a_line_with_no_path_prefix_misses_off_the_line() {
    let cpp = overloads("app::parse");

    let named = unmatched(
        [("cpp", &cpp)].into_iter(),
        Selector::new("parse", None).with_line(Some(9)),
        |_| true,
        5,
    )
    .expect("two definitions lie off line 9");

    assert_eq!(named.kind, UnmatchedKind::OffLine);
}

#[test]
fn a_line_with_every_definition_outside_the_prefix_misses_outside_it() {
    let cpp = overloads("app::parse");

    let named = unmatched(
        [("cpp", &cpp)].into_iter(),
        Selector::new("parse", Some("lib/")).with_line(Some(1)),
        |_| true,
        5,
    )
    .expect("two definitions lie outside lib/");

    assert_eq!((named.kind, named.total), (UnmatchedKind::OutsidePrefix, 2));
}

#[test]
fn a_definition_the_line_keeps_out_makes_the_miss_off_the_line_whatever_lies_outside_the_prefix() {
    let parse = qualified("parse", "parse", SymbolKind::Function);
    for files in [
        ["app/parse.cpp", "lib/parse.cpp"],
        ["lib/parse.cpp", "app/parse.cpp"],
    ] {
        let cpp = graph(&[
            (files[0], vec![parse.clone()]),
            (files[1], vec![parse.clone()]),
        ]);

        let named = unmatched(
            [("cpp", &cpp)].into_iter(),
            Selector::new("parse", Some("app/")).with_line(Some(9)),
            |_| true,
            5,
        )
        .expect("both definitions lie off line 9, one of them under app/");

        assert_eq!(named.kind, UnmatchedKind::OffLine, "{files:?}");
        assert_eq!(named.total, 2, "the one outside app/ still counts");
    }
}

#[test]
fn a_name_read_with_the_other_separator_keeps_its_line() {
    let cpp = overloads("app::parse");

    let (found, [read_as]) = ask_reading(
        [("cpp", &cpp)].into_iter(),
        [Selector::new("app.parse", Some("app/")).with_line(Some(5))],
        |_| true,
        |(_, graph), [named]| {
            graph
                .callers(named, Limits::new(1))
                .map(|walk| walk.root.line)
        },
    );

    assert_eq!(read_as.as_deref(), Some("app::parse"));
    assert_eq!(found, [5]);
}

#[test]
fn a_name_read_with_the_other_separator_keeps_its_candidate_limit() {
    let cpp = overloads("app::parse");

    let (found, [read_as]) = ask_reading(
        [("cpp", &cpp)].into_iter(),
        [Selector::new("app.parse", None).with_candidate_limit(0)],
        |_| true,
        |(_, graph), [named]| {
            graph
                .callers(named, Limits::new(1))
                .map(|walk| (walk.passed_over, walk.candidates.len()))
        },
    );

    assert_eq!(read_as.as_deref(), Some("app::parse"));
    assert_eq!(found, [(1, 0)]);
}

#[test]
fn a_name_read_with_the_other_separator_keeps_its_namesake_ranking() {
    let cpp = overloads("app::parse");

    let (found, [read_as]) = ask_reading(
        [("cpp", &cpp)].into_iter(),
        [Selector::new("app.parse", None).ranking_namesakes_together()],
        |_| true,
        |(_, graph), [named]| {
            graph
                .callers(named, Limits::new(1))
                .map(|_| named.ranks_namesakes_together)
        },
    );

    assert_eq!(read_as.as_deref(), Some("app::parse"));
    assert_eq!(found, [true]);
}

#[test]
fn a_definition_of_a_kind_the_query_does_not_select_is_not_counted() {
    let go = graph(&[
        (
            "lib/a.go",
            vec![qualified("Node", "a.Node", SymbolKind::Function)],
        ),
        (
            "lib/b.go",
            vec![qualified("Node", "b.Node", SymbolKind::Struct)],
        ),
    ]);

    let named = unmatched(
        [("go", &go)].into_iter(),
        Selector::new("Node", Some("app/")),
        is_parent,
        5,
    )
    .expect("the struct lies outside app/");

    assert_eq!(named.total, 1, "the function is no parent");
    assert_eq!(named.listed[0].1.qualified_name, "b.Node");
}

type Instead = (UnmatchedKind, usize, Vec<(String, String)>);

/// The kind and the count of what `name` names instead in `searched`, and the graph and the qualified name of each
/// definition listed.
fn named_instead(searched: &[(&str, &Graph)], name: &str) -> Option<Instead> {
    unmatched(
        searched.iter().copied(),
        Selector::new(name, None),
        |_| true,
        5,
    )
    .map(|named| {
        let listed = named
            .listed
            .iter()
            .map(|(family, definition)| {
                ((*family).to_owned(), definition.qualified_name.to_owned())
            })
            .collect();
        (named.kind, named.total, listed)
    })
}

#[test]
fn a_name_nothing_defines_names_the_definitions_one_edit_from_it() {
    let go = graph(&[(
        "walk.go",
        vec![qualified("handle", "walk.handle", SymbolKind::Function)],
    )]);
    let jsts = graph(&[(
        "kartta.ts",
        vec![
            qualified("#handle", "Kartta.#handle", SymbolKind::Field),
            qualified("#cache", "Kartta.#cache", SymbolKind::Field),
            qualified("#instance", "Kartta.#instance", SymbolKind::Field),
        ],
    )]);
    let searched = [("go", &go), ("jsts", &jsts)];
    let one = |family: &str, qualified_name: &str| {
        let listed = vec![(family.to_owned(), qualified_name.to_owned())];
        Some((UnmatchedKind::OneEdit, 1, listed))
    };

    for (name, edit) in [
        ("hadnle", "swapped"),
        ("hnadle", "swapped"),
        ("handel", "swapped"),
        ("hndle", "dropped"),
        ("hendle", "replaced"),
        ("Handle", "replaced"),
        ("handles", "added"),
    ] {
        assert_eq!(
            named_instead(&searched, name),
            one("go", "walk.handle"),
            "{name}: a character {edit}"
        );
    }
    for (name, field) in [
        ("#handel", "Kartta.#handle"),
        ("#cahce", "Kartta.#cache"),
        ("#insatnce", "Kartta.#instance"),
        ("Kartta.#handel", "Kartta.#handle"),
    ] {
        assert_eq!(named_instead(&searched, name), one("jsts", field), "{name}");
    }
}

#[test]
fn a_name_two_edits_from_every_definition_names_nothing_instead() {
    let go = graph(&[(
        "walk.go",
        vec![qualified("handle", "walk.handle", SymbolKind::Function)],
    )]);

    for name in ["hadnel", "hnadel", "andl", "hand"] {
        assert_eq!(
            unmatched(
                [("go", &go)].into_iter(),
                Selector::new(name, None),
                |_| true,
                5
            ),
            None,
            "{name}"
        );
    }
}

#[test]
fn a_name_held_only_as_other_kinds_lists_those_definitions_not_the_names_one_edit_from_it() {
    let go = graph(&[
        (
            "a.go",
            vec![
                qualified("Node", "a.Node", SymbolKind::Function),
                qualified("Node", "a.x.Node", SymbolKind::Variable),
            ],
        ),
        (
            "b.go",
            vec![qualified("Nodes", "b.Nodes", SymbolKind::Struct)],
        ),
        (
            "c.go",
            vec![qualified("Node", "c.Node", SymbolKind::Function)],
        ),
    ]);

    let named = unmatched(
        [("go", &go)].into_iter(),
        Selector::new("Node", Some("b.go")),
        is_parent,
        2,
    )
    .expect("Node is held, though no parent");

    assert_eq!(
        (named.kind, named.total),
        (UnmatchedKind::OtherKind, 3),
        "every definition, wherever it lies"
    );
    assert_eq!(
        named.kinds,
        [(SymbolKind::Function, 2), (SymbolKind::Variable, 1)],
        "counted past the limit"
    );
    let listed: Vec<&str> = named
        .listed
        .iter()
        .map(|(_, definition)| definition.qualified_name)
        .collect();
    assert_eq!(listed, ["a.Node", "a.x.Node"], "the first two");
}

#[test]
fn a_name_that_selects_one_definition_among_others_of_refused_kinds_names_nothing_instead() {
    let go = graph(&[
        (
            "a.go",
            vec![qualified("Node", "a.Node", SymbolKind::Function)],
        ),
        (
            "b.go",
            vec![qualified("Node", "b.Node", SymbolKind::Struct)],
        ),
    ]);

    let named = unmatched(
        [("go", &go)].into_iter(),
        Selector::new("Node", None),
        is_parent,
        5,
    );

    assert_eq!(named, None, "the struct is the one the query selects");
}

#[test]
fn the_definitions_one_edit_away_are_of_the_kinds_the_query_selects_and_count_past_the_limit() {
    let mut tested = qualified("Nodes", "test.Nodes", SymbolKind::Struct);
    tested.flags = tested.flags.with_test(true);
    let go = graph(&[
        (
            "a.go",
            vec![qualified("Nodes", "a.Nodes", SymbolKind::Function)],
        ),
        ("b.go", vec![tested]),
        (
            "c.go",
            vec![qualified("Nodes", "c.Nodes", SymbolKind::Struct)],
        ),
        (
            "d.go",
            vec![qualified("Mode", "d.Mode", SymbolKind::Interface)],
        ),
    ]);

    let named = unmatched(
        [("go", &go)].into_iter(),
        Selector::new("Node", None),
        is_parent,
        2,
    )
    .expect("Nodes and Mode are one edit from Node");

    assert_eq!(named.kind, UnmatchedKind::OneEdit);
    assert_eq!(named.total, 3, "the function is no parent");
    let listed: Vec<&str> = named
        .listed
        .iter()
        .map(|(_, definition)| definition.qualified_name)
        .collect();
    assert_eq!(
        listed,
        ["c.Nodes", "d.Mode"],
        "test code last, then by path"
    );
}

#[test]
fn a_call_end_selects_where_a_walk_over_callers_would_start() {
    let go = graph(&[
        (
            "a/store.go",
            vec![
                close("a.Store.Close"),
                qualified("parse", "a.parse", SymbolKind::Function),
            ],
        ),
        (
            "b/store.go",
            vec![
                close("b.Store.Close"),
                qualified("parse", "b.parse", SymbolKind::Function),
            ],
        ),
    ]);
    let selects =
        |name, prefix| selects_as_callers([("go", &go)].into_iter(), Selector::new(name, prefix));

    assert!(
        selects("parse", None),
        "a bare name shared by two picks one"
    );
    assert!(selects("Store.Close", Some("b/")), "the prefix picks one");
    assert!(!selects("Store.Close", None), "a suffix of two picks none");
    assert!(!selects("parse", Some("c/")), "none under the prefix");
}

#[test]
fn a_word_selects_in_each_graph_what_its_reference_query_selects_and_lists_no_site() {
    let mut go = graph(&[(
        "b/parse.go",
        vec![qualified("parse", "b.parse", SymbolKind::Function)],
    )]);
    let mut called = Extraction::default();
    "a/parse.go".clone_into(&mut called.file);
    called.symbols = vec![
        qualified("parse", "a.parse", SymbolKind::Function),
        qualified("run", "a.run", SymbolKind::Function),
    ];
    called.local_calls = vec![LocalCall::new(SymbolId(1), SymbolId(0), 2)];
    go.insert(&called);
    let python = graph(&[(
        "tools/parse.py",
        vec![qualified("parse", "tools.parse", SymbolKind::Function)],
    )]);
    let lua = graph(&[(
        "init.lua",
        vec![qualified("other", "other", SymbolKind::Function)],
    )]);
    let searched = [("go", &go), ("python", &python), ("lua", &lua)];
    let go_pick = (go.references("parse", SiteQuery::new(usize::MAX)))
        .expect("parse names two functions")
        .symbol
        .qualified_name;
    assert_eq!(go_pick, "a.parse", "the one called");

    let found = references_of_word(searched.into_iter(), "parse");

    let picked: Vec<_> = (found.iter())
        .map(|(family, references)| {
            (
                *family,
                references.symbol.qualified_name,
                references.passed_over,
            )
        })
        .collect();
    assert_eq!(picked, [("go", go_pick, 1), ("python", "tools.parse", 0)]);
    assert_eq!(found[0].1.total, 1, "the call of a.parse counts");
    assert!(
        (found.iter())
            .all(|(_, references)| references.sites.is_empty() && references.candidates.is_empty()),
        "{found:?}"
    );
}

#[test]
fn a_pattern_of_any_character_but_a_letter_a_digit_or_an_underscore_selects_nothing() {
    let go = graph(&[(
        "a/parse.go",
        vec![
            qualified("parse", "a.parse", SymbolKind::Function),
            qualified("parse_2", "a.parse_2", SymbolKind::Function),
            qualified("größe", "a.größe", SymbolKind::Function),
        ],
    )]);
    let selected = |pattern| references_of_word([("go", &go)].into_iter(), pattern).len();

    for word in ["parse", "parse_2", "größe"] {
        assert_eq!(selected(word), 1, "{word}");
    }
    for pattern in [
        "", "pars.", "parse(", "^parse", "parse\\b", "a.parse", "parse ",
    ] {
        assert_eq!(selected(pattern), 0, "{pattern:?}");
    }
}

#[test]
fn suggestions_rank_every_graph_s_hits_together_and_leave_out_the_name_itself() {
    let go = graph(&[(
        "a/parse.go",
        vec![
            qualified("parse", "a.parse", SymbolKind::Function),
            qualified("parse_config", "a.parse_config", SymbolKind::Function),
        ],
    )]);
    let python = graph(&[(
        "tools/parse.py",
        vec![qualified(
            "parse_args",
            "tools.parse_args",
            SymbolKind::Function,
        )],
    )]);
    let searched = [("go", &go), ("python", &python)];

    let found = suggestions(searched.into_iter(), "parse", 5);
    let one = suggestions(searched.into_iter(), "parse", 1);

    let listed: Vec<_> = (found.iter())
        .map(|(family, definition)| (*family, definition.qualified_name))
        .collect();
    let scored = |graph: &Graph, name: &str| {
        (graph.search("parse", 5).hits.into_iter())
            .find(|hit| hit.definition.qualified_name == name)
            .map(|hit| hit.score)
    };
    let best_first = if scored(&go, "a.parse_config") >= scored(&python, "tools.parse_args") {
        [("go", "a.parse_config"), ("python", "tools.parse_args")]
    } else {
        [("python", "tools.parse_args"), ("go", "a.parse_config")]
    };
    assert_eq!(listed, best_first);
    assert_eq!(one.len(), 1, "{one:?}");
}

#[test]
fn suggestions_list_keyword_matches_alone_and_fill_up_names_only_for_a_name_no_word_matches() {
    let go = graph(&[(
        "a/settings.go",
        vec![
            qualified("load_conf", "a.load_conf", SymbolKind::Function),
            qualified(
                "connection_flags",
                "a.connection_flags",
                SymbolKind::Function,
            ),
        ],
    )]);
    let python = graph(&[(
        "tools/run.py",
        vec![qualified(
            "confirm_now",
            "run.confirm_now",
            SymbolKind::Function,
        )],
    )]);
    let searched = [("go", &go), ("python", &python)];
    let listed = |name| {
        let mut listed: Vec<_> = (suggestions(searched.into_iter(), name, 5).iter())
            .map(|(family, definition)| (*family, definition.qualified_name))
            .collect();
        listed.sort_unstable();
        listed
    };

    assert_eq!(listed("conf"), [("go", "a.load_conf")]);
    assert_eq!(
        listed("cnf"),
        [
            ("go", "a.connection_flags"),
            ("go", "a.load_conf"),
            ("python", "run.confirm_now")
        ]
    );
}

#[test]
fn suggestions_list_no_fill_up_names_for_a_name_a_definition_is_named() {
    let go = graph(&[(
        "a/settings.go",
        vec![
            qualified("cnf", "a.cnf", SymbolKind::Function),
            qualified(
                "connection_flags",
                "a.connection_flags",
                SymbolKind::Function,
            ),
        ],
    )]);

    let listed = suggestions([("go", &go)].into_iter(), "cnf", 5);

    assert!(listed.is_empty(), "{listed:?}");
}

#[test]
fn the_nearest_definitions_of_several_graphs_come_first_and_the_limit_cuts_the_rest() {
    let go = graph(&[
        (
            "app/parse.go",
            vec![qualified("parse", "app.parse", SymbolKind::Function)],
        ),
        (
            "lib/parse.go",
            vec![qualified("parse", "lib.parse", SymbolKind::Function)],
        ),
        (
            "cmd/parse.go",
            vec![qualified("parse", "cmd.parse", SymbolKind::Function)],
        ),
    ]);
    let python = graph(&[(
        "app/parse.py",
        vec![qualified("parse", "app.parse", SymbolKind::Function)],
    )]);
    let selected = |limit| {
        let asked = [("go", &go), ("python", &python)]
            .map(|(family, graph)| (family, graph.definitions("parse", Some("app/main.go"), 5)));
        nearest_definitions(asked, limit)
    };
    let go_found = go.definitions("parse", Some("app/main.go"), 5).found;
    let go_elsewhere = (go_found.into_iter())
        .filter(|found| found.nearness == kartta::Nearness::Elsewhere)
        .map(|found| ("go", found.definition.file));

    let mut expected = vec![("go", "app/parse.go"), ("python", "app/parse.py")];
    expected.extend(go_elsewhere);
    assert_eq!(expected.len(), 4, "{expected:?}");
    assert_eq!(placed(selected(5)), expected);
    assert_eq!(
        placed(selected(2)),
        [("go", "app/parse.go"), ("python", "app/parse.py")]
    );
}

#[test]
fn several_graphs_merge_vendored_definitions_after_the_repository_s_own_and_test_ones_last() {
    let mut carried = qualified("parse", "lib.parse", SymbolKind::Function);
    carried.flags = carried.flags.with_vendored(true);
    let go = graph(&[("vendor/lib/parse.go", vec![carried])]);
    let mut tested = qualified("parse", "test_parse.parse", SymbolKind::Function);
    tested.flags = tested.flags.with_test(true);
    let python = graph(&[
        (
            "tools/parse.py",
            vec![qualified("parse", "tools.parse", SymbolKind::Function)],
        ),
        ("tests/test_parse.py", vec![tested]),
    ]);
    let asked = [("go", &go), ("python", &python)]
        .map(|(family, graph)| (family, graph.definitions("parse", None, 5)));

    let found = nearest_definitions(asked, 5);

    assert_eq!(
        placed(found),
        [
            ("python", "tools/parse.py"),
            ("go", "vendor/lib/parse.go"),
            ("python", "tests/test_parse.py"),
        ]
    );
}

#[test]
fn namesakes_put_each_graph_s_pick_ahead_of_the_definitions_passed_over() {
    let go = graph(&[
        (
            "a/parse.go",
            vec![qualified("parse", "a.parse", SymbolKind::Function)],
        ),
        (
            "b/parse.go",
            vec![qualified("parse", "b.parse", SymbolKind::Function)],
        ),
    ]);
    let python = graph(&[(
        "tools/parse.py",
        vec![qualified("parse", "tools.parse", SymbolKind::Function)],
    )]);
    let named = Selector::from("parse").with_candidate_limit(5);
    let found: Vec<_> = [&go, &python]
        .map(|graph| graph.references(named, SiteQuery::new(5)).expect("a pick"))
        .into_iter()
        .collect();

    let read = namesakes(&found);

    let order: Vec<_> = (read.iter())
        .map(|namesake| (namesake.part, namesake.symbol.file, namesake.picked))
        .collect();
    let candidate = found[0].candidates[0].symbol.file;
    assert_eq!(
        order,
        [
            (0, found[0].symbol.file, true),
            (1, "tools/parse.py", true),
            (0, candidate, false)
        ]
    );
}

#[test]
fn namesakes_put_vendored_code_last_and_the_most_sites_first() {
    let mut go = Graph::new(Conventions::default());
    for (file, sites, vendored) in [
        ("a/parse.go", 2, false),
        ("b/parse.go", 1, false),
        ("c/parse.go", 0, false),
        ("vendor/parse.go", 3, true),
    ] {
        go.insert(&calling(file, sites, vendored));
    }
    let named = Selector::from("parse").with_candidate_limit(5);
    let found = go.references(named, SiteQuery::new(5)).expect("a pick");

    let read = namesakes([&found]);

    let order: Vec<_> = (read.iter())
        .map(|namesake| (namesake.symbol.file, namesake.sites, namesake.picked))
        .collect();
    let pick = found.symbol.file;
    let sites = |file| match file {
        "a/parse.go" => 2,
        "b/parse.go" => 1,
        "c/parse.go" => 0,
        _ => 3,
    };
    let mut expected: Vec<_> = (["a/parse.go", "b/parse.go", "c/parse.go"].into_iter())
        .filter(|file| *file != pick)
        .map(|file| (file, sites(file), false))
        .collect();
    expected.push(("vendor/parse.go", 3, pick == "vendor/parse.go"));
    if pick != "vendor/parse.go" {
        expected.insert(0, (pick, sites(pick), true));
    }
    assert_eq!(order, expected);
}

#[test]
fn namesakes_put_the_pick_with_the_most_sites_first_whatever_its_graph() {
    let mut go = Graph::new(Conventions::default());
    go.insert(&calling("a/parse.go", 0, false));
    let mut python = Graph::new(Conventions::default());
    python.insert(&calling("tools/parse.py", 2, false));
    let found = [&go, &python].map(|graph| {
        graph
            .references("parse", SiteQuery::new(5))
            .expect("a pick")
    });

    let read = namesakes(&found);

    let order: Vec<_> = (read.iter())
        .map(|namesake| (namesake.part, namesake.sites, namesake.picked))
        .collect();
    assert_eq!(order, [(1, 2, true), (0, 0, true)]);
}

/// A file that defines `parse`, vendored or not, and `sites` functions that each call it once.
fn calling(file: &str, sites: u32, vendored: bool) -> Extraction {
    let mut extraction = Extraction::default();
    file.clone_into(&mut extraction.file);
    let mut parse = Symbol::new("parse", SymbolKind::Function, 1, 1);
    parse.flags = parse.flags.with_vendored(vendored);
    extraction.symbols.push(parse);
    for at in 1..=sites {
        let caller = Symbol::new(format!("run{at}"), SymbolKind::Function, 1 + at, 1 + at);
        extraction.symbols.push(caller);
        let caller = SymbolId(at);
        extraction
            .local_calls
            .push(LocalCall::new(caller, SymbolId(0), 1 + at));
    }
    extraction
}

fn placed<'g>(found: Vec<(&'g str, kartta::Found<'g>)>) -> Vec<(&'g str, &'g str)> {
    (found.into_iter())
        .map(|(family, found)| (family, found.definition.file))
        .collect()
}
