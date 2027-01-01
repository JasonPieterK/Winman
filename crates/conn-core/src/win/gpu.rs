//! GPU use and memory from the same Windows counters Task Manager reads.

use std::collections::{BTreeMap, HashMap};
use std::os::windows::io::{AsRawHandle, BorrowedHandle};

use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_QUERYSTATISTICS, D3DKMT_QUERYSTATISTICS_ADAPTER, D3DKMT_QUERYSTATISTICS_PROCESS_NODE,
    D3DKMTQueryStatistics,
};
use windows::Win32::Foundation::HANDLE;

use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW,
};
use windows::core::{PCWSTR, w};

pub struct GpuSample {
    /// Busiest engine, percent.
    pub total: f32,
    /// Each kind of engine ("3D", "Copy", "VideoDecode") and how busy.
    pub engines: Vec<(String, f32)>,
    pub by_pid: HashMap<u32, f32>,
    /// The kind of engine each program keeps busiest.
    pub engine_by_pid: HashMap<u32, String>,
    /// The same on the neural processor.
    pub npu_engine_by_pid: HashMap<u32, String>,
    /// Dedicated GPU memory in use, bytes.
    pub vram: Option<u64>,
    /// Each program's own graphics memory, bytes.
    pub vram_by_pid: HashMap<u32, u64>,
    /// The neural processor's busiest engine, percent, and each program's.
    pub npu: Option<(f32, HashMap<u32, f32>)>,
}

pub struct GpuCounters {
    query: PDH_HQUERY,
    engines: PDH_HCOUNTER,
    memory: PDH_HCOUNTER,
    process_memory: PDH_HCOUNTER,
    pub name: Option<String>,
    pub vram_total: Option<u64>,
    /// Which card that is, for its sensors.
    pub adapter: Option<LUID>,
    /// The neural processor's name and the counters' word for it.
    pub npu: Option<(String, String)>,
}

// SAFETY: the handles are only used by the thread that owns this value at the time.
unsafe impl Send for GpuCounters {}

