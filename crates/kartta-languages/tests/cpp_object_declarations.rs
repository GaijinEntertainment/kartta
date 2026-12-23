//! What a C++ object declared with an initializer in parentheses or braces calls: its class's constructor, else the
//! class, where a `new` of the class calls the class. An object declared with no initializer calls them too, and
//! narrows no call through a parent. A braced construction, `T{...}`, calls what `T(...)` calls. A construction of an
//! enumeration or of an alias of no class calls nothing, and a call in a C source, or in a header that C sources and
//! no C++ source include, binds no type.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Selector};
use tempfile::TempDir;

const CONSTRUCTIONS: &str = "namespace lib
{
struct Other
{
\tOther(int) {}
};
struct Third
{
\tThird(int) {}
};
struct Fourth
{
\tFourth(int) {}
};
struct Plain
{
\tint at;
};
struct Fifth
{
\tFifth() {}
};
struct Sixth
{
\tSixth(int) {}
};
struct Seventh
{
\tSeventh(int) {}
};
}

struct Holder
{
\tlib::Seventh member{7};
};

void stack() { lib::Other b(2); }
void brace() { lib::Third c{3}; }
void heap() { auto *d = new lib::Fourth(4); }
void plain() { lib::Plain e{}; }
void bare() { lib::Fifth f; }
void misread() { lib::Sixth g(at); }
";

const DISPATCH: &str = "class Base
{
public:
\tvirtual void run();
};
class Left : public Base
{
public:
\tvoid run() override;
};
class Right : public Base
{
public:
\tvoid run() override;
};

void declared(Base *b) { Left l; b->run(); }
void braced(Base *b) { Left l{}; b->run(); }
";

const BRACED: &str = "struct Flat
{
\tint a;
};
struct Made
{
\tMade(int) {}
};
class Base
{
public:
\tvirtual void run();
};
class Left : public Base
{
public:
\tvoid run() override;
};
class Right : public Base
{
public:
\tvoid run() override;
};

void flat_braced() { Flat{}; }
void flat_parenthesized() { Flat(); }
void made_braced() { take(Made{1}); }
void made_parenthesized() { take(Made(1)); }
void left_braced(Base *b) { Left{}; b->run(); }
void left_parenthesized(Base *b) { Left(); b->run(); }
";

const NO_CLASS: &str = "enum Mode
{
\tOn
};
namespace ns
{
enum class Level
{
\tLow
};
}
typedef double Real;
using Count = unsigned;
typedef int Grid[4];
typedef enum
{
\tRed
} Shade;
struct Box
{
\tBox() {}
};
typedef Box *BoxPointer;
using Handle = Box *;
typedef Mode Moded;
typedef ns::Level Leveled;
typedef Real Realer;
typedef struct
{
\tint a;
} Anon;
typedef Box Crate;
namespace wrap
{
typedef Mode Mode;
}
enum Shape
{
\tRound
};
namespace rooted
{
struct Shape
{
\tShape() {}
};
typedef ::Shape Global;
}
namespace kinds
{
enum Kind
{
\tFirst
};
}
namespace apart
{
typedef Kind Kind;
}
typedef wrap::Mode Wrapped;
typedef apart::Kind Aparted;
namespace other
{
struct Level
{
\tLevel() {}
};
}
namespace ns
{
typedef Level Inner;
}
typedef Looped Loop;
typedef Loop Looped;
#ifdef WIDE
typedef Real Num;
#else
typedef Real Num;
#endif
typedef Num Value;
using Word = std::uint16_t;
typedef __m128 Lane;
typedef Word Worded;
using Text = std::string;
typedef void (*Hook)(int);
typedef void Visitor(int);

void mode_declared() { Mode m; }
void mode_parenthesized() { Mode m(On); }
void mode_braced() { Mode m{}; }
void mode_converted() { auto m = Mode(1); }
void level_braced() { auto l = ns::Level{}; }
void real_declared() { Real r; }
void count_braced() { auto c = Count{}; }
void grid_declared() { Grid g; }
void shade_declared() { Shade s; }
void box_pointer_declared() { BoxPointer p; }
void handle_declared() { Handle h; }
void moded_declared() { Moded m; }
void leveled_declared() { Leveled l; }
void realer_declared() { Realer r; }
void wrapped_declared() { wrap::Mode m; }
void inner_declared() { ns::Inner i; }
void other_declared() { other::Level l; }
void loop_declared() { Loop l; }
void global_declared() { rooted::Global g; }
void wrapped_alias_declared() { Wrapped w; }
void aparted_declared() { Aparted a; }
void anon_declared() { Anon a; }
void crate_declared() { Crate c; }
void value_declared() { Value v; }
void word_converted() { auto w = Word(1); }
void lane_declared() { Lane l; }
void worded_braced() { auto w = Worded{}; }
void text_declared() { Text t; }
void hook_declared() { Hook h; }
void hook_converted() { auto h = Hook(at); }
void visitor_declared() { Visitor v; }
";

