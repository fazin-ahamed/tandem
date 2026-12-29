// SPDX-License-Identifier: AGPL-3.0-only
//! Keeps a full replay's memory from staying with the process.
//!
//! Replaying a long history needs hundreds of megabytes for a few seconds. By default glibc gives every thread its own
//! share, keeps what is freed for that thread, and learns to keep ever larger blocks. An hour later the next replay
//! ran on another thread and came on top of it. On the 2 GB host the service passed its memory limit within a day,
//! was throttled, and stopped answering while still running. docs/nest-capacity.md has the measurements.

/// Call first thing in `main`, before any other thread exists.
pub fn set_up() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: mallopt takes plain numbers. A setting glibc refuses is left at its default.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        // Setting these also stops glibc from raising them by itself. Large blocks go back as soon as they are freed.
        libc::mallopt(libc::M_MMAP_THRESHOLD, 256 * 1024);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 1024 * 1024);
    }
}

/// Returns what was freed to the system. Takes milliseconds, so call it after a full replay and off the async threads.
pub fn give_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim takes no pointers and may be called from any thread at any time.
    unsafe {
        libc::malloc_trim(0);
    }
}
