//! A C# use of a property through its base class or its interface runs the accessor of each property that overrides or
//! implements it (C# standard `classes.md`:4563 and `interfaces.md`:1153), so it calls each whose accessor has a body,
//! as a call of a method calls each method that stands for it.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Graph, Limits, Reached, Region, SiteQuery};
use tempfile::TempDir;

const LIMITS: &str = "\
namespace Demo;

public interface IShape
{
    int Area { get; }
    int Sides();
}

public class Square : IShape
{
    public int Area => Compute();
    public int Sides() => 4;
    private int Compute() => 1;
}

public class Base
{
    public virtual int Size => 0;
    public virtual int Weight() => 0;
}

public class Derived : Base
{
    public override int Size => Measure();
    public override int Weight() => 2;
    private int Measure() => 3;
}

public class Box
{
    public int ThroughInterface(IShape shape) => shape.Area + shape.Sides();
    public int ThroughBase(Base value) => value.Size + value.Weight();
}
";

const LEVELS: &str = "\
namespace Demo;

public abstract class Level
{
    public virtual int Mark { get { return 0; } set { } }
    public abstract int Depth { get; set; }
    public virtual int Plain { get { return 0; } }

    public int Own() => Mark;
}

public class Low : Level
{
    public override int Mark { get { return 1; } }
    public override int Depth { get; set; }
    public new int Plain { get { return 1; } }

    public int Above() => base.Mark;
    public int Inside(Level other) => other.Mark;
}

public class High : Level
{
    public override int Mark { set { } }
    public override int Depth { get => 2; set { } }
}

public class Higher : High
{
    public override int Mark { get => 3; set { } }
}

public class Gauge
{
    public int Read(Level level) => level.Mark;
    public void Write(Level level) { level.Mark = 1; }
    public void Bump(Level level) { level.Mark++; }
    public int Deep(Level level) => level.Depth;
    public int Hidden(Level level) => level.Plain;
    public int Narrow(High high) => high.Mark;
    public void Copy(Low low, Level level) { low.Mark = level.Mark; }
    public int Sum(Low low, Level level) => low.Mark + level.Mark;
    public int Made() { Level level = new Higher(); return level.Mark; }
}
";

const SLOTS: &str = "\
namespace Demo;

public interface ISlot
{
    object Value { get; }
}

public interface ISlot<T>
{
    T Value { get; }
}

public class TextSlot : ISlot, ISlot<string>
{
    object ISlot.Value => 1;
    public string Value => \"\";
}

public class Reader
{
    public object Any(ISlot slot) => slot.Value;
}
";

const CONTEXTS: &str = "\
namespace Demo;

public class Order { }

public class Invoice { }

public interface IContext<T>
{
    T Body { get; }
}

public class InvoiceContext : IContext<Invoice>
{
    public Invoice Body => null;
}

public class Handler
{
    public Order Handle(IContext<Order> context) => context.Body;
}
";

const PARTS: &str = "\
namespace Demo;

public class Root
{
    public virtual int Mark => 0;
}

public class Middle : Root { }

public partial class Leaf
{
    public int Above() => base.Mark;
    public int Beside(Root root) => base.Mark + root.Mark;
}

public partial class Leaf : Middle
{
    public override int Mark => 1;
}

public class Tip : Leaf
{
    public override int Mark => 2;
}
";

