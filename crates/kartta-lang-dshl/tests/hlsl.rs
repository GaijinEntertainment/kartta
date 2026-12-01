//! What an HLSL file extracts to from its bytes alone: the functions, structures, globals and constant buffers it
//! declares and the files it includes.

use kartta_lang::{Language, RawExtraction, SymbolKind};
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

#[test]
fn hlsl_claims_its_files_in_any_case_into_the_dshl_family() {
    let hlsl = Hlsl::new();

    assert_eq!((hlsl.name(), hlsl.family()), ("hlsl", "dshl"));
    for path in ["s.hlsl", "inc/common.hlsli", "S.HLSL", "a/b.HlslI"] {
        assert!(hlsl.claims(path), "{path}");
    }
    for path in ["s.dshl", "s.glsl", "s.fx", "s.hlsl.bak", "hlsl"] {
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
