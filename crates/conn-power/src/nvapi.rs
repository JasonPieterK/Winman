//! The NVIDIA driver's frame rate limit, set per program.
//!
//! Layouts and function numbers come from NVIDIA's MIT-licensed NVAPI headers
//! (`nvapi.h`, `nvapi_interface.h`, `NvApiDriverSettings.h`). The setting is
//! stored by the driver and stays after a restart, so record it in the restore
//! list before calling [`set_frame_cap`].

use std::ffi::c_void;
use std::fmt;

use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{s, w};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NvError {
    /// No NVIDIA driver on this PC.
    NotAvailable,
    NeedsAdmin,
    Code(i32),
}

impl fmt::Display for NvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAvailable => write!(f, "no NVIDIA driver"),
            Self::NeedsAdmin => write!(f, "needs administrator"),
            Self::Code(c) => write!(f, "NVIDIA error {c}"),
        }
    }
}

const NVIDIA_DEVICE_NOT_FOUND: i32 = -6;
const INVALID_USER_PRIVILEGE: i32 = -137;
const PROFILE_NOT_FOUND: i32 = -163;
const FRL_FPS_ID: u32 = 0x1083_5002;
const DWORD_TYPE: u32 = 0;

fn check(status: i32) -> Result<(), NvError> {
    match status {
        0 => Ok(()),
        NVIDIA_DEVICE_NOT_FOUND => Err(NvError::NotAvailable),
        INVALID_USER_PRIVILEGE => Err(NvError::NeedsAdmin),
        other => Err(NvError::Code(other)),
    }
}

type Text = [u16; 2048];

#[repr(C)]
struct Profile {
    version: u32,
    name: Text,
    gpu_support: u32,
    is_predefined: u32,
    apps: u32,
    settings: u32,
}

#[repr(C)]
struct Application {
    version: u32,
    is_predefined: u32,
    name: Text,
    friendly_name: Text,
    launcher: Text,
}

#[repr(C)]
struct Setting {
    version: u32,
    name: Text,
    id: u32,
    kind: u32,
    location: u32,
    is_current_predefined: u32,
    is_predefined_valid: u32,
    predefined: [u32; 1025],
    current: [u32; 1025],
}

const _: () = assert!(size_of::<Profile>() == 4116);
const _: () = assert!(size_of::<Application>() == 12296);
const _: () = assert!(size_of::<Setting>() == 12320);

const fn version<T>(number: u32) -> u32 {
    size_of::<T>() as u32 | (number << 16)
}

fn text(value: &str) -> Text {
    let mut out = [0u16; 2048];
    for (slot, unit) in out.iter_mut().take(2047).zip(value.encode_utf16()) {
        *slot = unit;
    }
    out
}

fn zeroed<T>() -> Box<T> {
    // SAFETY: only used for the structs above, which are all integers, so
    // all-zero bytes are a valid value.
    unsafe { Box::new_zeroed().assume_init() }
}

