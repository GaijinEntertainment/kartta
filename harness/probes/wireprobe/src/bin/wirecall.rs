//! Usage: `wirecall <root> <build-params-json> <method> <params-json>...`, one wire call per params after a build, each
//! answer on a line.

use kartta_ffi::Kartta;
use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, root, build, method, requests @ ..] = &args[..] else {
        panic!("wirecall <root> <build-params> <method> <params>...");
    };
    let kartta = Kartta::open(json!({ "root": root }).to_string().as_bytes()).expect("a root");
    let built: Value = serde_json::from_slice(&kartta.call("build", build.as_bytes())).expect("JSON");
    assert!(built.get("ok").is_some(), "{built}");
    for params in requests {
        println!("{}", String::from_utf8_lossy(&kartta.call(method, params.as_bytes())));
    }
}
