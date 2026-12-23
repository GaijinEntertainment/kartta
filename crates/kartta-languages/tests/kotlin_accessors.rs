//! A Kotlin read of a property calls its getter, and a write its setter (Kotlin specification `declarations.md`:1438):
//! where the accessor has a body, the use is a call of the property. A use that runs a default accessor or a delegate,
//! and one of a property that declares neither, stays a use.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{Access, BuildOptions, Engine, Graph, Limits, SiteQuery};
use tempfile::TempDir;

const BOX: &str = r"package demo

interface Shape {
    val area: Int
    val doubled: Int
        get() = area * 2
}

const val LIMIT = 9

var total: Int
    get() = compute()
    set(amount) = store(amount)

val Box.half: Int get() = size() / 2

fun compute(): Int = 1

fun store(amount: Int) {}

class Box(private var start: Int, val label: String) {
    var index: Int
        get() = compute()
        set(value) {
            start = value
        }

    var count: Int = 0
        private set

    var mark: Int = 0
        set(value) {
            field = value
            size()
        }

    var value: Int = 0
        get() {
            size()
            return field
        }
        set(value) {
            field = value
        }

    val late: Int by lazy { compute() }

    @JvmField
    val fixed: Int = 3

    fun size(): Int {
        return 1
    }

    fun line(): Int {
        return index + size()
    }

    fun move(to: Int) {
        index = to
    }

    fun bump() {
        this.index++
    }

    fun plain(): Int {
        count = start
        return count + late + fixed + LIMIT + label.length
    }

    fun reads(): Int {
        return mark
    }

    fun writes() {
        mark = 2
    }

    fun shape(shape: Shape): Int {
        return shape.area + shape.doubled
    }

    fun sum() {
        total = total + 1
    }

    fun reset() {
        total = 0
    }
}

fun Box.halve(): Int = half
";

fn build() -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("Box.kt"), BOX).expect("the file is written");
    let languages = kartta_languages::select(["kotlin"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn callees(graph: &Graph, name: &str) -> Vec<String> {
    let walk = graph
        .callees(name, Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| reached.symbol.qualified_name.to_owned())
        .collect()
}

fn callers(graph: &Graph, name: &str) -> Vec<String> {
    let walk = graph
        .callers(name, Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| reached.symbol.qualified_name.to_owned())
        .collect()
}

fn uses(graph: &Graph, name: &str) -> Vec<(String, u32, Access)> {
    let references = graph
        .references(name, SiteQuery::new(usize::MAX))
        .expect("the name is defined");
    (references.sites.iter())
        .map(|site| {
            (
                site.site_of.qualified_name.to_owned(),
                site.line,
                site.access,
            )
        })
        .collect()
}

#[test]
fn a_read_or_a_write_of_a_property_whose_accessors_have_bodies_calls_the_property() {
    let (_tree, engine) = build();
    let (_, graph) = engine.graph_of("Box.kt").expect("Kotlin claims the file");

    assert_eq!(
        callees(graph, "demo.Box.line"),
        ["demo.Box.index", "demo.Box.size"],
        "index + size() reads index, which runs its getter's body"
    );
    assert_eq!(
        callees(graph, "demo.Box.move"),
        ["demo.Box.index"],
        "index = to runs the setter's body"
    );
    assert_eq!(
        callees(graph, "demo.Box.bump"),
        ["demo.Box.index"],
        "this.index++ runs the getter, then the setter"
    );
    assert_eq!(
        callees(graph, "demo.Box.sum"),
        ["demo.total"],
        "a top-level property runs its accessors as a member does"
    );
    assert_eq!(callees(graph, "demo.Box.reset"), ["demo.total"]);
    assert_eq!(
        callees(graph, "demo.halve"),
        ["demo.half"],
        "so does an extension property, which has no field"
    );
    assert_eq!(
        callers(graph, "demo.Box.index"),
        ["demo.Box.line", "demo.Box.move", "demo.Box.bump"]
    );
    assert_eq!(
        uses(graph, "demo.Box.index"),
        [
            ("demo.Box.line".to_owned(), 56, Access::Read),
            ("demo.Box.move".to_owned(), 60, Access::Write),
            ("demo.Box.bump".to_owned(), 64, Access::Update)
        ]
    );
}

#[test]
fn a_use_that_runs_an_accessor_with_no_body_stays_a_use() {
    let (_tree, engine) = build();
    let (_, graph) = engine.graph_of("Box.kt").expect("Kotlin claims the file");

    assert_eq!(
        callees(graph, "demo.Box.plain"),
        Vec::<String>::new(),
        "count's getter is the default one and its private set has no body, late is delegated, and start, label, \
         fixed and LIMIT declare no accessor"
    );
    assert_eq!(
        callees(graph, "demo.Box.reads"),
        Vec::<String>::new(),
        "mark declares a setter alone, so a read runs the default getter"
    );
    assert_eq!(callees(graph, "demo.Box.writes"), ["demo.Box.mark"]);
    assert_eq!(
        callees(graph, "demo.Box.mark"),
        ["demo.Box.size"],
        "the property holds the calls of its setter's body"
    );
    assert_eq!(
        callees(graph, "demo.Box.shape"),
        ["demo.Shape.doubled"],
        "the abstract area has no accessor to run, and doubled's getter has a body"
    );
    for (property, user, access) in [
        ("demo.Box.count", "demo.Box.plain", Access::Write),
        ("demo.Box.count", "demo.Box.plain", Access::Read),
        ("demo.Box.start", "demo.Box.plain", Access::Read),
        ("demo.Box.late", "demo.Box.plain", Access::Read),
        ("demo.Box.fixed", "demo.Box.plain", Access::Read),
        ("demo.LIMIT", "demo.Box.plain", Access::Read),
        ("demo.Box.label", "demo.Box.plain", Access::Read),
        ("demo.Box.mark", "demo.Box.reads", Access::Read),
        ("demo.Shape.area", "demo.Box.shape", Access::Read),
    ] {
        assert!(
            (uses(graph, property).iter()).any(|(by, _, how)| by == user && *how == access),
            "{user} keeps its {access:?} of {property}"
        );
    }
}

#[test]
fn an_accessor_s_own_parameter_and_backing_field_call_no_property_of_their_name() {
    let (_tree, engine) = build();
    let (_, graph) = engine.graph_of("Box.kt").expect("Kotlin claims the file");

    assert_eq!(callees(graph, "demo.Box.value"), ["demo.Box.size"]);
    assert_eq!(callers(graph, "demo.Box.value"), Vec::<String>::new());
    assert_eq!(uses(graph, "demo.Box.value"), []);
}
