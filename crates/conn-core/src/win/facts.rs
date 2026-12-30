//! The seldom changing hardware facts.

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, GetLogicalDrives,
    OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::IOCTL_STORAGE_QUERY_PROPERTY;
use windows::Win32::System::ProcessStatus::{
    ENUM_PAGE_FILE_INFORMATION, EnumPageFilesW, GetPerformanceInfo, PERFORMANCE_INFORMATION,
};
use windows::Win32::System::SystemInformation::{
    CacheUnified, GetLogicalProcessorInformationEx, GetSystemFirmwareTable, RSMB, RelationCache,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows::Win32::System::Threading::{IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED};
use windows::core::{BOOL, HSTRING, PCWSTR};

use crate::detail::Facts;

fn wide(text: &[u16]) -> String {
    let length = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..length])
}

fn size(bytes: u64) -> String {
    if bytes >= 1 << 20 {
        format!("{} MB", bytes >> 20)
    } else {
        format!("{} KB", bytes >> 10)
    }
}

/// The processor's caches, added up over all cores.
fn caches() -> Vec<(&'static str, String)> {
    let mut length = 0;
    // SAFETY: the first call only asks for the size.
    let _ = unsafe { GetLogicalProcessorInformationEx(RelationCache, None, &mut length) };
    // u64 keeps the records aligned.
    let mut buffer = vec![0u64; (length as usize).div_ceil(8)];
    // SAFETY: the buffer is at least `length` bytes.
    if unsafe {
        GetLogicalProcessorInformationEx(
            RelationCache,
            Some(buffer.as_mut_ptr().cast()),
            &mut length,
        )
    }
    .is_err()
    {
        return Vec::new();
    }
    let mut levels = [0u64; 3];
    let mut at = 0usize;
    while at < length as usize {
        // SAFETY: Windows wrote whole records, each saying its own size.
        let record = unsafe {
            &*buffer
                .as_ptr()
                .cast::<u8>()
                .add(at)
                .cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>()
        };
        // SAFETY: the relation asked for fills the cache part.
        let cache = unsafe { &record.Anonymous.Cache };
        // Level 1 holds instructions and data apart; higher levels are one.
        if (1..=3).contains(&cache.Level) && (cache.Level == 1 || cache.Type == CacheUnified) {
            levels[usize::from(cache.Level) - 1] += u64::from(cache.CacheSize);
        }
        if record.Size == 0 {
            break;
        }
        at += record.Size as usize;
    }
    ["L1 cache", "L2 cache", "L3 cache"]
        .into_iter()
        .zip(levels)
        .filter(|(_, bytes)| *bytes > 0)
        .map(|(name, bytes)| (name, size(bytes)))
        .collect()
}

pub(crate) fn slots() -> Vec<crate::smbios::Slot> {
    crate::smbios::memory_slots(&firmware_table())
}

/// The firmware's own table of what is in the PC.
fn firmware_table() -> Vec<u8> {
    // SAFETY: the first call asks for the size.
    let needed = unsafe { GetSystemFirmwareTable(RSMB, 0, None) };
    let mut buffer = vec![0u8; needed as usize];
    // SAFETY: the buffer is the size just asked for.
    let written = unsafe { GetSystemFirmwareTable(RSMB, 0, Some(&mut buffer)) };
    // Eight bytes of header come before the table.
    buffer
        .get(8..written as usize)
        .map_or_else(Vec::new, <[u8]>::to_vec)
}

unsafe extern "system" fn page_file(
    context: *mut std::ffi::c_void,
    info: *mut ENUM_PAGE_FILE_INFORMATION,
    name: PCWSTR,
) -> BOOL {
    // SAFETY: the context is the list passed below, and Windows gives a valid
    // record and name for the length of the call.
    unsafe {
        let found = &mut *context.cast::<Vec<(String, u64, u64)>>();
        let info = &*info;
        found.push((
            name.to_string().unwrap_or_default(),
            info.TotalInUse as u64,
            info.TotalSize as u64,
        ));
    }
    true.into()
}

