//! What a call's count of arguments binds, in each path a call's candidates come by.

use std::sync::Arc;

use kartta_graph::confidence::{
    FIRST_PARTY, INCLUDE, PARENT_DIR, RECEIVER, SAME_DIR, SAME_FILE, UNIQUE,
};
use kartta_graph::{Graph, Limits};
use kartta_lang::arguments::Conversion;
use kartta_lang::{
    ArgumentConversions, CallRef, CallsApart, Conventions, Extraction, IsBelow, LibraryType,
    LibraryTypes, Overloads, Receivers, Symbol, SymbolKind, Twins,
};

use crate::{call, file, function, graph, graph_of, including, member_call};

const fn taking(mut symbol: Symbol, most_arguments: u8) -> Symbol {
    symbol.most_arguments = most_arguments;
    symbol
}

const fn requiring(mut symbol: Symbol, fewest_arguments: u8) -> Symbol {
    symbol.fewest_arguments = fewest_arguments;
    symbol
}

const fn passing(mut call: CallRef, arguments: u8) -> CallRef {
    call.arguments = arguments;
    call
}

fn method(owner: &str, name: &str, line: u32) -> Symbol {
    let mut symbol = Symbol::new(name, SymbolKind::Method, line, line + 1);
    symbol.qualified_name = format!("{owner}.{name}");
    symbol.owner = Some(owner.to_owned());
    symbol
}

fn calling(path: &str, caller: &str, calls: Vec<CallRef>) -> Extraction {
    let mut extraction = file(path, vec![function(caller, 1)]);
    extraction.calls = calls;
    extraction
}

fn callees(graph: &Graph, name: &str) -> Vec<String> {
    graph
        .callees(name, Limits::new(1))
        .expect("the name selects a symbol")
        .reached
        .iter()
        .map(|reached| format!("{}:{}", reached.symbol.file, reached.symbol.line))
        .collect()
}

#[test]
fn overloads_a_call_s_count_leaves_tied_bind_below_certain_and_one_it_picks_binds_where_the_language_says()
 {
    let mut extraction = file(
        "C.cs",
        vec![
            taking(requiring(method("C", "f", 1), 1), 1),
            taking(requiring(method("C", "f", 3), 1), 1),
            taking(requiring(method("C", "g", 5), 1), 1),
            taking(requiring(method("C", "g", 7), 2), 2),
            method("C", "none", 9),
            taking(requiring(method("C", "none", 11), 1), 1),
            method("C", "by_type", 13),
            method("C", "by_count", 15),
            method("C", "by_none", 17),
            taking(requiring(method("C", "pick", 19), 1), 1),
            method("C", "pick", 21),
            method("C", "by_pick", 23),
            requiring(taking(method("C", "several", 25), 1), 1),
            taking(method("C", "several", 27), 1),
            taking(method("C", "several", 29), 1),
            method("C", "by_several", 31),
            requiring(taking(method("D", "g", 33), 2), 2),
        ],
    );
    extraction.calls = vec![
        passing(call(6, "f", 13), 1),
        passing(call(7, "g", 15), 2),
        passing(call(8, "none", 17), 0),
        passing(call(11, "pick", 23), 0),
        passing(call(15, "several", 31), 0),
    ];
    let mut overloads = Conventions::default();
    overloads.twins = Twins::Overloads;

    let overloaded = graph_of(overloads, std::slice::from_ref(&extraction));
    let first = graph_of(Conventions::default(), &[extraction]);

    assert_eq!(callees(&overloaded, "C.by_type"), ["C.cs:1"]);
    assert_eq!(confidences(&overloaded, "C.by_type"), [INCLUDE]);
    assert_eq!(callees(&overloaded, "C.by_count"), ["C.cs:7"]);
    assert_eq!(confidences(&overloaded, "C.by_count"), [SAME_FILE]);
    assert_eq!(callees(&overloaded, "C.by_none"), ["C.cs:9"]);
    assert_eq!(confidences(&overloaded, "C.by_none"), [SAME_FILE]);
    assert_eq!(callees(&overloaded, "C.by_pick"), ["C.cs:21"]);
    assert_eq!(confidences(&overloaded, "C.by_pick"), [SAME_FILE]);
    assert_eq!(callees(&first, "C.by_pick"), ["C.cs:19"]);
    assert_eq!(callees(&overloaded, "C.by_several"), ["C.cs:27"]);
    assert_eq!(confidences(&overloaded, "C.by_several"), [INCLUDE]);
    assert_eq!(confidences(&first, "C.by_type"), [SAME_FILE]);
}

