//! Usage: `wirelines <root> <build-params-json> <method> < params.jsonl`: one build, then one wire call per line of
//! params read from stdin, each answer on a line, so a call per file of a large tree costs one build.

use std::io::{self, BufRead, BufWriter, Write};

use kartta_ffi::Kartta;
use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, root, build, method] = &args[..] else {
        panic!("wirelines <root> <build-params> <method> < params.jsonl");
    };
    let kartta = Kartta::open(json!({ "root": root }).to_string().as_bytes()).expect("a root");
    let built: Value = serde_json::from_slice(&kartta.call("build", build.as_bytes())).expect("JSON");
    assert!(built.get("ok").is_some(), "{built}");
    let mut out = BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let params = line.expect("a line");
        out.write_all(&kartta.call(method, params.as_bytes())).expect("stdout");
        out.write_all(b"\n").expect("stdout");
    }
}
