//! `refreshprobe <root> <path>...`: builds with stamps, refreshes the paths as given, and prints what the refresh
//! walked and extracted. Place at `crates/kartta-languages/examples/refreshprobe.rs` of a scratch worktree and build
//! with `cargo build --locked --release -p kartta-languages --example refreshprobe`.

use kartta::{BuildOptions, Engine};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut options = BuildOptions::default();
    options.stamps = true;
    let mut engine = Engine::build(&args[0], &options, kartta_languages::all(), None)
        .expect("build")
        .engine;
    for path in &args[1..] {
        match engine.refresh_paths([path.as_str()], None) {
            Ok(refresh) => println!(
                "{path:?}: walked={:?} extracted={}",
                refresh.index.walked, refresh.extracted
            ),
            Err(error) => println!("{path:?}: error {error}"),
        }
    }
}
