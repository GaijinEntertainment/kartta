//! Times each language's extraction of one file of `n` comment lines, in that language's comment syntax.
//!
//! usage: langcomments <n> [language[,language...]=all]
//! stdout: `<language> <n> <total ms>`, one line per language, printed as each ends. A language with no comment syntax
//! in the table prints `skip`.

use std::time::Instant;

use kartta_lang::Language;

fn file_and_comment(language: &str) -> Option<(&'static str, &'static str)> {
    Some(match language {
        "typescript" => ("a.ts", "// c\n"),
        "tsx" => ("a.tsx", "// c\n"),
        "javascript" => ("a.js", "// c\n"),
        "rust" => ("a.rs", "// c\n"),
        "go" => ("a.go", "// c\n"),
        "cpp" => ("a.cpp", "// c\n"),
        "python" => ("a.py", "# c\n"),
        "ruby" => ("a.rb", "# c\n"),
        "php" => ("a.php", "// c\n"),
        "lua" => ("a.lua", "-- c\n"),
        "bash" => ("a.sh", "# c\n"),
        "quirrel" => ("a.nut", "// c\n"),
        "daslang" => ("a.das", "// c\n"),
        "blk" => ("a.blk", "// c\n"),
        "dshl" => ("a.dshl", "// c\n"),
        "puppet" => ("a.pp", "# c\n"),
        _ => return None,
    })
}

fn main() {
    let usage = "usage: langcomments <n> [language[,language...]=all]";
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().expect(usage).parse().expect("a count");
    let languages = match args.next().filter(|names| names != "all") {
        Some(names) => kartta_languages::select(names.split(',')).expect("known languages"),
        None => kartta_languages::all(),
    };
    for language in &languages {
        let language: &dyn Language = language.as_ref();
        let name = language.name();
        let Some((file, comment)) = file_and_comment(name) else {
            println!("{name} {n} skip");
            continue;
        };
        assert!(language.claims(file), "{name} does not claim {file}");
        let mut source = comment.repeat(n).into_bytes();
        if name == "php" {
            source.splice(0..0, b"<?php\n".iter().copied());
        }
        let started = Instant::now();
        let raw = language.extract(&source);
        let ms = started.elapsed().as_secs_f64() * 1e3;
        println!("{name} {n} {ms:.1} symbols={}", raw.symbols.len());
    }
}
