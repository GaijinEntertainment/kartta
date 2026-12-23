//! What a Rust function read as a value through a `use` reaches: a name a `use` or a glob imports from another module
//! file binds that module's function, as a bare call of the name does, so the function leaves the dead list, while a
//! namesake no `use` names stays on it. A constant and a tuple struct's constructor bind the same way, and so does a
//! member read through a type another file declares.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Selector, SiteQuery};
use tempfile::TempDir;

const RENDER: &str = "mod calls;
mod other;

fn flat(signature: &str) -> String {
    signature.to_owned()
}
";

const CALLS: &str = "use super::flat;

pub fn sig(signature: Option<&str>) -> Option<String> {
    signature.map(flat)
}
";

const ORDER: &str = "pub fn by_name(a: &u8, b: &u8) -> std::cmp::Ordering {
    a.cmp(b)
}
";

const SORTING: &str = "use crate::order::*;

pub fn sort(items: &mut [u8]) {
    items.sort_by(by_name);
}

pub fn sort_by_path(items: &mut [u8]) {
    items.sort_by(crate::order::by_name);
}
";

const EXTRACT: &str = "mod walk;

pub fn extract(source: &[u8]) -> usize {
    apply(source, walk::raw_walk)
}

fn apply(source: &[u8], walk: fn(&[u8]) -> usize) -> usize {
    walk(source)
}
";

const WALK: &str = "pub(crate) fn raw_walk(source: &[u8]) -> usize {
    source.len()
}
";

const LIMITS: &str = "pub const LIMIT: usize = 4;

pub struct Wired(pub usize);
";

const CAPPED: &str = "use crate::limits::{LIMIT, Wired};

pub fn capped(size: usize) -> bool {
    size > LIMIT
}

pub fn wired(size: Option<usize>) -> Option<Wired> {
    size.map(Wired)
}
";

const OTHER: &str = "fn flat(signature: &str) -> String {
    signature.to_owned()
}
";

fn build() -> (TempDir, Engine) {
    build_of(&[
        (
            "Cargo.toml",
            "[package]\nname = \"reads\"\nversion = \"0.1.0\"\n",
        ),
        (
            "src/lib.rs",
            "pub mod capped;\npub mod extract;\npub mod limits;\npub mod order;\npub mod render;\npub mod sorting;\n",
        ),
        ("src/render.rs", RENDER),
        ("src/render/calls.rs", CALLS),
        ("src/order.rs", ORDER),
        ("src/sorting.rs", SORTING),
        ("src/limits.rs", LIMITS),
        ("src/capped.rs", CAPPED),
        ("src/extract.rs", EXTRACT),
        ("src/extract/walk.rs", WALK),
        ("src/render/other.rs", OTHER),
    ])
}

