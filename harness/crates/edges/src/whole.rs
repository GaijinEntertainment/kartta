//! Whole refreshes of a followed engine (#341): builds a stamped engine over every language, waits out the stamps'
//! two seconds, then times `rounds` calls of `Engine::refresh` on the unchanged tree.
//!
//! usage: whole <root> <rounds>
//! stderr: `BUILD` once, then per round `WHOLE round= ms= reconfigured= extracted= resolved_again= dropped=` with the
//! heap's peak above what the call started with, the heap live after it and the footprint after it; `UPTIME` around.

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

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use kartta::{BuildOptions, Engine};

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

fn uptime() -> String {
    let out = Command::new("uptime").output().expect("uptime");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn mib(bytes: isize) -> f64 {
    bytes as f64 / MIB
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [root, rounds] = args.as_slice() else {
        panic!("usage: whole <root> <rounds>");
    };
    let rounds: usize = rounds.parse().expect("rounds");
    eprintln!("UPTIME start {}", uptime());

    let mut options = BuildOptions::default();
    options.stamps = true;
    let started = Instant::now();
    let outcome = Engine::build(Path::new(root), &options, kartta_languages::all(), None).expect("build");
    let mut engine = outcome.engine;
    let (now, peak) = footprint();
    eprintln!(
        "BUILD ms={:.0} entries={} errors={} heap_live={:.1}MiB heap_peak={:.1}MiB footprint={:.1}MiB \
         footprint_peak={:.1}MiB",
        started.elapsed().as_secs_f64() * 1e3,
        engine.index().len(),
        outcome.errors.len(),
        mib(LIVE.load(Ordering::Relaxed)),
        mib(PEAK.load(Ordering::Relaxed)),
        now as f64 / MIB,
        peak as f64 / MIB,
    );
    std::thread::sleep(Duration::from_millis(2100));

    for round in 0..rounds {
        let before = LIVE.load(Ordering::Relaxed);
        PEAK.store(before, Ordering::Relaxed);
        let started = Instant::now();
        let refresh = engine.refresh(None).expect("refresh");
        let ms = started.elapsed().as_secs_f64() * 1e3;
        let peak = PEAK.load(Ordering::Relaxed);
        let reconfigured = refresh.reconfigured.join(",");
        let (extracted, resolved_again, dropped) = (refresh.extracted, refresh.resolved_again, refresh.dropped.shown());
        drop(refresh);
        let (now, _) = footprint();
        eprintln!(
            "WHOLE round={round} ms={ms:.1} reconfigured={reconfigured} extracted={extracted} \
             resolved_again={resolved_again} dropped={dropped} heap_transient={:.1}MiB heap_live={:.1}MiB \
             footprint={:.1}MiB",
            mib(peak - before),
            mib(LIVE.load(Ordering::Relaxed)),
            now as f64 / MIB,
        );
    }
    eprintln!("UPTIME end {}", uptime());
}
