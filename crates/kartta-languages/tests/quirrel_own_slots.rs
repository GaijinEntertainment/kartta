//! What a Quirrel use through `this` binds: the field of the class around the member, else of the nearest class above
//! it, and nothing where the caller of a function hands it another `this`. What a bare name in a member binds: the
//! member itself, and no other.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{Access, BuildOptions, Engine, SiteQuery};

type Site = (String, u32, Access, u8);
type CallSite = (u32, Option<(String, u32)>);

fn build(files: &[(&str, &str)]) -> Engine {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(["quirrel"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    outcome.engine
}

/// The holder, the line, the access and the confidence of each site of `field`, declared in the first of `files`, and
/// how many more of its name bind nothing because several definitions may be meant.
fn sites(files: &[(&str, &str)], field: &str) -> (Vec<Site>, usize) {
    let engine = build(files);
    let (_, graph) = engine
        .graph_of(files[0].0)
        .expect("Quirrel claims the file");
    let references = graph
        .references(field, SiteQuery::new(usize::MAX))
        .expect("the field is defined");
    let sites = (references.sites.iter())
        .map(|site| {
            let holder = site.site_of.qualified_name.to_owned();
            (holder, site.line, site.access, site.confidence)
        })
        .collect();
    (sites, references.ambiguous)
}

/// The line of each call in `source`, and the qualified name and the line of the definition it binds.
fn calls(source: &str) -> Vec<CallSite> {
    let engine = build(&[("a.nut", source)]);
    let (_, graph) = engine.graph_of("a.nut").expect("Quirrel claims the file");
    let mut calls: Vec<_> = (graph.call_sites("a.nut"))
        .expect("the graph holds the file")
        .iter()
        .map(|call| {
            let bound = call.binding.as_ref().ok();
            let callee = bound.map(|(callee, _)| (callee.qualified_name.to_owned(), callee.line));
            (call.line, callee)
        })
        .collect();
    calls.sort_unstable();
    calls
}

fn site(holder: &str, line: u32, access: Access, confidence: u8) -> Site {
    (holder.to_owned(), line, access, confidence)
}

const COUNTER: &str = "class Counter {
  total = 0
  idle = 0
  function bump() { this.total = this.total + 1 }
}
";

#[test]
fn a_use_through_this_binds_the_field_of_the_class_around_it() {
    assert_eq!(
        sites(&[("a.nut", COUNTER)], "Counter.total"),
        (
            vec![
                site("Counter.bump", 4, Access::Read, 85),
                site("Counter.bump", 4, Access::Write, 85),
            ],
            0
        )
    );
    assert_eq!(sites(&[("a.nut", COUNTER)], "Counter.idle"), (vec![], 0));
}

#[test]
fn a_bare_name_in_a_method_names_no_field_of_the_class() {
    let source = "let total = 5
class Counter {
  total = 0
  function show() { return total }
}
";
    assert_eq!(sites(&[("a.nut", source)], "Counter.total"), (vec![], 0));
}

const BASE: &str = "class Root {
  total = 0
  limit = 9
}
class Base (Root) {
  total = 1
}
return { Base }
";

const KID: &str = "let { Base } = require(\"base.nut\")
class Kid (Base) {
  function bump() { this.total += this.limit }
  function miss() { return this.absent }
}
";

#[test]
fn a_use_through_this_binds_the_field_of_the_nearest_class_above_that_declares_it() {
    let files = [("base.nut", BASE), ("kid.nut", KID)];

    assert_eq!(
        sites(&files, "Base.total"),
        (vec![site("Kid.bump", 3, Access::Update, 80)], 0)
    );
    assert_eq!(sites(&files, "Root.total"), (vec![], 0));
    assert_eq!(
        sites(&files, "Root.limit"),
        (vec![site("Kid.bump", 3, Access::Read, 80)], 0)
    );
}

#[test]
fn a_slot_no_class_of_the_chain_declares_binds_no_namesake_of_another_class() {
    let other = "class Other {
  absent = 0
}
return { Other }
";
    let kid = format!("let {{ Other }} = require(\"other.nut\")\n{KID}");
    let files = [
        ("other.nut", other),
        ("base.nut", BASE),
        ("kid.nut", kid.as_str()),
    ];
    assert_eq!(sites(&files, "Other.absent"), (vec![], 0));
}

#[test]
fn a_slot_of_a_class_whose_base_is_outside_the_tree_is_counted_as_unbound() {
    let source = "class Other {
  absent = 0
}
class Kid (Native) {
  function miss() { return this.absent }
}
";
    assert_eq!(sites(&[("a.nut", source)], "Other.absent"), (vec![], 1));
}

