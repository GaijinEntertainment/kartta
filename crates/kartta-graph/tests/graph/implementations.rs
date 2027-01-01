//! The types that name a type as a parent: how a written parent meets the type it names, transitively, and what the
//! depth bound and the limit left out.

use kartta_graph::{Graph, Implementations, Limits, OutsideImplementations, Selector};
use kartta_lang::{
    BlanketImpl, Conventions, Extraction, FILE_SCOPE, ImportBinding, OutsideTypeImpl, Registration,
    Symbol, SymbolId, SymbolKind, ValueUses,
};

use crate::{file, graph_of as graph, including};

fn ty(name: &str, qualified: &str, line: u32, parents: &[&str]) -> Symbol {
    let mut symbol = Symbol::new(name, SymbolKind::Class, line, line + 5);
    qualified.clone_into(&mut symbol.qualified_name);
    symbol.parents = parents.iter().map(|&parent| parent.to_owned()).collect();
    symbol
}

fn found(implementations: &Implementations<'_>) -> Vec<(String, u32)> {
    implementations
        .found
        .iter()
        .map(|implementor| {
            (
                format!(
                    "{}:{}",
                    implementor.symbol.file, implementor.symbol.qualified_name
                ),
                implementor.depth,
            )
        })
        .collect()
}

fn cpp() -> Conventions {
    let mut conventions = Conventions::default();
    conventions.scope_separator = Some("::");
    conventions
}

fn hierarchy() -> Graph {
    graph(
        cpp(),
        &[
            file("base.h", vec![ty("Base", "Base", 1, &[])]),
            including(
                file("shape.h", vec![ty("Shape", "Shape", 1, &["Base"])]),
                &["base.h"],
            ),
            including(
                file(
                    "circle.h",
                    vec![
                        ty("Circle", "Circle", 1, &["Shape"]),
                        ty("Ring", "Ring", 9, &["Circle"]),
                    ],
                ),
                &["shape.h"],
            ),
            including(
                file("square.h", vec![ty("Square", "Square", 1, &["Shape"])]),
                &["shape.h"],
            ),
        ],
    )
}

fn blanket(path: &str, interface: &str, line: u32) -> Extraction {
    let mut extraction = file(path, Vec::new());
    extraction.blanket_impls = vec![BlanketImpl::new(interface.to_owned(), line)];
    extraction
}

fn blankets(implementations: &Implementations<'_>) -> Vec<String> {
    (implementations.blanket_impls.iter())
        .map(|blanket| format!("{}:{}", blanket.file, blanket.line))
        .collect()
}

#[test]
fn a_type_lists_the_blanket_impls_whose_trait_reaches_it_until_their_file_goes() {
    let mut graph = graph(
        Conventions::default(),
        &[
            file("a/tr.rs", vec![ty("Tr", "Tr", 1, &[])]),
            blanket("a/wide.rs", "Tr", 3),
            blanket("a/more.rs", "Tr", 7),
            blanket("a/other.rs", "Other", 2),
            file("b/tr.rs", vec![ty("Tr", "Tr", 1, &[])]),
            blanket("b/wide.rs", "Tr", 5),
        ],
    );
    let near = |graph: &Graph| {
        let near = graph.implementations(Selector::new("Tr", Some("a/")), 1, 10);
        blankets(&near.expect("a type"))
    };

    assert_eq!(near(&graph), ["a/more.rs:7", "a/wide.rs:3"]);
    assert!(graph.remove("a/more.rs"));
    assert_eq!(near(&graph), ["a/wide.rs:3"]);
}

fn outside_impl(path: &str, interface: &str, line: u32) -> Extraction {
    let mut extraction = file(path, Vec::new());
    extraction.outside_type_impls = vec![OutsideTypeImpl::new(interface.to_owned(), line)];
    extraction
}

fn outside_impl_reading(path: &str, interface: &str, line: u32, read_from: &str) -> Extraction {
    let mut extraction = outside_impl(path, interface, line);
    extraction.outside_type_impls[0].interface_file = Some(read_from.to_owned());
    extraction
}

#[test]
fn a_type_lists_the_impls_for_a_type_outside_the_graph_whose_trait_reaches_it_until_their_file_goes()
 {
    let mut graph = graph(
        Conventions::default(),
        &[
            file("a/tr.rs", vec![ty("Tr", "Tr", 1, &[])]),
            outside_impl("a/num.rs", "Tr", 3),
            outside_impl("a/text.rs", "Tr", 7),
            outside_impl("a/other.rs", "Other", 2),
            blanket("a/wide.rs", "Tr", 4),
            file("b/tr.rs", vec![ty("Tr", "Tr", 1, &[])]),
            outside_impl("b/num.rs", "Tr", 5),
            outside_impl_reading("b/far.rs", "Tr", 9, "a/tr.rs"),
        ],
    );
    let near = |graph: &Graph| {
        let near = graph.implementations(Selector::new("Tr", Some("a/")), 1, 10);
        let near = near.expect("a type");
        let listed: Vec<String> = (near.outside_type_impls.iter())
            .map(|outside| format!("{}:{}", outside.file, outside.line))
            .collect();
        (listed, blankets(&near))
    };

    assert_eq!(
        near(&graph),
        (
            vec![
                "a/num.rs:3".to_owned(),
                "a/text.rs:7".to_owned(),
                "b/far.rs:9".to_owned()
            ],
            vec!["a/wide.rs:4".to_owned()]
        )
    );
    assert!(graph.remove("a/text.rs"));
    assert_eq!(near(&graph).0, ["a/num.rs:3", "b/far.rs:9"]);
}

