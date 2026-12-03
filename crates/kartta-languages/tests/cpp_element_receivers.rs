//! What a C++ call on an element of a local or a parameter binds: the member of the class its declaration hands back
//! through `[]`, as one on an element of a field does, and no namesake member of another class.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};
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

fn build() -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("a.cpp"), ELEMENTS).expect("the file is written");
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
