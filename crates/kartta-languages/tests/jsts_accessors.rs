//! A member read of a TypeScript or JavaScript getter calls the getter, and a member write of a setter calls the
//! setter, as ECMAScript's `[[Get]]` and `[[Set]]` run a property's accessors; a read of a field or of a method stays a
//! use.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Graph, Limits, Selector, SiteQuery};
use tempfile::TempDir;

const BOX: &str = "class Box {
  constructor(start) {
    this.start = start;
  }
  get index() {
    return this.start;
  }
  set index(value) {
    this.start = value;
  }
  size() {
    return 1;
  }
  line() {
    return this.index + this.size();
  }
  move(to) {
    this.index = to;
  }
  bump() {
    this.index++;
  }
  pass() {
    return this.size;
  }
}

class Only {
  get total() {
    return 2;
  }
}

export function where(box) {
  return box.line();
}

export function total() {
  const held = new Only();
  held.total = 3;
  return held.total;
}

class Other {
  set total(value) {
    this.kept = value;
  }
}
";

const GAUGE: &str = "class Gauge {
  private level = 0;
  public get reading(): number {
    return this.level;
  }
  public set reading(value: number) {
    this.level = value;
  }
  raise(): void {
    this.reading += 1;
  }
}
";

const LITERAL: &str = "export function early() {
  return box.index;
}

export const box = {
  get index() {
    return 1;
  },
  set index(value) {
    this.kept = value;
  },
  size() {
    return 2;
  },
};

const other = {
  get index() {
    return 3;
  },
};

export function move() {
  box.index = 3;
}

export function bump() {
  box.index++;
}

export function local() {
  const held = {
    get total() {
      return 4;
    },
  };
  return held.total + other.index;
}

export function value() {
  return box.size;
}

export function rewrite() {
  other.index = 4;
}
";

fn build() -> (TempDir, Engine) {
    build_one("box.js", BOX, "javascript")
}

fn build_one(name: &str, source: &str, language: &str) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join(name), source).expect("the file is written");
    let languages = kartta_languages::select([language]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

const fn at(name: &str, line: u32) -> Selector<'_> {
    Selector::new(name, Some("box.js")).with_line(Some(line))
}

fn callees(graph: &Graph, name: &str) -> Vec<(String, u32)> {
    let walk = graph
        .callees(name, Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| {
            (
                reached.symbol.qualified_name.to_owned(),
                reached.symbol.line,
            )
        })
        .collect()
}

fn callers(graph: &Graph, selector: Selector<'_>) -> (Vec<String>, usize) {
    let walk = graph
        .callers(selector, Limits::new(1))
        .expect("the name is defined");
    let names = (walk.reached.iter())
        .map(|reached| reached.symbol.qualified_name.to_owned())
        .collect();
    (names, walk.value_reads)
}

fn references(graph: &Graph, selector: Selector<'_>) -> Vec<(String, u32, &'static str)> {
    let answer = graph
        .references(selector, SiteQuery::new(10))
        .expect("the name is defined");
    (answer.sites.iter())
        .map(|site| {
            (
                site.site_of.qualified_name.to_owned(),
                site.line,
                site.access.label(),
            )
        })
        .collect()
}

#[test]
fn a_read_calls_the_getter_a_write_the_setter_and_an_update_both() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("box.js")
        .expect("JavaScript claims the file");

    assert_eq!(
        callees(graph, "Box.line"),
        [("Box.index".to_owned(), 5), ("Box.size".to_owned(), 11)],
        "this.index reads the property, so it runs the getter"
    );
    assert_eq!(
        callees(graph, "Box.move"),
        [("Box.index".to_owned(), 8)],
        "this.index = to writes the property, so it runs the setter"
    );
    assert_eq!(
        callees(graph, "Box.bump"),
        [("Box.index".to_owned(), 5), ("Box.index".to_owned(), 8)],
        "this.index++ reads the property and writes it back"
    );
    assert_eq!(
        callers(graph, at("Box.index", 5)),
        (vec!["Box.line".to_owned(), "Box.bump".to_owned()], 0),
        "the getter's readers call it, and no read takes it as a value"
    );
    assert_eq!(
        callers(graph, at("Box.index", 8)),
        (vec!["Box.move".to_owned(), "Box.bump".to_owned()], 0),
        "the setter's writers call it"
    );
}

