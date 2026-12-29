//! A neural processor, where the PC has one: an adapter that computes and
//! draws nothing. Its use comes from the same counters as the graphics card's.
//! No PC with one was there to try it on.

use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::DXCore::{
    DXCORE_ADAPTER_ATTRIBUTE_D3D12_CORE_COMPUTE, DXCORE_ADAPTER_ATTRIBUTE_D3D12_GRAPHICS,
    DXCoreCreateAdapterFactory, DriverDescription, IDXCoreAdapter, IDXCoreAdapterFactory,
    IDXCoreAdapterList, InstanceLuid, IsHardware,
};

/// The neural processor's name and the number Windows calls it by.
pub fn find() -> Option<(String, LUID)> {
    // SAFETY: plain factory creation.
    let factory: IDXCoreAdapterFactory = unsafe { DXCoreCreateAdapterFactory() }.ok()?;
    // SAFETY: the list of adapters that can compute.
    let list: IDXCoreAdapterList =
        unsafe { factory.CreateAdapterList(&[DXCORE_ADAPTER_ATTRIBUTE_D3D12_CORE_COMPUTE]) }
            .ok()?;
    // SAFETY: the list is alive, and each index is below its count.
    unsafe {
        for index in 0..list.GetAdapterCount() {
            let Ok(adapter) = list.GetAdapter::<IDXCoreAdapter>(index) else {
                continue;
            };
            if adapter.IsAttributeSupported(&DXCORE_ADAPTER_ATTRIBUTE_D3D12_GRAPHICS) {
                continue;
            }
            let mut hardware = false;
            if adapter
                .GetProperty(IsHardware, 1, (&raw mut hardware).cast())
                .is_err()
                || !hardware
            {
                continue;
            }
            let mut luid = LUID::default();
            if adapter
                .GetProperty(InstanceLuid, size_of::<LUID>(), (&raw mut luid).cast())
                .is_err()
            {
                continue;
            }
            let size = adapter.GetPropertySize(DriverDescription).unwrap_or(0);
            let mut name = vec![0u8; size.min(512)];
            let _ = adapter.GetProperty(DriverDescription, name.len(), name.as_mut_ptr().cast());
            let name = String::from_utf8_lossy(&name)
                .trim_end_matches('\0')
                .to_owned();
            let name = if name.is_empty() {
                "Neural processor".to_owned()
            } else {
                name
            };
            return Some((name, luid));
        }
    }
    None
}

/// How the counters name an adapter.
pub fn tag(luid: LUID) -> String {
    format!("luid_0x{:08X}_0x{:08X}", luid.HighPart as u32, luid.LowPart)
}
