//! What an Objective-C or an Objective-C++ file gives the `cpp` family's graph: its definitions, which a C or C++ call
//! binds across the family.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fmt::Write as _;
use std::fs;

use kartta::{BuildOptions, Engine, Limits, confidence};
use tempfile::TempDir;

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        fs::write(tree.path().join(path), source).expect("the file is written");
    }
    let outcome = Engine::build(
        tree.path(),
        &BuildOptions::default(),
        kartta_languages::all(),
        None,
    )
    .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

#[test]
fn a_function_an_objective_cpp_file_defines_is_found_and_bound_from_cpp() {
    let (_tree, engine) = build(&[
        ("m.mm", "int objcTwice(int x) { return x * 2; }\n"),
        (
            "u.cpp",
            "int objcTwice(int x);\n\nint cppUser(int x) { return objcTwice(x); }\n",
        ),
    ]);
    let (family, graph) = engine.graph_of("m.mm").expect("a language claims the file");

    assert_eq!(family, "cpp");
    let places: Vec<String> = (graph.definitions("objcTwice", None, 10).found.iter())
        .map(|found| format!("{}:{}", found.definition.file, found.definition.line))
        .collect();
    assert!(places.contains(&"m.mm:1".to_owned()), "{places:?}");
    let callers: Vec<&str> = (graph.callers("objcTwice", Limits::new(1)))
        .expect("the name is defined")
        .reached
        .iter()
        .map(|reached| reached.symbol.qualified_name)
        .collect();
    assert_eq!(callers, ["cppUser"]);
}

#[test]
fn a_message_send_binds_the_method_its_selector_names_on_the_receiver_s_class() {
    let (_tree, engine) = build(&[(
        "widget.m",
        "@interface Widget : NSObject\n- (void)drawIn:(int)rect;\n@end\n\
         @interface Gadget : NSObject\n- (void)drawIn:(int)rect;\n@end\n\n\
         @implementation Widget\n- (void)drawIn:(int)rect {}\n- (void)redraw { [self drawIn:1]; }\n@end\n\n\
         void paint(Widget *widget) { [widget drawIn:2]; }\n",
    )]);
    let (_, graph) = engine
        .graph_of("widget.m")
        .expect("a language claims the file");

    let callers = |name: &str| -> Vec<String> {
        let mut callers: Vec<String> = (graph.callers(name, Limits::new(1)))
            .expect("the name is defined")
            .reached
            .iter()
            .map(|reached| reached.symbol.qualified_name.to_owned())
            .collect();
        callers.sort();
        callers
    };
    assert_eq!(callers("Widget::drawIn:"), ["Widget::redraw", "paint"]);
    assert_eq!(callers("Gadget::drawIn:"), Vec::<String>::new());
}

#[test]
fn a_send_on_a_class_the_graph_does_not_hold_binds_the_own_class_s_namesake_as_a_guess() {
    let (_tree, engine) = build(&[(
        "widget.m",
        "@interface Widget : NSObject\n- (int)length;\n@end\n\n\
         @implementation Widget\n- (int)length { return 1; }\n\
         - (void)measure { NSString *name = nil; [name length]; }\n\
         - (void)redraw { [self length]; }\n@end\n",
    )]);
    let (_, graph) = engine
        .graph_of("widget.m")
        .expect("a language claims the file");

    let mut callers: Vec<(&str, u8)> = (graph.callers("Widget::length", Limits::new(1)))
        .expect("the name is defined")
        .reached
        .iter()
        .map(|reached| (reached.symbol.qualified_name, reached.confidence))
        .collect();
    callers.sort_unstable();
    assert_eq!(
        callers,
        [
            ("Widget::measure", confidence::FIRST_PARTY),
            ("Widget::redraw", confidence::RECEIVER)
        ]
    );
}

