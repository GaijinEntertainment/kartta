// Rust std with no C of its own: a thread, a filesystem call and a caught panic behind one export, so the MSVC
// target's std objects meet MinGW's linker without any MSVC-compiled C in the way.
use std::panic::catch_unwind;

#[no_mangle]
pub extern "C" fn probe_call(n: i32) -> i32 {
    let outcome = catch_unwind(|| {
        let joined = std::thread::spawn(move || {
            if n < 0 {
                panic!("negative");
            }
            n + 1
        })
        .join();
        let listed = std::fs::read_dir(".").map(|entries| entries.count() as i32).unwrap_or(-1);
        match joined {
            Ok(value) => value + listed.min(0),
            Err(_) => -100,
        }
    });
    outcome.unwrap_or(-200)
}
