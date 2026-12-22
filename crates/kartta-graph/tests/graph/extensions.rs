//! A member call that no member answers, bound to an extension function of its receiver's type that its file sees.

use kartta_graph::{Graph, Limits};
use kartta_lang::{
    BareExtensions, BareReceivers, CallRef, CallsOnValues, Conventions, ExtensionCallers,
    Extraction, LibraryType, LibraryTypes, MemberCalls, ParentSpelling, Symbol, SymbolFlags,
    SymbolId, SymbolKind, Twins,
};

use crate::go_code::{callees_of, file, function};
use crate::{graph_of, member_call};

fn conventions(member_calls: MemberCalls) -> Conventions {
    let mut conventions = Conventions::default();
    conventions.member_calls = member_calls;
    conventions.parent_spelling = ParentSpelling::FromRoot;
    conventions.own_type_receivers = Some(&["this"]);
    conventions.base_receivers = &["super"];
    conventions
}

fn calls_extensions(path: &str) -> bool {
    !kartta_lang::path::has_extension(path, &["java"])
}

fn class(qualified: &str, lines: [u32; 2], parents: &[&str]) -> Symbol {
    let name = qualified.rsplit('.').next().unwrap_or(qualified);
    let mut symbol = Symbol::new(name, SymbolKind::Class, lines[0], lines[1]);
    qualified.clone_into(&mut symbol.qualified_name);
    symbol.parents = parents.iter().map(|&parent| parent.to_owned()).collect();
    symbol
}

fn method(owner: &str, name: &str, line: u32) -> Symbol {
    let mut symbol = Symbol::new(name, SymbolKind::Method, line, line);
    symbol.qualified_name = format!("{owner}.{name}");
    symbol.owner = owner.rsplit('.').next().map(str::to_owned);
    symbol
}

fn extension(package: &str, name: &str, line: u32, extended: &str) -> Symbol {
    let mut symbol = function(package, name, line);
    symbol.parents = vec![extended.to_owned()];
    symbol.most_arguments = 0;
    symbol
}

fn on(receiver: &str, callee: &str, line: u32) -> CallRef {
    let mut call = member_call(receiver, callee, line);
    call.arguments = 1;
    call
}

/// A call of `callee` on `receiver` from the third symbol of its file.
fn on_the_third(receiver: &str, callee: &str, line: u32) -> CallRef {
    let mut call = CallRef::new(
        SymbolId(3),
        callee.to_owned(),
        Some(receiver.to_owned()),
        line,
    );
    call.arguments = 1;
    call
}

fn files() -> Vec<Extraction> {
    let library = file(
        "lib.x",
        "p",
        vec![
            class("p.C", [1, 1], &[]),
            class("p.D", [2, 2], &["p.C"]),
            extension("p", "ext", 3, "p.C"),
            extension("p", "solo", 4, "p.C"),
            extension("p", "dup", 5, "p.C"),
            function("p", "plain", 6),
            extension("p", "twin", 7, "p.C"),
            extension("p", "twin", 8, "p.C"),
        ],
        Vec::new(),
    );
    let twin = file(
        "lib2.x",
        "p",
        vec![extension("p", "dup", 1, "p.C")],
        Vec::new(),
    );
    let mut tests = file(
        "lib_test.x",
        "p",
        vec![extension("p", "probe", 1, "p.C")],
        Vec::new(),
    );
    tests.symbols[0].flags = SymbolFlags::empty().with_test(true);
    let mut importing = file(
        "use.x",
        "q",
        vec![
            function("q", "run", 1),
            extension("q", "ext", 9, "q.Other"),
            extension("q", "solo", 10, "p.C"),
            function("q", "unrooted", 11),
        ],
        vec![
            on(".p.D", "ext", 2),
            on("", "solo", 3),
            on(".p.Gone", "ext", 4),
            on("super", "ext", 5),
            on_the_third("D", "ext", 12),
            on_the_third("Gone", "ext", 13),
        ],
    );
    importing.includes = vec![kartta_lang::IncludeRef::new("lib.x".to_owned())];
    let mut too_many = on(".p.C", "solo", 3);
    too_many.arguments = 3;
    let mut on_its_own = CallRef::new(SymbolId(2), "ext".to_owned(), Some("this".to_owned()), 6);
    on_its_own.arguments = 1;
    let mut in_package = file(
        "near.x",
        "p",
        vec![
            function("p", "near", 1),
            class("p.F", [5, 7], &["p.C"]),
            method("p.F", "go", 6),
        ],
        vec![
            on(".p.C", "ext", 2),
            too_many,
            on(".p.C", "dup", 4),
            on(".p.C", "probe", 4),
            on(".p.C", "plain", 4),
            on(".p.C", "wrong", 4),
            on(".p.C", "twin", 4),
            on_its_own,
        ],
    );
    in_package.includes = vec![kartta_lang::IncludeRef::new("rc.x".to_owned())];
    let mut all = vec![library, twin, tests, importing, in_package];
    all.extend(apart());
    all
}

