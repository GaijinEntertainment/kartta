//! Resolver costs on `main` (219b5ea1) for the plan of #167, #336 and #160, measured from outside the code.
//!
//! - `configs <root> <rounds>`: an inert index of `root`, then each configured language's resolver built over a
//!   repository that mirrors the engine's, timed, its reads counted and the heap it holds while alive; `jsts3` builds
//!   the three resolvers of the jsts family and holds them together, as a build does.
//! - `follow <tree> <scratch> <rounds>`: a stamped engine (COPIES=n makes n copies, KEEP reuses `scratch`), then per
//!   round one appended file of each language refreshed alone, and that language's resolver built again over the
//!   refreshed index, timed apart.
//! - `gomod <git-repo> <commit> <scratch> <rounds>`: the tree at `commit^` built with stamps, then `commit`'s go.mod
//!   written and refreshed, back and forth `rounds` times, then the rest of the commit applied and refreshed, and the
//!   engine compared with a fresh build.

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::hash::BuildHasher;
use std::io;
use std::iter;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicIsize, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use foldhash::fast::FixedState;
use kartta::{BuildOptions, Engine, EngineRefresh, EntryKind, Index, Language, Limits, ListOptions, SymbolKind};
use kartta_lang::Repository;
use rayon::prelude::*;

struct Counting;

static LIVE: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicIsize = AtomicIsize::new(0);

fn grew(by: isize) {
    let live = LIVE.fetch_add(by, Ordering::Relaxed) + by;
    PEAK.fetch_max(live, Ordering::Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            grew(layout.size() as isize);
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            grew(layout.size() as isize);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        grew(-(layout.size() as isize));
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new = unsafe { System.realloc(ptr, layout, new_size) };
        if !new.is_null() {
            grew(new_size as isize - layout.size() as isize);
        }
        new
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const MIB: f64 = 1024.0 * 1024.0;

fn footprint() -> (u64, u64) {
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let rc = unsafe {
        libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, (&raw mut info).cast::<libc::rusage_info_t>())
    };
    assert_eq!(rc, 0, "proc_pid_rusage");
    (info.ri_phys_footprint, info.ri_lifetime_max_phys_footprint)
}

fn heap() -> String {
    let (now, peak) = footprint();
    format!(
        "heap_live={:.1}MiB heap_peak={:.1}MiB footprint={:.1}MiB footprint_peak={:.1}MiB",
        LIVE.load(Ordering::Relaxed) as f64 / MIB,
        PEAK.load(Ordering::Relaxed) as f64 / MIB,
        now as f64 / MIB,
        peak as f64 / MIB
    )
}

fn uptime() -> String {
    let out = Command::new("uptime").output().expect("uptime");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    eprintln!("UPTIME start {}", uptime());
    match args.first().map(String::as_str) {
        Some("configs") => configs(&args[1..]),
        Some("follow") => follow(&args[1..]),
        Some("gomod") => gomod(&args[1..]),
        _ => panic!("usage: configs|follow|gomod ..."),
    }
    eprintln!("UPTIME end {}", uptime());
}

// --- a repository like the engine's ------------------------------------------------------------------------------

/// The engine's `IndexRepository` as a resolver sees it, its table by name built up front, every question counted
/// and every answer hashed as a recording repository hashes them.
struct Mirror<'i> {
    index: &'i Index,
    by_name: HashMap<String, Vec<String>, FixedState>,
    asked: AtomicUsize,
    reads: AtomicUsize,
    read_bytes: AtomicUsize,
    answers: AtomicU64,
}

impl<'i> Mirror<'i> {
    fn new(index: &'i Index) -> Self {
        let mut by_name: HashMap<String, Vec<String>, FixedState> = HashMap::default();
        for entry in index.entries().filter(|entry| entry.kind() == EntryKind::File) {
            by_name.entry(entry.name().to_owned()).or_default().push(entry.path().to_owned());
        }
        Self {
            index,
            by_name,
            asked: AtomicUsize::new(0),
            reads: AtomicUsize::new(0),
            read_bytes: AtomicUsize::new(0),
            answers: AtomicU64::new(0),
        }
    }

