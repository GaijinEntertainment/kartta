//! The methods that override a method: the rule its language reads them by, how deep they lie, and what the depth
//! bound and the limit left out.

use kartta_graph::{Graph, Overrides};
use kartta_lang::{
    Conventions, Extraction, Implements, MemberCalls, OwnMembers, Receivers, SameMethod, Symbol,
    SymbolKind, TypeParts,
};

use crate::{file, graph_of, including};

fn class(name: &str, line: u32, parents: &[&str]) -> Symbol {
    let mut symbol = Symbol::new(name, SymbolKind::Class, line, line + 5);
    symbol.parents = parents.iter().map(|&parent| parent.to_owned()).collect();
    symbol
}

fn method(owner: &str, name: &str, line: u32, signature: &str) -> Symbol {
    let mut symbol = Symbol::new(name, SymbolKind::Method, line, line + 1);
    symbol.qualified_name = format!("{owner}::{name}");
    symbol.owner = Some(owner.to_owned());
    symbol.signature = Some(signature.to_owned());
    symbol
}

fn cpp() -> Conventions {
    let mut conventions = Conventions::default();
    conventions.scope_separator = Some("::");
    conventions
}

/// Base, Shape below it, Circle and Square below Shape, Ring below Circle; each but Square declares `area`.
fn shapes(conventions: &Conventions, shape_area: &str) -> Graph {
    graph_of(
        *conventions,
        &[
            file(
                "base.h",
                vec![
                    class("Base", 1, &[]),
                    method("Base", "area", 2, "virtual int area()"),
                ],
            ),
            including(
                file(
                    "shape.h",
                    vec![
                        class("Shape", 1, &["Base"]),
                        method("Shape", "area", 2, shape_area),
                    ],
                ),
                &["base.h"],
            ),
            including(
                file(
                    "circle.h",
                    vec![
                        class("Circle", 1, &["Shape"]),
                        method("Circle", "area", 2, "int area()"),
                        class("Ring", 9, &["Circle"]),
                        method("Ring", "area", 10, "int area()"),
                    ],
                ),
                &["shape.h"],
            ),
            including(
                file("square.h", vec![class("Square", 1, &["Shape"])]),
                &["shape.h"],
            ),
        ],
    )
}

fn listed(overrides: &Overrides<'_>) -> Vec<(String, u32)> {
    (overrides.found.iter())
        .map(|found| (found.symbol.qualified_name.to_owned(), found.depth))
        .collect()
}

#[test]
fn a_method_lists_each_method_of_its_name_the_types_below_its_own_declare_nearest_first() {
    let graph = shapes(&cpp(), "int area()");

    let overrides = graph
        .overrides("Base::area", u32::MAX, 10)
        .expect("a method");

    assert_eq!(overrides.root.qualified_name, "Base::area");
    assert_eq!(
        overrides.owner.map(|owner| owner.qualified_name),
        Some("Base")
    );
    assert_eq!(
        listed(&overrides),
        [
            ("Shape::area".to_owned(), 1),
            ("Circle::area".to_owned(), 2),
            ("Ring::area".to_owned(), 3)
        ]
    );
    assert_eq!((overrides.total, overrides.deeper), (3, 0));
}

#[test]
fn the_depth_bound_counts_the_overrides_past_it_and_the_limit_keeps_the_total() {
    let graph = shapes(&cpp(), "int area()");

    let bounded = graph.overrides("Base::area", 2, 10).expect("a method");
    let limited = graph
        .overrides("Base::area", u32::MAX, 1)
        .expect("a method");

    assert_eq!(
        listed(&bounded),
        [
            ("Shape::area".to_owned(), 1),
            ("Circle::area".to_owned(), 2)
        ]
    );
    assert_eq!((bounded.total, bounded.deeper), (2, 1));
    assert_eq!(listed(&limited), [("Shape::area".to_owned(), 1)]);
    assert_eq!((limited.total, limited.deeper), (3, 0));
}

#[test]
fn a_method_that_does_not_override_its_parent_s_by_the_language_s_rule_is_not_listed_and_ones_below_it_are()
 {
    let mut conventions = cpp();
    conventions.implements = Implements::Overrides(SameMethod(|own, base| {
        base.starts_with("virtual")
            && own.trim_start_matches("virtual ") == base.trim_start_matches("virtual ")
    }));
    let graph = shapes(&conventions, "int area(int scale)");

    let overrides = graph
        .overrides("Base::area", u32::MAX, 10)
        .expect("a method");

    assert_eq!(
        listed(&overrides),
        [("Circle::area".to_owned(), 2), ("Ring::area".to_owned(), 3)],
        "Shape::area takes a parameter Base::area does not, and the ones below it still override Base::area"
    );
}

#[test]
fn a_method_one_part_of_a_type_declares_lies_at_the_depth_another_part_names_the_parent() {
    let mut conventions = cpp();
    conventions.type_parts = TypeParts::OneType;
    let graph = graph_of(
        conventions,
        &[
            file(
                "base.cs",
                vec![
                    class("Base", 1, &[]),
                    method("Base", "area", 2, "int area()"),
                ],
            ),
            including(
                file("widget.cs", vec![class("Widget", 1, &["Base"])]),
                &["base.cs"],
            ),
            including(
                file(
                    "widget.area.cs",
                    vec![
                        class("Widget", 1, &[]),
                        method("Widget", "area", 2, "int area()"),
                    ],
                ),
                &["base.cs"],
            ),
        ],
    );

    let overrides = graph
        .overrides("Base::area", u32::MAX, 10)
        .expect("a method");

    assert_eq!(listed(&overrides), [("Widget::area".to_owned(), 1)]);
    assert_eq!(overrides.deeper, 0);
}

