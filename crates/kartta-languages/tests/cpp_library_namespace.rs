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

const DECLARED_HEADER: &str = "#pragma once

struct Half
{
  int bits;
};

namespace testing
{
class FilePath
{
public:
  const char *string() const { return path; }

private:
  const char *path;
};
} // namespace testing

namespace wide
{
template <class T> class basic_string
{
public:
  basic_string() {}
};
typedef basic_string<wchar_t> wstring;
} // namespace wide

namespace random
{
class bernoulli_distribution
{
public:
  explicit bernoulli_distribution(double p) : chance(p) {}

private:
  double chance;
};
} // namespace random

namespace std
{
template <class T> struct hash;
template <> struct hash<Half>
{
  hash() {}
};
template <class T> struct less;
template <> struct less<Half>
{
};
template <class T> struct less<T *>
{
};
class thread
{
public:
  thread() {}
};
} // namespace std
";

const DECLARED_USER: &str = "#include <string>
#include <random>
#include \"../vendor/declared/declared.h\"

namespace local
{
struct less
{
  int rank;
};
} // namespace local

void text() { std::string output; }
void wide_text() { std::wstring buffer; }
void chance() { std::bernoulli_distribution one_in(0.001); }
void hashed() { std::hash<Half> seed; }
void ordered() { std::less<Half> order; }
void threaded() { std::thread worker; }
template <class T> void dependent() { std::hash<T> seed; }
template <class T> void dependent_order() { std::less<T> order; }
void elsewhere() { random::bernoulli_distribution one_in(0.5); }
";

const VALUES_HEADER: &str = "#pragma once

struct Tone
{
  int pitch;
};

namespace absl
{
template <typename T> class Span
{
public:
  T *begin() const { return ptr_; }

private:
  T *ptr_;
};
} // namespace absl

namespace other
{
class string
{
public:
  int size() const { return 0; }
};

struct Ring
{
  int front() const { return 0; }
};

class deque : public Ring
{
};
} // namespace other

namespace std
{
template <class T> struct hash;
template <> struct hash<Tone>
{
  unsigned long seed() const { return 1; }
};
} // namespace std
";

const VALUES_USER: &str = "#include <string>
#include <vector>
#include \"../vendor/values/values.h\"

typedef std::vector<int> Ints;

int walk() { std::vector<int> values; return *values.begin(); }
int sized(const std::string &text) { return text.size(); }
int fronted(const std::deque<int> &items) { return items.front(); }
int aliased() { Ints values; return *values.begin(); }

class Holder
{
public:
  int first() { return *items.begin(); }

private:
  std::vector<int> items;
};

unsigned long seeded() { std::hash<Tone> hasher; return hasher.seed(); }
int measured() { other::string text; return text.size(); }
";

const DIRECTIVE_USER: &str = "#include <vector>
#include \"../vendor/values/values.h\"

int before() { vector<int> values; return *values.begin(); }

using namespace std;

int walk_directive() { vector<int> values; return *values.begin(); }
int scoped() { ext::queue items; return items.front(); }
";

const DECLARATION_USER: &str = "#include <vector>
#include \"../vendor/values/values.h\"

using std::string;
using std::vector;

int walk_declaration() { vector<int> values; return *values.begin(); }
int sized_declared(const string &text) { return text.size(); }
";

const BLOCK_USER: &str = "#include <vector>
#include \"../vendor/values/values.h\"

int inside()
{
  using namespace std;
  vector<int> values;
  return *values.begin();
}

int outside() { vector<int> values; return *values.begin(); }
";

const GROUP_USER: &str = "#include <span>

#ifdef HAVE_STD_SPAN
using std::span;
#else
class span
{
public:
  int size() const { return 0; }
};
#endif

int spanned(const span &items) { return items.size(); }
";

const REACHED_USER: &str = "#include <deque>
#include \"../vendor/values/values.h\"

using namespace std;

int queued(const deque<int> &items) { return items.front(); }
";

const NESTED_USER: &str = "#include <vector>
#include \"../vendor/values/values.h\"

using namespace std::chrono;

int timed() { vector<int> values; return *values.begin(); }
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
        ("vendor/declared/declared.h", DECLARED_HEADER),
        ("app/declared.cpp", DECLARED_USER),
        ("vendor/values/values.h", VALUES_HEADER),
        ("app/std_values.cpp", VALUES_USER),
        ("app/directive.cpp", DIRECTIVE_USER),
        ("app/declaration.cpp", DECLARATION_USER),
        ("app/block.cpp", BLOCK_USER),
        ("app/group.cpp", GROUP_USER),
        ("app/reached.cpp", REACHED_USER),
        ("app/nested.cpp", NESTED_USER),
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