#[test]
fn implementors_come_nearest_first_then_in_path_order() {
    let graph = hierarchy();

    let direct = graph
        .implementations("Shape", 1, 10)
        .expect("Shape is a type");
    let deep = graph
        .implementations("Base", 3, 10)
        .expect("Base is a type");

    assert_eq!(direct.root.name, "Shape");
    assert_eq!(
        found(&direct),
        [
            ("circle.h:Circle".to_owned(), 1),
            ("square.h:Square".to_owned(), 1)
        ]
    );
    assert_eq!(direct.unexpanded, 2);
    assert_eq!(
        found(&deep),
        [
            ("shape.h:Shape".to_owned(), 1),
            ("circle.h:Circle".to_owned(), 2),
            ("square.h:Square".to_owned(), 2),
            ("circle.h:Ring".to_owned(), 3),
        ]
    );
    assert_eq!(deep.unexpanded, 1);
}

#[test]
fn the_answer_holds_the_parents_the_selected_type_writes() {
    let graph = hierarchy();

    let shape = graph
        .implementations("Shape", 1, 10)
        .expect("Shape is a type");
    let base = graph
        .implementations("Base", 1, 10)
        .expect("Base is a type");

    assert_eq!(
        (shape.root_parents, base.root_parents),
        (vec!["Base"], Vec::<&str>::new())
    );
}

#[test]
fn the_answer_holds_the_members_within_the_selected_type_s_lines() {
    let member = |name: &str, line: u32, owner: &str| {
        let mut symbol = Symbol::new(name, SymbolKind::Method, line, line);
        symbol.owner = Some(owner.to_owned());
        symbol
    };
    let graph = graph(
        cpp(),
        &[file(
            "shape.h",
            vec![
                ty("Shape", "Shape", 1, &[]),
                member("draw", 4, "Shape"),
                member("last", 6, "Shape"),
                member("area", 2, "Shape"),
                member("inner", 3, "Shape.Inner"),
                member("first", 1, "Shape"),
                ty("Base", "Base", 7, &[]),
                member("size", 8, "Base"),
                member("later", 20, "Shape"),
            ],
        )],
    );

    let shape = graph
        .implementations("Shape", 1, 10)
        .expect("Shape is a type");

    let members: Vec<&str> = (shape.root_members.iter())
        .map(|member| member.name)
        .collect();
    assert_eq!(members, ["first", "area", "draw", "last"]);
}

#[test]
fn the_answer_holds_the_outside_module_an_import_binds_each_parent_s_first_name_to() {
    let mut shape = file(
        "shape.py",
        vec![ty(
            "Shape",
            "Shape",
            1,
            &[
                "t.Protocol",
                "Protocol",
                "local.Base",
                "Base",
                "Late",
                "typing.Protocol",
            ],
        )],
    );
    shape.bindings = vec![
        ImportBinding::new(Some("t".to_owned()), None, "typing".to_owned()),
        ImportBinding::new(None, None, "typing".to_owned()),
        ImportBinding::new(
            Some("Protocol".to_owned()),
            None,
            "asyncio/Protocol".to_owned(),
        ),
        ImportBinding::new(
            Some("local".to_owned()),
            Some("pkg".to_owned()),
            "pkg".to_owned(),
        ),
        ImportBinding::new(Some("Late".to_owned()), None, "first".to_owned()),
        ImportBinding::new(
            Some("Late".to_owned()),
            Some("pkg".to_owned()),
            "pkg".to_owned(),
        ),
    ];
    let graph = graph(Conventions::default(), &[shape]);

    let shape = graph
        .implementations("Shape", 1, 10)
        .expect("Shape is a type");

    assert_eq!(
        shape.root_parent_modules,
        [
            Some("typing"),
            Some("asyncio"),
            None,
            None,
            None,
            Some("typing")
        ]
    );
}

#[test]
fn a_type_reached_through_two_parents_is_listed_once() {
    let mut graph = hierarchy();
    graph.insert(&including(
        file("tile.h", vec![ty("Tile", "Tile", 1, &["Circle", "Square"])]),
        &["circle.h", "square.h"],
    ));

    let deep = graph
        .implementations("Shape", 3, 10)
        .expect("Shape is a type");

    assert_eq!(
        found(&deep),
        [
            ("circle.h:Circle".to_owned(), 1),
            ("square.h:Square".to_owned(), 1),
            ("circle.h:Ring".to_owned(), 2),
            ("tile.h:Tile".to_owned(), 2),
        ]
    );
    assert_eq!(deep.total, 4);
}

#[test]
fn the_limit_bounds_the_answer_and_the_total_counts_every_implementor() {
    let graph = hierarchy();

    let limited = graph.implementations("Base", 3, 2).expect("Base is a type");
    let none = graph
        .implementations("Base", 0, 10)
        .expect("Base is a type");

    assert_eq!(
        found(&limited),
        [
            ("shape.h:Shape".to_owned(), 1),
            ("circle.h:Circle".to_owned(), 2)
        ]
    );
    assert_eq!(limited.total, 4);
    assert_eq!((none.total, none.unexpanded), (0, 1));
}

#[test]
fn a_bare_parent_names_the_nearest_type_of_its_name() {
    let graph = graph(
        cpp(),
        &[
            file("a/base.h", vec![ty("Base", "a::Base", 1, &[])]),
            file("b/base.h", vec![ty("Base", "b::Base", 1, &[])]),
            including(
                file("a/child.h", vec![ty("Child", "a::Child", 1, &["Base"])]),
                &["a/base.h"],
            ),
        ],
    );

    let included = graph.implementations("a::Base", 1, 10).expect("a type");
    let elsewhere = graph.implementations("b::Base", 1, 10).expect("a type");

    assert_eq!(found(&included), [("a/child.h:a::Child".to_owned(), 1)]);
    assert_eq!(found(&elsewhere), []);
}

