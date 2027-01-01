//! What an HLSL file gives the `dshl` family's graph: its definitions, the files that include it, and the calls and
//! reads that bind across an include, from another HLSL file and from the hlsl block of a DSHL file.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Graph, Limits, Selector, SiteQuery, confidence};
use tempfile::TempDir;

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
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

fn graph<'e>(engine: &'e Engine, path: &str) -> &'e Graph {
    let (family, graph) = engine.graph_of(path).expect("a language claims the file");
    assert_eq!(family, "dshl");
    graph
}

fn callers<'g>(graph: &'g Graph, name: &str) -> Vec<(&'g str, u8)> {
    (graph.callers(name, Limits::new(1)))
        .expect("the name is defined")
        .reached
        .iter()
        .map(|reached| (reached.symbol.qualified_name, reached.confidence))
        .collect()
}

fn callee_names<'g>(graph: &'g Graph, name: &str) -> Vec<(&'g str, u8)> {
    (graph.callees(name, Limits::new(1)))
        .expect("the name is defined")
        .reached
        .iter()
        .map(|reached| (reached.symbol.qualified_name, reached.confidence))
        .collect()
}

const COMMON: &str = "float hlslTwice(float x) { return x * 2.0; }\n";

const USER: &str = "#include \"common.hlsli\"\n\nfloat4 main_ps(float x : TEXCOORD0) : SV_Target\n{\n  \
                    return hlslTwice(x);\n}\n";

#[test]
fn a_function_an_hlsl_file_defines_is_found_on_its_line() {
    let (_tree, engine) = build(&[("s.hlsl", COMMON)]);
    let graph = graph(&engine, "s.hlsl");

    let places: Vec<String> = (graph.definitions("hlslTwice", None, 10).found.iter())
        .map(|found| format!("{}:{}", found.definition.file, found.definition.line))
        .collect();
    assert_eq!(places, ["s.hlsl:1"]);
}

#[test]
fn the_file_beside_an_hlsl_includer_answers_it_over_a_nested_namesake() {
    let (_tree, engine) = build(&[
        ("common.hlsli", COMMON),
        ("nested/common.hlsli", COMMON),
        ("user.hlsl", USER),
    ]);
    let graph = graph(&engine, "common.hlsli");

    let includers: Vec<&str> = (graph.dependents("common.hlsli", 1, 0))
        .expect("the graph holds the file")
        .found
        .iter()
        .map(|dependent| dependent.file)
        .collect();
    assert_eq!(includers, ["user.hlsl"]);
}

#[test]
fn a_call_binds_the_function_an_included_file_defines() {
    let (_tree, engine) = build(&[("common.hlsli", COMMON), ("user.hlsl", USER)]);

    assert_eq!(
        callers(graph(&engine, "user.hlsl"), "hlslTwice"),
        [("main_ps", confidence::INCLUDE)]
    );
}

#[test]
fn a_read_binds_the_global_an_included_file_declares() {
    let (_tree, engine) = build(&[
        ("common.hlsli", "float4 tint;\n"),
        (
            "user.hlsl",
            "#include \"common.hlsli\"\nfloat4 main_ps() : SV_Target { return tint; }\n",
        ),
    ]);
    let readers: Vec<(&str, u32)> = graph(&engine, "user.hlsl")
        .references("tint", SiteQuery::new(usize::MAX))
        .expect("the name is defined")
        .sites
        .iter()
        .filter(|site| !site.call)
        .map(|site| (site.site_of.qualified_name, site.line))
        .collect();

    assert_eq!(readers, [("main_ps", 2)]);
}

#[test]
fn a_read_of_a_name_an_included_file_defines_as_a_macro_binds_nothing() {
    let (_tree, engine) = build(&[
        ("units.hlsli", "#define IN(t) t\n"),
        (
            "user.hlsl",
            "#include \"units.hlsli\"\nfloat4 main_ps(VsOut IN HW_POS) : SV_Target { return IN.tc; }\n",
        ),
    ]);

    assert_eq!(readers(graph(&engine, "user.hlsl"), "IN"), []);
}

#[test]
fn a_read_binds_the_global_an_included_file_declares_past_a_macro_of_its_name() {
    let common = [
        "float4 tint;\n",
        "static const float4 tint = float4(1, 0, 0, 1);\n",
        "#define tint(x) (x)\nfloat4 tint;\n",
    ];
    for common in common {
        for user in [
            "#include \"common.hlsli\"\n#define tint(x) (x)\n",
            "#include \"common.hlsli\"\n#include \"macros.hlsli\"\n",
        ] {
            let user = format!("{user}float4 main_ps() : SV_Target {{ return tint; }}\n");
            let (_tree, engine) = build(&[
                ("common.hlsli", common),
                ("macros.hlsli", "#define tint(x) (x)\n"),
                ("user.hlsl", &user),
            ]);

            assert_eq!(
                readers(
                    graph(&engine, "user.hlsl"),
                    Selector::new("tint", Some("common.hlsli"))
                ),
                [("main_ps", confidence::INCLUDE)],
                "{common}{user}"
            );
        }
    }
}

const SCALES: &str = "#define SCALE(x) ((x) * 2)\n\
                      float first(float v) { return SCALE(v); }\n\
                      #undef SCALE\n\
                      #define SCALE(x) ((x) * 3)\n\
                      float second(float v) { return SCALE(v); }\n\
                      #undef SCALE\n\
                      float SCALE(float v) { return v; }\n\
                      float third(float v) { return SCALE(v); }\n";

