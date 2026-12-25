//! Giving freed memory back to the system.
//!
//! glibc keeps what a burst of work freed (a folder scan, a JSON parse, a TLS handshake) in its
//! arenas, so resident memory stays at the peak. `malloc_trim` returns those pages. The engine
//! calls this after every burst; it costs microseconds on a small heap. Elsewhere only the compiled
//! name patterns are freed.

/// Drops this thread's compiled name patterns and returns freed heap pages to the OS (glibc only).
pub fn release_unused() {
    crate::pattern::release();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: `malloc_trim` takes no pointers and is safe to call from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Drops the page-table entries of the executable code (read-only, executable, file-backed
/// private mappings: nothing in them is ever modified, so no data is lost). The pages stay in the
/// page cache and come back as cheap minor faults, so code that ran once (startup, a sync) stops
/// counting towards resident memory. The UI does the same before each frame. Linux only.
pub fn release_code() {
    #[cfg(target_os = "linux")]
    {
        let Ok(maps) = std::fs::read_to_string("/proc/self/maps") else { return };
        for line in maps.lines() {
            let mut f = line.split_ascii_whitespace();
            let (Some(range), Some(perms)) = (f.next(), f.next()) else { continue };
            if perms != "r-xp" || !f.nth(3).is_some_and(|p| p.starts_with('/')) {
                continue;
            }
            let Some((a, b)) = range.split_once('-') else { continue };
            let (Ok(a), Ok(b)) = (usize::from_str_radix(a, 16), usize::from_str_radix(b, 16)) else { continue };
            // SAFETY: MADV_DONTNEED on a clean, file-backed, read-only mapping only drops page
            // table entries; the next access maps the page again from the page cache.
            unsafe {
                libc::madvise(a as *mut libc::c_void, b - a, libc::MADV_DONTNEED);
            }
        }
    }
}

/// Runs `work` on a thread that ends with it, and waits for the result.
///
/// glibc keeps small freed blocks in a list per thread, for its next allocations. Those left by a
/// scan or a JSON parse are spread over the whole heap, and each one keeps its page: with a list
/// of 400 shows, 2 MB stayed resident for 0.4 MB in use, whatever `malloc_trim` did. The lists are
/// emptied when their thread ends, so a trim after a burst gets nearly all of it back. The thread
/// costs about 50 microseconds. Elsewhere `work` runs on the calling thread.
pub(crate) fn burst<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let mut work = Some(work);
        let done = std::thread::scope(|s| {
            let run = || work.take().map(|work| work());
            let thread = std::thread::Builder::new().name("tana-engine".into()).stack_size(THREAD_STACK).spawn_scoped(s, run);
            thread.ok().and_then(|t| t.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
        });
        match (done, work) {
            (Some(result), _) => result,
            // No thread to be had: do it here.
            (None, Some(work)) => work(),
            (None, None) => unreachable!("the work ran and gave its result"),
        }
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    work()
}

/// Stack for the threads tana starts: they walk folders, parse JSON and run TLS, none of which
/// needs the 2 MiB default (the pages are only reserved, but a smaller stack caps a runaway).
pub const THREAD_STACK: usize = 1024 * 1024;