#[test]
fn a_qualified_parent_names_only_a_type_whose_qualified_name_ends_with_it() {
    let graph = graph(
        cpp(),
        &[
            file("a.h", vec![ty("Base", "ns::Base", 1, &[])]),
            file("b.h", vec![ty("Base", "other::Base", 1, &[])]),
            file(
                "c.h",
                vec![
                    ty("Spelled", "Spelled", 1, &["ns::Base"]),
                    ty("Rooted", "Rooted", 9, &["::Base"]),
                ],
            ),
            file("d.h", vec![ty("Base", "Base", 1, &[])]),
        ],
    );

    let ns = graph.implementations("ns::Base", 1, 10).expect("a type");
    let other = graph.implementations("other::Base", 1, 10).expect("a type");
    let global = graph.implementations("Base", 1, 10).expect("a type");

    assert_eq!(found(&ns), [("c.h:Spelled".to_owned(), 1)]);
    assert_eq!(found(&other), []);
    assert_eq!(global.root.file, "d.h");
    assert_eq!(found(&global), [("c.h:Rooted".to_owned(), 1)]);
}

#[test]
fn a_parent_names_the_type_the_scopes_enclosing_its_child_reach_first() {
    let graph = graph(
        cpp(),
        &[
            file(
                "ast/visitor.h",
                vec![
                    ty("Visitor", "sq::Visitor", 1, &[]),
                    ty("Task", "sq::cm::Task", 9, &[]),
                ],
            ),
            file(
                "das/visitor.h",
                vec![
                    ty("Visitor", "das::Visitor", 1, &[]),
                    ty("Task", "nv::cm::Task", 9, &[]),
                ],
            ),
            file("global/visitor.h", vec![ty("Visitor", "Visitor", 1, &[])]),
            file(
                "lint/collector.h",
                vec![
                    ty("Collector", "sq::lint::Collector", 1, &["Visitor"]),
                    ty("Runner", "sq::lint::Runner", 9, &["cm::Task"]),
                    ty("Walker", "Walker", 17, &["Visitor"]),
                ],
            ),
        ],
    );

    let enclosing = graph.implementations("sq::Visitor", 1, 10).expect("a type");
    let unrelated = graph
        .implementations("das::Visitor", 1, 10)
        .expect("a type");
    let global = graph.implementations("Visitor", 1, 10).expect("a type");
    let qualified = graph
        .implementations("sq::cm::Task", 1, 10)
        .expect("a type");
    let namesake = graph
        .implementations("nv::cm::Task", 1, 10)
        .expect("a type");

    assert_eq!(
        found(&enclosing),
        [("lint/collector.h:sq::lint::Collector".to_owned(), 1)]
    );
    assert_eq!(found(&unrelated), []);
    assert_eq!(found(&global), [("lint/collector.h:Walker".to_owned(), 1)]);
    assert_eq!(
        found(&qualified),
        [("lint/collector.h:sq::lint::Runner".to_owned(), 1)]
    );
    assert_eq!(found(&namesake), []);
}

fn traits_beside_namesake_structs() -> Graph {
    let mut alias = ty("true_type", "eastl::true_type", 3, &[]);
    alias.kind = SymbolKind::TypeAlias;
    let doctest = |path: &str| {
        file(
            path,
            vec![
                ty("true_type", "doctest::detail::true_type", 3, &[]),
                ty("is_rvalue", "doctest::detail::is_rvalue", 4, &["true_type"]),
            ],
        )
    };
    graph(
        cpp(),
        &[
            file(
                "eastl/include/EASTL/type_traits.h",
                vec![
                    ty("integral_constant", "eastl::integral_constant", 2, &[]),
                    alias,
                    ty("is_void", "eastl::is_void", 4, &["true_type"]),
                    ty("is_const", "eastl::is_const", 5, &["eastl::true_type"]),
                    ty(
                        "bool_constant",
                        "eastl::bool_constant",
                        6,
                        &["integral_constant"],
                    ),
                ],
            ),
            including(
                file(
                    "game/tag.h",
                    vec![ty("Tag", "Tag", 3, &["eastl::true_type"])],
                ),
                &["eastl/include/EASTL/type_traits.h"],
            ),
            doctest("libs/a/doctest/doctest.h"),
            doctest("libs/b/doctest/doctest.h"),
        ],
    )
}

#[test]
fn a_parent_names_the_alias_its_scopes_reach_and_not_the_aliased_type() {
    let graph = traits_beside_namesake_structs();

    let aliased = graph
        .implementations("eastl::true_type", 1, 10)
        .expect("an alias");
    let aliasing = graph
        .implementations("eastl::integral_constant", 3, 10)
        .expect("a struct");
    let selected = graph.implementations("true_type", 1, 10).expect("a type");

    assert_eq!(
        found(&aliased),
        [
            (
                "eastl/include/EASTL/type_traits.h:eastl::is_void".to_owned(),
                1
            ),
            (
                "eastl/include/EASTL/type_traits.h:eastl::is_const".to_owned(),
                1
            ),
            ("game/tag.h:Tag".to_owned(), 1),
        ]
    );
    assert_eq!(
        found(&aliasing),
        [(
            "eastl/include/EASTL/type_traits.h:eastl::bool_constant".to_owned(),
            1
        )]
    );
    assert_eq!(
        (selected.root.qualified_name, selected.passed_over),
        ("eastl::true_type", 2)
    );
}

