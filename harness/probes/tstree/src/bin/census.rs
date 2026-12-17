//! `census <root> <language> [--kind K] [--parent P] [--query S-EXPR] [--sample N] [--threads N]`: counts the syntax
//! shapes of a kartta language's files under `root`, the files kartta's walk keeps and the language claims, each parsed
//! with the grammar `tstree` prints.
//!
//! With no filter it prints one row per named node kind under a parent kind and field, most frequent first:
//! `count<TAB>parent<TAB>field<TAB>kind`, with `-` for the root's parent and for no field. `--kind` and `--parent`
//! count the nodes of that kind under that parent instead, an anonymous token such as `&&` included, and `--query`
//! counts the matches of a tree-sitter query, each placed at its first capture: a shape of more than one level. Both
//! then print a sample of at most N sites (20 by default) as `path:line:column<TAB>text`, the line and the byte column
//! 1-based and the text the site's line trimmed and cut at 160 characters, drawn by a hash of each site so that the
//! draw does not depend on the order the walk reads files in. `#` lines head the output with the files read, those
//! whose tree holds a parse error and what the walk could not read. `--threads` caps the walk and the parses; without
//! it they take every core.

use std::collections::{BinaryHeap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufWriter, Write};
use std::num::{NonZeroU16, NonZeroUsize};
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use kartta_fs::{BuildOptions, Content, ContentVisitor, Index};
use kartta_lang::Language as KarttaLanguage;
use tree_sitter::{Language, Node, Parser, Query, QueryCursor, StreamingIterator, TreeCursor};

const USAGE: &str =
    "usage: census <root> <language> [--kind K] [--parent P] [--query S-EXPR] [--sample N] [--threads N]";

struct Args {
    root: String,
    language: String,
    kind: Option<String>,
    parent: Option<String>,
    query: Option<String>,
    sample: usize,
    threads: Option<NonZeroUsize>,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let [root, language, flags @ ..] = args else {
        return Err(USAGE.to_owned());
    };
    let mut parsed = Args {
        root: root.clone(),
        language: language.clone(),
        kind: None,
        parent: None,
        query: None,
        sample: 20,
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
            "--kind" => parsed.kind = Some(value.clone()),
            "--parent" => parsed.parent = Some(value.clone()),
            "--query" => parsed.query = Some(value.clone()),
            "--sample" => parsed.sample = number()?,
            "--threads" => {
                let threads =
                    NonZeroUsize::new(number()?).ok_or_else(|| "--threads takes a count above 0".to_owned())?;
                parsed.threads = Some(threads);
            }
            _ => return Err(USAGE.to_owned()),
        }
    }
    if parsed.query.is_some() && (parsed.kind.is_some() || parsed.parent.is_some()) {
        return Err("census: --query takes neither --kind nor --parent; write them into the query".to_owned());
    }
    Ok(parsed)
}

/// What a census counts.
enum Ask {
    /// Each named node by its parent's kind, its field and its own kind.
    Shapes,
    /// The nodes whose kind id is in `kind`, under a parent whose kind id is in `parent`; `None` takes every kind.
    Nodes {
        kind: Option<Vec<u16>>,
        parent: Option<Vec<u16>>,
    },
    /// The matches of a query.
    Query(Query),
}

/// The kind ids of `grammar` that spell `name`, named or anonymous; `ERROR` is the id past the grammar's own.
fn kinds(grammar: &Language, language: &str, name: &str) -> Result<Vec<u16>, String> {
    let count = u16::try_from(grammar.node_kind_count()).unwrap_or(u16::MAX);
    let ids: Vec<u16> = (0..count)
        .chain([u16::MAX])
        .filter(|&id| grammar.node_kind_for_id(id) == Some(name))
        .collect();
    if ids.is_empty() {
        Err(format!("census: {name:?} is no node kind of the {language} grammar"))
    } else {
        Ok(ids)
    }
}