fn page_files() -> Vec<(String, u64, u64)> {
    let mut found: Vec<(String, u64, u64)> = Vec::new();
    // SAFETY: the callback only uses the list, which outlives the call.
    let _ = unsafe { EnumPageFilesW(Some(page_file), (&raw mut found).cast()) };
    let mut info = PERFORMANCE_INFORMATION::default();
    // SAFETY: the output is the size given.
    if unsafe { GetPerformanceInfo(&mut info, size_of::<PERFORMANCE_INFORMATION>() as u32) }.is_ok()
    {
        // Windows counts these in pages.
        for file in &mut found {
            file.1 *= info.PageSize as u64;
            file.2 *= info.PageSize as u64;
        }
    }
    found
}

fn links() -> Vec<(String, u64)> {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: Windows allocates the table, freed below.
    if unsafe { GetIfTable2(&mut table) }.is_err() || table.is_null() {
        return Vec::new();
    }
    // SAFETY: the table holds `NumEntries` rows after its header.
    let rows = unsafe {
        std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize)
    };
    let found = rows
        .iter()
        .filter(|r| {
            // Bit 0 marks real hardware, not a filter or a virtual card.
            r.InterfaceAndOperStatusFlags._bitfield & 1 != 0
                && r.OperStatus == IfOperStatusUp
                && r.ReceiveLinkSpeed != u64::MAX
        })
        .map(|r| (wide(&r.Alias), r.ReceiveLinkSpeed))
        .collect();
    // SAFETY: allocated above, freed once.
    unsafe { FreeMibTable(table.cast()) };
    found
}

/// The model of the drive behind a letter, and how it is connected.
fn drive(letter: char) -> Option<(String, &'static str)> {
    let path = HSTRING::from(format!(r"\\.\{letter}:"));
    // SAFETY: asks only about the device, with no right to read it.
    let handle = unsafe {
        CreateFileW(
            &path,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
    .ok()?;
    // Property 0 is the device's description.
    let ask = [0u32; 3];
    // u32 keeps the answer aligned.
    let mut answer = [0u32; 256];
    let mut written = 0;
    // SAFETY: both buffers are as long as the sizes given.
    let result = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(ask.as_ptr().cast()),
            size_of_val(&ask) as u32,
            Some(answer.as_mut_ptr().cast()),
            size_of_val(&answer) as u32,
            Some(&mut written),
            None,
        )
    };
    // SAFETY: opened above, closed once.
    let _ = unsafe { CloseHandle(handle) };
    result.ok()?;
    // SAFETY: the array read as its own bytes.
    let bytes =
        unsafe { std::slice::from_raw_parts(answer.as_ptr().cast::<u8>(), size_of_val(&answer)) };
    let text = |field: usize| {
        let at = answer[field] as usize;
        bytes
            .get(at..)
            .filter(|_| at > 0)
            .and_then(|b| b.split(|c| *c == 0).next())
            .map_or_else(String::new, |b| {
                String::from_utf8_lossy(b).trim().to_owned()
            })
    };
    // Vendor and product sit at bytes 12 and 16, the connection at byte 28.
    let model = format!("{} {}", text(3), text(4)).trim().to_owned();
    let bus = match answer[7] {
        3 => "ATA",
        7 => "USB",
        8 => "RAID",
        10 => "SAS",
        11 => "SATA",
        12 => "SD card",
        17 => "NVMe",
        _ => "Other",
    };
    Some((model, bus))
}

fn drives() -> Vec<(String, String, &'static str)> {
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask >> i & 1 == 1)
        .filter_map(|i| {
            let letter = char::from(b'A' + i);
            let (model, bus) = drive(letter)?;
            Some((format!("{letter}:\\"), model, bus))
        })
        .collect()
}

pub fn read() -> Facts {
    let mut cpu = caches();
    // SAFETY: a plain question about the processor.
    let virtualization = unsafe { IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED) }.as_bool();
    cpu.push((
        "Virtualization",
        // With a hypervisor already running, Windows may answer no.
        if virtualization {
            "On"
        } else {
            "Off or in use"
        }
        .to_owned(),
    ));
    Facts {
        cpu,
        slots: slots(),
        board: crate::smbios::board(&firmware_table()),
        page_files: page_files(),
        links: links(),
        drives: drives(),
        gpu: if crate::win::sensors::card_asleep() {
            vec![("Graphics card", "Asleep, and left so".to_owned())]
        } else {
            conn_power::nvml::details()
        },
    }
}
