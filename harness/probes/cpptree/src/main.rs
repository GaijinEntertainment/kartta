//! `cpptree <file>`: prints tree-sitter-cpp 0.23.4's tree of a file, one node per line, with field names, kinds,
//! positions and the text of each leaf.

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
    line.push_str(&format!(" [{}:{}-{}:{}]", start.row + 1, start.column, end.row + 1, end.column));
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

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: cpptree <file> [word,word...]");
    let mut source = std::fs::read(path).expect("readable file");
    if let Some(words) = args.next() {
        blank_words(&mut source, &words.split(',').collect::<Vec<_>>());
    }
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_cpp::LANGUAGE.into()).expect("grammar loads");
    let tree = parser.parse(&source, None).expect("parse");
    print(tree.root_node(), None, 0, &source);
}
