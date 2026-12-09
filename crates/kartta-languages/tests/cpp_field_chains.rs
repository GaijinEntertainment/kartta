//! What a C++ call or use on a field reached through another field binds: the member of the class the last field is
//! declared as, found from the class the chain's first operand is declared as, and no namesake member of another class.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, SiteQuery};
use tempfile::TempDir;

const CHAINS: &str = "struct InA
{
\tint data;
\tint f();
};

struct InB
{
\tint data;
\tint f();
};

struct Out
{
\tInA value;
\tInA *ptr;
};

struct Deep
{
\tOut out;
};

struct Holder
{
\tOut out;
\tint viaOwnField() { return out.value.f() + out.value.data; }
\tint viaThis() { return this->out.value.f() + this->out.value.data; }
};

struct Many
{
\tOut outs[4];
};

typedef Out OutAlias;

struct Opaque
{
\tUnseen unseen;
};

struct Only
{
\tint count;
};

struct Known
{
\tint other;
};

struct HoldsKnown
{
\tKnown known;
};

struct Base
{
\tInA inherited;
};

struct Derived : Base
{
};

struct Wrapper
{
\tOutAlias aliased;
\tDerived derived;
};

int plainCall(Out o) { return o.value.f(); }
int plainUse(Out o) { return o.value.data; }
int viaPointer(Out *o) { return o->ptr->f() + o->ptr->data; }
int viaDeepChain(Deep d) { return d.out.value.f() + d.out.value.data; }
int viaElement(Many m) { return m.outs[1].value.f() + m.outs[1].value.data; }
int viaAlias(OutAlias o) { return o.value.f() + o.value.data; }
int direct(InA a) { return a.data + a.f(); }
int throughAnUnseenClass(Opaque o) { return o.unseen.count; }
int throughAClassWithoutTheField(HoldsKnown h) { return h.known.count; }
int viaAliasedField(Wrapper w) { return w.aliased.value.f() + w.aliased.value.data; }
int viaInheritedField(Wrapper w) { return w.derived.inherited.f() + w.derived.inherited.data; }
";

const NARROWED: &str = "struct Base
{
\tvirtual int f();
};

struct Middle : Base
{
};

struct Beside : Base
{
\tint f() override;
};

struct Below : Middle
{
\tint f() override;
};

struct HoldsMiddle
{
\tMiddle middle;
};

int viaChain(HoldsMiddle h) { return h.middle.f(); }
";

const INDEXED: &str = "struct Cell
{
\tint mLayer;
};

struct Other
{
\tint mLayer;
};

struct Grid
{
\tCell cells[4];
};

int viaIndexedField(Grid g, int i) { return g.cells[i].mLayer; }
";

const OWN: &str = "struct Lock
{
\tint held;
};

struct Other
{
\tint held;
};

struct Only
{
\tint count;
};

struct Known
{
\tint other;
};

Only global;

struct Cache
{
\tLock lock;
\tKnown known;
\tint bare() { return lock.held; }
\tint viaThis() { return this->lock.held; }
\tint viaGlobal() { return global.count; }
\tint viaFieldWithoutIt() { return known.count; }
};
";

const HLSL: &str = "struct RayState
{
\tfloat3 origin;
};

struct Other
{
\tfloat3 origin;
};

struct Runtime
{
\tuint tlas;
};

struct Only
{
\tint count;
};

struct Area
{
\tfloat x;
};

struct Meta
{
\tuint2 layerData;
};

Runtime g_runtime;

struct Traversal
{
\tRayState state;
\tfloat3 viaField() { return state.origin; }
\tuint viaGlobal() { return g_runtime.tlas; }
};

float3 viaLocal(Traversal t) { return t.state.origin; }
int viaUnseen(Unseen u) { return u.inner.count; }
int viaStructWithoutIt(Traversal t) { return t.state.count; }
float viaVector(Meta meta) { return meta.layerData.x; }
";

fn build() -> (TempDir, Engine) {
    build_of(CHAINS)
}

fn build_of(source: &str) -> (TempDir, Engine) {
    build_as(("a.cpp", "cpp"), source)
}

fn build_as((file, language): (&str, &str), source: &str) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join(file), source).expect("the file is written");
    let languages = kartta_languages::select(&[language]).expect("every name is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn callers(engine: &Engine, name: &str) -> Vec<String> {
    let (_, graph) = engine
        .graph_of("a.cpp")
        .expect("a language claims the file");
    let callers = graph
        .callers(name, Limits::new(1))
        .expect("the name is defined");
    let mut names: Vec<String> = (callers.reached.iter())
        .map(|reached| reached.symbol.qualified_name.to_owned())
        .collect();
    names.sort();
    names
}