    fn answer(&self, bytes: &[u8]) {
        self.answers.fetch_xor(FixedState::default().hash_one(bytes), Ordering::Relaxed);
    }

    fn reset(&self) {
        self.asked.store(0, Ordering::Relaxed);
        self.reads.store(0, Ordering::Relaxed);
        self.read_bytes.store(0, Ordering::Relaxed);
    }

    fn holds_file(&self, path: &str) -> bool {
        self.index.entry(path).is_some_and(|entry| entry.kind() == EntryKind::File)
    }
}

impl Repository for Mirror<'_> {
    fn contains(&self, path: &str) -> bool {
        self.asked.fetch_add(1, Ordering::Relaxed);
        let contains = self.holds_file(path);
        self.answer(&[u8::from(contains)]);
        contains
    }

    fn files_in_dir<'a>(&'a self, dir: &str) -> Box<dyn Iterator<Item = String> + 'a> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        let dir = if dir == "." { "" } else { dir };
        let Ok(listing) = self.index.list(dir, &ListOptions::default().depth(1)) else {
            return Box::new(iter::empty());
        };
        let files: Vec<String> = listing
            .into_items()
            .into_iter()
            .map(|listed| listed.entry())
            .filter(|entry| entry.kind() == EntryKind::File)
            .map(|entry| entry.path().to_owned())
            .collect();
        for file in &files {
            self.answer(file.as_bytes());
        }
        Box::new(files.into_iter())
    }

    fn files_named<'a>(&'a self, name: &str) -> Box<dyn Iterator<Item = String> + 'a> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        let found = self.by_name.get(name).cloned().unwrap_or_default();
        for file in &found {
            self.answer(file.as_bytes());
        }
        Box::new(found.into_iter())
    }

    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        self.reads.fetch_add(1, Ordering::Relaxed);
        let read = if self.holds_file(path) {
            fs::read(self.index.root().join(path))
        } else {
            Err(io::Error::new(io::ErrorKind::NotFound, path.to_owned()))
        };
        if let Ok(bytes) = &read {
            self.read_bytes.fetch_add(bytes.len(), Ordering::Relaxed);
            self.answer(bytes);
        }
        read
    }
}

/// One resolver build: its time, the heap it holds while alive, and what it asked.
struct Built {
    ms: f64,
    held: isize,
    asked: usize,
    reads: usize,
    read_bytes: usize,
}

/// Builds the resolvers of `languages` over `mirror` one after another and holds them together, as a build does.
fn built(languages: &[&dyn Language], mirror: &Mirror<'_>) -> Built {
    mirror.reset();
    let before = LIVE.load(Ordering::Relaxed);
    let started = Instant::now();
    let resolvers: Vec<_> = languages.iter().map(|language| language.resolver(mirror)).collect();
    let ms = started.elapsed().as_secs_f64() * 1e3;
    let held = LIVE.load(Ordering::Relaxed) - before;
    drop(resolvers);
    Built {
        ms,
        held,
        asked: mirror.asked.load(Ordering::Relaxed),
        reads: mirror.reads.load(Ordering::Relaxed),
        read_bytes: mirror.read_bytes.load(Ordering::Relaxed),
    }
}

fn named<'l>(languages: &'l [Box<dyn Language>], names: &[&str]) -> Vec<&'l dyn Language> {
    names
        .iter()
        .map(|name| {
            languages
                .iter()
                .find(|language| language.name() == *name)
                .map(|language| &**language)
                .expect("a shipped language")
        })
        .collect()
}

const VARIANTS: [(&str, &[&str]); 8] = [
    ("jsts1", &["typescript"]),
    ("jsts3", &["typescript", "tsx", "javascript"]),
    ("quirrel", &["quirrel"]),
    ("go", &["go"]),
    ("blk", &["blk"]),
    ("php", &["php"]),
    ("rust", &["rust"]),
    ("cpp", &["cpp"]),
];