#[test]
fn a_constructor_lists_no_overrides() {
    let mut conventions = Conventions::default();
    conventions.constructor = Some("__init__");
    let graph = graph_of(
        conventions,
        &[file(
            "shapes.py",
            vec![
                class("Base", 1, &[]),
                method("Base", "__init__", 2, "def __init__(self)"),
                class("Shape", 5, &["Base"]),
                method("Shape", "__init__", 6, "def __init__(self)"),
            ],
        )],
    );

    let overrides = graph
        .overrides("Base::__init__", u32::MAX, 10)
        .expect("a method");

    assert_eq!(overrides.total, 0);
}

#[test]
fn of_the_methods_a_name_selects_the_most_overridden_answers_and_the_others_are_counted() {
    let graph = graph_of(
        cpp(),
        &[file(
            "a.h",
            vec![
                class("Lone", 1, &[]),
                method("Lone", "run", 2, "void run()"),
                class("Task", 5, &[]),
                method("Task", "run", 6, "void run()"),
                class("Job", 9, &["Task"]),
                method("Job", "run", 10, "void run()"),
            ],
        )],
    );

    let overrides = graph.overrides("run", u32::MAX, 10).expect("a method");

    assert_eq!(overrides.root.qualified_name, "Task::run");
    assert_eq!(listed(&overrides), [("Job::run".to_owned(), 1)]);
    assert_eq!(overrides.passed_over, 2, "Lone::run and Job::run");
    let candidates: Vec<(&str, usize)> = (overrides.candidates.iter())
        .map(|candidate| (candidate.symbol.qualified_name, candidate.count))
        .collect();
    assert_eq!(candidates, [("Lone::run", 0), ("Job::run", 0)]);
}

#[test]
fn of_methods_overridden_alike_the_first_in_path_order_answers() {
    let graph = graph_of(
        cpp(),
        &[
            file(
                "b.h",
                vec![
                    class("Late", 1, &[]),
                    method("Late", "run", 2, "void run()"),
                    class("LateJob", 5, &["Late"]),
                    method("LateJob", "run", 6, "void run()"),
                ],
            ),
            file(
                "a.h",
                vec![
                    class("Early", 1, &[]),
                    method("Early", "run", 2, "void run()"),
                    class("EarlyJob", 5, &["Early"]),
                    method("EarlyJob", "run", 6, "void run()"),
                ],
            ),
        ],
    );

    let overrides = graph.overrides("run", u32::MAX, 10).expect("a method");

    assert_eq!(overrides.root.qualified_name, "Early::run");
    assert_eq!(listed(&overrides), [("EarlyJob::run".to_owned(), 1)]);
}

#[test]
fn a_name_that_selects_no_method_answers_nothing() {
    let graph = shapes(&cpp(), "int area()");

    assert!(
        graph.overrides("Base", u32::MAX, 10).is_none(),
        "a type is no method"
    );
    assert!(graph.overrides("perimeter", u32::MAX, 10).is_none());
}

fn go_member(qualified_owner: &str, name: &str, line: u32, signature: &str) -> Symbol {
    let (_, owner) = qualified_owner
        .split_once('.')
        .expect("an owner is qualified by its package");
    let mut symbol = Symbol::new(name, SymbolKind::Method, line, line + 1);
    symbol.qualified_name = format!("{qualified_owner}.{name}");
    symbol.owner = Some(owner.to_owned());
    symbol.signature = Some(signature.to_owned());
    symbol.exported = true;
    symbol
}

fn go_type(package: &str, name: &str, kind: SymbolKind, line: u32) -> Symbol {
    let mut symbol = Symbol::new(name, kind, line, line + 3);
    symbol.qualified_name = format!("{package}.{name}");
    symbol.exported = true;
    symbol
}

fn go_file(path: &str, symbols: Vec<Symbol>) -> Extraction {
    let mut extraction = file(path, symbols);
    extraction.package = Some("p".to_owned());
    extraction
}

#[test]
fn a_go_interface_method_lists_the_methods_its_implementors_have_by_method_set_in_any_file_one_parent_away()
 {
    let mut conventions = Conventions::default();
    conventions.own_members = OwnMembers::Unreached;
    conventions.directory_packages = true;
    conventions.member_calls = MemberCalls::Members;
    conventions.receivers = Receivers::TypePaths;
    conventions.implements = Implements::MethodSets(SameMethod(|own, parent| own == parent));
    let graph = graph_of(
        conventions,
        &[
            go_file(
                "p/doer.go",
                vec![
                    go_type("p", "Doer", SymbolKind::Interface, 1),
                    go_member("p.Doer", "Do", 2, "Do() error"),
                ],
            ),
            go_file(
                "p/thing.go",
                vec![
                    go_type("p", "thing", SymbolKind::Struct, 1),
                    go_type("p", "other", SymbolKind::Struct, 9),
                    go_member("p.other", "Do", 12, "Do(int) error"),
                ],
            ),
            go_file(
                "p/thing_do.go",
                vec![go_member("p.thing", "Do", 3, "Do() error")],
            ),
        ],
    );

    let overrides = graph
        .overrides("p.Doer.Do", u32::MAX, 10)
        .expect("a method");
    let none = graph.overrides("p.Doer.Do", 0, 10).expect("a method");

    assert_eq!(listed(&overrides), [("p.thing.Do".to_owned(), 1)]);
    assert_eq!((none.total, none.deeper), (0, 1));
}
