//! A Kotlin call on a value binds an extension function that a class declares as its member only where a value in
//! scope declares or inherits it (Kotlin specification `overload-resolution.md`:186-208).
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};

const HELPERS: &str = r#"package p

class Note(val text: String)

open class Helper {
  fun String.shown(): String = this

  fun Note.title(): String = text

  fun inside(text: String): String = text.shown()

  fun unknown(texts: List<String>): String = texts.first().shown()

  inner class Part {
    fun nested(text: String): String = text.shown()
  }
}

class Below : Helper() {
  fun inherited(text: String): String = text.shown()
}

object Tools {
  fun String.cut(): String = trim()

  class Item {
    fun own(text: String): String = text.cut()
  }
}

class Holder {
  fun held(text: String): String = text.marked()

  companion object {
    fun String.marked(): String = this
  }
}

class Other {
  fun Int.shown(): String = toString()
}

fun scoped(helper: Helper, text: String): String = with(helper) { text.shown() }

fun Helper.extended(text: String): String = text.shown()

fun Note.title(): String = "none"

fun outside(note: Note): String = note.title()

fun dispatched(helper: Helper, note: Note): String = with(helper) { note.title() }
"#;

const WORDS: &str = r"package p

class Word {
  fun shown(): String = String()
}

fun Word.spoken(): String = String()

open class Speaker {
  fun Word.shown(): String = String()

  fun Word.spoken(): String = String()

  infix fun Word.beside(other: Word): Word = other

  fun String.doubled(): String = this

  fun Int.doubled(): Int = this

  fun member(word: Word): String = word.shown()

  fun quiet(): String = String()

  fun itself(): String = this.quiet()

  fun ahead(word: Word): String = word.spoken()

  fun infixed(word: Word): Word = word beside word

  fun tied(texts: List<String>): String = texts.first().doubled()

  fun Word.again(): String = this.spoken()

  class Nested {
    fun instance(text: String): String = text.doubled()

    fun apart(word: Word): String = word.spoken()

    fun shared(word: Word): String = word.whole()
  }

  companion object {
    fun Word.whole(): String = String()

    fun Speaker.quiet(): String = String()
  }
}

fun Speaker.extended(word: Word): String = word.whole()

class Loud : Speaker() {
  fun Word.spoken(): String = String()

  fun nearest(word: Word): String = word.spoken()

  fun inherited(word: Word): String = word.whole()
}

interface Quiet {
  companion object {
    fun Word.hushed(): String = String()
  }
}

class Whisper : Quiet {
  fun none(word: Word): String = word.hushed()
}

class Counts {
  private fun Word.toLong(): Long = 0

  fun Word.toShort(): Short = 0
}
";

const ELSEWHERE: &str = r"package q

import p.Counts
import p.Word

fun known(word: Word): Long = word.toLong()

fun unknown(words: List<Word>): Long = words.first().toLong()

fun private(words: List<Word>): Long = run { words.first().toLong() }

fun lambda(counts: Counts, words: List<Word>): Short = with(counts) { words.first().toShort() }
";

const PRIVATE: &str = r"package p

open class Base {
  private fun String.ext(): String = this

  internal fun String.near(): String = this

  fun inside(text: String): String = text.ext()

  inner class Inner {
    fun inner(text: String): String = text.ext()
  }

  class Nested {
    fun Base.nested(text: String): String = text.ext()

    fun lambda(base: Base, text: String): String = base.run { text.ext() }
  }

  companion object {
    private fun String.shared(): String = this

    fun Base.beside(text: String): String = text.ext()
  }

  fun companion(text: String): String = text.shared()
}

class Child : Base() {
  fun own(text: String): String = text.ext()

  fun unseen(texts: List<String>): String = run { texts.first().ext() }

  fun companion(text: String): String = text.shared()

  fun seen(text: String): String = text.near()
}

fun Base.outside(text: String): String = text.ext()
";

const IMPORTING: &str = r"package q

import p.Holder.Companion.marked
import p.Tools.cut

fun String.cut(): String = this

class Scissors {
  fun Int.cut(): Int = this

  fun Int.marked(): Int = this
}

class Knife {
  fun String.cut(): String = this

  fun nearer(text: String): String = text.cut()
}

fun companion(text: String): String = text.marked()

fun unknown(texts: List<String>): String = texts.first().marked()

fun ahead(text: String): String = text.cut()
";

