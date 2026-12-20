//! How a task search ranks files by the words of a task, marks tests, and says what it left out.

use kartta_graph::TaskFiles;
use kartta_lang::{Extraction, SymbolFlags};

use crate::{call, file, function, graph};

fn paths<'g>(found: &TaskFiles<'g>) -> Vec<&'g str> {
    found.files.iter().map(|ranked| ranked.path).collect()
}

fn calling(mut extraction: Extraction, callees: &[&str]) -> Extraction {
    extraction.calls = (callees.iter()).map(|&callee| call(0, callee, 2)).collect();
    extraction
}

fn test_function(name: &str, line: u32) -> kartta_lang::Symbol {
    let mut symbol = function(name, line);
    symbol.flags = SymbolFlags::empty().with_test(true);
    symbol
}

#[test]
fn a_file_whose_names_path_and_references_hold_the_task_ranks_first() {
    let graph = graph(&[
        file("src/ui/view.go", vec![function("Render", 1)]),
        calling(
            file("src/net/client.go", vec![function("Dial", 1)]),
            &["LoadCache"],
        ),
        file("src/cache/loader.go", vec![function("LoadCache", 1)]),
    ]);

    let found = graph.task_files("load the cache", 10);

    assert_eq!(paths(&found), ["src/cache/loader.go", "src/net/client.go"]);
    assert!(found.files[0].score > found.files[1].score);
    assert_eq!(found.total, 2);
}

#[test]
fn a_word_few_files_hold_outweighs_one_many_hold() {
    let graph = graph(&[
        file("a/one.go", vec![function("parseToken", 1)]),
        file("a/two.go", vec![function("parseHeader", 1)]),
        file("a/three.go", vec![function("parseBody", 1)]),
        file("a/four.go", vec![function("flushToken", 1)]),
    ]);

    let found = graph.task_files("parse token", 10);

    assert_eq!(paths(&found)[0], "a/one.go");
    assert_eq!(paths(&found)[1], "a/four.go");
}

#[test]
fn short_words_stop_words_and_word_endings_are_cut_from_the_task() {
    let graph = graph(&[file("src/app.go", vec![function("loadedConfig", 1)])]);

    let found = graph.task_files("the db is loading the configs", 10);

    assert_eq!(found.words, ["load", "config"]);
    assert_eq!(paths(&found), ["src/app.go"]);
}

#[test]
fn a_file_of_test_code_is_marked_and_lists_no_test_definition() {
    let graph = graph(&[
        file(
            "src/cache.go",
            vec![function("LoadCache", 1), test_function("checkCache", 5)],
        ),
        file("src/cache_test.go", vec![test_function("TestCache", 1)]),
        file("src/cache/empty.go", Vec::new()),
    ]);

    let found = graph.task_files("cache", 10);

    let listed: Vec<(&str, bool, Vec<&str>)> = (found.files.iter())
        .map(|ranked| {
            let names = ranked.definitions.iter().map(|found| found.name).collect();
            (ranked.path, ranked.test, names)
        })
        .collect();
    assert!(listed.contains(&("src/cache.go", false, vec!["LoadCache"])));
    assert!(listed.contains(&("src/cache_test.go", true, Vec::new())));
    assert!(listed.contains(&("src/cache/empty.go", false, Vec::new())));
}

#[test]
fn a_definition_holding_more_of_the_task_s_words_is_listed_first() {
    let graph = graph(&[file(
        "src/store.go",
        vec![
            function("load", 1),
            function("cache", 3),
            function("cacheLoad", 5),
            function("flush", 7),
        ],
    )]);

    let found = graph.task_files("load cache", 10);

    let names: Vec<&str> = (found.files[0].definitions.iter())
        .map(|found| found.name)
        .collect();
    assert_eq!(names, ["cacheLoad", "load", "cache"]);
}

#[test]
fn a_word_only_the_package_of_a_definition_holds_does_not_list_it() {
    let in_package = |name: &str, owner: Option<&str>, line| {
        let mut symbol = function(name, line);
        symbol.qualified_name = owner.map_or_else(
            || format!("cache.{name}"),
            |owner| format!("cache.{owner}.{name}"),
        );
        symbol.owner = owner.map(str::to_owned);
        symbol
    };
    let graph = graph(&[file(
        "src/store.go",
        vec![
            in_package("LoadCache", None, 1),
            in_package("Purge", None, 3),
            in_package("Get", Some("Store"), 5),
        ],
    )]);

    let by_package = graph.task_files("cache", 10);
    let by_owner = graph.task_files("store", 10);

    let names = |found: &TaskFiles<'_>| -> Vec<String> {
        (found.files[0].definitions.iter())
            .map(|found| found.name.to_owned())
            .collect()
    };
    assert_eq!(names(&by_package), ["LoadCache"]);
    assert_eq!(names(&by_owner), ["Get"]);
}

#[test]
fn the_limit_cuts_the_files_and_the_total_counts_them_all() {
    let graph = graph(&[
        file("a/x.go", vec![function("parseA", 1)]),
        file("b/x.go", vec![function("parseB", 1)]),
        file("c/x.go", vec![function("parseC", 1)]),
    ]);

    let one = graph.task_files("parse", 1);
    let none = graph.task_files("parse", 0);

    assert_eq!((one.files.len(), one.total), (1, 3));
    assert_eq!((none.files.len(), none.total), (0, 3));
}

#[test]
fn equal_scores_rank_by_path() {
    let graph = graph(&[
        file("b/x.go", vec![function("parse", 1)]),
        file("a/x.go", vec![function("parse", 1)]),
    ]);

    let found = graph.task_files("parse", 10);

    assert_eq!(found.files[0].score, found.files[1].score);
    assert_eq!(paths(&found), ["a/x.go", "b/x.go"]);
}

#[test]
fn a_word_no_file_holds_and_the_words_past_sixteen_are_reported() {
    let graph = graph(&[file("src/app.go", vec![function("parse", 1)])]);
    let task = "parse zebra w03 w04 w05 w06 w07 w08 w09 w10 w11 w12 w13 w14 w15 w16 w17 w18";

    let found = graph.task_files(task, 10);

    assert_eq!(found.words.len(), 16);
    assert!(found.unmatched_words.contains(&"zebra".to_owned()));
    assert!(!found.unmatched_words.contains(&"parse".to_owned()));
    assert_eq!(found.dropped_words, 2);
}

#[test]
fn a_task_with_no_word_to_look_for_finds_nothing() {
    let graph = graph(&[file("src/the.go", vec![function("the", 1)])]);

    let found = graph.task_files("the a of", 10);

    assert!(found.files.is_empty() && found.words.is_empty());
    assert_eq!(found.total, 0);
}

#[test]
fn a_file_inserted_or_removed_after_a_task_search_moves_the_next_one() {
    let mut graph = graph(&[
        file("src/a.go", vec![function("parseConfig", 1)]),
        file("src/b.go", vec![function("render", 1)]),
    ]);
    assert_eq!(paths(&graph.task_files("config", 10)), ["src/a.go"]);

    graph.insert(&file("src/a.go", vec![function("render", 1)]));
    graph.insert(&file("src/b.go", vec![function("readConfig", 1)]));
    graph.insert(&file("src/c.go", vec![function("writeConfig", 1)]));
    assert_eq!(
        paths(&graph.task_files("config", 10)),
        ["src/b.go", "src/c.go"]
    );

    assert!(graph.remove("src/b.go"));
    assert_eq!(paths(&graph.task_files("config", 10)), ["src/c.go"]);
}