#[test]
fn a_call_binds_the_macro_or_the_function_in_force_where_it_stands() {
    let (_tree, engine) = build(&[("s.hlsl", SCALES)]);
    let graph = graph(&engine, "s.hlsl");

    for (caller, line) in [("first", 1), ("second", 4), ("third", 7)] {
        assert_eq!(
            callees(graph, caller),
            [("s.hlsl", line, confidence::SAME_FILE)],
            "{caller}"
        );
    }
}

#[test]
fn a_call_above_the_define_of_its_name_binds_what_its_file_includes() {
    let mask = "#include \"mask.hlsl\"\nfloat above(float v) { return mask(v); }\n#define mask(x) (x)\n\
                float below(float v) { return mask(v); }\n";
    let function = "float mask(float v) { return v; }\n";
    let copies: Vec<(String, &str)> = (0..70)
        .map(|at| (format!("other/{at}/mask.hlsl"), function))
        .collect();
    for copies in [&copies[..0], &copies] {
        let mut files = vec![("s/mask.hlsl", function), ("s/main.hlsl", mask)];
        files.extend(copies.iter().map(|(path, source)| (path.as_str(), *source)));
        let (_tree, engine) = build(&files);
        let main = graph(&engine, "s/main.hlsl");

        assert_eq!(
            callees(main, "above"),
            [("s/mask.hlsl", 1, confidence::INCLUDE)]
        );
        assert_eq!(
            callees(main, "below"),
            [("s/main.hlsl", 3, confidence::SAME_FILE)]
        );

        files.remove(0);
        let (_tree, engine) = build(&files);
        assert_eq!(callees(graph(&engine, "s/main.hlsl"), "above"), []);
    }
}

fn unused(graph: &Graph) -> Vec<&str> {
    (graph.dead_code(&[], None, usize::MAX).found.iter())
        .map(|dead| dead.definition.qualified_name)
        .collect()
}

const TONE: &str = "#define HASH(x) frac(SEED(x))\n\
                    #define SEED(x) ((x) * 7)\n\
                    float scale(float x) { return x * 2; }\n\
                    #define SCALED(x) scale(x)\n\
                    float unused(float x) { return x; }\n\
                    float4 main_ps(float4 pos : SV_Position) : SV_Target { return SCALED(HASH(pos.x)); }\n";

#[test]
fn a_define_with_arguments_calls_what_its_text_calls() {
    let (_tree, engine) = build(&[("tone.hlsl", TONE)]);
    let graph = graph(&engine, "tone.hlsl");

    assert_eq!(callers(graph, "SEED"), [("HASH", confidence::SAME_FILE)]);
    assert_eq!(callers(graph, "scale"), [("SCALED", confidence::SAME_FILE)]);
    assert_eq!(unused(graph), ["unused", "main_ps"]);
    let path = (graph.call_path("main_ps", "scale", Limits::new(5))).expect("both are defined");
    let hops: Vec<&str> = (path.hops.iter())
        .map(|hop| hop.symbol.qualified_name)
        .collect();
    assert_eq!(hops, ["main_ps", "SCALED"]);
}

#[test]
fn a_define_without_arguments_calls_from_the_top_level_of_its_file() {
    let (_tree, engine) = build(&[(
        "glow.hlsl",
        "float fade(float x) { return x; }\n#define CURVE(x) x\n#define GLOW fade(CURVE(2.0))\n\
         float4 main_ps() : SV_Target { return GLOW; }\n",
    )]);
    let graph = graph(&engine, "glow.hlsl");

    assert_eq!(unused(graph), ["main_ps"]);
    assert_eq!(callers(graph, "fade"), []);
    let walk = (graph.callers("fade", Limits::new(1))).expect("the name is defined");
    let files: Vec<&str> = walk.file_scope.iter().map(|scope| scope.file).collect();
    assert_eq!(files, ["glow.hlsl"]);
}

#[test]
fn a_call_through_a_define_of_another_name_binds_what_that_name_means() {
    let blur = "float BlurPixels(float x) { return x * 5; }\n\
                float4 blur_ps(float4 pos : SV_Position) : SV_Target { return BlurPixels(pos.x); }\n";
    let upsample = "#include \"size.hlsl\"\n\
                    float above(float x) { return size(x); }\n\
                    float Blur9(float x) { return x * 9; }\n\
                    #define BlurPixels Blur9\n\
                    #define size Blur9\n\
                    float4 main_ps(float4 pos : SV_Position) : SV_Target { return BlurPixels(pos.x); }\n";
    let (_tree, engine) = build(&[
        ("other/blur.hlsl", blur),
        ("size.hlsl", "float size(float x) { return x; }\n"),
        ("upsample.hlsl", upsample),
    ]);
    let graph = graph(&engine, "upsample.hlsl");

    for (caller, callee) in [
        ("main_ps", ("upsample.hlsl", 3, confidence::SAME_FILE)),
        ("above", ("size.hlsl", 1, confidence::INCLUDE)),
        ("blur_ps", ("other/blur.hlsl", 1, confidence::SAME_FILE)),
    ] {
        assert_eq!(callees(graph, caller), [callee], "{caller}");
    }
}

const RAY: &str = "struct RayState {\n  float3 origin;\n  float3 go();\n};\n";

const TRACE: &str = "#include \"ray.hlsli\"\nstruct Trace {\n  RayState state;\n};\n";

fn readers<'g, 's>(graph: &'g Graph, name: impl Into<Selector<'s>>) -> Vec<(&'g str, u8)> {
    let mut readers: Vec<(&str, u8)> = (graph.references(name, SiteQuery::new(usize::MAX)))
        .expect("the name is defined")
        .sites
        .iter()
        .filter(|site| !site.call)
        .map(|site| (site.site_of.qualified_name, site.confidence))
        .collect();
    readers.sort_unstable();
    readers
}

