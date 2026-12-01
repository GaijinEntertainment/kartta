//! Reduction of the ADR 3.33 series difference: a callers answer through an interface method declared twice.
//!
//! usage: [THREADS=N] probe <work-dir> <case> <named|whole>
//! case: dc (delete p/a.go, copy p/iface.go beside), c (copy only), dz (delete p/z.go, copy p/iface.go beside)
//! Prints the callers answer of p.thing.Do from the refreshed engine and from two fresh builds, and SAME or DIFFERS.

use std::fs;
use std::num::NonZeroUsize;
use std::path::Path;

use kartta::{BuildOptions, Engine, Limits};

fn options(stamps: bool) -> BuildOptions {
    let mut options = BuildOptions::default();
    options.stamps = stamps;
    // THREADS caps the build to the agent's thread budget; 4 when unset.
    options.threads = std::env::var("THREADS")
        .ok()
        .and_then(|threads| threads.parse().ok())
        .and_then(NonZeroUsize::new)
        .or(NonZeroUsize::new(4));
    options
}

fn build(root: &Path, stamps: bool) -> Engine {
    Engine::build(root, &options(stamps), kartta_languages::all(), None)
        .expect("build")
        .engine
}

fn answer(engine: &Engine, path: &str, qn: &str) -> String {
    let Some((_, graph)) = engine.graph_of(path) else {
        panic!("no graph holds {path}, so there is no callers answer to compare");
    };
    format!("{:#?}", graph.callers(qn, Limits::new(1)))
}

fn put(root: &Path, path: &str, text: &str) {
    let native = root.join(path);
    fs::create_dir_all(native.parent().unwrap()).unwrap();
    fs::write(native, text).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (work, case, mode) = (Path::new(&args[0]), args[1].as_str(), args[2].as_str());
    let root = work.join(format!("fx-{case}-{mode}"));
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    put(&root, "go.mod", "module example.com/m\n\ngo 1.22\n");
    put(&root, "p/a.go", "package p\n\nfunc A() {}\n");
    put(
        &root,
        "p/iface.go",
        "package p\n\ntype Doer interface {\n\tDo()\n}\n",
    );
    put(
        &root,
        "p/impl.go",
        "package p\n\ntype thing struct{}\n\nfunc (t *thing) Do() {}\n",
    );
    put(
        &root,
        "p/use.go",
        "package p\n\nfunc Use(d Doer) {\n\td.Do()\n}\n",
    );
    put(&root, "p/z.go", "package p\n\nfunc Z() {}\n");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let mut engine = build(&root, true);
    let before = answer(&engine, "p/impl.go", "p.thing.Do");
    let mut named: Vec<String> = Vec::new();
    let delete = match case {
        "dc" => Some("p/a.go"),
        "dz" => Some("p/z.go"),
        "c" => None,
        other => panic!("unknown case {other}"),
    };
    if let Some(gone) = delete {
        fs::remove_file(root.join(gone)).unwrap();
        named.push(gone.to_owned());
    }
    fs::copy(root.join("p/iface.go"), root.join("p/iface.k1.go")).unwrap();
    named.push("p/iface.k1.go".to_owned());
    named.push("p/iface.go".to_owned());
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let _ = match mode {
        "named" => engine.refresh_paths(named.iter().map(String::as_str), None),
        "whole" => engine.refresh(None),
        other => panic!("unknown mode {other}"),
    }
    .expect("refresh");
    let got = answer(&engine, "p/impl.go", "p.thing.Do");
    let fresh_a = build(&root, false);
    let fresh_b = build(&root, false);
    let want = answer(&fresh_a, "p/impl.go", "p.thing.Do");
    let want_b = answer(&fresh_b, "p/impl.go", "p.thing.Do");
    println!("=== before\n{before}\n=== refreshed\n{got}\n=== fresh\n{want}");
    println!(
        "RESULT case={case} mode={mode} refreshed_vs_fresh={} fresh_vs_fresh={}",
        if got == want { "SAME" } else { "DIFFERS" },
        if want == want_b { "SAME" } else { "DIFFERS" }
    );
}
