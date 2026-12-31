//! What the receiver of a Kotlin call names: `this` with a label and in an extension is the value the label or the
//! extension names, and a value of a type parameter is one of the parameter's bound, so the call binds as one on a
//! value of that type.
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

/// The definitions whose code touches `field` as `access` says.
fn users(engine: &Engine, field: &str, access: Access) -> Vec<String> {
    let (_, graph) = engine.graphs().next().expect("the files build one graph");
    let references = graph
        .references(field, SiteQuery::new(usize::MAX))
        .expect("the name is defined");
    (references.sites.iter())
        .filter(|site| site.access == access)
        .map(|site| site.site_of.qualified_name.to_owned())
        .collect()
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

    assert_eq!(
        users(&engine, "p.Thing.count", Access::Write),
        ["p.counted"]
    );
    assert_eq!(
        users(&engine, "p.Other.count", Access::Write),
        Vec::<String>::new()
    );
}

const BOUNDS: &str = r"package p

open class Segment {
  fun grab(): Boolean = true

  var held = 0
}

class S {
  fun grab(): Boolean = false
}

interface Node {
  fun follow(): Int
}

fun Segment.mark(): Int = 1

fun direct(to: Segment): Boolean = to.grab()

fun directMark(to: Segment): Int = to.mark()

fun <S : Segment> member(to: S): Boolean = to.grab()

fun <S /* the kind */ : /* its bound */ Segment> commented(to: S?): Boolean = !to!!.grab()

fun <S : Segment> extension(to: S): Int = to.mark()

fun <S> constrained(to: S): Boolean where S : Segment, S : Node = to.grab()

fun <S : Segment> local(all: List<S>) {
  for (one: S in all) {
    one.grab()
  }
}

fun <S : Segment> S.receiver(): Boolean = this.grab()

fun <S : Segment> writes(to: S) {
  to.held = 1
}

fun <S : Segment> reads(to: S): Int = to.held

fun <U : Segment, S : U> chained(to: S): Boolean = to.grab()

fun <S : Segment> S.outer(): Int {
  fun <S : Node> S.inner(): Boolean = this@outer.grab()
  return 1
}

fun <C : Crate<String>> argued(crate: C): Int = crate.size()

fun directArgued(crate: Crate<String>): Int = crate.size()

fun <S> unbounded(to: S): Boolean = to.grab()

class Box<T : Segment>(private val kept: T) {
  fun field(): Boolean = kept.grab()

  fun parameter(to: T): Boolean = to.grab()

  fun <T : Node> hidden(to: T): Boolean = to.grab()

  inner class Lid {
    fun outer(to: T): Boolean = to.grab()
  }

  class Nested {
    fun ofThePackage(to: T): Boolean = to.grab()
  }

  object Single {
    fun ofThePackage(to: T): Boolean = to.grab()
  }

  companion object {
    fun ofThePackage(to: T): Boolean = to.grab()
  }
}

class T {
  fun grab(): Boolean = false
}

fun directT(to: T): Boolean = to.grab()

interface Crate<K> {
  fun size(): Int
}

class Texts : Crate<String> {
  override fun size(): Int = 1
}

class Numbers : Crate<Int> {
  override fun size(): Int = 2
}

fun <H : S, S : Segment> later(to: H): Boolean = to.grab()

fun <Z : Y, Y : S, S : Z> cycle(to: Z): Boolean = to.grab()

fun <S : Segment> cast(to: Any): Boolean = (to as S).grab()

fun <S : Segment> castOrNull(to: Any): Boolean? = (to as? S)?.grab()

fun castArgued(crate: Any): Int = (crate as Crate<String>).size()

fun <C : Crate<String>> castToAnArguedBound(crate: Any): Int = (crate as C).size()

class Shelf<T : Segment>(first: T) {
  private val shelved: T = first

  fun property(): Boolean = shelved.grab()
}
";

#[test]
fn a_value_of_a_type_parameter_binds_as_one_of_its_bound() {
    let (_tree, engine) = build(&[("p/a.kt", BOUNDS)]);

    let grab = 4;
    let own_grab = 83;
    assert_binds_as(
        &engine,
        &[
            ("p.member", "p.direct", grab),
            ("p.commented", "p.direct", grab),
            ("p.extension", "p.directMark", 17),
            ("p.constrained", "p.direct", grab),
            ("p.local", "p.direct", grab),
            ("p.receiver", "p.direct", grab),
            ("p.Box.field", "p.direct", grab),
            ("p.Shelf.property", "p.direct", grab),
            ("p.Box.parameter", "p.direct", grab),
            ("p.Box.Lid.outer", "p.direct", grab),
            ("p.chained", "p.direct", grab),
            ("p.outer", "p.direct", grab),
            ("p.later", "p.direct", grab),
            ("p.cast", "p.direct", grab),
            ("p.castOrNull", "p.direct", grab),
            ("p.Box.Nested.ofThePackage", "p.directT", own_grab),
            ("p.Box.Single.ofThePackage", "p.directT", own_grab),
            ("p.Box.ofThePackage", "p.directT", own_grab),
        ],
    );
    for unknown in ["p.unbounded", "p.cycle", "p.Box.hidden"] {
        assert_binds_nothing(&engine, unknown, "grab");
    }
    for (access, user) in [(Access::Write, "p.writes"), (Access::Read, "p.reads")] {
        assert_eq!(users(&engine, "p.Segment.held", access), [user]);
    }
    let one_crate = callees(&engine, "p.directArgued");
    assert_eq!(callees(&engine, "p.argued"), one_crate);
    assert_eq!(
        one_crate,
        [
            ("p.Crate.size".to_owned(), 89, 85),
            ("p.Texts.size".to_owned(), 93, 85)
        ]
    );
    for cast in ["p.castArgued", "p.castToAnArguedBound"] {
        let lines: Vec<_> = (callees(&engine, cast).into_iter())
            .map(|(_, line, _)| line)
            .collect();
        assert_eq!(lines, [89, 93, 97], "{cast}");
    }
}