fn stats(values: &mut [f64]) -> String {
    values.sort_by(f64::total_cmp);
    let median = values[values.len() / 2];
    format!("p50={median:.2} min={:.2} max={:.2} n={}", values[0], values[values.len() - 1], values.len())
}

fn configs(args: &[String]) {
    let root = Path::new(&args[0]);
    let rounds: usize = args[1].parse().expect("rounds");
    let started = Instant::now();
    let index = Index::build(root, &BuildOptions::default()).expect("build the index").index;
    eprintln!("INDEX ms={:.0} entries={} {}", started.elapsed().as_secs_f64() * 1e3, index.len(), heap());
    let started = Instant::now();
    let mirror = Mirror::new(&index);
    eprintln!("MIRROR ms={:.0} names={} {}", started.elapsed().as_secs_f64() * 1e3, mirror.by_name.len(), heap());
    let languages = kartta_languages::all();
    let mut times: HashMap<&str, Vec<f64>> = HashMap::new();
    for round in 0..rounds {
        let mut order: Vec<_> = VARIANTS.iter().collect();
        if round % 2 == 1 {
            order.reverse();
        }
        for (variant, names) in order {
            let built = built(&named(&languages, names), &mirror);
            eprintln!(
                "RESOLVER round={round} variant={variant} ms={:.2} held={:.3}MiB asked={} reads={} read_bytes={}",
                built.ms,
                built.held as f64 / MIB,
                built.asked,
                built.reads,
                built.read_bytes
            );
            times.entry(variant).or_default().push(built.ms);
        }
    }
    for (variant, _) in VARIANTS {
        eprintln!("SUMMARY variant={variant} ms {}", stats(times.get_mut(variant).expect("measured")));
    }
}

// --- the followed engine ------------------------------------------------------------------------------------------

fn copy_tree(from: &Path, to: &Path) {
    assert!(!to.exists(), "{} exists; remove it first", to.display());
    let started = Instant::now();
    fs::create_dir_all(to).expect("create the scratch root");
    copy_dir(from, to, true);
    eprintln!("copied {} to {} in {:.2?}", from.display(), to.display(), started.elapsed());
}

fn copy_dir(from: &Path, to: &Path, at_root: bool) {
    let entries: Vec<fs::DirEntry> = fs::read_dir(from).expect("list").map(|entry| entry.expect("entry")).collect();
    entries.par_iter().for_each(|entry| {
        let name = entry.file_name();
        let source = entry.path();
        let target = to.join(&name);
        let kind = entry.file_type().expect("file type");
        if name == ".git" {
            if at_root {
                return;
            }
            if kind.is_dir() {
                fs::create_dir(&target).expect("create a nested .git");
                return;
            }
        }
        if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(&source).expect("read link"), &target).expect("make link");
        } else if kind.is_dir() {
            fs::create_dir(&target).expect("create dir");
            copy_dir(&source, &target, false);
        } else if kind.is_file() {
            fs::copy(&source, &target).expect("copy file");
        }
    });
}

fn scratch_tree(tree: &Path, scratch: &Path) -> bool {
    let copies: usize = std::env::var("COPIES").ok().and_then(|copies| copies.parse().ok()).unwrap_or(0);
    let keep = std::env::var_os("KEEP").is_some();
    if keep && scratch.exists() {
        eprintln!("reusing {}", scratch.display());
    } else if copies == 0 {
        copy_tree(tree, scratch);
    } else {
        for copy in 0..copies {
            copy_tree(tree, &scratch.join(format!("c{copy:02}")));
        }
    }
    !keep
}

fn settle() {
    std::thread::sleep(Duration::from_millis(2100));
}

fn stamped(root: &Path) -> Engine {
    let mut options = BuildOptions::default();
    options.stamps = true;
    let started = Instant::now();
    let outcome = Engine::build(root, &options, kartta_languages::all(), None).expect("build");
    eprintln!(
        "BUILD ms={:.0} entries={} errors={} {}",
        started.elapsed().as_secs_f64() * 1e3,
        outcome.engine.index().len(),
        outcome.errors.len(),
        heap()
    );
    outcome.engine
}

