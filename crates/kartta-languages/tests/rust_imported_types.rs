//! Which of several Rust types of one name a call's receiver reaches: the one the file's `use`, or the path the type is
//! written through, names, followed through the re-exports of the module it reaches, and never a namesake's member. An
//! item two globs bring is one item.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Selector, SiteQuery, confidence};
use tempfile::TempDir;

const MANIFEST: (&str, &str) = (
    "Cargo.toml",
    "[package]\nname = \"app\"\nversion = \"0.1.0\"\n",
);

const CONFIG: &str = "pub struct Config;

impl Config {
    pub fn new() -> Config {
        Config
    }

    pub fn load(&self) {}
}
";

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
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

/// The definitions whose bodies call the definition of `name` in `path` through its owner or an import, one entry for
/// each call.
fn callers(engine: &Engine, name: &str, path: &str) -> Vec<String> {
    let (_, graph) = engine.graph_of(path).expect("Rust claims the file");
    let references = graph
        .references(Selector::new(name, Some(path)), SiteQuery::new(usize::MAX))
        .expect("the name is defined");
    (references.sites.iter())
        .filter(|site| site.call && site.confidence >= confidence::RECEIVER)
        .map(|site| site.site_of.qualified_name.to_owned())
        .collect()
}

#[test]
fn a_call_on_an_imported_type_binds_that_type_s_member_and_not_a_namesake_s() {
    let (_tree, engine) = build(&[
        MANIFEST,
        (
            "src/lib.rs",
            "pub mod a;\npub mod b;\npub mod first;\npub mod second;\n",
        ),
        ("src/a.rs", CONFIG),
        ("src/b.rs", CONFIG),
        (
            "src/first.rs",
            "use crate::a::Config;\n\npub fn first() {\n    Config::new();\n}\n",
        ),
        (
            "src/second.rs",
            "use crate::b::Config;

pub struct Holder {
    config: Config,
}

impl Holder {
    pub fn on_a_field(&self) {
        self.config.load();
    }
}

pub fn on_a_path() {
    Config::new();
}

pub fn on_a_parameter(config: &Config) {
    config.load();
}

pub fn on_a_local() {
    let config = Config::new();
    config.load();
}
",
        ),
    ]);

    assert_eq!(
        callers(&engine, "new", "src/b.rs"),
        ["on_a_path", "on_a_local"]
    );
    assert_eq!(
        callers(&engine, "load", "src/b.rs"),
        ["Holder::on_a_field", "on_a_parameter", "on_a_local"]
    );
    assert_eq!(callers(&engine, "new", "src/a.rs"), ["first"]);
    assert_eq!(callers(&engine, "load", "src/a.rs"), [""; 0]);
}

/// The callers of `Semaphore::close` in the module that declares the struct, then of the trait's in the other one,
/// where the root of the crate that holds both reads `reexports`.
fn semaphore_callers(reexports: &str) -> [Vec<String>; 2] {
    let root = format!("mod batch;\nmod api;\nmod facade;\n\n{reexports}");
    let (_tree, engine) = build(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
        ("crates/sync/Cargo.toml", "[package]\nname = \"sync\"\n"),
        ("crates/sync/src/lib.rs", &root),
        (
            "crates/sync/src/api.rs",
            "pub(crate) trait Semaphore {\n    fn close(&self);\n}\n\npub struct Permit;\n",
        ),
        ("crates/sync/src/facade.rs", "pub use crate::batch::*;\n"),
        (
            "crates/sync/src/batch.rs",
            "pub struct Semaphore;\n\nimpl Semaphore {\n    pub fn close(&self) {}\n}\n",
        ),
        (
            "crates/app/Cargo.toml",
            "[package]\nname = \"app\"\n\n[dependencies]\nsync = { path = \"../sync\" }\n",
        ),
        (
            "crates/app/src/lib.rs",
            "use sync::Semaphore;

pub struct Rx {
    semaphore: Semaphore,
}

impl Rx {
    pub fn on_a_field(&self) {
        self.semaphore.close();
    }
}

pub fn on_a_parameter(semaphore: &Semaphore) {
    semaphore.close();
}
",
        ),
    ]);
    ["crates/sync/src/batch.rs", "crates/sync/src/api.rs"]
        .map(|path| callers(&engine, "close", path))
}

#[test]
fn a_type_imported_through_a_re_export_or_a_glob_re_export_binds_its_own_member() {
    let own = vec!["Rx::on_a_field".to_owned(), "on_a_parameter".to_owned()];

    assert_eq!(
        semaphore_callers("pub use batch::Semaphore;\n"),
        [own.clone(), vec![]]
    );
    assert_eq!(
        semaphore_callers("pub use batch::*;\n"),
        [own.clone(), vec![]]
    );
    assert_eq!(
        semaphore_callers("pub use api::*;\npub use batch::Semaphore;\n"),
        [own.clone(), vec![]]
    );
    assert_eq!(
        semaphore_callers("pub use facade::Semaphore;\n"),
        [own.clone(), vec![]]
    );
    assert_eq!(
        semaphore_callers("pub use batch::*;\npub use facade::*;\n"),
        [own, vec![]]
    );
}

