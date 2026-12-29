//! Temperatures Windows gives without a driver of our own: the graphics card,
//! the disks, and the board sensors some PCs report.
//!
//! The processor's own core sensors need a kernel driver, so they are not here.

use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_ADAPTER_PERFDATA, D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID,
    D3DKMT_QUERYADAPTERINFO, D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo,
    KMTQAITYPE_ADAPTERPERFDATA,
};
use windows::Win32::Foundation::{CloseHandle, LUID};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_PROPERTY_QUERY,
    STORAGE_TEMPERATURE_DATA_DESCRIPTOR, StorageDeviceTemperatureProperty,
};
use windows::Win32::System::Performance::{
    PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhOpenQueryW,
};
use windows::core::{HSTRING, PCWSTR, w};

#[derive(Debug, Clone, Copy, Default)]
pub struct Card {
    pub temperature: Option<f32>,
    /// Power drawn, as a share of the card's limit.
    pub power: Option<f32>,
    pub fan_rpm: Option<u32>,
}

/// What the graphics driver reports, the same figures Task Manager shows.
pub fn card(adapter: LUID) -> Card {
    let mut open = D3DKMT_OPENADAPTERFROMLUID {
        AdapterLuid: adapter,
        ..Default::default()
    };
    // SAFETY: `open` is a valid input and output.
    if unsafe { D3DKMTOpenAdapterFromLuid(&mut open) }.is_err() {
        return Card::default();
    }
    let mut data = D3DKMT_ADAPTER_PERFDATA::default();
    let mut query = D3DKMT_QUERYADAPTERINFO {
        hAdapter: open.hAdapter,
        Type: KMTQAITYPE_ADAPTERPERFDATA,
        pPrivateDriverData: (&raw mut data).cast(),
        PrivateDriverDataSize: size_of::<D3DKMT_ADAPTER_PERFDATA>() as u32,
    };
    // SAFETY: the data is the size given and outlives the call.
    let status = unsafe { D3DKMTQueryAdapterInfo(&mut query) };
    // SAFETY: the adapter was opened above and is closed once.
    let _ = unsafe {
        D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
            hAdapter: open.hAdapter,
        })
    };
    if status.is_err() {
        return Card::default();
    }
    // Zero means the driver does not say.
    let tenth = |v: u32| (v > 0).then(|| v as f32 / 10.0);
    Card {
        temperature: tenth(data.Temperature),
        power: tenth(data.Power),
        fan_rpm: (data.FanRPM > 0).then_some(data.FanRPM),
    }
}

/// The temperature of the disk behind a drive such as `C:\`, in Celsius.
pub fn disk(mount: &str) -> Option<i16> {
    let letter = mount.chars().next().filter(char::is_ascii_alphabetic)?;
    let path = HSTRING::from(format!(r"\\.\{letter}:"));
    // SAFETY: no access rights are asked for; asking about a device needs none.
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
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceTemperatureProperty,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    // u64 keeps the answer aligned.
    let mut answer = [0u64; 64];
    let mut written = 0;
    // SAFETY: both buffers are as long as the sizes given.
    let result = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const query).cast()),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(answer.as_mut_ptr().cast()),
            size_of_val(&answer) as u32,
            Some(&mut written),
            None,
        )
    };
    // SAFETY: the handle was opened above and is closed once.
    let _ = unsafe { CloseHandle(handle) };
    result.ok()?;
    if (written as usize) < size_of::<STORAGE_TEMPERATURE_DATA_DESCRIPTOR>() {
        return None;
    }
    // SAFETY: Windows wrote at least one whole descriptor.
    let found = unsafe {
        &*answer
            .as_ptr()
            .cast::<STORAGE_TEMPERATURE_DATA_DESCRIPTOR>()
    };
    let value = found.TemperatureInfo[0].Temperature;
    (found.InfoCount > 0 && value > 0 && value < 150).then_some(value)
}

/// The board's thermal zones, on the PCs that report them.
pub struct Board {
    query: PDH_HQUERY,
    zones: PDH_HCOUNTER,
}

// SAFETY: the handles are only used by the thread that owns this value at the time.
unsafe impl Send for Board {}

impl Board {
    pub fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: `query` is a valid output.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let mut zones = PDH_HCOUNTER::default();
        // SAFETY: the query is open and the path is a constant wide string.
        let added = unsafe {
            PdhAddEnglishCounterW(
                query,
                w!(r"\Thermal Zone Information(*)\Temperature"),
                0,
                &mut zones,
            )
        };
        let board = Self { query, zones };
        (added == 0).then_some(board)
    }

    /// The warmest zone, in Celsius.
    pub fn read(&mut self) -> Option<f32> {
        // SAFETY: the query is open.
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        super::gpu::values(self.zones)?
            .into_iter()
            .map(|(_, kelvin)| kelvin as f32 - 273.15)
            .filter(|c| *c > 1.0 && *c < 150.0)
            .max_by(f32::total_cmp)
    }
}

impl Drop for Board {
    fn drop(&mut self) {
        // SAFETY: the query is open and closed once.
        unsafe { PdhCloseQuery(self.query) };
    }
}
