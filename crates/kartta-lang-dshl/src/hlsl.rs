use std::ops::{Range, RangeInclusive};

use kartta_lang::{CallRef, FILE_SCOPE, Language, RawExtraction, Symbol, SymbolId, SymbolKind};
use kartta_lang_cpp::Cpp;

use crate::copy::{self, Copy, Directive};
use crate::in_force;
use crate::resolve::HLSL_INCLUDE;

/// The extraction of the HLSL text of `source`, all of it, or the spans `blocks` names alone, as the C++ extraction
/// reads its copy. `pasted` are the lines of the DSHL macros, whose text stands where they are expanded.
pub(crate) fn extract(
    source: &[u8],
    blocks: Option<&[Range<usize>]>,
    pasted: &[RangeInclusive<u32>],
) -> RawExtraction {
    let Copy {
        text,
        declarations,
        directives,
        calls,
    } = copy::copy(source, blocks);
    let mut raw = Cpp::new().extract(&text);
    drop(text);
    for directive in &mut raw.directives {
        directive.form = HLSL_INCLUDE;
    }
    raw.calls.retain_mut(|call| match call.receiver.as_deref() {
        None => {
            // constraint: the family joins scopes with no separator, so its graph looks a callee up as it is recorded,
            // and one recorded with its template arguments names no definition
            call.callee
                .truncate(without_own_arguments(&call.callee).len());
            !names_a_builtin(call.callee.trim_start_matches("::"))
        }
        Some("") => !names_an_object_method(&call.callee),
        Some(receiver) => !names_an_object_type(receiver),
    });

    let mut local = vec![false; raw.symbols.len()];
    for &SymbolId(id) in &raw.local_symbols {
        if let Some(flag) = local.get_mut(id as usize) {
            *flag = true;
        }
    }
    // constraint: an include pastes its file's text into the includer (DXC `Lex/PPDirectives.cpp:1837`), so every
    // declaration outside a body, a `static` one included, is seen by each file that includes its file
    for (symbol, local) in raw.symbols.iter_mut().zip(local) {
        symbol.exported |= !local;
    }

    let mut line_of = lines(source);
    let mut callers = Vec::new();
    for declaration in declarations {
        let start = declaration.head.start;
        let line = line_of(start);
        let name = String::from_utf8_lossy(&source[declaration.name]).into_owned();
        // constraint: no call of a function or a method that HLSL defines is recorded, so a macro of its name,
        // `tex2D(a, uv)`, would only take the member calls on a value whose type the graph does not hold
        if declaration.kind == SymbolKind::Macro
            && (names_a_builtin(&name) || names_an_object_method(&name))
        {
            callers.push(FILE_SCOPE);
            continue;
        }

        let end_line = line + newlines(&source[start..declaration.end]);
        let mut symbol = Symbol::new(name, declaration.kind, line, end_line);
        symbol.exported = true;
        let head = String::from_utf8_lossy(source[declaration.head].trim_ascii()).into_owned();
        symbol.signature = Some(head);
        callers.push(raw.push_symbol(symbol));
    }

    let mut line_of = lines(source);
    for (declaration, name) in calls {
        let line = line_of(name.start);
        let callee = String::from_utf8_lossy(&source[name]).into_owned();
        if !names_a_builtin(callee.trim_start_matches("::")) {
            let site_of = declaration.map_or(FILE_SCOPE, |at| callers[at]);
            (raw.calls).push(CallRef::new(site_of, callee, None, line));
        }
    }

    let mut line_of = lines(source);
    let directives: Vec<(u32, Directive)> = (directives.into_iter())
        .map(|(at, directive)| (line_of(at), directive))
        .collect();
    in_force::bind(&mut raw, source, &directives, pasted);
    raw
}

/// `callee` without the template arguments its last name takes, `ns::f` of `ns::f<int>`, or `callee` itself where that
/// name takes none, as in `Box<int>::f`.
fn without_own_arguments(callee: &str) -> &str {
    if !callee.ends_with('>') {
        return callee;
    }
    let mut depth = 0_i32;
    let open = callee.rmatch_indices(['<', '>']).find(|(_, bracket)| {
        depth += if *bracket == ">" { 1 } else { -1 };
        depth == 0
    });
    open.map_or(callee, |(at, _)| &callee[..at])
}

