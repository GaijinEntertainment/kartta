//! Queries of one graph that share what they resolve: each answers as the graph's own method does, whichever query
//! of the name came first.

use kartta_graph::{Graph, Limits, Selector, SiteQuery};
use kartta_lang::{
    Access, Conventions, Extraction, Receiver, Symbol, SymbolId, SymbolKind, UseRef,
};

use crate::{call, file, function, graph, graph_of};

fn member(name: &str, kind: SymbolKind, signature: &str, line: u32) -> Symbol {
    let mut symbol = Symbol::new(name, kind, line, line + 1);
    symbol.qualified_name = format!("Box.{name}");
    symbol.owner = Some("Box".to_owned());
    symbol.signature = Some(signature.to_owned());
    symbol
}

fn using(from: u32, name: &str, access: Access, line: u32) -> UseRef {
    let mut site = UseRef::new(SymbolId(from), name.to_owned(), Receiver::Own, line);
    site.access = access;
    site
}

fn accessors() -> Graph {
    let mut conventions = Conventions::default();
    conventions.accessor_words = Some(("get", &["set"]));
    graph_of(conventions, &[accessors_file()])
}

fn accessors_file() -> Extraction {
    let mut extraction = file(
        "box.js",
        vec![
            Symbol::new("Box", SymbolKind::Class, 1, 20),
            member("index", SymbolKind::Method, "get index()", 2),
            member("index", SymbolKind::Method, "set index(value)", 4),
            member("line", SymbolKind::Method, "line()", 6),
            member("move", SymbolKind::Method, "move(to)", 8),
            member("count", SymbolKind::Field, "count", 14),
            member("count", SymbolKind::Method, "get count()", 16),
        ],
    );
    extraction.uses = vec![
        using(3, "index", Access::Read, 7),
        using(4, "index", Access::Write, 9),
        using(3, "count", Access::Read, 7),
    ];
    extraction
}

#[test]
fn queries_answer_an_accessor_s_callers_and_references_as_the_graph_does_in_either_order() {
    let graph = accessors();
    let getter = || Selector::new("Box.index", None).with_line(Some(2));
    let callers = graph.callers(getter(), Limits::new(1));
    let references = graph.references(getter(), SiteQuery::new(10));
    assert!(
        callers.as_ref().is_some_and(|walk| walk.reached.len() == 1),
        "the read of the property calls its getter"
    );
    assert!(
        references
            .as_ref()
            .is_some_and(|found| found.sites.iter().all(|site| !site.call)),
        "the references list the read as a use, not as a call"
    );

    let mut walk_first = graph.queries();
    assert_eq!(walk_first.callers(getter(), Limits::new(1)), callers);
    assert_eq!(
        walk_first.references(getter(), SiteQuery::new(10)),
        references,
        "the calls the walk counted stay out of the references"
    );

    let mut references_first = graph.queries();
    assert_eq!(
        references_first.references(getter(), SiteQuery::new(10)),
        references
    );
    assert_eq!(
        references_first.callers(getter(), Limits::new(1)),
        callers,
        "the uses the references read still call the getter in the walk"
    );
}

#[test]
fn queries_list_the_ambiguous_uses_of_a_property_an_earlier_walk_resolved() {
    let boxes = accessors_file();
    let mut tile = file(
        "tile.js",
        vec![
            Symbol::new("Tile", SymbolKind::Class, 1, 10),
            function("show", 6),
        ],
    );
    let mut getter = member("index", SymbolKind::Method, "get index()", 2);
    getter.qualified_name = "Tile.index".to_owned();
    getter.owner = Some("Tile".to_owned());
    tile.symbols.insert(1, getter);
    let mut unknown = UseRef::new(
        SymbolId(2),
        "index".to_owned(),
        Receiver::Path(String::new()),
        7,
    );
    unknown.access = Access::Read;
    tile.uses = vec![unknown];
    let mut conventions = Conventions::default();
    conventions.accessor_words = Some(("get", &["set"]));
    let graph = graph_of(conventions, &[boxes, tile]);
    let getter = || Selector::new("Box.index", None).with_line(Some(2));
    let references = graph.references(getter(), SiteQuery::new(10));
    assert!(
        references
            .as_ref()
            .is_some_and(|found| !found.ambiguous_sites.is_empty()),
        "a read of index on a receiver of no known class binds neither getter"
    );

    let mut queries = graph.queries();
    assert!(
        queries.callers(getter(), Limits::new(1)).is_some(),
        "the walk resolves the uses of the property"
    );
    assert_eq!(queries.references(getter(), SiteQuery::new(10)), references);
}

#[test]
fn queries_select_among_a_name_s_definitions_as_each_graph_query_does() {
    let graph = accessors();
    let references = graph.references("Box.count", SiteQuery::new(10));
    let callers = graph.callers("Box.count", Limits::new(1));
    assert_eq!(
        (references.as_ref().map(|found| found.symbol.kind)),
        Some(SymbolKind::Field),
        "the references take the field the read binds"
    );
    assert_eq!(
        (callers.as_ref().map(|walk| walk.root.kind)),
        Some(SymbolKind::Method),
        "the callers take the getter, a callable"
    );

    let mut queries = graph.queries();
    assert_eq!(queries.callers("Box.count", Limits::new(1)), callers);
    assert_eq!(
        queries.references("Box.count", SiteQuery::new(10)),
        references
    );
    assert_eq!(queries.callers("Box.count", Limits::new(1)), callers);
}

#[test]
fn queries_list_the_ambiguous_calls_of_a_name_an_earlier_walk_resolved() {
    let mut formatting = file("a/fmt.js", vec![function("format", 1), function("pad", 5)]);
    formatting.calls = vec![call(0, "pad", 2)];
    let mut rendering = file("c/view.js", vec![function("render", 1)]);
    rendering.calls = vec![call(0, "format", 2)];
    let graph = graph(&[
        formatting,
        file("b/fmt.js", vec![function("format", 1)]),
        rendering,
    ]);
    let references = graph.references("format", SiteQuery::new(10));
    assert!(
        references
            .as_ref()
            .is_some_and(|found| !found.ambiguous_sites.is_empty()),
        "the bare call of format binds neither definition"
    );

    let mut queries = graph.queries();
    let walk = queries
        .callers("pad", Limits::new(2))
        .expect("pad is defined");
    assert_eq!(
        (walk.reached.iter())
            .map(|reached| reached.symbol.name)
            .collect::<Vec<_>>(),
        ["format"],
        "the walk expands format, so it resolves the calls of its name"
    );
    assert_eq!(queries.references("format", SiteQuery::new(10)), references);
}