/// `EngineRefresh::dropped` as one text on either side of kartta 0e771c43, which turned it from `Option<usize>` into
/// `usize`: `3` for `Some(3)` and for `3`, `None` for `None`, so a base log and a tip log print alike.
trait Dropped {
    fn shown(&self) -> String;
}

impl Dropped for usize {
    fn shown(&self) -> String {
        self.to_string()
    }
}

impl Dropped for Option<usize> {
    fn shown(&self) -> String {
        self.map_or_else(|| "None".to_owned(), |count| count.to_string())
    }
}

fn summary(refresh: &EngineRefresh) -> String {
    format!(
        "parts={} added={} removed={} extracted={} resolved_again={} dropped={} reconfigured={:?} widened={:?} \
         errors={}",
        refresh.index.walked.len(),
        refresh.index.added.len(),
        refresh.index.removed.len(),
        refresh.extracted,
        refresh.resolved_again,
        refresh.dropped.shown(),
        refresh.reconfigured,
        refresh.widened,
        refresh.errors().count(),
    )
}

const CONFIGURATIONS: &[&str] = &[
    "go.mod", "go.sum", "go.work", "package.json", "composer.json", ".sqconfig", ".gitignore", "Cargo.toml",
    "settings.blk", "application.blk", "aot_config.blk", "libs_aot_config.blk", "modules.txt",
];

fn configuration(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    CONFIGURATIONS.contains(&name) || (name.starts_with("tsconfig") && name.ends_with(".json"))
}

fn appended(path: &str, serial: usize) -> String {
    let ext = path.rsplit_once('.').map_or("", |(_, ext)| ext);
    match ext {
        "go" => format!("\nfunc karttaResolvers{serial}() {{}}\n"),
        "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx" | "inl" => {
            format!("\nvoid kartta_resolvers_{serial}() {{}}\n")
        }
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" => {
            format!("\nfunction karttaResolvers{serial}() {{}}\n")
        }
        "nut" | "blk" => format!("\n// kartta resolvers {serial}\n"),
        _ => "\n".to_owned(),
    }
}

const FOLLOWED: [&str; 7] = ["quirrel", "javascript", "typescript", "tsx", "go", "cpp", "blk"];

fn follow(args: &[String]) {
    let (tree, scratch) = (Path::new(&args[0]), Path::new(&args[1]));
    let rounds: usize = args[2].parse().expect("rounds");
    let remove = scratch_tree(tree, scratch);
    settle();
    let mut engine = stamped(scratch);
    let languages = kartta_languages::all();
    let claimant = |path: &str| languages.iter().find(|language| language.claims(path)).map(|language| language.name());
    let mut files: HashMap<&str, Vec<String>> = HashMap::new();
    for entry in engine.index().entries().filter(|entry| entry.kind() == EntryKind::File) {
        let path = entry.path();
        if configuration(path) || path.split('/').any(|part| part == ".git") {
            continue;
        }
        let Some(language) = claimant(path).filter(|language| FOLLOWED.contains(language)) else {
            continue;
        };
        if engine.graph_of(path).is_some_and(|(_, graph)| graph.outline(path).is_some()) {
            files.entry(language).or_default().push(path.to_owned());
        }
    }
    for (language, held) in &mut files {
        let step = (held.len() / rounds.max(1)).max(1);
        *held = held.iter().step_by(step).take(rounds).cloned().collect();
        eprintln!("FILES language={language} chosen={}", held.len());
    }
    let mut serial = 0;
    for round in 0..rounds {
        let mut order: Vec<&str> = FOLLOWED.iter().copied().filter(|language| files.contains_key(language)).collect();
        if round % 2 == 1 {
            order.reverse();
        }
        for language in order {
            let Some(path) = files[language].get(round).cloned() else {
                continue;
            };
            serial += 1;
            let native = scratch.join(&path);
            let original = fs::read(&native).expect("read for append");
            fs::write(&native, [original.as_slice(), appended(&path, serial).as_bytes()].concat()).expect("append");
            std::thread::sleep(Duration::from_millis(50));
            let started = Instant::now();
            let refresh = engine.refresh_paths([path.as_str()], None).expect("refresh");
            let ms = started.elapsed().as_secs_f64() * 1e3;
            let mirror = Mirror::new(engine.index());
            let built = built(&named(&languages, &[language]), &mirror);
            drop(mirror);
            eprintln!(
                "CALL round={round} language={language} ms={ms:.2} resolver_ms={:.2} resolver_held={:.3}MiB reads={} \
                 read_bytes={} {} path={path}",
                built.ms,
                built.held as f64 / MIB,
                built.reads,
                built.read_bytes,
                summary(&refresh)
            );
            // a scratch tree KEEP reuses stays a copy of the tree for the next run
            fs::write(&native, original).expect("restore");
        }
    }
    eprintln!("AFTER_CALLS {}", heap());
    drop(engine);
    if remove {
        fs::remove_dir_all(scratch).expect("remove the scratch copy");
    }
}

