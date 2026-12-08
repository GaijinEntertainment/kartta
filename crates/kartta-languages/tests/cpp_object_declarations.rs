//! What a C++ object declared with an initializer in parentheses or braces calls: its class's constructor, else the
//! class, where a `new` of the class calls the class. An object declared with no initializer calls them too, and
//! narrows no call through a parent. A braced construction, `T{...}`, calls what `T(...)` calls. A construction of an
//! enumeration or of an alias of no class calls nothing.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits};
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
";

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let languages = kartta_languages::select(&["cpp"]).expect("every name is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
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
