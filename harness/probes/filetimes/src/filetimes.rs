//! Times each file's extraction during a real walk: the visitor sees the files, reads and threads a build does, and
//! runs what `kartta::extracting` runs per file, with no graph after it.
//!
//! usage: filetimes <root> <out.tsv> <threads> [languages=all] [skip-file]
//! out.tsv: language, bytes, extract wall us, extract thread-CPU us, encode us, encoded bytes, path; one row per file,
//! written as each ends. stderr: `SLOW <wall s> <bytes> <language> <path>` every 15 s per file past 15 s, and a
//! summary.
//! A path a skip-file lists, one per line, is not extracted, and gets a row of -1.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use kartta_fs::{BuildOptions, Content, ContentVisitor, Index, IgnoreSources};
use kartta_lang::Language;

const SLOW: Duration = Duration::from_secs(15);

struct Running {
    started: Instant,
    bytes: usize,
    language: String,
    path: String,
}

struct Timer {
    languages: Vec<Box<dyn Language>>,
    names: Vec<String>,
    skip: HashSet<String>,
    running: Mutex<HashMap<ThreadId, Running>>,
    rows: Mutex<BufWriter<File>>,
    files: AtomicUsize,
}

/// In steps of the system's clock tick, 15.6 ms by default.
#[cfg(windows)]
fn thread_cpu_us() -> i64 {
    use std::ffi::c_void;

    unsafe extern "system" {
        safe fn GetCurrentThread() -> *mut c_void;
        fn GetThreadTimes(
            thread: *mut c_void,
            created: *mut i64,
            exited: *mut i64,
            kernel: *mut i64,
            user: *mut i64,
        ) -> i32;
    }

    let (mut created, mut exited, mut kernel, mut user) = (0, 0, 0, 0);
    // SAFETY: each out-pointer is valid for the call, and an `i64` holds the two words of a `FILETIME`.
    let read = unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    };
    assert!(read != 0, "GetThreadTimes: {}", std::io::Error::last_os_error());
    (kernel + user) / 10
}

#[cfg(not(windows))]
fn thread_cpu_us() -> i64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid out-pointer for the call.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut now) };
    now.tv_sec * 1_000_000 + now.tv_nsec / 1_000
}

impl ContentVisitor for Timer {
    fn wants(&self, path: &str) -> bool {
        self.languages.iter().any(|language| language.claims(path))
    }

    fn visit(&self, content: Content<'_>) {
        let path = content.path();
        let Some(at) = self.languages.iter().position(|language| language.claims(path)) else {
            return;
        };
        let name = &self.names[at];
        let bytes = content.bytes().len();
        if self.skip.contains(path) {
            let mut rows = self.rows.lock().expect("rows");
            writeln!(rows, "{name}\t{bytes}\t-1\t-1\t-1\t-1\t{path}").expect("row");
            return;
        }
        let thread = std::thread::current().id();
        self.running.lock().expect("running").insert(
            thread,
            Running {
                started: Instant::now(),
                bytes,
                language: name.clone(),
                path: path.to_owned(),
            },
        );
        let started = Instant::now();
        let cpu = thread_cpu_us();
        let raw = self.languages[at].extract(content.bytes());
        let cpu = thread_cpu_us() - cpu;
        let extracted = started.elapsed();
        let mut encoded = Vec::new();
        let started = Instant::now();
        raw.encode(&mut encoded);
        let encoding = started.elapsed();
        drop(raw);
        self.running.lock().expect("running").remove(&thread);
        self.files.fetch_add(1, Ordering::Relaxed);
        let mut rows = self.rows.lock().expect("rows");
        writeln!(
            rows,
            "{name}\t{bytes}\t{}\t{cpu}\t{}\t{}\t{path}",
            extracted.as_micros(),
            encoding.as_micros(),
            encoded.len(),
        )
        .expect("row");
        if extracted > Duration::from_secs(1) {
            rows.flush().expect("flush");
        }
    }
}

fn main() {
    let usage = "usage: filetimes <root> <out.tsv> <threads> [languages=all] [skip-file]";
    let mut args = std::env::args().skip(1);
    let root = args.next().expect(usage);
    let out = args.next().expect(usage);
    let threads: NonZeroUsize = args.next().expect(usage).parse().expect("a thread count");
    let languages = match args.next().filter(|names| names != "all") {
        Some(names) => kartta_languages::select(names.split(',')).expect("known languages"),
        None => kartta_languages::all(),
    };
    let skip = args.next().map_or_else(HashSet::new, |list| {
        std::fs::read_to_string(list)
            .expect("skip file")
            .lines()
            .map(str::to_owned)
            .collect()
    });
    let names = languages.iter().map(|language| language.name().to_owned()).collect();
    let timer = Timer {
        languages,
        names,
        skip,
        running: Mutex::new(HashMap::new()),
        rows: Mutex::new(BufWriter::new(File::create(&out).expect("out"))),
        files: AtomicUsize::new(0),
    };

    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    options.threads = Some(threads);
    let done = AtomicBool::new(false);
    let started = Instant::now();
    let outcome = std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut last = Instant::now();
            while !done.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(1));
                if last.elapsed() < SLOW {
                    continue;
                }
                last = Instant::now();
                eprintln!(
                    "TICK {:.0}s files={}",
                    started.elapsed().as_secs_f64(),
                    timer.files.load(Ordering::Relaxed)
                );
                for running in timer.running.lock().expect("running").values() {
                    let held = running.started.elapsed();
                    if held >= SLOW {
                        eprintln!(
                            "SLOW {:.0} {} {} {}",
                            held.as_secs_f64(),
                            running.bytes,
                            running.language,
                            running.path
                        );
                    }
                }
            }
        });
        let outcome = Index::build_with(Path::new(&root), &options, Some(&timer), None);
        done.store(true, Ordering::Relaxed);
        outcome
    });
    let outcome = outcome.expect("build");
    timer.rows.lock().expect("rows").flush().expect("flush");
    eprintln!(
        "DONE {:.1}s files={} errors={}",
        started.elapsed().as_secs_f64(),
        timer.files.load(Ordering::Relaxed),
        outcome.errors.len()
    );
    std::process::exit(0);
}
