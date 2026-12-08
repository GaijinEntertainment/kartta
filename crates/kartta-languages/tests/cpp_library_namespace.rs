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

const ARITHMETIC_USER: &str = "#include <algorithm>
#include \"../vendor/meshlib/helper.h\"

int smallest(int a, int b) { return std::min(a, b); }
";

const COMPAT_HEADER: &str = "#pragma once

namespace std
{
long long abs(long long x) { return x < 0 ? -x : x; }

template <class E> class initializer_list
{
public:
  const E *begin() const { return first; }
  const E *end() const { return first + count; }

private:
  const E *first;
  unsigned long count;
};

template <class T> const T *end(std::initializer_list<T> list) { return list.end(); }
} // namespace std
";

const COMPAT_USER: &str = "#include <vector>
#include \"../vendor/compat/compat.h\"

struct Edge
{
  long long winding;
};

long long winding(const Edge &edge) { return std::abs(edge.winding); }

void append(std::vector<int> &values, const std::vector<int> &more)
{
  values.insert(std::end(values), more.begin(), more.end());
}

unsigned long count(int a, int b)
{
  return std::initializer_list<int>{a, b}.end() - std::initializer_list<int>{a, b}.begin();
}
";

const ERRORS_HEADER: &str = "#pragma once
#include <system_error>

namespace netlib
{
enum class fault
{
  none,
  refused
};
const std::error_category &fault_category();
} // namespace netlib

namespace std
{
inline error_code make_error_code(netlib::fault e) { return error_code(static_cast<int>(e), netlib::fault_category()); }
} // namespace std
";

const ERRORS_USER: &str = "#include \"../vendor/netlib/errors.h\"

std::error_code refused() { return std::make_error_code(netlib::fault::refused); }
";

fn build() -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    let files = [
        ("vendor/meshlib/helper.h", LIBRARY_HEADER),
        ("app/main.cpp", APPLICATION),
        ("app/user.cpp", ARITHMETIC_USER),
        ("vendor/compat/compat.h", COMPAT_HEADER),
        ("app/compat.cpp", COMPAT_USER),
        ("vendor/netlib/errors.h", ERRORS_HEADER),
        ("app/net.cpp", ERRORS_USER),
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

#[test]
fn a_std_call_binds_no_definition_that_stands_in_for_the_library_s_own() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("app/compat.cpp")
        .expect("C++ claims the file");

    for caller in ["winding", "append", "count"] {
        let callees = graph
            .callees(caller, Limits::new(1))
            .expect("the caller is defined");
        assert!(
            callees
                .reached
                .iter()
                .all(|reached| !reached.symbol.qualified_name.starts_with("std::")),
            "{caller}: {:?}",
            callees.reached
        );
        assert!(
            callees.unresolved > 0,
            "{caller}: its std call reads as a call into code outside the graph"
        );
    }
}

#[test]
fn a_std_call_binds_an_overload_that_takes_a_program_s_own_type() {
    let (_tree, engine) = build();
    let (_, graph) = engine.graph_of("app/net.cpp").expect("C++ claims the file");

    let refused = graph
        .callees("refused", Limits::new(1))
        .expect("refused is defined");
    let callees: Vec<_> = (refused.reached.iter())
        .map(|reached| (reached.symbol.qualified_name, reached.confidence))
        .collect();

    assert_eq!(callees, [("std::make_error_code", confidence::QUALIFIED)]);
}

#[test]
fn a_std_call_of_arithmetic_arguments_binds_no_overload_whose_class_takes_none() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("app/user.cpp")
        .expect("C++ claims the file");

    let smallest = graph
        .callees("smallest", Limits::new(1))
        .expect("smallest is defined");

    assert!(smallest.reached.is_empty(), "{:?}", smallest.reached);
    assert_eq!(smallest.unresolved, 1);
}