impl GpuCounters {
    pub fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: `query` is a valid output.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let mut engines = PDH_HCOUNTER::default();
        let mut memory = PDH_HCOUNTER::default();
        let mut process_memory = PDH_HCOUNTER::default();
        // SAFETY: the query is open and the paths are constant wide strings.
        let added = unsafe {
            PdhAddEnglishCounterW(
                query,
                w!(r"\GPU Engine(*)\Utilization Percentage"),
                0,
                &mut engines,
            )
        };
        if added != 0 {
            // SAFETY: the query is open.
            unsafe { PdhCloseQuery(query) };
            return None;
        }
        // SAFETY: as above. A missing memory counter only hides that number.
        unsafe {
            PdhAddEnglishCounterW(
                query,
                w!(r"\GPU Adapter Memory(*)\Dedicated Usage"),
                0,
                &mut memory,
            );
            PdhAddEnglishCounterW(
                query,
                w!(r"\GPU Process Memory(*)\Dedicated Usage"),
                0,
                &mut process_memory,
            );
            PdhCollectQueryData(query);
        }
        let (name, vram_total, adapter) = adapter();
        Some(Self {
            query,
            engines,
            memory,
            process_memory,
            name,
            vram_total,
            adapter,
            npu: super::npu::find().map(|(name, luid)| (name, super::npu::tag(luid))),
        })
    }

    pub fn sample(&mut self) -> Option<GpuSample> {
        // SAFETY: the query is open.
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        let engines = values(self.engines)?;
        // An instance is named "pid_12_luid_.._phys_0_eng_3_engtype_3D".
        let mut by_engine: HashMap<&str, f64> = HashMap::new();
        let mut by_pid_engine: HashMap<(u32, &str), f64> = HashMap::new();
        for (name, value) in &engines {
            let Some(rest) = name.strip_prefix("pid_") else {
                continue;
            };
            let Some((pid, engine)) = rest.split_once('_') else {
                continue;
            };
            let Ok(pid) = pid.parse::<u32>() else {
                continue;
            };
            *by_engine.entry(engine).or_default() += value;
            *by_pid_engine.entry((pid, engine)).or_default() += value;
        }
        let total = by_engine.values().copied().fold(0.0, f64::max).min(100.0);
        let mut kinds: BTreeMap<&str, f64> = BTreeMap::new();
        for (engine, value) in &by_engine {
            let Some((_, kind)) = engine.split_once("engtype_") else {
                continue;
            };
            if !kind.is_empty() {
                let best = kinds.entry(kind).or_default();
                *best = best.max(value.min(100.0));
            }
        }
        let kinds = kinds
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v as f32))
            .collect();
        let mut by_pid: HashMap<u32, f32> = HashMap::new();
        let mut engine_by_pid: HashMap<u32, String> = HashMap::new();
        let mut npu_engine_by_pid: HashMap<u32, String> = HashMap::new();
        let mut busiest: HashMap<(u32, bool), f64> = HashMap::new();
        let npu_tag = self.npu.as_ref().map(|(_, tag)| tag.as_str());
        for ((pid, engine), value) in by_pid_engine {
            let best = by_pid.entry(pid).or_default();
            *best = best.max(value.min(100.0) as f32);
            let npu = npu_tag.is_some_and(|tag| engine.contains(tag));
            let most = busiest.entry((pid, npu)).or_default();
            if value > *most
                && let Some((_, kind)) = engine.split_once("engtype_")
                && !kind.is_empty()
            {
                *most = value;
                let names = if npu {
                    &mut npu_engine_by_pid
                } else {
                    &mut engine_by_pid
                };
                names.insert(pid, kind.to_owned());
            }
        }
        let vram = values(self.memory).map(|v| v.iter().map(|(_, b)| *b as u64).sum());
        let npu = self.npu.as_ref().map(|(_, tag)| {
            let mut engines_used: HashMap<&str, f64> = HashMap::new();
            let mut by_pid: HashMap<u32, f32> = HashMap::new();
            for (name, value) in engines.iter().filter(|(n, _)| n.contains(tag.as_str())) {
                *engines_used
                    .entry(name.split_once("_luid").map_or("", |s| s.1))
                    .or_default() += value;
                let pid = name
                    .strip_prefix("pid_")
                    .and_then(|r| r.split_once('_'))
                    .and_then(|(p, _)| p.parse::<u32>().ok());
                if let Some(pid) = pid {
                    let best = by_pid.entry(pid).or_default();
                    *best = best.max(value.min(100.0) as f32);
                }
            }
            let total = engines_used
                .values()
                .copied()
                .fold(0.0, f64::max)
                .min(100.0);
            (total as f32, by_pid)
        });
        // An instance is named "pid_12_luid_..".
        let mut vram_by_pid: HashMap<u32, u64> = HashMap::new();
        for (name, value) in values(self.process_memory).unwrap_or_default() {
            if let Some(pid) = name
                .strip_prefix("pid_")
                .and_then(|r| r.split_once('_'))
                .and_then(|(p, _)| p.parse().ok())
            {
                *vram_by_pid.entry(pid).or_default() += value as u64;
            }
        }
        Some(GpuSample {
            engine_by_pid,
            npu_engine_by_pid,
            vram_by_pid,
            engines: kinds,
            npu,
            total: total as f32,
            by_pid,
            vram,
        })
    }
}

impl Drop for GpuCounters {
    fn drop(&mut self) {
        // SAFETY: the query is open and closed once.
        unsafe { PdhCloseQuery(self.query) };
    }
}