// constraint: HLSL's scalar, vector and matrix types (DXC `AST/ASTContextHLSL.cpp:60-66`, `:1600`, `:1626`) and its
// intrinsic functions (DXC `utils/hct/gen_intrin_main.txt:86-415`) are the compiler's own, so a call spelled by one
// names nothing a file declares, as a call spelled by a C++ type keyword names nothing
pub(crate) fn names_a_builtin(callee: &str) -> bool {
    INTRINSICS.binary_search(&callee).is_ok() || names_a_numeric_type(callee)
}

fn names_a_numeric_type(name: &str) -> bool {
    let scalar = name.trim_end_matches(|byte: char| byte.is_ascii_digit() || byte == 'x');
    let shape = &name[scalar.len()..];
    let dimension = |digit: &str| matches!(digit, "1" | "2" | "3" | "4");
    let shaped = match shape.split_once('x') {
        None => shape.is_empty() || dimension(shape),
        Some((rows, columns)) => dimension(rows) && dimension(columns),
    };
    (shaped && SCALARS.contains(&scalar)) || matches!(name, "vector" | "matrix")
}

fn names_an_object_method(name: &str) -> bool {
    OBJECT_METHODS.binary_search(&name).is_ok()
}

fn names_an_object_type(receiver: &str) -> bool {
    let name = receiver.split_once('<').map_or(receiver, |(name, _)| name);
    OBJECT_TYPES.binary_search(&name).is_ok()
}

#[rustfmt::skip]
const SCALARS: [&str; 23] = [
    "bool", "int", "uint", "dword", "half", "float", "double", "min10float", "min16float", "min12int", "min16int",
    "min16uint", "int16_t", "int32_t", "int64_t", "uint16_t", "uint32_t", "uint64_t", "float16_t", "float32_t",
    "float64_t", "int8_t4_packed", "uint8_t4_packed",
];

