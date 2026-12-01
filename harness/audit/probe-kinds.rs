// Paste into crates/kartta-mcp/tests/graph.rs and run
// `cargo test -p kartta-mcp --test graph probe_724 -- --nocapture`: find_implementations of an enum, a Go defined type
// that a struct embeds, and functions and variables in each language, as the MCP answers them.
#[test]
fn probe_724_other_languages() {
    let answers = answers_over(
        &[
            ("go.mod", "module example.com/m\n\ngo 1.22\n"),
            ("g/g.go", "package g\n\ntype Celsius float64\n\ntype Holder struct{ Celsius }\n\nfunc Free() {}\n"),
            ("Cargo.toml", "[package]\nname = \"r\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
            ("src/lib.rs", "pub enum RsEnum { A }\npub fn rs_free() {}\n"),
            ("t.ts", "export enum TsEnum { A }\nexport const enum TsConst { B }\n"),
            ("p.php", "<?php\nenum PhpEnum { case A; }\n"),
            ("q.nut", "enum QEnum { A }\n"),
            ("f.cpp", "void cfree() {}\nint cvar;\n"),
        ],
        &[
            ("find_implementations", json!({"name": "Celsius"})),
            ("find_implementations", json!({"name": "Free"})),
            ("find_implementations", json!({"name": "RsEnum"})),
            ("find_implementations", json!({"name": "rs_free"})),
            ("find_implementations", json!({"name": "TsEnum"})),
            ("find_implementations", json!({"name": "TsConst"})),
            ("find_implementations", json!({"name": "PhpEnum"})),
            ("find_implementations", json!({"name": "QEnum"})),
            ("find_implementations", json!({"name": "cfree"})),
            ("find_implementations", json!({"name": "cvar"})),
            ("find_symbols", json!({"query": "Celsius"})),
            ("find_symbols", json!({"query": "QEnum"})),
        ],
    );
    for answer in answers {
        println!("PROBE {answer}");
    }
}