#[test]
fn a_type_two_globs_of_a_module_bring_under_one_name_is_read_as_neither() {
    for reexports in [
        "pub use batch::*;\npub use api::*;\n",
        "pub use api::*;\npub use batch::*;\n",
    ] {
        assert_eq!(
            semaphore_callers(reexports),
            [
                vec![],
                vec!["Rx::on_a_field".to_owned(), "on_a_parameter".to_owned()]
            ]
        );
    }
}

#[test]
fn an_item_two_globs_of_a_file_bring_is_that_item() {
    let (_tree, engine) = build(&[
        MANIFEST,
        ("src/lib.rs", "pub mod a;\npub mod b;\n"),
        ("src/a.rs", "pub fn align() {}\n"),
        (
            "src/b.rs",
            "mod helpers;
mod regs;

pub use helpers::*;
pub use regs::*;

pub fn run() {
    align();
}
",
        ),
        ("src/b/helpers.rs", "pub fn align() {}\n"),
        (
            "src/b/regs.rs",
            "use super::align;\n\npub fn aligned() {\n    align();\n}\n",
        ),
    ]);

    assert_eq!(
        callers(&engine, "align", "src/b/helpers.rs"),
        ["aligned", "run"]
    );
    assert_eq!(callers(&engine, "align", "src/a.rs"), [""; 0]);
}

#[test]
fn a_type_no_module_of_a_cycle_of_globs_declares_keeps_the_namesake() {
    let (_tree, engine) = build(&[
        MANIFEST,
        ("src/lib.rs", "pub mod a;\npub mod b;\npub mod user;\n"),
        ("src/a.rs", CONFIG),
        ("src/b.rs", "mod inner;\n\npub use inner::*;\n"),
        ("src/b/inner.rs", "use super::*;\n\nmade!(Config);\n"),
        (
            "src/user.rs",
            "use crate::b::Config;\n\npub fn run(config: &Config) {\n    config.load();\n}\n",
        ),
    ]);

    assert_eq!(callers(&engine, "load", "src/a.rs"), ["run"]);
}

#[test]
fn a_member_an_imported_type_lacks_binds_no_namesake_s_through_its_owner() {
    let (_tree, engine) = build(&[
        MANIFEST,
        ("src/lib.rs", "pub mod a;\npub mod b;\npub mod user;\n"),
        ("src/a.rs", CONFIG),
        ("src/b.rs", "pub struct Config;\n"),
        (
            "src/user.rs",
            "use crate::b::Config;\n\npub fn run(config: &Config) {\n    config.load();\n}\n",
        ),
    ]);

    assert_eq!(callers(&engine, "load", "src/a.rs"), [""; 0]);
}

#[test]
fn a_call_on_an_imported_type_binds_no_function_of_the_module_that_declares_it() {
    let (_tree, engine) = build(&[
        MANIFEST,
        ("src/lib.rs", "pub mod b;\npub mod user;\n"),
        ("src/b.rs", "pub struct Config;\n\npub fn load() {}\n"),
        (
            "src/user.rs",
            "use crate::b::Config;\n\npub fn run() {\n    Config::load();\n}\n",
        ),
    ]);

    assert_eq!(callers(&engine, "load", "src/b.rs"), [""; 0]);
}

#[test]
fn a_member_whose_file_names_its_type_through_a_glob_stays_one_of_the_imported_type() {
    let (_tree, engine) = build(&[
        MANIFEST,
        ("src/lib.rs", "pub mod a;\npub mod b;\npub mod user;\n"),
        ("src/a.rs", CONFIG),
        ("src/b.rs", "mod load;\n\npub struct Config;\n"),
        (
            "src/b/load.rs",
            "use super::*;\n\nimpl Config {\n    pub fn load(&self) {}\n}\n",
        ),
        (
            "src/user.rs",
            "use crate::b::Config;\n\npub fn run(config: &Config) {\n    config.load();\n}\n",
        ),
    ]);

    assert_eq!(callers(&engine, "load", "src/b/load.rs"), ["run"]);
}

