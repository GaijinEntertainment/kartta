//! `census <root> <language> [--threads N]`: counts the syntax shapes of a kartta language's files under `root`, the
//! files kartta's walk keeps and the language claims, each parsed with the grammar `tstree` prints.
//!
//! It prints one row per named node kind under a parent kind and field, most frequent first:
//! `count<TAB>parent<TAB>field<TAB>kind`, with `-` for the root's parent and for no field. `#` lines head the output
//! with the files read, those whose tree holds a parse error and what the walk could not read. `--threads` caps the
//! walk and the parses; without it they take every core.

use std::collections::HashMap;
use std::io::{self, BufWriter, Write};
use std::num::{NonZeroU16, NonZeroUsize};
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use kartta_fs::{BuildOptions, Content, ContentVisitor, Index};
use kartta_lang::Language as KarttaLanguage;
use tree_sitter::{Language, Node, Parser, TreeCursor};

const USAGE: &str = "usage: census <root> <language> [--threads N]";

struct Args {
    root: String,
    language: String,
    threads: Option<NonZeroUsize>,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let [root, language, flags @ ..] = args else {
        return Err(USAGE.to_owned());
    };
    let mut parsed = Args {
        root: root.clone(),
        language: language.clone(),
        threads: None,
    };
    for pair in flags.chunks(2) {
        let [flag, value] = pair else {
            return Err(USAGE.to_owned());
        };
        let number = || {
            value
                .parse::<usize>()
                .map_err(|_| format!("{flag} takes a number, not {value:?}"))
        };
        match flag.as_str() {
            "--threads" => {
                let threads =
                    NonZeroUsize::new(number()?).ok_or_else(|| "--threads takes a count above 0".to_owned())?;
                parsed.threads = Some(threads);
            }
            _ => return Err(USAGE.to_owned()),
        }
    }
    Ok(parsed)
}

#[derive(Default)]
struct Tally {
    files: u64,
    broken: u64,
    shapes: HashMap<(Option<u16>, u16, u16), u64>,
}

impl Tally {
    fn merge(&mut self, other: Self) {
        self.files += other.files;
        self.broken += other.broken;
        for (shape, count) in other.shapes {
            *self.shapes.entry(shape).or_default() += count;
        }
    }
}

/// Calls `each` with every node under the cursor's, its parent's kind id and its field id, in preorder.
fn walk(cursor: &mut TreeCursor<'_>, mut each: impl FnMut(Node<'_>, Option<u16>, u16)) {
    let mut parents = Vec::new();
    loop {
        let node = cursor.node();
        each(
            node,
            parents.last().copied(),
            cursor.field_id().map_or(0, NonZeroU16::get),
        );
        if cursor.goto_first_child() {
            parents.push(node.kind_id());
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
            parents.pop();
        }
    }
}

struct Worker {
    parser: Parser,
    tally: Tally,
}

impl Worker {
    fn new(grammar: &Language) -> Self {
        let mut parser = Parser::new();
        parser
            .set_language(grammar)
            .expect("a grammar of the table loads, as its test checks");
        Self {
            parser,
            tally: Tally::default(),
        }
    }

    fn count(&mut self, source: &[u8]) {
        let Self { parser, tally } = self;
        let Some(tree) = parser.parse(source, None) else {
            return;
        };
        let root = tree.root_node();
        tally.files += 1;
        tally.broken += u64::from(root.has_error());
        walk(&mut root.walk(), |node, parent, field| {
            if node.is_named() {
                *tally.shapes.entry((parent, field, node.kind_id())).or_default() += 1;
            }
        });
    }
}

struct Census {
    language: Box<dyn KarttaLanguage>,
    grammar: Language,
    claimed: AtomicU64,
    idle: Mutex<Vec<Worker>>,
}

impl Census {
    fn count(&self, source: &[u8]) {
        let idle = self
            .idle
            .lock()
            .expect("no worker panics while the pool is locked")
            .pop();
        let mut worker = idle.unwrap_or_else(|| Worker::new(&self.grammar));
        worker.count(source);
        self.idle
            .lock()
            .expect("no worker panics while the pool is locked")
            .push(worker);
    }

    fn tally(&self) -> Tally {
        let mut total = Tally::default();
        for worker in std::mem::take(&mut *self.idle.lock().expect("no worker panicked")) {
            total.merge(worker.tally);
        }
        total
    }
}

impl ContentVisitor for Census {
    fn wants(&self, path: &str) -> bool {
        let claims = self.language.claims(path);
        self.claimed.fetch_add(u64::from(claims), Ordering::Relaxed);
        claims
    }

    fn visit(&self, content: Content<'_>) {
        self.count(content.bytes());
    }
}

