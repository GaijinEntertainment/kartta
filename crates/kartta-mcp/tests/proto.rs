//! The graph tools over `.proto` files, their answers pinned in full.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and an integration test crate is built \
              without cfg(test), so the client's helpers fail the test by a failed expectation"
)]

#[expect(
    dead_code,
    reason = "the helpers serve every test crate, and this one calls some of them"
)]
mod common;

use serde_json::{Value, json};

use common::{Client, tree};

const P_PROTO: &str = "syntax = \"proto3\";\n\npackage fx;\n\nmessage ProtoToken { int32 v = 1; }\n\n\
                       service ProtoSvc { rpc Get(ProtoToken) returns (ProtoToken); }\n";

fn lines(lines: &[&str]) -> String {
    lines.join("\n")
}

fn answers(files: &[(&str, &str)], calls: &[(&str, Value)]) -> Vec<String> {
    let tree = tree(files);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());
    calls
        .iter()
        .map(|(tool, arguments)| client.answer(tool, arguments))
        .collect()
}

#[test]
fn a_message_is_found_by_its_qualified_name_and_outlined_with_its_service() {
    let answers = answers(
        &[("p.proto", P_PROTO)],
        &[
            ("find_symbols", json!({"query": "ProtoToken"})),
            ("file_outline", json!({"file": "p.proto"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<symbols of="ProtoToken" total="4">"#,
                concat!(
                    r#"<hit name="ProtoToken" qn="fx.ProtoToken" kind="struct" lang="proto" loc="p.proto:5" "#,
                    r#"sig="message ProtoToken"/>"#,
                ),
                concat!(
                    r#"<hit name="v" qn="fx.ProtoToken.v" owner="ProtoToken" kind="field" lang="proto" "#,
                    r#"loc="p.proto:5" sig="int32 v = 1"/>"#,
                ),
                concat!(
                    r#"<hit name="ProtoSvc" qn="fx.ProtoSvc" kind="interface" lang="proto" loc="p.proto:7" "#,
                    r#"sig="service ProtoSvc"/>"#,
                ),
                concat!(
                    r#"<hit name="Get" qn="fx.ProtoSvc.Get" owner="ProtoSvc" role="entry" kind="method" "#,
                    r#"lang="proto" loc="p.proto:7" sig="rpc Get(ProtoToken) returns (ProtoToken)"/>"#,
                ),
                "</symbols>",
            ]),
            lines(&[
                r#"<outline of="p.proto" total="4">"#,
                r#"<symbol name="ProtoToken" qn="fx.ProtoToken" kind="struct" lines="5" sig="message ProtoToken"/>"#,
                concat!(
                    r#"<symbol name="v" qn="fx.ProtoToken.v" owner="ProtoToken" kind="field" lines="5" "#,
                    r#"sig="int32 v = 1"/>"#,
                ),
                r#"<symbol name="ProtoSvc" qn="fx.ProtoSvc" kind="interface" lines="7" sig="service ProtoSvc"/>"#,
                concat!(
                    r#"<symbol name="Get" qn="fx.ProtoSvc.Get" owner="ProtoSvc" kind="method" lines="7" "#,
                    r#"sig="rpc Get(ProtoToken) returns (ProtoToken)"/>"#,
                ),
                "<note>the proto graph records no oneof - grep for one</note>",
                "</outline>",
            ]),
        ]
    );
}

#[test]
fn a_file_is_imported_by_the_file_whose_import_ends_with_its_path() {
    let answers = answers(
        &[
            (
                "api/fx/a.proto",
                "syntax = \"proto3\";\nimport \"fx/b.proto\";\n",
            ),
            ("proto/fx/b.proto", "syntax = \"proto3\";\nmessage B {}\n"),
        ],
        &[("find_importers", json!({"file": "proto/fx/b.proto"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<importers of="proto/fx/b.proto" total="1">"#,
            "<note>the proto graph counts the files whose import statement names this file</note>",
            r#"<file path="api/fx/a.proto"/>"#,
            "</importers>",
        ])]
    );
}

#[test]
fn a_message_s_uses_are_the_rpc_that_takes_it_and_returns_it() {
    let answers = answers(
        &[("p.proto", P_PROTO)],
        &[("find_references", json!({"name": "ProtoToken"}))],
    );

    assert_eq!(
        answers,
        [lines(&[
            r#"<references of="ProtoToken" total="1">"#,
            concat!(
                r#"<match lang="proto" of="ProtoToken" qn="fx.ProtoToken" loc="p.proto:5" kind="struct" total="1" "#,
                r#"files="1" types="1">"#,
            ),
            r#"<file path="p.proto" total="1">"#,
            r#"<ref name="Get" qn="fx.ProtoSvc.Get" lines="7" role="entry" site="type" at="7"/>"#,
            "</file>",
            "</match>",
            "</references>",
        ])]
    );
}

const TYPES_PROTO: &str = "syntax = \"proto3\";\npackage fx.types;\n\
                           message Token {\n  message Part { int32 n = 1; }\n  repeated Part parts = 1;\n}\n\
                           enum Kind { KIND_UNSET = 0; }\n";

const API_PROTO: &str = "syntax = \"proto3\";\npackage fx.api;\nimport \"fx/types.proto\";\n\
                         message Request {\n  types.Token token = 1;\n  fx.types.Token.Part part = 2;\n\
                         fx.types.Kind kind = 3;\n}\n";

#[test]
fn a_type_of_an_imported_file_is_used_where_another_file_names_it_however_qualified() {
    let answers = answers(
        &[
            ("proto/fx/types.proto", TYPES_PROTO),
            ("proto/fx/api.proto", API_PROTO),
        ],
        &[
            ("find_references", json!({"name": "fx.types.Token"})),
            ("find_references", json!({"name": "fx.types.Token.Part"})),
            ("find_references", json!({"name": "fx.types.Kind"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<references of="fx.types.Token" total="1">"#,
                concat!(
                    r#"<match lang="proto" of="Token" qn="fx.types.Token" loc="proto/fx/types.proto:3-6" "#,
                    r#"kind="struct" total="1" files="1" types="1">"#,
                ),
                r#"<file path="proto/fx/api.proto" total="1">"#,
                r#"<ref name="token" qn="fx.api.Request.token" lines="5" role="consumer" site="type" at="5"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="fx.types.Token.Part" total="1">"#,
                concat!(
                    r#"<match lang="proto" of="Part" qn="fx.types.Token.Part" loc="proto/fx/types.proto:4" "#,
                    r#"kind="struct" total="2" files="2" types="2">"#,
                ),
                r#"<file path="proto/fx/api.proto" total="1">"#,
                r#"<ref name="part" qn="fx.api.Request.part" lines="6" role="consumer" site="type" at="6"/>"#,
                "</file>",
                r#"<file path="proto/fx/types.proto" total="1">"#,
                r#"<ref name="parts" qn="fx.types.Token.parts" lines="5" role="consumer" site="type" at="5"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
            lines(&[
                r#"<references of="fx.types.Kind" total="1">"#,
                concat!(
                    r#"<match lang="proto" of="Kind" qn="fx.types.Kind" loc="proto/fx/types.proto:7" kind="enum" "#,
                    r#"total="1" files="1" types="1">"#,
                ),
                r#"<file path="proto/fx/api.proto" total="1">"#,
                r#"<ref name="kind" qn="fx.api.Request.kind" lines="7" role="consumer" site="type" at="7"/>"#,
                "</file>",
                "</match>",
                "</references>",
            ]),
        ]
    );
}
