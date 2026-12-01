//! A series of one-file `refresh_paths` calls on a stamped engine or a stamped inert index, each call's time, transient
//! heap and footprint peak, against the build's peak and what the process holds after it; and ADR 3.33's series of
//! named and whole refreshes, whose batches also edit and name the configurations of the tree, checked against a fresh
//! build after each.
//!
//! usage:
//! - `follow <tree> <scratch> <calls> <append|add|remove|mix> <end|none>`: copies `tree` to `scratch` (COPIES=n makes
//!   n copies `scratch/cNN`, KEEP reuses `scratch` as it is and leaves it), builds a stamped engine, then makes `calls`
//!   one-file refreshes, each of one file the graphs hold, spread over the tree, edited as asked just before.
//! - `index <tree> <scratch> <calls> <append|add|remove|mix>`: the same series on a stamped inert index whose visitor
//!   reads every file a language claims and keeps nothing.
//! - `series <git-repo> <rev> <tree> <scratch> <rounds> <every|end|none> <base-size>...`: ADR 3.33's series on a copy
//!   of `tree` at `scratch`, removed at the end; the files its batches edit come from `git-repo` at `rev`. A batch is
//!   one mode of one base size, so a round has two for each base size. Beside its files, a batch may carry one step
//!   of a configuration (`configs.rs`): a `package.json`, a `tsconfig.json`, a `.sqconfig`, a `settings.blk` or a
//!   `go.mod`, edited on disk and, in a named batch, named. A round takes every step once and needs a batch for each,
//!   so at least seven base sizes for every kind; LANES=go.mod,package.json keeps the kinds it names. A batch with a
//!   step prints a `CONFIG` line, and the series ends with a `CONFIG_STEP` line for each step.
//! - `configs <tree> <rounds> <base-size>...`: the steps `series` would carry, the batch of each, and the lines of
//!   its files each changes, without editing `tree`.

mod configs;

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use configs::{Applied, Kind, Schedule};
use kartta::{BuildOptions, Engine, EngineRefresh, Index, Language, Limits, SymbolKind};
use kartta_fs::{Content, ContentVisitor};
use rayon::prelude::*;

// --- the counting allocator and footprint ----------------------------------------------------------------------------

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

const HEADER: usize = 16;

unsafe fn ts_alloc(size: usize, zeroed: bool) -> *mut std::ffi::c_void {
    let layout = Layout::from_size_align(size + HEADER, HEADER).expect("layout");
    let base = unsafe {
        if zeroed {
            std::alloc::alloc_zeroed(layout)
        } else {
            std::alloc::alloc(layout)
        }
    };
    if base.is_null() {
        return std::ptr::null_mut();
    }
    unsafe {
        base.cast::<usize>().write(size);
        base.add(HEADER).cast()
    }
}

unsafe extern "C" fn ts_malloc(size: usize) -> *mut std::ffi::c_void {
    unsafe { ts_alloc(size, false) }
}

unsafe extern "C" fn ts_calloc(count: usize, size: usize) -> *mut std::ffi::c_void {
    unsafe { ts_alloc(count * size, true) }
}

unsafe extern "C" fn ts_realloc(ptr: *mut std::ffi::c_void, size: usize) -> *mut std::ffi::c_void {
    if ptr.is_null() {
        return unsafe { ts_alloc(size, false) };
    }
    unsafe {
        let base = ptr.cast::<u8>().sub(HEADER);
        let old = base.cast::<usize>().read();
        let layout = Layout::from_size_align(old + HEADER, HEADER).expect("layout");
        let moved = std::alloc::realloc(base, layout, size + HEADER);
        if moved.is_null() {
            return std::ptr::null_mut();
        }
        moved.cast::<usize>().write(size);
        moved.add(HEADER).cast()
    }
}

unsafe extern "C" fn ts_free(ptr: *mut std::ffi::c_void) {
    if ptr.is_null() {
        return;
    }
    unsafe {
        let base = ptr.cast::<u8>().sub(HEADER);
        let old = base.cast::<usize>().read();
        std::alloc::dealloc(base, Layout::from_size_align(old + HEADER, HEADER).expect("layout"));
    }
}

