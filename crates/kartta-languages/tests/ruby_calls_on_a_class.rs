//! What a Ruby call on a class binds where the class declares only an instance method of the name: the own method of a
//! class above it, else nothing where the runtime gives every class a method of the name, else the instance method,
//! which a class's own `method_missing` can run. A call in a type's body keeps the instance method, as a block there
//! often runs on an instance.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine};
use tempfile::TempDir;

fn build(source: &str) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("source.rb"), source).expect("the file is written");
    let languages = kartta_languages::select(["ruby"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

/// A call's callee as written, and the definition it binds with its confidence.
type Binding<'e> = (&'e str, Option<(&'e str, u8)>);

/// Each call `caller` makes on a receiver the source names, in the order of the lines.
fn bindings<'e>(engine: &'e Engine, caller: &str) -> Vec<Binding<'e>> {
    let (_, graph) = engine.graph_of("source.rb").expect("Ruby claims the file");
    let mut calls = graph.call_sites("source.rb").expect("the file is held");
    calls.sort_by_key(|call| call.line);
    (calls.into_iter())
        .filter(|call| {
            call.caller.qualified_name == caller
                && call.receiver.is_some_and(|receiver| !receiver.is_empty())
        })
        .map(|call| {
            let bound = call.binding.ok();
            (
                call.callee,
                bound.map(|(callee, confidence)| (callee.qualified_name, confidence)),
            )
        })
        .collect()
}

#[test]
fn a_method_the_runtime_gives_every_class_answers_ahead_of_an_instance_method() {
    let (_tree, engine) = build(
        "class Foo\n  def name\n  end\n\n  def new\n  end\n\n  def inspect\n  end\n\n  \
         def self.on_self\n    self.name\n  end\n\n  def self.on_an_instance\n    new.name\n  end\nend\n\n\
         class Kid < Foo\nend\n\n\
         class Bar\n  def name\n  end\n\n  def self.name\n  end\nend\n\n\
         class User\n  def self.on_constant\n    Foo.name\n    Foo.new\n  end\n\n  \
         def self.on_a_subclass\n    Kid.inspect\n  end\n\n  \
         def self.on_a_class_with_its_own\n    Bar.name\n  end\nend\n",
    );

    assert_eq!(bindings(&engine, "Foo.on_self"), [("name", None)]);
    assert_eq!(
        bindings(&engine, "Foo.on_an_instance"),
        [("name", Some(("Foo#name", 85)))]
    );
    assert_eq!(
        bindings(&engine, "User.on_constant"),
        [("name", None), ("new", None)]
    );
    assert_eq!(bindings(&engine, "User.on_a_subclass"), [("inspect", None)]);
    assert_eq!(
        bindings(&engine, "User.on_a_class_with_its_own"),
        [("name", Some(("Bar.name", 85)))]
    );
}

#[test]
fn a_method_every_class_has_answers_on_the_class_of_a_module_s_instance() {
    let (_tree, engine) = build(
        "module Labelled\n  def label\n    self.class.name\n  end\nend\n\n\
         class Foo\n  include Labelled\n\n  def name\n  end\nend\n",
    );

    let (_, graph) = engine.graph_of("source.rb").expect("Ruby claims the file");
    let calls = graph.call_sites("source.rb").expect("the file is held");
    let name = (calls.iter().find(|call| call.callee == "name")).expect("the call is recorded");
    assert_eq!(name.receiver, Some(""));
    assert!(name.binding.is_err());
}

#[test]
fn an_instance_method_a_class_s_method_missing_can_run_answers_unless_every_class_has_the_name() {
    let (_tree, engine) = build(
        "class Mailer\n  def self.method_missing(name)\n    new.public_send(name)\n  end\nend\n\n\
         class Greeter < Mailer\n  def welcome\n  end\n\n  def test\n  end\n\n  def name\n  end\nend\n\n\
         class User\n  def greet\n    Greeter.welcome\n    Greeter.test\n    Greeter.name\n  end\nend\n",
    );

    assert_eq!(
        bindings(&engine, "User#greet"),
        [
            ("welcome", Some(("Greeter#welcome", 85))),
            ("test", Some(("Greeter#test", 85))),
            ("name", None)
        ]
    );
}

#[test]
fn a_method_of_a_module_the_class_extends_answers_a_name_every_class_has() {
    let (_tree, engine) = build(
        "module Naming\n  def name\n  end\nend\n\n\
         class Part\n  extend Naming\nend\n\n\
         class User\n  def read\n    Part.name\n  end\nend\n",
    );

    assert_eq!(
        bindings(&engine, "User#read"),
        [("name", Some(("Naming#name", 80)))]
    );
}

#[test]
fn an_own_method_of_a_class_above_answers_ahead_of_the_class_s_instance_method() {
    let (_tree, engine) = build(
        "class Converter\n  def self.convert\n    new.convert\n  end\n\n  def self.name\n  end\nend\n\n\
         class Rounded < Converter\n  def convert\n  end\nend\n\n\
         class Money < Rounded\n  def convert\n  end\n\n  def name\n  end\n\n  \
         def self.on_self\n    self.convert\n  end\nend\n\n\
         class User\n  def pay\n    Money.convert\n    Money.name\n  end\nend\n",
    );

    assert_eq!(
        bindings(&engine, "User#pay"),
        [
            ("convert", Some(("Converter.convert", 85))),
            ("name", Some(("Converter.name", 85)))
        ]
    );
    assert_eq!(
        bindings(&engine, "Money.on_self"),
        [("convert", Some(("Converter.convert", 85)))]
    );
}

#[test]
fn an_own_method_of_an_included_module_is_none_of_the_class() {
    let (_tree, engine) = build(
        "module Tools\n  def self.build\n  end\nend\n\n\
         class Kit\n  include Tools\n\n  def build\n  end\nend\n\n\
         class User\n  def make\n    Kit.build\n  end\nend\n",
    );

    assert_eq!(
        bindings(&engine, "User#make"),
        [("build", Some(("Kit#build", 85)))]
    );
}

#[test]
fn a_call_in_a_type_s_body_keeps_the_instance_method() {
    let (_tree, engine) = build(
        "class Command\n  def self.perform\n  end\nend\n\n\
         class Suite < Command\n  define_method(:all) { perform(name) }\n\n  \
         def perform(folder)\n  end\n\n  def name\n  end\nend\n",
    );

    assert_eq!(
        bindings(&engine, "Suite"),
        [
            ("define_method", None),
            ("perform", Some(("Suite#perform", 85))),
            ("name", Some(("Suite#name", 85)))
        ]
    );
}