#[test]
fn a_struct_that_namesakes_an_alias_keeps_only_its_own_copys_implementors() {
    let graph = traits_beside_namesake_structs();

    let copy = |prefix: &str| {
        let copy = graph
            .implementations(Selector::new("true_type", Some(prefix)), 1, 10)
            .expect("a struct of the copy");
        found(&copy)
    };

    assert_eq!(
        copy("libs/a"),
        [(
            "libs/a/doctest/doctest.h:doctest::detail::is_rvalue".to_owned(),
            1
        )]
    );
    assert_eq!(
        copy("libs/b"),
        [(
            "libs/b/doctest/doctest.h:doctest::detail::is_rvalue".to_owned(),
            1
        )]
    );
}

#[test]
fn a_package_parent_names_a_type_of_its_own_directory_or_of_the_directory_it_imports() {
    let mut conventions = Conventions::default();
    conventions.directory_packages = true;
    let mut user = file(
        "app/user.go",
        vec![
            ty("Local", "app.Local", 1, &["Reader"]),
            ty("Imported", "app.Imported", 9, &["io.Reader"]),
        ],
    );
    user.bindings.push(ImportBinding::new(
        None,
        Some("io".to_owned()),
        "io".to_owned(),
    ));
    let graph = graph(
        conventions,
        &[
            file("app/reader.go", vec![ty("Reader", "app.Reader", 1, &[])]),
            file("io/reader.go", vec![ty("Reader", "io.Reader", 1, &[])]),
            user,
        ],
    );

    let own = graph.implementations("app.Reader", 1, 10).expect("a type");
    let imported = graph.implementations("io.Reader", 1, 10).expect("a type");

    assert_eq!(found(&own), [("app/user.go:app.Local".to_owned(), 1)]);
    assert_eq!(
        found(&imported),
        [("app/user.go:app.Imported".to_owned(), 1)]
    );
}

#[test]
fn an_owner_chain_parent_is_looked_up_from_the_scope_around_the_type_that_names_it() {
    let mut conventions = Conventions::default();
    conventions.owner_chain_separator = Some("::");
    let graph = graph(
        conventions,
        &[
            file("base.rb", vec![ty("Base", "Base", 1, &[])]),
            file("geo/base.rb", vec![ty("Base", "Geo::Base", 1, &[])]),
            file(
                "geo/shape.rb",
                vec![ty("Shape", "Geo::Shape", 1, &["Base"])],
            ),
        ],
    );

    let nested = graph.implementations("Geo::Base", 1, 10).expect("a type");
    let top = graph.implementations("Base", 1, 10).expect("a type");

    assert_eq!(found(&nested), [("geo/shape.rb:Geo::Shape".to_owned(), 1)]);
    assert_eq!(top.root.qualified_name, "Base");
    assert_eq!(found(&top), []);
}

#[test]
fn an_owner_chain_parent_its_lookup_does_not_reach_names_no_type_of_its_last_segment() {
    let mut conventions = Conventions::default();
    conventions.owner_chain_separator = Some(".");
    let graph = graph(
        conventions,
        &[
            file("other/base.py", vec![ty("Base", "other.Base", 1, &[])]),
            file("pkg/m.py", vec![ty("Base", "pkg.m.Base", 1, &[])]),
            file(
                "app/child.py",
                vec![
                    ty("Bare", "app.Bare", 1, &["Base"]),
                    ty("Spelled", "app.Spelled", 9, &["m.Base"]),
                ],
            ),
        ],
    );

    let other = graph.implementations("other.Base", 1, 10).expect("a type");
    let spelled = graph.implementations("pkg.m.Base", 1, 10).expect("a type");

    assert_eq!(found(&other), []);
    assert_eq!(
        found(&spelled),
        [("app/child.py:app.Spelled".to_owned(), 1)]
    );
}

#[test]
fn an_imported_parent_names_a_type_of_its_name_only_where_its_file_declares_or_imports_it() {
    let mut conventions = Conventions::default();
    conventions.owner_chain_separator = Some(".");
    conventions.value_uses = ValueUses::Imported;
    let graph = graph(
        conventions,
        &[
            file(
                "audit/filters.ts",
                vec![
                    ty("MatchValue", "MatchValue", 1, &[]),
                    ty("RepoMatchValue", "RepoMatchValue", 9, &["MatchValue"]),
                ],
            ),
            file(
                "logs/item.tsx",
                vec![ty("MatchValue", "MatchValue", 1, &[])],
            ),
            including(file("logs/index.ts", Vec::new()), &["logs/item.tsx"]),
            including(
                file(
                    "logs/list.tsx",
                    vec![ty("LogMatch", "LogMatch", 1, &["MatchValue"])],
                ),
                &["logs/index.ts"],
            ),
            file(
                "misc/loose.ts",
                vec![ty("Loose", "Loose", 1, &["MatchValue"])],
            ),
        ],
    );
    let implementors = |path| {
        let selector = Selector::new("MatchValue", Some(path));
        found(&graph.implementations(selector, 1, 10).expect("a type"))
    };

    assert_eq!(
        implementors("audit/filters.ts"),
        [("audit/filters.ts:RepoMatchValue".to_owned(), 1)]
    );
    assert_eq!(
        implementors("logs/item.tsx"),
        [("logs/list.tsx:LogMatch".to_owned(), 1)]
    );
}