unsafe extern "C" {
    fn proc_reset_footprint_interval(pid: libc::c_int) -> libc::c_int;
}

fn footprint() -> (u64, u64) {
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let rc = unsafe {
        libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            (&raw mut info).cast::<libc::rusage_info_t>(),
        )
    };
    assert_eq!(rc, 0, "proc_pid_rusage");
    (info.ri_phys_footprint, info.ri_interval_max_phys_footprint)
}

fn resident() -> u64 {
    let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_taskinfo>() as libc::c_int;
    let rc = unsafe { libc::proc_pidinfo(libc::getpid(), libc::PROC_PIDTASKINFO, 0, (&raw mut info).cast(), size) };
    assert_eq!(rc, size, "proc_pidinfo");
    info.pti_resident_size
}

const MIB: f64 = 1024.0 * 1024.0;

/// The heap and footprint marks of one phase: what was live as it began, and the interval's peaks reset.
struct Mark {
    live: isize,
}

impl Mark {
    fn now() -> Self {
        let live = LIVE.load(Ordering::Relaxed);
        PEAK.store(live, Ordering::Relaxed);
        unsafe {
            proc_reset_footprint_interval(libc::getpid());
        }
        Self { live }
    }

    /// `heap_live` and `heap_peak` are absolute; `heap_rise` is the peak over what was live at the mark.
    fn report(&self) -> String {
        let (now, peak) = footprint();
        format!(
            "heap_live={:.1}MiB heap_peak={:.1}MiB heap_rise={:.1}MiB footprint={:.1}MiB footprint_peak={:.1}MiB \
             resident={:.1}MiB",
            LIVE.load(Ordering::Relaxed) as f64 / MIB,
            PEAK.load(Ordering::Relaxed) as f64 / MIB,
            (PEAK.load(Ordering::Relaxed) - self.live) as f64 / MIB,
            now as f64 / MIB,
            peak as f64 / MIB,
            resident() as f64 / MIB,
        )
    }
}

fn main() {
    unsafe {
        tree_sitter::set_allocator(Some(tree_sitter::Allocator {
            malloc: ts_malloc,
            calloc: ts_calloc,
            realloc: ts_realloc,
            free: ts_free,
        }));
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("follow") => follow(&args[1..]),
        Some("index") => index(&args[1..]),
        Some("series") => series(&args[1..]),
        Some("configs") => configs(&args[1..]),
        _ => panic!("usage: follow|index|series|configs ..."),
    }
}

// --- the scratch copies ------------------------------------------------------------------------------------------

fn copy_tree(from: &Path, to: &Path) {
    assert!(!to.exists(), "{} exists; remove it first", to.display());
    let started = Instant::now();
    fs::create_dir_all(to).expect("create the scratch root");
    copy_dir(from, to, true);
    eprintln!(
        "copied {} to {} in {:.2?}",
        from.display(),
        to.display(),
        started.elapsed()
    );
}

fn copy_dir(from: &Path, to: &Path, at_root: bool) {
    let entries: Vec<fs::DirEntry> = fs::read_dir(from)
        .expect("list")
        .map(|entry| entry.expect("entry"))
        .collect();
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
            symlink(fs::read_link(&source).expect("read link"), &target).expect("make link");
        } else if kind.is_dir() {
            fs::create_dir(&target).expect("create dir");
            copy_dir(&source, &target, false);
        } else if kind.is_file() {
            fs::copy(&source, &target).expect("copy file");
        }
    });
}