#[test]
fn a_read_of_a_field_binds_the_struct_an_include_of_an_include_declares() {
    let (_tree, engine) = build(&[
        ("ray.hlsli", RAY),
        ("trace.hlsli", TRACE),
        (
            "a.hlsl",
            "#include \"trace.hlsli\"\n\
             float3 viaRay(RayState r) { return r.origin; }\n\
             float3 viaCall(RayState r) { return r.go(); }\n\
             float3 viaChain(Trace t) { return t.state.origin; }\n",
        ),
        (
            "one.hlsl",
            "#include \"ray.hlsli\"\nfloat3 oneHop(RayState r) { return r.origin; }\n",
        ),
    ]);
    let graph = graph(&engine, "a.hlsl");

    assert_eq!(
        readers(graph, "RayState::origin"),
        [
            ("oneHop", confidence::RECEIVER),
            ("viaChain", confidence::RECEIVER),
            ("viaRay", confidence::RECEIVER)
        ]
    );
    assert_eq!(
        callers(graph, "RayState::go"),
        [("viaCall", confidence::RECEIVER)]
    );
}

#[test]
fn a_read_of_a_field_binds_no_struct_two_files_past_the_direct_includes_declare() {
    let (_tree, engine) = build(&[
        ("ray.hlsli", RAY),
        ("trace.hlsli", TRACE),
        ("copy.hlsli", RAY),
        ("other.hlsli", "#include \"copy.hlsli\"\n"),
        (
            "a.hlsl",
            "#include \"trace.hlsli\"\n#include \"other.hlsli\"\n\
             float3 viaRay(RayState r) { return r.origin; }\n",
        ),
    ]);
    let graph = graph(&engine, "a.hlsl");

    for declaring in ["ray.hlsli", "copy.hlsli"] {
        let origin = Selector::new("RayState::origin", Some(declaring));
        assert_eq!(readers(graph, origin), [], "{declaring}");
    }
}

#[test]
fn a_read_of_a_field_binds_the_struct_of_a_direct_include_before_one_further_in() {
    let (_tree, engine) = build(&[
        ("ray.hlsli", RAY),
        (
            "trace.hlsli",
            "#include \"ray.hlsli\"\nstruct RayCore {\n  float3 origin;\n};\nstruct RayState : RayCore {\n};\n",
        ),
        (
            "a.hlsl",
            "#include \"trace.hlsli\"\nfloat3 viaRay(RayState r) { return r.origin; }\n",
        ),
    ]);
    let graph = graph(&engine, "a.hlsl");
    let of = |field, declaring| readers(graph, Selector::new(field, Some(declaring)));

    assert_eq!(
        of("RayCore::origin", "trace.hlsli"),
        [("viaRay", confidence::SAME_FILE)]
    );
    assert_eq!(of("RayState::origin", "ray.hlsli"), []);
}

#[test]
fn a_read_of_a_field_binds_no_struct_its_includes_do_not_reach() {
    let (_tree, engine) = build(&[
        ("apart.hlsli", RAY),
        ("a.hlsl", "float3 viaRay(RayState r) { return r.origin; }\n"),
    ]);

    assert_eq!(readers(graph(&engine, "a.hlsl"), "RayState::origin"), []);
}

#[test]
fn a_read_of_a_field_binds_the_base_an_include_of_an_include_declares() {
    let (_tree, engine) = build(&[
        ("ray.hlsli", RAY),
        ("trace.hlsli", TRACE),
        (
            "cone.hlsli",
            "#include \"trace.hlsli\"\nstruct Cone : RayState {\n  float angle;\n};\n",
        ),
        (
            "a.hlsl",
            "#include \"cone.hlsli\"\nfloat3 viaCone(Cone c) { return c.origin; }\n",
        ),
    ]);

    assert_eq!(
        readers(graph(&engine, "a.hlsl"), "RayState::origin"),
        [("viaCone", confidence::SAME_FILE)]
    );
}

const LIB: &str = "float3 viaField(RayState r) { return r.origin; }\n\
                   float3 viaCall(RayState r) { return r.go(); }\n";

#[test]
fn a_read_of_a_field_in_an_included_file_binds_the_struct_another_include_of_its_includer_declares()
{
    let (_tree, engine) = build(&[
        ("ray.hlsli", RAY),
        ("lib.hlsli", LIB),
        (
            "main.hlsl",
            "#include \"ray.hlsli\"\n#include \"lib.hlsli\"\n",
        ),
    ]);
    let graph = graph(&engine, "lib.hlsli");

    assert_eq!(
        readers(graph, "RayState::origin"),
        [("viaField", confidence::RECEIVER)]
    );
    assert_eq!(
        callers(graph, "RayState::go"),
        [("viaCall", confidence::RECEIVER)]
    );
}

#[test]
fn a_read_of_a_field_in_an_included_file_binds_no_struct_where_its_includers_bring_two() {
    let (_tree, engine) = build(&[
        ("ray.hlsli", RAY),
        ("copy.hlsli", RAY),
        ("lib.hlsli", LIB),
        (
            "main.hlsl",
            "#include \"ray.hlsli\"\n#include \"lib.hlsli\"\n",
        ),
        (
            "other.hlsl",
            "#include \"copy.hlsli\"\n#include \"lib.hlsli\"\n",
        ),
    ]);
    let graph = graph(&engine, "lib.hlsli");

    for declaring in ["ray.hlsli", "copy.hlsli"] {
        let origin = Selector::new("RayState::origin", Some(declaring));
        assert_eq!(readers(graph, origin), [], "{declaring}");
    }
}