fn build(source: &str) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("Demo.cs"), source).expect("the file is written");
    let languages = kartta_languages::select(["csharp"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

/// The definitions of `reached`, each with its line and the property or the method a call reaches it through.
fn listed(reached: &[Reached<'_>]) -> Vec<String> {
    (reached.iter())
        .map(|reached| {
            let name = reached.symbol.qualified_name.replacen("Demo.", "", 1);
            (reached.through).map_or_else(
                || name.clone(),
                |through| {
                    let through = through.qualified_name.replacen("Demo.", "", 1);
                    format!("{name} through {through}")
                },
            )
        })
        .collect()
}

fn callees(graph: &Graph, name: &str) -> Vec<String> {
    let walk = (graph.callees(name, Limits::new(1))).expect("the name is defined");
    listed(&walk.reached)
}

fn callers(graph: &Graph, name: &str) -> Vec<String> {
    let walk = (graph.callers(name, Limits::new(1))).expect("the name is defined");
    listed(&walk.reached)
}

#[test]
fn a_use_of_a_property_through_its_interface_or_its_base_calls_the_property_that_stands_for_it() {
    let (_tree, engine) = build(LIMITS);
    let (_, graph) = engine.graph_of("Demo.cs").expect("C# claims the file");

    assert_eq!(
        callers(graph, "Demo.Square.Area"),
        ["Box.ThroughInterface through IShape.Area"]
    );
    assert_eq!(
        callers(graph, "Demo.Derived.Size"),
        ["Box.ThroughBase through Base.Size"]
    );
    assert_eq!(
        callees(graph, "Demo.Box.ThroughInterface"),
        [
            "IShape.Sides",
            "Square.Area through IShape.Area",
            "Square.Sides through IShape.Sides"
        ]
    );
    assert_eq!(
        callees(graph, "Demo.Box.ThroughBase"),
        [
            "Base.Size",
            "Base.Weight",
            "Derived.Size through Base.Size",
            "Derived.Weight through Base.Weight"
        ]
    );
}

#[test]
fn a_path_and_the_impact_of_a_change_go_through_the_property_a_use_binds() {
    let (_tree, engine) = build(LIMITS);
    let (_, graph) = engine.graph_of("Demo.cs").expect("C# claims the file");

    let path = graph
        .call_path(
            "Demo.Box.ThroughInterface",
            "Demo.Square.Compute",
            Limits::new(3),
        )
        .expect("both names are defined");
    assert_eq!(
        listed(&path.hops),
        ["Box.ThroughInterface through IShape.Area", "Square.Area"]
    );

    let change = graph.analyze_change(&[Region::new("Demo.cs", 11..=11)], Limits::new(3));
    let area = (change.seeds.iter())
        .find(|seed| seed.symbol.name == "Area")
        .expect("the change holds the property");
    assert_eq!((area.reach, area.caller_count, area.user_count), (1, 1, 1));
    assert_eq!(
        listed(&area.consumers),
        ["Box.ThroughInterface through IShape.Area"]
    );
}

#[test]
fn a_read_reaches_the_get_accessors_below_it_and_a_write_the_set_accessors() {
    let (_tree, engine) = build(LEVELS);
    let (_, graph) = engine.graph_of("Demo.cs").expect("C# claims the file");

    assert_eq!(
        callees(graph, "Demo.Gauge.Read"),
        [
            "Level.Mark",
            "Low.Mark through Level.Mark",
            "Higher.Mark through Level.Mark"
        ],
        "High.Mark overrides the set accessor alone"
    );
    assert_eq!(
        callees(graph, "Demo.Gauge.Write"),
        [
            "Level.Mark",
            "High.Mark through Level.Mark",
            "Higher.Mark through Level.Mark"
        ],
        "Low.Mark overrides the get accessor alone"
    );
    assert_eq!(
        callees(graph, "Demo.Gauge.Bump"),
        [
            "Level.Mark",
            "Low.Mark through Level.Mark",
            "High.Mark through Level.Mark",
            "Higher.Mark through Level.Mark"
        ]
    );
    assert_eq!(
        callees(graph, "Demo.Gauge.Deep"),
        ["High.Depth through Level.Depth"],
        "Low.Depth's accessors are auto accessors"
    );
    assert_eq!(
        callers(graph, "Demo.Low.Mark"),
        [
            "Level.Own through Level.Mark",
            "Low.Inside through Level.Mark",
            "Gauge.Read through Level.Mark",
            "Gauge.Bump through Level.Mark",
            "Gauge.Copy through Level.Mark",
            "Gauge.Sum"
        ],
        "Gauge.Sum reads Low.Mark itself beside Level.Mark"
    );
}

#[test]
fn a_user_that_binds_a_property_and_also_reaches_it_through_its_base_counts_once() {
    let (_tree, engine) = build(LEVELS);
    let (_, graph) = engine.graph_of("Demo.cs").expect("C# claims the file");

    let change = graph.analyze_change(&[Region::new("Demo.cs", 14..=14)], Limits::new(1));
    let mark = (change.seeds.iter())
        .find(|seed| seed.symbol.qualified_name == "Demo.Low.Mark")
        .expect("the change holds the property");
    assert_eq!(
        (mark.caller_count, mark.user_count),
        (6, 6),
        "Gauge.Copy writes Low.Mark, which has no set accessor, and reads Level.Mark, and Gauge.Sum reads both"
    );
}

#[test]
fn a_use_reaches_no_property_that_cannot_run() {
    let (_tree, engine) = build(LEVELS);
    let (_, graph) = engine.graph_of("Demo.cs").expect("C# claims the file");

    assert_eq!(
        callees(graph, "Demo.Low.Above"),
        ["Level.Mark"],
        "base.Mark names the base's accessor"
    );
    assert_eq!(
        callees(graph, "Demo.Low.Inside"),
        [
            "Level.Mark",
            "Low.Mark through Level.Mark",
            "Higher.Mark through Level.Mark"
        ],
        "other may hold any Level"
    );
    assert_eq!(
        callees(graph, "Demo.Gauge.Hidden"),
        ["Level.Plain"],
        "Low.Plain hides the property it does not override"
    );
    assert_eq!(
        callees(graph, "Demo.Gauge.Narrow"),
        ["Higher.Mark through High.Mark"],
        "no High is a Low, and High.Mark has no get accessor"
    );
    assert_eq!(
        callees(graph, "Demo.Gauge.Made"),
        ["Level.Mark", "Higher", "Higher.Mark through Level.Mark"],
        "the one Level it constructs is a Higher"
    );
}

#[test]
fn callers_asked_after_the_references_of_the_property_are_those_asked_alone() {
    let (_tree, engine) = build(LEVELS);
    let (_, graph) = engine.graph_of("Demo.cs").expect("C# claims the file");

    let mut queries = graph.queries();
    let references = queries.references("Demo.Low.Mark", SiteQuery::new(usize::MAX));
    assert!(references.is_some());
    let shared = (queries.callers("Demo.Low.Mark", Limits::new(1))).expect("the name is defined");

    assert_eq!(listed(&shared.reached), callers(graph, "Demo.Low.Mark"));
}

#[test]
fn a_property_read_on_base_is_the_one_a_class_above_declares() {
    let (_tree, engine) = build(PARTS);
    let (_, graph) = engine.graph_of("Demo.cs").expect("C# claims the file");

    assert_eq!(callees(graph, "Demo.Leaf.Above"), ["Root.Mark"]);
    assert_eq!(
        callers(graph, "Demo.Tip.Mark"),
        ["Leaf.Beside through Root.Mark"]
    );
}

#[test]
fn a_property_implements_the_interface_property_of_its_type() {
    let (_tree, engine) = build(SLOTS);
    let (_, graph) = engine.graph_of("Demo.cs").expect("C# claims the file");

    let walk = (graph.callees("Demo.Reader.Any", Limits::new(1))).expect("the name is defined");
    let lines: Vec<u32> = (walk.reached.iter())
        .map(|reached| reached.symbol.line)
        .collect();
    assert_eq!(lines, [15], "ISlot's object Value is not string Value");
}

#[test]
fn a_use_reaches_the_implementation_of_an_interface_with_other_type_arguments() {
    let (_tree, engine) = build(CONTEXTS);
    let (_, graph) = engine.graph_of("Demo.cs").expect("C# claims the file");

    assert_eq!(
        callees(graph, "Demo.Handler.Handle"),
        ["InvoiceContext.Body through IContext`1.Body"],
        "a use keeps no type arguments"
    );
}