/// Makes the scratch tree as COPIES and KEEP ask, and answers whether it is to be removed at the end.
fn scratch_tree(tree: &Path, scratch: &Path) -> bool {
    let copies: usize = std::env::var("COPIES")
        .ok()
        .and_then(|copies| copies.parse().ok())
        .unwrap_or(0);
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

fn threads() -> Option<std::num::NonZeroUsize> {
    std::env::var("THREADS").ok().and_then(|threads| threads.parse().ok())
}

fn stamped_options() -> BuildOptions {
    let mut options = BuildOptions::default();
    options.stamps = true;
    options.threads = threads();
    options
}

fn stamped(root: &Path) -> Engine {
    let started = Instant::now();
    let outcome = Engine::build(root, &stamped_options(), kartta_languages::all(), None).expect("build");
    eprintln!(
        "build {:.2?}, {} entries, {} errors, limit {}",
        started.elapsed(),
        outcome.engine.index().len(),
        outcome.errors.len(),
        outcome.engine.refresh_paths_limit()
    );
    outcome.engine
}

fn fresh(root: &Path) -> Engine {
    let mut options = BuildOptions::default();
    options.threads = threads();
    Engine::build(root, &options, kartta_languages::all(), None)
        .expect("fresh build")
        .engine
}

const CONFIGURATIONS: &[&str] = &[
    "go.mod",
    "go.sum",
    "go.work",
    "package.json",
    "jsconfig.json",
    ".sqconfig",
    ".gitignore",
    "Cargo.toml",
    "settings.blk",
    "application.blk",
    "aot_config.blk",
    "libs_aot_config.blk",
    "modules.txt",
];

fn configuration(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    CONFIGURATIONS.contains(&name)
        || (name.starts_with("tsconfig") && name.ends_with(".json"))
        || name.ends_with(".blk")
}

fn appended(path: &str, serial: usize) -> String {
    let ext = path.rsplit_once('.').map_or("", |(_, ext)| ext);
    match ext {
        "go" => format!("\nfunc karttaSeries{serial}() {{}}\n"),
        "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx" | "inl" => {
            format!("\nvoid kartta_series_{serial}() {{}}\n")
        }
        "py" => format!("\ndef kartta_series_{serial}():\n    pass\n"),
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" => format!("\nfunction karttaSeries{serial}() {{}}\n"),
        "rs" | "das" | "nut" | "dshl" | "hlsl" | "blk" | "php" | "java" | "cs" | "sq" => {
            format!("\n// kartta series {serial}\n")
        }
        "lua" => format!("\n-- kartta series {serial}\n"),
        "sh" | "bash" | "rb" | "pp" | "yml" | "yaml" | "toml" | "cmake" | "txt" => {
            format!("\n# kartta series {serial}\n")
        }
        _ => "\n".to_owned(),
    }
}

// --- the one-file series ------------------------------------------------------------------------------------------

/// `count` files spread evenly over `files`, none a configuration, none inside a `.git`.
fn spread(files: Vec<String>, count: usize) -> Vec<String> {
    let files: Vec<String> = files
        .into_iter()
        .filter(|path| !configuration(path) && !path.split('/').any(|part| part == ".git"))
        .collect();
    let step = (files.len() / count.max(1)).max(1);
    files.into_iter().step_by(step).take(count).collect()
}

/// The files of a series, each with the name of the language that claims it: `calls` spread over every held file, or
/// with PER_LANGUAGE=n, n spread over the held files of each language, taken a language at a time in turn.
fn chosen(held: Vec<String>, calls: usize) -> Vec<(String, String)> {
    let languages = kartta_languages::all();
    let claimant = |path: &str| {
        languages
            .iter()
            .find(|language| language.claims(path))
            .map_or("none".to_owned(), |language| language.name().to_owned())
    };
    let Some(per) = std::env::var("PER_LANGUAGE")
        .ok()
        .and_then(|per| per.parse::<usize>().ok())
    else {
        return spread(held, calls)
            .into_iter()
            .map(|path| (claimant(&path), path))
            .collect();
    };
    let mut by_language: Vec<(String, Vec<String>)> = Vec::new();
    for path in held {
        let language = claimant(&path);
        match by_language.iter_mut().find(|(held, _)| *held == language) {
            Some((_, paths)) => paths.push(path),
            None => by_language.push((language, vec![path])),
        }
    }
    let spreads: Vec<(String, Vec<String>)> = by_language
        .into_iter()
        .map(|(language, paths)| (language, spread(paths, per)))
        .collect();
    let mut files = Vec::new();
    for at in 0..per {
        for (language, paths) in &spreads {
            if let Some(path) = paths.get(at) {
                files.push((language.clone(), path.clone()));
            }
        }
    }
    files
}

/// Edits the call's file as `edit` asks and answers the path to name, and what was done.
fn edited(root: &Path, file: &str, edit: &str, call: usize) -> (String, &'static str) {
    let kind = match edit {
        "mix" => ["append", "append", "add", "remove"][call % 4],
        "append" => "append",
        "add" => "add",
        "remove" => "remove",
        other => panic!("unknown edit {other}"),
    };
    let native = root.join(file);
    match kind {
        "append" => {
            let mut bytes = fs::read(&native).expect("read for append");
            bytes.extend_from_slice(appended(file, call).as_bytes());
            fs::write(&native, bytes).expect("append");
            (file.to_owned(), "append")
        }
        "add" => {
            let (dir, name) = file.rsplit_once('/').map_or(("", file), |(dir, name)| (dir, name));
            let (stem, ext) = name
                .rsplit_once('.')
                .filter(|(stem, _)| !stem.is_empty())
                .map_or((name, String::new()), |(stem, ext)| (stem, format!(".{ext}")));
            let added = format!("{stem}.kf{call}{ext}");
            let added = if dir.is_empty() {
                added
            } else {
                format!("{dir}/{added}")
            };
            fs::copy(&native, root.join(&added)).expect("copy beside");
            (added, "add")
        }
        _ => {
            fs::remove_file(&native).expect("remove");
            (file.to_owned(), "remove")
        }
    }
}

fn vmmap_every() -> Option<usize> {
    std::env::var("VMMAP_EVERY")
        .ok()
        .and_then(|every| every.parse().ok())
        .filter(|&every| every > 0)
}

/// Prints the malloc regions and the footprint `vmmap --summary` reports for this process, each line tagged.
fn vmmap(tag: &str) {
    let out = std::process::Command::new("vmmap")
        .args(["--summary", &std::process::id().to_string()])
        .output()
        .expect("vmmap");
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("MALLOC")
            || trimmed.starts_with("Physical footprint")
            || trimmed.starts_with("TOTAL")
            || trimmed.starts_with("DefaultMallocZone")
            || trimmed.starts_with("MallocHelperZone")
            || trimmed.starts_with("Kernel Alloc")
        {
            eprintln!("VMMAP {tag} {trimmed}");
        }
    }
}