/// The files no call of the others binds into: a namesake of a type they extend, a package nothing includes, and a
/// file of a language that calls no extension as a member.
fn apart() -> Vec<Extraction> {
    let namesake = file(
        "rc.x",
        "r",
        vec![class("r.C", [1, 1], &[]), extension("r", "wrong", 2, "r.C")],
        Vec::new(),
    );
    let elsewhere = file(
        "far.x",
        "r",
        vec![function("r", "far", 1)],
        vec![on(".p.C", "ext", 2)],
    );
    let mut java = file(
        "J.java",
        "q",
        vec![function("q", "fromJava", 1)],
        vec![on(".p.D", "ext", 2), on("", "solo", 3)],
    );
    java.includes = vec![kartta_lang::IncludeRef::new("lib.x".to_owned())];
    vec![namesake, elsewhere, java]
}

fn graph(member_calls: MemberCalls) -> Graph {
    graph_of(conventions(member_calls), &files())
}

#[test]
fn a_member_call_binds_the_nearest_extension_of_its_receiver_s_type_its_file_sees() {
    let graph = graph(MemberCalls::MembersOrExtensions(ExtensionCallers(
        calls_extensions,
    )));

    assert_eq!(
        callees_of(&graph, "q.run"),
        [
            ("lib.x:p.ext".to_owned(), 70),
            ("use.x:q.solo".to_owned(), 15)
        ]
    );
    assert_eq!(
        callees_of(&graph, "p.near"),
        [
            ("lib.x:p.ext".to_owned(), 75),
            ("lib.x:p.twin".to_owned(), 70)
        ],
        "of two overloads one file offers, the first, below certain"
    );
    assert_eq!(
        callees_of(&graph, "p.F.go"),
        [("lib.x:p.ext".to_owned(), 75)]
    );
    assert_eq!(
        callees_of(&graph, "q.unrooted"),
        [
            ("lib.x:p.ext".to_owned(), 70),
            ("use.x:q.ext".to_owned(), 15)
        ],
        "a receiver no import roots takes the class of its name, and one of a type the graph does not hold any"
    );
    assert_eq!(
        callees_of(&graph, "r.far"),
        Vec::<(String, u8)>::new(),
        "no file it sees declares the extension"
    );
    assert_eq!(
        callees_of(&graph, "q.fromJava"),
        Vec::<(String, u8)>::new(),
        "a file of a language that calls no extension as a member"
    );
}

#[test]
fn a_member_call_binds_no_extension_where_member_calls_take_members_alone() {
    let graph = graph(MemberCalls::Members);

    assert_eq!(callees_of(&graph, "q.run"), Vec::<(String, u8)>::new());
    assert_eq!(callees_of(&graph, "p.near"), Vec::<(String, u8)>::new());
}

/// Conventions as C#'s: a receiver names its value's class by its last name, as a parent is written.
fn typed_conventions(member_calls: MemberCalls) -> Conventions {
    let mut conventions = Conventions::default();
    conventions.member_calls = member_calls;
    conventions.own_type_receivers = Some(&["this"]);
    conventions.base_receivers = &["base"];
    conventions.bare_receivers = BareReceivers::Classes(&["base", "this"]);
    conventions.calls_on_values = CallsOnValues::NoNearestGuess;
    conventions.twins = Twins::Overloads;
    conventions
}