/// The shapes of `tally` by name, most frequent first: count, parent kind, field, kind.
fn shapes<'g>(grammar: &'g Language, tally: &Tally) -> Vec<(u64, &'g str, &'g str, &'g str)> {
    let name = |id: u16| grammar.node_kind_for_id(id).unwrap_or("?");
    let mut merged: HashMap<(&str, &str, &str), u64> = HashMap::new();
    for (&(parent, field, kind), count) in &tally.shapes {
        let parent = parent.map_or("-", name);
        let field = grammar.field_name_for_id(field).unwrap_or("-");
        *merged.entry((parent, field, name(kind))).or_default() += count;
    }
    let mut rows: Vec<_> = merged
        .into_iter()
        .map(|((parent, field, kind), count)| (count, parent, field, kind))
        .collect();
    rows.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| (a.1, a.2, a.3).cmp(&(b.1, b.2, b.3))));
    rows
}

fn report(out: &mut impl Write, census: &Census, tally: &Tally, language: &str, walk_errors: usize) -> io::Result<()> {
    let claimed = census.claimed.load(Ordering::Relaxed);
    writeln!(
        out,
        "# {} of the {claimed} {language} files the walk kept were parsed, {} with a parse error; {} read as binary or \
         failed to read",
        tally.files,
        tally.broken,
        claimed - tally.files
    )?;
    writeln!(
        out,
        "# the walk reported {walk_errors} errors; one met reading a directory leaves out every file under it"
    )?;
    let rows = shapes(&census.grammar, tally);
    writeln!(
        out,
        "# {} shapes of named nodes: count, parent, field, kind",
        rows.len()
    )?;
    for (count, parent, field, kind) in rows {
        writeln!(out, "{count}\t{parent}\t{field}\t{kind}")?;
    }
    out.flush()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let prepared = parse_args(&args).and_then(|args| {
        let grammar = grammars::grammar(&args.language).map_err(|error| format!("census: {error}"))?;
        let language = kartta_languages::select([&args.language])
            .map_err(|error| format!("census: {error}"))?
            .pop()
            .expect("select names the one language it was given");
        Ok((args, grammar, language))
    });
    let (args, grammar, language) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    let census = Census {
        language,
        grammar,
        claimed: AtomicU64::new(0),
        idle: Mutex::new(Vec::new()),
    };
    let mut options = BuildOptions::default();
    options.threads = args.threads;
    let outcome = match Index::build_with(&args.root, &options, Some(&census), None) {
        Ok(outcome) => outcome,
        Err(error) => {
            eprintln!("census: {}: {error}", args.root);
            return ExitCode::FAILURE;
        }
    };
    let walk_errors = outcome.errors.len();
    drop(outcome);
    let mut out = BufWriter::new(io::stdout().lock());
    match report(&mut out, &census, &census.tally(), &args.language, walk_errors) {
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => {
            eprintln!("census: {error}");
            ExitCode::FAILURE
        }
        _ => ExitCode::SUCCESS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn census(language: &str) -> Census {
        Census {
            language: kartta_languages::select([language])
                .expect("a kartta language")
                .remove(0),
            grammar: grammars::grammar(language).expect("a language with a grammar"),
            claimed: AtomicU64::new(0),
            idle: Mutex::new(Vec::new()),
        }
    }

    #[test]
    fn the_report_counts_the_claimed_files_the_walk_read_as_binary() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("a.rs"), "fn a() {}")?;
        std::fs::write(dir.path().join("b.rs"), b"fn b() {}\0")?;
        std::fs::write(dir.path().join("c.txt"), "fn c() {}")?;
        let census = census("rust");
        let mut options = BuildOptions::default();
        options.threads = Some(NonZeroUsize::MIN);
        let outcome = Index::build_with(dir.path(), &options, Some(&census), None)?;
        let mut out = Vec::new();
        report(&mut out, &census, &census.tally(), "rust", outcome.errors.len())?;
        let out = String::from_utf8(out)?;
        let head = out.lines().take(2).collect::<Vec<_>>();
        assert_eq!(
            head,
            [
                "# 1 of the 2 rust files the walk kept were parsed, 0 with a parse error; 1 read as binary or failed \
                 to read",
                "# the walk reported 0 errors; one met reading a directory leaves out every file under it",
            ]
        );
        Ok(())
    }

    #[test]
    fn shapes_count_each_named_node_by_its_parent_and_field() {
        let census = census("rust");
        census.count(b"fn f() -> bool { a && b }");
        let rows = shapes(&census.grammar, &census.tally());
        assert!(
            rows.contains(&(1, "binary_expression", "left", "identifier")),
            "{rows:?}"
        );
        assert!(rows.contains(&(1, "-", "-", "source_file")), "{rows:?}");
        assert!(!rows.iter().any(|row| row.3 == "&&"), "{rows:?}");
    }

    #[test]
    fn a_parse_error_is_a_parent_of_its_own() {
        let census = census("rust");
        census.count(b"fn f() { x y z; }");
        let tally = census.tally();
        assert_eq!(tally.broken, 1);
        let rows = shapes(&census.grammar, &tally);
        assert!(rows.contains(&(2, "ERROR", "-", "identifier")), "{rows:?}");
        assert!(rows.contains(&(1, "block", "-", "ERROR")), "{rows:?}");
    }
}