#[test]
fn a_class_registered_with_a_type_is_its_implementor_unless_the_type_declares_its_own_register() {
    let mut conventions = Conventions::default();
    conventions.owner_chain_separator = Some(".");
    let mut register = Symbol::new("register", SymbolKind::Method, 18, 19);
    "abcs.Registry.register".clone_into(&mut register.qualified_name);
    register.owner = Some("Registry".to_owned());
    let mut abcs = file(
        "abcs.py",
        vec![
            ty("Sized", "abcs.Sized", 1, &[]),
            ty("Collection", "abcs.Collection", 9, &["Sized"]),
            ty("Registry", "abcs.Registry", 17, &[]),
            register,
            ty("Listed", "abcs.Listed", 25, &[]),
            ty("Sub", "abcs.Sub", 31, &["Listed"]),
            ty("Derived", "abcs.Derived", 37, &["Registry"]),
            Symbol::new("setup", SymbolKind::Function, 46, 53),
            ty("Local", "abcs.setup.Local", 47, &[]),
            ty("Local", "abcs.Local", 60, &[]),
        ],
    );
    abcs.local_symbols = vec![SymbolId(8)];
    let registration = |registered: &str, with: &str, line| {
        Registration::new(FILE_SCOPE, registered.to_owned(), with.to_owned(), line)
    };
    abcs.registrations = vec![
        registration("Listed", "Sized", 40),
        registration("tuple", "Sized", 41),
        registration("Listed", "Registry", 42),
        registration("tuple", "Registry", 43),
        registration("Raw", "Sized", 44),
        registration("Listed", "Derived", 45),
        Registration::new(SymbolId(7), "Local".to_owned(), "Sized".to_owned(), 52),
    ];
    abcs.bindings = vec![ImportBinding::new(
        Some("Raw".to_owned()),
        None,
        "_io".to_owned(),
    )];
    let pyio = file("pyio.py", vec![ty("Raw", "pyio.Raw", 1, &[])]);
    let graph = graph(conventions, &[abcs, pyio]);

    let sized = graph.implementations("Sized", 2, 10).expect("a type");
    let registry = graph.implementations("Registry", 2, 10).expect("a type");
    let derived = graph.implementations("Derived", 2, 10).expect("a type");

    assert_eq!(
        found(&sized),
        [
            ("abcs.py:abcs.Collection".to_owned(), 1),
            ("abcs.py:abcs.Listed".to_owned(), 1),
            ("abcs.py:abcs.setup.Local".to_owned(), 1),
            ("abcs.py:abcs.Sub".to_owned(), 2),
        ]
    );
    assert_eq!(sized.total, 4);
    let registered: Vec<bool> = (sized.found.iter())
        .map(|implementor| implementor.by_registration)
        .collect();
    assert_eq!(registered, [false, true, true, false]);
    let outside: Vec<String> = (sized.outside_registrations.iter())
        .map(|registration| format!("{}:{}", registration.file, registration.line))
        .collect();
    assert_eq!(outside, ["abcs.py:41", "abcs.py:44"]);
    assert_eq!(found(&registry), [("abcs.py:abcs.Derived".to_owned(), 1)]);
    assert_eq!(registry.outside_registrations, []);
    assert_eq!(found(&derived), []);
    assert_eq!(derived.outside_registrations, []);
}

#[test]
fn a_bare_registered_name_reads_the_class_body_s_own_class_then_the_file_s_outermost_one() {
    let mut conventions = Conventions::default();
    conventions.owner_chain_separator = Some(".");
    let mut abcs = file(
        "abcs.py",
        vec![
            ty("Base", "abcs.Base", 1, &[]),
            ty("Outer", "abcs.Outer", 3, &[]),
            ty("Impl", "abcs.Outer.Impl", 4, &[]),
            ty("Impl", "abcs.Impl", 12, &[]),
        ],
    );
    abcs.registrations = vec![
        Registration::new(SymbolId(1), "Impl".to_owned(), "Base".to_owned(), 6),
        Registration::new(FILE_SCOPE, "Impl".to_owned(), "Base".to_owned(), 20),
    ];
    let graph = graph(conventions, &[abcs]);

    let base = graph
        .implementations(Selector::new("abcs.Base", None), 1, 10)
        .expect("a type");

    assert_eq!(
        found(&base),
        [
            ("abcs.py:abcs.Outer.Impl".to_owned(), 1),
            ("abcs.py:abcs.Impl".to_owned(), 1),
        ]
    );
    assert_eq!(base.total, 2);
}

#[test]
fn a_qualified_name_registered_in_a_function_reads_the_class_local_to_it() {
    let mut conventions = Conventions::default();
    conventions.owner_chain_separator = Some(".");
    let mut abcs = file(
        "abcs.py",
        vec![
            ty("Base", "abcs.Base", 1, &[]),
            Symbol::new("setup", SymbolKind::Function, 3, 9),
            ty("Outer", "abcs.setup.Outer", 4, &[]),
            ty("Inner", "abcs.setup.Outer.Inner", 5, &[]),
        ],
    );
    abcs.local_symbols = vec![SymbolId(2), SymbolId(3)];
    abcs.registrations = vec![Registration::new(
        SymbolId(1),
        "Outer.Inner".to_owned(),
        "Base".to_owned(),
        8,
    )];
    let graph = graph(conventions, &[abcs]);

    let base = graph.implementations("Base", 1, 10).expect("a type");

    assert_eq!(
        found(&base),
        [("abcs.py:abcs.setup.Outer.Inner".to_owned(), 1)]
    );
    assert_eq!(base.outside_registrations, []);
}

