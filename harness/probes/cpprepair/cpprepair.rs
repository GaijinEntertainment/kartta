//! Probe: the copy of a C or C++ file that each repair pass of the extraction makes, and the parse errors each pass
//! leaves. It builds as an example of `kartta-lang-cpp` in a scratch worktree with `passes.sub` and `example.sub`
//! applied: `cargo build --release --locked -p kartta-lang-cpp --example cpprepair`.
//!
//! usage: cpprepair [--copy] <file>...
//!
//! Per file, a line per pass, each new tree's error nodes below its pass line in source order:
//!
//! file \t pass \t made \t errors
//! \t ERROR|MISSING <kind> \t line:column-line:column
//!
//! - pass: `written`, the file parsed as it is; `for_parse`, the copy `repair::for_parse` makes of the file;
//!   `after_recovery`, the copy `repair::after_recovery` makes of the `for_parse` copy, or of the file where that pass
//!   made none, from its tree. The extraction walks the tree of the last copy made, or of the file.
//! - made: `copy` where the pass made a copy, which is then parsed; `none` where it made none, so the tree before it
//!   goes on and no error node is listed again; `-` for `written`.
//! - errors: how many error nodes the tree that goes on holds: an ERROR node, or a MISSING node with the kind the
//!   parser put in, each listed with its span from its first byte to the byte after it, lines and byte columns from 1.
//!
//! With --copy, each copy follows its pass line whole, after `--- copy <length in bytes>` and before `--- end`, with a
//! line break added where the copy ends without one. A file the extraction reads as Objective-C is one line,
//! `file \t objc`: it takes the Objective-C passes, which this probe does not follow.

use std::io::{self, BufWriter, Write};

use kartta_lang::tree::{parse, preorder};
use tree_sitter::{Node, Point, Tree};

fn main() -> io::Result<()> {
    let mut files: Vec<String> = std::env::args().skip(1).collect();
    let copies = files.first().is_some_and(|first| first == "--copy");
    if copies {
        files.remove(0);
    }
    if files.is_empty() {
        return Err(io::Error::other("usage: cpprepair [--copy] <file>..."));
    }
    let mut out = BufWriter::new(io::stdout().lock());
    for file in &files {
        let source =
            std::fs::read(file).map_err(|error| io::Error::other(format!("{file}: {error}")))?;
        write_passes(&mut out, file, &source, copies)?;
    }
    out.flush()
}

fn write_passes(out: &mut impl Write, file: &str, source: &[u8], copies: bool) -> io::Result<()> {
    let Some([for_parse, after_recovery]) = kartta_lang_cpp::probe_repair_copies(source) else {
        return writeln!(out, "{file}\tobjc");
    };
    let mut tree = tree_of(source)?;
    let mut errors = write_tree(out, &format!("{file}\twritten\t-"), &tree)?;
    for (pass, copy) in [("for_parse", for_parse), ("after_recovery", after_recovery)] {
        let Some(copy) = copy else {
            writeln!(out, "{file}\t{pass}\tnone\t{errors}")?;
            continue;
        };
        tree = tree_of(&copy)?;
        errors = write_tree(out, &format!("{file}\t{pass}\tcopy"), &tree)?;
        if copies {
            writeln!(out, "--- copy {}", copy.len())?;
            out.write_all(&copy)?;
            if !copy.ends_with(b"\n") {
                writeln!(out)?;
            }
            writeln!(out, "--- end")?;
        }
    }
    Ok(())
}

fn tree_of(source: &[u8]) -> io::Result<Tree> {
    parse(&tree_sitter_cpp::LANGUAGE.into(), source)
        .ok_or_else(|| io::Error::other("this tree-sitter cannot load the C++ grammar"))
}

/// Writes the pass line, `head` and the count of the tree's error nodes, then a line per error node; returns the
/// count.
fn write_tree(out: &mut impl Write, head: &str, tree: &Tree) -> io::Result<usize> {
    let errors = error_nodes(tree);
    writeln!(out, "{head}\t{}", errors.len())?;
    for node in &errors {
        let what = if node.is_missing() {
            format!("MISSING {}", node.kind())
        } else {
            "ERROR".to_owned()
        };
        writeln!(
            out,
            "\t{what}\t{}-{}",
            at(node.start_position()),
            at(node.end_position())
        )?;
    }
    Ok(errors.len())
}

/// The ERROR and MISSING nodes of `tree`, nested ones included, in source order.
fn error_nodes(tree: &Tree) -> Vec<Node<'_>> {
    let mut found = Vec::new();
    preorder(tree.root_node(), |node| {
        if node.is_error() || node.is_missing() {
            found.push(node);
        }
        node.has_error()
    });
    found
}

fn at(point: Point) -> String {
    format!("{}:{}", point.row + 1, point.column + 1)
}