const C_TYPES: &str = "struct thing { int x; };
struct stat { int size; };
int stat(const char *path, struct stat *out) { return out->size; }
union pick { int a; };
enum mode { ON };
typedef struct thing thing_t;
";

const C_CALLS: &str = "#include \"../inc/thing.h\"
int use(void) { return thing(1); }
int stat_of(const char *p) { struct stat s; return stat(p, &s); }
int others(void) { pick(1); mode(1); thing_t(1); return 0; }
int declared(void) { thing_t t = {1}; return t.x; }
";

const C_HEADER: &str = "#include \"thing.h\"
static inline int in_header(void) { return thing(2).x; }
";

const CPP_OF_C_SYNTAX: &str = "#include \"../inc/thing.h\"
int use_cpp() { return thing(1).x; }
";

const C_FILES: [(&str, &str); 4] = [
    ("inc/thing.h", C_TYPES),
    ("inc/inline.h", C_HEADER),
    ("src/use.c", C_CALLS),
    ("src/use.cpp", CPP_OF_C_SYNTAX),
];

const POINT: &str = "struct point { int x; };
static inline struct point origin(void) { struct point at = {0}; return point(at); }
";

const INCLUDES_POINT: &str = "#include \"point.h\"\n";

const INCLUDES_WRAPPER: &str = "#include \"wrapper.h\"\n";

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        let path = tree.path().join(path);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).expect("the directory is made");
        }
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(&["cpp"]).expect("every name is known");
    let mut options = BuildOptions::default();
    options.stamps = true;
    let outcome = Engine::build(tree.path(), &options, languages, None).expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn callees(engine: &Engine, path: &str, name: &str) -> Vec<String> {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let callees = graph
        .callees(name, Limits::new(1))
        .expect("the name is defined");
    (callees.reached.iter())
        .map(|reached| reached.symbol.qualified_name.to_owned())
        .collect()
}

#[test]
fn an_object_declared_with_parentheses_or_braces_calls_the_constructor_else_the_class() {
    let (_tree, engine) = build(&[("a.cpp", CONSTRUCTIONS)]);

    let bound: Vec<Vec<String>> = ["stack", "brace", "heap", "plain"]
        .iter()
        .map(|caller| callees(&engine, "a.cpp", caller))
        .collect();
    assert_eq!(
        bound,
        [
            ["Other::Other"],
            ["Third::Third"],
            ["lib::Fourth"],
            ["lib::Plain"]
        ]
    );
}

#[test]
fn an_object_declared_without_an_initializer_or_read_as_a_function_calls_the_constructor() {
    let (_tree, engine) = build(&[("a.cpp", CONSTRUCTIONS)]);

    let bound: Vec<Vec<String>> = ["bare", "misread"]
        .iter()
        .map(|caller| callees(&engine, "a.cpp", caller))
        .collect();
    assert_eq!(bound, [["Fifth::Fifth"], ["Sixth::Sixth"]]);
}

#[test]
fn an_object_declared_without_an_initializer_narrows_no_call_through_a_parent() {
    let (_tree, engine) = build(&[("a.cpp", DISPATCH)]);

    let reached = |caller| {
        let mut callees = callees(&engine, "a.cpp", caller);
        callees.sort_unstable();
        callees
    };
    assert_eq!(
        reached("declared"),
        ["Base::run", "Left", "Left::run", "Right::run"]
    );
    assert_eq!(reached("braced"), ["Base::run", "Left", "Left::run"]);
    let (_, graph) = engine
        .graph_of("a.cpp")
        .expect("a language claims the file");
    let callers = graph
        .callers("Right::run", Limits::new(1))
        .expect("the name is defined");
    let names: Vec<&str> = (callers.reached.iter())
        .map(|reached| reached.symbol.qualified_name)
        .collect();
    assert_eq!(names, ["declared"]);
}

