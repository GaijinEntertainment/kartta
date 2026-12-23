//! What an HLSL file, and the HLSL of a DSHL file's hlsl blocks, extracts to: the functions, structures, globals and
//! constant buffers it declares, the calls it makes, the names it reads and the files it includes.

use kartta_lang::{FILE_SCOPE, Language, RawExtraction, SymbolKind};
use kartta_lang_dshl::{Dshl, Hlsl};

fn hlsl(source: &str) -> RawExtraction {
    Hlsl::new().extract(source.as_bytes())
}

fn kinds(raw: &RawExtraction) -> Vec<(&str, SymbolKind, u32)> {
    raw.symbols
        .iter()
        .map(|symbol| (symbol.qualified_name.as_str(), symbol.kind, symbol.line))
        .collect()
}

fn calls(raw: &RawExtraction) -> Vec<(Option<&str>, &str)> {
    raw.calls
        .iter()
        .map(|call| {
            let caller = (call.site_of != FILE_SCOPE)
                .then(|| raw.symbols[call.site_of.0 as usize].name.as_str());
            (caller, call.callee.as_str())
        })
        .collect()
}

fn uses(raw: &RawExtraction) -> Vec<(&str, &str)> {
    raw.uses
        .iter()
        .filter(|usage| usage.site_of != FILE_SCOPE)
        .map(|usage| {
            (
                raw.symbols[usage.site_of.0 as usize].name.as_str(),
                usage.name.as_str(),
            )
        })
        .collect()
}

#[test]
fn hlsl_claims_its_files_in_any_case_into_the_dshl_family() {
    let hlsl = Hlsl::new();

    assert_eq!((hlsl.name(), hlsl.family()), ("hlsl", "dshl"));
    for path in [
        "s.hlsl",
        "inc/common.hlsli",
        "S.HLSL",
        "a/b.HlslI",
        "loading/fire.glsl",
        "A.GLSL",
    ] {
        assert!(hlsl.claims(path), "{path}");
    }
    for path in ["s.dshl", "s.vert", "s.fx", "s.hlsl.bak", "hlsl"] {
        assert!(!hlsl.claims(path), "{path}");
    }
    assert_eq!(hlsl.conventions(), Dshl::new().conventions());
}

#[test]
fn a_function_a_structure_and_a_global_are_symbols_on_their_lines() {
    let raw = hlsl(
        "float hlslTwice(float x) { return x * 2.0; }\n\
         struct VsOut\n{\n  float4 pos : SV_Position;\n  nointerpolation float2 tc : TEXCOORD0;\n};\n\
         Texture2D<float4> frame_tex : register(t0);\n\
         static const float PI = 3.14159;\n\
         float4 main_ps(VsOut input, out float depth : SV_Depth) : SV_Target0 { depth = 0; return 1; }\n",
    );

    assert_eq!(
        kinds(&raw),
        [
            ("hlslTwice", SymbolKind::Function, 1),
            ("VsOut", SymbolKind::Struct, 2),
            ("VsOut::pos", SymbolKind::Field, 4),
            ("VsOut::tc", SymbolKind::Field, 5),
            ("frame_tex", SymbolKind::Variable, 7),
            ("PI", SymbolKind::Constant, 8),
            ("main_ps", SymbolKind::Function, 9),
        ]
    );
    assert!(raw.symbols.iter().all(|symbol| symbol.exported));
    assert_eq!(
        raw.symbols[0].signature.as_deref(),
        Some("float hlslTwice(float x)")
    );
}

#[test]
fn a_call_drops_the_template_arguments_of_its_own_name_and_a_builtin_stays_out() {
    let raw = hlsl(
        "template <typename T> T twice(T x) { return x + x; }\n\
         float shade() { return twice<float>(1.0) + dot<float>(1.0, 2.0) + vector<float, 4>(0, 0, 0, 0).x; }\n\
         float rooted() { return ::twice<float>(1.0); }\n\
         float scoped() { return ns::twice<vector<float, 2> >(1.0) + Box<float>::area<int>(1.0); }\n",
    );

    assert_eq!(
        calls(&raw),
        [
            (Some("shade"), "twice"),
            (Some("rooted"), "::twice"),
            (Some("scoped"), "ns::twice"),
            (Some("scoped"), "Box<float>::area"),
        ]
    );
}

#[test]
fn a_constant_buffer_is_a_namespace_whose_members_stay_globals() {
    let raw = hlsl(
        "cbuffer PerFrame : register(b0)\n{\n  float4 tint;\n  float time;\n};\n\
         float4 shade() { return tint * time; }\n",
    );

    assert_eq!(
        kinds(&raw),
        [
            ("tint", SymbolKind::Variable, 3),
            ("time", SymbolKind::Variable, 4),
            ("shade", SymbolKind::Function, 6),
            ("PerFrame", SymbolKind::Namespace, 1),
        ]
    );
    let buffer = &raw.symbols[3];
    assert_eq!(buffer.end_line, 5);
    assert_eq!(
        buffer.signature.as_deref(),
        Some("cbuffer PerFrame : register(b0)")
    );
    assert_eq!(uses(&raw), [("shade", "tint"), ("shade", "time")]);
}

