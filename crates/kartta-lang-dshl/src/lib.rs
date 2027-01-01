//! DSHL, the shader language of the Dagor Engine, and HLSL, the shading language its shaders hold, for the kartta code
//! graph: the shaders, blocks, macros and variables of shader source, the functions, structures and globals of HLSL,
//! the calls between them and the files they include.
//!
//! [`Dshl`] implements [`Language`] over the `tree-sitter-dshl` grammar. It claims every file whose extension is
//! `dshl`, in any case. [`Hlsl`] claims every `.hlsl`, `.hlsli` and `.glsl` file into the same graph, the family
//! `dshl`: a `.glsl` file an `hlsl { }` block includes is compiled as the block's HLSL.
//!
//! # What a file extracts to
//!
//! - A `shader`, each of its names, is a class, a `block` an interface, a `macro` a macro, and a render pass, a render
//!   pass group and a framebuffer layout each a class. Each is qualified by its own name: DSHL has one namespace per
//!   compilation, which its includes join. A macro a body declares belongs to no declaration, since the shader compiler
//!   takes every definition into one table. A `define_macro_if_not_defined` is a macro flagged as a fallback: the build
//!   skips it where a game defines the macro first, so a call bound to it may run the game's own.
//! - A variable and a sampler at file scope are variables: the global variables the engine sets by name. Inside a
//!   shader, a block or a macro, a variable is a field of the declaration around it, and a `local` variable is a
//!   temporary and no symbol. A preshader binding, `tex@smp2d = frame_tex`, is a field of its declaration, a `bool` a
//!   constant, and an `interval` an enum whose ranges are its variants.
//! - A `supports` statement makes each block it names a parent of the shader or block around it, of every name of a
//!   shader with several, the way a type implements an interface, and is a use of that block.
//! - A macro invocation, in a body or in a condition, is a call of the macro, made by the declaration around it. Only
//!   a macro is called: a call reaches no variable, constant or field. An invocation at file scope is a call from file
//!   scope, whose name the graph keeps. A call counts what its top-level commas split, and a macro takes exactly its
//!   parameters, since the shader compiler refuses any other count.
//! - A name a condition, an `assume`, a `##if`, `##bool` or `##declare` directive, a preshader value or a variable's
//!   initial value reads is a use, attributed to the declaration around it; so is a shader a `shader ==` condition
//!   names and a render pass a `pass` statement names. Keyword-like values — a sampler state, a render state, a
//!   channel mask — intrinsics and hardware features name nothing the script declares. The range a comparison tests an
//!   interval against, `quality == high`, is no use either: the graph binds no use to an enum variant.
//! - The text of an `hlsl { }` block is HLSL, read as an HLSL file is, below. Its `#include` lines are includes of the
//!   DSHL file. The block of a preshader binding, `buf@buf = buf hlsl { Buffer<uint> buf@buf; }`, is left out: it
//!   declares the HLSL side of the variable the binding reads, and its declaration would take the reads of that
//!   variable.
//!
//! # HLSL
//!
//! HLSL is read through the C++ extraction of `kartta-lang-cpp`, of a copy of the text that C++ reads: every byte
//! keeps its offset, and what HLSL writes and C++ does not is blanked. The copy blanks a parameter's or a declaration's
//! HLSL qualifier, `out`, `inout`, `groupshared` or `nointerpolation` among them, where a name follows it; a
//! semantic, a `register` or a `packoffset` after a declarator, a parameter or a function's head; an attribute,
//! `[numthreads(8, 8, 1)]` or `[unroll]`, that opens a statement or a declaration, and an upper-case macro alone in
//! its place before a loop, a branch or a block; and the head and the braces of a `cbuffer` or a `tbuffer`, whose
//! members are globals. In an `hlsl { }` block it also blanks DSHL's register suffix, `buf@uav`, and DSHL's own
//! directives, but for a `##if` and its branches, which it writes as `#if 1` so that each branch stays apart.
//!
//! What the C++ extraction finds is a symbol, as C++'s rules name it: a function, a structure and its fields, a
//! global. A `#define` with a parameter list is a macro that a call of its name binds, whatever count of arguments it
//! passes, unless HLSL itself defines a function or a method of its name. Of several definitions of such a name in the
//! file, a call binds the nearest one above it that no `#undef` ends and no branch of a conditional rules out, and
//! where there is none, what the file includes. Each name that the text of a `#define` passes arguments to is called by
//! its macro, or from file scope where the `#define` is no macro, and binds as a call in a function of the file does; a
//! parameter, a name that `##` builds and a member are no such name. A `#define` without parameters whose text is one
//! name gives that name to the calls of its own where it is in force. A definition below the text answers it where none
//! above it is in force, since the text stands where the macro is used. A `cbuffer` or a `tbuffer` is a namespace
//! symbol of its name whose members stay globals. Every declaration outside a body is exported, `static` included,
//! since an include pastes its file's text in. A call spelled by one of HLSL's own scalar, vector or matrix types,
//! `float4(...)`, or by one of its intrinsic functions, `saturate(...)`, is not recorded: the compiler defines them,
//! and a namesake a file declares is most often a stand-in for the compiler's. Neither is a member call on a parameter
//! or a local declared as an HLSL object type, `Texture2D t` and then `t.SampleLevel(...)`, nor a call of an object's
//! method, `SampleLevel` or `Load`, on a value whose type the file does not name, as a global's. A call written from
//! the root, `::f(x)`, binds only a function that no namespace and no structure holds.
//!
//! # Generated code
//!
//! A DSHL or an HLSL file whose opening comments hold a [`Banner`] is generated code.
//!
//! # Resolution
//!
//! The shader compiler looks an `include` up in the directories its build configuration states, then beside the
//! including file. [`Dshl::resolver`] matches a spelling against the files whose path ends in it. Of several, the
//! nearest is the one sharing the most directories with the including file, and none where two share as many. It is the
//! answer where a configuration that compiles the including file finds it, or where none of them finds a file; else the
//! answer is the one file that all those that find one find. Where no configuration compiles the including file, those
//! that search a directory above it are asked. A configuration is a `.blk` file in a directory above a `.dshl` file
//! that states an `incDir`, or an `includePath` in its `source` block, itself or through a file it includes. It
//! searches its own directory and then those, first below its own directory and then below each `mountPoint` it states,
//! and compiles each `file` of its `source` block and what such a file includes, directly or in turn.
//!
//! A spelling that climbs, `../common.dshl`, is taken relative to the including file. An include that these rules
//! leave without a file is kept as an import. An HLSL `#include`, of an HLSL file or of an `hlsl { }` block, takes the
//! file of its spelling beside the including file first, where the compiler looks first, and resolves as an `include`
//! where there is none.
//!
//! A use binds what its own file declares, else what the one file it includes directly declares, else what the one
//! file those include in turn declares, as [`ValueUses::ImportedThenReached`] says; a name two files of one such step
//! declare binds neither. An `interval` names the ranges of the global of its name, so a read it would take, or tie
//! on, binds the one variable of the name those files hold, where they hold one. A use all that leaves unbound binds
//! the one file that declares the name of all the scripts its file compiles in, since an included file reads what its
//! includers declare, and of several the copy nearest the use, since a game keeps its own copy of a global's file. A
//! use of a field, `r.origin`, binds the field of the structure `r` is declared as, or of a base of it, each looked for
//! in the file, then in the files it includes, then in those they include in turn, then the same way in the files that
//! include it.
//!
//! A macro call binds what its own file declares, else the one file it includes directly, else the one file those
//! include in turn, as [`IncludeReach::Script`] says, unless a copy of the macro sits nearer the call, else the macro
//! the tiers by name find. Each step reads only the macros that take the call's arguments, and a call none takes binds
//! nothing. What a file reaches through an include that another file writes of a file outside its own directory is the
//! copy beside the first file, where there is one, as a game's configuration lists the game's own directory first.
//!
//! # Fingerprint
//!
//! [`Dshl::fingerprint`] identifies this crate's name and version, a digest of its manifest, of the versions its
//! build's lock resolves for its `[dependencies]` and of its source, and the grammar: its version, ABI version, node
//! types, and the counts of its node kinds, parse states and fields. A change to `kartta-lang` is covered by
//! `kartta_lang::FINGERPRINT`, which a cache keys beside it. It cannot see a grammar built from changed sources that
//! keep its version and tables, nor a change to the tree-sitter runtime that keeps its version.
//!
//! # Examples
//!
//! ```
//! use kartta_lang::Language;
//! use kartta_lang_dshl::Dshl;
//!
//! let dshl = Dshl::new();
//! assert!(dshl.claims("prog/shaders/water.dshl"));
//!
//! let raw = dshl.extract(b"texture frame_tex;\nshader water { supports global_frame; }\n");
//! let names: Vec<&str> = raw.symbols.iter().map(|symbol| symbol.qualified_name.as_str()).collect();
//! assert_eq!(names, ["frame_tex", "water"]);
//! assert_eq!(raw.symbols[1].parents, ["global_frame"]);
//! ```