#[test]
fn a_member_whose_impl_spells_its_type_through_a_path_is_one_of_the_imported_type() {
    let (_tree, engine) = build(&[
        MANIFEST,
        (
            "src/lib.rs",
            "pub mod a;\npub mod b;\npub mod load;\npub mod user;\n",
        ),
        ("src/a.rs", CONFIG),
        ("src/b.rs", "pub struct Config;\n"),
        (
            "src/load.rs",
            "use crate::b;\n\nimpl b::Config {\n    pub fn load(&self) {}\n}\n",
        ),
        (
            "src/user.rs",
            "use crate::b::Config;\n\npub fn run(config: &Config) {\n    config.load();\n}\n",
        ),
    ]);

    assert_eq!(callers(&engine, "load", "src/load.rs"), ["run"]);
    assert_eq!(callers(&engine, "load", "src/a.rs"), [""; 0]);
}

#[test]
fn a_member_whose_file_reaches_another_type_through_a_glob_is_none_of_the_imported_type() {
    let member = "use super::*;\n\nimpl Config {\n    pub fn load(&self) {}\n}\n";
    let (_tree, engine) = build(&[
        MANIFEST,
        ("src/lib.rs", "pub mod a;\npub mod b;\n"),
        ("src/a.rs", "mod load;\nmod user;\n\npub struct Config;\n"),
        ("src/a/load.rs", member),
        (
            "src/a/user.rs",
            "use crate::b::Config;\n\npub fn run(config: &Config) {\n    config.load();\n}\n",
        ),
        ("src/b.rs", "mod load;\n\npub struct Config;\n"),
        ("src/b/load.rs", member),
    ]);

    assert_eq!(callers(&engine, "load", "src/b/load.rs"), ["run"]);
    assert_eq!(callers(&engine, "load", "src/a/load.rs"), [""; 0]);
}

#[test]
fn a_returned_type_s_member_in_an_impl_of_a_path_comes_before_a_namesake_s() {
    let (_tree, engine) = build(&[
        MANIFEST,
        (
            "src/lib.rs",
            "pub mod a;\npub mod b;\npub mod holder;\npub mod load;\npub mod user;\n",
        ),
        ("src/a.rs", CONFIG),
        ("src/b.rs", "pub struct Config;\n"),
        (
            "src/load.rs",
            "use crate::b;\n\nimpl b::Config {\n    pub fn load(&self) {}\n}\n",
        ),
        (
            "src/holder.rs",
            "use crate::b::Config;

pub struct Holder;

impl Holder {
    pub fn config(&self) -> Config {
        Config
    }
}
",
        ),
        (
            "src/user.rs",
            "use crate::holder::Holder;\n\npub fn run(holder: &Holder) {\n    holder.config().load();\n}\n",
        ),
    ]);

    assert_eq!(callers(&engine, "load", "src/load.rs"), ["run"]);
    assert_eq!(callers(&engine, "load", "src/a.rs"), [""; 0]);
}

#[test]
fn a_type_that_only_a_block_imports_is_not_the_one_a_receiver_outside_the_block_means() {
    for outside in [
        "pub fn run(config: &Config) {\n    config.load();\n}\n",
        "pub fn run() {\n    Config::load(&Config);\n}\n",
    ] {
        let user = format!(
            "use crate::a::*;\n\n{outside}\npub fn inner() {{\n    use crate::b::Config;\n}}\n"
        );
        let (_tree, engine) = build(&[
            MANIFEST,
            ("src/lib.rs", "pub mod a;\npub mod b;\npub mod user;\n"),
            ("src/a.rs", CONFIG),
            ("src/b.rs", CONFIG),
            ("src/user.rs", &user),
        ]);

        assert_eq!(callers(&engine, "load", "src/a.rs"), ["run"]);
        assert_eq!(callers(&engine, "load", "src/b.rs"), [""; 0]);
    }
}

#[test]
fn a_declared_type_written_through_a_path_binds_the_member_of_the_type_it_reaches() {
    let (_tree, engine) = build(&[
        MANIFEST,
        ("src/lib.rs", "pub mod a;\npub mod b;\npub mod user;\n"),
        ("src/a.rs", CONFIG),
        ("src/b.rs", CONFIG),
        (
            "src/user.rs",
            "pub fn run(config: &crate::b::Config) {\n    config.load();\n}\n",
        ),
    ]);

    assert_eq!(callers(&engine, "load", "src/b.rs"), ["run"]);
    assert_eq!(callers(&engine, "load", "src/a.rs"), [""; 0]);
}

#[test]
fn a_type_written_through_a_path_alone_is_the_one_the_path_names_beside_a_glob() {
    let (_tree, engine) = build(&[
        MANIFEST,
        ("src/lib.rs", "pub mod a;\npub mod b;\npub mod user;\n"),
        ("src/a.rs", CONFIG),
        ("src/b.rs", CONFIG),
        (
            "src/user.rs",
            "use crate::a::*;

pub fn run(config: &crate::b::Config) {
    config.load();
}
",
        ),
    ]);

    assert_eq!(callers(&engine, "load", "src/a.rs"), [""; 0]);
    assert_eq!(callers(&engine, "load", "src/b.rs"), ["run"]);
}

