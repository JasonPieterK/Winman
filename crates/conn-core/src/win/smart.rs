//! The SMART table of a SATA drive, asked for through the drive's own command,
//! wrapped the way USB bridges and Windows' storage driver pass it on. It only
//! reads. A SAS drive has no such table, so its log pages are read instead.
//! Both need administrator rights.

use std::ffi::c_void;

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_IDW, CM_Get_Device_Interface_List_SizeW,
    CM_Get_Device_Interface_ListW, CM_Get_Parent, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW,
    CR_SUCCESS,
};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::core::{GUID, HSTRING, PCWSTR};

use crate::health::{self, Bridge, Health};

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

/// One command to a device, with up to one block of data either way.
fn scsi(handle: HANDLE, command: &[u8], data: &mut [u8], to_device: bool) -> bool {
    let mut cdb = [0u8; 16];
    cdb[..command.len()].copy_from_slice(command);
    let mut request = Request {
        ask: PassThrough {
            length: size_of::<PassThrough>() as u16,
            scsi_status: 0,
            path_id: 0,
            target_id: 0,
            lun: 0,
            cdb_length: command.len() as u8,
            sense_length: 32,
            data_in: u8::from(!to_device),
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
    result.is_ok() && request.ask.scsi_status == 0
}

/// The disk number Windows gave the device behind an open handle.
fn disk_number(handle: HANDLE) -> Option<u32> {
    const GET_DEVICE_NUMBER: u32 = 0x002D_1080;
    // Device type, disk number, partition number.
    let mut number = [0u32; 3];
    let mut written = 0;
    // SAFETY: the output buffer is the size the call is told.
    unsafe {
        DeviceIoControl(
            handle,
            GET_DEVICE_NUMBER,
            None,
            0,
            Some(number.as_mut_ptr().cast()),
            size_of_val(&number) as u32,
            Some(&mut written),
            None,
        )
    }
    .ok()?;
    Some(number[1])
}

/// The id of the USB device a disk hangs from, found by going up the tree from
/// the disk with this number.
fn usb_parent(disk: u32) -> Option<String> {
    const DISKS: GUID = GUID::from_u128(0x53f56307_b6bf_11d0_94f2_00a0c91efb8b);
    let mut length = 0;
    // SAFETY: a constant class and a valid output.
    if unsafe {
        CM_Get_Device_Interface_List_SizeW(
            &mut length,
            &DISKS,
            PCWSTR::null(),
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    } != CR_SUCCESS
    {
        return None;
    }
    let mut list = vec![0u16; length as usize];
    // SAFETY: the buffer is the length just asked for.
    if unsafe {
        CM_Get_Device_Interface_ListW(
            &DISKS,
            PCWSTR::null(),
            &mut list,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    } != CR_SUCCESS
    {
        return None;
    }
    let path = list
        .split(|c| *c == 0)
        .filter(|p| !p.is_empty())
        .map(String::from_utf16_lossy)
        .find(|path| {
            // SAFETY: the path lives for the call; asking the number needs no access.
            let Ok(handle) = (unsafe {
                CreateFileW(
                    &HSTRING::from(path.as_str()),
                    0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAGS_AND_ATTRIBUTES(0),
                    None,
                )
            }) else {
                return false;
            };
            let found = disk_number(handle) == Some(disk);
            // SAFETY: opened above, closed once.
            let _ = unsafe { CloseHandle(handle) };
            found
        })?;
    // "\\?\usbstor#disk&ven…#serial#{class}" names the device
    // "usbstor\disk&ven…\serial".
    let id = path
        .strip_prefix(r"\\?\")?
        .rsplit_once('#')?
        .0
        .replace('#', "\\");
    let mut node = 0;
    // SAFETY: the id lives for the call and the output is valid.
    if unsafe { CM_Locate_DevNodeW(&mut node, &HSTRING::from(id), CM_LOCATE_DEVNODE_NORMAL) }
        != CR_SUCCESS
    {
        return None;
    }
    // The USB device is the parent, or one step above it.
    for _ in 0..3 {
        let mut parent = 0;
        // SAFETY: a node from the call above and a valid output.
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS {
            return None;
        }
        node = parent;
        let mut id = [0u16; 512];
        // SAFETY: the buffer is longer than any device id.
        if unsafe { CM_Get_Device_IDW(node, &mut id, 0) } != CR_SUCCESS {
            return None;
        }
        let id = String::from_utf16_lossy(&id);
        if health::usb_ids(&id).is_some() {
            return Some(id);
        }
    }
    None
}

/// The NVMe health page of a drive in a USB box, asked for with the box's own
/// command (facts from smartmontools). It only reads.
fn bridged(handle: HANDLE) -> Option<Health> {
    let (vendor, product) = health::usb_ids(&usb_parent(disk_number(handle)?)?)?;
    let mut log = [0u8; 512];
    // Get log page 2, 128 four-byte words.
    let done = match health::bridge(vendor, product)? {
        Bridge::Asmedia => {
            let mut cdb = [0u8; 16];
            cdb[0] = 0xE6;
            cdb[1] = 0x02;
            cdb[3] = 0x02;
            cdb[7] = 0x7F;
            scsi(handle, &cdb, &mut log, false)
        }
        Bridge::Realtek => {
            let mut cdb = [0u8; 16];
            cdb[0] = 0xE4;
            cdb[2] = 0x02;
            cdb[3] = 0x02;
            cdb[4] = 0x02;
            scsi(handle, &cdb, &mut log, false)
        }
        Bridge::Jmicron => {
            // The command block is sent, the page is read, then the answer.
            let cdb = |step: u8| [0xA1, 0x80 | step, 0, 0, 0x02, 0, 0, 0, 0, 0, 0, 0];
            let mut block = [0u8; 512];
            block[..4].copy_from_slice(b"NVME");
            block[8] = 0x02;
            block[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
            block[48..52].copy_from_slice(&0x007F_0002u32.to_le_bytes());
            let mut reply = [0u8; 512];
            scsi(handle, &cdb(0x0), &mut block, true)
                && scsi(handle, &cdb(0x2), &mut log, false)
                && scsi(handle, &cdb(0xF), &mut reply, false)
                && reply[..4] == *b"NVME"
                && reply[22] >> 1 == 0
                && reply[23] == 0
        }
    };
    if done { health::parse(&log) } else { None }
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
        })
        .or_else(|| bridged(handle));
    // SAFETY: the handle was opened above and is closed once.
    let _ = unsafe { CloseHandle(handle) };
    found
}
