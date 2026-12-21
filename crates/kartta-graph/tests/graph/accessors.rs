//! Member uses of a property whose members are accessors, by `Conventions::accessor_words`: a read runs the getter, a
//! write the setter, and an update both.

use kartta_graph::{Graph, Limits, Selector, SiteQuery};
use kartta_lang::{Access, Conventions, Receiver, Symbol, SymbolId, SymbolKind, UseRef};

use crate::{file, graph_of};

fn method(name: &str, signature: &str, line: u32) -> Symbol {
    let mut symbol = Symbol::new(name, SymbolKind::Method, line, line + 1);
    symbol.qualified_name = format!("Box.{name}");
    symbol.owner = Some("Box".to_owned());
    symbol.signature = Some(signature.to_owned());
    symbol
}

fn field(name: &str, line: u32) -> Symbol {
    let mut symbol = Symbol::new(name, SymbolKind::Field, line, line);
    symbol.qualified_name = format!("Box.{name}");
    symbol.owner = Some("Box".to_owned());
    symbol
}

fn using(from: u32, name: &str, access: Access, line: u32) -> UseRef {
    let mut site = UseRef::new(SymbolId(from), name.to_owned(), Receiver::Own, line);
    site.access = access;
    site
}

fn accessors(words: Option<(&'static str, &'static [&'static str])>) -> Graph {
    let mut extraction = file(
        "box.js",
        vec![
            Symbol::new("Box", SymbolKind::Class, 1, 20),
            method("index", "static get index()", 2),
            method("index", "set index(value)", 4),
            method("line", "line()", 6),
            method("move", "move(to)", 8),
            method("bump", "bump()", 10),
            method("size", "get(size)", 12),
            field("count", 14),
            method("count", "get count()", 16),
        ],
    );
    extraction.uses = vec![
        using(3, "index", Access::Read, 7),
        using(3, "size", Access::Read, 7),
        using(3, "count", Access::Read, 7),
        using(4, "index", Access::Write, 9),
        using(5, "index", Access::Update, 11),
    ];
    let mut conventions = Conventions::default();
    conventions.accessor_words = words;
    graph_of(conventions, &[extraction])
}

fn callees(graph: &Graph, name: &str) -> Vec<(String, u32)> {
    let walk = graph
        .callees(name, Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| {
            (
                reached.symbol.qualified_name.to_owned(),
                reached.symbol.line,
            )
        })
        .collect()
}

fn callers(graph: &Graph, line: u32) -> (Vec<String>, usize) {
    let selector = Selector::new("Box.index", None).with_line(Some(line));
    let walk = graph
        .callers(selector, Limits::new(1))
        .expect("the name is defined");
    let names = (walk.reached.iter())
        .map(|reached| reached.symbol.qualified_name.to_owned())
        .collect();
    (names, walk.value_reads)
}

#[test]
fn a_use_of_an_accessor_calls_the_getter_a_read_runs_and_the_setter_a_write_runs() {
    let graph = accessors(Some(("get", &["set"])));

    assert_eq!(
        callees(&graph, "Box.line"),
        [("Box.index".to_owned(), 2)],
        "the read of count binds the field, which runs nothing, though a getter of its name sits beside it"
    );
    assert_eq!(callees(&graph, "Box.move"), [("Box.index".to_owned(), 4)]);
    assert_eq!(
        callees(&graph, "Box.bump"),
        [("Box.index".to_owned(), 2), ("Box.index".to_owned(), 4)]
    );
    assert_eq!(
        callers(&graph, 2),
        (vec!["Box.line".to_owned(), "Box.bump".to_owned()], 0)
    );
    assert_eq!(
        callers(&graph, 4),
        (vec!["Box.move".to_owned(), "Box.bump".to_owned()], 0)
    );
}

#[test]
fn the_references_of_an_accessor_list_each_use_that_runs_it_once_and_no_call_a_use_makes() {
    let graph = accessors(Some(("get", &["set"])));
    let sites = |line| {
        let selector = Selector::new("Box.index", None).with_line(Some(line));
        let references = graph
            .references(selector, SiteQuery::new(10))
            .expect("the name is defined");
        (references.sites.iter())
            .map(|site| (site.site_of.qualified_name, site.line, site.call))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        sites(2),
        [("Box.line", 7, false), ("Box.bump", 11, false)],
        "the getter runs for the read and the update"
    );
    assert_eq!(
        sites(4),
        [("Box.move", 9, false), ("Box.bump", 11, false)],
        "the setter runs for the write and the update"
    );
}

#[test]
fn a_use_a_closure_holds_marks_its_site_and_the_accessor_call_it_makes() {
    let in_closure = |mut site: UseRef| {
        site.in_closure = true;
        site
    };
    let mut extraction = file(
        "box.js",
        vec![
            Symbol::new("Box", SymbolKind::Class, 1, 20),
            method("index", "get index()", 2),
            method("later", "later()", 6),
            method("both", "both()", 8),
        ],
    );
    extraction.uses = vec![
        in_closure(using(2, "index", Access::Read, 7)),
        in_closure(using(3, "index", Access::Read, 9)),
        in_closure(using(3, "index", Access::Read, 10)),
        using(3, "index", Access::Read, 10),
    ];
    let mut conventions = Conventions::default();
    conventions.accessor_words = Some(("get", &["set"]));
    let graph = graph_of(conventions, &[extraction]);
    let marks = |name| {
        let walk = graph
            .callers(name, Limits::new(1))
            .expect("the name is defined");
        (walk.reached.iter())
            .map(|reached| (reached.symbol.name, reached.line, reached.in_closure))
            .collect::<Vec<_>>()
    };
    let references = graph
        .references("Box.index", SiteQuery::new(10))
        .expect("the name is defined");
    let sites: Vec<_> = (references.sites.iter())
        .map(|site| (site.site_of.name, site.line, site.in_closure))
        .collect();
    let callees = graph
        .callees("Box.later", Limits::new(1))
        .expect("the name is defined");

    assert_eq!(
        marks("Box.index"),
        [("later", 7, true), ("both", 10, false)],
        "a caller that also reads outside every closure is unmarked, at that read"
    );
    assert_eq!(
        sites,
        [("later", 7, true), ("both", 9, true), ("both", 10, false)],
        "a line that reads in a closure and outside one is an unmarked site"
    );
    assert_eq!(
        (callees.reached.iter())
            .map(|reached| (reached.symbol.name, reached.in_closure))
            .collect::<Vec<_>>(),
        [("index", true)]
    );
}

#[test]
fn a_method_whose_name_follows_no_accessor_word_stays_a_value_read() {
    let graph = accessors(Some(("get", &["set"])));

    let walk = graph
        .callers("Box.size", Limits::new(1))
        .expect("the name is defined");

    assert_eq!((walk.reached.len(), walk.value_reads), (0, 1));
}

#[test]
fn a_property_is_each_accessor_its_list_writes_with_a_body() {
    let property = |name: &str, signature: &str, line| {
        let mut symbol = field(name, line);
        symbol.signature = Some(signature.to_owned());
        symbol
    };
    let mut extraction = file(
        "Box.cs",
        vec![
            Symbol::new("Box", SymbolKind::Class, 1, 20),
            property("Index", "public int Index { get {…} private set; }", 2),
            property("Count", "public int Count => …", 4),
            property("Mark", "public int Mark { get; init => …; }", 6),
            method("line", "line()", 8),
            method("move", "move(to)", 10),
        ],
    );
    extraction.uses = vec![
        using(4, "Index", Access::Read, 9),
        using(4, "Count", Access::Read, 9),
        using(4, "Mark", Access::Write, 9),
        using(5, "Index", Access::Write, 11),
        using(5, "Count", Access::Write, 11),
        using(5, "Mark", Access::Read, 11),
    ];
    let mut conventions = Conventions::default();
    conventions.accessor_words = Some(("get", &["set", "init"]));
    let graph = graph_of(conventions, &[extraction]);

    assert_eq!(
        callees(&graph, "Box.line"),
        [
            ("Box.Index".to_owned(), 2),
            ("Box.Count".to_owned(), 4),
            ("Box.Mark".to_owned(), 6)
        ],
        "Index's get, Count's arrow and Mark's init have bodies"
    );
    assert_eq!(
        callees(&graph, "Box.move"),
        [],
        "Index's set and Mark's get have no body, and Count's arrow is a getter alone"
    );
}

#[test]
fn a_language_that_names_no_accessor_words_calls_nothing_through_a_use() {
    let graph = accessors(None);

    assert_eq!(callees(&graph, "Box.line"), []);
    assert_eq!(callers(&graph, 2), (Vec::new(), 2));
}

#[test]
fn a_walk_over_callers_says_whether_its_root_is_an_accessor() {
    let property = |name: &str, signature: &str, line| {
        let mut symbol = field(name, line);
        symbol.signature = Some(signature.to_owned());
        symbol
    };
    let extraction = file(
        "Box.cs",
        vec![
            Symbol::new("Box", SymbolKind::Class, 1, 20),
            property("Index", "public int Index { get {…} }", 2),
            property("Plain", "public int Plain { get; set; }", 4),
            field("Count", 6),
        ],
    );
    let mut conventions = Conventions::default();
    conventions.accessor_words = Some(("get", &["set", "init"]));
    let graph = graph_of(conventions, &[extraction]);
    let accessor = |name| {
        let walk = graph.callers(name, Limits::new(1));
        walk.expect("the name is defined").accessor
    };

    assert_eq!(
        (
            accessor("Box.Index"),
            accessor("Box.Plain"),
            accessor("Box.Count")
        ),
        (true, false, false),
        "Index's get has a body, Plain's accessors have none, and Count has no signature to read"
    );
    let callees = graph.callees("Box.Index", Limits::new(1));
    assert!(
        !callees.expect("the name is defined").accessor,
        "a walk over callees reads none"
    );
}
