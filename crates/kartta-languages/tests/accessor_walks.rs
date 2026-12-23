//! A C# or Kotlin property is one symbol whose code holds the bodies of both accessors. A walk through a use of it
//! takes the calls of the accessor the use runs, the getter's for a read and the setter's for a write (C# standard
//! `classes.md`:3787 and :3872, Kotlin specification `declarations.md`:1438), and neither reaches its initializer's,
//! which run when the property is created (`declarations.md`:1341).
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Graph, Limits, Walk};
use tempfile::TempDir;

const BOX_CS: &str = "namespace Demo
{
    public class Box
    {
        private int start;
        public int Index
        {
            get { return Load(); }
            set { start = value; Save(); }
        }
        public int Line { get => Load(); set => Save(); }
        public int Seeded { get => Load(); set { field = value; Save(); } } = Seed();
        public int Twice => Index * 2;
        public int Wrapped { get => Index; set => Index = value; }
        public int Load() => 1;
        public void Save() { }
        public static int Seed() => 1;
        public int Reads() => Index;
        public void Writes() { Index = 1; }
        public void Updates() { Index += 1; }
        public int ReadsLine() => Line;
        public void WritesLine() { Line = 1; }
        public int ReadsSeeded() => Seeded;
        public void WritesSeeded() { Seeded = 1; }
        public int ReadsTwice() => Twice;
        public int ReadsWrapped() => Wrapped;
        public void WritesWrapped() { Wrapped = 1; }
        public void ReadsThenWrites() { Reads(); Index = 1; }
    }
}
";

const BOX_KT: &str = "package demo

class Box {
    private var start = 0
    var index: Int
        get() { return load() }
        set(value) { start = value; save() }
    var line: Int get() { return load() } set(value) { save() }
    var seeded: Int = seed()
        get() = load()
        set(value) { field = value; save() }
    val twice: Int get() = index * 2
    var wrapped: Int
        get() = index
        set(value) { index = value }
    fun load(): Int = 1
    fun save() { }
    fun seed(): Int = 1
    fun reads(): Int = index
    fun writes() { index = 1 }
    fun updates() { index += 1 }
    fun readsLine(): Int = line
    fun writesLine() { line = 1 }
    fun readsSeeded(): Int = seeded
    fun writesSeeded() { seeded = 1 }
    fun readsTwice(): Int = twice
    fun readsWrapped(): Int = wrapped
    fun writesWrapped() { wrapped = 1 }
    fun readsThenWrites() { reads(); index = 1 }
}
";

struct Built {
    engine: Engine,
    owner: &'static str,
    /// Spells a member of the C# class as the language of the tree does.
    spell: fn(&str) -> String,
    _tree: TempDir,
}

fn built(file: &str, source: &str, language: &str, owner: &'static str) -> Built {
    let tree = TempDir::new().expect("create the tree");
    fs::write(tree.path().join(file), source).expect("write the source");
    let engine = Engine::build(
        tree.path(),
        &BuildOptions::default(),
        kartta_languages::select([language]).expect("the language is known"),
        None,
    )
    .expect("build the engine")
    .engine;
    let spell = if language == "csharp" {
        |name: &str| name.to_owned()
    } else {
        |name: &str| name[..1].to_lowercase() + &name[1..]
    };
    Built {
        engine,
        owner,
        spell,
        _tree: tree,
    }
}

fn trees() -> [Built; 2] {
    [
        built("Box.cs", BOX_CS, "csharp", "Demo.Box"),
        built("Box.kt", BOX_KT, "kotlin", "demo.Box"),
    ]
}

fn reached(walk: &Walk<'_>) -> Vec<(String, u32)> {
    let mut reached: Vec<(String, u32)> = (walk.reached.iter())
        .map(|reached| (reached.symbol.name.to_owned(), reached.depth))
        .collect();
    reached.sort_unstable();
    reached
}

impl Built {
    fn graph(&self) -> &Graph {
        let (_, graph) = self.engine.graphs().next().expect("the tree has a graph");
        graph
    }

    fn name(&self, member: &str) -> String {
        format!("{}.{}", self.owner, (self.spell)(member))
    }

    fn members(&self, members: &[(&str, u32)]) -> Vec<(String, u32)> {
        let mut members: Vec<(String, u32)> = (members.iter())
            .map(|&(name, depth)| ((self.spell)(name), depth))
            .collect();
        members.sort_unstable();
        members
    }

    #[track_caller]
    fn assert_callees(&self, name: &str, expected: &[(&str, u32)]) {
        let name = self.name(name);
        let walk = (self.graph().callees(name.as_str(), Limits::new(3))).expect("it is defined");
        assert_eq!(
            reached(&walk),
            self.members(expected),
            "the callees of {name}"
        );
    }

    #[track_caller]
    fn assert_callers(&self, name: &str, expected: &[(&str, u32)]) {
        let name = self.name(name);
        let walk = (self.graph().callers(name.as_str(), Limits::new(2))).expect("it is defined");
        assert_eq!(
            reached(&walk),
            self.members(expected),
            "the callers of {name}"
        );
    }

    fn path(&self, from: &str, to: &str) -> Option<Vec<String>> {
        let (from, to) = (self.name(from), self.name(to));
        let path = (self.graph())
            .call_path(from.as_str(), to.as_str(), Limits::new(5))
            .expect("both are defined");
        (path.found).then(|| {
            (path.hops.iter())
                .map(|hop| hop.symbol.name.to_owned())
                .collect()
        })
    }
}

