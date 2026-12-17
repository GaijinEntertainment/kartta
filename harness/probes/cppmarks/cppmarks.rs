//! Probe: the node that marks each C or C++ file as C++ rather than C, the first the walk of the extraction meets
//! among those only C++ writes. It builds as an example of `kartta-lang-cpp` in a scratch worktree with `marks.sub`
//! and `example.sub` applied: `cargo build --release --locked -p kartta-lang-cpp --example cppmarks`.
//!
//! usage: cppmarks <file>...
//!        cppmarks < <file list>
//!
//! One row per file, the files named, or read from stdin one path a line when none is named:
//!
//! `file \t kind \t line:column \t has_error`
//!
//! - kind, line:column and `has_error`: the node's kind, where it starts, lines and byte columns from 1, and whether it
//!   holds an error node, as `marks.sub` writes them while the extraction runs.
//! - A file whose row is its path alone reads as C.
//!
//! The walk reads the tree of the repaired copy, `cpprepair` shows which. A file the extraction reads as
//! Objective-C is marked in the walk of its C++ copy.

use std::io::{self, BufRead, Write};

use kartta_lang::Language;
use kartta_lang_cpp::Cpp;

fn main() -> io::Result<()> {
    let named: Vec<String> = std::env::args().skip(1).collect();
    if named.is_empty() {
        for file in io::stdin().lock().lines() {
            mark(&file?)?;
        }
        return Ok(());
    }
    named.iter().try_for_each(|file| mark(file))
}

// constraint: `marks.sub` writes the rest of the row through the same stdout buffer while the extraction runs
fn mark(file: &str) -> io::Result<()> {
    let source =
        std::fs::read(file).map_err(|error| io::Error::other(format!("{file}: {error}")))?;
    write!(io::stdout(), "{file}")?;
    Cpp::new().extract(&source);
    writeln!(io::stdout())
}