const fn every_file(_path: &str) -> bool {
    true
}

fn extension_method(class: &str, extended: Option<&str>, line: u32, arguments: u8) -> Symbol {
    let mut symbol = method(class, "Run", line);
    symbol.exported = true;
    symbol.parents = extended.map(str::to_owned).into_iter().collect();
    (symbol.fewest_arguments, symbol.most_arguments) = (arguments, arguments);
    symbol
}

fn from(caller: u32, receiver: Option<&str>, arguments: u8) -> CallRef {
    let mut call = CallRef::new(
        SymbolId(caller),
        "Run".to_owned(),
        receiver.map(str::to_owned),
        10 + caller,
    );
    call.arguments = arguments;
    call
}

/// A static class of extension methods named `Run`, the one of `string` taking one argument beside its value, and
/// a caller per shape of call in the class's package.
fn typed_files() -> Vec<Extraction> {
    let mut sync = file(
        "sync.x",
        "p",
        vec![
            class("p.Sync", [1, 9], &[]),
            extension_method("p.Sync", Some("string"), 2, 1),
            extension_method("p.Sync", Some("Task"), 3, 0),
            extension_method("p.Sync", None, 4, 1),
            method("p.Sync", "Bare", 5),
            class("p.JobA", [10, 10], &[]),
            extension_method("p.JobA", Some("Job"), 10, 0),
            class("p.JobB", [11, 11], &[]),
            extension_method("p.JobB", Some("Job"), 11, 0),
        ],
        vec![{
            let mut bare = CallRef::new(SymbolId(4), "Run".to_owned(), None, 5);
            bare.arguments = 2;
            bare
        }],
    );
    sync.symbols[0].exported = true;
    let callers = ["onTask", "onInt", "untyped", "throughClass", "onJob"];
    let use_file = file(
        "use.x",
        "p",
        callers
            .iter()
            .zip(1..)
            .map(|(&name, line)| function("p", name, line))
            .collect(),
        vec![
            from(0, Some("Task"), 1),
            from(1, Some("int"), 1),
            from(2, Some(""), 1),
            from(3, Some("Sync"), 3),
            from(4, Some("Job"), 1),
        ],
    );
    let mut far = file(
        "far.x",
        "q",
        vec![function("q", "tied", 1), function("q", "none", 2)],
        vec![from(0, Some("Sync"), 2), from(1, Some("Sync"), 0)],
    );
    far.includes = vec![kartta_lang::IncludeRef::new("sync.x".to_owned())];
    let namesake = file(
        "other.x",
        "r",
        vec![class("r.Other", [1, 3], &[]), method("r.Other", "Run", 2)],
        Vec::new(),
    );
    vec![sync, use_file, far, namesake]
}

#[test]
fn a_call_on_a_named_type_binds_the_extension_method_whose_parent_spells_it_and_an_untyped_value_none()
 {
    let graph = graph_of(
        typed_conventions(MemberCalls::MembersOrTypedExtensions(ExtensionCallers(
            every_file,
        ))),
        &typed_files(),
    );

    assert_eq!(
        [
            callees_of(&graph, "p.onTask"),
            callees_of(&graph, "p.onInt"),
            callees_of(&graph, "p.untyped"),
        ],
        [
            vec![("sync.x:p.Sync.Run".to_owned(), 75)],
            Vec::new(),
            Vec::new()
        ]
    );
}

#[test]
fn a_call_through_the_class_or_bare_passes_the_extended_value_and_binds_a_plain_overload_ahead_of_an_extension()
 {
    let graph = graph_of(
        typed_conventions(MemberCalls::MembersOrTypedExtensions(ExtensionCallers(
            every_file,
        ))),
        &typed_files(),
    );

    let lines = |caller| {
        let walk = graph
            .callees(caller, Limits::new(1))
            .expect("the caller is held");
        walk.reached
            .iter()
            .map(|reached| (reached.symbol.line, reached.confidence))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        [
            lines("p.throughClass"),
            lines("p.Sync.Bare"),
            lines("q.tied"),
            lines("q.none")
        ],
        [vec![(2, 85)], vec![(2, 80)], vec![(4, 70)], vec![(4, 85)]]
    );
}