#[test]
fn a_braced_construction_calls_what_its_parenthesized_form_calls() {
    let (_tree, engine) = build(&[("a.cpp", BRACED)]);

    let reached = |caller: &str| {
        let mut callees = callees(&engine, "a.cpp", caller);
        callees.sort_unstable();
        callees
    };
    for (class, bound) in [
        ("flat", &["Flat"][..]),
        ("made", &["Made"]),
        ("left", &["Base::run", "Left", "Left::run"]),
    ] {
        assert_eq!(reached(&format!("{class}_braced")), bound);
        assert_eq!(reached(&format!("{class}_parenthesized")), bound);
    }
}

#[test]
fn a_construction_of_an_enumeration_or_an_alias_of_no_class_calls_nothing() {
    let (_tree, engine) = build(&[("a.cpp", NO_CLASS)]);

    let (_, graph) = engine
        .graph_of("a.cpp")
        .expect("a language claims the file");
    for caller in [
        "mode_declared",
        "mode_parenthesized",
        "mode_braced",
        "mode_converted",
        "level_braced",
        "real_declared",
        "count_braced",
        "grid_declared",
        "shade_declared",
        "box_pointer_declared",
        "handle_declared",
        "moded_declared",
        "leveled_declared",
        "realer_declared",
        "wrapped_declared",
        "inner_declared",
        "global_declared",
        "wrapped_alias_declared",
        "aparted_declared",
        "value_declared",
        "word_converted",
        "lane_declared",
        "worded_braced",
        "hook_declared",
        "hook_converted",
        "visitor_declared",
    ] {
        let callees = graph
            .callees(caller, Limits::new(1))
            .expect("the name is defined");
        assert_eq!(
            (callees.reached.len(), callees.unresolved),
            (0, 0),
            "{caller}"
        );
    }
    assert_eq!(callees(&engine, "a.cpp", "anon_declared"), ["Anon"]);
    assert_eq!(callees(&engine, "a.cpp", "crate_declared"), ["Crate"]);
    assert_eq!(
        callees(&engine, "a.cpp", "other_declared"),
        ["Level::Level"]
    );
    assert_eq!(callees(&engine, "a.cpp", "loop_declared"), ["Loop"]);
    let text = graph
        .callees("text_declared", Limits::new(1))
        .expect("the name is defined");
    assert_eq!(
        (text.reached.len(), text.unresolved),
        (0, 1),
        "an alias of a std class constructs the library's class, which the graph does not hold"
    );
}

#[test]
fn a_member_its_class_initializes_with_braces_calls_the_constructor_from_its_file() {
    let (_tree, engine) = build(&[("a.cpp", CONSTRUCTIONS)]);

    let (_, graph) = engine
        .graph_of("a.cpp")
        .expect("a language claims the file");
    let callers = graph
        .callers("Seventh::Seventh", Limits::new(1))
        .expect("the name is defined");
    let files: Vec<&str> = (callers.file_scope.iter())
        .map(|scope| scope.file)
        .collect();
    assert_eq!(files, ["a.cpp"]);
}

#[test]
fn a_call_in_a_c_source_binds_no_type_where_a_header_or_a_cpp_source_constructs_it() {
    let (_tree, engine) = build(&C_FILES);

    let bound = |path, caller| {
        let (_, graph) = engine.graph_of(path).expect("a language claims the file");
        let callees = graph
            .callees(caller, Limits::new(1))
            .expect("the name is defined");
        (callees.reached.iter())
            .map(|reached| format!("{}:{}", reached.symbol.file, reached.symbol.line))
            .collect::<Vec<_>>()
    };
    let bound = [
        bound("src/use.c", "use"),
        bound("src/use.c", "others"),
        bound("src/use.c", "stat_of"),
        bound("inc/inline.h", "in_header"),
        bound("src/use.cpp", "use_cpp"),
    ];
    assert_eq!(
        bound,
        [
            &[][..],
            &[],
            &["inc/thing.h:3"],
            &["inc/thing.h:1"],
            &["inc/thing.h:1"],
        ]
    );
    let (_, graph) = engine
        .graph_of("src/use.c")
        .expect("a language claims the file");
    let callers = graph
        .callers("thing", Limits::new(1))
        .expect("the name is defined");
    let mut callers: Vec<&str> = (callers.reached.iter())
        .map(|reached| reached.symbol.qualified_name)
        .collect();
    callers.sort_unstable();
    assert_eq!(callers, ["in_header", "use_cpp"]);
    let counts = |caller| {
        let walk = graph
            .callees(caller, Limits::new(1))
            .expect("the name is defined");
        (walk.reached.len(), walk.unresolved)
    };
    assert_eq!((counts("use"), counts("declared")), ((0, 1), (0, 0)));
}

