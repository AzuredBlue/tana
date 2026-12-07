//! Cold-start readahead (Linux). A constructor that runs before `main` and asks the kernel to
//! start reading, in the background, the files the first frame will fault in: the executable
//! itself (one big sequential read instead of many small page-fault reads) and the libraries
//! winit and softbuffer `dlopen` a few milliseconds later. `posix_fadvise(WILLNEED)` only queues
//! the I/O: it never blocks, and on a warm cache it costs a few microseconds. Measured: the
//! cold first frame is 0.7 ms faster (median, 40 runs, binary and libs evicted).

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::CStr;

    const LIBS: &[&CStr] = &[
        c"/usr/lib/libwayland-client.so.0",
        c"/usr/lib/libffi.so.8",
        c"/usr/lib/libxkbcommon.so.0",
        c"/usr/lib/x86_64-linux-gnu/libwayland-client.so.0",
        c"/usr/lib/x86_64-linux-gnu/libffi.so.8",
        c"/usr/lib/x86_64-linux-gnu/libxkbcommon.so.0",
    ];

    /// Queues readahead for the whole file, ignoring every error.
    unsafe fn will_need(path: &CStr) {
        unsafe {
            let fd = libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC);
            if fd >= 0 {
                libc::posix_fadvise(fd, 0, 0, libc::POSIX_FADV_WILLNEED);
                libc::close(fd);
            }
        }
    }

    extern "C" fn init() {
        unsafe {
            will_need(c"/proc/self/exe");
            for lib in LIBS {
                will_need(lib);
            }
        }
    }

    #[used]
    #[unsafe(link_section = ".init_array")]
    static INIT: extern "C" fn() = init;
}