/// What each of `callers` calls among the definitions of `files`, with the confidence of each.
fn callees<const N: usize>(files: &[(&str, &str)], callers: [&str; N]) -> [Vec<(String, u8)>; N] {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, text) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, text).expect("the file is written");
    }
    let languages = kartta_languages::select(["kotlin"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    let (_, graph) = (outcome.engine)
        .graph_of(files[0].0)
        .expect("Kotlin claims the file");
    callers.map(|caller| {
        let walk = graph
            .callees(caller, Limits::new(1))
            .expect("the caller is defined");
        (walk.reached.iter())
            .map(|reached| (reached.symbol.qualified_name.to_owned(), reached.confidence))
            .collect()
    })
}

fn one(callee: &str, confidence: u8) -> Vec<(String, u8)> {
    vec![(callee.to_owned(), confidence)]
}

#[test]
fn a_call_on_a_value_binds_the_extension_that_a_value_in_scope_declares() {
    let bound = callees(
        &[("p/Helpers.kt", HELPERS)],
        [
            "p.Helper.inside",
            "p.Helper.unknown",
            "p.Helper.Part.nested",
            "p.Below.inherited",
            "p.Tools.Item.own",
            "p.Holder.held",
            "p.scoped",
            "p.extended",
            "p.outside",
            "p.dispatched",
        ],
    );

    assert_eq!(
        bound,
        [
            one("p.Helper.shown", 80),
            one("p.Helper.shown", 70),
            one("p.Helper.shown", 80),
            one("p.Helper.shown", 80),
            one("p.Tools.cut", 80),
            one("p.Holder.Companion.marked", 80),
            one("p.Helper.shown", 15),
            one("p.Helper.shown", 80),
            one("p.title", 80),
            one("p.Helper.title", 80),
        ]
    );
}

#[test]
fn a_member_extension_comes_after_a_member_of_the_value_s_type_and_ahead_of_a_top_level_one() {
    let bound = callees(
        &[("p/Words.kt", WORDS)],
        [
            "p.Speaker.member",
            "p.Speaker.itself",
            "p.Speaker.ahead",
            "p.Speaker.infixed",
            "p.Speaker.tied",
            "p.Speaker.again",
            "p.Loud.nearest",
        ],
    );

    assert_eq!(
        bound,
        [
            one("p.Word.shown", 85),
            one("p.Speaker.quiet", 80),
            one("p.Speaker.spoken", 80),
            one("p.Speaker.beside", 80),
            one("p.Speaker.doubled", 70),
            one("p.Speaker.spoken", 80),
            one("p.Loud.spoken", 80),
        ]
    );
}

#[test]
fn a_nested_class_and_an_heir_reach_the_companion_of_a_class_and_no_instance_and_no_interface_s() {
    let bound = callees(
        &[("p/Words.kt", WORDS)],
        [
            "p.Speaker.Nested.instance",
            "p.Speaker.Nested.apart",
            "p.Speaker.Nested.shared",
            "p.Loud.inherited",
            "p.Whisper.none",
            "p.extended",
        ],
    );

    assert_eq!(
        bound,
        [
            Vec::new(),
            one("p.spoken", 80),
            one("p.Speaker.Companion.whole", 80),
            one("p.Speaker.Companion.whole", 80),
            Vec::new(),
            Vec::new(),
        ]
    );
}

#[test]
fn a_private_member_extension_binds_only_in_the_code_of_its_class() {
    let bound = callees(
        &[("p/Base.kt", PRIVATE)],
        [
            "p.Base.inside",
            "p.Base.Inner.inner",
            "p.Base.Nested.nested",
            "p.Base.Nested.lambda",
            "p.Base.Companion.beside",
            "p.Base.companion",
            "p.Child.own",
            "p.Child.unseen",
            "p.Child.companion",
            "p.Child.seen",
            "p.outside",
        ],
    );

    assert_eq!(
        bound,
        [
            one("p.Base.ext", 80),
            one("p.Base.ext", 80),
            one("p.Base.ext", 80),
            one("p.Base.ext", 15),
            one("p.Base.ext", 80),
            one("p.Base.Companion.shared", 80),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            one("p.Base.near", 80),
            Vec::new(),
        ]
    );
}

#[test]
fn a_call_that_no_value_in_scope_offers_the_extension_binds_it_only_in_a_lambda_that_may_reach_it()
{
    let bound = callees(
        &[("p/Words.kt", WORDS), ("q/Elsewhere.kt", ELSEWHERE)],
        ["q.known", "q.unknown", "q.private", "q.lambda"],
    );

    assert_eq!(
        bound,
        [
            Vec::new(),
            Vec::new(),
            Vec::new(),
            one("p.Counts.toShort", 60),
        ]
    );
}

#[test]
fn a_call_binds_the_member_extension_its_file_imports_behind_one_in_scope_and_ahead_of_its_package_s()
 {
    let bound = callees(
        &[("p/Helpers.kt", HELPERS), ("q/Importing.kt", IMPORTING)],
        ["q.companion", "q.unknown", "q.ahead", "q.Knife.nearer"],
    );

    assert_eq!(
        bound,
        [
            one("p.Holder.Companion.marked", 70),
            one("p.Holder.Companion.marked", 70),
            one("p.Tools.cut", 70),
            one("q.Knife.cut", 80),
        ]
    );
}
