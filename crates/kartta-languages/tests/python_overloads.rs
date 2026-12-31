//! What a Python call of a function with `@overload` declarations binds: the last `def` after them, since `overload`
//! returns a function that only raises (`Lib/typing.py`:2744 of cpython) and the later `def` binds the name again.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;
use std::sync::LazyLock;

use kartta::{BuildOptions, Engine, Graph, Limits};

const API: &str = "\
import functools
import typing
import typing as t
from typing import TYPE_CHECKING, overload
from typing_extensions import overload as declared

def parse(text):
    return text

@overload
def read(value: int) -> int: ...
@overload
def read(value: str) -> str: ...
def read(value):
    return parse(value)

@declared
def renamed(value: int) -> int: ...
@declared
def renamed(value: str) -> str: ...
def renamed(value):
    return value

@typing.overload
def dotted(value: int) -> int: ...
@t.overload
def dotted(value: str) -> str: ...
def dotted(value):
    return value

@overload
def spread(value: int) -> int: ...
def between():
    return 1
@overload
def spread(value: str) -> str: ...
LIMIT = 3
@functools.cache
def spread(value):
    return value

@overload
async def fetch(value: int) -> int: ...
@overload
async def fetch(value: str) -> str: ...
async def fetch(value):
    return value

if TYPE_CHECKING:
    @overload
    def checked(value: int) -> int: ...
    @overload
    def checked(value: str) -> str: ...
    def checked(value: object) -> object: ...
else:
    def checked(value):
        return value

try:
    @overload
    def tried(value: int) -> int: ...
    @overload
    def tried(value: str) -> str: ...
    def tried(value):
        return value
except ImportError:
    def tried(value, fallback=None):
        return fallback

class Store:
    @overload
    def __init__(self, size: int) -> None: ...
    @overload
    def __init__(self, size: str) -> None: ...
    def __init__(self, size):
        self.size = size

    @overload
    def get(self, key: int) -> int: ...
    @overload
    def get(self, key: str) -> str: ...
    def get(self, key):
        return key

    @overload
    @classmethod
    def make(cls, size: int) -> int: ...
    @classmethod
    @overload
    def make(cls, size: str) -> str: ...
    @classmethod
    def make(cls, size):
        return cls(size)

    def on_self(self):
        return self.get(1)

    def on_class(self):
        return self.make(1)

class Child(Store):
    def inherited(self):
        return self.get(1)

class Reader(typing.Protocol):
    @overload
    def pull(self, key: int) -> int: ...
    @overload
    def pull(self, key: str) -> str: ...

    def drain(self):
        return self.pull(1)

def calls_read():
    return read('a')

def calls_renamed():
    return renamed(1)

def calls_dotted():
    return dotted(1)

def calls_spread():
    return spread(1)

async def calls_fetch():
    return await fetch(1)

def calls_checked():
    return checked(1)

def calls_tried():
    return tried(1)

def on_instance():
    store = Store(1)
    return store.get(1)

def nested():
    @overload
    def inner(value: int) -> int: ...
    @overload
    def inner(value: str) -> str: ...
    def inner(value):
        return value
    return inner(1)
";

const OVERRIDING: &str = "\
from typing import overload

class Base:
    def load(self, key):
        return key

    def run(self):
        return self.load(1)

class Derived(Base):
    @overload
    def load(self, key: int) -> int: ...
    @overload
    def load(self, key: str) -> str: ...
    def load(self, key):
        return [key]
";

const IMPORTING: &str = "\
import api
from api import read
from stub import only

def through_a_name():
    return read(1)

def through_the_module():
    return api.read(1)

def through_a_stub():
    return only(1)
";

const STUB: &str = "\
from typing import overload

@overload
def only(value: int) -> int: ...
@overload
def only(value: str) -> str: ...
";

