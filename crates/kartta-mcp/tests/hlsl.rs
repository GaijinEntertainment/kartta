//! The graph tools over an HLSL file, their answers pinned in full.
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

use common::{Client, read_from, tree};

const S_HLSL: &str = "float hlslTwice(float x) { return x * 2.0; }\n";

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
fn a_function_is_found_on_its_line_and_outlined() {
    let answers = answers(
        &[("s.hlsl", S_HLSL)],
        &[
            ("find_symbols", json!({"query": "hlslTwice"})),
            ("file_outline", json!({"file": "s.hlsl"})),
        ],
    );

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<symbols of="hlslTwice" total="1">"#,
                concat!(
                    r#"<hit name="hlslTwice" kind="function" lang="dshl" loc="s.hlsl:1" "#,
                    r#"sig="float hlslTwice(float x)"/>"#,
                ),
                "</symbols>",
            ]),
            lines(&[
                r#"<outline of="s.hlsl" total="1">"#,
                r#"<symbol name="hlslTwice" kind="function" lines="1" sig="float hlslTwice(float x)"/>"#,
                concat!(
                    "<note>the dshl graph records no #define without parameters, enumerator or namespace - ",
                    "grep for one</note>",
                ),
                "</outline>",
            ]),
        ]
    );
}

#[test]
fn a_file_of_another_language_whose_include_names_the_file_is_listed_among_its_importers() {
    let answers = answers(
        &[
            ("a.hlsli", "float twice(float x) { return x * 2; }\n"),
            (
                "c.hlsl",
                "#include \"a.hlsli\"\nfloat use(float y) { return twice(y); }\n",
            ),
            ("b.cpp", "#include \"a.hlsli\"\nint main() { return 0; }\n"),
            ("d.h", "#define SIZE 4\n"),
            ("e.cpp", "#include \"d.h\"\nint k = SIZE;\n"),
            (
                "s.dshl",
                concat!(
                    "shader s {\n  hlsl(ps) {\n    #include \"d.h\"\n",
                    "    float4 main_ps() : SV_Target { return SIZE; }\n  }\n}\n",
                ),
            ),
        ],
        &[
            ("find_importers", json!({"file": "a.hlsli"})),
            ("find_importers", json!({"file": "d.h"})),
        ],
    );
    let cpp = "the cpp graph counts the files whose #include names this file, and none through a #include of a macro";
    let dshl = "the dshl graph counts the files whose include, or #include inside an hlsl block, names this file";

    assert_eq!(
        answers,
        [
            lines(&[
                r#"<importers of="a.hlsli" total="2">"#,
                &format!(r#"<note>{dshl}; {cpp}, listed with lang="cpp"</note>"#),
                r#"<file path="b.cpp" lang="cpp"/>"#,
                r#"<file path="c.hlsl"/>"#,
                "</importers>",
            ]),
            lines(&[
                r#"<importers of="d.h" total="2">"#,
                &format!(r#"<note>{cpp}; {dshl}, listed with lang="dshl"</note>"#),
                r#"<file path="s.dshl" lang="dshl"/>"#,
                r#"<file path="e.cpp"/>"#,
                "</importers>",
            ]),
        ]
    );
}

/// A struct with a field nothing reads and fields each read in a form of its own, and a shader that reads its value.
const FIELDS: &[(&str, &str)] = &[
    (
        "ray.hlsli",
        concat!(
            "struct Ray\n{\n  float3 origin;\n  float unread;\n  float bare;\n  float defined;\n  float initial;\n",
            "  float here;\n  float away;\n  float chained;\n  float defaulted;\n  float aliased;\n",
            "  float get() { return bare; }\n};\n",
            "Ray gRay;\n",
            "#define DEFINED(r) ((r).defined)\n",
            "static const float gInitial = gRay.initial;\n",
            "float untypedHere() { return gRay.here; }\n",
        ),
    ),
    (
        "lib.hlsli",
        concat!(
            "#include \"ray.hlsli\"\n",
            "float3 viaField(Ray r) { return r.origin; }\n",
            "float untypedAway() { return gRay.away; }\n",
            "float viaDefine(Ray r) { return DEFINED(r); }\n",
            "#define RAY Ray\nstruct Wrap { RAY item; };\n",
            "float viaChain(Wrap w) { return w.item.chained; }\n",
            "float viaDefault(float arg = gRay.defaulted) { return arg; }\n",
            "typedef Ray Alias;\nfloat viaAlias(Alias a) { return a.aliased; }\n",
        ),
    ),
    (
        "lit.dshl",
        "shader lit {\n  int mode = 1;\n  if (mode == 1) { dont_render; }\n}\n",
    ),
];

#[test]
fn a_field_lists_its_reads_and_its_note_names_what_the_shader_graph_leaves_out() {
    let note = concat!(
        "the dshl graph records only some uses of a field: one by the bare name, as in a method of its struct or in a ",
        "shader, binds nothing, and ambiguous counts only some of the others it misses; grep finds the rest",
    );
    let read = |field: &str, line: u32, (file, reader, at): (&str, &str, u32)| {
        lines(&[
            &format!(r#"<references of="Ray::{field}" total="1">"#),
            &format!(
                "<match lang=\"dshl\" of=\"{field}\" qn=\"Ray::{field}\" loc=\"ray.hlsli:{line}\" kind=\"field\" \
                 total=\"1\" files=\"1\" reads=\"1\">"
            ),
            &format!("<note>{note}</note>"),
            &format!(r#"<file path="{file}" total="1">"#),
            &format!(
                r#"<ref name="{reader}" lines="{at}" role="consumer" site="read" at="{at}"/>"#
            ),
            "</file>",
            "</match>",
            "</references>",
        ])
    };
    let caveat = concat!(
        "no recorded site - resolved calls can omit dynamic or unresolved ones, and uses other than calls are ",
        "recorded only where the graph records them, so this does not show that nothing uses the symbol; ",
    );
    let without_a_site = |qualified: &str, name: &str, loc: &str| {
        lines(&[
            &format!(r#"<references of="{qualified}" total="1">"#),
            &format!(
                "<match lang=\"dshl\" of=\"{name}\" qn=\"{qualified}\" loc=\"{loc}\" kind=\"field\" \
                 total=\"0\">{caveat}{note}</match>"
            ),
            "</references>",
        ])
    };
    let asked = [
        "Ray::origin",
        "Ray::here",
        "Ray::unread",
        "Ray::bare",
        "Ray::defined",
        "Ray::initial",
        "Ray::chained",
        "Ray::defaulted",
        "Ray::aliased",
        "lit.mode",
        "Ray::away",
    ]
    .map(|name| ("find_references", json!({"name": name})));

    assert_eq!(
        answers(FIELDS, &asked),
        [
            read("origin", 3, ("lib.hlsli", "viaField", 2)),
            read("here", 8, ("ray.hlsli", "untypedHere", 18)),
            without_a_site("Ray::unread", "unread", "ray.hlsli:4"),
            without_a_site("Ray::bare", "bare", "ray.hlsli:5"),
            without_a_site("Ray::defined", "defined", "ray.hlsli:6"),
            without_a_site("Ray::initial", "initial", "ray.hlsli:7"),
            without_a_site("Ray::chained", "chained", "ray.hlsli:10"),
            without_a_site("Ray::defaulted", "defaulted", "ray.hlsli:11"),
            without_a_site("Ray::aliased", "aliased", "ray.hlsli:12"),
            without_a_site("lit.mode", "mode", "lit.dshl:2"),
            lines(&[
                r#"<references of="Ray::away" total="1">"#,
                concat!(
                    r#"<match lang="dshl" of="away" qn="Ray::away" loc="ray.hlsli:9" kind="field" total="0" "#,
                    r#"ambiguous="1">"#,
                ),
                &format!("{caveat}{note}"),
                r#"<ambiguous name="untypedAway" loc="lib.hlsli:3" at="3" site="read"/>"#,
                "</match>",
                "</references>",
            ]),
        ]
    );
}

#[test]
fn the_compact_set_lists_a_field_s_reads_and_says_that_the_graph_misses_some() {
    let tree = tree(FIELDS);
    let mut client = Client::serving(Some("compact"), &[tree.path()]);
    let gap = "the dshl graph records only some uses of a field, so grep finds the rest";

    let [ray, answers @ ..] = [
        "ray.hlsli",
        "Ray.origin",
        "Ray.away",
        "Ray.bare",
        "lit.mode",
    ]
    .map(|of| {
        let answer = client.call("find_usages", &json!({"of": of}));
        read_from(&answer.text, tree.path()).to_owned()
    });

    assert!(ray.lines().any(|line| line == gap), "{ray}");

    assert_eq!(
        answers,
        [
            lines(&[
                "== Ray::origin (dshl field) ray.hlsli:3: 1 read in 1 file",
                "lib.hlsli",
                "  2: float3 viaField(Ray r) { return r.origin; }  [read in viaField]",
                gap,
            ]),
            lines(&[
                "== Ray::away (dshl field) ray.hlsli:9: no bound use",
                gap,
                concat!(
                    "1 call or use of the name bound no definition, since several may be meant; ",
                    "nearest the definition first:",
                ),
                "  lib.hlsli:3: float untypedAway() { return gRay.away; }  [read in untypedAway]",
            ]),
            lines(&["== Ray::bare (dshl field) ray.hlsli:5: no bound use", gap,]),
            lines(&["== lit.mode (dshl field) lit.dshl:2: no bound use", gap,]),
        ]
    );
}

#[test]
fn a_passed_over_shader_field_says_beside_its_count_that_the_graph_misses_some_of_its_uses() {
    let files = &[FIELDS[2], ("mode.hlsl", "float mode() { return 1; }\n")];
    let tree = tree(files);
    let mut client = Client::serving(Some("compact"), &[tree.path()]);

    let compact = client.call("find_usages", &json!({"of": "mode"}));
    let explicit = answers(files, &[("find_references", json!({"name": "mode"}))]);

    let first = read_from(&compact.text, tree.path()).lines().next();
    assert_eq!(
        first,
        Some(
            "mode names 2 definitions; 1 answered below; pin another as Name@path:line - lit.mode (field, 0 sites, \
             some uses unrecorded) lit.dshl:2"
        )
    );
    let candidate = concat!(
        r#"<candidate name="mode" qn="lit.mode" kind="field" loc="lit.dshl:2" sites="0" "#,
        r#"unrecorded="some uses"/>"#,
    );
    assert!(
        explicit[0].lines().any(|line| line == candidate),
        "{}",
        explicit[0]
    );
}
