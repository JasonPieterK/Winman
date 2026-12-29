//! The SMART table of a SATA drive, asked for through the drive's own command,
//! wrapped the way USB bridges and Windows' storage driver pass it on. It only
//! reads. A SAS drive has no such table, so its log pages are read instead.
//! Both need administrator rights.

use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::core::HSTRING;

use crate::health::{self, Health};

const IOCTL_SCSI_PASS_THROUGH_DIRECT: u32 = 0x0004_D014;
const READ_VALUES: u8 = 0xD0;
const READ_THRESHOLDS: u8 = 0xD1;

/// Windows' `SCSI_PASS_THROUGH_DIRECT`.
#[repr(C)]
struct PassThrough {
    length: u16,
    scsi_status: u8,
    path_id: u8,
    target_id: u8,
    lun: u8,
    cdb_length: u8,
    sense_length: u8,
    data_in: u8,
    data_length: u32,
    timeout: u32,
    data: *mut c_void,
    sense_offset: u32,
    cdb: [u8; 16],
}

#[repr(C)]
struct Request {
    ask: PassThrough,
    sense: [u8; 32],
}

fn page(handle: HANDLE, feature: u8) -> Option<[u8; 512]> {
    let mut data = [0u8; 512];
    let mut cdb = [0u8; 16];
    // ATA PASS-THROUGH (16): one block in, SMART (0xB0) with its key values.
    cdb[0] = 0x85;
    cdb[1] = 4 << 1;
    cdb[2] = 0x0E;
    cdb[4] = feature;
    cdb[6] = 1;
    cdb[10] = 0x4F;
    cdb[12] = 0xC2;
    cdb[14] = 0xB0;
    let mut request = Request {
        ask: PassThrough {
            length: size_of::<PassThrough>() as u16,
            scsi_status: 0,
            path_id: 0,
            target_id: 0,
            lun: 0,
            cdb_length: 16,
            sense_length: 32,
            data_in: 1,
            data_length: 512,
            timeout: 5,
            data: data.as_mut_ptr().cast(),
            sense_offset: std::mem::offset_of!(Request, sense) as u32,
            cdb,
        },
        sense: [0; 32],
    };
    let size = size_of::<Request>() as u32;
    let mut written = 0;
    // SAFETY: the request and the data buffer it points at live for the call,
    // and both lengths are their real sizes.
    let result = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_SCSI_PASS_THROUGH_DIRECT,
            Some((&raw const request).cast()),
            size,
            Some((&raw mut request).cast()),
            size,
            Some(&mut written),
            None,
        )
    };
    (result.is_ok() && request.ask.scsi_status == 0).then_some(data)
}

/// One SCSI log page: LOG SENSE, asking for the running totals.
fn log_page(handle: HANDLE, number: u8) -> Option<Vec<u8>> {
    let mut data = [0u8; 512];
    let mut cdb = [0u8; 16];
    cdb[0] = 0x4D;
    cdb[2] = 0x40 | number;
    cdb[7] = (data.len() >> 8) as u8;
    cdb[8] = data.len() as u8;
    let mut request = Request {
        ask: PassThrough {
            length: size_of::<PassThrough>() as u16,
            scsi_status: 0,
            path_id: 0,
            target_id: 0,
            lun: 0,
            cdb_length: 10,
            sense_length: 32,
            data_in: 1,
            data_length: data.len() as u32,
            timeout: 5,
            data: data.as_mut_ptr().cast(),
            sense_offset: std::mem::offset_of!(Request, sense) as u32,
            cdb,
        },
        sense: [0; 32],
    };
    let size = size_of::<Request>() as u32;
    let mut written = 0;
    // SAFETY: the request and the data buffer it points at live for the call,
    // and both lengths are their real sizes.
    let result = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_SCSI_PASS_THROUGH_DIRECT,
            Some((&raw const request).cast()),
            size,
            Some((&raw mut request).cast()),
            size,
            Some(&mut written),
            None,
        )
    };
    (result.is_ok() && request.ask.scsi_status == 0 && data[0] & 0x3F == number)
        .then(|| data.to_vec())
}

/// The SMART health of the drive behind a mount such as `C:\`, or for a SAS
/// drive what its log pages say.
pub fn read(mount: &str) -> Option<Health> {
    let letter = mount.chars().next().filter(char::is_ascii_alphabetic)?;
    let path = HSTRING::from(format!(r"\\.\{letter}:"));
    // SAFETY: the path lives for the call.
    let handle = unsafe {
        CreateFileW(
            &path,
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
    .ok()?;
    let found = page(handle, READ_VALUES)
        .and_then(|values| {
            let limits = page(handle, READ_THRESHOLDS).unwrap_or([0; 512]);
            health::parse_ata(&values, &limits)
        })
        .or_else(|| {
            let pages: Vec<Vec<u8>> = health::SAS_PAGES
                .iter()
                .filter_map(|n| log_page(handle, *n))
                .collect();
            health::parse_sas(&pages)
        });
    // SAFETY: the handle was opened above and is closed once.
    let _ = unsafe { CloseHandle(handle) };
    found
}