fn pause() {
    let millis = std::env::var("PAUSE_MS")
        .ok()
        .and_then(|millis| millis.parse().ok())
        .unwrap_or(50);
    std::thread::sleep(Duration::from_millis(millis));
}

fn follow(args: &[String]) {
    let (tree, scratch) = (Path::new(&args[0]), Path::new(&args[1]));
    let calls: usize = args[2].parse().expect("calls");
    let edit = args[3].as_str();
    let checking = args.get(4).map_or("none", String::as_str);
    assert!(
        matches!(checking, "end" | "none"),
        "checking is end or none, not {checking}"
    );
    let remove = scratch_tree(tree, scratch);
    settle();
    let mark = Mark::now();
    let started = Instant::now();
    let mut engine = stamped(scratch);
    eprintln!(
        "BUILD ms={:.0} {}",
        started.elapsed().as_secs_f64() * 1e3,
        mark.report()
    );
    let mark = Mark::now();
    std::thread::sleep(Duration::from_secs(2));
    eprintln!("AFTER_BUILD {}", mark.report());
    if vmmap_every().is_some() {
        vmmap("build");
    }
    let files = chosen(held_files(&engine, None), calls);
    let mut edited_paths = Vec::new();
    let rounds: usize = std::env::var("ROUNDS")
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(1);
    let mut call = 0;
    for _ in 0..rounds {
        for (language, file) in &files {
            let (path, kind) = edited(scratch, file, edit, call);
            pause();
            let mark = Mark::now();
            let started = Instant::now();
            let refresh = engine.refresh_paths([path.as_str()], None).expect("refresh");
            let elapsed = started.elapsed();
            eprintln!(
                "CALL call={call} language={language} edit={kind} ms={:.2} {} {} path={path}",
                elapsed.as_secs_f64() * 1e3,
                mark.report(),
                summary(&refresh),
            );
            edited_paths.push(path);
            call += 1;
            if vmmap_every().is_some_and(|every| call % every == 0) {
                vmmap(&format!("call={call}"));
            }
        }
    }
    let mark = Mark::now();
    eprintln!("AFTER_CALLS {}", mark.report());
    if checking == "end" {
        let (compared, differing) = check(&engine, scratch, &edited_paths, None);
        eprintln!("checked compared={compared} differing={differing}");
    }
    drop(engine);
    if remove {
        fs::remove_dir_all(scratch).expect("remove the scratch copy");
    }
}

