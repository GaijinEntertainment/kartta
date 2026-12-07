//! What a C++ call of a name in `namespace std` binds where a library of the tree declares its own overload there: the
//! overload in the files that reach its header, and nothing in a file that does not, whose call means the standard
//! library's own.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Selector, confidence};
use tempfile::TempDir;

const LIBRARY_HEADER: &str = "#pragma once

struct Vec3
{
  float x, y, z;
};

namespace std
{
inline Vec3 min(const Vec3 &a, const Vec3 &b) { return Vec3{a.x < b.x ? a.x : b.x, a.y < b.y ? a.y : b.y, 0}; }
} // namespace std

inline Vec3 lower(const Vec3 &a, const Vec3 &b) { return std::min(a, b); }
";

const APPLICATION: &str = "#include <algorithm>

int smaller(int a, int b) { return std::min(a, b); }
";

fn build() -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    let files = [
        ("vendor/meshlib/helper.h", LIBRARY_HEADER),
        ("app/main.cpp", APPLICATION),
    ];
    for (path, source) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["cpp"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

#[test]
fn a_std_call_binds_a_library_s_own_overload_only_in_a_file_that_reaches_its_header() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("app/main.cpp")
        .expect("C++ claims the file");

    let smaller = graph
        .callees("smaller", Limits::new(1))
        .expect("smaller is defined");
    let callers = graph
        .callers(Selector::new("std::min", None), Limits::new(1))
        .expect("the overload is defined");
    let callers: Vec<_> = (callers.reached.iter())
        .map(|reached| (reached.symbol.qualified_name, reached.confidence))
        .collect();

    assert!(smaller.reached.is_empty(), "{:?}", smaller.reached);
    assert_eq!(smaller.unresolved, 1);
    assert_eq!(callers, [("lower", confidence::QUALIFIED)]);
}
