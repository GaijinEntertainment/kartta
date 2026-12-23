//! What a Rust method call binds where the caller's file shows the value to be of a type outside the tree: no member of
//! a type of the tree, and still a member of a trait of the tree.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, SymbolKind, Walk, confidence};
use tempfile::TempDir;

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

/// The walk over what the body of `caller` in `src/lib.rs` calls.
fn calls<'g>(engine: &'g Engine, caller: &str) -> Walk<'g> {
    let (_, graph) = engine.graph_of("src/lib.rs").expect("Rust claims the file");
    graph
        .callees(caller, Limits::new(1).with_unbound(8))
        .expect("the name is defined")
}

/// The methods the body of `caller` in `src/lib.rs` calls, itself among them, each with the call's confidence.
fn methods_called(engine: &Engine, caller: &str) -> Vec<(String, u8)> {
    let walk = calls(engine, caller);
    let others = (walk.reached.iter())
        .filter(|reached| reached.symbol.kind == SymbolKind::Method)
        .map(|reached| (reached.symbol.qualified_name.to_owned(), reached.confidence));
    let itself = (walk.self_call).map(|call| (caller.to_owned(), call.confidence));
    others.chain(itself).collect()
}

#[track_caller]
fn assert_binds_no_method(engine: &Engine, caller: &str, method: &str) {
    let walk = calls(engine, caller);

    assert_eq!(methods_called(engine, caller), [], "{caller}");
    assert!(
        (walk.unbound.iter()).any(|call| call.callee == method),
        "{caller} calls {method}"
    );
}

#[test]
fn a_call_on_a_field_declared_as_a_pointer_or_its_alias_binds_no_method_of_another_type() {
    let source = "type Ptr = *const u8;

pub struct File {
    name: Ptr,
    raw: *const u8,
}

impl File {
    pub fn unnamed(&self) -> bool {
        self.name.is_null()
    }

    pub fn unnamed_raw(&self) -> bool {
        self.raw.is_null()
    }
}

pub mod shapes {
    pub trait Unit {}
}

pub struct Unit;

impl Unit {
    pub fn is_null(&self) -> bool {
        true
    }
}
";
    let namesake = "pub trait Unit {}\n";
    let (_tree, engine) = build(&[("src/lib.rs", source), ("src/namesake.rs", namesake)]);

    assert_binds_no_method(&engine, "File::unnamed", "is_null");
    assert_binds_no_method(&engine, "File::unnamed_raw", "is_null");
}

#[test]
fn a_call_on_what_a_toolchain_enum_holds_binds_no_method_of_another_type() {
    let source = "use std::collections::BTreeMap;
use std::collections::btree_map::{Entry, VacantEntry};

pub struct Writer {
    items: BTreeMap<u32, u32>,
}

impl Writer {
    pub fn insert(&mut self, key: u32, value: u32) {
        self.items.insert(key, value);
    }
}

pub struct Batch {
    items: BTreeMap<u32, u32>,
}

impl Batch {
    pub fn append_let_else(&mut self, key: u32, value: u32) {
        let Entry::Vacant(slot) = self.items.entry(key) else {
            return;
        };
        slot.insert(value);
    }

    pub fn append_if_let(&mut self, key: u32, value: u32) {
        if let Entry::Vacant(slot) = self.items.entry(key) {
            slot.insert(value);
        }
    }

    pub fn append_typed(&mut self, key: u32, value: u32) {
        if let Entry::Vacant(entry) = self.items.entry(key) {
            let slot: VacantEntry<'_, u32, u32> = entry;
            slot.insert(value);
        }
    }

    pub fn append_param(slot: VacantEntry<'_, u32, u32>, value: u32) {
        slot.insert(value);
    }
}
";
    let (_tree, engine) = build(&[("src/lib.rs", source)]);

    for caller in [
        "Batch::append_let_else",
        "Batch::append_if_let",
        "Batch::append_typed",
        "Batch::append_param",
        "Writer::insert",
    ] {
        assert_binds_no_method(&engine, caller, "insert");
    }
}