#[test]
fn a_call_on_a_named_type_that_one_file_s_extension_overloads_take_binds_the_first_below_certain() {
    let graph = graph_of(
        typed_conventions(MemberCalls::MembersOrTypedExtensions(ExtensionCallers(
            every_file,
        ))),
        &typed_files(),
    );

    let walk = graph
        .callees("p.onJob", Limits::new(1))
        .expect("the caller is held");
    let bound: Vec<(u32, u8)> = walk
        .reached
        .iter()
        .map(|reached| (reached.symbol.line, reached.confidence))
        .collect();

    assert_eq!(bound, [(10, 70)]);
}

/// A library whose `Box` converts to `IBox`, which inherits `ISeq`, whose `Jar` inherits `Box`, and whose `Box` and
/// `Cup` declare a `Run` taking one argument.
const LIBRARY: LibraryTypes = LibraryTypes::new(
    "Obj",
    &[
        LibraryType::new("Box", &["Obj"], &["IBox"], &[("Run", 1, 1)]),
        LibraryType::new("Cup", &["Obj"], &[], &[("Run", 1, 1)]),
        LibraryType::new("IBox", &["ISeq"], &[], &[]),
        LibraryType::new("ISeq", &[], &[], &[]),
        LibraryType::new("Jar", &["Box"], &[], &[]),
        LibraryType::new("Obj", &[], &[], &[]),
    ],
);

#[test]
fn a_library_type_s_value_binds_its_own_type_s_extension_else_the_nearest_one_no_method_answers() {
    let mut conventions = typed_conventions(MemberCalls::MembersOrTypedExtensions(
        ExtensionCallers(every_file),
    ));
    conventions.library_types = Some(LIBRARY);
    let extensions = file(
        "seq.x",
        "p",
        vec![
            class("p.Seq", [1, 9], &[]),
            extension_method("p.Seq", Some("ISeq"), 2, 0),
            extension_method("p.Seq", Some("IBox"), 3, 0),
            extension_method("p.Seq", Some("IBox"), 4, 1),
            extension_method("p.Seq", Some("Obj"), 5, 0),
            extension_method("p.Seq", Some("Cup"), 6, 1),
        ],
        Vec::new(),
    );
    let callers = [
        "onBox",
        "onBoxWithArgument",
        "onStamp",
        "onCup",
        "onJar",
        "onJarBare",
    ];
    let use_file = file(
        "use.x",
        "p",
        callers
            .iter()
            .zip(1..)
            .map(|(&name, line)| function("p", name, line))
            .collect(),
        vec![
            from(0, Some("Box"), 1),
            from(1, Some("Box"), 2),
            from(2, Some("Stamp"), 1),
            from(3, Some("Cup"), 2),
            from(4, Some("Jar"), 2),
            from(5, Some("Jar"), 1),
        ],
    );
    let graph = graph_of(conventions, &[extensions, use_file]);
    let lines = |caller| {
        let walk = graph
            .callees(caller, Limits::new(1))
            .expect("the caller is held");
        walk.reached
            .iter()
            .map(|reached| reached.symbol.line)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        [
            lines("p.onBox"),
            lines("p.onBoxWithArgument"),
            lines("p.onStamp"),
            lines("p.onCup"),
            lines("p.onJar"),
            lines("p.onJarBare")
        ],
        [vec![3], Vec::new(), vec![5], vec![6], Vec::new(), vec![3]]
    );
}

