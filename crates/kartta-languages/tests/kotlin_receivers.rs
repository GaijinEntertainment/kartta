//! What the receiver of a Kotlin call names: `this` with a label and in an extension is the value the label or the
//! extension names, so the call binds as one on a value of that type.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{Access, BuildOptions, Engine, Limits, SiteQuery};
use tempfile::TempDir;

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["kotlin"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

/// What the function `caller` calls: the name, the line and the confidence of each definition.
fn callees(engine: &Engine, caller: &str) -> Vec<(String, u32, u8)> {
    let (_, graph) = engine.graphs().next().expect("the files build one graph");
    let walk = graph
        .callees(caller, Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| {
            (
                reached.symbol.qualified_name.to_owned(),
                reached.symbol.line,
                reached.confidence,
            )
        })
        .collect()
}

/// Asserts that the one call of the function `caller` is of `function` and binds no definition.
fn assert_binds_nothing(engine: &Engine, caller: &str, function: &str) {
    assert_eq!(callees(engine, caller), [], "{caller}");
    let (_, graph) = engine.graphs().next().expect("the files build one graph");
    let walk = graph
        .callees(caller, Limits::new(1).with_unbound(usize::MAX))
        .expect("the name is defined");
    let unbound: Vec<_> = walk.unbound.iter().map(|call| call.callee).collect();
    assert_eq!(unbound, [function], "{caller}");
}

/// Asserts that each caller calls what its control does, and that the control calls the definition on its line alone.
fn assert_binds_as(engine: &Engine, cases: &[(&str, &str, u32)]) {
    for &(caller, control, line) in cases {
        let control = callees(engine, control);
        assert_eq!(
            control.iter().map(|&(_, line, _)| line).collect::<Vec<_>>(),
            [line],
            "the control of {caller}"
        );
        assert_eq!(callees(engine, caller), control, "{caller}");
    }
}

const LABELS: &str = r"package p

interface Index {
  fun at(i: Int): Int

  fun String.at(i: Int): Int = this@Index.at(i)

  fun String.labeled(i: Int): Int = this@Index.at(i)

  fun direct(index: Index, i: Int): Int = index.at(i)
}

class Pool(val spare: Thing) {
  fun take(): Boolean = true

  fun direct(pool: Pool): Boolean = pool.take()

  fun spent(pool: Pool): Int = pool.spare.run()

  inner class Worker {
    fun take(): Boolean = this@Pool.take()

    fun labeledSpent(): Int = this@Pool.spare.run()

    inner class Pool {
      fun take(): Boolean = false

      fun nearest(): Boolean = this@Pool.take()

      fun directNearest(pool: Pool): Boolean = pool.take()
    }
  }
}

class Thing {
  fun run(): Int = 1

  var count = 0

  companion object {
    fun made(): Int = 3

    fun remade(): Int = this@Companion.made()

    fun directMade(): Int = made()
  }
}

class Other {
  fun run(): Int = 2

  var count = 0

  fun Thing.member(): Int = this.run()
}

fun direct(thing: Thing): Int = thing.run()

fun Thing.labeled(): () -> Int = { this@labeled.run() }

fun Thing.plain(): Int = this.run()

fun Thing.commented(): Int = -this /* the thing */ .run()

val Thing.twice: Int
  get() = this@twice.run()

fun Thing.counted() {
  this.count = 1
}

fun Thing.inLambda(others: List<Other>) {
  others.forEach { this.run() }
}

fun Thing.passed(other: Other, build: (Other.() -> Int) -> Int): Int = build { this@build.run() }

fun Thing.named(other: Other, build: (Other.() -> Int) -> Int): Int = build(own@{ this@own.run() })

fun Thing.outer(): Int {
  fun Other.outer(): Int = this@outer.run()
  return 1
}

fun directOther(other: Other): Int = other.run()

fun remade(): Int = Thing.made()

fun Pool.inNested(): Int = this.spare.run()

fun (() -> Int).unnamed(): Int = this@unnamed.run()

fun Thing.anonymous(): Other.() -> Int = fun Other.(): Int { return this.run() }

fun Thing.anonymousLabeled(use: (Other.() -> Int) -> Int): Int = use(fun Other.(): Int = this@use.run())

fun Thing.inObject(): Any = object {
  fun run(): Int = 4

  fun again(): Int = this.run()
}
";

#[test]
fn this_binds_as_a_value_of_the_type_its_label_or_the_extension_around_it_names() {
    let (_tree, engine) = build(&[("a.kt", LABELS)]);

    let line = |text: &str, nth: usize| {
        let at = (1..)
            .zip(LABELS.lines())
            .filter(|(_, line)| line.contains(text));
        let (line, _) = at.clone().nth(nth).expect("the text is in the source");
        line
    };
    let (first_run, other_run) = (line("fun run()", 0), line("fun run()", 1));
    let (pool_take, inner_take) = (line("fun take(): Boolean = true", 0), line("= false", 0));
    let spent = "p.Pool.Worker.labeledSpent";
    assert_binds_as(
        &engine,
        &[
            ("p.Index.labeled", "p.Index.direct", line("fun at(i", 0)),
            ("p.Pool.Worker.take", "p.Pool.direct", pool_take),
            (spent, "p.direct", first_run),
            (
                "p.Pool.Worker.Pool.nearest",
                "p.Pool.Worker.Pool.directNearest",
                inner_take,
            ),
            ("p.labeled", "p.direct", first_run),
            ("p.plain", "p.direct", first_run),
            ("p.commented", "p.direct", first_run),
            ("p.twice", "p.direct", first_run),
            ("p.inLambda", "p.direct", first_run),
            ("p.Other.member", "p.direct", first_run),
            ("p.outer", "p.directOther", other_run),
            ("p.anonymous", "p.directOther", other_run),
            ("p.anonymousLabeled", "p.directOther", other_run),
            ("p.inNested", "p.direct", first_run),
            ("p.Thing.remade", "p.remade", line("fun made()", 0)),
        ],
    );
    for unknown in ["p.passed", "p.named", "p.unnamed", "p.inObject"] {
        assert_binds_nothing(&engine, unknown, "run");
    }

    let (_, graph) = engine.graphs().next().expect("the files build one graph");
    let writers = |name: &str| {
        let references = graph
            .references(name, SiteQuery::new(usize::MAX))
            .expect("the name is defined");
        (references.sites.iter())
            .filter(|site| site.access == Access::Write)
            .map(|site| site.site_of.qualified_name.to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(writers("p.Thing.count"), ["p.counted"]);
    assert_eq!(writers("p.Other.count"), Vec::<String>::new());
}