// --- a go.mod commit replayed -------------------------------------------------------------------------------------

fn git(repo: &str, args: &[&str]) -> Vec<u8> {
    let out = Command::new("git").arg("-C").arg(repo).args(args).output().expect("git");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

fn gomod(args: &[String]) {
    let (repo, commit, scratch) = (&args[0], &args[1], Path::new(&args[2]));
    let rounds: usize = args[3].parse().expect("rounds");
    assert!(!scratch.exists(), "{} exists; remove it first", scratch.display());
    fs::create_dir_all(scratch).expect("create the scratch root");
    let parent = format!("{commit}^");
    let archive = git(repo, &["archive", &parent]);
    let mut tar = Command::new("tar")
        .args(["-x", "-C"])
        .arg(scratch)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("tar");
    io::Write::write_all(tar.stdin.as_mut().expect("tar's stdin"), &archive).expect("feed tar");
    drop(tar.stdin.take());
    assert!(tar.wait().expect("tar").success(), "tar");
    let before = git(repo, &["show", &format!("{parent}:go.mod")]);
    let after = git(repo, &["show", &format!("{commit}:go.mod")]);
    settle();
    let mut engine = stamped(scratch);
    let go: Vec<_> =
        engine.stats().languages.iter().filter(|language| language.name == "go").map(|l| format!("{l:?}")).collect();
    eprintln!("GO {go:?}");
    for round in 0..rounds * 2 {
        let (label, bytes) = if round % 2 == 0 { ("commit", &after) } else { ("parent", &before) };
        fs::write(scratch.join("go.mod"), bytes).expect("write go.mod");
        std::thread::sleep(Duration::from_millis(50));
        let started = Instant::now();
        let refresh = engine.refresh_paths(["go.mod"], None).expect("refresh");
        let ms = started.elapsed().as_secs_f64() * 1e3;
        eprintln!("GOMOD round={round} to={label} ms={ms:.1} {} {}", summary(&refresh), heap());
        eprintln!("UPTIME round={round} {}", uptime());
    }
    let control: Vec<String> = engine
        .index()
        .entries()
        .filter(|entry| entry.kind() == EntryKind::File && entry.path().ends_with(".go"))
        .filter(|entry| !entry.path().starts_with("vendor/"))
        .step_by(997)
        .take(5)
        .map(|entry| entry.path().to_owned())
        .collect();
    for (serial, path) in control.iter().enumerate() {
        let native = scratch.join(path);
        let mut bytes = fs::read(&native).expect("read for append");
        bytes.extend_from_slice(appended(path, serial).as_bytes());
        fs::write(&native, bytes).expect("append");
        std::thread::sleep(Duration::from_millis(50));
        let started = Instant::now();
        let refresh = engine.refresh_paths([path.as_str()], None).expect("refresh");
        eprintln!("CONTROL ms={:.1} {} path={path}", started.elapsed().as_secs_f64() * 1e3, summary(&refresh));
    }
    let diff = git(repo, &["diff", "--binary", &parent, commit, "--", ".", ":(exclude)go.mod"]);
    let names = String::from_utf8(git(repo, &["diff", "--name-only", &parent, commit, "--", ".", ":(exclude)go.mod"]))
        .expect("utf-8 names");
    let mut apply = Command::new("git")
        .args(["apply", "--whitespace=nowarn"])
        .current_dir(scratch)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("git apply");
    io::Write::write_all(apply.stdin.as_mut().expect("apply's stdin"), &diff).expect("feed git apply");
    drop(apply.stdin.take());
    assert!(apply.wait().expect("git apply").success(), "git apply");
    std::thread::sleep(Duration::from_millis(50));
    let paths: Vec<&str> = names.lines().filter(|line| !line.is_empty()).collect();
    let started = Instant::now();
    let refresh = engine.refresh_paths(paths.iter().copied(), None).expect("refresh");
    eprintln!(
        "REST paths={} ms={:.1} {}",
        paths.len(),
        started.elapsed().as_secs_f64() * 1e3,
        summary(&refresh)
    );
    let (compared, differing) = check(&engine, scratch, &control);
    eprintln!("checked compared={compared} differing={differing}");
    drop(engine);
    fs::remove_dir_all(scratch).expect("remove the scratch tree");
}

fn fresh(root: &Path) -> Engine {
    Engine::build(root, &BuildOptions::default(), kartta_languages::all(), None).expect("fresh build").engine
}

fn answers_of(engine: &Engine, files: &[String]) -> Vec<(String, String)> {
    let mut answers = vec![
        ("stats".to_owned(), format!("{:#?}", engine.stats())),
        ("resolution".to_owned(), format!("{:#?}", engine.resolution(0))),
    ];
    for path in files {
        let Some((_, graph)) = engine.graph_of(path) else {
            answers.push((format!("held {path}"), "no graph".to_owned()));
            continue;
        };
        let Some(outline) = graph.outline(path) else {
            answers.push((format!("held {path}"), "not held".to_owned()));
            continue;
        };
        let mut text = String::new();
        for definition in &outline {
            writeln!(
                text,
                "{} {:?} {}-{}",
                definition.qualified_name, definition.kind, definition.line, definition.end_line
            )
            .expect("write");
        }
        answers.push((format!("outline {path}"), text));
        answers.push((format!("dependents {path}"), format!("{:#?}", graph.dependents(path, 3, 100))));
        for definition in outline
            .iter()
            .filter(|definition| matches!(definition.kind, SymbolKind::Function | SymbolKind::Method))
            .take(3)
        {
            answers.push((
                format!("callers {path} {}", definition.qualified_name),
                format!("{:#?}", graph.callers(definition.qualified_name, Limits::new(1))),
            ));
        }
    }
    answers
}

fn check(engine: &Engine, root: &Path, edited: &[String]) -> (usize, usize) {
    let built = fresh(root);
    let held: Vec<String> = built
        .index()
        .entries()
        .filter(|entry| entry.kind() == EntryKind::File)
        .map(|entry| entry.path().to_owned())
        .filter(|path| built.graph_of(path).is_some_and(|(_, graph)| graph.outline(path).is_some()))
        .collect();
    let step = (held.len() / 300).max(1);
    let mut files: Vec<String> = held.into_iter().step_by(step).take(300).collect();
    files.extend(edited.iter().cloned());
    files.sort_unstable();
    files.dedup();
    let expected = answers_of(&built, &files);
    let got = answers_of(engine, &files);
    let mut differing = 0;
    for ((key, want), (_, have)) in expected.iter().zip(&got) {
        if want != have {
            differing += 1;
            if differing <= 3 {
                eprintln!("DIFFERS {key}");
            }
        }
    }
    (expected.len(), differing)
}
