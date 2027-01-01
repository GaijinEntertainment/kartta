//! What the receiver of a Kotlin call names: `this` with a label and in an extension is the value the label or the
//! extension names, a value of a type parameter is one of the parameter's bound, a package gives the functions of its
//! top level, the name of a class is its companion object, a type alias is the type it stands for, and an imported
//! property or class is the one its package declares.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{Access, BuildOptions, Engine, Limits, Miss, SiteQuery};
use tempfile::TempDir;

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["java", "kotlin"]).expect("the languages are known");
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

/// Asserts that the one call of the function `caller` is of `function` and binds no definition, and gives the reason.
fn assert_binds_nothing(engine: &Engine, caller: &str, function: &str) -> Miss {
    assert_eq!(callees(engine, caller), [], "{caller}");
    let (_, graph) = engine.graphs().next().expect("the files build one graph");
    let walk = graph
        .callees(caller, Limits::new(1).with_unbound(usize::MAX))
        .expect("the name is defined");
    let unbound: Vec<_> = walk.unbound.iter().map(|call| call.callee).collect();
    assert_eq!(unbound, [function], "{caller}");
    walk.unbound[0].miss
}

/// The callers whose ambiguous calls may run `function`.
fn may_reach(engine: &Engine, function: &str) -> Vec<String> {
    let (_, graph) = engine.graphs().next().expect("the files build one graph");
    let walk = graph
        .callers(function, Limits::new(1).with_ambiguous(usize::MAX))
        .expect("the name is defined");
    let sites: Vec<_> = (walk.ambiguous_sites.iter())
        .map(|site| site.site_of.qualified_name.to_owned())
        .collect();
    assert_eq!(sites.len(), walk.ambiguous);
    sites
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

const PACKAGES: [(&str, &str); 22] = [
    (
        "fx/a.kt",
        r"package fx.model

class Mine {
  fun open(): Boolean = false

  fun String.ready(): Boolean = false

  fun inside(): Boolean = fx.model.ready()
}

fun open(): Boolean = true

fun ready(): Boolean = true

fun String.shown(): Boolean = true

fun chosen(first: Int): Int = first

fun chosen(first: Int, second: Int): Int = second

class V {
  fun plain(): Boolean = fx.model.open()

  fun negated(): Boolean = !fx. /* the package */ model.open()

  fun alone(): Boolean = fx.model.ready()

  fun counted(): Int = fx.model.chosen(1, 2)

  fun extended(): Boolean = fx.model.shown()

  fun built(): Mine = fx.model.Mine()

  fun controlBare(): Boolean = open()

  fun controlReady(): Boolean = ready()

  fun controlChosen(): Int = chosen(1, 2)
}
",
    ),
    (
        "p/b.kt",
        r"package p

class Own {
  fun go(): Boolean = false
}

fun go(): Boolean = true

fun oneName(): Boolean = p.go()

fun controlOneName(): Boolean = go()

fun local(p: Own): Boolean = p.go()

fun controlLocal(own: Own): Boolean = own.go()

class Holder(val p: Own) {
  fun property(): Boolean = p.go()
}
",
    ),
    (
        "q/c.kt",
        r"package q

import fx.model.ready
import p.Own

class Namesake {
  fun max(first: Int, second: Int): Int = first
}

fun otherPackage(): Boolean = fx.model.ready()

fun outside(): Int = kotlin.math.max(1, 2)

fun oneImported(own: Own): Boolean = p.go()

fun controlImported(): Boolean = ready()
",
    ),
    (
        "one/src/fx/twin/h.kt",
        "package fx.twin\n\ninternal fun open(): Boolean = true\n\nfun inOne(): Boolean = fx.twin.open()\n",
    ),
    (
        "two/src/fx/twin/i.kt",
        "package fx.twin\n\n\ninternal fun open(): Boolean = false\n\nfun inTwo(): Boolean = fx.twin.open()\n",
    ),
    (
        "other/j.kt",
        r"package other

import fx.model.ready
import p.Own

val p: Own = Own()

fun topLevel(): Boolean = p.go()

fun neither(): Boolean = fx.twin.open()
",
    ),
    (
        "other/d.kt",
        "package fx.other\n\nfun ready(): Boolean = false\n",
    ),
    (
        "fx/over.kt",
        r"package fx.model

fun over(first: Int): Int = first

fun over(): Int = 0

fun counted(first: Int): Int = first

fun none(): Int = fx.model.over()

fun tooFew(): Int = fx.model.counted()
",
    ),
    (
        "p/private.kt",
        "package p\n\nprivate fun go(): Boolean = false\n\nprivate fun hidden(): Boolean = false\n",
    ),
    (
        "q/hidden.kt",
        "package q\n\nimport p.Own\n\nfun hidden(): Boolean = p.hidden()\n",
    ),
    (
        "imported/a.kt",
        "package imported\n\nimport fx.model.ready\nimport names.fx\n\nfun byName() = fx.model.open()\n",
    ),
    (
        "imported/b.kt",
        "package imported\n\nimport fx.model.ready\nimport names.g as fx\n\nfun byAlias() = fx.model.open()\n",
    ),
    (
        "imported/c.kt",
        r"package imported

import names.fx.*
import names.fx as g
import fx.model.ready

fun starred() = fx.model.open()
",
    ),
    (
        "data/a.kt",
        "package data\n\nclass Row\n\nfun go(): Int = 1\n",
    ),
    (
        "t/a.kt",
        r"package t

import p.Own

val data: Own = Own()

open class Base {
  val data: Own = Own()
}
",
    ),
    (
        "t/b.kt",
        r"package t

import data.Row

fun topLevelOfThePackage() = data.go()
",
    ),
    (
        "u/a.kt",
        r"package u

import data.Row
import t.Base

class Below : Base() {
  fun inherited() = data.go()

  inner class Inner {
    fun ofTheClassAround() = data.go()
  }

  class Nested {
    fun ofThePackage() = data.go()
  }
}

fun outside() = data.go()
",
    ),
    (
        "v/a.kt",
        r"package v

import p.Own

private val p: Own = Own()

fun besideIt() = p.oneName()
",
    ),
    (
        "v/b.kt",
        "package v\n\nimport p.Own\n\nfun inASibling() = p.oneName()\n",
    ),
    (
        "src/main/kotlin/w/a.kt",
        "package w\n\nimport data.Row\n\nfun inProduction() = data.go()\n",
    ),
    (
        "src/test/kotlin/w/HeldTest.kt",
        "package w\n\nimport p.Own\n\nval data: Own = Own()\n",
    ),
    (
        "src/test/kotlin/w/UseTest.kt",
        "package w\n\nimport data.Row\n\nfun inATest() = data.go()\n",
    ),
];

#[test]
fn a_call_written_with_a_package_binds_a_top_level_function_of_that_package_alone() {
    let (_tree, engine) = build(&PACKAGES);
    let bound = |caller: &str| {
        (callees(&engine, caller).into_iter())
            .map(|(name, line, _)| (name, line))
            .collect::<Vec<_>>()
    };
    let certain = |caller: &str| {
        callees(&engine, caller)
            .iter()
            .all(|&(.., tier)| tier == 85)
    };

    for (caller, control, line) in [
        ("fx.model.V.plain", "fx.model.V.controlBare", 11),
        ("fx.model.V.negated", "fx.model.V.controlBare", 11),
        ("fx.model.V.alone", "fx.model.V.controlReady", 13),
        ("fx.model.Mine.inside", "fx.model.V.controlReady", 13),
        ("fx.model.V.counted", "fx.model.V.controlChosen", 19),
        ("p.oneName", "p.controlOneName", 7),
        ("p.local", "p.controlLocal", 4),
        ("p.Holder.property", "p.controlLocal", 4),
        ("q.otherPackage", "q.controlImported", 13),
        ("q.oneImported", "p.controlOneName", 7),
    ] {
        let control = bound(control);
        assert_eq!(
            control.iter().map(|&(_, line)| line).collect::<Vec<_>>(),
            [line],
            "the control of {caller}"
        );
        assert_eq!(bound(caller), control, "{caller}");
        assert!(certain(caller), "{caller}");
    }
    assert_eq!(bound("fx.model.V.built"), [("fx.model.Mine".to_owned(), 3)]);
    assert_eq!(bound("other.topLevel"), [("p.Own.go".to_owned(), 4)]);
    for (caller, name, line) in [
        ("fx.twin.inOne", "fx.twin.open", 3),
        ("fx.twin.inTwo", "fx.twin.open", 4),
        ("fx.model.none", "fx.model.over", 5),
        ("imported.starred", "fx.model.open", 11),
        ("u.outside", "data.go", 5),
        ("u.Below.inherited", "p.Own.go", 4),
        ("u.Below.Inner.ofTheClassAround", "p.Own.go", 4),
        ("u.Below.Nested.ofThePackage", "data.go", 5),
        ("v.inASibling", "p.oneName", 9),
        ("w.inProduction", "data.go", 5),
    ] {
        assert_eq!(bound(caller), [(name.to_owned(), line)], "{caller}");
        assert!(certain(caller), "{caller}");
    }
    for (caller, function) in [
        ("fx.model.V.extended", "shown"),
        ("fx.model.tooFew", "counted"),
        ("q.outside", "max"),
        ("q.hidden", "hidden"),
        ("t.topLevelOfThePackage", "go"),
        ("v.besideIt", "oneName"),
        ("w.inATest", "go"),
        ("imported.byName", "open"),
        ("imported.byAlias", "open"),
    ] {
        assert_binds_nothing(&engine, caller, function);
    }
    assert_eq!(
        assert_binds_nothing(&engine, "other.neither", "open"),
        Miss::Ambiguous
    );
}

const COMPANIONS: [(&str, &str); 10] = [
    (
        "m/Media.kt",
        r"package m

class Media {
  companion object {
    fun own(): Int = 1
  }

  class Builder
}

class Named {
  companion object Factory
}

object Single
",
    ),
    (
        "q/U.kt",
        r"package q

import m.Media
import m.Named
import m.Single
import lib.Arb

fun Media.Companion.made(): Int = 1

fun Named.Factory.built(): Int = 1

fun Media.parsed(): Int = 2

fun Media.Companion.parsed(): Int = 1

fun Media.Companion.own(): Int = 2

fun Media.Builder.made(): Int = 3

fun Single.alone(): Int = 1

fun Arb.Companion.either(): Int = 1

fun Other.Companion.either(): Int = 1

fun unnamed() = Media.made()

fun negated() = !Media. /* the class */ made()

fun qualified() = m.Media.made()

fun named() = Named.built()

fun twin() = Media.parsed()

fun value(media: Media) = media.parsed()

fun shadowed(Media: Media) = Media.parsed()

fun member() = Media.own()

fun single() = Single.alone()

fun outside() = Arb.either()

fun controlUnnamed() = Media.Companion.made()

fun controlNamed() = Named.Factory.built()

fun Media.Builder.started(): Int = 1

fun ofABuilder() = Media.started()

fun Named.declaredOnTheClass(): Int = 1

fun ofTheClassAlone() = Named.declaredOnTheClass()
",
    ),
    (
        "r/V.kt",
        r"package r

import m.*
import q.made

fun starred() = Media.made()
",
    ),
    (
        "s/W.kt",
        r"package s

import m.Media

class Media

fun unseen() = Media.made()
",
    ),
    (
        "bar/Media.kt",
        "package bar\n\nclass Media {\n  companion object\n}\n",
    ),
    (
        "foo/bar/Media.kt",
        "package foo.bar\n\nclass Media {\n  companion object\n}\n",
    ),
    (
        "one/X.kt",
        r"package one

import bar.Media

fun Media.Companion.drawn(): Int = 1

fun Media.Companion.printed(): Int = 1
",
    ),
    (
        "two/X.kt",
        r"package two

import foo.bar.Media


fun Media.Companion.drawn(): Int = 2
",
    ),
    (
        "t/X.kt",
        r"package t

import one.drawn
import one.printed
import two.drawn

fun longer() = foo.bar.Media.drawn()

fun shorter() = bar.Media.drawn()

fun ofTheOther() = foo.bar.Media.printed()
",
    ),
    (
        "q/Members.kt",
        r"package q

import m.Media

class OfTheClass {
  fun Media.made(): Int = 4

  fun topLevel() = Media.made()

  fun value(media: Media) = media.made()
}

class OfTheCompanion {
  fun Media.Companion.made(): Int = 5

  fun Media.Companion.own(): Int = 6

  fun member() = Media.made()

  fun ownMember() = Media.own()
}
",
    ),
];

#[test]
fn a_call_on_the_name_of_a_class_binds_an_extension_of_its_companion_object() {
    let (_tree, engine) = build(&COMPANIONS);

    for (caller, name, line, tier) in [
        ("q.controlUnnamed", "q.made", 8, 80),
        ("q.controlNamed", "q.built", 10, 80),
        ("q.unnamed", "q.made", 8, 80),
        ("q.negated", "q.made", 8, 80),
        ("q.qualified", "q.made", 8, 80),
        ("q.named", "q.built", 10, 80),
        ("q.twin", "q.parsed", 14, 80),
        ("q.value", "q.parsed", 12, 80),
        ("q.shadowed", "q.parsed", 12, 80),
        ("q.member", "m.Media.own", 5, 85),
        ("q.single", "q.alone", 20, 80),
        ("q.outside", "q.either", 22, 80),
        ("q.ofTheClassAlone", "q.declaredOnTheClass", 54, 80),
        ("r.starred", "q.made", 8, 70),
        ("t.longer", "two.drawn", 6, 70),
        ("t.shorter", "one.drawn", 5, 70),
        ("q.OfTheClass.topLevel", "q.made", 8, 75),
        ("q.OfTheClass.value", "q.OfTheClass.made", 6, 80),
        ("q.OfTheCompanion.member", "q.OfTheCompanion.made", 14, 80),
        ("q.OfTheCompanion.ownMember", "m.Media.own", 5, 85),
    ] {
        let target = (name.to_owned(), line, tier);
        assert_eq!(callees(&engine, caller), [target], "{caller}");
    }
    for (caller, function) in [
        ("s.unseen", "made"),
        ("q.ofABuilder", "started"),
        ("t.ofTheOther", "printed"),
    ] {
        assert_binds_nothing(&engine, caller, function);
    }
}

const ALIASES: [(&str, &str); 9] = [
    (
        "p/Lens.kt",
        r"package p

class PLens<S, T> {
  fun get(): Int = 1; var depth: Int = 2

  companion object {
    fun make(): Int = 2
  }
}

typealias Lens<S> = PLens<S, S>

typealias Twice<S> = Lens<S>

typealias Outside = lib.Lens

typealias Action = () -> Int

typealias One = Two

typealias Two = One

fun PLens<Int, Int>.size(): Int = 3

fun Lens<Int>.width(): Int = this.get()

fun PLens.Companion.token(): Int = 4

fun Outside.far(): Int = 5

fun Outside.bare() = read()

fun Reader.read(): Int = 6

fun Action.run(): Int = 7

class Reader
",
    ),
    (
        "p/Prism.kt",
        r"package p

interface PSetter {
  companion object {
    fun every(): Int = 1
  }
}

interface PPrism : PSetter {
  companion object
}

typealias Prism = PPrism

fun PPrism.Companion.every(): Int = 2

fun everyOfTheAlias() = Prism.every()

fun everyOfTheClass() = PPrism.every()

fun everyOfTheTypeAbove() = PSetter.every()
",
    ),
    (
        "p/Clock.kt",
        "package p\n\nexpect class Clock {\n  fun tick(): Int\n}\n",
    ),
    (
        "p/ClockJvm.kt",
        "package p\n\nactual typealias Clock = java.time.Clock\n",
    ),
    (
        "q/Calls.kt",
        r"package q

import p.Action
import p.Clock
import p.Lens
import p.Lens as Renamed
import p.One
import p.Outside
import p.PLens
import p.Twice
import p.far
import p.run
import p.size
import p.token
import p.width

fun member(lens: Lens<Int>) = lens.get()

fun controlMember(lens: PLens<Int, Int>) = lens.get()

fun extension(lens: Lens<Int>) = lens.size()

fun controlExtension(lens: PLens<Int, Int>) = lens.size()

fun companionMember() = Lens.make()

fun controlCompanionMember() = PLens.make()

fun companionExtension() = Lens.token()

fun controlCompanionExtension() = PLens.token()

fun twice(lens: Twice<Int>) = lens.get()

fun renamed(lens: Renamed<Int>) = lens.get()

fun ofTheAlias(lens: Lens<Int>) = lens.width()

fun ofTheAliasOnTheClass(lens: PLens<Int, Int>) = lens.width()

fun outsideMember(lens: Outside) = lens.get()

fun outsideExtension(lens: Outside) = lens.size()

fun outsideOwnExtension(lens: Outside) = lens.far()

fun ofAFunction(action: Action) = action.run()

fun inACircle(one: One) = one.get()

fun expected(clock: Clock) = clock.tick()

open class Holder(val lens: Lens<Int>)

fun read(lens: Lens<Int>) = lens.depth

fun controlRead(lens: PLens<Int, Int>) = lens.depth
",
    ),
    (
        "r/Starred.kt",
        r"package r

import p.*

fun member(lens: Lens<Int>) = lens.get()

fun controlMember(lens: PLens<Int, Int>) = lens.get()

fun Lens<Int>.height(): Int = 1

fun companionExtension() = Lens.token()

fun controlCompanionExtension() = PLens.token()
",
    ),
    (
        "s/Near.kt",
        r"package s

import p.PLens
import q.Holder
import r.height

class Lens {
  fun get(): Int = 8
}

fun ofItsPackage(lens: Lens) = lens.get()

fun ofAStarredAlias(lens: PLens<Int, Int>) = lens.height()

class Held : Holder() {
  fun field() = lens.get()
}
",
    ),
    (
        "u/Imported.kt",
        r"package u

import far.Lens
import p.PLens

fun Lens.beside() = shown()

fun PLens<Int, Int>.shown(): Int = 9
",
    ),
    (
        "t/Chained.kt",
        r"package t

import r.*
import p.*

typealias Local = PLens<Int, Int>

fun throughAStar(lens: Local) = lens.get()

typealias Reader = PLens<Int, Int>

fun ofItsFile(reader: Reader) = reader.get()
",
    ),
];

#[test]
fn a_receiver_named_as_a_type_alias_binds_as_the_type_the_alias_stands_for() {
    let (_tree, engine) = build(&ALIASES);

    assert_binds_as(
        &engine,
        &[
            ("q.member", "q.controlMember", 4),
            ("q.extension", "q.controlExtension", 23),
            ("q.companionMember", "q.controlCompanionMember", 7),
            ("q.companionExtension", "q.controlCompanionExtension", 27),
            ("q.twice", "q.controlMember", 4),
            ("q.renamed", "q.controlMember", 4),
            ("r.member", "r.controlMember", 4),
            ("r.companionExtension", "r.controlCompanionExtension", 27),
        ],
    );
    for (caller, name, line, tier) in [
        ("q.controlMember", "p.PLens.get", 4, 85),
        ("q.controlExtension", "p.size", 23, 70),
        ("q.controlCompanionMember", "p.PLens.make", 7, 85),
        ("q.ofTheAlias", "p.width", 25, 70),
        ("q.ofTheAliasOnTheClass", "p.width", 25, 70),
        ("q.outsideOwnExtension", "p.far", 29, 70),
        ("q.ofAFunction", "p.run", 35, 70),
        ("q.expected", "p.Clock.tick", 4, 85),
        ("p.width", "p.PLens.get", 4, 85),
        ("s.ofItsPackage", "s.Lens.get", 8, 85),
        ("s.ofAStarredAlias", "r.height", 9, 70),
        ("s.Held.field", "p.PLens.get", 4, 85),
        ("t.throughAStar", "p.PLens.get", 4, 85),
        ("t.ofItsFile", "p.PLens.get", 4, 85),
        ("p.everyOfTheAlias", "p.every", 15, 80),
        ("p.everyOfTheClass", "p.every", 15, 80),
        ("p.everyOfTheTypeAbove", "p.PSetter.Companion.every", 5, 85),
    ] {
        let target = (name.to_owned(), line, tier);
        assert_eq!(callees(&engine, caller), [target], "{caller}");
    }
    for (caller, function) in [
        ("q.outsideMember", "get"),
        ("q.outsideExtension", "size"),
        ("q.inACircle", "get"),
        ("p.bare", "read"),
        ("u.beside", "shown"),
    ] {
        assert_binds_nothing(&engine, caller, function);
    }
    assert_eq!(
        users(&engine, "p.PLens.depth", Access::Read),
        ["q.read", "q.controlRead"]
    );
}

#[test]
fn a_call_through_a_type_alias_reaches_the_overrides_that_one_on_its_type_does() {
    let (_tree, engine) = build(&[(
        "p/Codec.kt",
        r"package p

interface Codec<A, B> {
  fun code(): Int
}

typealias Flipped<A, B> = Codec<B, A>

class TextInt : Codec<String, Int> {
  override fun code(): Int = 1
}

fun aliased(codec: Flipped<Int, String>) = codec.code()
",
    )]);

    assert_eq!(
        callees(&engine, "p.aliased"),
        [
            ("p.Codec.code".to_owned(), 4, 85),
            ("p.TextInt.code".to_owned(), 10, 85),
        ]
    );
}

#[test]
fn a_value_of_a_library_type_is_none_of_a_class_that_has_its_last_name() {
    let (_tree, engine) = build(&[(
        "p/Record.kt",
        r"package p

import lib.Record as External

class Record

typealias Remote = External

fun Record.save(): Int = 1

fun control(record: Record) = record.save()

fun ofTheAlias(record: Remote) = record.save()

fun ofTheLibrary(record: External) = record.save()
",
    )]);

    assert_eq!(
        callees(&engine, "p.control"),
        [("p.save".to_owned(), 9, 80)]
    );
    for caller in ["p.ofTheAlias", "p.ofTheLibrary"] {
        assert_binds_nothing(&engine, caller, "save");
    }
}

#[test]
fn a_call_on_a_value_of_a_library_type_may_run_an_extension_of_another_library_type() {
    let (_tree, engine) = build(&[
        (
            "p/Excluded.kt",
            r"package p

import lib.Declaration
import lib.NamedFunction
import lib.tree.Visitor
import other.Listener

class Kept

fun Declaration.excluded(): Int = 1

fun Kept.kept(): Int = 2

fun Listener.heard(): Int = 3

class Owner {
  fun heard(): Int = 4
}

fun below(function: NamedFunction) = function.excluded()

fun nested(system: Declaration.System) = system.excluded()

fun control(declaration: Declaration) = declaration.excluded()

fun ofTheTree(kept: Kept) = kept.excluded()

fun aboveIsOfTheTree(function: NamedFunction) = function.kept()

fun ofAnotherPackage(visitor: Visitor) = visitor.heard()

fun ofItsOwnPackage(missing: Missing) = missing.heard()

fun Absent.absent(): Int = 5

fun bothOfItsOwnPackage(missing: Missing) = missing.absent()

fun Declaration.shared(): Int = 6

fun Listener.shared(): Int = 7

fun ofBothPackages(function: NamedFunction) = function.shared()
",
        ),
        (
            "q/Star.kt",
            r"package q

import lib.*
import p.excluded

fun starred(function: NamedFunction) = function.excluded()
",
        ),
    ]);

    for (caller, name, line, tier) in [
        ("p.below", "p.excluded", 10, 15),
        ("p.nested", "p.excluded", 10, 15),
        ("p.control", "p.excluded", 10, 80),
        ("q.starred", "p.excluded", 10, 15),
        ("p.ofBothPackages", "p.shared", 38, 15),
    ] {
        let target = (name.to_owned(), line, tier);
        assert_eq!(callees(&engine, caller), [target], "{caller}");
    }
    for (caller, function, miss) in [
        ("p.ofTheTree", "excluded", Miss::NotAdmitted),
        ("p.aboveIsOfTheTree", "kept", Miss::NotAdmitted),
        ("p.ofAnotherPackage", "heard", Miss::Ambiguous),
        ("p.ofItsOwnPackage", "heard", Miss::Ambiguous),
        ("p.bothOfItsOwnPackage", "absent", Miss::Ambiguous),
    ] {
        assert_eq!(
            assert_binds_nothing(&engine, caller, function),
            miss,
            "{caller}"
        );
    }
    assert_eq!(
        may_reach(&engine, "p.heard"),
        ["p.ofAnotherPackage", "p.ofItsOwnPackage"]
    );
    assert_eq!(may_reach(&engine, "p.Owner.heard"), [] as [&str; 0]);
    assert_eq!(may_reach(&engine, "p.kept"), [] as [&str; 0]);
}

#[test]
fn an_ambiguous_call_that_runs_no_extension_counts_for_the_members_of_its_name() {
    const BASE: &str = "package p\n\nopen class Base(val x: Int) {\n  constructor() : this(1)\n}\n";
    let (_tree, engine) = build(&[
        (
            "p/First.java",
            "package p;\npublic class First { public int touched() { return 1; } }\n",
        ),
        (
            "p/Second.java",
            "package p;\npublic class Second { public int touched() { return 2; } }\n",
        ),
        (
            "p/Touched.kt",
            "package p\n\nimport lib.Parent\n\nfun Parent.touched(): Int = 3\n",
        ),
        (
            "p/Caller.java",
            r"package p;
import lib.Child;
import other.*;
public class Caller {
  int direct(Child child) { return child.touched(); }
  int starred(Input input) { return input.touched(); }
  int chained(Child child) { return child.other().touched(); }
}
",
        ),
        ("r/Input.kt", "package r\n\ntypealias Input = lib.Source\n"),
        (
            "q/Starred.kt",
            "package q\n\nimport other.*\n\nfun starred(input: Input) = input.touched()\n",
        ),
        ("jvm/Base.kt", BASE),
        ("js/Base.kt", BASE),
        (
            "q/Derived.kt",
            "package q\n\nimport p.Base\n\nclass Derived : Base()\n",
        ),
    ]);

    assert_eq!(
        may_reach(&engine, "p.First.touched"),
        ["p.Caller.starred", "p.Caller.chained", "q.starred"]
    );
    assert_eq!(may_reach(&engine, "p.touched"), [] as [&str; 0]);
    assert_eq!(may_reach(&engine, "p.Base.Base"), ["q.Derived"]);
}

#[test]
fn a_private_definition_answers_the_calls_of_its_own_file_alone() {
    let (_tree, engine) = build(&[
        (
            "p/Private.kt",
            r"package p

import lib.Child
import lib.Parent

open class Kept

private fun Parent.hidden(): Int = 1

private typealias Short = Kept

private class Guarded : Kept()

class Made private constructor()

fun Kept.kept(): Int = 2

fun Made.made(): Int = 3

fun ownGuess(child: Child) = child.hidden()

fun ownAlias(short: Short) = short.kept()
",
        ),
        (
            "p/Calls.kt",
            r"package p

import lib.*
import lib.Child
import lib.Parent
import other.Listener

fun exact(parent: Parent) = parent.hidden()

fun below(child: Child) = child.hidden()

fun ofAnotherPackage(listener: Listener) = listener.hidden()

fun ofTheAlias(short: Short) = short.kept()

fun ofTheClass(guarded: Guarded) = guarded.kept()

fun ofAPrivateConstructor(made: Made) = made.made()
",
        ),
        (
            "p/Other.kt",
            "package p\n\nclass Other\n\nprivate typealias Short = Other\n\nfun Other.kept(): Int = 4\n",
        ),
        ("q/Made.kt", "package q\n\nclass Made\n"),
    ]);

    for (caller, name, line, tier) in [
        ("p.ownGuess", "p.hidden", 8, 15),
        ("p.ownAlias", "p.kept", 16, 80),
        ("p.ofAPrivateConstructor", "p.made", 18, 75),
    ] {
        let target = (name.to_owned(), line, tier);
        assert_eq!(callees(&engine, caller), [target], "{caller}");
    }
    for (caller, function, why) in [
        ("p.exact", "hidden", Miss::NotAdmitted),
        ("p.below", "hidden", Miss::NotAdmitted),
        ("p.ofAnotherPackage", "hidden", Miss::NotAdmitted),
        ("p.ofTheAlias", "kept", Miss::Ambiguous),
        ("p.ofTheClass", "kept", Miss::Ambiguous),
    ] {
        let miss = assert_binds_nothing(&engine, caller, function);
        assert_eq!(miss, why, "{caller}");
    }
    assert_eq!(may_reach(&engine, "p.hidden"), [] as [&str; 0]);
}

#[test]
fn a_use_of_an_imported_property_lists_under_it_in_a_file_of_any_name() {
    let (_tree, engine) = build(&[
        (
            "app/codes/Tables.kt",
            "package app.codes\n\nconst val LIMIT = 1\n\nfun decoded() = 1\n",
        ),
        (
            "app/User.kt",
            "package app\n\nimport app.codes.LIMIT\nimport app.codes.decoded\n\n\
             fun run() = decoded() + LIMIT\n",
        ),
    ]);

    assert_eq!(users(&engine, "app.codes.LIMIT", Access::Read), ["app.run"]);
}

#[test]
fn a_java_use_of_an_imported_kotlin_class_lists_under_it_in_a_file_of_any_name() {
    let (_tree, engine) = build(&[
        (
            "app/kit/Timeout.kt",
            "package app.kit\n\nclass Timeout\n\nclass Queue\n",
        ),
        (
            "app/User.java",
            "package app;\n\nimport app.kit.Queue;\nimport app.kit.Timeout;\n\nclass User {\n  Timeout timeout;\n\n  \
             boolean run(Object o) {\n    return o instanceof Queue;\n  }\n}\n",
        ),
    ]);

    assert_eq!(
        users(&engine, "app.kit.Queue", Access::Type),
        ["app.User.run"]
    );
}
