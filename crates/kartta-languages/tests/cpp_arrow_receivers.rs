//! What a C++ call or use through `->` on a local or a parameter of a class template binds: the member of the class
//! the template's first argument names, which its `operator->` reaches, and no namesake member of another class; and
//! through `->` on an array, the member of its element's class.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, SiteQuery};
use tempfile::TempDir;

const ARROWS: &str = "template <class T>
struct Ref
{
\tT *operator->() const;
\tT *get() const;
};

struct Settings
{
\tint mFriction;
\tint tune();
};

struct Other
{
\tint mFriction;
\tint tune();
\tint get();
};

void viaLocal()
{
\tRef<Settings> settings;
\tsettings->mFriction = 1;
\tsettings->tune();
}

void viaParameter(const Ref<Settings> &settings)
{
\tint f = settings->mFriction;
\tsettings->tune();
\tsettings.get();
}

void viaArray()
{
\tSettings one[1];
\tone->mFriction = 2;
}
";

fn build() -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("a.cpp"), ARROWS).expect("the file is written");
    let languages = kartta_languages::select(&["cpp"]).expect("every name is known");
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
    (callers.reached.iter())
        .map(|reached| reached.symbol.qualified_name.to_owned())
        .collect()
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
fn a_call_through_the_arrow_of_a_class_template_s_value_binds_the_member_of_its_first_argument_s_class()
 {
    let (_tree, engine) = build();

    assert_eq!(
        callers(&engine, "Settings::tune"),
        ["viaLocal", "viaParameter"]
    );
    assert_eq!(callers(&engine, "Other::tune"), Vec::<String>::new());
}

#[test]
fn a_use_through_the_arrow_of_a_class_template_s_value_binds_the_field_of_its_first_argument_s_class()
 {
    let (_tree, engine) = build();

    assert_eq!(
        users(&engine, "Settings::mFriction"),
        [
            ("viaArray".to_owned(), 38),
            ("viaLocal".to_owned(), 24),
            ("viaParameter".to_owned(), 30)
        ]
    );
    assert_eq!(
        users(&engine, "Other::mFriction"),
        Vec::<(String, u32)>::new()
    );
}

#[test]
fn a_call_through_the_dot_of_a_class_template_s_value_binds_the_template_s_own_member() {
    let (_tree, engine) = build();

    assert_eq!(callers(&engine, "Ref::get"), ["viaParameter"]);
    assert_eq!(callers(&engine, "Other::get"), Vec::<String>::new());
}