use std::sync::OnceLock;

use kartta_lang::path::has_extension;
use kartta_lang::{
    Banner, CallsApart, Conventions, DocComments, IncludeLookup, IncludeReach, Language,
    OwnMembers, RawExtraction, Receivers, Recursion, Repository, Resolver, ValueUses,
};
use kartta_lang_cpp::Cpp;

use crate::resolve::DshlResolver;

mod configurations;
mod copy;
mod hlsl;
mod in_force;
mod resolve;
mod walk;

/// The DSHL language.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct Dshl;

impl Dshl {
    /// The DSHL language.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

const BANNER: Banner = Banner::new().with_lines(&["//"]).with_block("/*", "*/");

const CONVENTIONS: Conventions = {
    let mut conventions = Conventions::DEFAULT;
    conventions.own_members = OwnMembers::Unreached;
    conventions.values_are_call_targets = false;
    conventions.value_uses = ValueUses::ImportedThenReached;
    conventions.include_reach = IncludeReach::Script;
    conventions.include_lookup = IncludeLookup::StartingDirectoryFirst;
    // constraint: HLSL looks a member up in the record type of its base (DXC `Sema/SemaExprMember.cpp:1253-1256`), and
    // the C++ extraction of its text spells a chain of fields as C++'s; a scope separator would read DSHL's dotted
    // owners, a block a macro declares, as scopes
    conventions.receivers = Receivers::FieldChains;
    conventions.recursion = Recursion::Rejected;
    conventions.calls_apart = CallsApart::PastTheirFile;
    conventions.includers =
        Some("the files whose include, or #include inside an hlsl block, names this file");
    conventions.foreign_includers = Some(
        "the files whose include, or #include inside an hlsl block, names this file, listed with lang=\"dshl\"",
    );
    conventions.unrecorded_definitions =
        Some("#define without parameters, enumerator or namespace");
    conventions
};

impl Language for Dshl {
    fn name(&self) -> &'static str {
        "dshl"
    }

