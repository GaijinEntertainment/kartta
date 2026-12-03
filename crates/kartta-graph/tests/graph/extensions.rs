//! A member call that no member answers, bound to an extension function of its receiver's type that its file sees.

use kartta_graph::Graph;
use kartta_lang::{
    CallRef, Conventions, ExtensionCallers, Extraction, MemberCalls, ParentSpelling, Symbol,
    SymbolFlags, SymbolId, SymbolKind,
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
