//! What an HLSL file gives the `dshl` family's graph: its definitions, the files that include it, and the calls and
//! reads that bind across an include, from another HLSL file and from the hlsl block of a DSHL file.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Graph, Limits, SiteQuery, confidence};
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
