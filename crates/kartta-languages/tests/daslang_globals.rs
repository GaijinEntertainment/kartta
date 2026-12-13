//! Where a daslang global constant or variable is read and written: in its own module and in each module that
//! requires it, where no local, argument or field of the code around the name holds it first.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, SiteQuery};
use kartta_lang::Access;
use tempfile::TempDir;

const DEFS: (&str, &str) = (
    "defs.das",
    "options gen2\n\nmodule defs shared\n\nlet shared {\n  LIMIT = 100\n}\n\n\
     def limit_of() : int {\n  return LIMIT\n}\n",
);

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["daslang"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

/// Each site of `name` as `path` defines it: its holder, its line and how it touches the symbol.
fn sites<'e>(engine: &'e Engine, name: &str, path: &str) -> Vec<(&'e str, u32, Access)> {
    let (_, graph) = engine.graph_of(path).expect("daslang claims the file");
    let selector = kartta::Selector::new(name, Some(path));
    let references = graph
        .references(selector, SiteQuery::new(usize::MAX))
        .expect("the file defines the name");
    references
        .sites
        .iter()
        .map(|site| (site.site_of.name, site.line, site.access))
        .collect()
}

#[test]
fn a_global_constant_is_read_in_its_own_module_and_through_a_require() {
    let (_tree, engine) = build(&[
        DEFS,
        (
            "use.das",
            "options gen2\n\nrequire defs\n\ndef over(n : int) : bool {\n  return n > LIMIT\n}\n",
        ),
    ]);

    assert_eq!(
        sites(&engine, "LIMIT", "defs.das"),
        [("limit_of", 10, Access::Read), ("over", 6, Access::Read)]
    );
}

#[test]
fn a_global_variable_is_written_updated_and_read_through_its_module_s_name() {
    let (_tree, engine) = build(&[
        (
            "state.das",
            "options gen2\nmodule state\n\nvar {\n  counter : int\n}\n",
        ),
        (
            "tick.das",
            "options gen2\nrequire state\n\ndef tick() {\n  counter = 0\n  counter += 2\n  counter++\n  \
             print(\"{state::counter}\")\n  let seen = state::counter\n}\n",
        ),
    ]);

    assert_eq!(
        sites(&engine, "counter", "state.das"),
        [
            ("tick", 5, Access::Write),
            ("tick", 6, Access::Update),
            ("tick", 7, Access::Update),
            ("tick", 8, Access::Read),
            ("tick", 9, Access::Read),
        ]
    );
}

#[test]
fn a_local_an_argument_a_block_argument_or_a_loop_variable_holds_its_name_before_a_global() {
    let (_tree, engine) = build(&[(
        "scope.das",
        "options gen2\n\nlet {\n  size = 4\n}\n\n\
         def by_argument(size : int) : int {\n  return size\n}\n\n\
         def by_local() : int {\n  let size = 2\n  return size\n}\n\n\
         def by_loop() : int {\n  var total = 0\n  for (size in range(3)) {\n    total += size\n  }\n  \
         return total\n}\n\n\
         def by_block() {\n  each(items) $(size) {\n    print(\"{size}\")\n  }\n}\n\n\
         def after_block() : int {\n  if (true) {\n    let size = 1\n  }\n  return size\n}\n",
    )]);

    assert_eq!(
        sites(&engine, "size", "scope.das"),
        [("after_block", 34, Access::Read)]
    );
}

#[test]
fn a_field_of_the_method_s_class_holds_its_name_before_a_global() {
    let (_tree, engine) = build(&[(
        "unit.das",
        "options gen2\n\nvar {\n  health : int\n}\n\n\
         class Unit {\n  health : int\n  def heal() {\n    health += 1\n  }\n}\n\n\
         def heal_all() {\n  health += 1\n}\n",
    )]);

    assert_eq!(
        sites(&engine, "health", "unit.das"),
        [("heal_all", 15, Access::Update)]
    );
}

#[test]
fn a_name_its_file_does_not_reach_binds_no_global_of_a_file_that_requires_it() {
    let (_tree, engine) = build(&[
        (
            "base.das",
            "options gen2\nmodule base\n\nclass Base {\n  speed : float\n}\n",
        ),
        (
            "mover.das",
            "options gen2\nmodule mover\nrequire base\n\nclass Mover : Base {\n  def step() : float {\n    \
             return speed\n  }\n}\n",
        ),
        (
            "game.das",
            "options gen2\nrequire mover\n\nvar {\n  speed : float\n}\n",
        ),
    ]);

    assert_eq!(sites(&engine, "speed", "game.das"), []);
}