fn typed(mut call: CallRef, arguments: u8, types: Option<String>) -> CallRef {
    call.arguments = arguments;
    call.argument_types = types;
    call
}

const TOP: &[LibraryType] = &[LibraryType::new("Top", &[], &[], &[])];

fn converts(argument: &str, parameter: &str, is_below: &IsBelow<'_>) -> Conversion {
    if argument == parameter {
        return Conversion::Identity;
    }
    match is_below(argument, parameter) {
        Some(true) => Conversion::Implicit,
        Some(false) => Conversion::None,
        None => Conversion::Unknown,
    }
}

#[test]
fn a_call_binds_the_overload_that_its_arguments_types_select_and_the_first_where_they_leave_several()
 {
    let overload = |line, types: &str| {
        let mut symbol = method("C", "f", line);
        symbol.parameter_types = Some(types.to_owned());
        symbol
    };
    let mut derived = Symbol::new("Derived", SymbolKind::Class, 2, 2);
    derived.parents = vec!["Base".to_owned()];
    let mut extraction = file(
        "C.cs",
        vec![
            Symbol::new("Base", SymbolKind::Class, 1, 1),
            derived,
            overload(3, "Other"),
            overload(5, "Base"),
            overload(7, "Top"),
            method("C", "by_derived", 9),
            method("C", "by_base", 11),
            method("C", "by_top", 13),
            method("C", "by_none", 15),
            method("C", "by_unknown", 17),
            method("C", "by_an_outsider", 19),
            Symbol::new("Other", SymbolKind::Class, 21, 21),
        ],
    );
    let types = |text: &str| Some(text.to_owned());
    extraction.calls = vec![
        typed(call(5, "f", 9), 1, types("Derived")),
        typed(call(6, "f", 11), 1, types("Base")),
        typed(call(7, "f", 13), 1, types("Top")),
        typed(call(8, "f", 15), 1, None),
        typed(call(9, "f", 17), 1, types("?")),
        typed(call(10, "f", 19), 1, types("Outside")),
    ];
    let mut conventions = Conventions::default();
    conventions.twins = Twins::Overloads;
    conventions.library_types = Some(LibraryTypes::new("Top", TOP));
    conventions.argument_conversions = Some(ArgumentConversions::new(
        converts,
        |_| None,
        |_, _, _| None,
        |_, _| false,
    ));

    let graph = graph_of(conventions, &[extraction]);

    for (caller, line, confidence) in [
        ("by_derived", 5, SAME_FILE),
        ("by_base", 5, SAME_FILE),
        ("by_top", 7, SAME_FILE),
        ("by_none", 3, INCLUDE),
        ("by_unknown", 3, INCLUDE),
        ("by_an_outsider", 3, INCLUDE),
    ] {
        let caller = format!("C.{caller}");
        assert_eq!(
            callees(&graph, &caller),
            [format!("C.cs:{line}")],
            "{caller}"
        );
        assert_eq!(confidences(&graph, &caller), [confidence], "{caller}");
    }
}

fn unresolved(graph: &Graph, name: &str) -> usize {
    graph
        .callees(name, Limits::new(1))
        .expect("the name selects a symbol")
        .unresolved
}

#[test]
fn a_call_binds_no_definition_that_takes_fewer_than_it_passes_and_counts_as_unresolved() {
    let mut extraction = file(
        "a.das",
        vec![
            taking(function("two", 1), 2),
            function("over", 3),
            function("fits", 5),
        ],
    );
    extraction.calls = vec![passing(call(1, "two", 4), 3), passing(call(2, "two", 6), 2)];

    let graph = graph(&[extraction]);

    assert_eq!(callees(&graph, "over"), Vec::<String>::new());
    assert_eq!(unresolved(&graph, "over"), 1);
    assert_eq!(callees(&graph, "fits"), ["a.das:1"]);
}

