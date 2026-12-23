//! A Python use of a property on an instance runs a function the class writes under the property's name: the getter for
//! a read and the setter for a write (`property_descr_get` and `property_descr_set`, `Objects/descrobject.c`:1685 and
//! :1721 of cpython), so the use is a call of the function it runs.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;
use std::sync::LazyLock;

use kartta::{Access, BuildOptions, Engine, Graph, Limits, Selector, SiteQuery};

const BOX: &str = "\
import abc
import functools

class Box:
    def __init__(self, start):
        self.start = start

    @property
    def index(self):
        return self.start

    @index.setter
    def index(self, value):
        self.start = value

    @index.deleter
    def index(self):
        self.start = None

    @functools.cached_property
    def area(self):
        return self.size()

    @abc.abstractproperty
    def label(self):
        pass

    @functools.lru_cache
    def memo(self):
        return 1

    def size(self):
        return 1

    def line(self):
        return self.index + self.size()

    def move(self, to):
        self.index = to

    def bump(self):
        self.index += 1

    def measure(self):
        return self.area

    def cache(self, area):
        self.area = area

    def forget(self):
        del self.area

    def name(self):
        return self.label

    def keep(self):
        return self.memo

class Lid(Box):
    def shift(self):
        return self.index

class Drawer(Box):
    @Box.index.setter
    def index(self, value):
        self.start = value

    @Box.index.deleter
    def index(self):
        self.start = 0

    def slide(self, to):
        self.index = to

    def peek(self):
        return self.index

class Shape:
    @property
    def scale(self):
        return lambda by: by

    def grow(self):
        return self.scale(2)

class Round(Shape):
    def scale(self, by):
        return by

class Square(Shape):
    @Shape.scale.getter
    def scale(self):
        return self.start

    def side(self):
        return self.scale

    def fit(self, shape):
        return shape.scale

def getter():
    return Box.index
";

fn build() -> Engine {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("box.py"), BOX).expect("the file is written");
    let languages = kartta_languages::select(["python"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    outcome.engine
}

fn graph() -> &'static Graph {
    static ENGINE: LazyLock<Engine> = LazyLock::new(build);
    let (_, graph) = ENGINE.graph_of("box.py").expect("Python claims the file");
    graph
}

/// The line each function of `BOX` starts at whose decorator, `property` for `@property`, sits above `def index`.
fn index(decorator: &str) -> u32 {
    let at = BOX
        .find(&format!("    @{decorator}\n    def index("))
        .expect("the class writes the accessor");
    u32::try_from(BOX[..at].lines().count()).expect("the fixture is short") + 1
}

fn callees(caller: &str) -> Vec<(String, u32)> {
    let walk = graph()
        .callees(caller, Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| (reached.symbol.name.to_owned(), reached.symbol.line))
        .collect()
}

fn callee_names(caller: &str) -> Vec<String> {
    (callees(caller).into_iter())
        .map(|(name, _)| name)
        .collect()
}

fn callers(line: u32) -> Vec<String> {
    let selector = Selector::new("box.Box.index", None).with_line(Some(line));
    let walk = graph()
        .callers(selector, Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| reached.symbol.name.to_owned())
        .collect()
}

#[test]
fn a_read_calls_the_getter_a_write_the_setter_and_an_update_both() {
    let (getter, setter) = (
        ("index".to_owned(), index("property")),
        ("index".to_owned(), index("index.setter")),
    );

    assert_eq!(
        callee_names("box.Box.line"),
        ["index", "size"],
        "no setter of a subclass runs for a read"
    );
    assert!(callees("box.Box.line").contains(&getter));
    let overriding = ("index".to_owned(), index("Box.index.setter"));
    assert_eq!(
        callees("box.Box.move"),
        [setter.clone(), overriding.clone()],
        "self may be a Drawer, whose setter runs in place of the one it replaces"
    );
    assert_eq!(
        callees("box.Box.bump"),
        [getter.clone(), setter.clone(), overriding]
    );

    assert_eq!(callers(getter.1), ["line", "bump", "shift"]);
    assert_eq!(callers(setter.1), ["move", "bump"]);
    assert_eq!(callers(index("index.deleter")), Vec::<String>::new());
}

#[test]
fn a_read_through_a_subclass_calls_the_getter_it_inherits() {
    assert_eq!(
        callees("box.Lid.shift"),
        [("index".to_owned(), index("property"))]
    );
}