fn ask(args: &Args, grammar: &Language) -> Result<Ask, String> {
    if let Some(source) = &args.query {
        let query = Query::new(grammar, source).map_err(|error| format!("census: the query: {error}"))?;
        if query.capture_names().is_empty() {
            return Err("census: the query names no capture; add one, as @site, where each match is placed".to_owned());
        }
        return Ok(Ask::Query(query));
    }
    let table = |name: &Option<String>| {
        name.as_deref()
            .map(|name| kinds(grammar, &args.language, name))
            .transpose()
    };
    Ok(match (table(&args.kind)?, table(&args.parent)?) {
        (None, None) => Ask::Shapes,
        (kind, parent) => Ask::Nodes { kind, parent },
    })
}

/// One sampled site; the derived order compares `draw` first, which makes a heap of them a bottom-k draw.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Site {
    draw: u64,
    path: String,
    line: usize,
    column: usize,
    text: String,
}

#[derive(Default)]
struct Tally {
    files: u64,
    broken: u64,
    past_limit: u64,
    matched_files: u64,
    matches: u64,
    shapes: HashMap<(Option<u16>, u16, u16), u64>,
    sample: BinaryHeap<Site>,
}

impl Tally {
    fn merge(&mut self, other: Self, sample: usize) {
        self.files += other.files;
        self.broken += other.broken;
        self.past_limit += other.past_limit;
        self.matched_files += other.matched_files;
        self.matches += other.matches;
        for (shape, count) in other.shapes {
            *self.shapes.entry(shape).or_default() += count;
        }
        for site in other.sample {
            self.keep(site, sample);
        }
    }

    fn keep(&mut self, site: Site, sample: usize) {
        self.sample.push(site);
        if self.sample.len() > sample {
            self.sample.pop();
        }
    }

    fn hit(&mut self, node: Node<'_>, path: &str, source: &[u8], sample: usize) {
        self.matches += 1;
        let start = node.start_byte();
        let mut hasher = DefaultHasher::new();
        (path, start, node.kind_id()).hash(&mut hasher);
        let draw = hasher.finish();
        if sample == 0 || (self.sample.len() == sample && self.sample.peek().is_some_and(|last| last.draw < draw)) {
            return;
        }
        let from = source[..start]
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |at| at + 1);
        let to = source[start..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(source.len(), |at| start + at);
        let text = String::from_utf8_lossy(&source[from..to])
            .trim()
            .chars()
            .take(160)
            .collect();
        let point = node.start_position();
        let site = Site {
            draw,
            path: path.to_owned(),
            line: point.row + 1,
            column: point.column + 1,
            text,
        };
        self.keep(site, sample);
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
    cursor: QueryCursor,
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
            cursor: QueryCursor::new(),
            tally: Tally::default(),
        }
    }

    fn count(&mut self, census: &Census, path: &str, source: &[u8]) {
        let Self { parser, cursor, tally } = self;
        let Some(tree) = parser.parse(source, None) else {
            return;
        };
        let root = tree.root_node();
        tally.files += 1;
        tally.broken += u64::from(root.has_error());
        let before = tally.matches;
        match &census.ask {
            Ask::Shapes => walk(&mut root.walk(), |node, parent, field| {
                if node.is_named() {
                    *tally.shapes.entry((parent, field, node.kind_id())).or_default() += 1;
                }
            }),
            Ask::Nodes { kind, parent } => {
                let takes = |ids: &Option<Vec<u16>>, id: Option<u16>| {
                    ids.as_ref().is_none_or(|ids| id.is_some_and(|id| ids.contains(&id)))
                };
                walk(&mut root.walk(), |node, parent_id, _| {
                    if takes(kind, Some(node.kind_id())) && takes(parent, parent_id) {
                        tally.hit(node, path, source, census.sample);
                    }
                });
            }
            Ask::Query(query) => {
                let mut matches = cursor.matches(query, root, source);
                while let Some(found) = matches.next() {
                    match found.captures().first() {
                        Some(capture) => tally.hit(capture.node, path, source, census.sample),
                        None => tally.matches += 1,
                    }
                }
                tally.past_limit += u64::from(cursor.did_exceed_match_limit());
            }
        }
        tally.matched_files += u64::from(tally.matches > before);
    }
}