#[test]
fn a_function_a_module_table_declares_reads_the_table_as_this() {
    let source = "let state = {
  total = 0
  function bump() { this.total++ }
}
return state
";
    assert_eq!(
        sites(&[("a.nut", source)], "state.total"),
        (vec![site("state.bump", 3, Access::Update, 85)], 0)
    );
}

#[test]
fn a_function_assigned_to_a_member_of_a_class_reads_the_instance_as_this() {
    let source = format!("{COUNTER}Counter.reset <- function() {{ this.idle = 0 }}\n");
    assert_eq!(
        sites(&[("a.nut", &source)], "Counter.idle"),
        (vec![site("Counter.reset", 6, Access::Write, 85)], 0)
    );
}

#[test]
fn a_function_value_in_a_method_binds_only_where_it_is_bound_to_this() {
    let source = "class Counter {
  total = 0
  function handed() { run(function() { return this.total }) }
  function held() { let f = @() this.total; return f }
  function bound() { run(function() { this.total = 1 }.bindenv(this)) }
  function wrapped() { run((@() this.total).bindenv(this)) }
  function other(env) { run(function() { this.total = 1 }.bindenv(env)) }
  function deeper() { run(@() run(@() this.total.bindenv(this))) }
}
";
    assert_eq!(
        sites(&[("a.nut", source)], "Counter.total"),
        (
            vec![
                site("Counter.bound", 5, Access::Write, 85),
                site("Counter.wrapped", 6, Access::Read, 85),
            ],
            0
        )
    );
}

#[test]
fn a_class_or_a_table_in_a_method_takes_its_own_this() {
    let source = "class Outer {
  total = 0
  function build() {
    return {
      function shown() { return this.total }
      lambda = @() this.total
      made = class { function get() { return this.total } }
    }
  }
}
";
    assert_eq!(sites(&[("a.nut", source)], "Outer.total"), (vec![], 0));
}

#[test]
fn a_class_that_shares_its_name_in_the_file_reads_its_own_field() {
    let source = "function a() {
  class P { x = 0
    function g() { return this.x + this.y } }
}
function b() {
  class P { x = 1; y = 0
    function g() { return this.x + this.y } }
}
";
    let files = [("a.nut", source)];

    assert_eq!(
        sites(&files, "P.x"),
        (vec![site("P.g", 3, Access::Read, 85)], 0),
        "the field of the first class, which the second does not read"
    );
    assert_eq!(
        sites(&files, "P.y"),
        (vec![site("P.g", 7, Access::Read, 85)], 0)
    );
}

#[test]
fn a_method_read_through_this_without_a_call_is_a_use_of_it() {
    let source = "class Panel {
  function onClick() {}
  function attach() { subscribe(this.onClick) }
}
";
    assert_eq!(
        sites(&[("a.nut", source)], "Panel.onClick"),
        (vec![site("Panel.attach", 3, Access::Read, 85)], 0)
    );
}

#[test]
fn a_bare_name_in_a_member_binds_the_member_itself_and_no_other_member() {
    let source = "class Math {
  static function down(n) { return n <= 0 ? 1 : down(n - 1) }
  function up() { return @() up() }
  function side() { down(1) }
  function hidden(hidden) { hidden() }
  function late(n = late(1)) {}
  function each() {
    subscribe(each)
    subscribe(::each)
  }
}
let table = {
  function again() { again() }
}
Math.over <- function() { over() }
function up() {}
";
    let bound = |line, callee: &str, at| (line, Some((callee.to_owned(), at)));

    assert_eq!(
        calls(source),
        [
            bound(2, "Math.down", 2),
            bound(3, "up", 16),
            (4, None),
            (6, None),
            (8, None),
            (9, None),
            bound(13, "table.again", 13),
            (15, None),
        ]
    );
    assert_eq!(
        sites(&[("a.nut", source)], "Math.each"),
        (vec![site("Math.each", 8, Access::Read, 85)], 0)
    );
}

#[test]
fn a_default_argument_reads_no_field_of_the_class_that_declares_its_function() {
    let source = "class Outer {
  function build() {
    class Inner {
      total = 0
      function get(
        v = this.total,
        w = (@() this.total).bindenv(this)
      ) { return this.total }
    }
  }
}
";
    assert_eq!(
        sites(&[("a.nut", source)], "Inner.total"),
        (vec![site("Inner.get", 8, Access::Read, 85)], 0)
    );
}

#[test]
fn a_function_assigned_to_a_member_of_a_class_reads_no_field_of_a_base() {
    let source = "class Base { total = 0 }
class Kid (Base) { idle = 0 }
Kid.reset <- function() { this.total = 0 }
";
    assert_eq!(sites(&[("a.nut", source)], "Base.total"), (vec![], 1));
}