#[test]
fn a_type_the_extension_s_file_sees_under_a_library_type_s_name_takes_no_value_through_the_library()
{
    let mut conventions = typed_conventions(MemberCalls::MembersOrTypedExtensions(
        ExtensionCallers(every_file),
    ));
    conventions.library_types = Some(LIBRARY);
    let extensions = file(
        "seq.x",
        "p",
        vec![
            class("p.Obj", [1, 1], &[]),
            class("p.Pail", [3, 3], &[]),
            class("p.Seq", [4, 9], &[]),
            extension_method("p.Seq", Some("Obj"), 5, 0),
            extension_method("p.Seq", Some("ISeq"), 6, 0),
        ],
        Vec::new(),
    );
    let elsewhere = file("q.x", "q", vec![class("q.ISeq", [1, 1], &[])], Vec::new());
    let callers = ["onObj", "onPail", "onBox"];
    let use_file = file(
        "use.x",
        "p",
        callers
            .iter()
            .zip(1..)
            .map(|(&name, line)| function("p", name, line))
            .collect(),
        vec![
            from(0, Some("Obj"), 1),
            from(1, Some("Pail"), 1),
            from(2, Some("Box"), 1),
        ],
    );
    let graph = graph_of(conventions, &[extensions, elsewhere, use_file]);
    let lines = |caller| {
        let walk = graph
            .callees(caller, Limits::new(1))
            .expect("the caller is held");
        walk.reached
            .iter()
            .map(|reached| reached.symbol.line)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        [lines("p.onObj"), lines("p.onPail"), lines("p.onBox")],
        [vec![5], Vec::new(), vec![6]]
    );
}

fn shows_its_receivers(path: &str) -> bool {
    !kartta_lang::path::has_extension(path, &["script"])
}

/// A file at `path` whose callers each make one bare call of `check`, an extension function of `extended`, the type
/// `p.Base` or another as written; `mark` sets how the calls are written.
fn bare_calls(path: &str, extended: &[&str], mark: fn(&mut CallRef)) -> Graph {
    bare_calls_among(0, path, extended, mark)
}

/// The calls of [`bare_calls`] in a graph where `fields` fields of another type share the name `check`.
fn bare_calls_among(fields: u32, path: &str, extended: &[&str], mark: fn(&mut CallRef)) -> Graph {
    let mut inner = class("p.Outer.Inner", [6, 7], &[]);
    inner.owner = Some("Outer".to_owned());
    let mut check = extension("p", "check", 1, "");
    check.parents = extended.iter().map(|&ty| ty.to_owned()).collect();
    let library = file(
        "lib.x",
        "p",
        vec![
            check,
            class("p.Base", [3, 3], &[]),
            class("p.Middle", [4, 4], &["p.Base"]),
        ],
        Vec::new(),
    );
    let callers = file(
        path,
        "p",
        vec![
            class("p.C", [1, 2], &[]),
            method("p.C", "apart", 2),
            class("p.D", [3, 4], &["p.Middle"]),
            method("p.D", "derived", 4),
            class("p.Outer", [5, 8], &["p.Base"]),
            inner,
            method("p.Outer.Inner", "inner", 7),
            extension("p", "onBase", 9, "p.Middle"),
            extension("p", "onC", 11, "p.C"),
            function("p", "plain", 13),
            class("p.G", [15, 16], &["star.Middle"]),
            method("p.G", "guessed", 16),
        ],
        [1, 3, 6, 7, 8, 9, 11]
            .into_iter()
            .map(|caller| {
                let mut call =
                    CallRef::new(SymbolId(caller), "check".to_owned(), None, 20 + caller);
                mark(&mut call);
                call
            })
            .collect(),
    );
    let mut conventions = conventions(MemberCalls::Members);
    conventions.bare_extensions =
        BareExtensions::OfReceiversInScope(ExtensionCallers(shows_its_receivers));
    let namesakes = (1..=fields)
        .map(|line| {
            let mut field = Symbol::new("check", SymbolKind::Field, line, line);
            field.owner = Some("Fields".to_owned());
            field
        })
        .collect();
    let namesakes = file("fields.x", "p", namesakes, Vec::new());
    graph_of(conventions, &[library, callers, namesakes])
}

const BARE_CALLERS: [&str; 7] = [
    "p.C.apart",
    "p.D.derived",
    "p.Outer.Inner.inner",
    "p.onBase",
    "p.onC",
    "p.plain",
    "p.G.guessed",
];

