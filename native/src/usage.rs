// SPDX-License-Identifier: MPL-2.0

use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::System::{
    Performance::{
        PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_LARGE,
        PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery,
        PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
    },
    ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX, PROCESS_MEMORY_COUNTERS_EX2,
    },
    Threading::GetCurrentProcess,
};

const MAX_SAMPLE_AGE: Duration = Duration::from_secs(4);
const MIB: u64 = 1024 * 1024;

pub struct Usage {
    request: SyncSender<()>,
    latest: Arc<Mutex<Option<Sample>>>,
}

impl Usage {
    pub fn start() -> Self {
        let (request, incoming) = sync_channel(1);
        let latest = Arc::new(Mutex::new(None));
        let output = Arc::downgrade(&latest);
        let _ = thread::Builder::new()
            .name("webrust2-usage".into())
            .spawn(move || {
                let prefix = format!("pid_{}_luid_", std::process::id())
                    .encode_utf16()
                    .collect::<Vec<_>>();
                let mut gpu = None;
                while incoming.recv().is_ok() && output.strong_count() != 0 {
                    let at = Instant::now();
                    let (private_ram, commit) = process_memory();
                    if gpu.is_none() {
                        gpu = GpuQuery::open();
                    }
                    let gpu_memory = gpu.as_ref().and_then(|query| query.sample(&prefix));
                    if gpu_memory.is_none() {
                        gpu = None;
                    }
                    let (dedicated_gpu, shared_gpu) = gpu_memory.unwrap_or_default();
                    let Some(output) = output.upgrade() else {
                        break;
                    };
                    let Ok(mut latest) = output.lock() else {
                        break;
                    };
                    *latest = Some(Sample {
                        at,
                        reading: Reading {
                            private_ram,
                            commit,
                            dedicated_gpu,
                            shared_gpu,
                        },
                    });
                }
            });
        Self { request, latest }
    }

    pub fn title(&mut self) -> String {
        let reading = self
            .latest
            .try_lock()
            .ok()
            .and_then(|latest| latest.as_ref().and_then(Sample::fresh_reading))
            .unwrap_or_default();
        let _ = self.request.try_send(());
        reading.title()
    }
}

struct Sample {
    at: Instant,
    reading: Reading,
}

impl Sample {
    fn fresh_reading(&self) -> Option<Reading> {
        (self.at.elapsed() < MAX_SAMPLE_AGE).then_some(self.reading)
    }
}

#[derive(Clone, Copy, Default)]
struct Reading {
    private_ram: Option<u64>,
    commit: Option<u64>,
    dedicated_gpu: Option<u64>,
    shared_gpu: Option<u64>,
}

impl Reading {
    fn title(&self) -> String {
        fn mib(bytes: Option<u64>) -> String {
            bytes.map_or_else(|| "—".into(), |bytes| format!("{} MiB", bytes / MIB))
        }
        format!(
            "WebRust2 • Private RAM {} · Commit {} · VRAM {} · Shared GPU {}",
            mib(self.private_ram),
            mib(self.commit),
            mib(self.dedicated_gpu),
            mib(self.shared_gpu),
        )
    }
}

fn process_memory() -> (Option<u64>, Option<u64>) {
    let process = unsafe { GetCurrentProcess() };
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size,
        PrivateWorkingSetSize: usize::MAX,
        ..Default::default()
    };
    if unsafe { K32GetProcessMemoryInfo(process, (&raw mut counters).cast(), size) } != 0
        && counters.cb == size
    {
        let private = (counters.PrivateWorkingSetSize != usize::MAX)
            .then_some(counters.PrivateWorkingSetSize as u64);
        return (private, Some(counters.PrivateUsage as u64));
    }

    // Older versions can still report private commit through the EX prefix.
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size,
        ..Default::default()
    };
    let available = unsafe { K32GetProcessMemoryInfo(process, (&raw mut counters).cast(), size) }
        != 0
        && counters.cb == size;
    (None, available.then_some(counters.PrivateUsage as u64))
}

struct GpuQuery {
    query: PDH_HQUERY,
    dedicated: PDH_HCOUNTER,
    shared: PDH_HCOUNTER,
}

