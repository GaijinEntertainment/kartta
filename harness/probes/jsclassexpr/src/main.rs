//! `rg --files ... | classexpr <root> [--list SHAPE]`: every class expression of the TS/JS files named on stdin (paths
//! relative to <root>), tallied by what holds it. A line per shape on stdout: count, shape; with `--list`, each site of
//! a shape whose text contains SHAPE as `path:line shape members=N calls=N`.

use std::collections::BTreeMap;
use std::io::BufRead;

use tree_sitter::{Node, Parser};

fn count(node: Node<'_>, kinds: &[&str]) -> usize {
    let mut total = usize::from(kinds.contains(&node.kind()));
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        total += count(child, kinds);
    }
    total
}

fn shape(class: Node<'_>, source: &[u8]) -> String {
    let named = if class.child_by_field_name("name").is_some() { "named" } else { "anon" };
    let mut at = class;
    let mut wrappers = String::new();
    while let Some(parent) = at.parent() {
        if matches!(
            parent.kind(),
            "parenthesized_expression" | "as_expression" | "satisfies_expression" | "non_null_expression"
        ) {
            wrappers.push('(');
            at = parent;
            continue;
        }
        let slot = |field| parent.child_by_field_name(field) == Some(at);
        let text = |node: Node<'_>| String::from_utf8_lossy(&source[node.byte_range()]).into_owned();
        let holder = match parent.kind() {
            "assignment_expression" if slot("right") => {
                let left = parent.child_by_field_name("left");
                let kind = left.map_or("?", |left| left.kind());
                let spelled = left.map(text).unwrap_or_default();
                let tail = if spelled == "module.exports" {
                    "module.exports"
                } else if spelled.starts_with("exports.") {
                    "exports.x"
                } else if spelled.contains(".prototype.") {
                    "x.prototype.y"
                } else if spelled.starts_with("this.") {
                    "this.x"
                } else {
                    kind
                };
                format!("assign:{tail}")
            }
            "pair" if slot("value") => {
                let key = parent.child_by_field_name("key");
                format!("pair:{}", key.map_or("?", |key| key.kind()))
            }
            kind => kind.to_owned(),
        };
        return format!("{holder} {named}{wrappers}");
    }
    format!("root {named}")
}

fn visit(node: Node<'_>, source: &[u8], path: &str, tally: &mut BTreeMap<String, usize>, list: Option<&str>) {
    if node.kind() == "class" && node.is_named() {
        let shape = shape(node, source);
        if let Some(wanted) = list
            && shape.contains(wanted)
        {
            let body = node.child_by_field_name("body");
            let members = body.map_or(0, |body| {
                count(body, &["method_definition", "field_definition", "public_field_definition"])
            });
            let calls = body.map_or(0, |body| count(body, &["call_expression", "new_expression"]));
            println!("{path}:{} {shape} members={members} calls={calls}", node.start_position().row + 1);
        }
        *tally.entry(shape).or_default() += 1;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        visit(child, source, path, tally, list);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = args.first().expect("usage: classexpr <root> [--list SHAPE]");
    let list = args.get(2).map(String::as_str);
    let mut tally = BTreeMap::new();
    let (mut typescript, mut tsx, mut javascript) = (Parser::new(), Parser::new(), Parser::new());
    typescript.set_language(&tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()).expect("grammar");
    tsx.set_language(&tree_sitter_typescript::LANGUAGE_TSX.into()).expect("grammar");
    javascript.set_language(&tree_sitter_javascript::LANGUAGE.into()).expect("grammar");
    let (mut files, mut failed) = (0_usize, 0_usize);
    for path in std::io::stdin().lock().lines() {
        let path = path.expect("utf-8 path");
        let Ok(source) = std::fs::read(format!("{root}/{path}")) else {
            continue;
        };
        let parser = match path.rsplit('.').next() {
            Some("ts" | "mts" | "cts") => &mut typescript,
            Some("tsx") => &mut tsx,
            _ => &mut javascript,
        };
        let Some(tree) = parser.parse(&source, None) else {
            failed += 1;
            continue;
        };
        files += 1;
        visit(tree.root_node(), &source, &path, &mut tally, list);
    }
    println!("files={files} failed={failed}");
    for (shape, count) in &tally {
        println!("{count:7} {shape}");
    }
}
