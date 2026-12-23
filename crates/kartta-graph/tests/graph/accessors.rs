//! Member uses of a property whose members are accessors, by `Conventions::accessor_words` or
//! `Conventions::accessor_decorators`: a read runs the getter, a write the setter, and an update both, but a use on the
//! class runs no accessor a decorator makes.

use kartta_graph::{Graph, Limits, Region, Selector, SiteQuery, Walk};
use kartta_lang::{
    Access, Accessor, CallRef, Conventions, Receiver, Symbol, SymbolId, SymbolKind, UseRef,
};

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

fn sites(graph: &Graph, line: u32) -> Vec<(&str, u32, Option<Access>)> {
    let selector = Selector::new("Box.index", None).with_line(Some(line));
    let references = graph
        .references(selector, SiteQuery::new(10))
        .expect("the name is defined");
    (references.sites.iter())
        .map(|site| {
            let used = (!site.call).then_some(site.access);
            (site.site_of.qualified_name, site.line, used)
        })
        .collect()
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

    assert_eq!(
        sites(&graph, 2),
        [
            ("Box.line", 7, Some(Access::Read)),
            ("Box.bump", 11, Some(Access::Update))
        ],
        "the getter runs for the read and the update"
    );
    assert_eq!(
        sites(&graph, 4),
        [
            ("Box.move", 9, Some(Access::Write)),
            ("Box.bump", 11, Some(Access::Update))
        ],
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
fn a_property_is_each_accessor_its_signature_opens_after_its_type_with_a_body() {
    let property = |name: &str, signature: &str, line| {
        let mut symbol = field(name, line);
        symbol.signature = Some(signature.to_owned());
        symbol
    };
    let mut extraction = file(
        "Box.kt",
        vec![
            Symbol::new("Box", SymbolKind::Class, 1, 20),
            property("both", "var both: Int get(): Int = … set(to: Int) {…}", 2),
            property("read", "var read: Int get() {…} private set", 4),
            property("written", "var written: Int get @Mark set(value) = …", 6),
            property("stored", "val stored: Int = get(\"…\")", 8),
            method("line", "line()", 10),
            method("move", "move(to)", 12),
        ],
    );
    extraction.uses = (["both", "read", "written", "stored"].iter())
        .flat_map(|name| {
            [
                using(5, name, Access::Read, 11),
                using(6, name, Access::Write, 13),
            ]
        })
        .collect();
    let mut conventions = Conventions::default();
    conventions.accessor_words = Some(("get(", &["set("]));
    let graph = graph_of(conventions, &[extraction]);

    assert_eq!(
        callees(&graph, "Box.line"),
        [("Box.both".to_owned(), 2), ("Box.read".to_owned(), 4)],
        "written's getter has no body, and stored calls a function get"
    );
    assert_eq!(
        callees(&graph, "Box.move"),
        [("Box.both".to_owned(), 2), ("Box.written".to_owned(), 6)],
        "read's private set has no body"
    );
}

#[test]
fn a_language_that_names_no_accessors_calls_nothing_through_a_use() {
    let graph = accessors(None);

    assert_eq!(callees(&graph, "Box.line"), []);
    assert_eq!(callers(&graph, 2), (Vec::new(), 2));
}

fn decorated(words: Option<(&'static str, &'static [&'static str])>) -> Graph {
    let on_the_class = |from, name, access, line| {
        let mut site = using(from, name, access, line);
        site.receiver = Receiver::Path("Box".to_owned());
        site
    };
    let mut extraction = file(
        "box.py",
        vec![
            Symbol::new("Box", SymbolKind::Class, 1, 22),
            method("index", "@functools.cached def index(self):", 2),
            method("index", "@Base.index.setter def index(self, value):", 4),
            method("index", "@index.deleter def index(self):", 6),
            method("size", "def size(self):", 8),
            method("line", "def line(self):", 10),
            method("move", "def move(self, to):", 12),
            method("bump", "def bump(self):", 14),
            method("taken", "def taken(cls):", 16),
            method("step", "def step(self):", 18),
            method("lid", "static get lid()", 20),
        ],
    );
    extraction.uses = vec![
        using(5, "index", Access::Read, 11),
        using(5, "size", Access::Read, 11),
        using(6, "index", Access::Write, 13),
        using(7, "index", Access::Update, 15),
        on_the_class(8, "index", Access::Read, 17),
        on_the_class(8, "index", Access::Write, 17),
        on_the_class(8, "lid", Access::Read, 17),
        using(9, "index", Access::Write, 19),
        using(9, "index", Access::Read, 19),
    ];
    let mut conventions = Conventions::default();
    conventions.accessor_decorators = Some((&["property", "cached"], "setter"));
    conventions.accessor_words = words;
    graph_of(conventions, &[extraction])
}

#[test]
fn a_decorator_makes_an_accessor_a_use_on_an_instance_runs_and_one_on_the_class_does_not() {
    let graph = decorated(None);
    let (getter, setter) = (("Box.index".to_owned(), 2), ("Box.index".to_owned(), 4));

    assert_eq!(
        callees(&graph, "Box.line"),
        std::slice::from_ref(&getter),
        "a method no decorator makes an accessor stays a value"
    );
    assert_eq!(callees(&graph, "Box.move"), std::slice::from_ref(&setter));
    assert_eq!(
        callees(&graph, "Box.bump"),
        [getter.clone(), setter.clone()]
    );
    assert_eq!(callees(&graph, "Box.step"), [getter, setter]);
    assert_eq!(callees(&graph, "Box.taken"), []);
    let names = |names: [&str; 3]| names.map(str::to_owned).to_vec();
    assert_eq!(
        callers(&graph, 2),
        (names(["Box.line", "Box.bump", "Box.step"]), 0)
    );
    assert_eq!(
        callers(&graph, 4),
        (names(["Box.move", "Box.bump", "Box.step"]), 0)
    );
    assert_eq!(callers(&graph, 6), (Vec::new(), 0));
    let getter = Selector::new("Box.index", None).with_line(Some(2));
    let walk = graph.callers(getter, Limits::new(1));
    assert!(walk.expect("the name is defined").accessor);
}

#[test]
fn a_language_may_write_accessor_words_and_accessor_decorators() {
    let graph = decorated(Some(("get", &["set"])));

    assert_eq!(
        callees(&graph, "Box.step"),
        [("Box.index".to_owned(), 2), ("Box.index".to_owned(), 4)]
    );
    assert_eq!(
        callees(&graph, "Box.taken"),
        [("Box.lid".to_owned(), 20)],
        "a use on the class runs the accessor a word names"
    );
}

#[test]
fn the_references_of_a_decorated_accessor_list_each_use_that_runs_it() {
    let graph = decorated(None);

    assert_eq!(
        sites(&graph, 2),
        [
            ("Box.line", 11, Some(Access::Read)),
            ("Box.bump", 15, Some(Access::Update)),
            ("Box.taken", 17, Some(Access::Read)),
            ("Box.taken", 17, Some(Access::Write)),
            ("Box.step", 19, Some(Access::Read))
        ],
        "a use on the class runs nothing, so it stays a use of the definition its name binds"
    );
    assert_eq!(
        sites(&graph, 4),
        [
            ("Box.move", 13, Some(Access::Write)),
            ("Box.bump", 15, Some(Access::Update)),
            ("Box.step", 19, Some(Access::Write))
        ]
    );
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

/// A property `Index` whose `get` body calls `load` and whose `set` body calls `save`, with an initializer that calls
/// `seed`, a `Twice` whose `get` reads `Index`, and the methods that read, write and update `Index`.
fn holding_its_accessors() -> Graph {
    let property = |name: &str, signature: &str, line| {
        let mut symbol = field(name, line);
        symbol.signature = Some(signature.to_owned());
        symbol
    };
    let mut extraction = file(
        "Box.cs",
        vec![
            Symbol::new("Box", SymbolKind::Class, 1, 40),
            property("Index", "int Index { get => …; set => …; }", 2),
            property("Twice", "int Twice { get => …; }", 4),
            method("load", "load()", 6),
            method("save", "save()", 8),
            method("seed", "seed()", 10),
            method("read", "read()", 12),
            method("write", "write()", 14),
            method("bump", "bump()", 16),
            method("double", "double()", 20),
            method("both", "both()", 22),
        ],
    );
    let held = |callee: &str, accessor| {
        let mut call = crate::call(1, callee, 2);
        call.receiver = Some("self".to_owned());
        call.accessor = accessor;
        call
    };
    let called = |from, callee: &str, line| {
        let mut call: CallRef = crate::call(from, callee, line);
        call.receiver = Some("self".to_owned());
        call
    };
    extraction.calls = vec![
        held("load", Some(Accessor::Getter)),
        held("save", Some(Accessor::Setter)),
        held("seed", None),
        called(10, "read", 22),
    ];
    let mut twice = using(2, "Index", Access::Read, 4);
    twice.accessor = Some(Accessor::Getter);
    extraction.uses = vec![
        twice,
        using(6, "Index", Access::Read, 13),
        using(7, "Index", Access::Write, 15),
        using(8, "Index", Access::Update, 17),
        using(9, "Twice", Access::Read, 21),
        using(10, "Index", Access::Write, 23),
    ];
    let mut conventions = Conventions::default();
    conventions.accessor_words = Some(("get", &["set"]));
    graph_of(conventions, &[extraction])
}

fn reached(walk: Option<Walk<'_>>) -> Vec<(&str, u32)> {
    let mut reached: Vec<(&str, u32)> = (walk.expect("the name is defined").reached.iter())
        .map(|reached| (reached.symbol.name, reached.depth))
        .collect();
    reached.sort_unstable_by_key(|&(name, depth)| (depth, name));
    reached
}

#[test]
fn a_walk_through_a_property_goes_on_from_the_accessor_a_use_runs() {
    let graph = holding_its_accessors();
    let callees = |name| reached(graph.callees(name, Limits::new(3)));

    assert_eq!(callees("Box.read"), [("Index", 1), ("load", 2)]);
    assert_eq!(callees("Box.write"), [("Index", 1), ("save", 2)]);
    assert_eq!(
        callees("Box.bump"),
        [("Index", 1), ("load", 2), ("save", 2)]
    );
    assert_eq!(
        callees("Box.double"),
        [("Twice", 1), ("Index", 2), ("load", 3)]
    );
    assert_eq!(
        callees("Box.Index"),
        [("load", 1), ("save", 1), ("seed", 1)],
        "a walk from the property itself takes the calls of its whole declaration"
    );
}

#[test]
fn a_walk_over_callers_goes_on_from_the_accessor_that_holds_the_call() {
    let graph = holding_its_accessors();
    let callers = |name| reached(graph.callers(name, Limits::new(3)));

    assert_eq!(
        callers("Box.load"),
        [
            ("Index", 1),
            ("Twice", 2),
            ("bump", 2),
            ("read", 2),
            ("both", 3),
            ("double", 3)
        ]
    );
    assert_eq!(
        callers("Box.save"),
        [("Index", 1), ("both", 2), ("bump", 2), ("write", 2)]
    );
    assert_eq!(callers("Box.seed"), [("Index", 1)]);
}

#[test]
fn a_change_an_accessor_calls_reaches_the_users_that_run_it_and_one_an_initializer_calls_every_user()
 {
    let graph = holding_its_accessors();
    let reach = |name, line| {
        let segment = graph
            .analyze_segment("Box.cs", line..=line, Limits::new(3))
            .expect("the file is held");
        let changed = (segment.symbols.iter()).find(|symbol| symbol.definition.name == name);
        changed
            .expect("the file declares it")
            .blast
            .by_depth
            .clone()
    };

    assert_eq!(
        reach("load", 6),
        [1, 3, 2],
        "Twice, bump and read read Index, double reads Twice and both calls read"
    );
    assert_eq!(
        reach("save", 8),
        [1, 3],
        "both, bump and write write Index, and nothing calls them"
    );
    assert_eq!(
        reach("seed", 10),
        [1, 5, 1],
        "an initializer sets what every user of Index meets"
    );
}

#[test]
fn a_change_of_a_property_reaches_the_users_of_either_accessor() {
    let graph = holding_its_accessors();
    let change = graph.analyze_change(&[Region::new("Box.cs", 2..=2)], Limits::new(2));
    let index = (change.seeds.iter())
        .find(|seed| seed.symbol.name == "Index")
        .expect("the change covers the property");
    let mut consumers: Vec<&str> = (index.consumers.iter())
        .map(|user| user.symbol.name)
        .collect();
    consumers.sort_unstable();

    assert_eq!(consumers, ["Twice", "both", "bump", "read", "write"]);
    assert_eq!(
        (index.caller_count, index.user_count),
        (5, 5),
        "a use that runs an accessor calls the property"
    );
    assert_eq!(
        index.reach, 6,
        "double reads Twice, whose getter reads Index"
    );
}

#[test]
fn a_property_reached_in_both_accessors_is_one_symbol_the_walk_lists_and_counts_once() {
    let graph = holding_its_accessors();
    let walk = |depth| {
        graph
            .callees("Box.both", Limits::new(depth))
            .expect("the name is defined")
    };

    assert_eq!(
        reached(graph.callees("Box.both", Limits::new(3))),
        [("Index", 1), ("read", 1), ("save", 2), ("load", 3)],
        "the read of Index a call further out goes on to what its getter calls"
    );
    assert_eq!(
        walk(1).unexpanded,
        2,
        "Index and read stand at the depth bound"
    );
    assert_eq!(
        walk(2).unexpanded,
        2,
        "save does, and Index in the getter that read runs"
    );

    let capped = |cap| {
        (graph.callees("Box.both", Limits::new(3).with_max_symbols(cap)))
            .expect("the name is defined")
    };
    let (whole, cut) = (capped(5), capped(4));
    assert_eq!(
        (whole.reached.len(), whole.turned_away, whole.truncated),
        (4, 0, false),
        "Index in its getter takes no second place under the cap"
    );
    assert_eq!((cut.turned_away, cut.truncated), (1, true));
    assert_eq!(reached(Some(cut)), [("Index", 1), ("read", 1), ("save", 2)]);
}

#[test]
fn a_call_path_that_ends_at_a_property_in_both_accessors_counts_it_at_the_depth_bound_once() {
    let mut extraction = file(
        "Box.cs",
        vec![
            Symbol::new("Box", SymbolKind::Class, 1, 20),
            field("Index", 2),
            method("target", "target()", 4),
            method("first", "first()", 6),
            method("second", "second()", 8),
            method("apart", "apart()", 10),
        ],
    );
    let calling = |from, callee: &str, line, accessor| {
        let mut call: CallRef = crate::call(from, callee, line);
        call.receiver = Some("self".to_owned());
        call.accessor = accessor;
        call
    };
    extraction.calls = vec![
        calling(1, "first", 2, Some(Accessor::Getter)),
        calling(1, "second", 2, Some(Accessor::Setter)),
        calling(3, "target", 6, None),
        calling(4, "first", 8, None),
        calling(4, "target", 9, None),
    ];
    let graph = graph_of(Conventions::default(), &[extraction]);
    let at_depth_bound = |to| {
        let path = graph
            .call_path("Box.apart", to, Limits::new(2))
            .expect("both are defined");
        assert!(!path.found);
        path.at_depth_bound
    };

    assert_eq!(
        at_depth_bound("Box.target"),
        1,
        "both accessors stand at the bound"
    );
    assert_eq!(
        at_depth_bound("Box.first"),
        1,
        "the getter is nearer, the setter stands at the bound"
    );
}
