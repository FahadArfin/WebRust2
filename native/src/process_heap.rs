// SPDX-License-Identifier: MPL-2.0

use std::ffi::{c_char, c_void};
use std::ptr::NonNull;
use std::time::Instant;

use serde_json::{Value, json};

const HEAP_OPTIMIZE_RESOURCES: i32 = 3;
const HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION: u32 = 1;

#[repr(C)]
#[derive(Default)]
struct Summary {
    cb: u32,
    allocated: usize,
    committed: usize,
    reserved: usize,
    max_reserve: usize,
}

#[repr(C)]
struct OptimizeResourcesInformation {
    version: u32,
    flags: u32,
}

type HeapSummary = unsafe extern "system" fn(*mut c_void, u32, *mut Summary) -> i32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetProcessHeap() -> *mut c_void;
    fn GetModuleHandleA(name: *const c_char) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    fn GetLastError() -> u32;
    fn HeapSetInformation(
        heap: *mut c_void,
        class: i32,
        information: *mut c_void,
        length: usize,
    ) -> i32;
}

fn summary_function() -> Option<HeapSummary> {
    // SAFETY: Kernel32 stays loaded for the life of the process. The static
    // names are NUL-terminated, and HeapSummary has this signature in heapapi.h.
    unsafe {
        let module = NonNull::new(GetModuleHandleA(c"kernel32.dll".as_ptr()))?;
        let address = NonNull::new(GetProcAddress(module.as_ptr(), c"HeapSummary".as_ptr()))?;
        Some(std::mem::transmute::<*mut c_void, HeapSummary>(
            address.as_ptr(),
        ))
    }
}

fn read_summary(heap: NonNull<c_void>, function: HeapSummary) -> Option<Summary> {
    let mut summary = Summary {
        cb: size_of::<Summary>() as u32,
        ..Summary::default()
    };
    // SAFETY: The heap is the current process default heap and the structure
    // has the layout and size required by HeapSummary.
    (unsafe { function(heap.as_ptr(), 0, &mut summary) } != 0).then_some(summary)
}

pub fn summary() -> Option<Value> {
    // SAFETY: Obtaining the current process default heap requires no arguments.
    let heap = NonNull::new(unsafe { GetProcessHeap() })?;
    let summary = read_summary(heap, summary_function()?)?;
    Some(json!({
        "allocated": summary.allocated,
        "committed": summary.committed,
        "reserved": summary.reserved,
    }))
}

pub fn optimize() -> Value {
    // SAFETY: Obtaining the current process default heap requires no arguments.
    let Some(heap) = NonNull::new(unsafe { GetProcessHeap() }) else {
        // SAFETY: Read the calling thread's last error immediately on failure.
        let error = unsafe { GetLastError() };
        return json!({
            "event": "heapOptimization",
            "status": "heap_unavailable",
            "apiSuccess": null,
            "win32Error": error,
        });
    };
    let summary = summary_function();
    let before = summary.and_then(|function| read_summary(heap, function));
    let mut information = OptimizeResourcesInformation {
        version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION,
        flags: 0,
    };
    let started = Instant::now();
    // SAFETY: Pass only the non-null process default heap and the documented
    // versioned buffer. Passing a null heap would target all process heaps.
    let (succeeded, error) = unsafe {
        let result = HeapSetInformation(
            heap.as_ptr(),
            HEAP_OPTIMIZE_RESOURCES,
            std::ptr::from_mut(&mut information).cast(),
            size_of::<OptimizeResourcesInformation>(),
        );
        (result != 0, (result == 0).then(|| GetLastError()))
    };
    let duration = started.elapsed();
    let after = summary.and_then(|function| read_summary(heap, function));
    json!({
        "event": "heapOptimization",
        "status": "complete",
        "apiSuccess": succeeded,
        "win32Error": error,
        "durationMicros": duration.as_micros() as u64,
        "committedBytesBefore": before.map(|summary| summary.committed),
        "committedBytesAfter": after.map(|summary| summary.committed),
    })
}