#[test]
fn a_property_s_dot_syntax_calls_its_getter_to_read_and_its_setter_to_write() {
    let (_tree, engine) = build(&[
        (
            "w.h",
            "@interface Widget : NSObject\n@property (nonatomic, copy) NSString *title;\n\
             @property (nonatomic) int count;\n@end\n",
        ),
        (
            "w.m",
            "#import \"w.h\"\n\n@implementation Widget\n- (NSString *)title { return @\"x\"; }\n\
             - (void)setTitle:(NSString *)title { }\n- (void)bump { self.count += 1; }\n@end\n",
        ),
        (
            "u.m",
            "#import \"w.h\"\n\nvoid reads(Widget *widget) {\n  NSString *t = widget.title;\n}\n\n\
             void writes(Widget *widget) {\n  widget.title = @\"y\";\n}\n",
        ),
    ]);
    let (_, graph) = engine.graph_of("u.m").expect("a language claims the file");

    let callees = |name: &str| -> Vec<(String, u32, u8)> {
        let mut callees: Vec<(String, u32, u8)> = (graph.callees(name, Limits::new(1)))
            .expect("the name is defined")
            .reached
            .iter()
            .map(|reached| {
                let symbol = &reached.symbol;
                (
                    symbol.qualified_name.to_owned(),
                    symbol.line,
                    reached.confidence,
                )
            })
            .collect();
        callees.sort();
        callees
    };
    assert_eq!(
        callees("reads"),
        [("Widget::title".to_owned(), 4, confidence::RECEIVER)]
    );
    assert_eq!(
        callees("writes"),
        [("Widget::setTitle:".to_owned(), 5, confidence::RECEIVER)]
    );
    assert_eq!(
        callees("Widget::bump"),
        [
            ("Widget::count".to_owned(), 3, confidence::RECEIVER),
            ("Widget::setCount:".to_owned(), 3, confidence::RECEIVER)
        ]
    );
}

#[test]
fn a_send_on_a_class_the_graph_does_not_hold_binds_another_class_s_namesake_as_a_guess() {
    let (_tree, engine) = build(&[(
        "shade.m",
        "@interface Highlight : NSObject\n- (int)color;\n@end\n\n\
         @implementation Highlight\n- (int)color { return 1; }\n@end\n\n\
         void paint(UIColor *tint) { [tint color]; }\n",
    )]);
    let (_, graph) = engine
        .graph_of("shade.m")
        .expect("a language claims the file");

    let callers: Vec<(&str, u8)> = (graph.callers("Highlight::color", Limits::new(1)))
        .expect("the name is defined")
        .reached
        .iter()
        .map(|reached| (reached.symbol.qualified_name, reached.confidence))
        .collect();
    assert_eq!(callers, [("paint", confidence::FIRST_PARTY)]);
}

#[test]
fn a_send_on_a_chain_of_fields_binds_the_file_s_namesake() {
    let (_tree, engine) = build(&[(
        "shade.m",
        "@interface Highlight : NSObject\n- (int)color;\n@end\n\n\
         @implementation Highlight\n- (int)color { return 1; }\n@end\n\n\
         @interface Shade : NSObject {\n  UIColor *_tint;\n}\n@end\n\n\
         @implementation Shade\n- (void)paint { [self->_tint color]; }\n@end\n",
    )]);
    let (_, graph) = engine
        .graph_of("shade.m")
        .expect("a language claims the file");

    let callers: Vec<(&str, u8)> = (graph.callers("Highlight::color", Limits::new(1)))
        .expect("the name is defined")
        .reached
        .iter()
        .map(|reached| (reached.symbol.qualified_name, reached.confidence))
        .collect();
    assert_eq!(callers, [("Shade::paint", confidence::SAME_FILE)]);
}

#[test]
fn a_send_on_a_chain_of_fields_binds_the_caller_s_own_namesake_as_a_guess() {
    let (_tree, engine) = build(&[(
        "shade.m",
        "@interface Shade : NSObject {\n  UIColor *_tint;\n}\n- (int)color;\n@end\n\n\
         @implementation Shade\n- (int)color { return 2; }\n- (void)paint { [self->_tint color]; }\n@end\n",
    )]);
    let (_, graph) = engine
        .graph_of("shade.m")
        .expect("a language claims the file");

    let callers: Vec<(&str, u8)> = (graph.callers("Shade::color", Limits::new(1)))
        .expect("the name is defined")
        .reached
        .iter()
        .map(|reached| (reached.symbol.qualified_name, reached.confidence))
        .collect();
    assert_eq!(callers, [("Shade::paint", confidence::FIRST_PARTY)]);
}