struct Claiming {
    languages: Vec<Box<dyn Language>>,
}

impl ContentVisitor for Claiming {
    fn wants(&self, path: &str) -> bool {
        self.languages.iter().any(|language| language.claims(path))
    }

    fn visit(&self, _: Content<'_>) {}
}

fn index(args: &[String]) {
    let (tree, scratch) = (Path::new(&args[0]), Path::new(&args[1]));
    let calls: usize = args[2].parse().expect("calls");
    let edit = args[3].as_str();
    let remove = scratch_tree(tree, scratch);
    let visitor = Claiming {
        languages: kartta_languages::all(),
    };
    settle();
    let mark = Mark::now();
    let started = Instant::now();
    let outcome = Index::build_with(scratch, &stamped_options(), Some(&visitor), None).expect("build");
    let mut index = outcome.index;
    eprintln!(
        "BUILD ms={:.0} entries={} errors={} {}",
        started.elapsed().as_secs_f64() * 1e3,
        index.len(),
        outcome.errors.len(),
        mark.report()
    );
    let mark = Mark::now();
    std::thread::sleep(Duration::from_secs(2));
    eprintln!("AFTER_BUILD {}", mark.report());
    let claimed: Vec<String> = index
        .entries()
        .filter(|entry| entry.kind() == kartta::EntryKind::File && visitor.wants(entry.path()))
        .map(|entry| entry.path().to_owned())
        .collect();
    let files = spread(claimed, calls);
    for (call, file) in files.iter().enumerate() {
        let (path, kind) = edited(scratch, file, edit, call);
        pause();
        let mark = Mark::now();
        let started = Instant::now();
        let refresh = index
            .refresh_paths([path.as_str()], Some(&visitor), None)
            .expect("refresh");
        let elapsed = started.elapsed();
        eprintln!(
            "CALL call={call} edit={kind} ms={:.2} {} parts={} added={} removed={} retired={} path={path}",
            elapsed.as_secs_f64() * 1e3,
            mark.report(),
            refresh.walked.len(),
            refresh.added.len(),
            refresh.removed.len(),
            refresh.retired().count(),
        );
    }
    let mark = Mark::now();
    eprintln!("AFTER_CALLS {}", mark.report());
    drop(index);
    if remove {
        fs::remove_dir_all(scratch).expect("remove the scratch copy");
    }
}

// --- ADR 3.33's series -----------------------------------------------------------------------------------------------

fn latest_paths(repo: &str, rev: &str, tree: &Path) -> Vec<String> {
    let out = std::process::Command::new("git")
        .args(["-C", repo, "log", "--name-only", "--format=", "-n", "30000", rev])
        .output()
        .expect("git log");
    let text = String::from_utf8_lossy(&out.stdout);
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    let mut listed: std::collections::HashMap<std::path::PathBuf, HashSet<String>> = std::collections::HashMap::new();
    let mut spelled_as_on_disk = |path: &str| {
        let mut dir = tree.to_path_buf();
        for part in path.split('/') {
            let names = listed.entry(dir.clone()).or_insert_with(|| {
                fs::read_dir(&dir)
                    .map(|entries| {
                        entries
                            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                            .collect()
                    })
                    .unwrap_or_default()
            });
            if !names.contains(part) {
                return false;
            }
            dir.push(part);
        }
        true
    };
    let mut miscased = 0;
    for path in text.lines().filter(|line| !line.is_empty()) {
        if !seen.insert(path.to_owned()) {
            continue;
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        if CONFIGURATIONS.contains(&name) || (name.starts_with("tsconfig") && name.ends_with(".json")) {
            continue;
        }
        if path.split('/').any(|part| part == ".git") {
            continue;
        }
        if fs::symlink_metadata(tree.join(path)).is_ok_and(|metadata| metadata.is_file()) {
            if spelled_as_on_disk(path) {
                paths.push(path.to_owned());
            } else {
                miscased += 1;
            }
        }
    }
    eprintln!(
        "{} candidate paths from the latest commits of {repo} at {rev}, {miscased} left out whose case differs on disk",
        paths.len()
    );
    paths
}

struct Edits {
    candidates: Vec<String>,
    cursor: usize,
    serial: usize,
}

impl Edits {
    fn next_batch(&mut self, root: &Path, base: usize) -> Vec<String> {
        let mut named = Vec::with_capacity(base + base / 14 + 1);
        let mut taken = 0;
        let mut misses = 0;
        while taken < base {
            let path = self.candidates[self.cursor % self.candidates.len()].clone();
            self.cursor += 1;
            let native = root.join(&path);
            if !fs::symlink_metadata(&native).is_ok_and(|metadata| metadata.is_file()) {
                misses += 1;
                assert!(misses < self.candidates.len(), "no candidate left");
                continue;
            }
            self.serial += 1;
            match taken % 14 {
                0 => fs::remove_file(&native).expect("delete"),
                7 => {
                    let (dir, name) = path
                        .rsplit_once('/')
                        .map_or(("", path.as_str()), |(dir, name)| (dir, name));
                    let (stem, ext) = name
                        .rsplit_once('.')
                        .filter(|(stem, _)| !stem.is_empty())
                        .map_or((name, String::new()), |(stem, ext)| (stem, format!(".{ext}")));
                    let file = format!("{stem}.k159c{}{ext}", self.serial);
                    let copy = if dir.is_empty() { file } else { format!("{dir}/{file}") };
                    fs::copy(&native, root.join(&copy)).expect("copy beside");
                    named.push(copy);
                }
                _ => {
                    let mut bytes = fs::read(&native).expect("read for append");
                    bytes.extend_from_slice(appended(&path, self.serial).as_bytes());
                    fs::write(&native, bytes).expect("append");
                }
            }
            named.push(path);
            taken += 1;
        }
        named
    }
}

/// The two modes of the batches of `base` paths in `round`, in the order they take.
fn modes(round: usize, base: usize) -> [&'static str; 2] {
    if (round + base / 50).is_multiple_of(2) {
        ["named", "whole"]
    } else {
        ["whole", "named"]
    }
}

/// The kinds of configuration the series edits: every one, or those LANES names.
fn lanes() -> Vec<Kind> {
    let Ok(names) = std::env::var("LANES") else {
        return Kind::ALL.to_vec();
    };
    names
        .split(',')
        .map(|name| Kind::named(name).unwrap_or_else(|| panic!("LANES names no kind {name}")))
        .collect()
}

/// The batches of a round, two for each base size, after checking that each carries a step of `kinds` at most once.
fn batches_of(bases: &[usize], kinds: &[Kind]) -> usize {
    let steps: usize = kinds.iter().map(|kind| kind.steps().len()).sum();
    let batches = bases.len() * 2;
    assert!(
        batches >= steps,
        "{steps} configuration steps need that many batches a round, {} base sizes make {batches}",
        bases.len()
    );
    batches
}

/// The steps of `kinds` the files `held` of the tree at `root` can carry, printed with the batches they land in.
fn scheduled(held: &[String], root: &Path, languages: &[(&str, &str)], rounds: usize, bases: &[usize]) -> Schedule {
    let kinds = lanes();
    let batches = batches_of(bases, &kinds);
    let (schedule, left_out) = Schedule::find(held, root, &kinds, languages);
    for (kind, reason) in &left_out {
        eprintln!("NOT EXERCISED kind={} {reason}", kind.file());
    }
    schedule.print(rounds, batches, |round, batch| {
        modes(round, bases[batch / 2])[batch % 2]
    });
    schedule
}

/// `configs <tree> <rounds> <base-size>...`: the steps `series` would carry through `tree`, with the batch each lands
/// in and the lines of its files it changes, as of the first round. Edits nothing.
fn configs(args: &[String]) {
    let tree = Path::new(&args[0]);
    let rounds: usize = args[1].parse().expect("rounds");
    let bases: Vec<usize> = args[2..].iter().map(|size| size.parse().expect("size")).collect();
    let index = Index::build(tree, &BuildOptions::default()).expect("build").index;
    let held: Vec<String> = index.entries().map(|entry| entry.path().to_owned()).collect();
    let all = kartta_languages::all();
    let languages: Vec<(&str, &str)> = all
        .iter()
        .map(|language| (language.name(), language.family()))
        .collect();
    scheduled(&held, tree, &languages, rounds, &bases).show(0);
}

fn load() -> f64 {
    let mut average = [0.0_f64];
    unsafe { libc::getloadavg(average.as_mut_ptr(), 1) };
    average[0]
}

/// What the series did with one step of one kind of configuration: its edits, those in a named batch, those that
/// reconfigured the family, and the files they resolved again.
#[derive(Default)]
struct Tally {
    edits: usize,
    named: usize,
    reconfigured: usize,
    resolved_again: usize,
}

/// What the series has found out so far: the answers it compared, those that differed, the languages a batch
/// reconfigured that its step did not name, and what each step came to.
#[derive(Default)]
struct Totals {
    compared: usize,
    differing: usize,
    unexpected: usize,
    steps: Vec<(Kind, &'static str, Tally)>,
}

impl Totals {
    /// Prints what the engine made of the step a batch carried, or what it reconfigured in a batch with none.
    fn note(&mut self, (round, batch, mode): (usize, usize, &str), applied: Option<&Applied>, refresh: &EngineRefresh) {
        let Some(applied) = applied else {
            if !refresh.reconfigured.is_empty() {
                self.unexpected += refresh.reconfigured.len();
                eprintln!(
                    "UNEXPECTED round={round} batch={batch} reconfigured={:?}",
                    refresh.reconfigured
                );
            }
            return;
        };
        let reconfigured = applied.reconfigures(&refresh.reconfigured);
        let others = applied.others(&refresh.reconfigured);
        eprintln!(
            "CONFIG round={round} batch={batch} mode={mode} kind={} step={} family={} reconfigured={reconfigured} \
             resolved_again={} others={others:?} paths={:?}",
            applied.kind.file(),
            applied.step,
            applied.family,
            refresh.resolved_again,
            applied.paths,
        );
        self.unexpected += others.len();
        let at = (self.steps.iter()).position(|(kind, step, _)| (*kind, *step) == (applied.kind, applied.step));
        let at = at.unwrap_or_else(|| {
            self.steps.push((applied.kind, applied.step, Tally::default()));
            self.steps.len() - 1
        });
        let tally = &mut self.steps[at].2;
        tally.edits += 1;
        tally.named += usize::from(mode == "named");
        tally.reconfigured += usize::from(reconfigured);
        tally.resolved_again += refresh.resolved_again;
    }

    fn compared(&mut self, (compared, differing): (usize, usize)) {
        self.compared += compared;
        self.differing += differing;
    }

    fn print(&self) {
        for (kind, step, tally) in &self.steps {
            eprintln!(
                "CONFIG_STEP kind={} step={step} edits={} named={} whole={} reconfigured={} resolved_again={}",
                kind.file(),
                tally.edits,
                tally.named,
                tally.edits - tally.named,
                tally.reconfigured,
                tally.resolved_again
            );
        }
        eprintln!("unexpected_reconfigured={}", self.unexpected);
        eprintln!("checked compared={} differing={}", self.compared, self.differing);
    }
}

fn series(args: &[String]) {
    let (repo, rev, tree, scratch) = (&args[0], &args[1], Path::new(&args[2]), Path::new(&args[3]));
    let rounds: usize = args[4].parse().expect("rounds");
    let checking = args[5].as_str();
    assert!(
        matches!(checking, "every" | "end" | "none"),
        "checking is every, end or none, not {checking}"
    );
    let bases: Vec<usize> = args[6..].iter().map(|size| size.parse().expect("size")).collect();
    let batches = batches_of(&bases, &lanes());
    copy_tree(tree, scratch);
    let candidates = latest_paths(repo, rev, scratch);
    settle();
    let mut engine = stamped(scratch);
    let languages: Vec<(&str, &str)> = engine.languages().collect();
    let held: Vec<String> = engine.index().entries().map(|entry| entry.path().to_owned()).collect();
    let schedule = scheduled(&held, scratch, &languages, rounds, &bases);
    let mut edits = Edits {
        candidates,
        cursor: 0,
        serial: 0,
    };
    let mut totals = Totals::default();
    for round in 0..rounds {
        for (at, &base) in bases.iter().enumerate() {
            for (slot, mode) in modes(round, base).into_iter().enumerate() {
                let batch = at * 2 + slot;
                let mut named = edits.next_batch(scratch, base);
                let applied = schedule.apply(scratch, round, batch, batches);
                named.extend(applied.iter().flat_map(|applied| applied.paths.iter().cloned()));
                settle();
                let (elapsed, refresh) = timed(&mut engine, (mode == "named").then_some(named.as_slice()));
                eprintln!(
                    "round={round} batch={batch} base={base} paths={} mode={mode} ms={:.1} load={:.1} {}",
                    named.len(),
                    elapsed.as_secs_f64() * 1e3,
                    load(),
                    summary(&refresh)
                );
                totals.note((round, batch, mode), applied.as_ref(), &refresh);
                if checking == "every" {
                    let focus = applied.as_ref().map(|applied| applied.family.as_str());
                    let checked = check(&engine, scratch, &named, focus);
                    eprintln!("check compared={} differing={}", checked.0, checked.1);
                    totals.compared(checked);
                }
            }
        }
    }
    if checking == "end" {
        totals.compared(check(&engine, scratch, &[], None));
    }
    totals.print();
    drop(engine);
    fs::remove_dir_all(scratch).expect("remove the scratch copy");
    if totals.differing > 0 {
        std::process::exit(1);
    }
}

/// The files of `engine`'s graphs, those of the family `family` names alone when it names one.
fn held_files(engine: &Engine, family: Option<&str>) -> Vec<String> {
    engine
        .index()
        .entries()
        .filter(|entry| entry.kind() == kartta::EntryKind::File)
        .map(|entry| entry.path().to_owned())
        .filter(|path| {
            engine
                .graph_of(path)
                .is_some_and(|(own, graph)| family.is_none_or(|family| own == family) && graph.outline(path).is_some())
        })
        .collect()
}

fn sampled(held: Vec<String>, count: usize) -> Vec<String> {
    if held.len() <= count {
        return held;
    }
    (0..count).map(|at| held[at * held.len() / count].clone()).collect()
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
        answers.push((
            format!("dependents {path}"),
            format!("{:#?}", graph.dependents(path, 3, 100)),
        ));
        let callables = outline
            .iter()
            .filter(|definition| matches!(definition.kind, SymbolKind::Function | SymbolKind::Method))
            .take(3);
        for definition in callables {
            answers.push((
                format!("callers {path} {}", definition.qualified_name),
                format!("{:#?}", graph.callers(definition.qualified_name, Limits::new(1))),
            ));
        }
    }
    answers
}

/// How many files of the family a batch's configuration step edited a check samples beyond its 300 of every family.
const FOCUSED_FILES: usize = 600;

/// Compares the engine with a fresh build of the tree and answers (compared, differing). The files compared are 300
/// spread over the tree, `edited`, and, for a `focus` family, `FOCUSED_FILES` of its own.
fn check(engine: &Engine, root: &Path, edited: &[String], focus: Option<&str>) -> (usize, usize) {
    let built = fresh(root);
    let mut files = sampled(held_files(&built, None), 300);
    if focus.is_some() {
        files.extend(sampled(held_files(&built, focus), FOCUSED_FILES));
    }
    files.extend(edited.iter().filter(|path| root.join(path).is_file()).cloned());
    files.sort_unstable();
    files.dedup();
    let expected = answers_of(&built, &files);
    let got = answers_of(engine, &files);
    let mut differing = expected.len().abs_diff(got.len());
    for ((key, want), (_, have)) in expected.iter().zip(&got) {
        if want != have {
            differing += 1;
            if differing <= 3 {
                eprintln!("DIFFERS {key}\n--- fresh\n{want}\n--- refreshed\n{have}");
            }
        }
    }
    (expected.len(), differing)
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

fn timed(engine: &mut Engine, named: Option<&[String]>) -> (Duration, EngineRefresh) {
    let started = Instant::now();
    let refresh = match named {
        Some(paths) => engine.refresh_paths(paths.iter().map(String::as_str), None),
        None => engine.refresh(None),
    }
    .expect("refresh");
    (started.elapsed(), refresh)
}