#[test]
fn a_read_of_a_field_whose_own_includes_reach_two_structs_binds_neither_through_its_includer() {
    let (_tree, engine) = build(&[
        ("ray.hlsli", RAY),
        ("trace.hlsli", TRACE),
        ("copy.hlsli", RAY),
        ("other.hlsli", "#include \"copy.hlsli\"\n"),
        (
            "lib.hlsli",
            "#include \"trace.hlsli\"\n#include \"other.hlsli\"\n\
             float3 viaRay(RayState r) { return r.origin; }\n",
        ),
        (
            "main.hlsl",
            "#include \"ray.hlsli\"\n#include \"lib.hlsli\"\n",
        ),
    ]);
    let graph = graph(&engine, "lib.hlsli");

    for declaring in ["ray.hlsli", "copy.hlsli"] {
        let origin = Selector::new("RayState::origin", Some(declaring));
        assert_eq!(readers(graph, origin), [], "{declaring}");
    }
}

#[test]
fn a_read_of_a_field_in_an_included_file_binds_the_struct_its_includer_declares_before_an_included_one()
 {
    let (_tree, engine) = build(&[
        ("ray.hlsli", RAY),
        ("lib.hlsli", LIB),
        (
            "main.hlsl",
            "struct RayState {\n  float3 origin;\n};\n#include \"lib.hlsli\"\n\
             #if 0\n#include \"ray.hlsli\"\n#endif\n",
        ),
    ]);
    let graph = graph(&engine, "lib.hlsli");
    let of = |declaring| readers(graph, Selector::new("RayState::origin", Some(declaring)));

    assert_eq!(of("main.hlsl"), [("viaField", confidence::RECEIVER)]);
    assert_eq!(of("ray.hlsli"), []);
}

#[test]
fn a_read_of_a_field_in_an_included_file_binds_the_struct_of_the_first_file_up_its_path_that_brings_one()
 {
    let (_tree, engine) = build(&[
        ("ray.hlsli", RAY),
        ("copy.hlsli", RAY),
        ("lib.hlsli", LIB),
        ("mid.hlsli", "#include \"lib.hlsli\"\n"),
        (
            "main.hlsl",
            "#include \"ray.hlsli\"\n#include \"mid.hlsli\"\n",
        ),
        (
            "wrap.hlsl",
            "#include \"copy.hlsli\"\n#include \"main.hlsl\"\n",
        ),
    ]);
    let graph = graph(&engine, "lib.hlsli");
    let of = |declaring| readers(graph, Selector::new("RayState::origin", Some(declaring)));

    assert_eq!(of("ray.hlsli"), [("viaField", confidence::RECEIVER)]);
    assert_eq!(of("copy.hlsli"), []);
}

#[test]
fn a_read_of_a_field_in_an_included_file_binds_the_struct_of_its_includer_before_one_further_up() {
    let (_tree, engine) = build(&[
        ("ray.hlsli", RAY),
        ("copy.hlsli", RAY),
        ("lib.hlsli", LIB),
        (
            "main.hlsl",
            "#include \"ray.hlsli\"\n#include \"lib.hlsli\"\n",
        ),
        (
            "wrap.hlsl",
            "#include \"copy.hlsli\"\n#include \"main.hlsl\"\n",
        ),
    ]);
    let graph = graph(&engine, "lib.hlsli");
    let of = |declaring| readers(graph, Selector::new("RayState::origin", Some(declaring)));

    assert_eq!(of("ray.hlsli"), [("viaField", confidence::RECEIVER)]);
    assert_eq!(of("copy.hlsli"), []);
}

#[test]
fn a_read_of_a_field_in_an_included_file_binds_the_base_its_includer_brings() {
    let (_tree, engine) = build(&[
        ("ray.hlsli", RAY),
        (
            "cone.hlsli",
            "struct Cone : RayState {\n  float angle;\n};\n",
        ),
        ("lib.hlsli", "float3 viaCone(Cone c) { return c.origin; }\n"),
        (
            "main.hlsl",
            "#include \"ray.hlsli\"\n#include \"cone.hlsli\"\n#include \"lib.hlsli\"\n",
        ),
    ]);

    assert_eq!(
        readers(graph(&engine, "lib.hlsli"), "RayState::origin"),
        [("viaCone", confidence::SAME_FILE)]
    );
}

#[test]
fn a_call_of_an_intrinsic_binds_no_namesake_a_file_declares() {
    let (_tree, engine) = build(&[
        ("emulation.hlsli", "float saturate(float x) { return x; }\n"),
        (
            "user.hlsl",
            "float4 main_ps(float x : TEXCOORD0) : SV_Target { return float4(saturate(x), 0, 0, 1); }\n",
        ),
    ]);

    assert_eq!(callers(graph(&engine, "user.hlsl"), "saturate"), []);
}

const WATER_PS: &str = "include \"shader_global.dshl\"\n\nshader water\n{\n  hlsl(ps) {\n    \
                        float4 water_ps() : SV_Target { return to_linear(float4(1, 0, 0, 1)); }\n  }\n}\n";

#[test]
fn a_call_binds_the_macro_or_the_function_its_own_game_defines_the_name_as() {
    let as_function = "hlsl {\n  float4 to_linear(float4 c) { return c * c; }\n}\n";
    let as_macro = "hlsl {\n  #define to_linear(a) a\n}\n";
    let (_tree, engine) = build(&[
        ("game_a/shaders/shader_global.dshl", as_function),
        ("game_a/shaders/water.dshl", WATER_PS),
        ("game_b/shaders/shader_global.dshl", as_macro),
        ("game_b/shaders/water.dshl", WATER_PS),
    ]);
    let graph = graph(&engine, "game_b/shaders/water.dshl");

    for game in ["game_a/shaders", "game_b/shaders"] {
        let water = format!("{game}/water.dshl");
        let bound: Vec<(&str, u32)> = graph
            .callees(Selector::new("water_ps", Some(&water)), Limits::new(1))
            .expect("the name is defined")
            .reached
            .iter()
            .map(|reached| (reached.symbol.file, reached.symbol.line))
            .collect();
        let global = format!("{game}/shader_global.dshl");
        assert_eq!(bound, [(global.as_str(), 2)]);
    }
}

