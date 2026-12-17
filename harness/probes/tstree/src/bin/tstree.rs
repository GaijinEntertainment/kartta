//! `tstree <language> <file> [word,...]`: prints a file's tree under the tree-sitter grammar of a kartta language, one
//! node per line with its field name, kind and position, and the text of each leaf. Each word of the comma-separated
//! list is blanked to spaces before the parse, as an extraction blanks a macro it reads as noise.

use std::process::ExitCode;

use tree_sitter::{Node, Parser};

fn print(node: Node<'_>, field: Option<&str>, depth: usize, source: &[u8]) {
    let mut line = format!("{:indent$}", "", indent = depth * 2);
    if let Some(field) = field {
        line.push_str(field);
        line.push_str(": ");
    }
    if node.is_missing() {
        line.push_str("MISSING ");
    }
    line.push_str(node.kind());
    let start = node.start_position();
    let end = node.end_position();
    line.push_str(&format!(
        " [{}:{}-{}:{}]",
        start.row + 1,
        start.column,
        end.row + 1,
        end.column
    ));
    if node.child_count() == 0 {
        line.push_str(&format!(" {:?}", String::from_utf8_lossy(&source[node.byte_range()])));
    }
    println!("{line}");
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            print(cursor.node(), cursor.field_name(), depth + 1, source);
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn blank_words(source: &mut [u8], words: &[&str]) {
    let word_byte = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut at = 0;
    while at < source.len() {
        let len = source[at..].iter().take_while(|byte| word_byte(**byte)).count();
        if len == 0 {
            at += 1;
            continue;
        }
        if words.iter().any(|word| word.as_bytes() == &source[at..at + len]) {
            source[at..at + len].fill(b' ');
        }
        at += len;
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (language, path, words) = match args.as_slice() {
        [language, path] => (language, path, None),
        [language, path, words] => (language, path, Some(words)),
        _ => {
            eprintln!("usage: tstree <language> <file> [word,word...]");
            return ExitCode::from(2);
        }
    };
    let grammar = match grammars::grammar(language) {
        Ok(grammar) => grammar,
        Err(error) => {
            eprintln!("tstree: {error}");
            return ExitCode::from(2);
        }
    };
    let mut source = match std::fs::read(path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("tstree: {path}: {error}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(words) = words {
        blank_words(&mut source, &words.split(',').collect::<Vec<_>>());
    }
    let mut parser = Parser::new();
    parser
        .set_language(&grammar)
        .expect("a grammar of the table loads, as its test checks");
    let tree = parser
        .parse(&source, None)
        .expect("a parse with no timeout and no cancellation returns a tree");
    print(tree.root_node(), None, 0, &source);
    ExitCode::SUCCESS
}