#[test]
fn an_include_is_a_directive_of_its_spelling() {
    let raw = hlsl("#include \"common.hlsli\"\n#include <lights/tiled.hlsli>\n");
    let specs: Vec<(&str, u32)> = raw
        .directives
        .iter()
        .map(|directive| (directive.spec.as_str(), directive.line))
        .collect();

    assert_eq!(specs, [("common.hlsli", 1), ("lights/tiled.hlsli", 2)]);
}

#[test]
fn a_call_of_a_function_is_recorded_and_a_call_hlsl_defines_is_not() {
    let raw = hlsl(
        "float3 tonemap(float3 c) { return c / (1 + c); }\n\
         float4 main_ps(float2 tc) : SV_Target\n{\n\
           float3 c = saturate(tonemap(float3(tc, 0)));\n\
           [unroll] for (int i = 0; i < 2; ++i) c = lerp(c, tonemap(c), 0.5);\n\
           return float4(mul(c, (float3x3)0), 1);\n}\n",
    );

    assert_eq!(
        calls(&raw),
        [(Some("main_ps"), "tonemap"), (Some("main_ps"), "tonemap")]
    );
}

#[test]
fn a_method_of_an_hlsl_object_is_recorded_only_on_a_value_of_a_type_the_file_names() {
    let raw = hlsl(
        "Texture2D<float4> frame_tex;\nSamplerState smp;\n\
         struct Fetch { float4 Load(int i) { return 0; } };\n\
         float4 main_ps(float2 tc, Fetch fetch) : SV_Target\n{\n\
           return frame_tex.SampleLevel(smp, tc, 0) + fetch.Load(0);\n}\n",
    );

    assert_eq!(calls(&raw), [(Some("main_ps"), "Load")]);
}

#[test]
fn a_method_of_an_hlsl_object_is_not_recorded_on_a_parameter_or_a_local_of_its_type() {
    let raw = hlsl(
        "struct Fetch { float4 Load(int i) { return 0; } float4 SampleLevel(float2 uv) { return 0; } };\n\
         float4 main_ps(Texture2D tex, SamplerState smp, Fetch fetch, float2 tc) : SV_Target\n{\n\
           Texture2D<float4> local = tex;\n\
           Texture2D layers[2] = { tex, tex };\n\
           ByteAddressBuffer words;\n\
           return tex.SampleLevel(smp, tc, 0) + local.SampleLevel(smp, tc, 0)\n\
             + layers[1].SampleLevel(smp, tc, 0) + words.Load(0)\n\
             + fetch.SampleLevel(tc);\n}\n",
    );

    assert_eq!(calls(&raw), [(Some("main_ps"), "SampleLevel")]);
}

#[test]
fn the_hlsl_of_a_dshl_file_s_blocks_extracts_beside_its_dshl() {
    let raw = Dshl::new().extract(
        b"float4 tint = (1, 1, 1, 1);\n\
          shader lit\n{\n\
            (ps) { tint@f4 = tint; }\n\
            hlsl(ps) {\n\
          #include \"common.hlsli\"\n\
          ##if shader == lit\n\
              float4 shade(float4 c) { return c * tint; }\n\
          ##endif\n\
              float4 main_ps() : SV_Target { return shade(1); }\n\
            }\n}\n",
    );

    assert_eq!(
        kinds(&raw),
        [
            ("tint", SymbolKind::Variable, 1),
            ("lit", SymbolKind::Class, 2),
            ("lit.tint", SymbolKind::Field, 4),
            ("shade", SymbolKind::Function, 8),
            ("main_ps", SymbolKind::Function, 10),
        ]
    );
    assert_eq!(calls(&raw), [(Some("main_ps"), "shade")]);
    assert_eq!(
        uses(&raw),
        [("lit", "tint"), ("lit", "lit"), ("shade", "tint")]
    );
    let specs: Vec<&str> = raw
        .directives
        .iter()
        .map(|directive| directive.spec.as_str())
        .collect();
    assert_eq!(specs, ["common.hlsli"]);
}

#[test]
fn every_hlsl_block_of_a_shader_is_read() {
    let raw = Dshl::new().extract(
        b"shader lit\n{\n\
            hlsl(vs) { float4 main_vs() : SV_Position { return 0; } }\n\
            hlsl(ps) { float4 main_ps() : SV_Target { return 0; } }\n\
          }\n",
    );

    assert_eq!(
        kinds(&raw),
        [
            ("lit", SymbolKind::Class, 1),
            ("main_vs", SymbolKind::Function, 3),
            ("main_ps", SymbolKind::Function, 4),
        ]
    );
}

#[test]
fn the_block_of_a_preshader_binding_declares_no_symbol() {
    let raw = Dshl::new().extract(
        b"buffer lights;\n\
          shader lit\n{\n\
            (ps) { lights@buf = lights hlsl { StructuredBuffer<float4> lights@buf; }; }\n\
            hlsl(ps) { float4 first() { return lights[0]; } }\n\
          }\n",
    );

    assert_eq!(
        kinds(&raw),
        [
            ("lights", SymbolKind::Variable, 1),
            ("lit", SymbolKind::Class, 2),
            ("lit.lights", SymbolKind::Field, 4),
            ("first", SymbolKind::Function, 5),
        ]
    );
    assert_eq!(uses(&raw), [("lit", "lights"), ("first", "lights")]);
}