#[test]
fn a_call_binds_no_definition_that_requires_more_than_it_passes_and_counts_as_unresolved() {
    let mut extraction = file(
        "a.das",
        vec![
            requiring(function("three", 1), 3),
            function("short", 3),
            function("fits", 5),
        ],
    );
    extraction.calls = vec![
        passing(call(1, "three", 4), 2),
        passing(call(2, "three", 6), 3),
    ];

    let graph = graph(&[extraction]);

    assert_eq!(callees(&graph, "short"), Vec::<String>::new());
    assert_eq!(unresolved(&graph, "short"), 1);
    assert_eq!(callees(&graph, "fits"), ["a.das:1"]);
}

#[test]
fn a_call_that_counts_nothing_is_short_of_no_definition() {
    let definitions = file("a.das", vec![requiring(function("three", 1), 3)]);
    let caller = calling("b.das", "run", vec![call(0, "three", 2)]);

    assert_eq!(callees(&graph(&[definitions, caller]), "run"), ["a.das:1"]);
}

#[test]
fn the_object_of_a_member_call_fills_no_required_parameter_of_a_method() {
    let definitions = file("a.das", vec![requiring(method("Widget", "resize", 1), 1)]);
    let short = calling(
        "b.das",
        "short",
        vec![passing(member_call("Widget", "resize", 2), 1)],
    );
    let fits = calling(
        "c.das",
        "fits",
        vec![passing(member_call("Widget", "resize", 2), 2)],
    );

    let graph = graph(&[definitions, short, fits]);

    assert_eq!(callees(&graph, "short"), Vec::<String>::new());
    assert_eq!(callees(&graph, "fits"), ["a.das:1"]);
}

#[test]
fn a_definition_a_call_passes_too_few_as_near_as_the_one_it_fits_leaves_no_guess() {
    for (path, also) in [
        ("x/p/two.das", "x/p/three.das"),
        ("x/q/two.das", "x/r/three.das"),
    ] {
        let fits = file(path, vec![requiring(function("cvt", 1), 2)]);
        let more = file(also, vec![requiring(function("cvt", 1), 3)]);
        let caller = calling("x/p/a.das", "run", vec![passing(call(0, "cvt", 2), 2)]);

        assert_eq!(
            callees(&graph(&[fits, more, caller]), "run"),
            Vec::<String>::new()
        );
    }
}

#[test]
fn a_definition_of_another_form_as_near_leaves_the_nearest_its_tier() {
    let fits = file("x/p/two.das", vec![requiring(function("cvt", 1), 2)]);
    let macro_of_the_name = file(
        "x/p/three.das",
        vec![requiring(Symbol::new("cvt", SymbolKind::Macro, 1, 2), 3)],
    );
    let caller = calling("x/p/a.das", "run", vec![passing(call(0, "cvt", 2), 2)]);
    let mut conventions = Conventions::default();
    conventions.calls_apart = CallsApart::Marked;

    assert_eq!(
        confidences(
            &graph_of(conventions, &[fits, macro_of_the_name, caller]),
            "run"
        ),
        [SAME_DIR]
    );
}

#[test]
fn a_definition_a_call_passes_too_few_farther_off_leaves_the_nearest_its_tier() {
    let fits = file("x/p/two.das", vec![requiring(function("cvt", 1), 2)]);
    let more = file("z/r/three.das", vec![requiring(function("cvt", 1), 3)]);
    let caller = calling("x/p/a.das", "run", vec![passing(call(0, "cvt", 2), 2)]);

    assert_eq!(
        confidences(&graph(&[fits, more, caller]), "run"),
        [SAME_DIR]
    );
}

#[test]
fn a_side_that_counts_nothing_turns_nothing_away() {
    let definitions = file(
        "a.das",
        vec![taking(function("none", 1), 0), function("any", 3)],
    );
    let caller = calling(
        "b.das",
        "run",
        vec![call(0, "none", 2), passing(call(0, "any", 3), u8::MAX)],
    );

    assert_eq!(
        callees(&graph(&[definitions, caller]), "run"),
        ["a.das:1", "a.das:3"]
    );
}

#[test]
fn a_method_takes_the_object_of_a_member_call_beside_its_parameters() {
    let definitions = file("a.das", vec![taking(method("Widget", "resize", 1), 1)]);
    let fits = calling(
        "b.das",
        "fits",
        vec![passing(member_call("Widget", "resize", 2), 2)],
    );
    let over = calling(
        "c.das",
        "over",
        vec![passing(member_call("Widget", "resize", 2), 3)],
    );

    let graph = graph(&[definitions, fits, over]);

    assert_eq!(callees(&graph, "fits"), ["a.das:1"]);
    assert_eq!(callees(&graph, "over"), Vec::<String>::new());
}

