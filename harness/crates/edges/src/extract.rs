//! Prints the raw extraction of each file named, as the language that claims the file extracts it, in the
//! extraction's pretty `Debug` form: a snippet's symbols, calls, local calls and uses, without a build.
//!
//! usage: extract <file>...

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    assert!(!files.is_empty(), "usage: extract <file>...");
    let languages = kartta_languages::all();
    for file in &files {
        let Some(language) = languages.iter().find(|language| language.claims(file)) else {
            println!("{file}: no language claims it");
            continue;
        };
        let bytes = std::fs::read(file).unwrap_or_else(|error| panic!("{file}: {error}"));
        println!("{file} ({}):\n{:#?}", language.name(), language.extract(&bytes));
    }
}