#[test]
fn a_send_on_a_receiver_the_walk_cannot_type_binds_the_file_s_namesake() {
    let (_tree, engine) = build(&[(
        "pad.m",
        "@interface Pad : NSObject\n- (int)count;\n@end\n\n\
         @implementation Pad\n- (int)count { return 1; }\n@end\n\n\
         static Pad *pads;\nint total(void) { return [pads count]; }\n",
    )]);
    let (_, graph) = engine
        .graph_of("pad.m")
        .expect("a language claims the file");

    let callers: Vec<(&str, u8)> = (graph.callers("Pad::count", Limits::new(1)))
        .expect("the name is defined")
        .reached
        .iter()
        .map(|reached| (reached.symbol.qualified_name, reached.confidence))
        .collect();
    assert_eq!(callers, [("total", confidence::SAME_FILE)]);
}

#[test]
fn a_message_send_binds_no_cpp_member_or_function_of_its_selector_s_name() {
    let (_tree, engine) = build(&[
        (
            "a.h",
            "class Mutex {\npublic:\n  void lock() {}\n};\n\n\
             struct Attrs {\n  Attrs copy() const { return *this; }\n};\n\nvoid reset(void);\n",
        ),
        (
            "b.mm",
            "#import \"a.h\"\n\n@interface Node : NSObject\n- (void)run:(NSString *)text;\n@end\n\n\
             @implementation Node\n- (void)run:(NSString *)text {\n  [self lock];\n  [text copy];\n  [self reset];\n}\n\
             - (void)hold {\n  Mutex mutex;\n  mutex.lock();\n  reset();\n}\n@end\n",
        ),
    ]);
    let (_, graph) = engine.graph_of("b.mm").expect("a language claims the file");

    let callees = |name: &str| -> Vec<String> {
        let mut callees: Vec<String> = (graph.callees(name, Limits::new(1)))
            .expect("the name is defined")
            .reached
            .iter()
            .map(|reached| reached.symbol.qualified_name.to_owned())
            .collect();
        callees.sort();
        callees
    };
    assert_eq!(callees("Node::run:"), Vec::<String>::new());
    assert_eq!(callees("Node::hold"), ["Mutex::lock", "reset"]);
}

#[test]
fn a_send_and_a_cpp_call_of_a_name_many_classes_define_bind_apart() {
    let mut locks = String::new();
    for at in 0..64 {
        writeln!(locks, "struct Lock{at} {{\n  void lock() {{}}\n}};")
            .expect("a String takes the text");
    }
    let (_tree, engine) = build(&[
        ("locks.h", &locks),
        (
            "b.mm",
            "#import \"locks.h\"\n\nstruct Mutex {\n  void lock() {}\n};\n\n@implementation Node\n\
             - (void)run {\n  [self lock];\n  Mutex mutex;\n  mutex.lock();\n}\n@end\n",
        ),
    ]);
    let (_, graph) = engine.graph_of("b.mm").expect("a language claims the file");

    let callees = |name: &str| -> Vec<(String, u8)> {
        (graph.callees(name, Limits::new(1)))
            .expect("the name is defined")
            .reached
            .iter()
            .map(|reached| (reached.symbol.qualified_name.to_owned(), reached.confidence))
            .collect()
    };
    assert_eq!(
        callees("Node::run"),
        [("Mutex::lock".to_owned(), confidence::RECEIVER)]
    );
}

#[test]
fn an_import_includes_the_header_it_names_and_binds_what_the_header_declares() {
    let (_tree, engine) = build(&[
        ("widget.h", "int widgetCount(void);\n"),
        (
            "widget.m",
            "#import \"widget.h\"\n\nint twice(void) { return widgetCount() * 2; }\n",
        ),
    ]);
    let (_, graph) = engine
        .graph_of("widget.h")
        .expect("a language claims the file");

    let includers: Vec<&str> = (graph.dependents("widget.h", 1, 0))
        .expect("the graph holds the file")
        .found
        .iter()
        .map(|dependent| dependent.file)
        .collect();
    assert_eq!(includers, ["widget.m"]);
    let callers: Vec<&str> = (graph.callers("widgetCount", Limits::new(1)))
        .expect("the name is declared")
        .reached
        .iter()
        .map(|reached| reached.symbol.qualified_name)
        .collect();
    assert_eq!(callers, ["twice"]);
}