pub(super) fn values(counter: PDH_HCOUNTER) -> Option<Vec<(String, f64)>> {
    let (mut size, mut count) = (0u32, 0u32);
    // SAFETY: a null buffer asks for the size.
    let status = unsafe {
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None)
    };
    if status != PDH_MORE_DATA {
        return None;
    }
    // u64 keeps the buffer aligned for the item struct.
    let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
    let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    // SAFETY: the buffer holds `size` bytes.
    let status = unsafe {
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items))
    };
    if status != 0 {
        return None;
    }
    // SAFETY: Windows filled `count` items at the start of the buffer.
    let items = unsafe { std::slice::from_raw_parts(items, count as usize) };
    Some(
        items
            .iter()
            .map(|item| {
                // SAFETY: the name points into the same buffer and ends with zero.
                let name = unsafe { item.szName.to_string() }.unwrap_or_default();
                // SAFETY: we asked for doubles.
                let value = unsafe { item.FmtValue.Anonymous.doubleValue };
                (name, value)
            })
            .collect(),
    )
}

/// Each engine of each adapter, to read how long a program has run on it. The
/// same time the counters above turn into a percentage, but readable at once.
pub(super) struct Nodes(Vec<(LUID, u32)>);

impl Nodes {
    pub fn find() -> Self {
        let mut nodes = Vec::new();
        // SAFETY: plain factory creation.
        let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
            return Self(nodes);
        };
        let mut index = 0;
        // SAFETY: the factory is alive; a bad index returns an error.
        while let Ok(card) = unsafe { factory.EnumAdapters1(index) } {
            index += 1;
            // SAFETY: the adapter is alive.
            let Ok(desc) = (unsafe { card.GetDesc1() }) else {
                continue;
            };
            let query = D3DKMT_QUERYSTATISTICS {
                Type: D3DKMT_QUERYSTATISTICS_ADAPTER,
                AdapterLuid: desc.AdapterLuid,
                ..Default::default()
            };
            // SAFETY: the query holds its own result.
            if unsafe { D3DKMTQueryStatistics(&query) }.is_ok() {
                // SAFETY: an adapter query fills this member.
                let count = unsafe { query.QueryResult.AdapterInformation.NodeCount };
                nodes.extend((0..count).map(|node| (desc.AdapterLuid, node)));
            }
        }
        Self(nodes)
    }

    /// The program's total running time on each engine, in 100 ns units.
    /// Windows refuses an adapter the program has not opened, which counts as
    /// no time. None when it refuses them all.
    pub fn times(&self, process: BorrowedHandle<'_>) -> Option<Vec<i64>> {
        let mut read = false;
        let times = self
            .0
            .iter()
            .map(|&(adapter, node)| {
                let mut query = D3DKMT_QUERYSTATISTICS {
                    Type: D3DKMT_QUERYSTATISTICS_PROCESS_NODE,
                    AdapterLuid: adapter,
                    hProcess: HANDLE(process.as_raw_handle()),
                    ..Default::default()
                };
                query.Anonymous.QueryProcessNode.NodeId = node;
                // SAFETY: the handle is alive and the query holds its result.
                if unsafe { D3DKMTQueryStatistics(&query) }.is_err() {
                    return 0;
                }
                read = true;
                // SAFETY: a process node query fills this member.
                unsafe { query.QueryResult.ProcessNodeInformation.RunningTime }
            })
            .collect();
        read.then_some(times)
    }
}

/// The card with the most memory of its own.
fn adapter() -> (Option<String>, Option<u64>, Option<LUID>) {
    // SAFETY: plain factory creation.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return (None, None, None);
    };
    let mut best: (Option<String>, Option<u64>, Option<LUID>) = (None, None, None);
    let mut index = 0;
    // SAFETY: the factory is alive; a bad index returns an error.
    while let Ok(card) = unsafe { factory.EnumAdapters1(index) } {
        index += 1;
        // SAFETY: the adapter is alive.
        let Ok(desc) = (unsafe { card.GetDesc1() }) else {
            continue;
        };
        let memory = desc.DedicatedVideoMemory as u64;
        if memory > best.1.unwrap_or(0) {
            let name = String::from_utf16_lossy(&desc.Description);
            let name = name.trim_end_matches('\0').to_owned();
            best = (Some(name), Some(memory), Some(desc.AdapterLuid));
        }
    }
    best
}