#[test]
fn a_file_scope_registration_reads_a_nested_class_only_by_its_qualified_name() {
    let mut conventions = Conventions::default();
    conventions.owner_chain_separator = Some(".");
    let mut abcs = file(
        "abcs.py",
        vec![
            ty("Base", "abcs.Base", 1, &[]),
            ty("Outer", "abcs.Outer", 3, &[]),
            ty("Nested", "abcs.Outer.Nested", 4, &[]),
            ty("Other", "abcs.Outer.Other", 6, &[]),
        ],
    );
    abcs.bindings = vec![ImportBinding::new(
        Some("Nested".to_owned()),
        None,
        "elsewhere".to_owned(),
    )];
    abcs.registrations = vec![
        Registration::new(FILE_SCOPE, "Nested".to_owned(), "Base".to_owned(), 12),
        Registration::new(FILE_SCOPE, "Other".to_owned(), "Base".to_owned(), 13),
        Registration::new(FILE_SCOPE, "Outer.Other".to_owned(), "Base".to_owned(), 14),
    ];
    let graph = graph(conventions, &[abcs]);

    let base = graph
        .implementations(Selector::new("abcs.Base", None), 1, 10)
        .expect("a type");

    assert_eq!(found(&base), [("abcs.py:abcs.Outer.Other".to_owned(), 1)]);
    let outside: Vec<String> = (base.outside_registrations.iter())
        .map(|registration| format!("{}:{}", registration.file, registration.line))
        .collect();
    assert_eq!(outside, ["abcs.py:12", "abcs.py:13"]);
}

#[test]
fn a_register_of_a_nested_namesake_counts_for_no_outer_class_and_a_name_several_files_hold_is_noted()
 {
    let mut conventions = Conventions::default();
    conventions.owner_chain_separator = Some(".");
    let mut nested_register = Symbol::new("register", SymbolKind::Method, 3, 4);
    "abcs.Box.Box.register".clone_into(&mut nested_register.qualified_name);
    nested_register.owner = Some("Box.Box".to_owned());
    let mut abcs = file(
        "abcs.py",
        vec![
            ty("Box", "abcs.Box", 1, &[]),
            ty("Box", "abcs.Box.Box", 2, &[]),
            nested_register,
            ty("Listed", "abcs.Listed", 10, &[]),
        ],
    );
    abcs.registrations = ["Listed", "Twin"]
        .into_iter()
        .zip(20..)
        .map(|(registered, line)| {
            Registration::new(
                FILE_SCOPE,
                registered.to_owned(),
                "abcs.Box".to_owned(),
                line,
            )
        })
        .collect();
    let twin = |path| file(path, vec![ty("Twin", "Twin", 1, &[])]);
    let graph = graph(conventions, &[abcs, twin("a.py"), twin("b.py")]);

    let outer = graph
        .implementations(Selector::new("abcs.Box", None), 1, 10)
        .expect("a type");

    assert_eq!(outer.root.qualified_name, "abcs.Box");
    assert_eq!(found(&outer), [("abcs.py:abcs.Listed".to_owned(), 1)]);
    let outside: Vec<String> = (outer.outside_registrations.iter())
        .map(|registration| format!("{}:{}", registration.file, registration.line))
        .collect();
    assert_eq!(outside, ["abcs.py:21"]);
}

#[test]
fn only_a_type_that_records_a_parent_is_an_implementor() {
    let mut function = Symbol::new("run", SymbolKind::Function, 9, 12);
    function.parents.push("Base".to_owned());
    let graph = graph(
        cpp(),
        &[file(
            "a.h",
            vec![
                ty("Base", "Base", 1, &[]),
                ty("Derived", "Derived", 3, &["Base"]),
                function,
            ],
        )],
    );

    let implementations = graph.implementations("Base", 1, 10).expect("a type");

    assert_eq!(found(&implementations), [("a.h:Derived".to_owned(), 1)]);
}

#[test]
fn a_name_several_types_share_selects_the_most_implemented_and_counts_the_rest() {
    let graph = graph(
        cpp(),
        &[
            file("a.h", vec![ty("Node", "a::Node", 1, &[])]),
            file("b.h", vec![ty("Node", "b::Node", 1, &[])]),
            file(
                "c.h",
                vec![
                    ty("Leaf", "Leaf", 1, &["b::Node"]),
                    ty("Branch", "Branch", 9, &["b::Node"]),
                ],
            ),
        ],
    );

    let selected = graph.implementations("Node", 1, 10).expect("a type");
    let passed_over = graph
        .implementations(Selector::new("Node", Some("a.h")), 1, 10)
        .expect("a type in a.h");

    assert_eq!(selected.root.qualified_name, "b::Node");
    assert_eq!(selected.passed_over, 1);
    assert_eq!(
        selected
            .candidates
            .iter()
            .map(|candidate| (candidate.symbol.qualified_name, candidate.count))
            .collect::<Vec<_>>(),
        [("a::Node", 0)]
    );
    assert_eq!(selected.total, 2);
    assert_eq!(
        (passed_over.root.qualified_name, passed_over.total),
        ("a::Node", 0)
    );
}

#[test]
fn a_name_several_types_end_with_selects_alike_in_every_query() {
    let graph = graph(
        cpp(),
        &[
            file("a.h", vec![ty("Node", "a::ns::Node", 1, &[])]),
            file("b.h", vec![ty("Node", "b::ns::Node", 1, &[])]),
            file("c.h", vec![ty("Leaf", "Leaf", 1, &["b::ns::Node"])]),
        ],
    );
    let narrowed = Selector::new("ns::Node", Some("b.h"));

    assert!(graph.callers("ns::Node", Limits::new(1)).is_none());
    assert!(graph.implementations("ns::Node", 1, 10).is_none());
    assert_eq!(
        graph
            .callers(narrowed, Limits::new(1))
            .expect("one Node is in b.h")
            .root
            .qualified_name,
        "b::ns::Node",
    );
    assert_eq!(
        graph
            .implementations(narrowed, 1, 10)
            .expect("one Node is in b.h")
            .root
            .qualified_name,
        "b::ns::Node",
    );
}