#[test]
fn a_header_that_declares_a_class_outlines_with_its_properties_and_methods() {
    let (_tree, engine) = build(&[
        (
            "widget.h",
            "#import <Foundation/Foundation.h>\n\n@interface Widget : NSObject\n\
             @property (nonatomic) int title;\n- (void)drawIn:(int)rect;\n@end\n",
        ),
        (
            "widget.m",
            "#import \"widget.h\"\n\n@implementation Widget\n- (void)drawIn:(int)rect {}\n@end\n",
        ),
    ]);
    let (family, graph) = engine
        .graph_of("widget.h")
        .expect("a language claims the file");

    assert_eq!(family, "cpp");
    let outline: Vec<(&str, u32)> = (graph.outline("widget.h").expect("the graph holds the file"))
        .iter()
        .map(|definition| (definition.qualified_name, definition.line))
        .collect();
    assert_eq!(
        outline,
        [
            ("Widget", 3),
            ("Widget::title", 4),
            ("Widget::title", 4),
            ("Widget::setTitle:", 4),
            ("Widget::drawIn:", 5)
        ]
    );
}

#[test]
fn a_send_of_a_synthesized_accessor_calls_the_accessor_its_property_declares() {
    let (_tree, engine) = build(&[
        (
            "w.h",
            "@interface Widget : NSObject\n@property (nonatomic, copy) NSString *title;\n\
             @property (nonatomic) int count;\n@end\n\n@interface Widget (Extra)\n\
             @property (nonatomic) BOOL shown;\n@end\n",
        ),
        (
            "w.m",
            "#import \"w.h\"\n\n@implementation Widget\n- (NSString *)title { return @\"x\"; }\n@end\n",
        ),
        (
            "u.m",
            "#import \"w.h\"\n\nvoid synth(Widget *widget) {\n  int n = [widget count];\n  [widget setCount:3];\n\
             [widget title];\n  [widget setTitle:@\"y\"];\n  [widget setShown:[widget shown]];\n}\n",
        ),
    ]);
    let (_, graph) = engine.graph_of("u.m").expect("a language claims the file");

    let mut callees: Vec<(&str, &str, u32, u8)> = (graph.callees("synth", Limits::new(1)))
        .expect("the name is defined")
        .reached
        .iter()
        .map(|reached| {
            let symbol = &reached.symbol;
            (
                symbol.qualified_name,
                symbol.file,
                symbol.line,
                reached.confidence,
            )
        })
        .collect();
    callees.sort_unstable();
    assert_eq!(
        callees,
        [
            ("Widget::count", "w.h", 3, confidence::RECEIVER),
            ("Widget::setCount:", "w.h", 3, confidence::RECEIVER),
            ("Widget::setShown:", "w.h", 7, confidence::RECEIVER),
            ("Widget::setTitle:", "w.h", 2, confidence::RECEIVER),
            ("Widget::shown", "w.h", 7, confidence::RECEIVER),
            ("Widget::title", "w.m", 4, confidence::RECEIVER)
        ]
    );
}

#[test]
fn an_objective_c_class_outlines_with_its_methods() {
    let (_tree, engine) = build(&[(
        "widget.m",
        "@interface Widget : NSObject\n- (void)drawIn:(int)rect;\n@end\n\n\
         @implementation Widget\n- (void)drawIn:(int)rect {}\n+ (Widget *)make { return 0; }\n@end\n",
    )]);
    let (_, graph) = engine
        .graph_of("widget.m")
        .expect("a language claims the file");

    let outline: Vec<(&str, u32)> = (graph.outline("widget.m").expect("the graph holds the file"))
        .iter()
        .map(|definition| (definition.qualified_name, definition.line))
        .collect();
    assert_eq!(
        outline,
        [("Widget", 1), ("Widget::drawIn:", 6), ("Widget::make", 7)]
    );
}