static ENGINE: LazyLock<Engine> = LazyLock::new(|| {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in [
        ("api.py", API),
        ("overriding.py", OVERRIDING),
        ("importing.py", IMPORTING),
        ("stub.pyi", STUB),
    ] {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(["python"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    outcome.engine
});

fn graph() -> &'static Graph {
    let (_, graph) = ENGINE.graph_of("api.py").expect("Python claims the file");
    graph
}

/// The file and the line of each callee of `caller`.
fn callees(caller: &str) -> Vec<(String, u32)> {
    let walk = graph()
        .callees(caller, Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| (reached.symbol.file.to_owned(), reached.symbol.line))
        .collect()
}

/// Where `path`, which holds `source`, first writes `definition`.
fn at(path: &str, source: &str, definition: &str) -> (String, u32) {
    let offset = source.find(definition).expect("the source holds it");
    let line = source[..offset].matches('\n').count() + 1;
    (path.to_owned(), u32::try_from(line).expect("a short file"))
}

fn api(definition: &str) -> Vec<(String, u32)> {
    vec![at("api.py", API, definition)]
}

#[test]
fn a_call_binds_the_definition_that_follows_the_declarations() {
    for (caller, runs) in [
        ("api.calls_read", "def read(value):"),
        ("api.calls_renamed", "def renamed(value):"),
        ("api.calls_dotted", "def dotted(value):"),
        ("api.calls_spread", "@functools.cache\ndef spread(value):"),
        ("api.calls_fetch", "async def fetch(value):"),
        ("api.nested", "    def inner(value):"),
        ("importing.through_a_name", "def read(value):"),
        ("importing.through_the_module", "def read(value):"),
    ] {
        assert_eq!(callees(caller), api(runs), "{caller}");
    }
}

#[test]
fn a_call_of_a_method_binds_the_definition_that_follows_the_declarations() {
    let make = "    @classmethod\n    def make(cls, size):";
    for (caller, runs) in [
        ("api.Store.on_self", "    def get(self, key):"),
        ("api.Store.on_class", make),
        ("api.Child.inherited", "    def get(self, key):"),
    ] {
        assert_eq!(callees(caller), api(runs), "{caller}");
    }
    assert_eq!(
        callees("api.on_instance"),
        [
            at("api.py", API, "class Store:"),
            at("api.py", API, "    def get(self, key):"),
        ]
    );
}

#[test]
fn a_call_reaches_an_override_with_declarations_once() {
    assert_eq!(
        callees("overriding.Base.run"),
        [
            at(
                "overriding.py",
                OVERRIDING,
                "    def load(self, key):\n        return key"
            ),
            at(
                "overriding.py",
                OVERRIDING,
                "    def load(self, key):\n        return [key]"
            ),
        ]
    );
}

#[test]
fn a_call_binds_the_definition_of_the_branch_that_runs() {
    assert_eq!(
        callees("api.calls_checked"),
        api("    def checked(value):"),
        "`TYPE_CHECKING` is false where the code runs"
    );
    assert_eq!(
        callees("api.calls_tried"),
        api("    def tried(value):"),
        "the handler runs only where the `try` fails"
    );
}

#[test]
fn a_call_binds_a_declaration_where_no_definition_follows() {
    assert_eq!(
        callees("api.Reader.drain"),
        api("    @overload\n    def pull(self, key: int)")
    );
    assert_eq!(
        callees("importing.through_a_stub"),
        [at("stub.pyi", STUB, "@overload\ndef only(value: int)")]
    );
}

#[test]
fn a_call_path_runs_through_the_definition() {
    let path = graph()
        .call_path("api.calls_read", "api.parse", Limits::new(8))
        .expect("both names are defined");
    let hops: Vec<&str> = (path.hops.iter()).map(|hop| hop.symbol.name).collect();

    assert_eq!(hops, ["calls_read", "read"]);
}

#[test]
fn a_search_finds_the_declarations() {
    let found = graph().definitions("api.read", None, 10);
    let lines: Vec<u32> = (found.found.iter())
        .map(|found| found.definition.line)
        .collect();

    assert_eq!(lines, [10, 12, 14]);
}