const PORT: &str = "#define vec3 float3\n#define mix lerp\n";

const GLOW: &str = "vec3 glow(vec3 x) { return mix(x, x * 2.0, 0.5); }\n";

const PORTED: &str = "shader s\n{\n  \
                        hlsl(ps) {\n    \
                          #include \"port.hlsl\"\n    \
                          #include \"a.glsl\"\n    \
                          float4 main_ps() : SV_Target { return float4(glow(float3(1, 1, 1)), 1); }\n  \
                        }\n}\n";

#[test]
fn an_hlsl_block_calls_what_a_glsl_file_it_includes_defines() {
    let (_tree, engine) = build(&[("port.hlsl", PORT), ("a.glsl", GLOW), ("c.dshl", PORTED)]);
    let graph = graph(&engine, "a.glsl");

    assert_eq!(callers(graph, "glow"), [("main_ps", confidence::INCLUDE)]);
    let includers: Vec<&str> = (graph.dependents("a.glsl", 1, 0))
        .expect("the graph holds the file")
        .found
        .iter()
        .map(|dependent| dependent.file)
        .collect();
    assert_eq!(includers, ["c.dshl"]);
}

const OVERLOADS: &str = "float mod(float x, float y) { return x - y * floor(x / y); }\n\
                         float2 mod(float2 x, float2 y) { return x - y * floor(x / y); }\n";

const OVERLOADED: &str = "shader s\n{\n  \
                            hlsl(ps) {\n    \
                              #include \"port.hlsl\"\n    \
                              #include \"a.glsl\"\n    \
                              #include \"b.hlsl\"\n    \
                              float4 main_ps() : SV_Target\n    \
                              { return float4(wave(1.0), ripple(1.0), mod(1.0, 2.0), 1); }\n  \
                            }\n}\n";

#[test]
fn a_call_in_a_file_a_block_includes_binds_the_first_overload_another_include_defines() {
    let (_tree, engine) = build(&[
        ("port.hlsl", OVERLOADS),
        ("a.glsl", "float wave(float x) { return mod(x, 2.0); }\n"),
        ("b.hlsl", "float ripple(float x) { return mod(x, 3.0); }\n"),
        ("c.dshl", OVERLOADED),
    ]);
    let graph = graph(&engine, "c.dshl");
    let mut callers = callers(graph, "mod");
    callers.sort_unstable();

    assert_eq!(
        callers,
        [
            ("main_ps", confidence::INCLUDE),
            ("ripple", confidence::UNIQUE),
            ("wave", confidence::UNIQUE),
        ]
    );
    for caller in ["wave", "ripple"] {
        let bound: Vec<(&str, u32)> = (graph.callees(caller, Limits::new(1)))
            .expect("the name is defined")
            .reached
            .iter()
            .map(|reached| (reached.symbol.file, reached.symbol.line))
            .collect();
        assert_eq!(bound, [("port.hlsl", 1)]);
    }
}

#[test]
fn a_call_in_a_file_a_block_includes_binds_nothing_where_two_other_includes_define_it() {
    let (_tree, engine) = build(&[
        ("port.hlsl", OVERLOADS),
        ("more.hlsl", OVERLOADS),
        ("a.glsl", "float wave(float x) { return mod(x, 2.0); }\n"),
        (
            "c.dshl",
            "shader c\n{\n  hlsl(ps) {\n    #include \"port.hlsl\"\n    #include \"more.hlsl\"\n    \
             #include \"a.glsl\"\n  }\n}\n",
        ),
        (
            "d.dshl",
            "shader d\n{\n  hlsl(ps) {\n    #include \"port.hlsl\"\n    #include \"a.glsl\"\n  }\n}\n",
        ),
    ]);

    assert_eq!(callers(graph(&engine, "c.dshl"), "mod"), []);
}

#[test]
fn a_call_in_a_file_a_block_includes_binds_what_the_block_s_includes_reach_in_turn() {
    let (_tree, engine) = build(&[
        ("port.hlsl", OVERLOADS),
        ("common.hlsl", "#include \"port.hlsl\"\n"),
        ("a.glsl", "float wave(float x) { return mod(x, 2.0); }\n"),
        (
            "c.dshl",
            "shader s\n{\n  hlsl(ps) {\n    #include \"common.hlsl\"\n    #include \"a.glsl\"\n  }\n}\n",
        ),
    ]);

    assert_eq!(
        callers(graph(&engine, "c.dshl"), "mod"),
        [("wave", confidence::UNIQUE)]
    );
}

const PASTED_TWICE: [(&str, &str); 5] = [
    ("s/a/port.hlsl", "float deep(float x) { return x; }\n"),
    (
        "s/b/other.hlsl",
        "float deep(float x) { return x * 2.0; }\n",
    ),
    ("s/leaf.hlsl", "float use_it(float x) { return deep(x); }\n"),
    ("s/mid.hlsl", "#include \"leaf.hlsl\"\n"),
    (
        "s/main.dshl",
        "shader s\n{\n  hlsl(ps) {\n    #include \"a/port.hlsl\"\n    #include \"mid.hlsl\"\n  }\n}\n",
    ),
];