/// One value a clock or voltage can be moved by, with its range.
#[repr(C)]
#[derive(Clone, Copy)]
struct Delta {
    value: i32,
    least: i32,
    most: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Clock {
    domain: u32,
    kind: u32,
    flags: u32,
    delta: Delta,
    data: [u32; 5],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Voltage {
    domain: u32,
    flags: u32,
    microvolts: u32,
    delta: Delta,
}

#[repr(C)]
struct Pstate {
    id: u32,
    flags: u32,
    clocks: [Clock; 8],
    voltages: [Voltage; 4],
}

/// `NV_GPU_PERF_PSTATES20_INFO`, version 2.
#[repr(C)]
struct Pstates {
    version: u32,
    flags: u32,
    pstate_count: u32,
    clock_count: u32,
    voltage_count: u32,
    pstates: [Pstate; 16],
    over_count: u32,
    over: [Voltage; 4],
}

const _: () = assert!(size_of::<Pstates>() == 0x1CF8);

type Handle = *mut c_void;
type Query = unsafe extern "C" fn(u32) -> *const c_void;

struct Session {
    query: Query,
    handle: Handle,
}

macro_rules! nv {
    ($session:expr, $id:expr, ($($ty:ty),*), ($($arg:expr),*)) => {{
        // SAFETY: the id and the argument types match NVIDIA's header.
        let pointer = unsafe { ($session)($id) };
        if pointer.is_null() {
            Err(NvError::NotAvailable)
        } else {
            // SAFETY: as above; the pointer is a function with this signature.
            let function: unsafe extern "C" fn($($ty),*) -> i32 =
                unsafe { std::mem::transmute(pointer) };
            // SAFETY: every argument is valid for the whole call.
            check(unsafe { function($($arg),*) })
        }
    }};
}

impl Session {
    fn open() -> Result<Self, NvError> {
        // SAFETY: loads NVIDIA's own library from the Windows system folder only.
        let library =
            unsafe { LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                .map_err(|_| NvError::NotAvailable)?;
        // SAFETY: the library handle is valid.
        let entry = unsafe { GetProcAddress(library, s!("nvapi_QueryInterface")) }
            .ok_or(NvError::NotAvailable)?;
        // SAFETY: this export takes a function number and returns its address.
        let query: Query = unsafe { std::mem::transmute(entry) };
        nv!(query, 0x0150_e828, (), ())?;
        let mut handle: Handle = std::ptr::null_mut();
        nv!(query, 0x0694_d52e, (*mut Handle), (&mut handle))?;
        let session = Self { query, handle };
        nv!(query, 0x375d_bd6b, (Handle), (handle))?;
        Ok(session)
    }

    fn find(&self, name: &str) -> Result<Option<Handle>, NvError> {
        let name = text(name);
        let mut profile: Handle = std::ptr::null_mut();
        let found = nv!(
            self.query,
            0x7e4a_9a0b,
            (Handle, *const u16, *mut Handle),
            (self.handle, name.as_ptr(), &mut profile)
        );
        match found {
            Ok(()) => Ok(Some(profile)),
            Err(NvError::Code(PROFILE_NOT_FOUND)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn delete(&self, profile: Handle) -> Result<(), NvError> {
        nv!(
            self.query,
            0x1709_3206,
            (Handle, Handle),
            (self.handle, profile)
        )
    }

    fn save(&self) -> Result<(), NvError> {
        nv!(self.query, 0xfcbc_7e14, (Handle), (self.handle))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = nv!(self.query, 0xdad9_cff8, (Handle), (self.handle));
    }
}

/// How far the first card's clock is moved at full speed, and how far down it
/// can be, both in kHz.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockOffset {
    pub now: i32,
    pub least: i32,
}

impl Session {
    fn card(&self) -> Result<Handle, NvError> {
        let mut cards: [Handle; 64] = [std::ptr::null_mut(); 64];
        let mut count = 0u32;
        nv!(
            self.query,
            0xe5ac_921f,
            (*mut Handle, *mut u32),
            (cards.as_mut_ptr(), &mut count)
        )?;
        (count > 0).then_some(cards[0]).ok_or(NvError::NotAvailable)
    }
}

/// The graphics clock's offset in the card's fastest state.
pub fn clock_offset() -> Result<ClockOffset, NvError> {
    let session = Session::open()?;
    let card = session.card()?;
    let mut info = zeroed::<Pstates>();
    info.version = version::<Pstates>(2);
    nv!(
        session.query,
        0x6ff8_1213,
        (Handle, *mut Pstates),
        (card, &mut *info)
    )?;
    info.pstates
        .iter()
        .take(info.pstate_count.min(16) as usize)
        .filter(|state| state.id == 0)
        .flat_map(|state| state.clocks.iter().take(info.clock_count.min(8) as usize))
        // Domain 0 is the graphics clock.
        .find(|clock| clock.domain == 0)
        .map(|clock| ClockOffset {
            now: clock.delta.value,
            least: clock.delta.least,
        })
        .ok_or(NvError::NotAvailable)
}

/// Move the graphics clock by `khz` from the card's own. The driver forgets it
/// at the next start of Windows.
pub fn set_clock_offset(khz: i32) -> Result<(), NvError> {
    let session = Session::open()?;
    let card = session.card()?;
    let mut info = zeroed::<Pstates>();
    info.version = version::<Pstates>(2);
    info.pstate_count = 1;
    info.clock_count = 1;
    info.pstates[0].clocks[0].delta.value = khz;
    nv!(
        session.query,
        0x0f4d_ae6b,
        (Handle, *mut Pstates),
        (card, &mut *info)
    )
}

/// Limit the frame rate of the program file `exe`, in a new driver profile.
/// The program must be started after this call.
pub fn set_frame_cap(profile_name: &str, exe: &str, fps: u32) -> Result<(), NvError> {
    let session = Session::open()?;
    if let Some(old) = session.find(profile_name)? {
        session.delete(old)?;
    }

    let mut profile: Box<Profile> = zeroed();
    profile.version = version::<Profile>(1);
    profile.name = text(profile_name);
    let mut handle: Handle = std::ptr::null_mut();
    nv!(
        session.query,
        0xcc17_6068,
        (Handle, *mut Profile, *mut Handle),
        (session.handle, &mut *profile, &mut handle)
    )?;

    let mut app: Box<Application> = zeroed();
    app.version = version::<Application>(1);
    app.name = text(exe);
    nv!(
        session.query,
        0x4347_a9de,
        (Handle, Handle, *mut Application),
        (session.handle, handle, &mut *app)
    )?;

    write_cap(&session, handle, fps)?;
    session.save()
}

/// What a program's own driver profile says about its frame rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Existing {
    /// The limit set by the user or a program, not the driver's own.
    pub fps: Option<u32>,
}

fn find_app(session: &Session, exe: &str) -> Option<Handle> {
    let name = text(exe);
    let mut profile: Handle = std::ptr::null_mut();
    let mut app: Box<Application> = zeroed();
    app.version = version::<Application>(1);
    let found = nv!(
        session.query,
        0xeee5_66b2,
        (Handle, *const u16, *mut Handle, *mut Application),
        (session.handle, name.as_ptr(), &mut profile, &mut *app)
    );
    found.is_ok().then_some(profile)
}

/// The frame rate limit set in this profile by a user, if any.
fn user_cap(session: &Session, profile: Handle) -> Option<u32> {
    let mut setting: Box<Setting> = zeroed();
    setting.version = version::<Setting>(1);
    let read = nv!(
        session.query,
        0x73bf_8338,
        (Handle, Handle, u32, *mut Setting),
        (session.handle, profile, FRL_FPS_ID, &mut *setting)
    );
    // Location 0 is the profile itself; the rest is inherited or built in.
    (read.is_ok() && setting.location == 0 && setting.is_current_predefined == 0)
        .then_some(setting.current[0])
}

fn write_cap(session: &Session, profile: Handle, fps: u32) -> Result<(), NvError> {
    let mut setting: Box<Setting> = zeroed();
    setting.version = version::<Setting>(1);
    setting.id = FRL_FPS_ID;
    setting.kind = DWORD_TYPE;
    setting.current[0] = fps.min(1023);
    nv!(
        session.query,
        0x577d_d202,
        (Handle, Handle, *mut Setting),
        (session.handle, profile, &mut *setting)
    )
}

/// Most games and browsers already have a profile from NVIDIA, and a program
/// can be in one profile only. `Some` when `exe` has one, other than `ours`,
/// which is removed here.
pub fn existing(ours: &str, exe: &str) -> Result<Option<Existing>, NvError> {
    remove_profile(ours)?;
    let session = Session::open()?;
    Ok(find_app(&session, exe).map(|profile| Existing {
        fps: user_cap(&session, profile),
    }))
}

/// Set the limit in the profile `exe` already has.
pub fn set_cap_in_existing(exe: &str, fps: u32) -> Result<(), NvError> {
    let session = Session::open()?;
    let profile = find_app(&session, exe).ok_or(NvError::Code(0))?;
    write_cap(&session, profile, fps)?;
    session.save()
}

/// Put back what `exe`'s own profile had before.
pub fn restore_existing(exe: &str, before: Option<u32>) -> Result<(), NvError> {
    let session = Session::open()?;
    let Some(profile) = find_app(&session, exe) else {
        return Ok(());
    };
    match before {
        Some(fps) => write_cap(&session, profile, fps)?,
        None if user_cap(&session, profile).is_none() => return Ok(()),
        None => nv!(
            session.query,
            0xe4a2_6362,
            (Handle, Handle, u32),
            (session.handle, profile, FRL_FPS_ID)
        )?,
    }
    session.save()
}

/// The limit the driver has stored for `exe`, read back.
pub fn stored_cap(exe: &str) -> Option<u32> {
    let session = Session::open().ok()?;
    let profile = find_app(&session, exe)?;
    user_cap(&session, profile)
}

/// Delete a profile made by [`set_frame_cap`]. Fine if it is already gone.
pub fn remove_profile(profile_name: &str) -> Result<(), NvError> {
    let session = Session::open()?;
    match session.find(profile_name)? {
        Some(profile) => {
            session.delete(profile)?;
            session.save()
        }
        None => Ok(()),
    }
}