fn users(engine: &Engine, name: &str) -> Vec<String> {
    users_in(engine, "a.cpp", name)
}

fn users_in(engine: &Engine, file: &str, name: &str) -> Vec<String> {
    let (_, graph) = engine.graph_of(file).expect("a language claims the file");
    let references = graph
        .references(name, SiteQuery::new(usize::MAX))
        .expect("the name selects a symbol");
    let mut names: Vec<String> = (references.sites.iter())
        .map(|site| site.site_of.qualified_name.to_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_call_on_a_field_of_a_field_binds_the_member_of_the_last_field_s_class() {
    let (_tree, engine) = build();

    assert_eq!(
        callers(&engine, "InA::f"),
        [
            "Holder::viaOwnField",
            "Holder::viaThis",
            "direct",
            "plainCall",
            "viaAlias",
            "viaAliasedField",
            "viaDeepChain",
            "viaElement",
            "viaInheritedField",
            "viaPointer"
        ]
    );
    assert_eq!(callers(&engine, "InB::f"), Vec::<String>::new());
}

#[test]
fn a_use_of_a_field_of_a_field_binds_the_field_of_the_last_field_s_class() {
    let (_tree, engine) = build();

    assert_eq!(
        users(&engine, "InA::data"),
        [
            "Holder::viaOwnField",
            "Holder::viaThis",
            "direct",
            "plainUse",
            "viaAlias",
            "viaAliasedField",
            "viaDeepChain",
            "viaElement",
            "viaInheritedField",
            "viaPointer"
        ]
    );
    assert_eq!(users(&engine, "InB::data"), Vec::<String>::new());
}

#[test]
fn a_use_through_a_chain_whose_last_class_gives_no_such_field_binds_as_on_a_value_of_no_class() {
    let (_tree, engine) = build();

    assert_eq!(
        users(&engine, "Only::count"),
        ["throughAClassWithoutTheField", "throughAnUnseenClass"]
    );
}

#[test]
fn a_use_on_an_element_of_a_field_binds_through_the_field_s_class() {
    let (_tree, engine) = build_of(INDEXED);

    assert_eq!(users(&engine, "Cell::mLayer"), ["viaIndexedField"]);
    assert_eq!(users(&engine, "Other::mLayer"), Vec::<String>::new());
}

#[test]
fn a_use_on_a_field_of_the_caller_s_class_binds_through_the_field_s_class_as_through_this() {
    let (_tree, engine) = build_of(OWN);

    assert_eq!(
        users(&engine, "Lock::held"),
        ["Cache::bare", "Cache::viaThis"]
    );
    assert_eq!(users(&engine, "Other::held"), Vec::<String>::new());
    assert_eq!(
        users(&engine, "Only::count"),
        ["Cache::viaFieldWithoutIt", "Cache::viaGlobal"],
        "a name no field of the caller's class answers, and a field whose class gives the use no member, bind the use \
         by its name"
    );
}

#[test]
fn an_hlsl_use_on_a_chain_of_fields_binds_through_the_last_field_s_struct_else_nothing() {
    let (_tree, engine) = build_as(("a.hlsl", "hlsl"), HLSL);

    assert_eq!(
        users_in(&engine, "a.hlsl", "RayState::origin"),
        ["Traversal::viaField", "viaLocal"]
    );
    assert_eq!(
        users_in(&engine, "a.hlsl", "Other::origin"),
        Vec::<String>::new()
    );
    assert_eq!(
        users_in(&engine, "a.hlsl", "Only::count"),
        Vec::<String>::new(),
        "a chain the graph cannot follow, or whose last struct holds no such field, binds nothing, as a call through \
         it does"
    );
    assert_eq!(
        users_in(&engine, "a.hlsl", "Area::x"),
        Vec::<String>::new(),
        "a vector reaches no struct, so another struct's field of the name is not the one read"
    );
    assert_eq!(
        users_in(&engine, "a.hlsl", "Runtime::tlas"),
        ["Traversal::viaGlobal"],
        "a global a method reads by a bare name is no field of the caller's struct, so the use binds by its name"
    );
}

#[test]
fn a_call_through_a_chain_reaches_only_the_overrides_its_last_class_can_run() {
    let (_tree, engine) = build_of(NARROWED);

    assert_eq!(callers(&engine, "Below::f"), ["viaChain"]);
    assert_eq!(callers(&engine, "Beside::f"), Vec::<String>::new());
}
