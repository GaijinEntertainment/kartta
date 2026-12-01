//! Times one file's parse and whole extraction, each `rounds` times, and prints the tree's counts once.
//!
//! usage: onefile <file> <flavor: js|ts|tsx> [rounds=1] [--no-extract]
//! stdout: one line: bytes, tree nodes by cursor, the deepest depth by cursor, the widest node's named children and
//! kind, then best parse ms and best extract ms (extract includes its own parse).

use std::time::Instant;

use kartta_lang::Language;
use tree_sitter::{Node, Parser};

fn census(root: Node<'_>) -> (u64, u64, usize, String, u64) {
    let (mut nodes, mut errors, mut depth, mut deepest) = (0u64, 0u64, 0u64, 0u64);
    let (mut widest, mut widest_kind) = (0usize, String::new());
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        nodes += 1;
        errors += u64::from(node.is_error());
        deepest = deepest.max(depth);
        let width = node.named_child_count();
        if width > widest {
            widest = width;
            widest_kind = node.kind().to_owned();
        }
        if cursor.goto_first_child() {
            depth += 1;
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return (nodes, deepest, widest, widest_kind, errors);
            }
            depth -= 1;
        }
    }
}

fn main() {
    let usage = "usage: onefile <file> <js|ts|tsx> [rounds=1] [--no-extract]";
    let args: Vec<String> = std::env::args().skip(1).collect();
    let file = args.first().expect(usage);
    let flavor = args.get(1).expect(usage).as_str();
    let rounds: usize = args.get(2).map_or(1, |rounds| rounds.parse().expect("rounds"));
    let extract = !args.iter().any(|arg| arg == "--no-extract");
    let source = std::fs::read(file).expect("read");
    let (grammar, name): (tree_sitter::Language, _) = match flavor {
        "js" => (tree_sitter_javascript::LANGUAGE.into(), "javascript"),
        "ts" => (tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), "typescript"),
        "tsx" => (tree_sitter_typescript::LANGUAGE_TSX.into(), "tsx"),
        _ => panic!("{usage}"),
    };
    let languages = kartta_languages::select([name]).expect("language");
    let language: &dyn Language = languages[0].as_ref();

    let mut parser = Parser::new();
    parser.set_language(&grammar).expect("grammar");
    let (mut parse_ms, mut extract_ms, mut walk_ms, mut tree) = (f64::MAX, f64::MAX, f64::MAX, None);
    for _ in 0..rounds {
        let started = Instant::now();
        tree = parser.parse(&source, None);
        parse_ms = parse_ms.min(started.elapsed().as_secs_f64() * 1e3);
    }
    let tree = tree.expect("parse");
    if let Some(dot) = args.iter().find_map(|arg| arg.strip_prefix("--dot=")) {
        tree.print_dot_graph(&std::fs::File::create(dot).expect("dot file"));
    }
    let (nodes, deepest, widest, widest_kind, errors) = census(tree.root_node());
    let mut symbols = 0;
    if extract {
        for _ in 0..rounds {
            let started = Instant::now();
            parser.parse(&source, None);
            let parsed = started.elapsed().as_secs_f64() * 1e3;
            let started = Instant::now();
            let raw = language.extract(&source);
            let extracted = started.elapsed().as_secs_f64() * 1e3;
            extract_ms = extract_ms.min(extracted);
            walk_ms = walk_ms.min(extracted - parsed);
            symbols = raw.symbols.len();
        }
    } else {
        (extract_ms, walk_ms) = (-1.0, -1.0);
    }
    println!(
        "bytes={} nodes={nodes} deepest={deepest} errors={errors} widest={widest}:{widest_kind} symbols={symbols} \
         parse_ms={parse_ms:.1} extract_ms={extract_ms:.1} walk_ms={walk_ms:.1}",
        source.len(),
    );
}
