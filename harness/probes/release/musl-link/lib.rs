#[unsafe(no_mangle)]
pub extern "C" fn probe(n: usize) -> usize {
    std::panic::catch_unwind(|| vec![1u8; n].len()).unwrap_or(0)
}
