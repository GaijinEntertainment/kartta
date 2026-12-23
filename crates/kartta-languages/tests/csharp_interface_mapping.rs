//! A call or a use bound to an interface's member reaches the members that C#'s interface mapping takes for it (C#
//! standard `interfaces.md`:1121-1160).
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Graph, Limits};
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