#[rustfmt::skip]
const INTRINSICS: [&str; 227] = [
    "AcceptHitAndEndSearch", "AddUint64", "AllMemoryBarrier", "AllMemoryBarrierWithGroupSync", "AllocateRayQuery",
    "Barrier", "CallShader", "CheckAccessFullyMapped", "ClusterID", "CreateResourceFromHeap", "D3DCOLORtoUBYTE4",
    "DebugBreak", "DeviceMemoryBarrier", "DeviceMemoryBarrierWithGroupSync", "DispatchMesh",
    "DispatchRaysDimensions", "DispatchRaysIndex", "EvaluateAttributeAtSample", "EvaluateAttributeCentroid",
    "EvaluateAttributeSnapped", "GeometryIndex", "GetAttributeAtVertex", "GetGroupWaveCount", "GetGroupWaveIndex",
    "GetRemainingRecursionLevels", "GetRenderTargetSampleCount", "GetRenderTargetSamplePosition",
    "GroupMemoryBarrier", "GroupMemoryBarrierWithGroupSync", "HitKind", "IgnoreHit", "InstanceID", "InstanceIndex",
    "InterlockedAdd", "InterlockedAnd", "InterlockedCompareExchange", "InterlockedCompareExchangeFloatBitwise",
    "InterlockedCompareStore", "InterlockedCompareStoreFloatBitwise", "InterlockedExchange", "InterlockedMax",
    "InterlockedMin", "InterlockedOr", "InterlockedXor", "IsHelperLane", "NonUniformResourceIndex",
    "ObjectRayDirection", "ObjectRayOrigin", "ObjectToWorld", "ObjectToWorld3x4", "ObjectToWorld4x3",
    "PrimitiveIndex", "Process2DQuadTessFactorsAvg", "Process2DQuadTessFactorsMax", "Process2DQuadTessFactorsMin",
    "ProcessIsolineTessFactors", "ProcessQuadTessFactorsAvg", "ProcessQuadTessFactorsMax",
    "ProcessQuadTessFactorsMin", "ProcessTriTessFactorsAvg", "ProcessTriTessFactorsMax", "ProcessTriTessFactorsMin",
    "QuadAll", "QuadAny", "QuadReadAcrossDiagonal", "QuadReadAcrossX", "QuadReadAcrossY", "QuadReadLaneAt",
    "RayFlags", "RayTCurrent", "RayTMin", "ReportHit", "SetMeshOutputCounts", "TraceRay", "TriangleObjectPositions",
    "WaveActiveAllEqual", "WaveActiveAllTrue", "WaveActiveAnyTrue", "WaveActiveBallot", "WaveActiveBitAnd",
    "WaveActiveBitOr", "WaveActiveBitXor", "WaveActiveCountBits", "WaveActiveMax", "WaveActiveMin",
    "WaveActiveProduct", "WaveActiveSum", "WaveGetLaneCount", "WaveGetLaneIndex", "WaveIsFirstLane", "WaveMatch",
    "WaveMultiPrefixBitAnd", "WaveMultiPrefixBitOr", "WaveMultiPrefixBitXor", "WaveMultiPrefixCountBits",
    "WaveMultiPrefixProduct", "WaveMultiPrefixSum", "WavePrefixCountBits", "WavePrefixProduct", "WavePrefixSum",
    "WaveReadLaneAt", "WaveReadLaneFirst", "WorldRayDirection", "WorldRayOrigin", "WorldToObject",
    "WorldToObject3x4", "WorldToObject4x3", "abort", "abs", "acos", "all", "and", "any", "asdouble", "asfloat",
    "asfloat16", "asin", "asint", "asint16", "asuint", "asuint16", "atan", "atan2", "ceil", "clamp", "clip", "cos",
    "cosh", "countbits", "cross", "ddx", "ddx_coarse", "ddx_fine", "ddy", "ddy_coarse", "ddy_fine", "degrees",
    "determinant", "distance", "dot", "dot2add", "dot4add_i8packed", "dot4add_u8packed", "dst", "exp", "exp2",
    "f16tof32", "f32tof16", "faceforward", "firstbithigh", "firstbitlow", "floor", "fma", "fmod", "frac", "frexp",
    "fwidth", "isfinite", "isinf", "isnan", "isnormal", "ldexp", "length", "lerp", "lit", "log", "log10", "log2",
    "mad", "max", "min", "modf", "msad4", "mul", "normalize", "or", "pack_clamp_s8", "pack_clamp_u8", "pack_s8",
    "pack_u8", "pow", "printf", "radians", "rcp", "reflect", "refract", "reversebits", "round", "rsqrt", "saturate",
    "select", "sign", "sin", "sincos", "sinh", "smoothstep", "source_mark", "sqrt", "step", "tan", "tanh", "tex1D",
    "tex1Dbias", "tex1Dgrad", "tex1Dlod", "tex1Dproj", "tex2D", "tex2Dbias", "tex2Dgrad", "tex2Dlod", "tex2Dproj",
    "tex3D", "tex3Dbias", "tex3Dgrad", "tex3Dlod", "tex3Dproj", "texCUBE", "texCUBEbias", "texCUBEgrad",
    "texCUBElod", "texCUBEproj", "transpose", "trunc", "unpack_s8s16", "unpack_s8s32", "unpack_u8u16",
    "unpack_u8u32",
];