fn callees<'g>(graph: &'g Graph, name: &str) -> Vec<(&'g str, u32, u8)> {
    (graph.callees(name, Limits::new(1)))
        .expect("the name is defined")
        .reached
        .iter()
        .map(|reached| (reached.symbol.file, reached.symbol.line, reached.confidence))
        .collect()
}

#[test]
fn a_call_in_a_file_an_included_file_includes_binds_what_the_block_s_other_include_defines() {
    let (_tree, engine) = build(&PASTED_TWICE);

    assert_eq!(
        callees(graph(&engine, "s/leaf.hlsl"), "use_it"),
        [("s/a/port.hlsl", 1, confidence::UNIQUE)]
    );
}

#[test]
fn a_call_in_a_file_pasted_twice_binds_nothing_where_a_block_further_up_defines_it_apart() {
    let mut files = PASTED_TWICE.to_vec();
    files.extend([
        ("s/wrap.hlsl", "#include \"mid.hlsl\"\n"),
        (
            "s/other.dshl",
            "shader o\n{\n  hlsl(ps) {\n    #include \"b/other.hlsl\"\n    #include \"wrap.hlsl\"\n  }\n}\n",
        ),
    ]);
    let (_tree, engine) = build(&files);

    assert_eq!(callees(graph(&engine, "s/leaf.hlsl"), "use_it"), []);
}

#[test]
fn a_call_in_a_file_a_game_includes_binds_no_other_game_s_copy_through_a_shared_file() {
    let (_tree, engine) = build(&[
        (
            "gameA/s/main.dshl",
            "shader s\n{\n  hlsl(ps) {\n    #include \"shared.hlsl\"\n    #include \"caller.hlsl\"\n  }\n}\n",
        ),
        (
            "gameA/s/caller.hlsl",
            "float use_it(float x) { return deep(x); }\n",
        ),
        ("gameA/s/deep.hlsl", "float deep(float x) { return x; }\n"),
        ("prog/lib/shared.hlsl", "#include \"deep.hlsl\"\n"),
        (
            "prog/gameB/deep.hlsl",
            "float deep(float x) { return x * 2.0; }\n",
        ),
    ]);

    assert_eq!(
        callees(graph(&engine, "gameA/s/caller.hlsl"), "use_it"),
        [("gameA/s/deep.hlsl", 1, confidence::UNIQUE)]
    );
}

#[test]
fn a_call_in_a_game_s_file_binds_no_other_game_s_copy_through_a_shared_file_it_includes() {
    let (_tree, engine) = build(&[
        (
            "gameA/s/main.hlsl",
            "#include \"shared.hlsl\"\nfloat use_it(float x) { return deep(x); }\n",
        ),
        ("gameA/s/copied.hlsl", "#include \"used.hlsl\"\n"),
        ("prog/lib/shared.hlsl", "#include \"copied.hlsl\"\n"),
        ("prog/lib/used.hlsl", "float deep(float x) { return x; }\n"),
        ("prog/gameB/copied.hlsl", "#include \"other.hlsl\"\n"),
        (
            "prog/gameB/other.hlsl",
            "float deep(float x) { return x * 2.0; }\n",
        ),
    ]);

    let graph = graph(&engine, "gameA/s/main.hlsl");
    assert_eq!(
        callees(graph, "use_it"),
        [("prog/lib/used.hlsl", 1, confidence::INCLUDE)]
    );
    let mut reached = graph.reached_through_includes("gameA/s/main.hlsl");
    reached.sort_unstable();
    assert_eq!(
        reached,
        [
            "gameA/s/copied.hlsl",
            "gameA/s/main.hlsl",
            "prog/lib/shared.hlsl",
            "prog/lib/used.hlsl",
        ]
    );
}

#[test]
fn a_file_beside_the_caller_stands_for_no_namesake_the_caller_includes_itself_or_that_lies_beside_its_includer()
 {
    let (_tree, engine) = build(&[
        (
            "game/main.hlsl",
            "#include \"parts/first.hlsl\"\nfloat use_it(float x) { return deep(x) + deeper(x); }\n",
        ),
        (
            "game/first.hlsl",
            "float unrelated(float x) { return x; }\n",
        ),
        (
            "game/second.hlsl",
            "float unrelated_too(float x) { return x; }\n",
        ),
        (
            "lib/parts/first.hlsl",
            "#include \"second.hlsl\"\n#include \"third.hlsl\"\n",
        ),
        (
            "lib/parts/second.hlsl",
            "float deeper(float x) { return x; }\n",
        ),
        (
            "lib/parts/third.hlsl",
            "float deep(float x) { return x; }\n",
        ),
        (
            "elsewhere/other.hlsl",
            "float deep(float x) { return x * 2.0; }\nfloat deeper(float x) { return x * 2.0; }\n",
        ),
    ]);

    assert_eq!(
        callees(graph(&engine, "game/main.hlsl"), "use_it"),
        [
            ("lib/parts/second.hlsl", 1, confidence::INCLUDE),
            ("lib/parts/third.hlsl", 1, confidence::INCLUDE),
        ]
    );
}

#[test]
fn a_call_in_a_file_blocks_include_binds_what_every_block_offering_the_name_defines() {
    let (_tree, engine) = build(&[
        ("port.hlsl", OVERLOADS),
        ("a.glsl", "float wave(float x) { return mod(x, 2.0); }\n"),
        (
            "c.dshl",
            "shader c\n{\n  hlsl(ps) {\n    #include \"port.hlsl\"\n    #include \"a.glsl\"\n  }\n}\n",
        ),
        (
            "d.dshl",
            "shader d\n{\n  hlsl(ps) {\n    #include \"port.hlsl\"\n    #include \"a.glsl\"\n  }\n}\n",
        ),
        (
            "e.dshl",
            "shader e\n{\n  hlsl(ps) {\n    #include \"a.glsl\"\n  }\n}\n",
        ),
    ]);

    assert_eq!(
        callers(graph(&engine, "c.dshl"), "mod"),
        [("wave", confidence::UNIQUE)]
    );
}

