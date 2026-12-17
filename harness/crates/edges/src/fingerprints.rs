//! Prints the fingerprint of every language kartta ships, one per line, in the order `kartta_languages::all` gives
//! them, then `kartta_lang::FINGERPRINT` as `kartta-lang`, so two revisions' fingerprints diff line by line. A cache
//! keys an extraction by its language's fingerprint and by `kartta-lang`'s, so a language whose row moves reads none it
//! cached before, and a move of the last row moves every language. Each fingerprint digests the versions the nearest
//! `Cargo.lock` above the build's `OUT_DIR` resolves, else the nearest above the crate: the revision's, while no lock
//! sits above the harness cache.
//!
//! usage: fingerprints
//! stdout: name \t length \t printable \t hex
//! length is in bytes; printable is the fingerprint's leading run of printable ASCII, as a crate's name, version and
//! source digest; hex is every byte.

use std::fmt::Write as _;

fn main() {
    if std::env::args().nth(1).is_some() {
        println!("usage: fingerprints");
        return;
    }
    let languages = kartta_languages::all();
    let rows = languages
        .iter()
        .map(|language| (language.name(), language.fingerprint()))
        .chain([("kartta-lang", kartta_lang::FINGERPRINT)]);
    for (name, fingerprint) in rows {
        let printable = fingerprint
            .iter()
            .position(|byte| !(b' '..=b'~').contains(byte))
            .unwrap_or(fingerprint.len());
        let hex = fingerprint.iter().fold(String::new(), |mut hex, byte| {
            write!(hex, "{byte:02x}").expect("a String");
            hex
        });
        println!(
            "{name}\t{}\t{}\t{hex}",
            fingerprint.len(),
            String::from_utf8_lossy(&fingerprint[..printable])
        );
    }
}