// constraint: a method of an HLSL object, a texture's `SampleLevel` or a buffer's `Load` (DXC
// `utils/hct/gen_intrin_main.txt:433-1649`), called on a value whose type the file does not name, as a global's,
// is most often the compiler's own; recorded, it bound by name alone to a struct's method that stands in for one
#[rustfmt::skip]
const OBJECT_METHODS: [&str; 146] = [
    "Abort", "Append", "CalculateLevelOfDetail", "CalculateLevelOfDetailUnclamped", "CandidateClusterID",
    "CandidateGeometryIndex", "CandidateInstanceContributionToHitGroupIndex", "CandidateInstanceID",
    "CandidateInstanceIndex", "CandidateObjectRayDirection", "CandidateObjectRayOrigin", "CandidateObjectToWorld3x4",
    "CandidateObjectToWorld4x3", "CandidatePrimitiveIndex", "CandidateProceduralPrimitiveNonOpaque",
    "CandidateTriangleBarycentrics", "CandidateTriangleFrontFace", "CandidateTriangleObjectPositions",
    "CandidateTriangleRayT", "CandidateType", "CandidateWorldToObject3x4", "CandidateWorldToObject4x3",
    "CommitNonOpaqueTriangleHit", "CommitProceduralPrimitiveHit", "CommittedClusterID", "CommittedGeometryIndex",
    "CommittedInstanceContributionToHitGroupIndex", "CommittedInstanceID", "CommittedInstanceIndex",
    "CommittedObjectRayDirection", "CommittedObjectRayOrigin", "CommittedObjectToWorld3x4", "CommittedObjectToWorld4x3",
    "CommittedPrimitiveIndex", "CommittedRayT", "CommittedStatus", "CommittedTriangleBarycentrics",
    "CommittedTriangleFrontFace", "CommittedTriangleObjectPositions", "CommittedWorldToObject3x4",
    "CommittedWorldToObject4x3", "Consume", "Count", "DecrementCounter", "FinishedCrossGroupSharing", "FromRayQuery",
    "Gather", "GatherAlpha", "GatherBlue", "GatherCmp", "GatherCmpAlpha", "GatherCmpBlue", "GatherCmpGreen",
    "GatherCmpRed", "GatherGreen", "GatherRaw", "GatherRed", "GetAttributes", "GetBufferContents", "GetClusterID",
    "GetDimensions", "GetGeometryIndex", "GetGroupNodeOutputRecords", "GetHitKind", "GetInstanceID", "GetInstanceIndex",
    "GetObjectRayDirection", "GetObjectRayOrigin", "GetObjectToWorld3x4", "GetObjectToWorld4x3", "GetPrimitiveIndex",
    "GetRayFlags", "GetRayTCurrent", "GetRayTMin", "GetSamplePosition", "GetShaderTableIndex",
    "GetThreadNodeOutputRecords", "GetWorldRayDirection", "GetWorldRayOrigin", "GetWorldToObject3x4",
    "GetWorldToObject4x3", "GroupIncrementOutputCount", "IncrementCounter", "InterlockedAdd", "InterlockedAdd64",
    "InterlockedAnd", "InterlockedAnd64", "InterlockedCompareExchange", "InterlockedCompareExchange64",
    "InterlockedCompareExchangeFloatBitwise", "InterlockedCompareStore", "InterlockedCompareStore64",
    "InterlockedCompareStoreFloatBitwise", "InterlockedExchange", "InterlockedExchange64", "InterlockedExchangeFloat",
    "InterlockedMax", "InterlockedMax64", "InterlockedMin", "InterlockedMin64", "InterlockedOr", "InterlockedOr64",
    "InterlockedXor", "InterlockedXor64", "Invoke", "IsHit", "IsMiss", "IsNop", "IsValid", "Load", "Load2", "Load3",
    "Load4", "LoadLocalRootTableConstant", "MakeMiss", "MakeNop", "OutputComplete", "Proceed", "RayFlags", "RayTMin",
    "RestartStrip", "Sample", "SampleBias", "SampleCmp", "SampleCmpBias", "SampleCmpGrad", "SampleCmpLevel",
    "SampleCmpLevelZero", "SampleGrad", "SampleLevel", "SetShaderTableIndex", "Store", "Store2", "Store3", "Store4",
    "SubpassLoad", "ThreadIncrementOutputCount", "TraceRay", "TraceRayInline", "TriangleObjectPositions",
    "WorldRayDirection", "WorldRayOrigin", "WriteSamplerFeedback", "WriteSamplerFeedbackBias",
    "WriteSamplerFeedbackGrad", "WriteSamplerFeedbackLevel",
];