impl GpuQuery {
    fn open() -> Option<Self> {
        let mut query = null_mut();
        if unsafe { PdhOpenQueryW(null(), 0, &mut query) } != 0 {
            return None;
        }
        let counter = |path: &str| {
            let path = path.encode_utf16().chain([0]).collect::<Vec<_>>();
            let mut handle = null_mut();
            if unsafe { PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut handle) } == 0 {
                handle
            } else {
                null_mut()
            }
        };
        Some(Self {
            query,
            dedicated: counter(r"\GPU Process Memory(*)\Dedicated Usage"),
            shared: counter(r"\GPU Process Memory(*)\Shared Usage"),
        })
    }

    fn sample(&self, prefix: &[u16]) -> Option<(Option<u64>, Option<u64>)> {
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        Some((
            read_counter(self.dedicated, prefix),
            read_counter(self.shared, prefix),
        ))
    }
}

impl Drop for GpuQuery {
    fn drop(&mut self) {
        // Closing the query releases both counter handles.
        unsafe { PdhCloseQuery(self.query) };
    }
}

fn read_counter(counter: PDH_HCOUNTER, prefix: &[u16]) -> Option<u64> {
    if counter.is_null() {
        return None;
    }
    // PDH_FMT_NOSCALE from pdh.h keeps the formatted values in bytes.
    const FORMAT: u32 = PDH_FMT_LARGE | 0x1000;
    const MAX_BUFFER: u32 = 16 * 1024 * 1024;
    type Item = PDH_FMT_COUNTERVALUE_ITEM_W;
    let mut bytes = 0;
    let mut count = 0;
    // The aligned buffer holds the items and their nul-terminated UTF-16 names.
    unsafe {
        if PdhGetFormattedCounterArrayW(counter, FORMAT, &mut bytes, &mut count, null_mut())
            != PDH_MORE_DATA
            || bytes == 0
            || bytes > MAX_BUFFER
        {
            return None;
        }
        let mut items = vec![Item::default(); (bytes as usize).div_ceil(size_of::<Item>())];
        if PdhGetFormattedCounterArrayW(counter, FORMAT, &mut bytes, &mut count, items.as_mut_ptr())
            != 0
        {
            return None;
        }
        let mut total = None;
        for item in items.get(..count as usize)? {
            if !matches_process(item.szName, prefix) {
                continue;
            }
            if !matches!(
                item.FmtValue.CStatus,
                PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
            ) {
                return None;
            }
            let bytes = u64::try_from(item.FmtValue.Anonymous.largeValue).ok()?;
            total = Some(total.unwrap_or(0_u64).checked_add(bytes)?);
        }
        total
    }
}

// A non-null name must point to a nul-terminated UTF-16 string. The prefix
// contains no nul, so a shorter name stops matching at its terminator.
unsafe fn matches_process(name: *const u16, prefix: &[u16]) -> bool {
    !name.is_null()
        && prefix
            .iter()
            .enumerate()
            .all(|(index, &unit)| unsafe { *name.add(index) == unit })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_pid_matches_across_adapters() {
        let prefix = "pid_42_luid_".encode_utf16().collect::<Vec<_>>();
        for (name, expected) in [
            ("pid_42_luid_0x00000000_0x00013807_phys_0", true),
            ("pid_42_luid_0x00000000_0x00013807_phys_1", true),
            ("pid_420_luid_0x00000000_0x00013807_phys_0", false),
            ("pid_42", false),
            ("_Total", false),
        ] {
            let name = name.encode_utf16().chain([0]).collect::<Vec<_>>();
            assert_eq!(unsafe { matches_process(name.as_ptr(), &prefix) }, expected);
        }
    }

    #[test]
    fn distinguishes_measured_zero_from_unavailable() {
        let reading = Reading {
            private_ram: Some(209 * MIB + 512),
            commit: Some(520 * MIB),
            dedicated_gpu: None,
            shared_gpu: Some(0),
        };
        assert_eq!(
            reading.title(),
            "WebRust2 • Private RAM 209 MiB · Commit 520 MiB · VRAM — · Shared GPU 0 MiB",
        );
        let old = Sample {
            at: Instant::now() - MAX_SAMPLE_AGE,
            reading,
        };
        assert!(old.fresh_reading().is_none());
    }
}