#[test]
fn a_call_in_a_file_two_blocks_include_binds_nothing_where_their_includes_define_it_apart() {
    let (_tree, engine) = build(&[
        ("port.hlsl", OVERLOADS),
        ("more.hlsl", OVERLOADS),
        ("a.glsl", "float wave(float x) { return mod(x, 2.0); }\n"),
        (
            "c.dshl",
            "shader c\n{\n  hlsl(ps) {\n    #include \"port.hlsl\"\n    #include \"a.glsl\"\n  }\n}\n",
        ),
        (
            "d.dshl",
            "shader d\n{\n  hlsl(ps) {\n    #include \"more.hlsl\"\n    #include \"a.glsl\"\n  }\n}\n",
        ),
    ]);

    assert_eq!(callers(graph(&engine, "c.dshl"), "mod"), []);
}

#[test]
fn a_method_call_in_a_file_a_block_includes_binds_no_member_another_include_defines() {
    let (_tree, engine) = build(&[
        (
            "surface.hlsl",
            "struct Surface { float load(float x) { return x; } };\n",
        ),
        (
            "other.hlsl",
            "struct Other { float load(float x) { return -x; } };\n",
        ),
        (
            "a.hlsl",
            "float wave(float x) { Shade shade; return shade.load(x); }\n",
        ),
        (
            "c.dshl",
            "shader c\n{\n  hlsl(ps) {\n    #include \"surface.hlsl\"\n    #include \"a.hlsl\"\n  }\n}\n",
        ),
    ]);

    assert_eq!(callers(graph(&engine, "c.dshl"), "Surface::load"), []);
}

#[test]
fn a_c_header_s_call_binds_no_overload_another_include_of_its_includer_defines() {
    let (_tree, engine) = build(&[
        ("lib/port.h", OVERLOADS),
        ("src/a.h", "float wave(float x) { return mod(x, 2.0f); }\n"),
        (
            "src/main.cpp",
            "#include \"../lib/port.h\"\n#include \"a.h\"\nint main() { return 0; }\n",
        ),
    ]);
    let (family, graph) = engine
        .graph_of("src/a.h")
        .expect("a language claims the file");
    assert_eq!(family, "cpp");

    assert_eq!(callers(graph, "mod"), []);
}

const GLOBALS: &str = "float4 tint = (1, 1, 1, 1);\n";

const SHADER: &str = "include \"globals.dshl\"\n\
                      shader lit\n{\n  \
                        (ps) { tint@f4 = tint; }\n  \
                        hlsl(ps) {\n#include \"common.hlsli\"\n    \
                          float4 shade(float4 c) { return c * tint; }\n    \
                          float4 main_ps(float x : TEXCOORD0) : SV_Target { return shade(hlslTwice(x)); }\n  \
                        }\n}\n";

#[test]
fn an_hlsl_block_calls_what_its_includes_define_and_reads_what_dshl_declares() {
    let (_tree, engine) = build(&[
        ("common.hlsli", COMMON),
        ("globals.dshl", GLOBALS),
        ("lit.dshl", SHADER),
    ]);
    let graph = graph(&engine, "lit.dshl");

    assert_eq!(
        callers(graph, "hlslTwice"),
        [("main_ps", confidence::INCLUDE)]
    );
    assert_eq!(
        callers(graph, "shade"),
        [("main_ps", confidence::SAME_FILE)]
    );
    let readers: Vec<(&str, u32)> = graph
        .references("tint", SiteQuery::new(usize::MAX))
        .expect("the name is defined")
        .sites
        .iter()
        .filter(|site| !site.call)
        .map(|site| (site.site_of.qualified_name, site.line))
        .collect();
    assert_eq!(readers, [("lit", 4), ("shade", 7)]);
}

const NESTED: &str = "struct Inner {\n  float v;\n  void Abort() { v = 0; }\n  void Flush() { v = 1; }\n};\n\
                      struct Outer {\n  Inner inner;\n  void Abort() { inner.Abort(); }\n  \
                        void Stop() { inner.Flush(); }\n  void Flush() { inner.Flush(); }\n};\n";

#[test]
fn a_member_call_on_a_field_binds_the_method_of_the_field_s_type() {
    let (_tree, engine) = build(&[("a.hlsl", NESTED)]);
    let graph = graph(&engine, "a.hlsl");
    let mut flushed = callers(graph, "Inner::Flush");
    flushed.sort_unstable();

    assert_eq!(
        callee_names(graph, "Outer::Abort"),
        [("Inner::Abort", confidence::RECEIVER)]
    );
    assert_eq!(
        flushed,
        [
            ("Outer::Flush", confidence::RECEIVER),
            ("Outer::Stop", confidence::RECEIVER)
        ]
    );
    assert_eq!(callers(graph, "Outer::Flush"), []);
    let aborted = (graph.callees("Outer::Abort", Limits::new(1))).expect("the name is defined");
    assert_eq!(aborted.self_call, None);
}

#[test]
fn a_call_through_a_chain_the_graph_cannot_follow_keeps_its_receiver_past_the_direct_includes() {
    let (_tree, engine) = build(&[
        (
            "emu.hlsli",
            "struct Emu {\n  float Sample(int s) { return 0; }\n};\n",
        ),
        ("common.hlsli", "#include \"emu.hlsli\"\n"),
        (
            "a.hlsl",
            "#include \"common.hlsli\"\n\
             float viaHeader(int i) { Material m; return m.textures[i].Sample(0); }\n\
             float viaValue() { return make().Compute(); }\n",
        ),
    ]);

    assert_eq!(
        callee_names(graph(&engine, "a.hlsl"), "viaHeader"),
        [("Emu::Sample", confidence::UNIQUE)]
    );
}