// constraint: DXC defines every method of these object types itself (DXC `Sema/SemaHLSL.cpp:2461-2676`, their names at
// `:1786-1961`), so a member call on a value declared as one, a parameter or a local, names no method a file declares
#[rustfmt::skip]
const OBJECT_TYPES: [&str; 58] = [
    "AppendStructuredBuffer", "Buffer", "ByteAddressBuffer", "ConsumeStructuredBuffer", "EmptyNodeInput",
    "EmptyNodeOutput", "FeedbackTexture2D", "FeedbackTexture2DArray", "GroupNodeInputRecords", "GroupNodeOutputRecords",
    "LineStream", "NodeOutput", "PointStream", "RWBuffer", "RWByteAddressBuffer", "RWDispatchNodeInputRecord",
    "RWGroupNodeInputRecords", "RWStructuredBuffer", "RWTexture1D", "RWTexture1DArray", "RWTexture2D",
    "RWTexture2DArray", "RWTexture2DMS", "RWTexture2DMSArray", "RWTexture3D", "RasterizerOrderedBuffer",
    "RasterizerOrderedByteAddressBuffer", "RasterizerOrderedStructuredBuffer", "RasterizerOrderedTexture1D",
    "RasterizerOrderedTexture1DArray", "RasterizerOrderedTexture2D", "RasterizerOrderedTexture2DArray",
    "RasterizerOrderedTexture3D", "RayQuery", "StructuredBuffer", "SubpassInput", "SubpassInputMS", "Texture1D",
    "Texture1DArray", "Texture2D", "Texture2DArray", "Texture2DMS", "Texture2DMSArray", "Texture3D", "TextureCube",
    "TextureCubeArray", "ThreadNodeOutputRecords", "TriangleStream", "dx::HitObject", "vk::SampledTexture1D",
    "vk::SampledTexture1DArray", "vk::SampledTexture2D", "vk::SampledTexture2DArray", "vk::SampledTexture2DMS",
    "vk::SampledTexture2DMSArray", "vk::SampledTexture3D", "vk::SampledTextureCUBE", "vk::SampledTextureCUBEArray",
];

/// The one-based line of each offset of `source` it is asked for, one after another in the order of the text.
fn lines(source: &[u8]) -> impl FnMut(usize) -> u32 {
    let (mut line, mut counted) = (1, 0);
    move |at| {
        line += newlines(&source[counted..at]);
        counted = at;
        line
    }
}

fn newlines(text: &[u8]) -> u32 {
    let lines = text.split(|&byte| byte == b'\n').count();
    u32::try_from(lines - 1).unwrap_or(u32::MAX)
}

/// Appends `hlsl`'s records to `raw`, each of its symbol ids moved past `raw`'s symbols; its directives are left
/// out, since a DSHL file reads the `#include` lines of its hlsl blocks itself.
pub(crate) fn append(raw: &mut RawExtraction, hlsl: RawExtraction) {
    let offset = u32::try_from(raw.symbols.len()).unwrap_or(u32::MAX);
    let shift = |id: SymbolId| {
        if id == FILE_SCOPE {
            id
        } else {
            SymbolId(id.0.saturating_add(offset))
        }
    };

    raw.symbols.extend(hlsl.symbols);
    raw.callables
        .extend(hlsl.callables.into_iter().map(|mut callable| {
            callable.symbol = shift(callable.symbol);
            callable
        }));
    raw.folded_declarations
        .extend(hlsl.folded_declarations.into_iter().map(|mut folded| {
            folded.definition = shift(folded.definition);
            folded
        }));
    raw.calls.extend(hlsl.calls.into_iter().map(|mut call| {
        call.site_of = shift(call.site_of);
        call
    }));
    raw.local_calls
        .extend(hlsl.local_calls.into_iter().map(|mut call| {
            call.site_of = shift(call.site_of);
            call.local = shift(call.local);
            call
        }));
    raw.uses.extend(hlsl.uses.into_iter().map(|mut usage| {
        usage.site_of = shift(usage.site_of);
        usage
    }));
    raw.local_symbols
        .extend(hlsl.local_symbols.into_iter().map(shift));
    raw.entry_candidates
        .extend(hlsl.entry_candidates.into_iter().map(shift));
    raw.assertions.extend(hlsl.assertions);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_intrinsics_and_the_object_methods_are_sorted_for_their_search() {
        assert!(INTRINSICS.is_sorted());
        assert!(OBJECT_METHODS.is_sorted());
        assert!(OBJECT_TYPES.is_sorted());
    }

    #[test]
    fn a_numeric_type_is_a_scalar_vector_or_matrix_shape_of_hlsl_s_scalars() {
        for name in [
            "float",
            "float4",
            "half3x3",
            "uint16_t2",
            "min16float4",
            "bool1x4",
            "vector",
            "matrix",
        ] {
            assert!(names_a_numeric_type(name), "{name}");
        }
        for name in [
            "float5", "float4x", "floatx4", "float0", "vec4", "x", "tonemap", "Float4",
        ] {
            assert!(!names_a_numeric_type(name), "{name}");
        }
    }
}
