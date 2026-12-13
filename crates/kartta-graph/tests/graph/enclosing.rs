//! The innermost definition holding a line of a file.

use kartta_graph::Graph;
use kartta_lang::{Symbol, SymbolKind};

use crate::{file, graph};

fn symbol(name: &str, kind: SymbolKind, line: u32, end_line: u32) -> Symbol {
    Symbol::new(name, kind, line, end_line)
}

/// A file of a type spanning lines 3-20 with a field on line 4, a method at 5-12, a local of the method on line 7 and
/// another local spanning 9-11, and a function at 15-17 that the type's lines also hold.
fn nested() -> Graph {
    graph(&[file(
        "a.ts",
        vec![
            symbol("local", SymbolKind::Constant, 7, 7),
            symbol("Service", SymbolKind::Class, 3, 20),
            symbol("member", SymbolKind::Field, 4, 4),
            symbol("spread", SymbolKind::Constant, 9, 11),
            symbol("method", SymbolKind::Method, 5, 12),
            symbol("inner", SymbolKind::Function, 15, 17),
        ],
    )])
}

fn holders(graph: &Graph, lines: &[u32]) -> Vec<Option<String>> {
    let mut enclosing = graph.enclosing("a.ts").expect("the graph holds a.ts");
    lines
        .iter()
        .map(|&line| {
            enclosing
                .at(line)
                .map(|definition| definition.name.to_owned())
        })
        .collect()
}

#[test]
fn each_line_names_the_innermost_definition_that_holds_it_and_a_line_outside_every_one_none() {
    let graph = nested();

    assert_eq!(
        holders(&graph, &[1, 4, 6, 10, 12, 13, 16, 20, 21]),
        [
            None,
            Some("Service"),
            Some("method"),
            Some("spread"),
            Some("method"),
            Some("Service"),
            Some("inner"),
            Some("Service"),
            None,
        ]
        .map(|name| name.map(str::to_owned))
    );
}

#[test]
fn data_leaves_the_line_it_starts_on_to_the_definition_around_it() {
    let graph = nested();

    assert_eq!(
        holders(&graph, &[3, 4, 5, 7, 9, 15]),
        [
            Some("Service"),
            Some("Service"),
            Some("method"),
            Some("method"),
            Some("method"),
            Some("inner"),
        ]
        .map(|name| name.map(str::to_owned))
    );
}

#[test]
fn a_line_asked_after_a_later_one_answers_as_if_asked_first() {
    let graph = nested();

    assert_eq!(
        holders(&graph, &[16, 6, 1, 10]),
        [Some("inner"), Some("method"), None, Some("spread")].map(|name| name.map(str::to_owned))
    );
}

#[test]
fn of_two_starting_on_one_line_the_shorter_holds_the_lines_inside_both_and_neither_that_line() {
    let graph = graph(&[file(
        "a.ts",
        vec![
            symbol("outer", SymbolKind::Function, 2, 9),
            symbol("inner", SymbolKind::Function, 2, 5),
        ],
    )]);

    assert_eq!(
        holders(&graph, &[2, 3, 7]),
        [None, Some("inner"), Some("outer")].map(|name| name.map(str::to_owned))
    );
}

#[test]
fn a_callable_holds_its_first_line_beside_the_data_declared_on_it() {
    let graph = graph(&[file(
        "a.ts",
        vec![
            symbol("open", SymbolKind::Function, 1, 4),
            symbol("signal", SymbolKind::Field, 1, 1),
        ],
    )]);

    assert_eq!(holders(&graph, &[1]), [Some("open".to_owned())]);
}

#[test]
fn a_file_the_graph_does_not_hold_has_no_enclosing_definitions() {
    let graph = nested();

    assert!(graph.enclosing("absent.ts").is_none());
}
