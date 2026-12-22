//! What a Python call through an attribute of the caller's own instance binds: never the method of its name that the
//! caller's own class declares, since the attribute holds another object.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};

fn build(files: &[(&str, &str)]) -> Engine {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(["python"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    outcome.engine
}

/// The qualified name and the confidence of each callee of `caller`, its call of itself included.
fn callees(engine: &Engine, caller: &str) -> Vec<(String, u8)> {
    let (_, graph) = engine.graph_of("any.py").expect("Python claims the file");
    let walk = graph
        .callees(caller, Limits::new(1))
        .expect("the name is defined");
    let own = (walk.self_call).map(|call| (walk.root.qualified_name.to_owned(), call.confidence));
    (walk.reached.iter())
        .map(|reached| (reached.symbol.qualified_name.to_owned(), reached.confidence))
        .chain(own)
        .collect()
}

const BINDING: &str = "\
class Binding:
    def save(self):
        pass

def make_binding():
    return Binding()
";

const EDITOR: &str = "\
from binding import make_binding

class Editor:
    def __init__(self):
        self.io = make_binding()

    def save(self):
        self.io.save()

    def save_deep(self):
        self.io.raw.save()

    def save_other(self, other):
        other.io.save()

    def close(self):
        self.save()
";

#[test]
fn a_call_through_an_attribute_of_self_passes_over_the_caller_s_own_class() {
    let engine = build(&[("window.py", EDITOR), ("binding.py", BINDING)]);
    let imported = [("binding.Binding.save".to_owned(), 15)];

    for caller in ["Editor.save", "Editor.save_deep", "Editor.save_other"] {
        assert_eq!(
            callees(&engine, caller),
            imported,
            "{caller}: the member an imported file offers is a guess"
        );
    }
    assert_eq!(
        callees(&engine, "Editor.close"),
        [("window.Editor.save".to_owned(), 80)],
        "a call on self keeps the caller's own class"
    );
}

#[test]
fn a_call_through_an_attribute_of_self_binds_nothing_where_only_the_caller_s_class_has_the_name() {
    let engine = build(&[("window.py", EDITOR)]);

    for caller in ["Editor.save", "Editor.save_deep", "Editor.save_other"] {
        assert_eq!(callees(&engine, caller), [], "{caller}");
    }
}

#[test]
fn a_call_on_another_expression_of_self_keeps_the_caller_s_own_class() {
    let query = "\
class Query:
    def order(self):
        return self

    def chained(self):
        return self.order().order()

    def indexed(self):
        return self.parts[0].order()
";

    let engine = build(&[("query.py", query)]);

    for caller in ["Query.chained", "Query.indexed"] {
        assert!(
            callees(&engine, caller).contains(&("query.Query.order".to_owned(), 80)),
            "{caller}"
        );
    }
}

#[test]
fn a_call_through_an_attribute_of_self_keeps_a_namesake_of_the_caller_s_class() {
    let wrapper = "\
from driver import Connection as Raw

class Connection:
    def __init__(self):
        self.raw = Raw()

    def commit(self):
        self.raw.commit()
";
    let driver = "\
class Connection:
    def commit(self):
        pass
";

    let engine = build(&[("wrapper.py", wrapper), ("driver.py", driver)]);

    assert_eq!(
        callees(&engine, "wrapper.Connection.commit"),
        [("driver.Connection.commit".to_owned(), 15)]
    );
}

#[test]
fn a_runtime_method_s_call_on_an_attribute_of_self_binds_the_class_the_attribute_names() {
    let store = "\
class Store:
    def __init__(self, dict, items):
        self.dict = dict
        self.items = items

    def names(self):
        return self.dict.keys()

    def rows(self):
        return self.items.keys()
";
    let mapping = "\
class Dict:
    def keys(self):
        pass
";
    let engine = build(&[("store.py", store), ("mapping.py", mapping)]);

    assert_eq!(
        callees(&engine, "Store.names"),
        [("mapping.Dict.keys".to_owned(), 60)]
    );
    assert_eq!(callees(&engine, "Store.rows"), []);
}
