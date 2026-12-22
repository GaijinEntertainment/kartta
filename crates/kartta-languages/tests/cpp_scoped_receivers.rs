//! What a C++ member call binds where its operand's class is written through a scope and the caller's file holds a
//! namesake of that class nearer: the member of the class the scope names.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Selector};
use tempfile::TempDir;

const LOW_HEADER: &str = "namespace lo {
class Root {
public:
  void sync();
};

class Store : public Root {
public:
  bool drop(int h);
};
}

class Store {
public:
  bool drop(int h);
};

typedef lo::Store LowStore;

namespace lo {
template <typename T> struct Box {
  struct Lid {
    void open();
  };
  void seal();
};
}
";

const LOW_SOURCE: &str = "#include \"low.h\"

bool lo::Store::drop(int h) { return h > 0; }
";

const UNREACHED_HEADER: &str = "namespace gone {
class Store {
public:
  bool drop(int h);
};
}
";

const HIGH_HEADER: &str = "#include \"low.h\"

namespace lo {
template <> struct Box<bool> {
  void seal();
};
}

namespace hi {
class Store {
public:
  bool drop(int h);
  void sync();
  bool erase(lo::Store &low);
  bool eraseGlobal();
  bool eraseOwn(hi::Store &other);
  bool eraseUnknown(gone::Store &store);
  bool eraseAliased(LowStore &low);

private:
  lo::Store inner;
  ::Store global;
};
}
";

const HIGH_SOURCE: &str = "#include \"high.h\"

bool hi::Store::drop(int h) { return inner.drop(h); }
void hi::Store::sync() { inner.sync(); }
bool hi::Store::erase(lo::Store &low) { return low.drop(1); }
bool hi::Store::eraseGlobal() { return global.drop(1); }
bool hi::Store::eraseOwn(hi::Store &other) { return other.drop(1); }
bool hi::Store::eraseUnknown(gone::Store &store) { return store.drop(1); }
bool hi::Store::eraseAliased(LowStore &low) { return low.drop(1); }

namespace walk {
struct Node {
  typedef Node cursor;
};
}

struct List {
  typedef walk::Node cursor;
  void clear();
};

void List::clear() { cursor first(1); }

struct Lid {
  void open();
  void lift(lo::Box<int>::Lid &inner) { inner.open(); }
};

struct Box {
  void seal();
  void sealInt(lo::Box<int> &box) { box.seal(); }
  void sealBool(lo::Box<bool> &box) { box.seal(); }
};

namespace uses {
using hi::Store;
bool eraseUsed(Store &store) { return store.drop(1); }
}
";

fn build() -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in [
        ("low.h", LOW_HEADER),
        ("low.cpp", LOW_SOURCE),
        ("gone.h", UNREACHED_HEADER),
        ("high.h", HIGH_HEADER),
        ("high.cpp", HIGH_SOURCE),
    ] {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(["cpp"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

/// The definitions that the function `name` of `high.cpp` calls, itself included where it calls itself.
fn callees(engine: &Engine, name: &str) -> Vec<String> {
    let (_, graph) = engine
        .graph_of("high.cpp")
        .expect("a language claims the file");
    let callees = graph
        .callees(Selector::new(name, Some("high.cpp")), Limits::new(1))
        .expect("the name is defined");
    let itself = callees.self_call.map(|_| "itself".to_owned());
    (callees.reached.iter())
        .map(|reached| {
            format!(
                "{}:{}@{}",
                reached.symbol.file, reached.symbol.line, reached.confidence
            )
        })
        .chain(itself)
        .collect()
}

#[test]
fn a_member_call_binds_the_class_its_operand_s_scope_names_past_a_nearer_namesake() {
    let (_tree, engine) = build();

    for (caller, expected) in [
        ("drop", &["low.cpp:3@85"][..]),
        ("erase", &["low.cpp:3@85"]),
        ("eraseGlobal", &["low.h:15@85"]),
        ("eraseAliased", &["low.cpp:3@85"]),
        ("eraseOwn", &["high.cpp:3@85"]),
    ] {
        assert_eq!(callees(&engine, caller), expected, "{caller}");
    }
}

#[test]
fn a_member_the_class_its_operand_s_scope_names_inherits_binds_past_a_nearer_namesake_s_own() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "sync"), ["low.h:4@85"]);
}

#[test]
fn a_type_the_class_a_scope_names_declares_is_a_member_of_that_class() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "clear"), ["high.cpp:13@85"]);
}

#[test]
fn a_scope_that_takes_template_arguments_names_the_class_past_a_nearer_namesake() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "lift"), ["low.h:23@85"]);
}

#[test]
fn a_call_on_a_template_a_scope_names_binds_the_specialization_its_arguments_pick() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "sealInt"), ["low.h:25@85"]);
    assert_eq!(callees(&engine, "sealBool"), ["high.h:5@85"]);
}

#[test]
fn a_scope_that_names_no_class_the_file_reaches_leaves_the_call_to_the_nearest_namesake() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "eraseUnknown"), ["high.cpp:3@85"]);
}

#[test]
fn a_class_written_without_a_scope_leaves_the_call_to_the_nearest_namesake() {
    let (_tree, engine) = build();

    assert_eq!(callees(&engine, "eraseUsed"), ["high.cpp:3@85"]);
}