fn build_of(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["rust"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

/// Each site of the definition of `name` in `path`: its holder, its line and whether it is a call.
fn sites(engine: &Engine, name: &str, path: &str) -> Vec<(String, u32, bool)> {
    let (_, graph) = engine.graph_of("src/lib.rs").expect("Rust claims the file");
    let references = graph
        .references(Selector::new(name, Some(path)), SiteQuery::new(usize::MAX))
        .expect("the name is defined");
    references
        .sites
        .iter()
        .map(|site| (site.site_of.qualified_name.to_owned(), site.line, site.call))
        .collect()
}

fn dead(engine: &Engine) -> Vec<(String, String)> {
    let (_, graph) = engine.graph_of("src/lib.rs").expect("Rust claims the file");
    graph
        .dead_code(&[], None, 10)
        .found
        .iter()
        .map(|dead| {
            (
                dead.definition.file.to_owned(),
                dead.definition.qualified_name.to_owned(),
            )
        })
        .collect()
}

#[test]
fn a_function_a_use_imports_and_a_body_reads_as_a_value_is_a_use_of_it() {
    let (_tree, engine) = build();

    assert_eq!(
        sites(&engine, "flat", "src/render.rs"),
        [("sig".to_owned(), 4, false)]
    );
    assert_eq!(sites(&engine, "flat", "src/render/other.rs"), []);
}

#[test]
fn a_constant_or_a_constructor_a_use_imports_and_a_body_reads_as_a_value_is_a_use_of_it() {
    let (_tree, engine) = build();

    assert_eq!(
        sites(&engine, "LIMIT", "src/limits.rs"),
        [("capped".to_owned(), 4, false)]
    );
    assert_eq!(
        sites(&engine, "Wired", "src/limits.rs"),
        [("wired".to_owned(), 8, false)]
    );
}

#[test]
fn a_function_a_glob_imports_and_a_body_reads_as_a_value_is_a_use_of_it() {
    let (_tree, engine) = build();

    assert_eq!(
        sites(&engine, "by_name", "src/order.rs")[0],
        ("sort".to_owned(), 4, false)
    );
}

#[test]
fn a_function_a_path_through_a_module_names_as_a_value_is_a_use_of_it() {
    let (_tree, engine) = build();

    assert_eq!(
        sites(&engine, "by_name", "src/order.rs"),
        [
            ("sort".to_owned(), 4, false),
            ("sort_by_path".to_owned(), 8, false)
        ]
    );
    assert_eq!(
        sites(&engine, "raw_walk", "src/extract/walk.rs"),
        [("extract".to_owned(), 4, false)]
    );
}

#[test]
fn only_a_namesake_no_use_imports_reads_as_unused() {
    let (_tree, engine) = build();

    assert_eq!(
        dead(&engine),
        [
            ("src/capped.rs".to_owned(), "capped".to_owned()),
            ("src/capped.rs".to_owned(), "wired".to_owned()),
            ("src/extract.rs".to_owned(), "extract".to_owned()),
            ("src/render/calls.rs".to_owned(), "sig".to_owned()),
            ("src/render/other.rs".to_owned(), "flat".to_owned()),
            ("src/sorting.rs".to_owned(), "sort".to_owned()),
            ("src/sorting.rs".to_owned(), "sort_by_path".to_owned()),
        ]
    );
}

const MANIFEST: (&str, &str) = (
    "Cargo.toml",
    "[package]\nname = \"reads\"\nversion = \"0.1.0\"\n",
);

const CONFIG: &str = "pub struct Config(u8);

impl Config {
    pub const LIMIT: usize = 4;

    pub fn load(step: u8) -> Self {
        Self(step)
    }
}
";

/// The sites of `Config::load` in `src/a.rs`, beside a namesake in `src/b.rs` that none of them may reach, where
/// `src/lib.rs` holds `reader`.
fn sites_of_load(reader: &str) -> Vec<(String, u32, bool)> {
    let root = format!("pub mod a;\npub mod b;\n{reader}");
    let (_tree, engine) = build_of(&[
        MANIFEST,
        ("src/lib.rs", &root),
        ("src/a.rs", CONFIG),
        ("src/b.rs", CONFIG),
    ]);
    assert_eq!(sites(&engine, "load", "src/b.rs"), []);
    sites(&engine, "load", "src/a.rs")
}

fn read_in(holder: &str, line: u32) -> Vec<(String, u32, bool)> {
    vec![(holder.to_owned(), line, false)]
}

#[test]
fn a_member_read_through_an_imported_type_is_a_use_of_that_type_s_member() {
    assert_eq!(
        sites_of_load("use a::Config;\nfn f(x: Option<u8>) {\n    x.map(Config::load);\n}\n"),
        read_in("f", 5)
    );
    assert_eq!(
        sites_of_load(
            "use a::Config as Setup;\nfn f(x: Option<u8>) {\n    x.map(Setup::load);\n}\n"
        ),
        read_in("f", 5)
    );
}

#[test]
fn a_member_read_through_a_path_that_ends_at_a_type_is_a_use_of_it() {
    assert_eq!(
        sites_of_load("fn f(x: Option<u8>) {\n    x.map(crate::a::Config::load);\n}\n"),
        read_in("f", 4)
    );
}

#[test]
fn a_member_read_through_a_type_a_glob_brings_is_a_use_of_it() {
    assert_eq!(
        sites_of_load("use a::*;\nfn f(x: Option<u8>) {\n    x.map(Config::load);\n}\n"),
        read_in("f", 5)
    );
    assert_eq!(
        sites_of_load(
            "use a::*;\nfn f(x: Option<u8>, y: crate::b::Config) {\n    x.map(Config::load);\n}\n"
        ),
        read_in("f", 5),
        "a path to a namesake elsewhere in the file"
    );
}

#[test]
fn a_member_read_through_a_type_in_a_macro_s_arguments_is_a_use_of_it() {
    assert_eq!(
        sites_of_load(
            "use a::Config;\nfn f(x: Option<u8>) {\n    assert!(x.map(Config::load).is_some());\n}\n"
        ),
        read_in("f", 5)
    );
}

#[test]
fn a_member_read_through_a_type_imported_in_a_block_binds_only_in_that_block() {
    assert_eq!(
        sites_of_load(
            "fn f(x: Option<u8>) {\n    use crate::a::Config;\n    x.map(Config::load);\n}\n\
             fn g(x: Option<u8>) {\n    x.map(Config::load);\n}\n"
        ),
        read_in("f", 5)
    );
}

#[test]
fn a_member_read_through_a_type_the_tree_does_not_hold_is_no_use_of_a_namesake() {
    assert_eq!(
        sites_of_load("use std::a::Config;\nfn f(x: Option<u8>) {\n    x.map(Config::load);\n}\n"),
        []
    );
    assert_eq!(
        sites_of_load("use c::*;\nfn f(x: Option<u8>) {\n    x.map(Config::load);\n}\n"),
        []
    );
}

#[test]
fn a_member_read_through_a_type_no_use_shows_is_a_use_of_the_one_member_of_that_name() {
    let of = |also: &[(&str, &str)]| {
        let mut files = vec![
            MANIFEST,
            (
                "src/lib.rs",
                "mod io;\nmod other;\nuse crate::io::Config;\nfn f(x: Option<u8>) {\n    x.map(Config::load);\n}\n",
            ),
            (
                "src/io.rs",
                "mod config;\ncfg_net! {\n    pub use config::Config;\n}\n",
            ),
            ("src/io/config.rs", CONFIG),
        ];
        files.extend(also);
        let (_tree, engine) = build_of(&files);
        sites(&engine, "load", "src/io/config.rs")
    };

    assert_eq!(of(&[("src/other.rs", "")]), read_in("f", 5));
    assert_eq!(of(&[("src/other.rs", CONFIG)]), []);
}

#[test]
fn a_member_an_impl_in_another_file_holds_is_read_through_the_type_and_through_self() {
    let (_tree, engine) = build_of(&[
        MANIFEST,
        (
            "src/lib.rs",
            "mod load;
mod own;

pub struct Config(u8);

pub fn all(x: Option<u8>) -> Option<Config> {
    x.map(Config::load)
}

mod tests {
    use super::*;

    fn each(x: Option<u8>) {
        x.map(Config::load);
    }
}
",
        ),
        (
            "src/load.rs",
            "use super::Config;

impl Config {
    pub fn load(step: u8) -> Self {
        Self(step)
    }
}
",
        ),
        (
            "src/own.rs",
            "use super::Config;

impl Config {
    pub fn twice(x: Option<u8>) -> Option<Self> {
        x.map(Self::load)
    }
}
",
        ),
    ]);

    assert_eq!(
        sites(&engine, "load", "src/load.rs"),
        [
            ("all".to_owned(), 7, false),
            ("tests::each".to_owned(), 14, false),
            ("Config::twice".to_owned(), 5, false),
        ]
    );
}

#[test]
fn a_constant_read_through_an_imported_type_is_a_use_of_it() {
    let (_tree, engine) = build_of(&[
        MANIFEST,
        (
            "src/lib.rs",
            "pub mod a;\npub mod b;\nuse a::Config;\nfn f(size: usize) -> bool {\n    size > Config::LIMIT\n}\n",
        ),
        ("src/a.rs", CONFIG),
        ("src/b.rs", CONFIG),
    ]);

    assert_eq!(sites(&engine, "LIMIT", "src/a.rs"), read_in("f", 5));
    assert_eq!(sites(&engine, "LIMIT", "src/b.rs"), []);
}
