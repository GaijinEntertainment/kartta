//! A Kotlin prefix operator applies to the whole postfix expression after it (Kotlin specification
//! `KotlinParser.g4`:426-428): `!flag.isOn()` binds what `flag.isOn()` binds, at the same confidence, whatever operator
//! function the type of the call's result or of `flag` declares.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{Access, BuildOptions, Engine, Graph, Limits, SiteQuery};
use tempfile::TempDir;

const FLAG: &str = r"package p

class Flag {
  val on: Boolean = true
  val count: Int = 1

  fun isOn(): Boolean = true

  operator fun not(): Other = Other(User(this))

  operator fun unaryMinus(): Other = Other(User(this))
}

class Other(user: User) {
  val on: Boolean = false
  val count: Int = 2

  fun isOn(): Boolean = false
}

class User(private val held: Flag) {
  fun control(flag: Flag): Boolean = flag.isOn()

  fun negated(flag: Flag): Boolean = !flag.isOn()

  fun condition(flag: Flag) {
    if (!flag.isOn()) {
      return
    }
  }

  fun minus(flag: Flag) = -flag.isOn()

  fun chained(): Boolean = !this.held.isOn()

  fun operated(flag: Flag): Boolean = (!flag).isOn()

  fun reads(flag: Flag): Boolean = !flag.on

  fun counts(flag: Flag): Int = -flag.count

  fun ready(): Boolean = true

  fun awaits(): Boolean = ready()

  fun waits(): Boolean = !ready()

  fun holds() = Other(this)

  fun wraps() = -Other(this)
}
";

fn build() -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("a.kt"), FLAG).expect("the file is written");
    let languages = kartta_languages::select(["kotlin"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn callees(graph: &Graph, name: &str) -> Vec<(String, u8)> {
    let walk = graph
        .callees(name, Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| (reached.symbol.qualified_name.to_owned(), reached.confidence))
        .collect()
}

fn reads(graph: &Graph, name: &str) -> Vec<String> {
    let references = graph
        .references(name, SiteQuery::new(usize::MAX))
        .expect("the name is defined");
    (references.sites.iter())
        .filter(|site| site.access == Access::Read)
        .map(|site| site.site_of.qualified_name.to_owned())
        .collect()
}

#[test]
fn a_call_after_a_prefix_operator_binds_as_the_call_without_it() {
    let (_tree, engine) = build();
    let (_, graph) = engine.graph_of("a.kt").expect("Kotlin claims the file");

    let control = callees(graph, "p.User.control");
    assert_eq!(
        control.iter().map(|(name, _)| name).collect::<Vec<_>>(),
        ["p.Flag.isOn"]
    );
    for name in ["negated", "condition", "minus", "chained"] {
        assert_eq!(callees(graph, &format!("p.User.{name}")), control, "{name}");
    }
    assert_eq!(
        callees(graph, "p.User.operated"),
        [],
        "a call on the operator's result is on a value whose type the walk does not name"
    );
}

#[test]
fn a_bare_call_after_a_prefix_operator_binds_what_the_name_declares() {
    let (_tree, engine) = build();
    let (_, graph) = engine.graph_of("a.kt").expect("Kotlin claims the file");

    for (caller, control, called) in [
        ("p.User.waits", "p.User.awaits", "p.User.ready"),
        ("p.User.wraps", "p.User.holds", "p.Other"),
    ] {
        let control = callees(graph, control);
        assert_eq!(
            control.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            [called]
        );
        assert_eq!(callees(graph, caller), control, "{caller}");
    }
}

#[test]
fn a_property_after_a_prefix_operator_is_read() {
    let (_tree, engine) = build();
    let (_, graph) = engine.graph_of("a.kt").expect("Kotlin claims the file");

    assert_eq!(reads(graph, "p.Flag.on"), ["p.User.reads"]);
    assert_eq!(reads(graph, "p.Flag.count"), ["p.User.counts"]);
}