#[test]
fn a_typescript_update_calls_the_accessors_a_modifier_and_a_return_type_surround() {
    let (_tree, engine) = build_one("gauge.ts", GAUGE, "typescript");
    let (_, graph) = engine
        .graph_of("gauge.ts")
        .expect("TypeScript claims the file");

    assert_eq!(
        callees(graph, "Gauge.raise"),
        [
            ("Gauge.reading".to_owned(), 3),
            ("Gauge.reading".to_owned(), 6)
        ],
        "this.reading += 1 reads the property through public get and writes it through public set"
    );
}

#[test]
fn a_read_on_a_constructed_value_calls_its_getter_and_a_write_with_no_setter_calls_nothing() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("box.js")
        .expect("JavaScript claims the file");

    assert_eq!(
        callers(graph, "Only.total".into()),
        (vec!["total".to_owned()], 0),
        "held.total reads the getter of the class new Only() makes"
    );
    assert_eq!(
        callees(graph, "total"),
        [("Only".to_owned(), 28), ("Only.total".to_owned(), 29)],
        "the write held.total = 3 runs no setter, since Only declares none, whatever setter Other declares"
    );
}

#[test]
fn a_use_of_a_value_an_object_literal_initializes_calls_the_accessor_of_that_literal_it_runs() {
    let (_tree, engine) = build_one("box.js", LITERAL, "javascript");
    let (_, graph) = engine
        .graph_of("box.js")
        .expect("JavaScript claims the file");

    assert_eq!(
        callees(graph, "early"),
        [("index".to_owned(), 6)],
        "box.index reads the literal's property, so it runs the getter, though the literal follows the read"
    );
    assert_eq!(
        callees(graph, "move"),
        [("index".to_owned(), 9)],
        "box.index = 3 writes the property, so it runs the setter"
    );
    assert_eq!(
        callees(graph, "bump"),
        [("index".to_owned(), 6), ("index".to_owned(), 9)],
        "box.index++ reads the property and writes it back"
    );
    assert_eq!(
        callees(graph, "local"),
        [("index".to_owned(), 18), ("total".to_owned(), 33)],
        "each value runs the getter of the literal that initializes it, a body's own literal included"
    );
    assert_eq!(
        callees(graph, "value"),
        [],
        "box.size reads the method as a value, which runs nothing"
    );
    assert_eq!(
        callees(graph, "rewrite"),
        [],
        "other.index = 4 writes a property whose literal declares no setter, which runs nothing"
    );
}

#[test]
fn a_read_of_a_method_outside_a_call_stays_a_use_of_it_as_a_value() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("box.js")
        .expect("JavaScript claims the file");

    assert_eq!(
        callers(graph, "Box.size".into()),
        (vec!["Box.line".to_owned()], 1),
        "this.size in pass reads the method as a value, which runs nothing"
    );
}

#[test]
fn a_read_is_a_reference_of_the_getter_a_write_of_the_setter_and_an_update_of_both() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("box.js")
        .expect("JavaScript claims the file");

    assert_eq!(
        references(graph, at("Box.index", 5)),
        [
            ("Box.line".to_owned(), 15, "read"),
            ("Box.bump".to_owned(), 21, "update")
        ],
        "a read runs the getter, and this.index = to runs the setter alone"
    );
    assert_eq!(
        references(graph, at("Box.index", 8)),
        [
            ("Box.move".to_owned(), 18, "write"),
            ("Box.bump".to_owned(), 21, "update")
        ],
        "the setter is declared after the getter, and a write runs it"
    );
}

#[test]
fn a_write_of_a_property_with_no_setter_stays_a_reference_of_its_getter() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("box.js")
        .expect("JavaScript claims the file");

    assert_eq!(
        references(graph, "Only.total".into()),
        [
            ("total".to_owned(), 40, "write"),
            ("total".to_owned(), 41, "read")
        ],
        "held.total = 3 runs no accessor, so it stays a use of the one member it names"
    );
}
