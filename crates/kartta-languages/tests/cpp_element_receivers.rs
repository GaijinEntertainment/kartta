//! What a C++ call on an element of a local or a parameter binds: the member of the class its declaration hands back
//! through `[]`, as one on an element of a field does, and no namesake member of another class.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, SiteQuery};
use tempfile::TempDir;

const ELEMENTS: &str = "template <class T>
struct Tab
{
\tT &operator[](int i);
};

struct Obj
{
\tvoid tick();
};

struct Other
{
\tvoid tick();
};

struct Cache
{
\tTab<Obj> items;
\tvoid viaField(int i) { items[i].tick(); }
};

void viaLocal(int i)
{
\tTab<Obj> items;
\titems[i].tick();
}

void viaParameter(Tab<Obj> &items, int i)
{
\titems[i].tick();
}
";

const USES: &str = "struct Tracking
{
\tint mLayer;
};

struct Body
{
\tint mLayer;
};

struct Only
{
\tint count;
};

void inLambda(Tracking *items, int n)
{
\tconst Tracking *tracking = items;
\tauto less = [tracking](int a, int b) {
\t\tint left = tracking[a].mLayer;
\t\treturn left < tracking[b].mLayer;
\t};
\tless(0, n);
}

void direct(Tracking *items, int i)
{
\tconst Tracking *tracking = items;
\tint v = tracking[i].mLayer;
}

void throughAnUnseenClass(Unseen *items, int i)
{
\tint c = items[i].count;
}
";

const FIELDS: &str = "struct Tracking
{
\tint mLayer;
};

struct Body
{
\tint mLayer;
};

struct Only
{
\tint count;
};

struct Rows
{
\tTracking rows[4];
\tUnseen cells[4];
\tint own(int i) { return rows[i].mLayer + cells[i].count; }
};
";

fn build() -> (TempDir, Engine) {
    build_of(ELEMENTS)
}

fn build_of(source: &str) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("a.cpp"), source).expect("the file is written");
    let languages = kartta_languages::select(&["cpp"]).expect("every name is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn callees(engine: &Engine, name: &str) -> Vec<String> {
    let (_, graph) = engine
        .graph_of("a.cpp")
        .expect("a language claims the file");
    let callees = graph
        .callees(name, Limits::new(1))
        .expect("the name is defined");
    (callees.reached.iter())
        .map(|reached| reached.symbol.qualified_name.to_owned())
        .collect()
}

fn callers(engine: &Engine, name: &str) -> Vec<String> {
    let (_, graph) = engine
        .graph_of("a.cpp")
        .expect("a language claims the file");
    let callers = graph
        .callers(name, Limits::new(1))
        .expect("the name is defined");
    (callers.reached.iter())
        .map(|reached| reached.symbol.qualified_name.to_owned())
        .collect()
}

#[test]
fn a_call_on_an_element_of_a_local_or_a_parameter_binds_the_member_of_the_element_s_class() {
    let (_tree, engine) = build();

    for (caller, expected) in [
        ("Cache::viaField", &["Obj::tick"][..]),
        ("viaLocal", &["Tab", "Obj::tick"]),
        ("viaParameter", &["Obj::tick"]),
    ] {
        assert_eq!(callees(&engine, caller), expected, "{caller}");
    }
    assert_eq!(callers(&engine, "Other::tick"), Vec::<String>::new());
}

fn users(engine: &Engine, name: &str) -> Vec<(String, u32)> {
    let (_, graph) = engine
        .graph_of("a.cpp")
        .expect("a language claims the file");
    let references = graph
        .references(name, SiteQuery::new(usize::MAX))
        .expect("the name selects a symbol");
    let mut sites: Vec<(String, u32)> = (references.sites.iter())
        .map(|site| (site.site_of.qualified_name.to_owned(), site.line))
        .collect();
    sites.sort();
    sites
}

#[test]
fn a_use_on_an_element_of_a_local_or_a_parameter_binds_the_field_of_the_element_s_class() {
    let (_tree, engine) = build_of(USES);

    assert_eq!(
        users(&engine, "Tracking::mLayer"),
        [
            ("direct".to_owned(), 29),
            ("inLambda".to_owned(), 20),
            ("inLambda".to_owned(), 21)
        ]
    );
    assert_eq!(users(&engine, "Body::mLayer"), Vec::<(String, u32)>::new());
}

#[test]
fn a_use_on_an_element_whose_class_gives_no_such_field_binds_as_on_a_value_of_no_class() {
    let (_tree, engine) = build_of(USES);

    assert_eq!(
        users(&engine, "Only::count"),
        [("throughAnUnseenClass".to_owned(), 34)]
    );
}

#[test]
fn a_use_on_an_element_of_a_field_of_the_caller_s_class_binds_the_field_of_the_class_the_field_holds()
 {
    let (_tree, engine) = build_of(FIELDS);

    assert_eq!(
        users(&engine, "Tracking::mLayer"),
        [("Rows::own".to_owned(), 20)]
    );
    assert_eq!(users(&engine, "Body::mLayer"), Vec::<(String, u32)>::new());
    assert_eq!(
        users(&engine, "Only::count"),
        [("Rows::own".to_owned(), 20)],
        "a field whose class the graph does not hold leaves its element's use to the name"
    );
}
