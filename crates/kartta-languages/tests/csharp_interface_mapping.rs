//! A call or a use bound to an interface's member reaches the members that C#'s interface mapping takes for it (C#
//! standard `interfaces.md`:1121-1160).
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Graph, Limits, Selector};
use tempfile::TempDir;

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(["csharp"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

/// The file and the line of each member `name` reaches through the member it binds.
fn reached<'g>(graph: &'g Graph, name: &str) -> Vec<(&'g str, u32)> {
    let walk = (graph.callees(name, Limits::new(1))).expect("the name is defined");
    (walk.reached.iter())
        .filter(|reached| reached.through.is_some())
        .map(|reached| (reached.symbol.file, reached.symbol.line))
        .collect()
}

const ACCESS: &str = "\
namespace Demo;
public interface ISlot { void Put(); int Size { get; } }
public class Open : ISlot
{
    public void Put() { }
    public int Size => 1;
}
public class Bare : ISlot
{
    void ISlot.Put() { }
    int ISlot.Size => 2;
    void Put() { }
    int Size => 2;
}
public class Private : ISlot
{
    void ISlot.Put() { }
    int ISlot.Size => 3;
    private void Put() { }
    private int Size => 3;
}
public class Internal : ISlot
{
    void ISlot.Put() { }
    int ISlot.Size => 4;
    internal void Put() { }
    internal int Size => 4;
}
public class Protected : ISlot
{
    void ISlot.Put() { }
    int ISlot.Size => 5;
    protected internal void Put() { }
    protected virtual int Size => 5;
}
public struct Value : ISlot
{
    void ISlot.Put() { }
    int ISlot.Size => 6;
    void Put() { }
    int Size => 6;
}
public interface IDeep : ISlot
{
    void ISlot.Put() { }
    int ISlot.Size => 7;
}
public class Use
{
    public void Call(ISlot slot) { slot.Put(); }
    public int Read(ISlot slot) => slot.Size;
}
";

#[test]
fn a_member_that_is_not_public_implements_no_interface_member() {
    let (_tree, engine) = build(&[("A.cs", ACCESS)]);
    let (_, graph) = engine.graph_of("A.cs").expect("C# claims the file");

    assert_eq!(
        reached(graph, "Demo.Use.Call"),
        [5, 10, 17, 24, 31, 38, 45].map(|line| ("A.cs", line))
    );
    assert_eq!(
        reached(graph, "Demo.Use.Read"),
        [6, 11, 18, 25, 32, 39, 46].map(|line| ("A.cs", line))
    );
}

const NAMED: &str = "\
namespace Demo;
public interface IFirst { void Go(); int Size { get; } }
public interface ISecond { void Go(); int Size { get; } }
public interface IOf<T> { void Go(); int Size { get; } }
public interface IBelow : IFirst { new void Go(); }
public interface IThird { void Go(); int Size { get; } }
public class Each : IFirst, ISecond, IOf<int>, IOf<string>
{
    void IFirst.Go() { }
    int IFirst.Size => 1;
    void ISecond.Go() { }
    int ISecond.Size => 2;
    void IOf<int>.Go() { }
    int IOf<int>.Size => 3;
    void Demo.IOf<string>.Go() { }
    int Demo.IOf<string>.Size => 4;
}
public class Mixed : IThird, ISecond
{
    void IThird.Go() { }
    int IThird.Size => 5;
    public void Go() { }
    public int Size => 6;
}
public class Both : IBelow
{
    void IFirst.Go() { }
    void IBelow.Go() { }
    public int Size => 7;
}
public class Use
{
    public void First(IFirst it) { it.Go(); }
    public int FirstSize(IFirst it) => it.Size;
    public void Second(ISecond it) { it.Go(); }
    public int SecondSize(ISecond it) => it.Size;
    public void Of(IOf<int> it) { it.Go(); }
    public int OfSize(IOf<int> it) => it.Size;
    public void Below(IBelow it) { it.Go(); }
}
";

/// `Same` names its interface by an alias of the interface's own name, and `Renamed` by one of another name, which the
/// graph does not read.
const ALIASED: &str = "\
using IFirst = Demo.IFirst;
using Other = Demo.ISecond;
namespace Aliased;
public class Same : IFirst { void IFirst.Go() { } int IFirst.Size => 8; }
public class Renamed : Other { void Other.Go() { } int Other.Size => 9; }
";

#[test]
fn an_explicit_implementation_is_reached_through_the_interface_it_names_alone() {
    let (_tree, engine) = build(&[("A.cs", NAMED)]);
    let (_, graph) = engine.graph_of("A.cs").expect("C# claims the file");

    for (user, lines) in [
        ("First", vec![5, 9, 27]),
        ("FirstSize", vec![10, 29]),
        ("Second", vec![11, 22]),
        ("SecondSize", vec![12, 23]),
        ("Of", vec![13, 15]),
        ("OfSize", vec![14, 16]),
        ("Below", vec![28]),
    ] {
        let lines: Vec<(&str, u32)> = lines.into_iter().map(|line| ("A.cs", line)).collect();
        assert_eq!(reached(graph, &format!("Demo.Use.{user}")), lines, "{user}");
    }
}

const HIDDEN: &str = "\
namespace Demo;
public interface IKept { void Kept(); void Go(); }
public class Root
{
    public virtual void Go() { }
    public virtual int Size => 0;
    public virtual void Kept() { }
}
public class Plain : Root
{
    public override void Go() { }
    public override int Size => 1;
    private void Kept(int other) { }
}
public class Again : Plain, IKept
{
    public new virtual void Go() { }
    public new virtual int Size => 2;
    private new void Kept() { }
    void IKept.Kept() { }
}
public class Middle : Again
{
    public override void Go() { }
    public override int Size => 3;
}
public class Last : Middle
{
    public override void Go() { }
    public override int Size => 4;
    public override void Kept() { }
}
public class Twice : Last
{
    public new virtual int Size => 5;
}
public class Under : Twice
{
    public override int Size => 6;
}
public class Use
{
    public void Top(Root it) { it.Go(); }
    public int TopSize(Root it) => it.Size;
    public void Anew(Again it) { it.Go(); }
    public int AnewSize(Again it) => it.Size;
    public int TwiceSize(Twice it) => it.Size;
    public void Private(Root it) { it.Kept(); }
    public void Mapped(IKept it) { it.Go(); }
}
";

#[test]
fn an_override_overrides_the_member_its_nearest_base_declares_anew_and_none_above_it() {
    let (_tree, engine) = build(&[("A.cs", HIDDEN)]);
    let (_, graph) = engine.graph_of("A.cs").expect("C# claims the file");

    for (user, lines) in [
        ("Top", vec![11]),
        ("TopSize", vec![12]),
        ("Anew", vec![24, 29]),
        ("AnewSize", vec![25, 30]),
        ("TwiceSize", vec![39]),
        ("Private", vec![31]),
        ("Mapped", vec![17, 24, 29]),
    ] {
        let lines: Vec<(&str, u32)> = lines.into_iter().map(|line| ("A.cs", line)).collect();
        assert_eq!(reached(graph, &format!("Demo.Use.{user}")), lines, "{user}");
    }
}

/// `Near` is declared anew as `internal` and overridden so, and `Far` is overridden as `public`, which C# allows below
/// an `internal` one only in another assembly. The graph reads the access and no assembly, so one file holds both here.
const INTERNAL: &str = "\
namespace Demo;
public class Root
{
    internal virtual void Near() { }
    public virtual void Far() { }
}
public class Again : Root
{
    internal new virtual void Near() { }
    internal new virtual void Far() { }
}
public class Last : Again
{
    internal override void Near() { }
    public override void Far() { }
}
public class Use
{
    public void TopNear(Root it) { it.Near(); }
    public void AnewNear(Again it) { it.Near(); }
    public void TopFar(Root it) { it.Far(); }
}
";

#[test]
fn an_internal_member_declared_anew_ends_an_override_of_its_access_alone() {
    let (_tree, engine) = build(&[("A.cs", INTERNAL)]);
    let (_, graph) = engine.graph_of("A.cs").expect("C# claims the file");

    assert_eq!(reached(graph, "Demo.Use.TopNear"), []);
    assert_eq!(reached(graph, "Demo.Use.AnewNear"), [("A.cs", 14)]);
    assert_eq!(reached(graph, "Demo.Use.TopFar"), [("A.cs", 15)]);
}

/// `Same` starts a line of its own beside `Root`'s, as its parameter's type is another one in each case, which the text
/// of the two does not show.
const NEAR_ALIKE: &str = "\
namespace One { public class Key { } }
namespace Two { public class Key { } }
namespace Demo {
public class Root
{
    public virtual void Null(int key) { }
    public virtual void Of(int key) { }
    public virtual void Named(One.Key key) { }
}
public class Same<T> : Root
{
    public virtual void Null(int? key) { }
    public virtual void Of(T key) { }
    public virtual void Named(Two.Key key) { }
}
public class Last : Same<string>
{
    public override void Null(int key) { }
    public override void Of(int key) { }
    public override void Named(One.Key key) { }
}
public class Use
{
    public void CallNull(Root it) { it.Null(1); }
    public void CallOf(Root it) { it.Of(1); }
    public void CallNamed(Root it) { it.Named(null); }
}
}
";

#[test]
fn a_member_of_another_parameter_type_ends_no_override_of_the_one_above_it() {
    let (_tree, engine) = build(&[("A.cs", NEAR_ALIKE)]);
    let (_, graph) = engine.graph_of("A.cs").expect("C# claims the file");

    assert_eq!(reached(graph, "Demo.Use.CallNull"), [("A.cs", 18)]);
    assert_eq!(reached(graph, "Demo.Use.CallOf"), [("A.cs", 19)]);
    assert_eq!(reached(graph, "Demo.Use.CallNamed"), [("A.cs", 20)]);
}

const BRIDGED: &str = "\
namespace Demo;
public enum Mode { On }
public interface IHost { void Probe(); int Size { get; } Mode Mode { get; } }
public abstract class Host : IHost
{
    void IHost.Probe() { Probe(); }
    int IHost.Size => Size;
    Mode IHost.Mode => Mode.On;
    protected abstract void Probe();
    protected abstract int Size { get; }
}
public class Real : Host
{
    protected override void Probe() { }
    protected override int Size => 1;
}
public class Deep : Real, IHost
{
    void IHost.Probe() { Probe(); }
    int IHost.Size => Size;
    public Mode Read() => Mode.On;
}
public interface IWide : IHost
{
    void IHost.Probe() { }
    void Again() { Probe(); }
}
public interface IOther { void Probe(int depth); }
public class Outer : Outside, IHost, IOther
{
    void IOther.Probe(int depth) { }
    public void Again() { Probe(); }
}
public class Batch<T> { }
public interface IPipe<T> { void Send(T it); }
public interface ISend { void Send<T>(Batch<T> it); }
public abstract class Pipe<TItem> : IPipe<Batch<TItem>>, ISend
{
    void IPipe<Batch<TItem>>.Send(Batch<TItem> it) { Send(it); }
    void ISend.Send<T>(Batch<T> it) { Send(it); }
    protected abstract void Send(Batch<TItem> it);
    protected abstract void Send<T>(Batch<T> it);
}
public class Text : Pipe<string>
{
    protected override void Send(Batch<string> it) { }
    protected override void Send<T>(Batch<T> it) { }
}
public interface IRun { void Run(); int Length => 2; }
public class Around
{
    static void Run() { }
    static int Length => 1;
    public class Inner : IRun
    {
        void IRun.Run() { Run(); }
        int IRun.Length => Length;
    }
}
";

#[test]
fn a_bare_name_finds_no_explicit_implementation() {
    let (_tree, engine) = build(&[("A.cs", BRIDGED)]);
    let (_, graph) = engine.graph_of("A.cs").expect("C# claims the file");
    let reached = |name: &str, line: u32| {
        let mut selector = Selector::new(name, None);
        selector.line = Some(line);
        let walk = (graph.callees(selector, Limits::new(1))).expect("the name is defined");
        let mut lines: Vec<(u32, Option<u32>)> = (walk.reached.iter())
            .map(|reached| {
                let through = reached.through.as_ref().map(|through| through.line);
                (reached.symbol.line, through)
            })
            .collect();
        lines.sort_unstable();
        lines
    };

    assert_eq!(reached("Demo.Host.Probe", 6), [(9, None), (14, Some(9))]);
    assert_eq!(reached("Demo.Host.Size", 7), [(15, Some(10))]);
    assert_eq!(reached("Demo.Host.Mode", 8), []);
    assert_eq!(reached("Demo.Deep.Probe", 19), [(14, None)]);
    assert_eq!(reached("Demo.Deep.Size", 20), [(15, None)]);
    assert_eq!(reached("Demo.Deep.Read", 21), []);
    assert_eq!(reached("Demo.IWide.Again", 26), [(3, None), (25, Some(3))]);
    assert_eq!(reached("Demo.Outer.Again", 32), []);
    assert_eq!(
        reached("Demo.Pipe`1.Send", 39),
        [(41, None), (46, Some(41))]
    );
    assert_eq!(
        reached("Demo.Pipe`1.Send", 40),
        [(42, None), (47, Some(42))]
    );
    assert_eq!(reached("Demo.Around.Inner.Run", 56), []);
    assert_eq!(reached("Demo.Around.Inner.Length", 57), []);
}

#[test]
fn an_explicit_implementation_is_read_by_the_name_it_writes_for_its_interface() {
    let (_tree, engine) = build(&[("A.cs", NAMED), ("B.cs", ALIASED)]);
    let (_, graph) = engine.graph_of("A.cs").expect("C# claims the file");
    let in_aliased = |user: &str| -> Vec<u32> {
        (reached(graph, user).into_iter())
            .filter(|&(file, _)| file == "B.cs")
            .map(|(_, line)| line)
            .collect()
    };

    assert_eq!(in_aliased("Demo.Use.First"), [4]);
    assert_eq!(in_aliased("Demo.Use.FirstSize"), [4]);
    assert_eq!(in_aliased("Demo.Use.Second"), [0; 0]);
    assert_eq!(in_aliased("Demo.Use.SecondSize"), [0; 0]);
}

#[test]
fn a_public_member_implements_the_interface_that_another_part_of_its_class_names() {
    let (_tree, engine) = build(&[
        (
            "A.cs",
            "namespace Demo;\npublic interface ISlot { void Put(); }\npublic partial class Halves : ISlot { }\n",
        ),
        (
            "B.cs",
            "namespace Demo;\npublic partial class Halves { public void Put() { } }\n",
        ),
        (
            "C.cs",
            "namespace Demo;\npublic class Use { public void Call(ISlot slot) { slot.Put(); } }\n",
        ),
    ]);
    let (_, graph) = engine.graph_of("A.cs").expect("C# claims the file");

    assert_eq!(reached(graph, "Demo.Use.Call"), [("B.cs", 2)]);
}
