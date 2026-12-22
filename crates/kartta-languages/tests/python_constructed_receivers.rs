//! What a Python call on a name binds where the caller gives the name what calling a class returned: the member that
//! class holds or inherits, and no method of the name that another class declares.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};

/// The qualified name and the confidence of each callee of `caller` in `app.py`, which holds `source` beside
/// `net/servers.py`.
fn callees(source: &str, caller: &str) -> Vec<(String, u8)> {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::create_dir(tree.path().join("net")).expect("the directory is made");
    let files = [("app.py", source), ("net/servers.py", SERVERS)];
    for (path, source) in files {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(["python"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    let (_, graph) = (outcome.engine)
        .graph_of("app.py")
        .expect("Python claims the file");
    let walk = graph
        .callees(caller, Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| (reached.symbol.qualified_name.to_owned(), reached.confidence))
        .filter(|(callee, _)| callee.contains("bind") || callee.contains("route"))
        .collect()
}

const SERVERS: &str = "\
class TCPServer:
    def bind(self):
        pass

class HTTPServer(TCPServer):
    def bind(self):
        pass

    def route(self):
        pass

class XMLServer(TCPServer):
    pass

class PooledServer(TCPServer):
    def __new__(cls):
        return HTTPServer()

Alias = HTTPServer

class AliasedServer(Alias):
    pass

def make_server():
    return HTTPServer()
";

const APP: &str = "\
import net.servers
from net import servers
from net.servers import XMLServer

def on_inherited():
    serv = servers.XMLServer()
    serv.bind()

def on_own():
    serv = servers.HTTPServer()
    serv.bind()

def on_imported():
    serv = XMLServer()
    serv.bind()

def on_a_chain():
    serv = net.servers.HTTPServer()
    serv.bind()

def on_local():
    class Local(servers.XMLServer):
        def bind(self):
            pass
    serv = Local()
    serv.bind()

def in_a_closure():
    serv = XMLServer()
    def run():
        serv.bind()
    return run

def on_a_stranger():
    serv = XMLServer()
    serv.route()

def on_two_classes():
    serv = XMLServer()
    serv = servers.HTTPServer()
    serv.route()

def on_a_made_one():
    serv = servers.PooledServer()
    serv.route()

def on_an_aliased_parent():
    serv = servers.AliasedServer()
    serv.route()

def on_a_result():
    serv = servers.make_server()
    serv.route()

def on_a_parameter(serv):
    serv.route()
";

#[test]
fn a_call_on_a_constructed_value_binds_the_member_its_class_holds_or_inherits() {
    for (caller, callee) in [
        ("on_inherited", "net.servers.TCPServer.bind"),
        ("on_own", "net.servers.HTTPServer.bind"),
        ("on_imported", "net.servers.TCPServer.bind"),
        ("on_a_chain", "net.servers.HTTPServer.bind"),
        ("on_local", "app.Local.bind"),
        ("run", "net.servers.TCPServer.bind"),
    ] {
        assert_eq!(callees(APP, caller), [(callee.to_owned(), 85)], "{caller}");
    }
}

#[test]
fn a_call_on_a_constructed_value_binds_no_method_of_a_class_outside_its_parents() {
    assert_eq!(callees(APP, "on_a_stranger"), Vec::new());
}

#[test]
fn a_call_on_a_value_no_construction_settles_binds_by_the_method_s_name() {
    for caller in [
        "on_two_classes",
        "on_a_made_one",
        "on_an_aliased_parent",
        "on_a_result",
        "on_a_parameter",
    ] {
        assert_eq!(
            callees(APP, caller),
            [("net.servers.HTTPServer.route".to_owned(), 70)],
            "{caller}"
        );
    }
}
