//! Protocol Buffers for the kartta code graph: the messages, enums, services and RPCs of `.proto` files.
//!
//! [`Proto`] implements [`Language`] with a reader of its own that follows protoc's parser statement by statement,
//! so it needs no grammar. It claims every file whose extension is `proto`, in any case. Its family is `proto`,
//! which no other language joins.
//!
//! # What a file extracts to
//!
//! A message, a group, an enum, a service, a field, a map field, an extension, an enum value and an RPC are symbols. A
//! message or a group is a struct symbol, an enum an enum, a service an interface and an RPC a method of it; a field, a
//! map field, a field of a `oneof` and an extension are fields, and an enum value an enum variant. A definition is
//! qualified by the file's package and the messages around it, `fx.Outer.Inner`, as protoc names it, and a member's
//! owner is the simple name of what declares it. The package makes no symbol of its own, and neither does a `oneof`,
//! whose fields belong to its message. An enum value is qualified as a sibling of its enum, `fx.RED` for `RED` in
//! `fx.Color`, its owner the enum. A group declares a message of its name and a field of that name in lower case. A
//! message or an enum is exported unless it is written `local`, or the file's edition keeps it local: a nested one from
//! edition 2024, any one not written `export` from edition 2026; its fields, enum values and RPCs follow it. An RPC is
//! an entry point, since a client calls it over the wire. A file whose opening comments hold a
//! [`Banner`](kartta_lang::Banner) is generated code.
//!
//! # Resolution
//!
//! An import names the file whose path ends with the import's path at a directory boundary, as protoc opens it below
//! one of the roots its `--proto_path` flags name, which a build file or a `buf.yaml` states and the tree does not.
//! Where no file ends so, it names the file whose path does once one Go major-version directory, `v2` or higher, is
//! left out, as `x/api/kv.proto` names `x/api/v3/kv.proto`: a vendored Go module sits below that directory, and the
//! imports between its files need not spell it. Where several files fit, the one that shares the most leading
//! directories with the importing file is named, and none where that leaves a tie. An import that names no file of the
//! repository, such as Google's well-known types, is an import as written. An `import public`, `weak` or `option` is
//! an import as any other.
//!
//! # Uses
//!
//! A type that a field, a map field's value, an `extend` or an RPC's argument or result names is a use of the type, and
//! a group's field uses the message the group declares. A name the file declares is read as protoc reads it, from the
//! scope of what names it outward, and the use binds that definition; a name of another file binds the definition of
//! that name in the files its imports name, a dotted name the one whose scope ends with what the name writes before its
//! last part, `types.Token` a `Token` of a package `fx.types`. A scalar type, `int32` or `string`, names nothing. An
//! option and a default value record no use, so no use reaches an extension that an option names, and the language
//! makes no call.
//!
//! # Fingerprint
//!
//! [`Proto::fingerprint`] identifies this crate's name and version and a digest of its manifest, of the versions its
//! build's lock resolves for its `[dependencies]` and of its source. A change to `kartta-lang` is covered by
//! `kartta_lang::FINGERPRINT`, which a cache keys beside it.
//!
//! # Examples
//!
//! ```
//! use kartta_lang::Language;
//! use kartta_lang_proto::Proto;
//!
//! let proto = Proto::new();
//! assert!(proto.claims("api/fx/v1/token.proto"));
//!
//! let raw = proto.extract(b"syntax = \"proto3\";\npackage fx;\nmessage Token { int32 v = 1; }\n");
//! let names: Vec<&str> = raw.symbols.iter().map(|symbol| symbol.qualified_name.as_str()).collect();
//! assert_eq!(names, ["fx.Token", "fx.Token.v"]);
//! ```

use kartta_lang::path::has_extension;
use kartta_lang::{
    Conventions, DocComments, Language, RawExtraction, Repository, Resolver, SymbolKind, ValueUses,
};

use crate::resolve::Imports;

mod lex;
mod resolve;
mod walk;

const CONVENTIONS: Conventions = {
    let mut conventions = Conventions::DEFAULT;
    conventions.includers = Some("the files whose import statement names this file");
    conventions.unrecorded_data = &[SymbolKind::Field];
    conventions.value_uses = ValueUses::Imported;
    conventions.unrecorded_definitions = Some("oneof");
    conventions
};

/// The Protocol Buffers language.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct Proto;

impl Proto {
    /// The Protocol Buffers language.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Language for Proto {
    fn name(&self) -> &'static str {
        "proto"
    }

    fn claims(&self, path: &str) -> bool {
        has_extension(path, &["proto"])
    }

    fn fingerprint(&self) -> &[u8] {
        env!("SOURCE_ID").as_bytes()
    }

    fn conventions(&self) -> Conventions {
        CONVENTIONS
    }

    fn doc_comments(&self) -> DocComments {
        DocComments::C_LIKE
    }

    fn extract(&self, source: &[u8]) -> RawExtraction {
        walk::raw_walk(source)
    }

    fn resolver(&self, _repository: &dyn Repository) -> Box<dyn Resolver> {
        Box::new(Imports)
    }
}