#[test]
fn a_call_on_a_chain_from_another_crate_s_type_binds_no_method_of_a_type_in_its_file() {
    let source = "use rayon::{ThreadPool, ThreadPoolBuildError, ThreadPoolBuilder};

pub struct Index;

impl Index {
    pub fn build() -> Index {
        Index
    }

    pub fn named(&self) -> &Index {
        self
    }
}

fn thread_pool(threads: usize) -> Result<ThreadPool, ThreadPoolBuildError> {
    ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|index| format!(\"worker-{index}\"))
        .build()
}

fn rebuilt(index: &Index) {
    index.named().build();
}
";
    let (_tree, engine) = build(&[("src/lib.rs", source)]);

    assert_binds_no_method(&engine, "thread_pool", "build");
    assert_eq!(
        methods_called(&engine, "rebuilt"),
        [
            ("Index::build".to_owned(), confidence::RECEIVER),
            ("Index::named".to_owned(), confidence::RECEIVER),
        ]
    );
}

#[test]
fn a_call_on_a_value_from_outside_binds_a_member_of_a_trait_of_the_tree() {
    let source = "mod parted;
mod units;

use std::fs::File;

use parted::Parted;

type Ptr = *const u8;

pub trait Measured {
    fn total(&self) -> u64 {
        0
    }
}

impl Measured for File {}

impl Parted for File {
    fn part(&self) -> u64 {
        1
    }
}

fn measured(file: File) -> u64 {
    file.total()
}

fn first_part(file: File) -> u64 {
    file.part()
}

fn weighed(file: File) -> u64 {
    file.weigh()
}

pub trait Pointer {
    fn is_set(&self) -> bool;
}

impl Pointer for Ptr {
    fn is_set(&self) -> bool {
        true
    }
}

fn checked(ptr: Ptr) -> bool {
    ptr.is_set()
}
";
    let parted = "use crate::units::File;

pub trait Parted {
    fn part(&self) -> u64;
}

impl File {
    pub fn weigh(&self) -> u64 {
        2
    }
}
";
    let (_tree, engine) = build(&[
        ("src/lib.rs", source),
        ("src/parted.rs", parted),
        ("src/units.rs", "pub struct Measured;\n\npub struct File;\n"),
    ]);

    assert_eq!(
        methods_called(&engine, "measured"),
        [("Measured::total".to_owned(), confidence::SAME_FILE)]
    );
    assert_eq!(
        methods_called(&engine, "first_part"),
        [("File::part".to_owned(), confidence::SAME_FILE)]
    );
    assert_binds_no_method(&engine, "weighed", "weigh");
    assert_eq!(
        methods_called(&engine, "checked"),
        [("Ptr::is_set".to_owned(), confidence::RECEIVER)]
    );
}

#[test]
fn a_call_on_a_value_that_may_reach_a_type_of_the_tree_keeps_the_method_of_its_file() {
    let source = "use std::sync::MutexGuard;

pub struct Unit;

impl Unit {
    pub fn frob(&self) {}
}

pub enum Entry {
    Vacant(Unit),
}

type Held = Unit;

fn guarded(guard: MutexGuard<'_, Unit>) {
    guard.frob();
}

fn handed_back(rows: &slab::Slab<Unit>) {
    rows.get(0).frob();
}

fn held(entry: Entry) {
    match entry {
        Entry::Vacant(unit) => unit.frob(),
    }
}

fn aliased(held: Held) {
    held.frob();
}
";
    let (_tree, engine) = build(&[("src/lib.rs", source)]);

    for caller in ["guarded", "handed_back", "held", "aliased"] {
        assert_eq!(
            methods_called(&engine, caller),
            [("Unit::frob".to_owned(), confidence::SAME_FILE)],
            "{caller}"
        );
    }
}

#[test]
fn a_call_on_an_alias_another_file_declares_binds_no_method_of_the_caller_s_file() {
    let (_tree, engine) = build(&[
        (
            "src/lib.rs",
            "mod ids;

use ids::Id;

pub struct Unit;

impl Unit {
    pub fn frob(&self) {}

    pub fn index(&self, id: Id) -> usize {
        id.index()
    }
}

fn aliased(id: Id) {
    id.frob();
}
",
        ),
        (
            "src/ids.rs",
            "pub type Id = arena::Id<u32>;

pub enum Key {
    Id(Id),
}
",
        ),
    ]);

    assert_binds_no_method(&engine, "aliased", "frob");
    assert_binds_no_method(&engine, "Unit::index", "index");
}