#[test]
fn an_object_declared_as_a_std_class_constructs_only_a_std_class_s() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("app/declared.cpp")
        .expect("C++ claims the file");
    let bound = |caller| {
        let callees = graph
            .callees(caller, Limits::new(1))
            .expect("the caller is defined");
        let reached: Vec<_> = (callees.reached.iter())
            .map(|reached| reached.symbol.qualified_name)
            .collect();
        (reached, callees.unresolved)
    };

    assert_eq!(
        ["text", "wide_text", "chance"].map(bound),
        [(vec![], 1), (vec![], 1), (vec![], 1)],
        "a class of another namespace, its member or its alias is no class `std::` names"
    );
    assert_eq!(
        bound("threaded"),
        (vec![], 1),
        "a class in `std` that specializes no template stands in for the library's own"
    );
    assert_eq!(
        bound("dependent"),
        (vec![], 1),
        "an explicit specialization of other template arguments is not the class constructed"
    );
    let hashed = graph
        .callees("hashed", Limits::new(1))
        .expect("the caller is defined");
    let reached: Vec<_> = (hashed.reached.iter())
        .map(|reached| (reached.symbol.qualified_name, reached.confidence))
        .collect();
    assert_eq!(
        (reached, hashed.unresolved),
        (vec![("hash::hash", confidence::RECEIVER)], 0),
        "the constructor binds through the receiver's class"
    );
    assert_eq!(bound("ordered"), (vec!["std::less"], 0));
    assert_eq!(
        bound("dependent_order"),
        (vec![], 1),
        "template arguments that pick no specialization construct the library's own class"
    );
    assert_eq!(
        bound("elsewhere"),
        (vec!["bernoulli_distribution::bernoulli_distribution"], 0)
    );
}

#[test]
fn a_member_call_on_a_value_of_a_std_class_binds_only_a_std_class_s_member() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("app/std_values.cpp")
        .expect("C++ claims the file");
    let bound = |caller| {
        let callees = graph
            .callees(caller, Limits::new(1))
            .expect("the caller is defined");
        let reached: Vec<_> = (callees.reached.iter())
            .map(|reached| (reached.symbol.qualified_name, reached.confidence))
            .collect();
        (reached, callees.unresolved)
    };

    assert_eq!(
        ["walk", "sized", "fronted", "aliased", "Holder::first"].map(bound),
        [
            (vec![], 2),
            (vec![], 1),
            (vec![], 1),
            (vec![], 2),
            (vec![], 1)
        ],
        "a namesake class of another namespace, or its base, holds no member of the class `std::` names"
    );
    assert_eq!(
        bound("seeded"),
        (
            vec![
                ("std::hash", confidence::RECEIVER),
                ("hash::seed", confidence::RECEIVER)
            ],
            0
        ),
        "a program's specialization in `std` that the file reaches holds the member called"
    );
    assert_eq!(
        bound("measured"),
        (
            vec![
                ("other::string", confidence::INCLUDE),
                ("string::size", confidence::RECEIVER)
            ],
            0
        ),
        "a class written outside `std` binds its own member"
    );
}

#[test]
fn a_member_call_on_a_std_class_named_through_a_using_binds_only_a_std_class_s_member() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("app/directive.cpp")
        .expect("C++ claims the file");
    let bound = |caller| {
        let callees = graph
            .callees(caller, Limits::new(1))
            .expect("the caller is defined");
        let reached: Vec<_> = (callees.reached.iter())
            .map(|reached| reached.symbol.qualified_name)
            .collect();
        (reached, callees.unresolved)
    };

    assert_eq!(
        ["walk_directive", "walk_declaration", "sized_declared"].map(bound),
        [(vec![], 2), (vec![], 2), (vec![], 1)],
        "a class a using-directive or a using-declaration brings in from `std` is no namesake of another namespace"
    );
}

#[test]
fn a_using_of_std_reads_a_class_only_where_its_scope_holds_and_the_file_reaches_no_namesake() {
    let (_tree, engine) = build();
    let (_, graph) = engine
        .graph_of("app/block.cpp")
        .expect("C++ claims the file");
    let bound = |caller| {
        let callees = graph
            .callees(caller, Limits::new(1))
            .expect("the caller is defined");
        let reached: Vec<_> = (callees.reached.iter())
            .map(|reached| reached.symbol.qualified_name)
            .collect();
        (reached, callees.unresolved)
    };

    assert_eq!(
        bound("inside"),
        (vec![], 2),
        "a directive holds to the end of its block"
    );
    assert!(
        bound("outside").0.contains(&"Span::begin"),
        "a directive of another block reaches no call"
    );
    assert!(
        bound("before").0.contains(&"Span::begin"),
        "a directive holds from its line on"
    );
    assert!(
        bound("scoped").0.contains(&"Ring::front"),
        "a class written with a scope reads as written"
    );
    assert_eq!(
        bound("spanned"),
        (vec!["span::size"], 0),
        "a using-declaration holds only through its conditional group, not through the `#else` after it"
    );
    assert_eq!(
        bound("queued"),
        (vec!["Ring::front"], 0),
        "under a directive, a class of the name the file reaches keeps the call"
    );
    assert!(
        bound("timed").0.contains(&"Span::begin"),
        "a directive of a namespace inside `std` brings no class of `std` itself"
    );
}