const SLOTS: &str = "struct Tex {\n  float Sample(int s) { return 0; }\n};\n\
                     struct Slot {\n  float Sample(int s) { return 1; }\n};\n\
                     struct Material {\n  Slot textures[4];\n  Slot albedo;\n};\n\
                     float viaElement(int i) { Material m; return m.textures[i].Sample(0); }\n\
                     float viaField() { Material m; return m.albedo.Sample(0); }\n";

#[test]
fn a_member_call_through_fields_and_elements_binds_the_method_of_the_last_link_s_type() {
    let (_tree, engine) = build(&[("b.hlsl", SLOTS)]);
    let graph = graph(&engine, "b.hlsl");
    let mut sampled = callers(graph, "Slot::Sample");
    sampled.sort_unstable();

    assert_eq!(
        sampled,
        [
            ("viaElement", confidence::RECEIVER),
            ("viaField", confidence::RECEIVER)
        ]
    );
    assert_eq!(callers(graph, "Tex::Sample"), []);
}

const FOREIGN: &str = "struct Px {\n  int GetDither() { Ptr pointer; return pointer.GetDither(); }\n};\n\
                       struct Emu {\n  float Sample(int s) { return texture_depth.Sample(s); }\n};\n";

#[test]
fn a_member_call_on_an_operand_of_a_type_the_graph_lacks_does_not_bind_its_caller() {
    let (_tree, engine) = build(&[("a.hlsl", FOREIGN), ("a.cpp", FOREIGN)]);
    let (_, cpp) = engine
        .graph_of("a.cpp")
        .expect("a language claims the file");

    for name in ["Px::GetDither", "Emu::Sample"] {
        let hlsl =
            (graph(&engine, "a.hlsl").callees(name, Limits::new(1))).expect("the name is defined");
        let recursed = (cpp.callees(name, Limits::new(1))).expect("the name is defined");
        assert_eq!(hlsl.self_call, None, "{name}");
        assert_eq!(hlsl.unresolved, 1, "{name}");
        assert_ne!(recursed.self_call, None, "{name}");
    }
}

#[test]
fn a_bare_call_of_an_overload_keeps_the_first_overload_of_its_file() {
    let (_tree, engine) = build(&[(
        "a.hlsl",
        "float2 twice(float2 v) { return float2(twice(v.x), twice(v.y)); }\n\
         float twice(float x) { return x * 2.0; }\n",
    )]);
    let first = Selector::new("twice", None).with_line(Some(1));

    let walk =
        (graph(&engine, "a.hlsl").callees(first, Limits::new(1))).expect("the name is defined");
    assert_ne!(walk.self_call, None);
}

const ROOTED: &str = "float f(float x) { return x; }\n\
                      struct Shape\n{\n  \
                        float f(float x) { return ::f(x); }\n  \
                        float g(float x) { return ::g(x); }\n  \
                        float area(float x) { return ::f(1.0) + ::g(x); }\n\
                      };\n";

#[test]
fn a_call_written_from_the_root_binds_the_global_function_past_the_methods_of_its_name() {
    let block = format!("shader s\n{{\n  hlsl(ps) {{\n{ROOTED}  }}\n}}\n");
    for (path, source, line) in [("a.hlsl", ROOTED, 1), ("s.dshl", block.as_str(), 4)] {
        let (_tree, engine) = build(&[(path, source)]);
        let graph = graph(&engine, path);

        for caller in ["Shape::f", "Shape::area"] {
            assert_eq!(
                callees(graph, caller),
                [(path, line, confidence::SAME_FILE)],
                "{path} {caller}"
            );
        }
        assert_eq!(callers(graph, "Shape::g"), [], "{path}");
    }
}

#[test]
fn a_call_written_from_the_root_binds_no_function_a_namespace_holds() {
    let held = "namespace N { float f(float x) { return x * 3; } }\n";
    let both = format!("{held}float f(float x) {{ return x; }}\n");
    for (defining, bound) in [(held, None), (both.as_str(), Some(2))] {
        let own = format!("{defining}float own(float x) {{ return ::f(x); }}\n");
        let including = "#include \"defining.hlsl\"\nfloat including(float x) { return ::f(x); }\n";
        let (_tree, engine) = build(&[
            ("own.hlsl", &own),
            ("defining.hlsl", defining),
            ("including.hlsl", including),
        ]);
        let graph = graph(&engine, "own.hlsl");

        for (caller, callee, tier) in [
            ("own", "own.hlsl", confidence::SAME_FILE),
            ("including", "defining.hlsl", confidence::INCLUDE),
        ] {
            assert_eq!(
                callees(graph, caller),
                Vec::from_iter(bound.map(|line| (callee, line, tier))),
                "{caller} with the function at {bound:?}"
            );
        }
    }
}

#[test]
fn an_hlsl_call_binds_no_overload_by_its_scalar_arguments() {
    let (_tree, engine) = build(&[
        (
            "lo_float.hlsli",
            "float lo(float a, float b) { return a; }\n",
        ),
        ("lo_int.hlsli", "int lo(int a, int b) { return a; }\n"),
        (
            "pick.hlsl",
            "#include \"lo_float.hlsli\"\n#include \"lo_int.hlsli\"\nnamespace scope {}\n\
             float pick(float a, float b) { return lo(a, b); }\n",
        ),
    ]);

    assert_eq!(callee_names(graph(&engine, "pick.hlsl"), "pick"), []);
}
