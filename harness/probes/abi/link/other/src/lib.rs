//! A second Rust static library in the same process.
#[unsafe(no_mangle)]
pub extern "C" fn other_answer() -> u32 { format!("{}", 41 + 1).parse().unwrap_or(0) }
