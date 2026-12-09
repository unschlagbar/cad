//! What the budget run asks of the process and the build, outside the app.

use std::process::Command;

/// The crate root, where git runs and the history is kept.
pub const MANIFEST_DIR: &str = env!("CARGO_MANIFEST_DIR");

/// The running executable's size in bytes.
pub fn program_size() -> Option<u64> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.metadata().ok()?.len())
}

/// The private working set in bytes: Task Manager's "Memory". The plain
/// working set also counts driver pages shared with every process that uses
/// the GPU.
#[cfg(windows)]
pub fn private_working_set() -> Option<u64> {
    use windows_sys::Win32::System::{
        ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        },
        Threading::GetCurrentProcess,
    };

    /// `PROCESS_MEMORY_COUNTERS_EX2`, which windows-sys 0.52 lacks.
    #[repr(C)]
    struct CountersEx2 {
        ex: PROCESS_MEMORY_COUNTERS_EX,
        private_working_set_size: u64,
        shared_commit_usage: u64,
    }

    // SAFETY: plain C structs of integers, for which all zeros is valid.
    let mut counters: CountersEx2 = unsafe { std::mem::zeroed() };
    let size = size_of::<CountersEx2>() as u32;
    counters.ex.cb = size;
    // SAFETY: the pointer is valid for `size` bytes, and `cb` tells the call
    // which struct it fills.
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
            size,
        )
    };
    (ok != 0).then_some(counters.private_working_set_size)
}

#[cfg(not(windows))]
pub fn private_working_set() -> Option<u64> {
    None
}

/// The checked-out commit, with "-dirty" for uncommitted changes.
pub fn commit() -> Option<String> {
    let output = Command::new("git")
        .args(["-C", MANIFEST_DIR, "describe", "--always", "--dirty"])
        .output()
        .ok()?;
    let commit = String::from_utf8(output.stdout).ok()?;
    output.status.success().then(|| commit.trim().to_string())
}
