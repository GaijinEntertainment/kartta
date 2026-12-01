//! `phptree <file>`: prints tree-sitter-php 0.25.1's tree of a file, one node per line, with field names, kinds,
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

fn main() {
    let path = std::env::args().nth(1).expect("usage: phptree <file>");
    let source = std::fs::read(path).expect("readable file");
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_php::LANGUAGE_PHP.into()).expect("grammar loads");
    let tree = parser.parse(&source, None).expect("parse");
    print(tree.root_node(), None, 0, &source);
}