/// The callers of [`bare_calls`] whose call binds `check`.
fn that_bind(graph: &Graph) -> Vec<&'static str> {
    BARE_CALLERS
        .into_iter()
        .filter(|caller| !callees_of(graph, caller).is_empty())
        .collect()
}

#[test]
fn a_bare_call_binds_an_extension_only_of_a_type_that_a_class_around_it_or_its_caller_s_own_receiver_may_be()
 {
    let graph = bare_calls("use.x", &["p.Base"], |_| {});

    assert_eq!(
        that_bind(&graph),
        [
            "p.D.derived",
            "p.Outer.Inner.inner",
            "p.onBase",
            "p.G.guessed"
        ],
        "a base written as a type of another package may be the held type of its last name"
    );
    let callers = graph
        .callers("p.check", Limits::new(1))
        .expect("the extension is held");
    assert_eq!(callers.reached.len(), 4);
}

#[test]
fn a_name_many_definitions_share_binds_an_extension_by_the_receivers_in_scope_too() {
    let graph = bare_calls_among(100, "use.x", &["p.Base"], |_| {});

    assert_eq!(
        that_bind(&graph),
        that_bind(&bare_calls("use.x", &["p.Base"], |_| {}))
    );
}

#[test]
fn a_bare_call_binds_an_extension_of_a_type_parameter_by_the_bound_it_keeps_last() {
    let graph = bare_calls("use.x", &["p.T", "p.Base"], |_| {});

    assert_eq!(
        that_bind(&graph),
        [
            "p.D.derived",
            "p.Outer.Inner.inner",
            "p.onBase",
            "p.G.guessed"
        ]
    );
}

#[test]
fn a_bare_call_binds_an_extension_of_a_type_the_graph_does_not_hold_only_where_a_value_is_in_scope()
{
    let graph = bare_calls("use.x", &["lib.Any"], |_| {});

    assert_eq!(
        that_bind(&graph),
        [
            "p.C.apart",
            "p.D.derived",
            "p.Outer.Inner.inner",
            "p.onBase",
            "p.onC",
            "p.G.guessed"
        ]
    );
}

#[test]
fn a_bare_call_on_a_value_no_definition_shows_or_in_a_file_that_shows_none_binds_any_type_s_extension()
 {
    let unseen = bare_calls("use.x", &["p.Base"], |call| call.on_an_unseen_value = true);
    let script = bare_calls("use.script", &["p.Base"], |_| {});

    assert_eq!(that_bind(&unseen), BARE_CALLERS);
    assert_eq!(that_bind(&script), BARE_CALLERS);
}

#[test]
fn the_mark_of_one_call_on_an_unseen_value_frees_no_other_call() {
    let graph = bare_calls("use.x", &["p.Base"], |call| {
        call.on_an_unseen_value = call.site_of == SymbolId(1);
    });

    assert_eq!(
        that_bind(&graph),
        [
            "p.C.apart",
            "p.D.derived",
            "p.Outer.Inner.inner",
            "p.onBase",
            "p.G.guessed"
        ]
    );
}

#[test]
fn a_bare_call_picks_the_extension_of_its_receiver_among_those_of_one_name_an_enum_s_too() {
    let mut color = Symbol::new("Color", SymbolKind::Enum, 5, 7);
    color.qualified_name = "p.Color".to_owned();
    color.parents = vec!["p.Base".to_owned()];
    let library = file(
        "lib.x",
        "p",
        vec![
            extension("p", "check", 1, "p.C"),
            extension("p", "check", 2, "p.Color"),
            extension("p", "probe", 3, "p.Base"),
            class("p.Base", [4, 4], &[]),
        ],
        Vec::new(),
    );
    let callers = [
        ("p.C.m", method("p.C", "m", 3)),
        ("p.Color.m", method("p.Color", "m", 6)),
        ("p.onC", extension("p", "onC", 8, "p.C")),
        ("p.onColor", extension("p", "onColor", 9, "p.Color")),
    ];
    let calls = (2..6)
        .flat_map(|caller| {
            ["check", "probe"]
                .map(|callee| CallRef::new(SymbolId(caller), callee.to_owned(), None, 10 + caller))
        })
        .collect();
    let symbols = [class("p.C", [2, 4], &[]), color].into_iter();
    let symbols = symbols.chain(callers.iter().map(|(_, symbol)| symbol.clone()));
    let mut conventions = conventions(MemberCalls::Members);
    conventions.bare_extensions =
        BareExtensions::OfReceiversInScope(ExtensionCallers(shows_its_receivers));
    let graph = graph_of(
        conventions,
        &[library, file("use.x", "p", symbols.collect(), calls)],
    );

    let lines = callers.map(|(caller, _)| {
        let walk = graph
            .callees(caller, Limits::new(1))
            .expect("the caller is held");
        let mut lines: Vec<u32> = (walk.reached.iter())
            .map(|reached| reached.symbol.line)
            .collect();
        lines.sort_unstable();
        lines
    });
    assert_eq!(lines, [vec![1], vec![2, 3], vec![1], vec![2, 3]]);
}