#[test]
fn the_types_a_name_passes_over_are_listed_the_most_implemented_first() {
    let graph = graph(
        cpp(),
        &[
            file("a.h", vec![ty("Node", "a::Node", 1, &[])]),
            file("b.h", vec![ty("Node", "b::Node", 1, &[])]),
            file("c.h", vec![ty("Node", "c::Node", 1, &[])]),
            file("d.h", vec![ty("Node", "d::Node", 1, &[])]),
            file(
                "e.h",
                vec![
                    ty("Leaf", "Leaf", 1, &["c::Node"]),
                    ty("Branch", "Branch", 5, &["c::Node"]),
                    ty("Root", "Root", 9, &["c::Node"]),
                    ty("Stem", "Stem", 13, &["b::Node"]),
                    ty("Twig", "Twig", 17, &["d::Node"]),
                    ty("Bud", "Bud", 21, &["d::Node"]),
                ],
            ),
        ],
    );

    let selected = graph.implementations("Node", 1, 10).expect("a type");
    let listed: Vec<(&str, usize)> = selected
        .candidates
        .iter()
        .map(|candidate| (candidate.symbol.qualified_name, candidate.count))
        .collect();

    assert_eq!(
        (selected.root.qualified_name, selected.passed_over),
        ("c::Node", 3)
    );
    assert_eq!(listed, [("d::Node", 2), ("b::Node", 1), ("a::Node", 0)]);
}

#[test]
fn the_types_a_name_passes_over_are_listed_up_to_the_candidate_limit() {
    let types: Vec<Extraction> = (0..7)
        .map(|copy| {
            file(
                &format!("n{copy}.h"),
                vec![ty("Node", &format!("n{copy}::Node"), 1, &[])],
            )
        })
        .collect();
    let graph = graph(cpp(), &types);
    let every = Selector::from("Node");

    let whole = graph.implementations(every, 1, 10).expect("a type");
    let cut = graph
        .implementations(every.with_candidate_limit(5), 1, 10)
        .expect("a type");

    assert_eq!((whole.candidates.len(), whole.passed_over), (6, 6));
    assert_eq!((cut.candidates.len(), cut.passed_over), (5, 6));
}

#[test]
fn a_line_selects_one_of_several_types_of_a_name_in_one_file() {
    let graph = graph(
        cpp(),
        &[file(
            "box.h",
            vec![
                ty("Box", "Box", 1, &[]),
                ty("Box", "Box", 9, &[]),
                ty("Crate", "Crate", 17, &["Box"]),
            ],
        )],
    );
    let on = |line| Selector::new("Box", Some("box.h")).with_line(line);

    let by_file = graph.implementations(on(None), 1, 10).expect("a type");
    let by_line = graph.implementations(on(Some(9)), 1, 10).expect("a type");

    assert_eq!((by_file.root.line, by_file.passed_over), (1, 1));
    assert_eq!((by_line.root.line, by_line.passed_over), (9, 0));
    assert!(graph.implementations(on(Some(17)), 1, 10).is_none());
}

#[test]
fn types_named_as_a_parent_equally_often_select_the_first_in_path_order() {
    let graph = graph(
        cpp(),
        &[
            file("a.h", vec![ty("Node", "a::Node", 1, &[])]),
            file("b.h", vec![ty("Node", "b::Node", 1, &[])]),
            file(
                "c.h",
                vec![
                    ty("Leaf", "Leaf", 1, &["a::Node"]),
                    ty("Branch", "Branch", 9, &["b::Node"]),
                ],
            ),
        ],
    );

    let selected = graph.implementations("Node", 1, 10).expect("a type");

    assert_eq!(selected.root.file, "a.h");
    assert_eq!(found(&selected), [("c.h:Leaf".to_owned(), 1)]);
}

#[test]
fn copies_of_one_qualified_name_are_counted_by_the_parents_each_copy_is_nearest_for() {
    let graph = graph(
        cpp(),
        &[
            file("a/node.h", vec![ty("Node", "ns::Node", 1, &[])]),
            file("b/node.h", vec![ty("Node", "ns::Node", 1, &[])]),
            file("c/node.h", vec![ty("Node", "ns::Node", 1, &[])]),
            file("global.h", vec![ty("Node", "Node", 1, &[])]),
            including(
                file(
                    "d/leaf.h",
                    vec![
                        ty("Leaf", "ns::Leaf", 1, &["Node"]),
                        ty("Twig", "ns::Twig", 9, &["Node"]),
                    ],
                ),
                &["b/node.h"],
            ),
            file("e/root.h", vec![ty("Root", "Root", 1, &["Node"])]),
        ],
    );
    let counted = |implementations: &Implementations<'_>| {
        implementations
            .candidates
            .iter()
            .map(|candidate| (candidate.symbol.file.to_owned(), candidate.count))
            .collect::<Vec<_>>()
    };

    let qualified = graph.implementations("ns::Node", 1, 10).expect("a type");
    let bare = graph.implementations("Node", 1, 10).expect("a type");

    assert_eq!(
        (qualified.root.file, qualified.passed_over),
        ("b/node.h", 2)
    );
    assert_eq!(
        found(&qualified),
        [
            ("d/leaf.h:ns::Leaf".to_owned(), 1),
            ("d/leaf.h:ns::Twig".to_owned(), 1)
        ]
    );
    assert_eq!(
        counted(&qualified),
        [("a/node.h".to_owned(), 0), ("c/node.h".to_owned(), 0)]
    );
    assert_eq!((bare.root.file, bare.passed_over), ("global.h", 3));
    assert_eq!(found(&bare), [("e/root.h:Root".to_owned(), 1)]);
    assert_eq!(
        counted(&bare),
        [
            ("b/node.h".to_owned(), 2),
            ("a/node.h".to_owned(), 0),
            ("c/node.h".to_owned(), 0)
        ]
    );
}