#[test]
fn a_path_to_a_namesake_does_not_name_the_type_a_glob_brings() {
    let (_tree, engine) = build(&[
        MANIFEST,
        ("src/lib.rs", "pub mod a;\npub mod b;\npub mod user;\n"),
        ("src/a.rs", CONFIG),
        ("src/b.rs", CONFIG),
        (
            "src/user.rs",
            "use crate::a::*;

pub fn run(config: &Config) {
    config.load();
}

pub fn other(_: &crate::b::Config) {
    crate::b::Config::new();
}
",
        ),
    ]);

    assert_eq!(callers(&engine, "load", "src/a.rs"), ["run"]);
    assert_eq!(callers(&engine, "load", "src/b.rs"), [""; 0]);
}

#[test]
fn a_renamed_type_beside_an_import_of_its_namesake_reaches_its_own_member() {
    let (_tree, engine) = build(&[
        MANIFEST,
        ("src/lib.rs", "pub mod a;\npub mod b;\npub mod user;\n"),
        ("src/a.rs", CONFIG),
        ("src/b.rs", CONFIG),
        (
            "src/user.rs",
            "use crate::a::Config;
use crate::b::Config as Other;

pub fn plain(config: &Config) {
    config.load();
}

pub fn renamed(other: &Other) {
    other.load();
}
",
        ),
    ]);

    assert_eq!(callers(&engine, "load", "src/a.rs"), ["plain"]);
    assert_eq!(callers(&engine, "load", "src/b.rs"), ["renamed"]);
}

#[test]
fn an_imported_alias_reaches_the_member_of_the_type_it_names() {
    let (_tree, engine) = build(&[
        MANIFEST,
        ("src/lib.rs", "pub mod a;\npub mod b;\npub mod user;\n"),
        ("src/a.rs", "pub type Config = crate::b::Config;\n"),
        ("src/b.rs", CONFIG),
        (
            "src/user.rs",
            "use crate::a::Config;\n\npub fn run(config: &Config) {\n    config.load();\n}\n",
        ),
    ]);

    assert_eq!(callers(&engine, "load", "src/b.rs"), ["run"]);
}

#[test]
fn a_path_to_a_namesake_of_a_type_the_file_declares_reaches_the_namesake_s_member() {
    let (_tree, engine) = build(&[
        MANIFEST,
        (
            "src/lib.rs",
            "mod a;\n\npub struct Config;\n\npub fn run() {\n    a::Config::new();\n}\n",
        ),
        ("src/a.rs", CONFIG),
    ]);

    assert_eq!(callers(&engine, "new", "src/a.rs"), ["run"]);
}

#[test]
fn a_type_a_call_returns_or_a_field_holds_is_read_through_the_file_that_declares_it() {
    let (_tree, engine) = build(&[
        MANIFEST,
        (
            "src/lib.rs",
            "pub mod a;\npub mod b;\npub mod service;\npub mod user;\n",
        ),
        ("src/a.rs", CONFIG),
        ("src/b.rs", CONFIG),
        (
            "src/service.rs",
            "use crate::b::Config;

pub struct Service {
    pub config: Config,
}

impl Service {
    pub fn config(&self) -> Config {
        Config::new()
    }
}
",
        ),
        (
            "src/user.rs",
            "use crate::a::Config;
use crate::service::Service;

impl Service {
    fn on_a_field(&self) {
        self.config.load();
    }
}

pub fn on_a_result(service: &Service) {
    service.config().load();
}

pub fn plain(config: &Config) {
    config.load();
}
",
        ),
    ]);

    assert_eq!(
        callers(&engine, "load", "src/b.rs"),
        ["Service::on_a_field", "on_a_result"]
    );
    assert_eq!(callers(&engine, "load", "src/a.rs"), ["plain"]);
}
#[test]
fn a_returned_type_that_lacks_the_member_keeps_the_namesakes_of_a_type_a_glob_brings() {
    let (_tree, engine) = build(&[
        MANIFEST,
        ("src/lib.rs", "pub mod a;\npub mod b;\npub mod user;\n"),
        (
            "src/a.rs",
            "pub struct Config;

impl Config {
    pub fn copied(&self) -> Config {
        Config
    }
}
",
        ),
        (
            "src/b.rs",
            "pub struct Config;

impl Config {
    pub fn copied(&self) -> Config {
        Config
    }

    pub fn store(&self) {}
}
",
        ),
        (
            "src/user.rs",
            "use crate::b::*;\n\npub fn run(config: &Config) {\n    config.copied().store();\n}\n",
        ),
    ]);

    assert_eq!(callers(&engine, "store", "src/b.rs"), ["run"]);
}