#[test]
fn a_walk_over_callees_takes_the_calls_of_the_accessor_a_use_runs() {
    for tree in trees() {
        tree.assert_callees("Reads", &[("Index", 1), ("Load", 2)]);
        tree.assert_callees("Writes", &[("Index", 1), ("Save", 2)]);
        tree.assert_callees("Updates", &[("Index", 1), ("Load", 2), ("Save", 2)]);
        tree.assert_callees("Index", &[("Load", 1), ("Save", 1)]);
    }
}

#[test]
fn accessors_written_on_one_line_are_told_apart() {
    for tree in trees() {
        tree.assert_callees("ReadsLine", &[("Line", 1), ("Load", 2)]);
        tree.assert_callees("WritesLine", &[("Line", 1), ("Save", 2)]);
    }
}

#[test]
fn a_write_reaches_what_an_init_accessor_calls() {
    let tree = built(
        "Disk.cs",
        "namespace Demo
{
    public class Disk
    {
        public Disk(int size) { Size = size; }
        public int Size { get => Load(); init => Save(); }
        public int Load() => 1;
        public void Save() { }
        public int Reads() => Size;
    }
}
",
        "csharp",
        "Demo.Disk",
    );

    tree.assert_callees("Reads", &[("Size", 1), ("Load", 2)]);
    tree.assert_callees("Disk", &[("Size", 1), ("Save", 2)]);
    tree.assert_callers("Save", &[("Size", 1), ("Disk", 2)]);
}

#[test]
fn a_use_runs_no_call_of_the_property_s_initializer() {
    for tree in trees() {
        tree.assert_callees("ReadsSeeded", &[("Seeded", 1), ("Load", 2)]);
        tree.assert_callees("WritesSeeded", &[("Seeded", 1), ("Save", 2)]);
        tree.assert_callees("Seeded", &[("Load", 1), ("Save", 1), ("Seed", 1)]);
        tree.assert_callers("Seed", &[("Seeded", 1)]);
    }
}

#[test]
fn an_accessor_s_own_uses_of_a_property_run_apart_too() {
    for tree in trees() {
        tree.assert_callees("ReadsTwice", &[("Twice", 1), ("Index", 2), ("Load", 3)]);
        tree.assert_callees("ReadsWrapped", &[("Wrapped", 1), ("Index", 2), ("Load", 3)]);
        tree.assert_callees(
            "WritesWrapped",
            &[("Wrapped", 1), ("Index", 2), ("Save", 3)],
        );
    }
}

#[test]
fn a_property_reached_twice_is_listed_once_and_followed_through_each_accessor() {
    for tree in trees() {
        tree.assert_callees(
            "ReadsThenWrites",
            &[("Reads", 1), ("Index", 1), ("Save", 2), ("Load", 3)],
        );
    }
}

#[test]
fn a_use_of_a_parent_s_property_reaches_the_calls_of_the_accessor_it_runs_below() {
    let tree = built(
        "Disk.cs",
        "namespace Demo
{
    public interface IShape { int Size { get; set; } }
    public class Disk : IShape
    {
        public int Size { get => Load(); set => Save(); }
        public int Load() => 1;
        public void Save() { }
        public int Reads(IShape other) => other.Size;
        public void Writes(IShape other) { other.Size = 1; }
    }
}
",
        "csharp",
        "Demo.Disk",
    );

    tree.assert_callees("Reads", &[("Size", 1), ("Load", 2)]);
    tree.assert_callees("Writes", &[("Size", 1), ("Save", 2)]);
    tree.assert_callers("Load", &[("Size", 1), ("Reads", 2)]);
    tree.assert_callers("Save", &[("Size", 1), ("Writes", 2)]);
}

#[test]
fn a_call_path_takes_a_property_again_in_the_accessor_a_longer_way_runs() {
    let tree = built(
        "Disk.cs",
        "namespace Demo
{
    public class Disk
    {
        public int Size { get => Load(); set => Save(); }
        public int Load() { Save(); return 1; }
        public void Save() { }
        public int Reads() => Size;
        public void Writes() { Size = 1; }
    }
}
",
        "csharp",
        "Demo.Disk",
    );
    let names = |names: &[&str]| Some(names.iter().map(ToString::to_string).collect());

    assert_eq!(tree.path("Writes", "Save"), names(&["Writes", "Size"]));
    assert_eq!(
        tree.path("Reads", "Save"),
        names(&["Reads", "Size", "Load"])
    );
}

#[test]
fn a_walk_over_callers_goes_on_to_the_uses_that_run_the_accessor_that_calls() {
    for tree in trees() {
        tree.assert_callers(
            "Save",
            &[
                ("Index", 1),
                ("Line", 1),
                ("Seeded", 1),
                ("Writes", 2),
                ("Updates", 2),
                ("Wrapped", 2),
                ("ReadsThenWrites", 2),
                ("WritesLine", 2),
                ("WritesSeeded", 2),
            ],
        );
        tree.assert_callers(
            "Index",
            &[
                ("Twice", 1),
                ("Wrapped", 1),
                ("Reads", 1),
                ("Writes", 1),
                ("Updates", 1),
                ("ReadsThenWrites", 1),
                ("ReadsTwice", 2),
                ("ReadsWrapped", 2),
                ("WritesWrapped", 2),
            ],
        );
    }
}

#[test]
fn a_call_path_goes_through_the_accessor_each_use_runs() {
    for tree in trees() {
        assert_eq!(tree.path("Reads", "Save"), None);
        assert_eq!(tree.path("Writes", "Load"), None);
        assert_eq!(tree.path("ReadsWrapped", "Save"), None);
        assert_eq!(
            tree.path("WritesWrapped", "Save"),
            Some(
                ["WritesWrapped", "Wrapped", "Index"]
                    .map(tree.spell)
                    .to_vec()
            )
        );
        assert_eq!(
            tree.path("Index", "Save"),
            Some(vec![(tree.spell)("Index")])
        );
    }
}
