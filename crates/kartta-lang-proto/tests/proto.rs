//! What a `.proto` file extracts to.
#![expect(
    clippy::panic,
    reason = "clippy's allow-panic-in-tests only covers #[cfg(test)] modules, and an integration test crate is built \
              without cfg(test), so a missing symbol fails the test by a panic"
)]

use kartta_lang::{Extraction, Language, MemoryRepository, RawExtraction, Symbol, SymbolKind};
use kartta_lang_proto::Proto;

const SAMPLE: &str = r#"// A sample.
syntax = "proto2";

package fx.v1;

import "google/protobuf/timestamp.proto";

option java_package = "com.fx.v1";

/* The token. */
message Token {
  option (fx.opt) = { name: "x" list: [1, 2] };
  required int32 v = 1 [default = 3];
  optional .google.protobuf.Timestamp at = 2;
  repeated Token.Inner inner = 3;
  map<string, Inner> by_name = 4;
  message Inner {
    enum Kind { KIND_UNSET = 0; KIND_ONE = 1 [deprecated = true]; }
    optional Kind kind = 1;
  }
  oneof choice {
    string text = 5;
    int64 count = 6;
  }
  optional group Result = 7 {
    optional string url = 8;
  }
  extensions 100 to max;
  reserved 9, 10;
  reserved "old";
}

enum Color {
  option allow_alias = true;
  RED = 0;
  CRIMSON = 0;
}

extend Token {
  optional string note = 100;
}

service Tokens {
  option (fx.svc) = true;
  rpc Get(Token) returns (Token);
  rpc Watch(stream Token) returns (stream Token) {
    option deprecated = true;
  }
}
"#;

fn extract(source: &str) -> RawExtraction {
    Proto::new().extract(source.as_bytes())
}

fn symbol<'r>(symbols: &'r [Symbol], qualified: &str) -> &'r Symbol {
    symbols
        .iter()
        .find(|symbol| symbol.qualified_name == qualified)
        .unwrap_or_else(|| panic!("no symbol {qualified}"))
}

/// A symbol as `qualified owner kind line-end`, `-` for no owner.
fn described(symbol: &Symbol) -> String {
    format!(
        "{} {} {} {}-{}",
        symbol.qualified_name,
        symbol.owner.as_deref().unwrap_or("-"),
        symbol.kind,
        symbol.line,
        symbol.end_line
    )
}

#[test]
fn every_definition_is_a_symbol_qualified_by_the_package_and_the_messages_around_it() {
    let raw = extract(SAMPLE);
    let found: Vec<String> = raw.symbols.iter().map(described).collect();

    assert_eq!(
        found,
        [
            "fx.v1.Token - struct 11-31",
            "fx.v1.Token.v Token field 13-13",
            "fx.v1.Token.at Token field 14-14",
            "fx.v1.Token.inner Token field 15-15",
            "fx.v1.Token.by_name Token field 16-16",
            "fx.v1.Token.Inner Token struct 17-20",
            "fx.v1.Token.Inner.Kind Inner enum 18-18",
            "fx.v1.Token.Inner.KIND_UNSET Kind variant 18-18",
            "fx.v1.Token.Inner.KIND_ONE Kind variant 18-18",
            "fx.v1.Token.Inner.kind Inner field 19-19",
            "fx.v1.Token.text Token field 22-22",
            "fx.v1.Token.count Token field 23-23",
            "fx.v1.Token.result Token field 25-27",
            "fx.v1.Token.Result Token struct 25-27",
            "fx.v1.Token.Result.url Result field 26-26",
            "fx.v1.Color - enum 33-37",
            "fx.v1.RED Color variant 35-35",
            "fx.v1.CRIMSON Color variant 36-36",
            "fx.v1.note - field 40-40",
            "fx.v1.Tokens - iface 43-49",
            "fx.v1.Tokens.Get Tokens method 45-45",
            "fx.v1.Tokens.Watch Tokens method 46-48",
        ]
    );
    assert_eq!(raw.package.as_deref(), Some("fx.v1"));
}

#[test]
fn a_signature_is_the_declaration_up_to_its_body_or_options_as_written() {
    let raw = extract(SAMPLE);
    let signature = |qualified: &str| symbol(&raw.symbols, qualified).signature.as_deref();

    assert_eq!(signature("fx.v1.Token"), Some("message Token"));
    assert_eq!(signature("fx.v1.Token.v"), Some("required int32 v = 1"));
    assert_eq!(
        signature("fx.v1.Token.at"),
        Some("optional .google.protobuf.Timestamp at = 2")
    );
    assert_eq!(
        signature("fx.v1.Token.by_name"),
        Some("map<string, Inner> by_name = 4")
    );
    assert_eq!(
        signature("fx.v1.Token.result"),
        Some("optional group Result = 7")
    );
    assert_eq!(signature("fx.v1.RED"), Some("RED = 0"));
    assert_eq!(signature("fx.v1.Tokens"), Some("service Tokens"));
    assert_eq!(
        signature("fx.v1.Tokens.Watch"),
        Some("rpc Watch(stream Token) returns (stream Token)")
    );
}

#[test]
fn an_rpc_is_an_entry_point_and_nothing_else_is() {
    let raw = extract(SAMPLE);
    let entries: Vec<&str> = raw
        .symbols
        .iter()
        .filter(|symbol| symbol.flags.is_entry())
        .map(|symbol| symbol.qualified_name.as_str())
        .collect();

    assert_eq!(entries, ["fx.v1.Tokens.Get", "fx.v1.Tokens.Watch"]);
}

