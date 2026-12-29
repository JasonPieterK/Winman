//! The counters Windows keeps for every process, read in one call without
//! opening any of them. This is the list `NtQuerySystemInformation` gives.

use std::collections::HashMap;

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS};
use windows::Win32::Foundation::{STATUS_INFO_LENGTH_MISMATCH, UNICODE_STRING};

use crate::procs::Counters;

/// `SystemProcessInformation`.
const PROCESSES: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(5);

#[repr(C)]
struct Process {
    next: u32,
    threads: u32,
    private_working_set: i64,
    hard_faults: u32,
    peak_threads: u32,
    cycles: u64,
    created: i64,
    user_time: i64,
    kernel_time: i64,
    name: UNICODE_STRING,
    base_priority: i32,
    id: usize,
    parent: usize,
    handles: u32,
    session: u32,
    key: usize,
    peak_virtual: usize,
    virtual_size: usize,
    faults: u32,
    peak_working_set: usize,
    working_set: usize,
    peak_paged_pool: usize,
    paged_pool: usize,
    peak_nonpaged_pool: usize,
    nonpaged_pool: usize,
    pagefile: usize,
    peak_pagefile: usize,
    private_pages: usize,
    read_ops: i64,
    write_ops: i64,
    other_ops: i64,
    read_bytes: i64,
    write_bytes: i64,
    other_bytes: i64,
}

#[repr(C)]
struct Thread {
    kernel_time: i64,
    user_time: i64,
    created: i64,
    wait_time: u32,
    start: usize,
    process: usize,
    thread: usize,
    priority: i32,
    base_priority: i32,
    switches: u32,
    state: u32,
    wait_reason: u32,
}

/// Waiting, and the reason is that it was suspended.
const WAITING: u32 = 5;
const SUSPENDED: u32 = 5;

/// Every process's counters by its id. Empty if Windows refuses.
pub fn all() -> HashMap<u32, Counters> {
    let mut length = 1usize << 20;
    for _ in 0..12 {
        // u64 keeps the records aligned.
        let mut buffer = vec![0u64; length / 8];
        let mut needed = 0u32;
        // SAFETY: the buffer is as long as the size given.
        let status = unsafe {
            NtQuerySystemInformation(
                PROCESSES,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 8) as u32,
                &mut needed,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            length = (needed as usize).max(length) + (1 << 16);
            continue;
        }
        if status.is_err() {
            break;
        }
        return walk(&buffer);
    }
    HashMap::new()
}

fn walk(buffer: &[u64]) -> HashMap<u32, Counters> {
    let bytes = buffer.len() * 8;
    let base = buffer.as_ptr().cast::<u8>();
    let mut found = HashMap::new();
    let mut at = 0;
    while at + size_of::<Process>() <= bytes {
        // SAFETY: a whole record lies at `at`, which Windows keeps aligned.
        let record = unsafe { &*base.add(at).cast::<Process>() };
        let first = at + size_of::<Process>();
        let count = (record.threads as usize).min((bytes - first) / size_of::<Thread>());
        // SAFETY: the threads follow their process inside the buffer.
        let threads =
            unsafe { std::slice::from_raw_parts(base.add(first).cast::<Thread>(), count) };
        let positive = |v: i64| v.max(0) as u64;
        found.insert(
            record.id as u32,
            Counters {
                // Ticks are 100 nanoseconds.
                user_time: positive(record.user_time) / 10_000,
                switches: threads.iter().map(|t| u64::from(t.switches)).sum(),
                virtual_size: record.virtual_size as u64,
                commit: record.private_pages as u64,
                shared: (record.working_set as u64)
                    .saturating_sub(positive(record.private_working_set)),
                paged_pool: record.paged_pool as u64,
                nonpaged_pool: record.nonpaged_pool as u64,
                hard_faults: record.hard_faults,
                read_ops: positive(record.read_ops),
                write_ops: positive(record.write_ops),
                other_ops: positive(record.other_ops),
                other_bytes: positive(record.other_bytes),
                peak_threads: record.peak_threads,
                suspended: !threads.is_empty()
                    && threads
                        .iter()
                        .all(|t| t.state == WAITING && t.wait_reason == SUSPENDED),
            },
        );
        if record.next == 0 {
            break;
        }
        at += record.next as usize;
    }
    found
}