struct Census {
    language: Box<dyn KarttaLanguage>,
    grammar: Language,
    claimed: AtomicU64,
    ask: Ask,
    sample: usize,
    idle: Mutex<Vec<Worker>>,
}

impl Census {
    fn count(&self, path: &str, source: &[u8]) {
        let idle = self
            .idle
            .lock()
            .expect("no worker panics while the pool is locked")
            .pop();
        let mut worker = idle.unwrap_or_else(|| Worker::new(&self.grammar));
        worker.count(self, path, source);
        self.idle
            .lock()
            .expect("no worker panics while the pool is locked")
            .push(worker);
    }

    fn tally(&self) -> Tally {
        let mut total = Tally::default();
        for worker in std::mem::take(&mut *self.idle.lock().expect("no worker panicked")) {
            total.merge(worker.tally, self.sample);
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
        self.count(content.path(), content.bytes());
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

fn report(out: &mut impl Write, census: &Census, tally: Tally, language: &str, walk_errors: usize) -> io::Result<()> {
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
    if matches!(census.ask, Ask::Shapes) {
        let rows = shapes(&census.grammar, &tally);
        writeln!(
            out,
            "# {} shapes of named nodes: count, parent, field, kind",
            rows.len()
        )?;
        for (count, parent, field, kind) in rows {
            writeln!(out, "{count}\t{parent}\t{field}\t{kind}")?;
        }
        return out.flush();
    }
    write!(out, "# {} matches in {} files", tally.matches, tally.matched_files)?;
    if tally.past_limit > 0 {
        write!(
            out,
            "; {} files passed the query cursor's match limit and count only part of theirs",
            tally.past_limit
        )?;
    }
    let mut sample = tally.sample.into_vec();
    sample.sort_unstable_by(|a, b| (&a.path, a.line, a.column).cmp(&(&b.path, b.line, b.column)));
    writeln!(
        out,
        "\n# a sample of {} of them: path:line:byte column, 1-based, and the line's text cut at 160 characters",
        sample.len()
    )?;
    for site in sample {
        writeln!(out, "{}:{}:{}\t{}", site.path, site.line, site.column, site.text)?;
    }
    out.flush()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let prepared = parse_args(&args).and_then(|args| {
        let grammar = grammars::grammar(&args.language).map_err(|error| format!("census: {error}"))?;
        let ask = ask(&args, &grammar)?;
        let language = kartta_languages::select([&args.language])
            .map_err(|error| format!("census: {error}"))?
            .pop()
            .expect("select names the one language it was given");
        Ok((args, grammar, ask, language))
    });
    let (args, grammar, ask, language) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    let census = Census {
        language,
        grammar,
        ask,
        sample: args.sample,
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
    match report(&mut out, &census, census.tally(), &args.language, walk_errors) {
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

    fn census(language: &str, flags: &[&str]) -> Census {
        let mut all = vec!["root".to_owned(), language.to_owned()];
        all.extend(flags.iter().map(|flag| (*flag).to_owned()));
        let args = parse_args(&all).expect("valid arguments");
        let grammar = grammars::grammar(language).expect("a language with a grammar");
        Census {
            ask: ask(&args, &grammar).expect("a valid ask"),
            language: kartta_languages::select([language])
                .expect("a kartta language")
                .remove(0),
            grammar,
            sample: args.sample,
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
        let census = census("rust", &[]);
        let mut options = BuildOptions::default();
        options.threads = Some(NonZeroUsize::MIN);
        let outcome = Index::build_with(dir.path(), &options, Some(&census), None)?;
        let mut out = Vec::new();
        report(&mut out, &census, census.tally(), "rust", outcome.errors.len())?;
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
        let census = census("rust", &[]);
        census.count("a.rs", b"fn f() -> bool { a && b }");
        let rows = shapes(&census.grammar, &census.tally());
        assert!(
            rows.contains(&(1, "binary_expression", "left", "identifier")),
            "{rows:?}"
        );
        assert!(rows.contains(&(1, "-", "-", "source_file")), "{rows:?}");
        assert!(!rows.iter().any(|row| row.3 == "&&"), "{rows:?}");
    }

    #[test]
    fn a_kind_counts_anonymous_tokens_and_the_root_and_a_parent_narrows_it() {
        let source = b"fn f() -> bool { a && (b && c) }";
        let census_of = |flags: &[&str]| {
            let census = census("rust", flags);
            census.count("a.rs", source);
            census.tally().matches
        };
        assert_eq!(census_of(&["--kind", "&&"]), 2);
        assert_eq!(census_of(&["--kind", "source_file"]), 1);
        assert_eq!(
            census_of(&["--kind", "binary_expression", "--parent", "parenthesized_expression"]),
            1
        );
        assert_eq!(census_of(&["--parent", "parenthesized_expression"]), 3);
    }

    #[test]
    fn a_parse_error_is_a_kind_and_a_parent_of_its_own() {
        let source = b"fn f() { x y z; }";
        let census_of = |flags: &[&str]| {
            let census = census("rust", flags);
            census.count("a.rs", source);
            census.tally()
        };
        let tally = census_of(&["--kind", "ERROR"]);
        assert_eq!((tally.matches, tally.broken), (1, 1));
        assert_eq!(census_of(&["--parent", "ERROR"]).matches, 2);
        let census = census("rust", &[]);
        census.count("a.rs", source);
        let rows = shapes(&census.grammar, &census.tally());
        assert!(rows.contains(&(2, "ERROR", "-", "identifier")), "{rows:?}");
        assert!(rows.contains(&(1, "block", "-", "ERROR")), "{rows:?}");
    }

    #[test]
    fn a_query_counts_its_matches_and_places_each_at_its_first_capture() {
        let census = census("csharp", &["--query", "(constant_pattern (binary_expression) @shape)"]);
        census.count("a.cs", b"class C {\n  bool M(object x, bool y) => x is T && y;\n}\n");
        let tally = census.tally();
        assert_eq!((tally.matches, tally.matched_files, tally.files), (1, 1, 1));
        let site = tally.sample.peek().expect("a sampled site");
        assert_eq!(
            (site.path.as_str(), site.line, site.column, site.text.as_str()),
            ("a.cs", 2, 36, "bool M(object x, bool y) => x is T && y;")
        );
    }

    #[test]
    fn the_sample_does_not_depend_on_the_order_the_files_are_read_in() {
        let files: [(&str, &[u8]); 3] = [
            ("a.rs", b"fn a() { x && y; p && q; }"),
            ("b.rs", b"fn b() { m && n; }"),
            ("c.rs", b"fn c() { s && t; u && v; }"),
        ];
        let drawn = |order: [usize; 3]| {
            let census = census("rust", &["--kind", "binary_expression", "--sample", "2"]);
            for at in order {
                census.count(files[at].0, files[at].1);
            }
            let tally = census.tally();
            (tally.matches, tally.sample.into_sorted_vec())
        };
        let (matches, sample) = drawn([0, 1, 2]);
        assert_eq!((matches, sample.len()), (5, 2));
        assert_eq!(drawn([2, 1, 0]), (matches, sample.clone()));
        assert_eq!(drawn([1, 2, 0]), (matches, sample));
    }

    #[test]
    fn a_kind_the_grammar_lacks_and_a_query_without_a_capture_are_refused() {
        let grammar = grammars::grammar("rust").expect("rust has a grammar");
        let error = kinds(&grammar, "rust", "binary_expresion").expect_err("no such kind");
        assert_eq!(
            error,
            "census: \"binary_expresion\" is no node kind of the rust grammar"
        );
        let args = parse_args(&[
            "root".to_owned(),
            "rust".to_owned(),
            "--query".to_owned(),
            "(identifier)".to_owned(),
        ])
        .expect("valid arguments");
        let error = ask(&args, &grammar).err().expect("a query with no capture");
        assert!(error.starts_with("census: the query names no capture"), "{error}");
    }
}