#[test]
fn a_bare_call_binds_a_member_extension_by_the_receivers_in_scope_as_a_top_level_one() {
    let member = |extended: &str, line| {
        let mut read = method("p.Host", "read", line);
        read.parents = vec![extended.to_owned()];
        read
    };
    let mut on_right = method("p.Host", "onRight", 6);
    on_right.parents = vec!["p.T".to_owned(), "p.Right".to_owned()];
    let host = file(
        "host.x",
        "p",
        vec![
            class("p.Left", [1, 1], &[]),
            class("p.Right", [2, 2], &[]),
            class("p.Host", [3, 8], &[]),
            member("p.Left", 4),
            member("p.Right", 5),
            on_right,
            method("p.Host", "plain", 7),
        ],
        [5, 6]
            .into_iter()
            .map(|caller| CallRef::new(SymbolId(caller), "read".to_owned(), None, 1 + caller))
            .collect(),
    );
    let mut conventions = conventions(MemberCalls::Members);
    conventions.bare_extensions =
        BareExtensions::OfReceiversInScope(ExtensionCallers(shows_its_receivers));
    let graph = graph_of(conventions, &[host]);

    let callers = graph
        .callees("p.Host.onRight", Limits::new(1))
        .expect("the caller is held");
    let lines: Vec<u32> = (callers.reached.iter())
        .map(|reached| reached.symbol.line)
        .collect();
    assert_eq!(lines, [5]);
    assert_eq!(callees_of(&graph, "p.Host.plain"), []);
}

#[test]
fn a_type_alias_may_stand_for_the_type_an_extension_extends() {
    let mut alias = Symbol::new("Alias", SymbolKind::TypeAlias, 5, 5);
    alias.qualified_name = "p.Alias".to_owned();
    let library = file(
        "lib.x",
        "p",
        vec![
            extension("p", "check", 1, "p.Alias"),
            extension("p", "probe", 2, "p.Base"),
            class("p.Base", [4, 4], &[]),
            alias,
        ],
        Vec::new(),
    );
    let callers = file(
        "use.x",
        "p",
        vec![
            class("p.C", [1, 2], &[]),
            method("p.C", "ofAnAlias", 2),
            class("p.D", [3, 4], &["p.Alias"]),
            method("p.D", "belowAnAlias", 4),
            extension("p", "onAnAlias", 5, "p.Alias"),
        ],
        [(1, "check"), (3, "probe"), (4, "probe")]
            .into_iter()
            .map(|(caller, callee)| CallRef::new(SymbolId(caller), callee.to_owned(), None, 9))
            .collect(),
    );
    let mut conventions = conventions(MemberCalls::Members);
    conventions.bare_extensions =
        BareExtensions::OfReceiversInScope(ExtensionCallers(shows_its_receivers));
    let graph = graph_of(conventions, &[library, callers]);

    let bound = |caller| callees_of(&graph, caller).len();
    assert_eq!(
        [
            bound("p.C.ofAnAlias"),
            bound("p.D.belowAnAlias"),
            bound("p.onAnAlias")
        ],
        [1, 1, 1]
    );
}