#[test]
fn a_method_that_takes_any_number_takes_the_most_a_member_call_can_pass() {
    let definitions = file("a.das", vec![method("Widget", "resize", 1)]);
    let caller = calling(
        "b.das",
        "run",
        vec![passing(member_call("Widget", "resize", 2), u8::MAX)],
    );

    assert_eq!(callees(&graph(&[definitions, caller]), "run"), ["a.das:1"]);
}

#[test]
fn a_free_function_takes_no_object_beside_its_parameters() {
    let definitions = file("a.das", vec![taking(function("scale", 1), 1)]);
    let caller = calling(
        "b.das",
        "run",
        vec![passing(member_call("widget", "scale", 2), 2)],
    );

    assert_eq!(
        callees(&graph(&[definitions, caller]), "run"),
        Vec::<String>::new()
    );
}

#[test]
fn a_name_whose_definitions_the_arguments_turned_away_binds_no_guess() {
    let fits = file("y/q/two.das", vec![taking(function("cvt", 1), 2)]);
    let short = file("z/r/one.das", vec![taking(function("cvt", 1), 1)]);
    let caller = calling("x/p/a.das", "run", vec![passing(call(0, "cvt", 2), 2)]);

    assert_eq!(
        callees(&graph(&[fits, short, caller]), "run"),
        Vec::<String>::new()
    );
}

fn confidences(graph: &Graph, name: &str) -> Vec<u8> {
    graph
        .callees(name, Limits::new(1))
        .expect("the name selects a symbol")
        .reached
        .iter()
        .map(|reached| reached.confidence)
        .collect()
}

#[test]
fn the_nearest_definition_of_a_name_the_arguments_narrowed_binds_as_a_guess() {
    for (path, nearest) in [("x/p/two.das", SAME_DIR), ("x/q/two.das", PARENT_DIR)] {
        let fits = file(path, vec![taking(function("cvt", 1), 2)]);
        let also = file("z/s/two.das", vec![taking(function("cvt", 1), 2)]);
        let short = file("z/r/one.das", vec![taking(function("cvt", 1), 1)]);
        let caller = calling("x/p/a.das", "run", vec![passing(call(0, "cvt", 2), 2)]);
        let narrowed = [fits.clone(), also.clone(), short, caller.clone()];

        assert_eq!(confidences(&graph(&[fits, also, caller]), "run"), [nearest]);
        assert_eq!(confidences(&graph(&narrowed), "run"), [FIRST_PARTY]);
    }
}

#[test]
fn the_definition_scope_binds_keeps_its_tier_where_the_arguments_narrowed_the_name() {
    let extraction = |defined_by: &str| {
        let mut extraction = file(
            defined_by,
            vec![
                taking(function("cvt", 1), 1),
                taking(function("cvt", 2), 2),
                function("run", 3),
            ],
        );
        extraction.calls = vec![passing(call(2, "cvt", 4), 2)];
        extraction
    };

    let graph = graph(&[extraction("a.das")]);

    assert_eq!(callees(&graph, "run"), ["a.das:2"]);
    assert_eq!(confidences(&graph, "run"), [SAME_FILE]);
}

#[test]
fn a_member_call_passes_an_object_no_namespace_takes_though_a_bare_call_of_its_name_binds_it() {
    let module = file(
        "z/r/log.das",
        vec![Symbol::new("log", SymbolKind::Namespace, 1, 9)],
    );
    let object = calling(
        "x/p/a.das",
        "run",
        vec![passing(member_call("t", "log", 2), 2)],
    );
    let bare = calling("x/p/a.das", "run", vec![passing(call(0, "log", 2), 1)]);

    assert_eq!(
        callees(&graph(&[module.clone(), object]), "run"),
        Vec::<String>::new()
    );
    assert_eq!(callees(&graph(&[module, bare]), "run"), ["z/r/log.das:1"]);
}

