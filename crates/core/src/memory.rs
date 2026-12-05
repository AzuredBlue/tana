//! Giving freed memory back to the system.
//!
//! glibc keeps what a burst of work freed (a folder scan, a JSON parse, a TLS handshake) in its
//! arenas, so resident memory stays at the peak. `malloc_trim` returns those pages. The engine
//! calls this after every burst; it costs microseconds on a small heap. A no-op elsewhere.

/// Returns freed heap pages to the OS (glibc only).
pub fn release_unused() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: `malloc_trim` takes no pointers and is safe to call from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Stack for the threads tana starts: they walk folders, parse JSON and run TLS, none of which
/// needs the 2 MiB default (the pages are only reserved, but a smaller stack caps a runaway).
pub const THREAD_STACK: usize = 1024 * 1024;