#[test]
fn a_call_in_a_c_source_binds_no_type_among_as_many_namesakes_as_the_graph_indexes() {
    let header: String = (0..64)
        .map(|at| format!("struct holder{at} {{ int item; }};\n"))
        .chain(["struct item { int x; };\n".to_owned()])
        .collect();
    let (_tree, engine) = build(&[
        ("inc/items.h", &header),
        (
            "src/use.c",
            "#include \"../inc/items.h\"\nint use(void) { return item(1); }\n",
        ),
        (
            "src/a_use.cpp",
            "#include \"../inc/items.h\"\nint use_cpp() { return item(1).x; }\n",
        ),
    ]);

    let (_, graph) = engine
        .graph_of("src/use.c")
        .expect("a language claims the file");
    let callers = graph
        .callers("item", Limits::new(1))
        .expect("the name is defined");
    let callers: Vec<&str> = (callers.reached.iter())
        .map(|reached| reached.symbol.qualified_name)
        .collect();
    assert_eq!(callers, ["use_cpp"]);
}

/// The definitions `origin` of the header at `path` calls.
fn callees_of_origin(engine: &Engine, path: &str) -> Vec<String> {
    let (_, graph) = engine.graph_of(path).expect("a language claims the file");
    let walk = graph
        .callees(Selector::new("origin", Some(path)), Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| reached.symbol.qualified_name.to_owned())
        .collect()
}

#[test]
fn a_call_in_a_header_that_c_sources_and_no_cpp_source_reach_binds_no_type() {
    let trees: [&[(&str, &str)]; 3] = [
        &[("use.c", INCLUDES_POINT)],
        &[("use.c", INCLUDES_WRAPPER), ("wrapper.h", INCLUDES_POINT)],
        &[("use.c", INCLUDES_POINT), ("apart.h", INCLUDES_POINT)],
    ];

    for tree in trees {
        let files = [&[("point.h", POINT)], tree].concat();
        let (_tree, engine) = build(&files);

        assert!(callees_of_origin(&engine, "point.h").is_empty(), "{tree:?}");
    }
}

#[test]
fn a_call_in_a_header_a_cpp_source_or_no_source_reaches_binds_the_type_it_names() {
    let trees: [&[(&str, &str)]; 5] = [
        &[],
        &[("wrapper.h", INCLUDES_POINT)],
        &[("use.c", INCLUDES_POINT), ("use.cpp", INCLUDES_POINT)],
        &[
            ("use.c", INCLUDES_POINT),
            ("use.cc", INCLUDES_WRAPPER),
            ("wrapper.h", INCLUDES_POINT),
        ],
        &[
            ("use.c", "#include \"wrap.hpp\"\n"),
            ("wrap.hpp", INCLUDES_POINT),
        ],
    ];

    for tree in trees {
        let files = [&[("point.h", POINT)], tree].concat();
        let (_tree, engine) = build(&files);

        assert_eq!(callees_of_origin(&engine, "point.h"), ["point"], "{tree:?}");
    }
}

#[test]
fn a_header_s_calls_follow_the_sources_that_include_it_across_refreshes() {
    let (tree, mut engine) = build(&[("point.h", POINT), ("use.c", INCLUDES_POINT)]);
    let mut bound = vec![callees_of_origin(&engine, "point.h")];

    for source in [Some(INCLUDES_POINT), Some(""), Some(INCLUDES_POINT), None] {
        let path = tree.path().join("use.cpp");
        match source {
            Some(source) => fs::write(path, source).expect("the file is written"),
            None => fs::remove_file(path).expect("the file is removed"),
        }
        let refresh = (engine.refresh_paths(["use.cpp"], None)).expect("the tree refreshes");
        assert_eq!(refresh.errors().count(), 0);
        bound.push(callees_of_origin(&engine, "point.h"));
    }

    assert_eq!(bound, [&[][..], &["point"], &[], &["point"], &[]]);
}