#[test]
fn a_name_with_enough_definitions_to_share_an_index_binds_no_guess_either() {
    let fits = file("y/q/two.das", vec![taking(function("cvt", 1), 2)]);
    let short = (0..64).map(|at| {
        file(
            &format!("z/r/{at}.das"),
            vec![taking(function("cvt", 1), 1)],
        )
    });
    let caller = calling("x/p/a.das", "run", vec![passing(call(0, "cvt", 2), 2)]);
    let files: Vec<Extraction> = [fits, caller].into_iter().chain(short).collect();

    assert_eq!(callees(&graph(&files), "run"), Vec::<String>::new());
}

#[test]
fn a_gate_keeps_what_the_arguments_turned_away() {
    let in_package = |mut extraction: Extraction, package: &str, dependencies: &str| {
        extraction.package = Some(package.to_owned());
        extraction.dependencies = Some(Arc::from(dependencies));
        extraction
    };
    let fits = in_package(
        file("lib/q/two.das", vec![taking(function("cvt", 1), 2)]),
        "lib",
        "",
    );
    let short = (0..64).map(|at| {
        in_package(
            file(
                &format!("lib/r/{at}.das"),
                vec![taking(function("cvt", 1), 1)],
            ),
            "lib",
            "",
        )
    });
    let caller = in_package(
        calling("app/p/a.das", "run", vec![passing(call(0, "cvt", 2), 2)]),
        "app",
        "lib",
    );
    let files: Vec<Extraction> = [fits, caller].into_iter().chain(short).collect();

    assert_eq!(
        callees(&graph_of(Conventions::default(), &files), "run"),
        Vec::<String>::new()
    );
}

#[test]
fn a_shared_index_holds_a_nearby_definition_for_the_count_it_takes_alone() {
    let nearby = file("x/def.das", vec![taking(function("stat", 1), 1)]);
    let others = (0..64).map(|at| {
        file(
            &format!("z/r/{at}.das"),
            vec![taking(function("stat", 1), 1)],
        )
    });
    let fits = calling("x/a.das", "fits", vec![passing(call(0, "stat", 2), 1)]);
    let over = calling("x/b.das", "over", vec![passing(call(0, "stat", 2), 2)]);
    let both = calling(
        "x/c.das",
        "both",
        vec![
            passing(call(0, "stat", 2), 2),
            passing(call(0, "stat", 3), 1),
        ],
    );
    let files: Vec<Extraction> = [nearby, fits, over, both]
        .into_iter()
        .chain(others)
        .collect();
    let graph = graph(&files);

    assert_eq!(callees(&graph, "fits"), ["x/def.das:1"]);
    assert_eq!(callees(&graph, "over"), Vec::<String>::new());
    assert_eq!(callees(&graph, "both"), ["x/def.das:1"]);
}

#[test]
fn a_shared_index_holds_a_nearby_method_for_a_call_that_passes_it_an_object_alone() {
    let nearby = file("x/def.das", vec![taking(method("Widget", "resize", 1), 1)]);
    let others = (0..64).map(|at| {
        file(
            &format!("z/r/{at}.das"),
            vec![taking(function("resize", 1), 2)],
        )
    });
    let bare = calling("x/a.das", "bare", vec![passing(call(0, "resize", 2), 2)]);
    let member = calling(
        "x/b.das",
        "member",
        vec![passing(member_call("widget", "resize", 2), 2)],
    );
    let both = calling(
        "x/c.das",
        "both",
        vec![
            passing(call(0, "resize", 2), 2),
            passing(member_call("widget", "resize", 3), 2),
        ],
    );
    let files: Vec<Extraction> = [nearby, bare, member, both]
        .into_iter()
        .chain(others)
        .collect();
    let graph = graph(&files);

    assert_eq!(callees(&graph, "bare"), Vec::<String>::new());
    assert_eq!(callees(&graph, "member"), ["x/def.das:1"]);
    assert_eq!(callees(&graph, "both"), ["x/def.das:1"]);
}

fn together() -> Conventions {
    let mut conventions = Conventions::default();
    conventions.overloads = Overloads::Together;
    conventions
}

#[test]
fn a_name_the_arguments_narrowed_binds_the_definition_left_where_overloads_are_declared_together() {
    let fits = file("y/q/two.ts", vec![taking(function("cvt", 1), 2)]);
    let short = file("z/r/one.ts", vec![taking(function("cvt", 1), 1)]);
    let caller = calling("x/p/a.ts", "run", vec![passing(call(0, "cvt", 2), 2)]);

    let graph = graph_of(together(), &[fits, short, caller]);

    assert_eq!(callees(&graph, "run"), ["y/q/two.ts:1"]);
    assert_eq!(confidences(&graph, "run"), [UNIQUE]);
}

