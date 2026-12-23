//! A C# read of a property runs its get accessor, and a write its set or init accessor (C# standard `classes.md`:3787
//! and :3872): where the accessor has a body, the use is a call of the property. A read or a write that runs an auto
//! accessor, and one of a field, stays a use.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Graph, Limits, SiteQuery};
use tempfile::TempDir;

const BOX: &str = concat!(
    "namespace Demo\n",
    "{\n",
    "    public interface IShape\n",
    "    {\n",
    "        int Area { get; }\n",
    "    }\n",
    "\n",
    "    public class Box\n",
    "    {\n",
    "        private int start;\n",
    "\n",
    "        public int Index\n",
    "        {\n",
    "            get { return start; }\n",
    "            set { start = value; }\n",
    "        }\n",
    "\n",
    "        public int Count { get; set; }\n",
    "\n",
    "        public int Twice => Size() * 2;\n",
    "\n",
    "        public int Mark\n",
    "        {\n",
    "            get;\n",
    "            set { field = value; Size(); }\n",
    "        }\n",
    "\n",
    "        public int Start { get => start; init => start = value; }\n",
    "\n",
    "        public int Size()\n",
    "        {\n",
    "            return 1;\n",
    "        }\n",
    "\n",
    "        public int Line()\n",
    "        {\n",
    "            return Index + Size();\n",
    "        }\n",
    "\n",
    "        public void Move(int to)\n",
    "        {\n",
    "            this.Index = to;\n",
    "        }\n",
    "\n",
    "        public void Bump()\n",
    "        {\n",
    "            Index++;\n",
    "        }\n",
    "\n",
    "        public int Plain()\n",
    "        {\n",
    "            Count = start;\n",
    "            return Count;\n",
    "        }\n",
    "\n",
    "        public int Double()\n",
    "        {\n",
    "            return Twice;\n",
    "        }\n",
    "\n",
    "        public void Touch()\n",
    "        {\n",
    "            Mark = Mark + 1;\n",
    "        }\n",
    "\n",
    "        public int Shape(IShape shape)\n",
    "        {\n",
    "            return shape.Area;\n",
    "        }\n",
    "\n",
    "        public static Box Make()\n",
    "        {\n",
    "            return new Box { Start = 2 };\n",
    "        }\n",
    "    }\n",
    "}\n",
);

const PARTS: &str = "\
namespace Demo;

public interface IMark
{
    int Mark { get; }
}

public class Level : IMark
{
    public virtual int Mark => 1;
}

public partial class Low : IMark
{
    public override int Mark => 2;

    public int Above() => base.Mark;
}

public partial class Low : Level { }
";

fn build() -> (TempDir, Engine) {
    build_from(BOX)
}

fn build_from(source: &str) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("Box.cs"), source).expect("the file is written");
    let languages = kartta_languages::select(["csharp"]).expect("the language is known");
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

fn uses(graph: &Graph, name: &str) -> Vec<(String, u32)> {
    let references = graph
        .references(name, SiteQuery::new(usize::MAX))
        .expect("the name is defined");
    (references.sites.iter())
        .map(|site| (site.site_of.qualified_name.to_owned(), site.line))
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

#[test]
fn a_read_or_a_write_of_a_property_whose_accessors_have_bodies_calls_the_property() {
    let (_tree, engine) = build();
    let (_, graph) = engine.graph_of("Box.cs").expect("C# claims the file");

    assert_eq!(
        callees(graph, "Demo.Box.Line"),
        ["Demo.Box.Index", "Demo.Box.Size"],
        "Index + Size() reads Index, which runs its get accessor's body"
    );
    assert_eq!(
        callees(graph, "Demo.Box.Move"),
        ["Demo.Box.Index"],
        "this.Index = to runs the set accessor's body"
    );
    assert_eq!(
        callees(graph, "Demo.Box.Bump"),
        ["Demo.Box.Index"],
        "Index++ runs the get accessor, then the set accessor"
    );
    assert_eq!(
        callers(graph, "Demo.Box.Index"),
        ["Demo.Box.Line", "Demo.Box.Move", "Demo.Box.Bump"]
    );
}

#[test]
fn a_read_of_an_expression_bodied_property_calls_it_and_reaches_what_its_body_calls() {
    let (_tree, engine) = build();
    let (_, graph) = engine.graph_of("Box.cs").expect("C# claims the file");

    assert_eq!(callees(graph, "Demo.Box.Double"), ["Demo.Box.Twice"]);
    assert_eq!(callees(graph, "Demo.Box.Twice"), ["Demo.Box.Size"]);
}

#[test]
fn an_auto_accessor_runs_no_body_so_its_use_stays_a_use() {
    let (_tree, engine) = build();
    let (_, graph) = engine.graph_of("Box.cs").expect("C# claims the file");

    assert_eq!(
        callees(graph, "Demo.Box.Plain"),
        Vec::<String>::new(),
        "Count's accessors are auto accessors, and start is a field"
    );
    assert_eq!(
        uses(graph, "Demo.Box.Count"),
        [
            ("Demo.Box.Plain".to_owned(), 52),
            ("Demo.Box.Plain".to_owned(), 53)
        ],
        "Count = start writes Count and return Count reads it, each a use"
    );
    assert_eq!(
        callees(graph, "Demo.Box.Touch"),
        ["Demo.Box.Mark"],
        "Mark = Mark + 1 reads Mark through its auto get accessor and writes it through its set accessor's body"
    );
    assert_eq!(
        callees(graph, "Demo.Box.Shape"),
        Vec::<String>::new(),
        "an interface's get accessor declares no body"
    );
}

#[test]
fn an_object_initializer_calls_the_init_accessor_it_runs() {
    let (_tree, engine) = build();
    let (_, graph) = engine.graph_of("Box.cs").expect("C# claims the file");

    assert!(
        callees(graph, "Demo.Box.Make").contains(&"Demo.Box.Start".to_owned()),
        "Start = 2 in new Box {{ Start = 2 }} runs Start's init accessor: {:?}",
        callees(graph, "Demo.Box.Make")
    );
}

#[test]
fn a_read_on_base_calls_the_property_of_the_class_another_part_extends() {
    let (_tree, engine) = build_from(PARTS);
    let (_, graph) = engine.graph_of("Box.cs").expect("C# claims the file");

    assert_eq!(
        callees(graph, "Demo.Low.Above"),
        ["Demo.Level.Mark"],
        "the first part names an interface alone, whose property base does not read"
    );
}