#[test]
fn a_type_that_names_one_parent_twice_counts_once_toward_selecting_it() {
    let graph = graph(
        cpp(),
        &[
            file("a.h", vec![ty("Node", "a::Node", 1, &[])]),
            file("b.h", vec![ty("Node", "b::Node", 1, &[])]),
            file(
                "c.h",
                vec![
                    ty("Leaf", "Leaf", 1, &["a::Node", "a::Node"]),
                    ty("Branch", "Branch", 9, &["b::Node"]),
                    ty("Twig", "Twig", 17, &["b::Node"]),
                ],
            ),
        ],
    );

    let selected = graph.implementations("Node", 1, 10).expect("a type");
    let twice = graph.implementations("a::Node", 1, 10).expect("a type");

    assert_eq!(selected.root.file, "b.h");
    assert_eq!(found(&twice), [("c.h:Leaf".to_owned(), 1)]);
}

#[test]
fn a_name_that_selects_no_type_answers_none() {
    let mut function = Symbol::new("run", SymbolKind::Function, 1, 2);
    function.parents.push("Base".to_owned());
    let graph = graph(cpp(), &[file("a.h", vec![function])]);

    assert_eq!(graph.implementations("run", 1, 10), None);
    assert_eq!(graph.implementations("absent", 1, 10), None);
}

fn outside(found: &OutsideImplementations<'_>) -> Vec<String> {
    (found.found.iter())
        .map(|definition| format!("{}:{}", definition.file, definition.qualified_name))
        .collect()
}

fn rust() -> Conventions {
    let mut conventions = Conventions::default();
    conventions.owner_chain_separator = Some("::");
    conventions
}

#[test]
fn a_parent_the_graph_holds_no_type_of_lists_the_types_whose_parents_end_with_it() {
    let mut function = Symbol::new("show", SymbolKind::Function, 30, 31);
    function.parents.push("Display".to_owned());
    let graph = graph(
        rust(),
        &[file(
            "src/show.rs",
            vec![
                ty("Bare", "Bare", 1, &["Display"]),
                ty("Module", "Module", 9, &["fmt::Display"]),
                ty("Path", "Path", 17, &["std::fmt::Display"]),
                ty("Debugged", "Debugged", 25, &["fmt::Debug"]),
                function,
            ],
        )],
    );

    let bare = graph.implementations_outside("Display", 10);
    let module = graph.implementations_outside("fmt.Display", 10);
    let path = graph.implementations_outside("std::fmt::Display", 10);
    let other_module = graph.implementations_outside("io::Display", 10);
    let limited = graph.implementations_outside("Display", 2);

    let every = ["src/show.rs:Bare", "src/show.rs:Module", "src/show.rs:Path"];
    assert_eq!(outside(&bare), every);
    assert_eq!(outside(&module), every[1..]);
    assert_eq!(outside(&path), every[2..]);
    assert_eq!(outside(&other_module), [] as [&str; 0]);
    assert_eq!(outside(&limited), every[..2]);
    assert_eq!(limited.total, 3);
    assert_eq!(bare.namesakes, 0);
    assert_eq!(graph.implementations("Display", 1, 10), None);
}

#[test]
fn a_parent_that_names_a_type_the_graph_holds_is_not_outside_it() {
    let graph = graph(
        rust(),
        &[
            file(
                "src/error.rs",
                vec![
                    ty("Error", "Error", 1, &[]),
                    ty("Own", "Own", 9, &["Error"]),
                    ty("Std", "Std", 17, &["std::error::Error"]),
                ],
            ),
            file(
                "src/own.rs",
                vec![ty("Error", "own::Error", 1, &["std::error::Error"])],
            ),
        ],
    );

    let bare = graph.implementations_outside("Error", 10);
    let path = graph.implementations_outside("std::error::Error", 10);

    let outside_only = ["src/error.rs:Std", "src/own.rs:own::Error"];
    assert_eq!(outside(&bare), outside_only);
    assert_eq!(outside(&path), outside_only);
    assert_eq!(bare.namesakes, 1);
    assert_eq!(graph.implementations_outside("Shape", 10).total, 0);
    assert_eq!(hierarchy().implementations_outside("Shape", 10).total, 0);
}

#[test]
fn a_type_whose_parent_shares_its_name_names_no_type_of_itself() {
    let graph = graph(
        cpp(),
        &[file("app/foo.h", vec![ty("Foo", "app::Foo", 1, &["Foo"])])],
    );

    assert_eq!(
        outside(&graph.implementations_outside("Foo", 10)),
        ["app/foo.h:app::Foo"]
    );
}

#[test]
fn a_parent_that_names_a_defined_type_of_its_package_is_not_outside_the_graph() {
    let mut conventions = Conventions::default();
    conventions.directory_packages = true;
    let mut header = Symbol::new("header", SymbolKind::DefinedType, 1, 1);
    "app.header".clone_into(&mut header.qualified_name);
    let graph = graph(
        conventions,
        &[
            file("app/header.go", vec![header]),
            file(
                "app/files.go",
                vec![
                    ty("Files", "app.Files", 1, &["header"]),
                    ty("Locked", "app.Locked", 9, &["sync.Mutex"]),
                ],
            ),
        ],
    );

    assert_eq!(graph.implementations_outside("header", 10).total, 0);
    assert_eq!(
        outside(&graph.implementations_outside("sync.Mutex", 10)),
        ["app/files.go:app.Locked"]
    );
}

#[test]
fn a_replaced_or_removed_file_stops_naming_its_parents() {
    let mut graph = hierarchy();

    graph.insert(&file("square.h", vec![ty("Square", "Square", 1, &[])]));
    graph.remove("circle.h");
    let implementations = graph.implementations("Shape", 1, 10).expect("a type");

    assert_eq!(found(&implementations), []);
    assert_eq!(implementations.total, 0);
}