#[test]
fn a_cached_or_an_abstract_property_has_a_getter_alone() {
    assert_eq!(callee_names("box.Box.measure"), ["area"]);
    assert_eq!(callee_names("box.Box.name"), ["label"]);
    assert_eq!(
        callee_names("box.Box.cache"),
        Vec::<String>::new(),
        "a write of a cached property sets the instance's own attribute and runs nothing"
    );
    assert_eq!(
        callee_names("box.Box.forget"),
        Vec::<String>::new(),
        "a `del` drops the cached value and reads nothing"
    );
    assert_eq!(
        callee_names("box.Box.keep"),
        Vec::<String>::new(),
        "a method another decorator wraps is read as a value"
    );
}

#[test]
fn a_subclass_that_replaces_one_accessor_runs_that_one_alone() {
    assert_eq!(
        callees("box.Drawer.slide"),
        [("index".to_owned(), index("Box.index.setter"))]
    );
    assert_eq!(
        callee_names("box.Drawer.peek"),
        Vec::<String>::new(),
        "the getter is the parent's, which the graph does not follow the decorator to"
    );
}

#[test]
fn an_accessor_overrides_the_accessor_of_its_kind_alone() {
    let overriding = |decorator| {
        let selector = Selector::new("box.Box.index", None).with_line(Some(index(decorator)));
        let overrides = graph()
            .overrides(selector, 1, 10)
            .expect("the name is defined");
        (overrides.found.iter())
            .map(|found| found.symbol.line)
            .collect::<Vec<_>>()
    };

    assert_eq!(overriding("property"), Vec::<u32>::new());
    assert_eq!(overriding("index.setter"), [index("Box.index.setter")]);
    assert_eq!(overriding("index.deleter"), [index("Box.index.deleter")]);
}

#[test]
fn a_method_stands_for_the_getter_it_overrides() {
    let walk = graph()
        .callees("box.Shape.grow", Limits::new(1))
        .expect("the name is defined");
    let reached: Vec<&str> = (walk.reached.iter())
        .map(|reached| reached.symbol.qualified_name)
        .collect();

    assert_eq!(
        reached,
        ["box.Shape.scale", "box.Round.scale", "box.Square.scale"],
        "`self.scale(2)` calls what the getter returns, or the method of a Round"
    );
}

#[test]
fn a_read_in_a_subclass_calls_the_getter_it_puts_in_place_of_the_inherited_one() {
    let walk = graph()
        .callees("box.Square.side", Limits::new(1))
        .expect("the name is defined");
    let reached: Vec<&str> = (walk.reached.iter())
        .map(|reached| reached.symbol.qualified_name)
        .collect();

    assert_eq!(reached, ["box.Square.scale"]);
}

#[test]
fn a_read_on_a_value_of_no_known_class_calls_nothing() {
    assert_eq!(callee_names("box.Square.fit"), Vec::<String>::new());
}

#[test]
fn a_read_on_the_class_takes_the_property_itself() {
    assert_eq!(callee_names("box.getter"), Vec::<String>::new());
    assert_eq!(
        callee_names("box.Box"),
        Vec::<String>::new(),
        "`@index.setter` reads the property in the class body"
    );
}

#[test]
fn the_references_of_an_accessor_list_the_uses_that_run_it() {
    let sites = |line| {
        let selector = Selector::new("box.Box.index", None).with_line(Some(line));
        let references = graph()
            .references(
                selector,
                SiteQuery::new(usize::MAX).with_access(Access::Write),
            )
            .expect("the name is defined");
        (references.sites.iter())
            .map(|site| site.site_of.name.to_owned())
            .collect::<Vec<_>>()
    };

    assert_eq!(sites(index("index.setter")), ["move", "bump"]);
    assert_eq!(
        sites(index("property")),
        ["bump"],
        "a write lists under the setter it runs"
    );
}

#[test]
fn the_signature_of_an_accessor_opens_with_the_decorator_that_makes_it_one() {
    let signature = |line| {
        let selector = Selector::new("box.Box.index", None).with_line(Some(line));
        let walk = graph()
            .callers(selector, Limits::new(1))
            .expect("the name is defined");
        walk.root.signature.map(str::to_owned)
    };

    assert_eq!(
        signature(index("property")).as_deref(),
        Some("@property def index(self):")
    );
    assert_eq!(
        signature(index("index.setter")).as_deref(),
        Some("@index.setter def index(self, value):")
    );
}