#[test]
fn a_message_or_an_enum_is_exported_as_its_edition_and_its_visibility_keyword_say() {
    let exported = |source: &str| -> Vec<(String, bool)> {
        extract(source)
            .symbols
            .iter()
            .filter(|symbol| symbol.kind != SymbolKind::Field)
            .map(|symbol| (symbol.qualified_name.clone(), symbol.exported))
            .collect()
    };
    let body = "message A { message B {} export message C {} }\nlocal enum E { X = 0; }\nexport message D {}\n";

    assert_eq!(
        exported(&format!("syntax = \"proto3\";\n{body}")),
        [
            ("A", true),
            ("A.B", true),
            ("A.C", true),
            ("E", false),
            ("X", false),
            ("D", true)
        ]
        .map(|(name, exported)| (name.to_owned(), exported))
    );
    assert_eq!(
        exported(&format!("edition = \"2024\";\n{body}")),
        [
            ("A", true),
            ("A.B", false),
            ("A.C", true),
            ("E", false),
            ("X", false),
            ("D", true)
        ]
        .map(|(name, exported)| (name.to_owned(), exported))
    );
    assert_eq!(
        exported(&format!("edition = \"2026\";\n{body}")),
        [
            ("A", false),
            ("A.B", false),
            ("A.C", true),
            ("E", false),
            ("X", false),
            ("D", true)
        ]
        .map(|(name, exported)| (name.to_owned(), exported))
    );
}

#[test]
fn the_package_qualifies_the_definitions_written_before_it() {
    let raw = extract("message Early {}\npackage fx;\nmessage Late {}\n");
    let names: Vec<&str> = raw
        .symbols
        .iter()
        .map(|symbol| symbol.qualified_name.as_str())
        .collect();

    assert_eq!(names, ["fx.Early", "fx.Late"]);
}

#[test]
fn a_banner_in_the_leading_comments_marks_every_definition_generated() {
    let generated = |source: &str| {
        extract(source)
            .symbols
            .iter()
            .all(|symbol| symbol.flags.is_generated())
    };

    assert!(generated(
        "// Licensed.\n\n// This file was autogenerated by a tool. Do not edit it manually!\nmessage A {}\n"
    ));
    assert!(!generated("message A {}\n// autogenerated\n"));
}

#[test]
fn a_type_written_from_the_root_starts_a_field_and_a_brace_no_body_opened_ends_nothing() {
    let raw = extract(concat!(
        "syntax = \"proto3\";\n",
        "}\n",
        "message A { .fx.B b = 1; oneof o { .fx.B c = 2; } }\n",
        "extend .fx.B { .fx.B d = 3; }\n",
    ));
    let names: Vec<&str> = raw
        .symbols
        .iter()
        .map(|symbol| symbol.qualified_name.as_str())
        .collect();

    assert_eq!(names, ["A", "A.b", "A.c", "d"]);
}

#[test]
fn a_statement_the_reader_cannot_read_is_skipped_and_the_rest_extracted() {
    let raw = extract(concat!(
        "message { int32 lost = 1; }\n",
        "message A { int32 = 2; string kept = 3; }\n",
        "service S { rpc (A); rpc R(A) returns (A); }\n",
    ));
    let names: Vec<&str> = raw
        .symbols
        .iter()
        .map(|symbol| symbol.qualified_name.as_str())
        .collect();

    assert_eq!(names, ["A", "A.kept", "S", "S.R"]);
}

fn resolved(files: &[&str], importing: &str, source: &str) -> Extraction {
    let repository = MemoryRepository::of_paths(files.iter().copied().chain([importing]));
    let proto = Proto::new();
    proto
        .resolver(&repository)
        .resolve(proto.extract(source.as_bytes()), importing, &repository)
}

#[test]
fn an_import_names_the_file_whose_path_ends_with_it_and_of_several_the_nearest() {
    let extraction = resolved(
        &[
            "api/proto/common/c.proto",
            "web/proto/common/c.proto",
            "third_party/fx/b.proto",
            "fx/b.proto.bak",
            "xfx/b.proto",
        ],
        "api/proto/client/a.proto",
        concat!(
            "import \"common/c.proto\";\n",
            "import public \"fx/\" \"b.proto\";\n",
            "import \"google/protobuf/empty.proto\";\n",
        ),
    );
    let includes: Vec<&str> = extraction
        .includes
        .iter()
        .map(|include| include.target.as_str())
        .collect();
    let imports: Vec<(&str, u32)> = extraction
        .imports
        .iter()
        .map(|import| (import.module.as_str(), import.line))
        .collect();

    assert_eq!(
        includes,
        ["api/proto/common/c.proto", "third_party/fx/b.proto"]
    );
    assert_eq!(imports, [("google/protobuf/empty.proto", 3)]);
}

#[test]
fn an_import_two_files_end_with_equally_near_names_none() {
    let extraction = resolved(
        &["a/common/c.proto", "b/common/c.proto"],
        "x.proto",
        "import \"common/c.proto\";\n",
    );

    let imports: Vec<&str> = extraction
        .imports
        .iter()
        .map(|import| import.module.as_str())
        .collect();

    assert_eq!(extraction.includes, []);
    assert_eq!(imports, ["common/c.proto"]);
}
