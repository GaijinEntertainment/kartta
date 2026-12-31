//! That each language states the kinds of definition it leaves out, and that its extraction leaves out those and
//! records the others.

use kartta_languages::{NAMES, all};

struct Case {
    language: &'static str,
    source: &'static str,
    /// The names `source` declares as each kind the language says it leaves out; none for one that records every kind.
    left_out: &'static [&'static str],
    recorded: &'static [&'static str],
}

const CASES: &[Case] = &[
    Case {
        language: "go",
        source: "package p\n\ntype Shape struct {\n\tSides int\n\tfmt.Stringer\n\t*Base\n}\n\n\
                 type Sizer interface {\n\tSize() int\n}\n\ntype Alias = Shape\n\nconst Red, Green = 1, 2\n\n\
                 var rowHeight = 10\n\nfunc Draw() {}\n",
        left_out: &["Stringer", "Base"],
        recorded: &[
            "Shape",
            "Sides",
            "Sizer",
            "Size",
            "Alias",
            "Red",
            "Green",
            "rowHeight",
            "Draw",
        ],
    },
    Case {
        language: "cpp",
        source: "#define MAX_ROWS 5\n#define SQUARE(x) x\nnamespace shapes {\nenum Color { Red, Green };\n\
                 enum class Mode { Fast };\ntemplate <typename T> concept Small = sizeof(T) < 8;\n\
                 using Name = int;\ntypedef int Rows;\nint row_height = 10;\n\
                 struct Shape { int sides; int area() { return sides; } };\n}\n",
        left_out: &[
            "MAX_ROWS", "SQUARE", "shapes", "Red", "Green", "Fast", "Small",
        ],
        recorded: &[
            "Color",
            "Mode",
            "Name",
            "Rows",
            "row_height",
            "Shape",
            "sides",
            "area",
        ],
    },
    Case {
        language: "typescript",
        source: "export enum Color { Red, Green = 3 }\nconst { destructured, other: renamed } = MAX;\n\
                 const [first] = [1];\nexport const table = { depth: 3, call() {}, arrow: () => 3 };\n\
                 window.attached = 3;\nlet rowHeight = 10;\ntype Alias = { prop: number };\n\
                 interface Sizer { unit: number }\nclass Shape { sides = 3; area() {} }\nfunction draw() {}\n",
        left_out: &[
            "Red",
            "Green",
            "destructured",
            "renamed",
            "first",
            "depth",
            "attached",
        ],
        recorded: &[
            "Color",
            "table",
            "call",
            "arrow",
            "rowHeight",
            "Alias",
            "prop",
            "Sizer",
            "unit",
            "Shape",
            "sides",
            "area",
            "draw",
        ],
    },
    Case {
        language: "tsx",
        source: "enum Color { Red }\nconst { destructured } = MAX;\nconst table = { depth: 3 };\n\
                 window.attached = 3;\nconst Panel = () => <div />;\n",
        left_out: &["Red", "destructured", "depth", "attached"],
        recorded: &["Color", "table", "Panel"],
    },
    Case {
        language: "javascript",
        source: "const { destructured } = MAX;\nconst table = { depth: 3 };\nmodule.exports.exported = 3;\n\
                 exports.named = function () {};\nlet rowHeight = 10;\nclass Shape { sides = 3; }\n",
        left_out: &["destructured", "depth", "exported", "named"],
        recorded: &["table", "rowHeight", "Shape", "sides"],
    },
    Case {
        language: "vue",
        source: "<script setup lang=\"ts\">\nenum Color { Red }\nconst { destructured } = MAX;\n\
                 const table = { depth: 3 };\nwindow.attached = 3;\nconst rowHeight = 10;\n</script>\n",
        left_out: &["Red", "destructured", "depth", "attached"],
        recorded: &["Color", "table", "rowHeight"],
    },
    Case {
        language: "daslang",
        source: "options gen2\n\ntypedef Alias = int\nlet MAX_ROWS = 5\nvar row_height = 10\nenum Color {\n\
                 \x20 Red\n  Green = 3\n}\nstruct Shape {\n  sides : int\n}\nclass Sized {\n  size : int\n\
                 \x20 def area() : int { return 3 }\n}\nvariant Either {\n  i : int\n}\nbitfield Flags {\n  one\n\
                 }\ntuple Pair {\n  a : int\n}\ndef draw() { pass }\n",
        left_out: &[],
        recorded: &[
            "Alias",
            "MAX_ROWS",
            "row_height",
            "Color",
            "Red",
            "Green",
            "Shape",
            "sides",
            "Sized",
            "size",
            "area",
            "Either",
            "i",
            "Flags",
            "one",
            "Pair",
            "a",
            "draw",
        ],
    },
    Case {
        language: "quirrel",
        source: "let rowHeight = 10\nlocal rowCount = 3\nlet { destructured } = table\nlet sizes = [1]\n\
                 globalSlot <- 3\nconst MAX_ROWS = 5\nenum Color { Red }\n\
                 let handler = function(q) { return q }\nlet table = { depth = 3, call = function() {} }\n\
                 let outer = { inner = { nested = 3 } }\ntable.added <- 3\nlet frozen = freeze({ passed = 3 })\n\
                 class Shape { sides = 3; function area() {} }\nfunction drawRows() {}\nreturn { returned = 3 }\n",
        left_out: &[
            "rowHeight",
            "rowCount",
            "destructured",
            "sizes",
            "globalSlot",
            "nested",
            "added",
            "passed",
            "returned",
        ],
        recorded: &[
            "MAX_ROWS", "Color", "Red", "handler", "depth", "inner", "call", "Shape", "sides",
            "area", "drawRows",
        ],
    },
    Case {
        language: "blk",
        source: "rowHeight:i=10\nshape { sides:i=3 }\n",
        left_out: &["rowHeight", "shape", "sides"],
        recorded: &[],
    },
    Case {
        language: "rust",
        source: "pub enum Color { Red, Green { depth: u32 } }\nconst MAX_ROWS: u32 = 5;\n\
                 static ROW_HEIGHT: u32 = 10;\nmod inner {}\nstruct Shape { sides: u32 }\n\
                 union Bits { a: u32 }\ntrait Area { const UNIT: u32; type Out; fn area(&self); }\n\
                 type Alias = Shape;\nmacro_rules! square { () => {} }\nfn draw() {}\n",
        left_out: &["depth"],
        recorded: &[
            "Color",
            "Red",
            "Green",
            "MAX_ROWS",
            "ROW_HEIGHT",
            "inner",
            "Shape",
            "sides",
            "Bits",
            "a",
            "Area",
            "UNIT",
            "Out",
            "area",
            "Alias",
            "square",
            "draw",
        ],
    },
    Case {
        language: "python",
        source: "type Alias = list[int]\nMarked: TypeAlias = int\nfirst = second = third = 2\none, two = 1, 2\n\
                 (paren) = 2\n(walrus := 3)\nsquares = [comprehended for comprehended in rows]\n\
                 match rows:\n    case [matched]:\n        pass\n\
                 if True:\n    conditional = 3\ntry:\n    tried = 3\n\
                 except E:\n    pass\nfor item in rows:\n    in_loop = 3\nwith open(\"f\") as opened:\n\
                 \x20   in_with = 3\nrow_height = 10\n\nclass Shape:\n    sides = 3\n\n    def __init__(self):\n\
                 \x20       self.width = 3\n\ndef draw():\n    global from_draw\n    from_draw = 3\n",
        left_out: &[
            "Alias",
            "paren",
            "walrus",
            "comprehended",
            "matched",
            "from_draw",
            "second",
            "third",
            "one",
            "two",
            "conditional",
            "tried",
            "item",
            "in_loop",
            "opened",
            "in_with",
        ],
        recorded: &[
            "Marked",
            "first",
            "squares",
            "row_height",
            "Shape",
            "sides",
            "width",
            "draw",
        ],
    },
    Case {
        language: "bash",
        source: "export NAMED_ONLY\ndeclare declared_only\nread -r read_name\nexport exported=1\ndeclare declared=1\n\
                 (( arithmetic = 1 ))\n: \"${defaulted:=x}\"\ncoproc coprocess { cat; }\nfor_command=1 make\n\
                 for loop_name in a b; do in_loop=1; done\nselect select_name in a b; do :; done\n\
                 for ((c_index=0; c_index<3; c_index++)); do :; done\n\
                 draw() { inner=4; local total=3; declare -g from_draw=3; }\n\
                 MAX_ROWS=5\nreadonly LINE_WIDTH=3\nalias ll='ls -l'\n",
        left_out: &[
            "NAMED_ONLY",
            "declared_only",
            "arithmetic",
            "defaulted",
            "coprocess",
            "for_command",
            "from_draw",
            "read_name",
            "loop_name",
            "select_name",
            "inner",
            "total",
        ],
        recorded: &[
            "exported",
            "declared",
            "in_loop",
            "c_index",
            "draw",
            "MAX_ROWS",
            "LINE_WIDTH",
        ],
    },
    Case {
        language: "php",
        source: "<?php\nnamespace Shapes;\ndefine('DEFINED_ROWS', 3);\n$rowHeight = 10;\n\
                 $handler = function () {};\nconst MAX_ROWS = 5;\n\
                 interface Sizer { const UNIT = 1; public function size(); }\ntrait Mixin {}\n\
                 enum Color { case Red; }\nclass Shape { public $sides = 3; public function area() {} }\n\
                 function draw() {}\n",
        left_out: &["Shapes", "DEFINED_ROWS", "rowHeight"],
        recorded: &[
            "handler", "MAX_ROWS", "Sizer", "UNIT", "size", "Mixin", "Color", "Red", "Shape",
            "sides", "area", "draw",
        ],
    },
    Case {
        language: "ruby",
        source: "row_height = 10\n$line_width = 3\nMAX_ROWS = 5\nmodule Shapes\n  class Shape\n    @@count = 0\n\
                 \x20   @level = 3\n    attr_accessor :sides\n    def initialize; @width = 3; end\n\
                 \x20   def area; end\n    alias surface area\n    define_method(:dynamic) { 3 }\n  end\nend\n",
        left_out: &[
            "row_height",
            "line_width",
            "$line_width",
            "@@count",
            "count",
            "@level",
            "level",
            "@width",
            "width",
            "dynamic",
        ],
        recorded: &[
            "MAX_ROWS",
            "Shapes",
            "Shape",
            "sides",
            "initialize",
            "area",
            "surface",
        ],
    },
    Case {
        language: "lua",
        source: "local line_width = 10\nrow_height = 3\nlocal M = {}\nM.size = 3\nM.nested = { depth = 3 }\n\
                 M.assigned = function() end\nfunction M.draw() end\nlocal function draw_lines() end\n\
                 local handler = function() end\n",
        left_out: &["line_width", "row_height", "M", "size", "nested", "depth"],
        recorded: &["assigned", "draw", "draw_lines", "handler"],
    },
    Case {
        language: "puppet",
        source: "$row_height = 10\nclass shapes ($param = 3) {\n  $total = 3\n}\n\
                 define shapes::thing ($size) { }\ntype Shapes::Alias = String\nfunction shapes::draw() { }\n",
        left_out: &[
            "$row_height",
            "row_height",
            "$param",
            "param",
            "$total",
            "total",
            "size",
        ],
        recorded: &["shapes", "shapes::thing", "Shapes::Alias", "shapes::draw"],
    },
    Case {
        language: "dshl",
        source: "hlsl {\n  #define MAX_ROWS 5\n  #define SQUARE(x) x\n  enum Mode { MODE_A };\n\
                 \x20 struct Shape { float a; };\n}\n\
                 macro BLOCK_MACRO(x)\nendmacro\nfloat4 row_height;\ninterval quality : low < 1, high;\n\
                 shader simple { cull_mode = none; }\n",
        left_out: &["MAX_ROWS", "MODE_A"],
        recorded: &[
            "SQUARE",
            "Mode",
            "Shape",
            "a",
            "BLOCK_MACRO",
            "row_height",
            "quality",
            "simple",
        ],
    },
    Case {
        language: "hlsl",
        source: "#define MAX_ROWS 5\n#define SQUARE(x) x\nenum Mode { MODE_A };\n\
                 namespace shapes { float in_namespace() { return 1; } }\ncbuffer PerFrame { float4 tint; }\n\
                 float row_height;\nstruct Shape { float4 pos; };\nfloat draw() { return 1; }\n",
        left_out: &["MAX_ROWS", "MODE_A", "shapes"],
        recorded: &[
            "SQUARE",
            "Mode",
            "in_namespace",
            "PerFrame",
            "tint",
            "row_height",
            "Shape",
            "pos",
            "draw",
        ],
    },
    Case {
        language: "objc",
        source: "#define MAX_ROWS 5\nenum Color { Red };\n@protocol Drawable\n- (void)drawIt;\n@end\n\
                 @interface Widget : NSObject {\n  int width;\n}\n@property int size;\n@end\n\
                 static int row_height = 3;\n",
        left_out: &["MAX_ROWS", "Red"],
        recorded: &[
            "Color",
            "Drawable",
            "drawIt",
            "Widget",
            "width",
            "size",
            "row_height",
        ],
    },
    Case {
        language: "java",
        source: "class Shape {\n  static final int MAX_ROWS = 5;\n  int sides = 3;\n\
                 \x20 int area() { return sides; }\n  enum Color { RED }\n  record Pair(int left) {}\n\
                 \x20 @interface Marker { int value(); }\n  interface Sizer { int size(); }\n}\n",
        left_out: &[],
        recorded: &[
            "Shape", "MAX_ROWS", "sides", "area", "Color", "RED", "Pair", "left", "Marker",
            "value", "Sizer", "size",
        ],
    },
    Case {
        language: "kotlin",
        source: "const val MAX_ROWS = 5\nvar rowHeight = 10\ntypealias Alias = Int\n\
                 class Shape(val sides: Int) {\n  val area = 3\n  fun size() {}\n}\nobject Single\n\
                 enum class Color { RED }\ninterface Sizer\nannotation class Marker\nfun draw() {}\n",
        left_out: &[],
        recorded: &[
            "MAX_ROWS",
            "rowHeight",
            "Alias",
            "Shape",
            "sides",
            "area",
            "size",
            "Single",
            "Color",
            "RED",
            "Sizer",
            "Marker",
            "draw",
        ],
    },
    Case {
        language: "csharp",
        source: "namespace Shapes;\npublic delegate void Handler();\npublic class Shape {\n\
                 \x20 public const int MaxRows = 5;\n  public int sides = 3;\n  public int Size { get; set; }\n\
                 \x20 public event Handler Changed;\n  public int Area() => 3;\n}\n\
                 public struct Point { public int X; }\npublic interface ISizer {}\npublic enum Color { Red }\n\
                 public record Pair(int Left);\n",
        left_out: &["Shapes"],
        recorded: &[
            "Handler", "Shape", "MaxRows", "sides", "Size", "Changed", "Area", "Point", "X",
            "ISizer", "Color", "Red", "Pair", "Left",
        ],
    },
    Case {
        language: "jam",
        source: "ROW_HEIGHT = 10 ;\nlocal LOCAL_NAME = 3 ;\nrule Draw { inner = 4 ; }\n\
                 for step in a b { IN_LOOP = 3 ; }\nON_TARGET on game = 3 ;\nactions Compile { cc $(>) }\n",
        left_out: &["LOCAL_NAME", "inner", "step", "ON_TARGET"],
        recorded: &["ROW_HEIGHT", "Draw", "IN_LOOP", "Compile"],
    },
    Case {
        language: "proto",
        source: "syntax = \"proto3\";\nmessage Shape { int32 sides = 1; oneof kind { int32 a = 2; } }\n\
                 enum Color { RED = 0; }\nservice Draw { rpc Run(Shape) returns (Shape); }\n",
        left_out: &["kind"],
        recorded: &["Shape", "sides", "a", "Color", "RED", "Draw", "Run"],
    },
];

#[test]
fn a_language_records_no_definition_of_a_kind_it_says_it_leaves_out_and_says_so_of_no_other() {
    for language in all() {
        let name = language.name();
        let case = (CASES.iter())
            .find(|case| case.language == name)
            .unwrap_or_else(|| panic!("no case declares the definitions of {name}"));
        let raw = language.extract(case.source.as_bytes());
        let extracted: Vec<&str> = (raw.symbols.iter())
            .map(|symbol| symbol.name.as_str())
            .collect();

        for left_out in case.left_out {
            assert!(
                !extracted.contains(left_out),
                "{name} records {left_out}: {extracted:?}"
            );
        }
        for recorded in case.recorded {
            assert!(
                extracted.contains(recorded),
                "{name} records no {recorded}: {extracted:?}"
            );
        }
        assert_eq!(
            language.conventions().unrecorded_definitions.is_some(),
            !case.left_out.is_empty(),
            "{name}"
        );
    }
    assert_eq!(CASES.len(), NAMES.len());
}