#[test]
fn a_name_the_arguments_narrowed_binds_no_guess_where_a_definition_left_takes_any_number() {
    let fits = file("y/q/two.ts", vec![taking(function("cvt", 1), 2)]);
    let short = file("z/r/one.ts", vec![taking(function("cvt", 1), 1)]);
    let any = file("w/s/any.js", vec![function("cvt", 1)]);
    let caller = calling("x/p/a.ts", "run", vec![passing(call(0, "cvt", 2), 2)]);

    assert_eq!(
        callees(&graph_of(together(), &[fits, short, any, caller]), "run"),
        Vec::<String>::new()
    );
}

#[test]
fn a_member_call_whose_count_turns_its_own_file_s_method_away_binds_another_file_s_as_a_guess() {
    let listener = file(
        "s/listener.ts",
        vec![taking(method("Listener", "on", 1), 1)],
    );
    let mut stream = file(
        "s/stream.ts",
        vec![function("run", 1), taking(method("Stream", "on", 3), 0)],
    );
    stream.calls = vec![passing(member_call("", "on", 2), 2)];
    let stream = including(stream, &["s/listener.ts"]);

    assert_eq!(
        confidences(
            &graph_of(Conventions::default(), &[listener.clone(), stream.clone()]),
            "run"
        ),
        [INCLUDE]
    );
    assert_eq!(
        confidences(&graph_of(together(), &[listener, stream]), "run"),
        [FIRST_PARTY]
    );
}

#[test]
fn a_member_call_whose_count_its_own_file_s_method_takes_keeps_the_tier_that_binds_it() {
    let mut stream = file(
        "s/stream.ts",
        vec![
            function("run", 1),
            taking(method("Stream", "on", 3), 0),
            taking(method("Pipe", "on", 5), 1),
        ],
    );
    stream.calls = vec![passing(member_call("", "on", 2), 2)];

    assert_eq!(
        confidences(&graph_of(together(), &[stream]), "run"),
        [SAME_FILE]
    );
}

#[test]
fn a_member_call_on_a_named_class_keeps_its_tier_where_its_count_turns_its_own_file_s_method_away()
{
    let listener = file(
        "s/listener.ts",
        vec![
            Symbol::new("Listener", SymbolKind::Class, 1, 3),
            taking(method("Listener", "on", 2), 1),
        ],
    );
    let mut stream = file(
        "s/stream.ts",
        vec![function("run", 1), taking(method("Stream", "on", 3), 0)],
    );
    stream.calls = vec![passing(member_call("Listener", "on", 2), 2)];
    let stream = including(stream, &["s/listener.ts"]);

    assert_eq!(
        confidences(&graph_of(together(), &[listener, stream]), "run"),
        [RECEIVER]
    );
}

#[test]
fn a_bare_call_whose_count_turns_its_own_file_s_function_away_keeps_the_tier_of_the_one_it_binds() {
    let imported = file("s/shared.ts", vec![taking(function("data", 1), 3)]);
    let mut caller = file(
        "s/use.ts",
        vec![function("run", 1), taking(function("data", 3), 1)],
    );
    caller.calls = vec![passing(call(0, "data", 2), 3)];
    let caller = including(caller, &["s/shared.ts"]);

    assert_eq!(
        confidences(&graph_of(together(), &[imported, caller]), "run"),
        [INCLUDE]
    );
}

#[test]
fn a_step_of_a_return_path_counts_none_of_the_arguments_its_call_passes() {
    let mut open = taking(method("Root", "open", 1), 0);
    open.value_types = vec!["Held".to_owned()];
    let types = file("b/b.ts", vec![open, taking(method("Held", "drain", 3), 1)]);
    let caller = calling(
        "a/a.ts",
        "run",
        vec![passing(member_call("Root::open()", "drain", 2), 2)],
    );
    let mut conventions = Conventions::default();
    conventions.receivers = Receivers::ReturnPaths;

    assert_eq!(
        callees(&graph_of(conventions, &[types, caller]), "run"),
        ["b/b.ts:3"]
    );
}