    fn claims(&self, path: &str) -> bool {
        has_extension(path, &["dshl"])
    }

    fn fingerprint(&self) -> &[u8] {
        fingerprint()
    }

    fn doc_comments(&self) -> DocComments {
        DocComments::C_LIKE
    }

    fn conventions(&self) -> Conventions {
        CONVENTIONS
    }

    fn extract(&self, source: &[u8]) -> RawExtraction {
        let raw = kartta_lang::tree::extract(&grammar(), source, walk::raw_walk);
        flagged_by_its_header(raw, source)
    }

    fn resolver(&self, repository: &dyn Repository) -> Box<dyn Resolver> {
        Box::new(DshlResolver::new(repository))
    }
}

/// HLSL, the shading language of Direct3D, as a language of the `dshl` family, whose files resolve against DSHL files
/// in one graph.
///
/// It claims `.hlsl`, `.hlsli` and `.glsl` files, in any letter case, and resolves and binds as [`Dshl`] does. A
/// `.glsl` file is read as HLSL because an include pastes its text into the including block, whatever its extension.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct Hlsl;

impl Hlsl {
    /// The HLSL language.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Language for Hlsl {
    fn name(&self) -> &'static str {
        "hlsl"
    }

    fn family(&self) -> &'static str {
        "dshl"
    }

    fn claims(&self, path: &str) -> bool {
        has_extension(path, &["hlsl", "hlsli", "glsl"])
    }

    fn fingerprint(&self) -> &[u8] {
        fingerprint()
    }

    fn doc_comments(&self) -> DocComments {
        DocComments::C_LIKE
    }

    fn conventions(&self) -> Conventions {
        CONVENTIONS
    }

    fn extract(&self, source: &[u8]) -> RawExtraction {
        flagged_by_its_header(hlsl::extract(source, None, &[]), source)
    }

    fn resolver(&self, repository: &dyn Repository) -> Box<dyn Resolver> {
        Dshl.resolver(repository)
    }
}

// constraint: the C++ extraction reads a copy that holds only the `hlsl { }` blocks, so it takes a block's first
// comment for the header of the file
fn flagged_by_its_header(mut raw: RawExtraction, source: &[u8]) -> RawExtraction {
    let generated = BANNER.opens(source);
    for symbol in &mut raw.symbols {
        symbol.flags = symbol.flags.with_generated(generated);
    }
    raw
}

// constraint: HLSL text, a file's or a block's, is extracted by `kartta-lang-cpp`, so a change there changes what
// either language extracts from the same bytes
fn fingerprint() -> &'static [u8] {
    static FINGERPRINT: OnceLock<Vec<u8>> = OnceLock::new();
    FINGERPRINT.get_or_init(|| {
        let own = kartta_lang::tree_sitter_fingerprint!(grammar(), tree_sitter_dshl::NODE_TYPES);
        [own.as_slice(), Cpp::new().fingerprint()].concat()
    })
}

fn grammar() -> tree_sitter::Language {
    tree_sitter_dshl::LANGUAGE.into()
}
