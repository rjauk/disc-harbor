//! macOS: sending the recorder's own disc commands (the handshake and the
//! signature that PCM and ATRAC tracks need).
//!
//! macOS has no way for a program to send its own SCSI commands to a USB
//! disk while macOS's mass-storage driver looks after it, so for the few
//! moments those commands are needed, a helper copy of this writer
//! (`disc-harbor-himd --mac-broker <folder>`, started as root through
//! macOS's password prompt, once per job):
//!
//!  1. unmounts the disc (`diskutil unmountDisk`),
//!  2. has macOS re-enumerate the recorder and keep its own drivers off it
//!     ("capture", which only root may do),
//!  3. talks USB mass storage's Bulk-Only Transport to the recorder itself,
//!     passing on the commands the writer sends it through named pipes, and
//!  4. gives the recorder back to macOS when the writer asks (or when the
//!     helper ends for any other reason: macOS releases a capture when its
//!     process exits), and macOS mounts the disc again.
//!
//! The writer itself keeps running as the person: macOS's privacy rules
//! keep even root away from a removable disc's files unless the app that
//! asked was given permission, and the writer has Disc Harbor's. All the
//! file work happens between the hand-overs, on the mounted disc, so macOS's
//! own filesystem code writes the files, as on Windows and Linux. Each
//! hand-over ends the recorder's session, so the writer shakes hands again
//! before it signs (see `Drive::handshake_valid`).
//!
//! Written for Disc Harbor from Apple's IOKit documentation and the USB
//! Mass Storage Class Bulk-Only Transport specification.

use std::cell::{Cell, RefCell};
use std::ffi::{c_void, CStr, CString};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

use crate::scsi::ScsiError;
use crate::write::log;

#[path = "mac_host.rs"]
mod host;

// ---------------------------------------------------------------------------
// IOKit and CoreFoundation: only what's needed here.

type IoObject = u32;
type KernReturn = i32;
type CfType = *const c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct CfUuidBytes([u8; 16]);

/// The first entries of IOCFPlugInInterface (IOKit/IOCFPlugIn.h).
#[repr(C)]
struct PlugIn {
    _reserved: *mut c_void,
    query_interface: unsafe extern "C" fn(this: *mut c_void, iid: CfUuidBytes, out: *mut *mut c_void) -> i32,
    _add_ref: usize,
    release: unsafe extern "C" fn(this: *mut c_void) -> u32,
}

/// IOUSBDeviceInterface (IOKit/usb/IOUSBLib.h), up to USBDeviceReEnumerate;
/// the entries not used here are kept as placeholders so the rest line up.
#[repr(C)]
struct UsbDevice {
    _reserved: *mut c_void,
    _query_interface: usize,
    _add_ref: usize,
    release: unsafe extern "C" fn(this: *mut c_void) -> u32,
    _async: [usize; 4],
    open: unsafe extern "C" fn(this: *mut c_void) -> i32,
    close: unsafe extern "C" fn(this: *mut c_void) -> i32,
    // GetDeviceClass .. GetNumberOfConfigurations
    _info: [usize; 10],
    get_location_id: unsafe extern "C" fn(this: *mut c_void, location: *mut u32) -> i32,
    get_configuration_descriptor: unsafe extern "C" fn(this: *mut c_void, index: u8, desc: *mut *const u8) -> i32,
    get_configuration: unsafe extern "C" fn(this: *mut c_void, value: *mut u8) -> i32,
    set_configuration: unsafe extern "C" fn(this: *mut c_void, value: u8) -> i32,
    // GetBusFrameNumber, ResetDevice, DeviceRequest, DeviceRequestAsync, CreateInterfaceIterator
    _requests: [usize; 5],
    open_seize: unsafe extern "C" fn(this: *mut c_void) -> i32,
    // DeviceRequestTO .. USBGetSerialNumberStringIndex
    _more: [usize; 7],
    re_enumerate: unsafe extern "C" fn(this: *mut c_void, options: u32) -> i32,
}

// The entries' places, as counted in IOUSBLib.h.
const _: () = {
    let w = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(UsbDevice, open) == 8 * w);
    assert!(std::mem::offset_of!(UsbDevice, get_location_id) == 20 * w);
    assert!(std::mem::offset_of!(UsbDevice, set_configuration) == 23 * w);
    assert!(std::mem::offset_of!(UsbDevice, open_seize) == 29 * w);
    assert!(std::mem::offset_of!(UsbDevice, re_enumerate) == 37 * w);
    assert!(std::mem::offset_of!(PlugIn, release) == 3 * w);
};

/// USBDeviceReEnumerate options (IOKit/usb/USB.h).
const CAPTURE: u32 = 1 << 30;
const RELEASE: u32 = 1 << 29;

const NOT_PRIVILEGED: i32 = 0xe000_02c1_u32 as i32;
const EXCLUSIVE_ACCESS: i32 = 0xe000_02c5_u32 as i32;

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOServiceMatching(name: *const i8) -> *mut c_void;
    fn IOBSDNameMatching(main_port: u32, options: u32, name: *const i8) -> *mut c_void;
    fn IOServiceGetMatchingService(main_port: u32, matching: *mut c_void) -> IoObject;
    fn IOServiceGetMatchingServices(main_port: u32, matching: *mut c_void, it: *mut IoObject) -> KernReturn;
    fn IOIteratorNext(it: IoObject) -> IoObject;
    fn IOObjectRelease(o: IoObject) -> KernReturn;
    fn IOObjectConformsTo(o: IoObject, class: *const i8) -> i32;
    fn IORegistryEntryGetParentEntry(entry: IoObject, plane: *const i8, parent: *mut IoObject) -> KernReturn;
    fn IORegistryEntryGetChildIterator(entry: IoObject, plane: *const i8, it: *mut IoObject) -> KernReturn;
    fn IOObjectGetClass(o: IoObject, name: *mut i8) -> KernReturn;
    fn IORegistryEntryGetRegistryEntryID(entry: IoObject, id: *mut u64) -> KernReturn;
    fn IORegistryEntryCreateCFProperty(entry: IoObject, key: CfType, alloc: CfType, options: u32) -> CfType;
    fn IORegistryEntrySearchCFProperty(entry: IoObject, plane: *const i8, key: CfType, alloc: CfType, options: u32) -> CfType;
    fn IOCreatePlugInInterfaceForService(
        service: IoObject,
        plugin_type: CfType,
        interface_type: CfType,
        out: *mut *mut *mut PlugIn,
        score: *mut i32,
    ) -> KernReturn;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(cf: CfType);
    fn CFGetTypeID(cf: CfType) -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFNumberGetValue(n: CfType, kind: isize, value: *mut c_void) -> u8;
    fn CFStringCreateWithCString(alloc: CfType, s: *const i8, encoding: u32) -> CfType;
    fn CFStringGetCString(s: CfType, buf: *mut i8, size: isize, encoding: u32) -> u8;
    #[allow(clippy::too_many_arguments)]
    fn CFUUIDGetConstantUUIDWithBytes(
        alloc: CfType,
        b0: u8,
        b1: u8,
        b2: u8,
        b3: u8,
        b4: u8,
        b5: u8,
        b6: u8,
        b7: u8,
        b8: u8,
        b9: u8,
        b10: u8,
        b11: u8,
        b12: u8,
        b13: u8,
        b14: u8,
        b15: u8,
    ) -> CfType;
    fn CFUUIDGetUUIDBytes(uuid: CfType) -> CfUuidBytes;
}

const UTF8: u32 = 0x0800_0100;
const SINT64: isize = 4;
const RECURSIVE: u32 = 1;
const PLANE: &CStr = c"IOService";

fn uuid(b: [u8; 16]) -> CfType {
    unsafe {
        CFUUIDGetConstantUUIDWithBytes(
            std::ptr::null(),
            b[0],
            b[1],
            b[2],
            b[3],
            b[4],
            b[5],
            b[6],
            b[7],
            b[8],
            b[9],
            b[10],
            b[11],
            b[12],
            b[13],
            b[14],
            b[15],
        )
    }
}

/// kIOUSBDeviceUserClientTypeID, kIOCFPlugInInterfaceID, kIOUSBDeviceInterfaceID500.
const DEVICE_USER_CLIENT: [u8; 16] = [0x9d, 0xc7, 0xb7, 0x80, 0x9e, 0xc0, 0x11, 0xd4, 0xa5, 0x4f, 0x00, 0x0a, 0x27, 0x05, 0x28, 0x61];
const PLUGIN_INTERFACE: [u8; 16] = [0xc2, 0x44, 0xe8, 0x58, 0x10, 0x9c, 0x11, 0xd4, 0x91, 0xd4, 0x00, 0x50, 0xe4, 0xc6, 0x42, 0x6f];
const DEVICE_INTERFACE: [u8; 16] = [0xa3, 0x3c, 0xf0, 0x47, 0x4b, 0x5b, 0x48, 0xe2, 0xb5, 0x7d, 0x02, 0x07, 0xfc, 0xea, 0xe1, 0x3b];
/// kIOUSBInterfaceUserClientTypeID and kIOUSBInterfaceInterfaceID500 (IOUSBLib.h).
const INTERFACE_USER_CLIENT: [u8; 16] = [0x2d, 0x97, 0x86, 0xc6, 0x9e, 0xf3, 0x11, 0xd4, 0xad, 0x51, 0x00, 0x0a, 0x27, 0x05, 0x28, 0x61];
const INTERFACE_INTERFACE: [u8; 16] = [0x6c, 0x0d, 0x38, 0xc3, 0xb0, 0x93, 0x4e, 0xa7, 0x80, 0x9b, 0x09, 0xfb, 0x5d, 0xdd, 0xac, 0x16];

/// IOUSBInterfaceInterface500's function table (IOUSBLib.h) up to
/// ClearPipeStallBothEnds; entries not used here are placeholders so the
/// rest line up.
#[repr(C)]
struct UsbInterfaceVt {
    _reserved: *mut c_void,
    _query_interface: usize,
    _add_ref: usize,
    release: unsafe extern "C" fn(this: *mut c_void) -> u32,
    _create_async_event_source: usize,
    _get_async_event_source: usize,
    _create_async_port: usize,
    _get_async_port: usize,
    open: unsafe extern "C" fn(this: *mut c_void) -> i32,
    close: unsafe extern "C" fn(this: *mut c_void) -> i32,
    _class_to_number: [usize; 9],
    get_num_endpoints: unsafe extern "C" fn(this: *mut c_void, n: *mut u8) -> i32,
    _location_to_control_async: [usize; 6],
    get_pipe_properties: unsafe extern "C" fn(this: *mut c_void, pipe: u8, direction: *mut u8, number: *mut u8, kind: *mut u8, max_packet: *mut u16, interval: *mut u8) -> i32,
    _status_to_isoch_write: [usize; 10],
    control_request_to: unsafe extern "C" fn(this: *mut c_void, pipe: u8, req: *mut DevRequestTo) -> i32,
    _control_async_to: usize,
    read_pipe_to: unsafe extern "C" fn(this: *mut c_void, pipe: u8, buf: *mut c_void, size: *mut u32, no_data_ms: u32, done_ms: u32) -> i32,
    write_pipe_to: unsafe extern "C" fn(this: *mut c_void, pipe: u8, buf: *const c_void, size: u32, no_data_ms: u32, done_ms: u32) -> i32,
    _async_to: [usize; 3],
    open_seize: unsafe extern "C" fn(this: *mut c_void) -> i32,
    clear_pipe_stall_both_ends: unsafe extern "C" fn(this: *mut c_void, pipe: u8) -> i32,
}

/// IOUSBDevRequestTO (IOKit/usb/USB.h).
#[repr(C)]
struct DevRequestTo {
    request_type: u8,
    request: u8,
    value: u16,
    index: u16,
    length: u16,
    data: *mut c_void,
    done: u32,
    no_data_ms: u32,
    done_ms: u32,
}

const _: () = {
    let w = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(UsbInterfaceVt, open) == 8 * w);
    assert!(std::mem::offset_of!(UsbInterfaceVt, close) == 9 * w);
    assert!(std::mem::offset_of!(UsbInterfaceVt, get_num_endpoints) == 19 * w);
    assert!(std::mem::offset_of!(UsbInterfaceVt, get_pipe_properties) == 26 * w);
    assert!(std::mem::offset_of!(UsbInterfaceVt, control_request_to) == 37 * w);
    assert!(std::mem::offset_of!(UsbInterfaceVt, read_pipe_to) == 39 * w);
    assert!(std::mem::offset_of!(UsbInterfaceVt, write_pipe_to) == 40 * w);
    assert!(std::mem::offset_of!(UsbInterfaceVt, open_seize) == 44 * w);
    assert!(std::mem::offset_of!(UsbInterfaceVt, clear_pipe_stall_both_ends) == 45 * w);
};

const PIPE_STALLED: i32 = 0xe000_404f_u32 as i32;
const TRANSACTION_TIMED_OUT: i32 = 0xe000_4051_u32 as i32;
const TIMED_OUT: i32 = 0xe000_02d6_u32 as i32;
const ABORTED: i32 = 0xe000_02eb_u32 as i32;

/// One of the recorder's interfaces opened directly through IOKit (the way
/// in if the USB library can't claim it). Closed and released when dropped.
struct OwnInterface {
    raw: *mut c_void,
    opened: bool,
    /// Endpoint address to IOKit pipe number.
    pipes: Vec<(u8, u8)>,
}

impl OwnInterface {
    /// Open the interface, saying how each step went in `say`.
    fn open(dev: &Service, number: i64, say: &mut Vec<String>) -> Option<OwnInterface> {
        let Some(intf) = children(dev.0).into_iter().find(|c| number_of(c) == Some(number) && class_of(c.0).contains("Interface")) else {
            say.push(format!("interface {number} isn't in the registry"));
            return None;
        };
        say.push(format!("interface {number} is entry {:#x} ({})", intf.id(), class_of(intf.0)));
        let mut plugin: *mut *mut PlugIn = std::ptr::null_mut();
        let mut score = 0;
        let r = unsafe { IOCreatePlugInInterfaceForService(intf.0, uuid(INTERFACE_USER_CLIENT), uuid(PLUGIN_INTERFACE), &mut plugin, &mut score) };
        say.push(format!("connection {r:#x}"));
        if r != 0 || plugin.is_null() {
            return None;
        }
        let mut raw: *mut c_void = std::ptr::null_mut();
        let q = unsafe { ((**plugin).query_interface)(plugin.cast(), CFUUIDGetUUIDBytes(uuid(INTERFACE_INTERFACE)), &mut raw) };
        unsafe { ((**plugin).release)(plugin.cast()) };
        say.push(format!("functions {q:#x}"));
        if q != 0 || raw.is_null() {
            return None;
        }
        let mut me = OwnInterface { raw, opened: false, pipes: Vec::new() };
        let mut o = unsafe { (me.vt().open)(raw) };
        say.push(format!("open {o:#x}"));
        if o != 0 {
            o = unsafe { (me.vt().open_seize)(raw) };
            say.push(format!("open, insisting {o:#x}"));
        }
        if o != 0 {
            return None;
        }
        me.opened = true;
        let mut n = 0u8;
        unsafe { (me.vt().get_num_endpoints)(raw, &mut n) };
        for pipe in 1..=n {
            let (mut dir, mut num, mut kind, mut max, mut interval) = (0u8, 0u8, 0u8, 0u16, 0u8);
            if unsafe { (me.vt().get_pipe_properties)(raw, pipe, &mut dir, &mut num, &mut kind, &mut max, &mut interval) } == 0 {
                let address = num | if dir == 1 { 0x80 } else { 0 };
                me.pipes.push((address, pipe));
            }
        }
        say.push(format!("pipes {:x?}", me.pipes));
        Some(me)
    }

    fn vt(&self) -> &UsbInterfaceVt {
        unsafe { &**(self.raw as *mut *mut UsbInterfaceVt) }
    }

    fn pipe(&self, ep: u8) -> u8 {
        self.pipes.iter().find(|p| p.0 == ep).map(|p| p.1).unwrap_or(0)
    }

    fn judge<T>(r: i32, done: impl FnOnce() -> T) -> Got<T> {
        match r {
            0 => Got::Done(done()),
            PIPE_STALLED => Got::Stall,
            TRANSACTION_TIMED_OUT | TIMED_OUT | ABORTED => Got::Late,
            r => Got::Broken(format!("IOKit error {r:#x}")),
        }
    }

    fn write(&self, ep: u8, data: &[u8], timeout: Duration) -> Got<usize> {
        let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
        let r = unsafe { (self.vt().write_pipe_to)(self.raw, self.pipe(ep), data.as_ptr().cast(), data.len() as u32, ms, ms) };
        Self::judge(r, || data.len())
    }

    fn read(&self, ep: u8, len: usize, timeout: Duration) -> Got<Vec<u8>> {
        let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
        let mut buf = vec![0u8; len];
        let mut size = len as u32;
        let r = unsafe { (self.vt().read_pipe_to)(self.raw, self.pipe(ep), buf.as_mut_ptr().cast(), &mut size, ms, ms) };
        Self::judge(r, || {
            buf.truncate(size as usize);
            buf
        })
    }

    fn clear(&self, ep: u8) -> i32 {
        unsafe { (self.vt().clear_pipe_stall_both_ends)(self.raw, self.pipe(ep)) }
    }

    fn class_out(&self, request: u8, index: u16) -> i32 {
        let mut req = DevRequestTo {
            request_type: 0x21, // host to device, class, interface
            request,
            value: 0,
            index,
            length: 0,
            data: std::ptr::null_mut(),
            done: 0,
            no_data_ms: 5000,
            done_ms: 5000,
        };
        unsafe { (self.vt().control_request_to)(self.raw, 0, &mut req) }
    }
}

impl Drop for OwnInterface {
    fn drop(&mut self) {
        unsafe {
            if self.opened {
                (self.vt().close)(self.raw);
            }
            (self.vt().release)(self.raw);
        }
    }
}

/// Try opening one of the device's interfaces directly and say how each
/// step went (then close it again for the USB library to claim), so a
/// refusal shows exactly where it comes from.
fn probe_interface(dev: &Service, number: i64) -> String {
    let mut say = Vec::new();
    drop(OwnInterface::open(dev, number, &mut say));
    say.join(", ")
}

fn number_of(s: &Service) -> Option<i64> {
    number(s.0, "bInterfaceNumber")
}

/// A CoreFoundation string for a registry key (released when dropped).
struct Key(CfType);

impl Key {
    fn new(s: &str) -> Key {
        let c = CString::new(s).unwrap_or_default();
        Key(unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) })
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

fn cf_number(v: CfType) -> Option<i64> {
    if v.is_null() {
        return None;
    }
    let mut n = 0i64;
    let ok = unsafe { CFGetTypeID(v) == CFNumberGetTypeID() && CFNumberGetValue(v, SINT64, (&mut n as *mut i64).cast()) != 0 };
    unsafe { CFRelease(v) };
    ok.then_some(n)
}

fn cf_string(v: CfType) -> Option<String> {
    if v.is_null() {
        return None;
    }
    let mut buf = [0i8; 512];
    let ok = unsafe { CFGetTypeID(v) == CFStringGetTypeID() && CFStringGetCString(v, buf.as_mut_ptr(), buf.len() as isize, UTF8) != 0 };
    unsafe { CFRelease(v) };
    ok.then(|| unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned())
}

fn number(entry: IoObject, key: &str) -> Option<i64> {
    let k = Key::new(key);
    cf_number(unsafe { IORegistryEntryCreateCFProperty(entry, k.0, std::ptr::null(), 0) })
}

fn text(entry: IoObject, key: &str) -> Option<String> {
    let k = Key::new(key);
    cf_string(unsafe { IORegistryEntryCreateCFProperty(entry, k.0, std::ptr::null(), 0) })
}

/// An IOKit object, released when dropped.
struct Service(IoObject);

impl Drop for Service {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { IOObjectRelease(self.0) };
        }
    }
}

impl Service {
    fn id(&self) -> u64 {
        let mut id = 0u64;
        unsafe { IORegistryEntryGetRegistryEntryID(self.0, &mut id) };
        id
    }

    fn is_usb_device(&self) -> bool {
        unsafe { IOObjectConformsTo(self.0, c"IOUSBHostDevice".as_ptr()) != 0 || IOObjectConformsTo(self.0, c"IOUSBDevice".as_ptr()) != 0 }
    }

    fn parent(&self) -> Option<Service> {
        let mut p = 0;
        (unsafe { IORegistryEntryGetParentEntry(self.0, PLANE.as_ptr(), &mut p) } == 0 && p != 0).then_some(Service(p))
    }

    /// The first BSD disk name anywhere below this object ("disk5").
    fn disk_below(&self) -> Option<String> {
        let k = Key::new("BSD Name");
        cf_string(unsafe { IORegistryEntrySearchCFProperty(self.0, PLANE.as_ptr(), k.0, std::ptr::null(), RECURSIVE) })
    }
}

/// The USB device on this port, if one is there now (the newest registry
/// entry, if an old one is still on its way out).
fn usb_device_at(location: u32) -> Option<Service> {
    usb_devices_at(location).into_iter().max_by_key(|s| s.id())
}

/// Every registry entry for a USB device on this port (there can briefly be
/// two while a device re-enumerates).
fn usb_devices_at(location: u32) -> Vec<Service> {
    for class in [c"IOUSBHostDevice", c"IOUSBDevice"] {
        let mut it = 0;
        if unsafe { IOServiceGetMatchingServices(0, IOServiceMatching(class.as_ptr()), &mut it) } != 0 {
            continue;
        }
        let it = Service(it);
        let mut found = Vec::new();
        loop {
            let s = unsafe { IOIteratorNext(it.0) };
            if s == 0 {
                break;
            }
            let s = Service(s);
            if number(s.0, "locationID") == Some(location as i64) {
                found.push(s);
            }
        }
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

/// The IOKit class of an object ("IOUSBHostInterface").
fn class_of(o: IoObject) -> String {
    let mut name = [0i8; 128];
    if unsafe { IOObjectGetClass(o, name.as_mut_ptr()) } != 0 {
        return "?".into();
    }
    unsafe { CStr::from_ptr(name.as_ptr()) }.to_string_lossy().into_owned()
}

/// The objects directly below this one.
fn children(o: IoObject) -> Vec<Service> {
    let mut it = 0;
    if unsafe { IORegistryEntryGetChildIterator(o, PLANE.as_ptr(), &mut it) } != 0 {
        return Vec::new();
    }
    let it = Service(it);
    let mut out = Vec::new();
    loop {
        let c = unsafe { IOIteratorNext(it.0) };
        if c == 0 {
            break;
        }
        out.push(Service(c));
    }
    out
}

/// What's attached to the device's interfaces: "interface 0: IOUSBMassStorageInterfaceNub"
/// means macOS's own storage driver has it; "interface 0: no driver" means it's free.
fn drivers_of(dev: &Service) -> String {
    let mut parts = Vec::new();
    for c in children(dev.0) {
        let class = class_of(c.0);
        if class.contains("Interface") {
            let n = number(c.0, "bInterfaceNumber").unwrap_or(-1);
            let below: Vec<String> = children(c.0).iter().map(|d| class_of(d.0)).collect();
            parts.push(format!("interface {n}: {}", if below.is_empty() { "no driver".to_string() } else { below.join(", ") }));
        } else {
            parts.push(class);
        }
    }
    if parts.is_empty() {
        "no interfaces (not configured)".into()
    } else {
        parts.join("; ")
    }
}

/// True when no macOS driver holds the device or any of its interfaces: no
/// device-level driver (such as AppleUSBHostCompositeDevice) and nothing
/// below an interface (such as IOUSBMassStorageInterfaceNub). Programs'
/// connections ("user clients") don't count.
fn drivers_off(dev: &Service) -> bool {
    let driver = |c: &Service| !class_of(c.0).contains("UserClient");
    let interface = |c: &Service| {
        let k = class_of(c.0);
        k.contains("USBHostInterface") || k == "IOUSBInterface"
    };
    children(dev.0).iter().filter(|c| driver(c)).all(|c| interface(c) && !children(c.0).iter().any(driver))
}

// ---------------------------------------------------------------------------
// Which disk and which recorder the disc is on (the writer, with the disc mounted).

/// The disc's disk and the recorder it's in.
#[derive(Clone, Debug)]
pub struct Disk {
    /// The whole disk, "disk4".
    pub whole: String,
    /// The mounted part, "/dev/disk4s1".
    pub source: String,
    /// The recorder's USB port (its IOKit location id).
    pub location: u32,
    pub vendor: u16,
    pub product: u16,
    pub name: String,
}

/// (mounted from, mounted on) for the filesystem holding this path.
fn statfs(p: &Path) -> Option<(String, String)> {
    let c = CString::new(p.as_os_str().as_encoded_bytes()).ok()?;
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let s = |b: &[libc::c_char]| unsafe { CStr::from_ptr(b.as_ptr()) }.to_string_lossy().into_owned();
    Some((s(&st.f_mntfromname), s(&st.f_mntonname)))
}

/// Every mounted filesystem: (mounted from, mounted on).
fn mounts() -> Vec<(String, String)> {
    let mut buf: *mut libc::statfs = std::ptr::null_mut();
    let n = unsafe { libc::getmntinfo(&mut buf, libc::MNT_NOWAIT) };
    if n <= 0 || buf.is_null() {
        return Vec::new();
    }
    let all = unsafe { std::slice::from_raw_parts(buf, n as usize) };
    let s = |b: &[libc::c_char]| unsafe { CStr::from_ptr(b.as_ptr()) }.to_string_lossy().into_owned();
    all.iter().map(|m| (s(&m.f_mntfromname), s(&m.f_mntonname))).collect()
}

/// "/dev/disk4s1" -> "disk4".
pub fn whole_disk(source: &str) -> Option<String> {
    let name = source.strip_prefix("/dev/")?;
    let rest = name.strip_prefix("disk")?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    (!digits.is_empty()).then(|| format!("disk{digits}"))
}

fn disk_of(root: &Path) -> Result<Disk, String> {
    let (source, on) = statfs(root).ok_or_else(|| format!("Couldn't find which disk {} is on", root.display()))?;
    if Path::new(&on) != root {
        log(&format!("  note: {} is inside {on}, not the top of the disc", root.display()));
    }
    let whole = whole_disk(&source).ok_or_else(|| format!("{} isn't on a disk this writer knows ({source})", root.display()))?;
    let c = CString::new(whole.as_str()).unwrap_or_default();
    let media = Service(unsafe { IOServiceGetMatchingService(0, IOBSDNameMatching(0, 0, c.as_ptr())) });
    if media.0 == 0 {
        return Err(format!("macOS didn't list the disk {whole}"));
    }
    // Up from the disk to the USB device it belongs to.
    let mut at = media;
    for _ in 0..40 {
        if at.is_usb_device() {
            let location = number(at.0, "locationID").ok_or("The recorder's USB port number is missing")? as u32;
            return Ok(Disk {
                whole,
                source,
                location,
                vendor: number(at.0, "idVendor").unwrap_or(0) as u16,
                product: number(at.0, "idProduct").unwrap_or(0) as u16,
                name: text(at.0, "USB Product Name").or_else(|| text(at.0, "kUSBProductString")).unwrap_or_else(|| "USB device".into()),
            });
        }
        match at.parent() {
            Some(p) => at = p,
            None => break,
        }
    }
    Err(format!("The disk {whole} isn't on a USB device, so it isn't a Hi-MD recorder"))
}

// ---------------------------------------------------------------------------
// The writer's side: the Drive the rest of the writer uses.

/// The administrator's USB helper (`--mac-broker`), started (with macOS's
/// password prompt) the first time a job needs the recorder's commands. It
/// takes the recorder over and gives it back when asked, and never touches
/// the disc's files. It talks to the writer through two named pipes in a
/// private folder, and notes what it does in a log there, which is copied
/// into the Hi-MD log as it grows.
struct Broker {
    to: std::fs::File,
    from: std::fs::File,
    dir: PathBuf,
    relay: Option<std::thread::JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
}

/// What the helper writes in its log as it ends.
const HELPER_ENDED: &str = "helper finished";

impl Broker {
    fn start() -> Result<Broker, ScsiError> {
        use std::os::unix::fs::PermissionsExt;
        let other = |e: String| {
            log(&format!("  {e}"));
            ScsiError::Other(e)
        };
        let exe = std::env::current_exe().map_err(|e| other(format!("Couldn't find the writer program: {e}")))?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join("disc-harbor").join(format!("usb-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| other(format!("Couldn't make a folder for the USB helper: {e}")))?;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        for name in ["to", "from"] {
            let c = CString::new(dir.join(name).as_os_str().as_encoded_bytes()).unwrap_or_default();
            if unsafe { libc::mkfifo(c.as_ptr(), 0o600) } != 0 {
                return Err(other(format!("Couldn't make a pipe for the USB helper: {}", std::io::Error::last_os_error())));
            }
        }
        let log_file = dir.join("helper.log");
        let _ = std::fs::write(&log_file, b"");
        let stop = Arc::new(AtomicBool::new(false));
        let ended = Arc::new(AtomicBool::new(false));
        let relay = {
            let (stop, ended, path) = (stop.clone(), ended.clone(), log_file.clone());
            std::thread::spawn(move || relay_log(&path, &stop, &ended))
        };
        let q = |p: &Path| format!("'{}'", p.display().to_string().replace('\'', r"'\''"));
        let shell = format!("{} --mac-broker {} </dev/null >/dev/null 2>>{} &", q(&exe), q(&dir), q(&log_file));
        let apple = |s: &str| s.replace('\\', r"\\").replace('"', "\\\"");
        let script = format!(
            "do shell script \"{}\" with administrator privileges with prompt \"{}\"",
            apple(&shell),
            apple("Disc Harbor needs an administrator's password to send the Hi-MD recorder its disc commands (macOS only lets the administrator take a USB disc over).")
        );
        log("  asking macOS for an administrator's password, for the USB helper");
        let t = Instant::now();
        let asked = Command::new("/usr/bin/osascript").arg("-e").arg(&script).stdin(Stdio::null()).output();
        let mut broker = Broker {
            to: std::fs::File::open("/dev/null").map_err(|e| other(e.to_string()))?,
            from: std::fs::File::open("/dev/null").map_err(|e| other(e.to_string()))?,
            dir,
            relay: Some(relay),
            stop,
            ended,
        };
        match asked {
            Ok(o) if o.status.success() => log(&format!("  the USB helper was started ({:.1} s)", t.elapsed().as_secs_f32())),
            Ok(o) => {
                let said = String::from_utf8_lossy(&o.stderr).trim().to_string();
                broker.finish();
                if said.contains("-128") {
                    log("  the password wasn't given");
                    return Err(ScsiError::Other("Writing this format on a Mac needs an administrator's password, and it wasn't given, so nothing was written".into()));
                }
                return Err(other(format!("macOS couldn't start the USB helper as administrator ({said})")));
            }
            Err(e) => {
                broker.finish();
                return Err(other(format!("Couldn't ask for the administrator's password (osascript: {e})")));
            }
        }
        // Both sides open "to" first, then "from"; give up if the helper never does.
        let (tx, rx) = std::sync::mpsc::channel();
        let (to_path, from_path) = (broker.dir.join("to"), broker.dir.join("from"));
        std::thread::spawn(move || {
            let r = std::fs::OpenOptions::new().write(true).open(&to_path).and_then(|to| Ok((to, std::fs::File::open(&from_path)?)));
            let _ = tx.send(r);
        });
        match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(Ok((to, from))) => {
                broker.to = to;
                broker.from = from;
                Ok(broker)
            }
            Ok(Err(e)) => {
                broker.finish();
                Err(other(format!("Couldn't reach the USB helper: {e}")))
            }
            Err(_) => {
                broker.finish();
                Err(other("The USB helper didn't answer within 30 s (the Hi-MD log has its notes)".into()))
            }
        }
    }

    fn send(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.to.write_all(bytes)?;
        self.to.flush()
    }

    fn read(&mut self) -> std::io::Result<Message> {
        read_message(&mut self.from)
    }

    /// Close the pipes (the helper then gives back anything it holds and
    /// ends), copy the last of its log, and tidy up.
    fn finish(mut self) {
        let null = || std::fs::File::open("/dev/null");
        if let (Ok(a), Ok(b)) = (null(), null()) {
            drop(std::mem::replace(&mut self.to, a));
            drop(std::mem::replace(&mut self.from, b));
        }
        let start = Instant::now();
        while !self.ended.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(100));
        }
        self.stop.store(true, Ordering::SeqCst);
        if let Some(r) = self.relay.take() {
            let _ = r.join();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Copy the helper's log lines into the Hi-MD log as they come.
fn relay_log(path: &Path, stop: &AtomicBool, ended: &AtomicBool) {
    let mut at = 0u64;
    let mut rest = String::new();
    loop {
        let last = stop.load(Ordering::SeqCst);
        if let Ok(mut f) = std::fs::File::open(path) {
            use std::io::Seek;
            if f.seek(std::io::SeekFrom::Start(at)).is_ok() {
                let mut buf = Vec::new();
                let _ = f.read_to_end(&mut buf);
                at += buf.len() as u64;
                rest.push_str(&String::from_utf8_lossy(&buf));
            }
        }
        while let Some(i) = rest.find('\n') {
            let line: String = rest.drain(..=i).collect();
            let line = line.trim_end();
            if line == HELPER_ENDED {
                ended.store(true, Ordering::SeqCst);
            }
            if !line.trim().is_empty() {
                log(&format!("    usb: {line}"));
            }
        }
        if last {
            if !rest.trim().is_empty() {
                log(&format!("    usb: {}", rest.trim()));
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Ask macOS not to index the disc or keep a change log on it. Each time the
/// recorder is handed back the disc mounts afresh, and Spotlight and the
/// file-events log would otherwise read through it again (the seeking you hear).
/// These are the two standard marker files macOS looks for; the recorder ignores them.
fn quiet_disc(root: &Path) {
    let mut done = Vec::new();
    let never = root.join(".metadata_never_index");
    if never.exists() || std::fs::write(&never, b"").is_ok() {
        done.push("no Spotlight indexing");
    }
    let events = root.join(".fseventsd");
    let no_log = events.join("no_log");
    if no_log.exists() || (std::fs::create_dir_all(&events).is_ok() && std::fs::write(&no_log, b"").is_ok()) {
        done.push("no file-events log");
    }
    log(&format!("  asked macOS to leave the disc alone: {}", if done.is_empty() { "couldn't write the marker files".to_string() } else { done.join(", ") }));
}

pub struct Drive {
    root: PathBuf,
    disk: RefCell<Disk>,
    broker: RefCell<Option<Broker>>,
    /// The link number while the helper has the recorder.
    linked: Cell<Option<u32>>,
    links: Cell<u32>,
    handshake_link: Cell<Option<u32>>,
}

impl Drive {
    /// Find the recorder behind the mounted disc. Nothing is taken over yet.
    /// (The writer runs as the person, so it can use the disc's files with
    /// the permission they gave Disc Harbor; only the USB helper is root.)
    pub fn open(root: &Path) -> Result<Drive, ScsiError> {
        let disk = disk_of(root).map_err(|e| {
            log(&format!("  couldn't find the recorder: {e}"));
            ScsiError::Other(e)
        })?;
        log(&format!(
            "  recorder: {} ({:04x}:{:04x}) on USB port {:#010x}, disc {} ({}) on {}, macOS {}",
            disk.name,
            disk.vendor,
            disk.product,
            disk.location,
            disk.whole,
            disk.source,
            root.display(),
            macos_version()
        ));
        if disk.vendor != 0x054c && disk.vendor != 0x0411 {
            log("  note: not a Sony (or Buffalo) device; carrying on in case it's a recorder");
        }
        quiet_disc(root);
        Ok(Drive {
            root: root.to_path_buf(),
            disk: RefCell::new(disk),
            broker: RefCell::new(None),
            linked: Cell::new(None),
            links: Cell::new(0),
            handshake_link: Cell::new(None),
        })
    }

    /// Make macOS write everything it has cached for the disc (the disc is
    /// unmounted, which saves the rest, before the recorder is taken over).
    pub fn flush(&self) {
        unsafe { libc::sync() };
    }

    fn current_link(&self) -> Option<u32> {
        self.linked.get()
    }

    /// Remember which link the handshake just made was on.
    pub fn note_handshake(&self) {
        self.handshake_link.set(self.current_link());
    }

    /// Is the last handshake's session still open? Not once the recorder has
    /// been handed back to macOS: that restarts the recorder's USB side.
    pub fn handshake_valid(&self) -> bool {
        self.current_link().is_some() && self.current_link() == self.handshake_link.get()
    }

    /// Take the recorder over from macOS, if that hasn't been done.
    fn connect(&self) -> Result<(), ScsiError> {
        if self.linked.get().is_some() {
            return Ok(());
        }
        // The disc may have a new disk number after the last hand-back.
        if let Ok(d) = disk_of(&self.root) {
            *self.disk.borrow_mut() = d;
        }
        let disk = self.disk.borrow().clone();
        let n = self.links.get() + 1;
        self.links.set(n);
        log(&format!("  link {n}: taking the recorder over from macOS for its disc commands ({}, USB port {:#010x})", disk.whole, disk.location));
        self.flush();
        if self.broker.borrow().is_none() {
            let b = Broker::start()?;
            *self.broker.borrow_mut() = Some(b);
        }
        let t = Instant::now();
        let mut req = vec![b'L'];
        req.extend_from_slice(&disk.location.to_le_bytes());
        req.extend_from_slice(&(disk.whole.len() as u32).to_le_bytes());
        req.extend_from_slice(disk.whole.as_bytes());
        let reply = {
            let mut slot = self.broker.borrow_mut();
            let b = slot.as_mut().expect("started");
            b.send(&req).and_then(|_| b.read())
        };
        match reply {
            Ok(Message::Ready(what)) => {
                log(&format!("  link {n}: ready after {:.1} s ({what})", t.elapsed().as_secs_f32()));
                self.linked.set(Some(n));
                Ok(())
            }
            Ok(Message::Failed(kind, e)) => {
                log(&format!("  link {n}: couldn't take the recorder over: {e}"));
                let _ = self.wait_for_disc();
                Err(kind.error(e))
            }
            Ok(Message::Answer(..)) | Err(_) => {
                log(&format!("  link {n}: the USB helper stopped answering"));
                self.lost();
                Err(ScsiError::Other("The USB helper stopped before it was ready (the Hi-MD log has its notes)".into()))
            }
        }
    }

    /// The helper has gone: macOS takes the recorder back when it ends.
    fn lost(&self) {
        self.linked.set(None);
        let gone = self.broker.borrow_mut().take();
        if let Some(b) = gone {
            b.finish();
        }
        let _ = self.wait_for_disc();
    }

    /// Send one command; (SCSI status, sense data, data read).
    pub fn command(&self, cdb: &[u8; 16], data_in: bool, len: usize, out: &[u8]) -> Result<(u8, [u8; 32], Vec<u8>), ScsiError> {
        self.connect()?;
        let mut req = Vec::with_capacity(26 + out.len());
        req.push(b'C');
        req.push(data_in as u8);
        req.extend_from_slice(&(len as u32).to_le_bytes());
        req.extend_from_slice(&(out.len() as u32).to_le_bytes());
        req.extend_from_slice(cdb);
        req.extend_from_slice(out);
        let reply = {
            let mut slot = self.broker.borrow_mut();
            match slot.as_mut() {
                Some(b) => b.send(&req).and_then(|_| b.read()),
                None => Err(std::io::Error::other("no helper")),
            }
        };
        match reply {
            Ok(Message::Answer(status, sense, data)) => Ok((status, sense, data)),
            Ok(Message::Failed(kind, e)) => Err(kind.error(e)),
            Ok(Message::Ready(_)) | Err(_) => {
                log(&format!("  link {:?}: the USB helper stopped answering", self.linked.get()));
                self.lost();
                Err(ScsiError::Other("Lost the connection to the recorder (the Hi-MD log has the details)".into()))
            }
        }
    }

    /// The next steps use the disc's files: give the recorder back to macOS
    /// and wait until the disc is mounted again.
    pub fn use_files(&self) -> Result<(), String> {
        let Some(n) = self.linked.take() else { return Ok(()) };
        log(&format!("  link {n}: giving the recorder back to macOS so the disc's files can be used"));
        let t = Instant::now();
        let reply = {
            let mut slot = self.broker.borrow_mut();
            match slot.as_mut() {
                Some(b) => b.send(b"X").and_then(|_| b.read()),
                None => Err(std::io::Error::other("no helper")),
            }
        };
        match reply {
            Ok(Message::Ready(what)) => log(&format!("  link {n}: {what} ({:.1} s)", t.elapsed().as_secs_f32())),
            Ok(Message::Failed(_, e)) => log(&format!("  link {n}: {e}")),
            _ => {
                log(&format!("  link {n}: the USB helper stopped answering; macOS takes the recorder back as it ends"));
                let gone = self.broker.borrow_mut().take();
                if let Some(b) = gone {
                    b.finish();
                }
            }
        }
        self.wait_for_disc()
    }

    /// Wait for macOS to mount the disc where it was; help it along if it doesn't.
    fn wait_for_disc(&self) -> Result<(), String> {
        let start = Instant::now();
        let mut nudged = 0;
        loop {
            if disc_mounted_at(&self.root) {
                log(&format!("  the disc is mounted again at {} ({:.1} s)", self.root.display(), start.elapsed().as_secs_f32()));
                return Ok(());
            }
            let waited = start.elapsed();
            if waited > Duration::from_secs(90) {
                let e = format!(
                    "macOS didn't mount the Hi-MD disc again at {} (waited 90 s). Unplug the recorder and plug it in again, then press \"Finish the disc\" if Disc Harbor offers it",
                    self.root.display()
                );
                log(&format!("  {e}"));
                return Err(e);
            }
            if (nudged == 0 && waited > Duration::from_secs(15)) || (nudged == 1 && waited > Duration::from_secs(45)) {
                nudged += 1;
                self.nudge_mount();
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// The disc hasn't come back by itself: mount it (at its old place).
    fn nudge_mount(&self) {
        let location = self.disk.borrow().location;
        let Some(dev) = usb_device_at(location) else {
            log(&format!("  the recorder isn't on USB port {location:#010x} yet"));
            return;
        };
        let Some(whole) = dev.disk_below() else {
            log("  the recorder is back, but macOS hasn't made a disk for it yet");
            return;
        };
        let whole = whole_disk(&format!("/dev/{whole}")).unwrap_or(whole);
        let elsewhere: Vec<(String, String)> = mounts().into_iter().filter(|(from, _)| whole_disk(from).as_deref() == Some(whole.as_str())).collect();
        if let Some((from, on)) = elsewhere.first() {
            log(&format!("  the disc came back at {on} instead of {}; moving it back", self.root.display()));
            run_diskutil(&["unmount", from]);
            let _ = std::fs::create_dir_all(&self.root);
            run_diskutil(&["mount", "-mountPoint", &self.root.display().to_string(), from]);
        } else {
            log(&format!("  asking macOS to mount {whole}"));
            run_diskutil(&["mountDisk", &format!("/dev/{whole}")]);
        }
    }
}

impl Drop for Drive {
    fn drop(&mut self) {
        let _ = self.use_files();
        if let Some(b) = self.broker.borrow_mut().take() {
            b.finish();
        }
    }
}

/// The disc is mounted at `root` with its Hi-MD folder there.
fn disc_mounted_at(root: &Path) -> bool {
    statfs(root).is_some_and(|(_, on)| Path::new(&on) == root) && ["HMDHIFI", "hmdhifi"].iter().any(|d| root.join(d).is_dir())
}

fn macos_version() -> String {
    Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "?".into())
}

/// Run diskutil, noting what it said; true if it worked.
fn run_diskutil(args: &[&str]) -> bool {
    match Command::new("/usr/sbin/diskutil").args(args).output() {
        Ok(o) => {
            let said = format!("{} {}", String::from_utf8_lossy(&o.stdout).trim(), String::from_utf8_lossy(&o.stderr).trim());
            log(&format!("  diskutil {}: {} ({})", args.join(" "), said.trim(), o.status));
            o.status.success()
        }
        Err(e) => {
            log(&format!("  couldn't run diskutil: {e}"));
            false
        }
    }
}

// ---------------------------------------------------------------------------
// The pipe between the writer and the helper.
//
// Writer to helper:  'C', data_in u8, length u32, out length u32, cdb [16], out bytes.
// Helper to writer:  'R', text                      ready
//                    'E', kind u8, text             failed (kind: 0 other, 1 busy, 2 needs root)
//                    'A', status u8, sense [32], data   the command's answer
// Numbers are little-endian; text and data have a u32 length first.

#[derive(Clone, Copy)]
enum Kind {
    Other = 0,
    Busy = 1,
    Root = 2,
}

impl Kind {
    fn of(b: u8) -> Kind {
        match b {
            1 => Kind::Busy,
            2 => Kind::Root,
            _ => Kind::Other,
        }
    }

    fn error(self, e: String) -> ScsiError {
        match self {
            Kind::Other => ScsiError::Other(e),
            Kind::Busy => ScsiError::Busy(e),
            // Not NeedsAdmin: the writer itself mustn't run as root on a Mac
            // (macOS then keeps it away from the disc's files).
            Kind::Root => ScsiError::Other(format!("{e} (the USB helper didn't get administrator rights)")),
        }
    }
}

enum Message {
    Ready(String),
    Failed(Kind, String),
    Answer(u8, [u8; 32], Vec<u8>),
}

fn read_u32(r: &mut impl Read) -> std::io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_bytes(r: &mut impl Read, limit: usize) -> std::io::Result<Vec<u8>> {
    let n = read_u32(r)? as usize;
    if n > limit {
        return Err(std::io::Error::other("too long"));
    }
    let mut v = vec![0u8; n];
    r.read_exact(&mut v)?;
    Ok(v)
}

fn read_message(r: &mut impl Read) -> std::io::Result<Message> {
    let mut tag = [0u8; 1];
    r.read_exact(&mut tag)?;
    match tag[0] {
        b'R' => Ok(Message::Ready(String::from_utf8_lossy(&read_bytes(r, 1 << 16)?).into_owned())),
        b'E' => {
            let mut k = [0u8; 1];
            r.read_exact(&mut k)?;
            Ok(Message::Failed(Kind::of(k[0]), String::from_utf8_lossy(&read_bytes(r, 1 << 16)?).into_owned()))
        }
        b'A' => {
            let mut status = [0u8; 1];
            r.read_exact(&mut status)?;
            let mut sense = [0u8; 32];
            r.read_exact(&mut sense)?;
            Ok(Message::Answer(status[0], sense, read_bytes(r, MAX_DATA)?))
        }
        t => Err(std::io::Error::other(format!("unexpected message {t:#04x}"))),
    }
}

fn write_text(w: &mut impl Write, tag: u8, kind: Option<Kind>, s: &str) -> std::io::Result<()> {
    let mut v = vec![tag];
    if let Some(k) = kind {
        v.push(k as u8);
    }
    v.extend_from_slice(&(s.len() as u32).to_le_bytes());
    v.extend_from_slice(s.as_bytes());
    w.write_all(&v)?;
    w.flush()
}

/// The largest command data either side accepts.
const MAX_DATA: usize = 1 << 20;

// ---------------------------------------------------------------------------
// The helper's side: taking the recorder over and speaking Bulk-Only Transport.

/// Wakes the waiting thread when a transfer completes.
struct ThreadWaker(std::thread::Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

/// Wait for a queue's transfer, up to `timeout`; None if it took too long
/// (it's cancelled then).
macro_rules! waiter {
    ($name:ident, $req:ty, $resp:ty) => {
        fn $name(q: &mut nusb::transfer::Queue<$req>, timeout: Duration) -> Option<nusb::transfer::Completion<$resp>> {
            let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
            let mut cx = Context::from_waker(&waker);
            let end = Instant::now() + timeout;
            loop {
                if let Poll::Ready(c) = q.poll_next(&mut cx) {
                    return Some(c);
                }
                let now = Instant::now();
                if now >= end {
                    break;
                }
                std::thread::park_timeout(end - now);
            }
            q.cancel_all();
            let end = Instant::now() + Duration::from_secs(5);
            while q.pending() > 0 && Instant::now() < end {
                if q.poll_next(&mut cx).is_pending() {
                    std::thread::park_timeout(Duration::from_millis(50));
                }
            }
            None
        }
    };
}

waiter!(wait_in, nusb::transfer::RequestBuffer, Vec<u8>);
waiter!(wait_out, Vec<u8>, nusb::transfer::ResponseBuffer);

/// How one part of a USB exchange went.
enum Got<T> {
    Done(T),
    Stall,
    Late,
    Broken(String),
}

/// Why a command couldn't be exchanged.
enum Fault {
    /// No answer in time (the recorder was busy, or stuck).
    Late(String),
    Broken(String),
}

/// The recorder's mass-storage interface, taken over.
struct Bot {
    link: Link,
    number: u8,
    ep_in: u8,
    ep_out: u8,
    tag: u32,
}

/// How the helper reaches the recorder's interface: through the USB
/// library, or directly through IOKit when the library can't claim it.
enum Link {
    Library(nusb::Interface),
    Direct(OwnInterface),
    /// Through Apple's IOUSBHost framework (the usual way from 0.1.20).
    Host(host::HostDevice),
}

impl Bot {
    fn send(&self, data: Vec<u8>, timeout: Duration) -> Got<usize> {
        let iface = match &self.link {
            Link::Library(i) => i,
            Link::Direct(d) => return d.write(self.ep_out, &data, timeout),
            Link::Host(h) => return h.write(&data, timeout),
        };
        let mut q = iface.bulk_out_queue(self.ep_out);
        q.submit(data);
        match wait_out(&mut q, timeout) {
            None => Got::Late,
            Some(c) => match c.status {
                Ok(()) => Got::Done(c.data.actual_length()),
                Err(nusb::transfer::TransferError::Stall) => Got::Stall,
                Err(e) => Got::Broken(e.to_string()),
            },
        }
    }

    fn recv(&self, len: usize, timeout: Duration) -> Got<Vec<u8>> {
        let iface = match &self.link {
            Link::Library(i) => i,
            Link::Direct(d) => return d.read(self.ep_in, len, timeout),
            Link::Host(h) => return h.read(len, timeout),
        };
        let mut q = iface.bulk_in_queue(self.ep_in);
        q.submit(nusb::transfer::RequestBuffer::new(len));
        match wait_in(&mut q, timeout) {
            None => Got::Late,
            Some(c) => match c.status {
                Ok(()) => Got::Done(c.data),
                Err(nusb::transfer::TransferError::Stall) => Got::Stall,
                Err(e) => Got::Broken(e.to_string()),
            },
        }
    }

    fn clear(&self, ep: u8) {
        match &self.link {
            Link::Library(i) => {
                if let Err(e) = i.clear_halt(ep) {
                    log(&format!("clearing endpoint {ep:#04x} failed: {e}"));
                }
            }
            Link::Direct(d) => {
                let r = d.clear(ep);
                if r != 0 {
                    log(&format!("clearing endpoint {ep:#04x} failed: {r:#x}"));
                }
            }
            Link::Host(h) => {
                if let Err(e) = h.clear(ep) {
                    log(&format!("clearing endpoint {ep:#04x} failed: {e}"));
                }
            }
        }
    }

    /// A fresh device usually reports "power on / reset" once; asking until
    /// it's ready clears that.
    fn settle(&mut self) {
        for n in 1..=5 {
            match self.exchange(&[0, 0, 0, 0, 0, 0], false, 0, &[], Duration::from_secs(10)) {
                Ok((0, _)) => {
                    log(&format!("test unit ready: good (try {n})"));
                    break;
                }
                Ok(_) => {
                    let s = self.sense();
                    log(&format!("test unit ready: sense {:x}/{:02x}/{:02x} (try {n})", s[2] & 0x0f, s[12], s[13]));
                }
                Err(Fault::Late(e) | Fault::Broken(e)) => log(&format!("test unit ready: {e} (try {n})")),
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    /// Bulk-Only Mass Storage Reset, then clear both endpoints (BOT 5.3.4).
    fn reset_recovery(&self, why: &str) {
        log(&format!("reset recovery ({why})"));
        match &self.link {
            Link::Library(i) => {
                let reset = nusb::transfer::Control {
                    control_type: nusb::transfer::ControlType::Class,
                    recipient: nusb::transfer::Recipient::Interface,
                    request: 0xff,
                    value: 0,
                    index: self.number as u16,
                };
                if let Err(e) = i.control_out_blocking(reset, &[], Duration::from_secs(5)) {
                    log(&format!("mass storage reset failed: {e}"));
                }
            }
            Link::Direct(d) => {
                let r = d.class_out(0xff, self.number as u16);
                if r != 0 {
                    log(&format!("mass storage reset failed: {r:#x}"));
                }
            }
            Link::Host(h) => {
                if let Err(e) = h.class_out(0xff) {
                    log(&format!("mass storage reset failed: {e}"));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(100));
        self.clear(self.ep_in);
        self.clear(self.ep_out);
    }

    /// One command: command block, data, status. (CSW status, data read).
    fn exchange(&mut self, cdb: &[u8], data_in: bool, len: usize, out: &[u8], timeout: Duration) -> Result<(u8, Vec<u8>), Fault> {
        self.tag = self.tag.wrapping_add(1);
        let tag = self.tag;
        let mut cbw = Vec::with_capacity(31);
        cbw.extend_from_slice(b"USBC");
        cbw.extend_from_slice(&tag.to_le_bytes());
        cbw.extend_from_slice(&(len as u32).to_le_bytes());
        cbw.push(if data_in && len > 0 { 0x80 } else { 0 });
        cbw.push(0); // LUN 0
        cbw.push(cdb.len() as u8);
        let mut block = [0u8; 16];
        block[..cdb.len()].copy_from_slice(cdb);
        cbw.extend_from_slice(&block);
        match self.send(cbw, Duration::from_secs(10)) {
            Got::Done(31) => {}
            Got::Done(n) => {
                self.reset_recovery("short command block");
                return Err(Fault::Broken(format!("only {n} of 31 command bytes went out")));
            }
            Got::Stall => {
                self.reset_recovery("command block refused");
                return Err(Fault::Broken("the recorder refused the command block".into()));
            }
            Got::Late => {
                self.reset_recovery("command block not taken");
                return Err(Fault::Late("the recorder didn't take the command in time".into()));
            }
            Got::Broken(e) => return Err(Fault::Broken(format!("sending the command failed: {e}"))),
        }
        let mut data = Vec::new();
        if len > 0 {
            if data_in {
                match self.recv(len, timeout) {
                    Got::Done(d) => data = d,
                    Got::Stall => self.clear(self.ep_in),
                    Got::Late => {
                        self.reset_recovery("no data in time");
                        return Err(Fault::Late("the recorder didn't send its answer in time".into()));
                    }
                    Got::Broken(e) => return Err(Fault::Broken(format!("reading the answer failed: {e}"))),
                }
            } else {
                let mut buf = out.to_vec();
                buf.resize(len, 0);
                match self.send(buf, timeout) {
                    Got::Done(_) => {}
                    Got::Stall => self.clear(self.ep_out),
                    Got::Late => {
                        self.reset_recovery("data not taken in time");
                        return Err(Fault::Late("the recorder didn't take the data in time".into()));
                    }
                    Got::Broken(e) => return Err(Fault::Broken(format!("sending the data failed: {e}"))),
                }
            }
        }
        // The status; a stalled status pipe is cleared and read once more.
        let mut csw = None;
        for attempt in 0..2 {
            match self.recv(13, timeout) {
                Got::Done(d) => {
                    csw = Some(d);
                    break;
                }
                Got::Stall if attempt == 0 => self.clear(self.ep_in),
                Got::Stall => {}
                Got::Late => {
                    self.reset_recovery("no status in time");
                    return Err(Fault::Late("the recorder didn't finish the command in time".into()));
                }
                Got::Broken(e) => return Err(Fault::Broken(format!("reading the status failed: {e}"))),
            }
        }
        let Some(csw) = csw else {
            self.reset_recovery("status refused");
            return Err(Fault::Broken("the recorder refused to give the command's status".into()));
        };
        if csw.len() != 13 || &csw[0..4] != b"USBS" || csw[4..8] != tag.to_le_bytes() {
            self.reset_recovery("status not understood");
            return Err(Fault::Broken(format!("the recorder's status wasn't understood ({:02x?})", &csw[..csw.len().min(13)])));
        }
        let residue = u32::from_le_bytes([csw[8], csw[9], csw[10], csw[11]]);
        let status = csw[12];
        if status >= 2 {
            self.reset_recovery("phase error");
            return Err(Fault::Broken(format!("the recorder reported a phase error (status {status})")));
        }
        if residue != 0 {
            log(&format!("  {residue} byte(s) of {len} not transferred"));
        }
        Ok((status, data))
    }

    /// REQUEST SENSE: why the last command failed.
    fn sense(&mut self) -> [u8; 32] {
        let mut sense = [0u8; 32];
        match self.exchange(&[0x03, 0, 0, 0, 18, 0], true, 18, &[], Duration::from_secs(10)) {
            Ok((0, d)) => sense[..d.len().min(32)].copy_from_slice(&d[..d.len().min(32)]),
            Ok((s, _)) => log(&format!("request sense failed too (status {s})")),
            Err(Fault::Late(e) | Fault::Broken(e)) => log(&format!("request sense failed: {e}")),
        }
        sense
    }

    /// Run a command the way SCSI pass-through does: status 0 (good) or 2
    /// (check condition, with the sense data).
    fn command(&mut self, cdb: &[u8; 16], data_in: bool, len: usize, out: &[u8]) -> Result<(u8, [u8; 32], Vec<u8>), (Kind, String)> {
        let t = Instant::now();
        let r = self.exchange(cdb, data_in, len, out, Duration::from_secs(60));
        let took = t.elapsed().as_millis();
        let what = format!("command {:02x} {:02x} ({} {len} bytes)", cdb[0], cdb[10], if data_in { "reading" } else { "sending" });
        match r {
            Ok((0, mut data)) => {
                log(&format!("{what}: good, {} ms", took));
                data.resize(len, 0);
                Ok((0, [0; 32], data))
            }
            Ok((_, mut data)) => {
                let sense = self.sense();
                log(&format!("{what}: refused, sense {:x}/{:02x}/{:02x}, {took} ms", sense[2] & 0x0f, sense[12], sense[13]));
                data.resize(len, 0);
                Ok((2, sense, data))
            }
            Err(Fault::Late(e)) => {
                log(&format!("{what}: {e} ({took} ms)"));
                Err((Kind::Busy, format!("The recorder didn't answer in time ({e})")))
            }
            Err(Fault::Broken(e)) => {
                log(&format!("{what}: {e} ({took} ms)"));
                Err((Kind::Other, format!("The recorder didn't take a command ({e})")))
            }
        }
    }
}

/// An IOUSBDeviceInterface for a USB device, released when dropped.
struct Handle {
    dev: *mut *mut UsbDevice,
    opened: bool,
}

impl Handle {
    fn new(s: &Service) -> Result<Handle, String> {
        let mut plugin: *mut *mut PlugIn = std::ptr::null_mut();
        let mut score = 0;
        let r = unsafe { IOCreatePlugInInterfaceForService(s.0, uuid(DEVICE_USER_CLIENT), uuid(PLUGIN_INTERFACE), &mut plugin, &mut score) };
        if r != 0 || plugin.is_null() {
            return Err(format!("macOS wouldn't give access to the recorder's USB device ({r:#x})"));
        }
        let mut dev: *mut c_void = std::ptr::null_mut();
        let q = unsafe { ((**plugin).query_interface)(plugin.cast(), CFUUIDGetUUIDBytes(uuid(DEVICE_INTERFACE)), &mut dev) };
        unsafe { ((**plugin).release)(plugin.cast()) };
        if q != 0 || dev.is_null() {
            return Err(format!("macOS's USB device interface isn't available ({q:#x})"));
        }
        Ok(Handle { dev: dev.cast(), opened: false })
    }

    fn vt(&self) -> &UsbDevice {
        unsafe { &**self.dev }
    }

    fn this(&self) -> *mut c_void {
        self.dev.cast()
    }

    /// Open the device for this program alone (asking others to let go).
    fn open(&mut self) -> i32 {
        let mut r = unsafe { (self.vt().open_seize)(self.this()) };
        if r != 0 {
            r = unsafe { (self.vt().open)(self.this()) };
        }
        self.opened = r == 0;
        r
    }

    fn location(&self) -> Option<u32> {
        let mut l = 0u32;
        (unsafe { (self.vt().get_location_id)(self.this(), &mut l) } == 0).then_some(l)
    }

    fn re_enumerate(&self, options: u32) -> i32 {
        unsafe { (self.vt().re_enumerate)(self.this(), options) }
    }

    /// Choose the first configuration if the device has none (a captured
    /// device can come back unconfigured, with no interfaces to talk to).
    fn configure(&self) {
        let mut now = 0u8;
        let r = unsafe { (self.vt().get_configuration)(self.this(), &mut now) };
        if r == 0 && now != 0 {
            log(&format!("configuration {now} is active"));
            return;
        }
        self.choose_configuration(now);
    }

    /// Choose the configuration again even if one is active. When macOS
    /// takes its drivers off a device in place (macOS 26), the interfaces
    /// left behind were made for its own driver and won't open for anyone
    /// else ("no resources"); setting the configuration afresh makes new ones.
    fn configure_afresh(&self) {
        let mut now = 0u8;
        let r = unsafe { (self.vt().get_configuration)(self.this(), &mut now) };
        if r == 0 && now != 0 {
            let z = unsafe { (self.vt().set_configuration)(self.this(), 0) };
            log(&format!("configuration {now} was active; unconfigured the device to start afresh: {z:#x}"));
            std::thread::sleep(Duration::from_millis(300));
        }
        self.choose_configuration(now);
    }

    fn choose_configuration(&self, now: u8) {
        let mut desc: *const u8 = std::ptr::null();
        let value = if unsafe { (self.vt().get_configuration_descriptor)(self.this(), 0, &mut desc) } == 0 && !desc.is_null() {
            unsafe { *desc.add(5) }
        } else {
            1
        };
        let r = unsafe { (self.vt().set_configuration)(self.this(), value) };
        log(&format!("chose configuration {value} (it had {now}): {r:#x}"));
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            if self.opened {
                (self.vt().close)(self.this());
            }
            (self.vt().release)(self.this());
        }
    }
}

/// The recorder, taken over from macOS.
struct Captured {
    bot: Option<Bot>,
    _device: Option<nusb::Device>,
    handle: Handle,
    location: u32,
    /// The captured device's registry entry (the new one, after re-enumerating).
    entry: u64,
    /// Taken over through IOUSBHost (the bot's link holds the device).
    host: bool,
}

/// After handing the recorder back: wait for macOS's drivers to take it
/// again (so the disc mounts), or ask for it to be re-enumerated if they don't.
fn back_to_macos(location: u32) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        if let Some(d) = usb_device_at(location) {
            if !drivers_off(&d) {
                log(&format!("macOS has the recorder again after {:.1} s: {}", start.elapsed().as_secs_f32(), drivers_of(&d)));
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    log("macOS's drivers didn't come back by themselves; asking for the recorder to be re-enumerated");
    release_port(location);
}

/// Wait for the recorder to be free of macOS's drivers after asking for it
/// to be re-enumerated and captured. Depending on the macOS version it
/// either comes back as a new registry entry (the old one can linger for a
/// while as it goes), or stays as the same entry with its drivers taken off
/// (seen on macOS 26). Notes what's on the port each second. None if
/// neither happens in time.
fn wait_for_capture(location: u32, old: u64, limit: Duration) -> Option<Service> {
    let start = Instant::now();
    let mut went = false;
    let mut said = 0u64;
    // The same entry counts as captured once its drivers have stayed off for
    // a moment (not just between one driver going and the next arriving).
    let mut free_since: Option<Instant> = None;
    while start.elapsed() < limit {
        let all = usb_devices_at(location);
        let ids: Vec<u64> = all.iter().map(|s| s.id()).collect();
        let secs = start.elapsed().as_secs();
        if secs >= said {
            said = secs + 1;
            let what: Vec<String> = all.iter().map(|s| format!("{:#x}: {}", s.id(), drivers_of(s))).collect();
            log(&format!("  {:.1} s: on the port {what:?} (old {old:#x})", start.elapsed().as_secs_f32()));
        }
        if all.is_empty() {
            went = true;
        }
        let old_there = ids.contains(&old);
        let in_place = match all.iter().find(|s| s.id() == old) {
            Some(s) if drivers_off(s) => {
                let since = *free_since.get_or_insert_with(|| {
                    log(&format!("  {:.1} s: macOS's drivers are off entry {old:#x}", start.elapsed().as_secs_f32()));
                    Instant::now()
                });
                let newer = ids.iter().any(|&i| i != old);
                if !newer && since.elapsed() > Duration::from_millis(1500) {
                    log(&format!(
                        "captured in place after {:.1} s: same entry {old:#x}, no macOS driver on it ({})",
                        start.elapsed().as_secs_f32(),
                        drivers_of(s)
                    ));
                    true
                } else {
                    false
                }
            }
            _ => {
                if free_since.take().is_some() {
                    log(&format!("  {:.1} s: a driver is back on entry {old:#x}", start.elapsed().as_secs_f32()));
                }
                false
            }
        };
        if in_place {
            return all.into_iter().find(|s| s.id() == old);
        }
        if let Some(s) = all.into_iter().filter(|s| s.id() != old).max_by_key(|s| s.id()) {
            // A fresh entry: give the old one a moment to finish going.
            if !old_there || start.elapsed() > Duration::from_secs(8) {
                log(&format!(
                    "device on the port again: entry {:#x} (was {old:#x}{}{})",
                    s.id(),
                    if went { ", it went away first" } else { "" },
                    if old_there { ", the old entry is still there" } else { "" }
                ));
                return Some(s);
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

/// Give whatever is on the port back to macOS (so its drivers attach and the
/// disc mounts), when a take-over went wrong part way.
fn release_port(location: u32) {
    let Some(dev) = usb_device_at(location) else {
        log("nothing on the port to give back");
        return;
    };
    match Handle::new(&dev) {
        Ok(mut h) => {
            let o = h.open();
            let r = h.re_enumerate(RELEASE);
            log(&format!("gave entry {:#x} back to macOS: open {o:#x}, release {r:#x}", dev.id()));
            if r != 0 {
                log(&format!("re-enumerated it instead: {:#x}", h.re_enumerate(0)));
            }
        }
        Err(e) => log(&format!("couldn't give the recorder back: {e} (unplugging the recorder gives it back)")),
    }
}

/// Unmount every volume of the disc's disk (asking nicely, then insisting:
/// the writer has already saved and closed its files).
fn unmount(whole: &str) -> Result<(), String> {
    let dev = format!("/dev/{whole}");
    if !Path::new(&dev).exists() {
        log(&format!("{dev} isn't there (already unmounted?)"));
        return Ok(());
    }
    for attempt in 1..=4 {
        let args: &[&str] = if attempt < 4 { &["unmountDisk", &dev] } else { &["unmountDisk", "force", &dev] };
        if attempt == 4 {
            log("still in use after three tries; unmounting it anyway (everything has been saved)");
        }
        if run_diskutil(args) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(1500));
    }
    Err(format!(
        "macOS wouldn't let go of the Hi-MD disc ({whole}). Close any Finder window or other app using it and try again"
    ))
}

impl Captured {
    fn take(location: u32, whole: &str) -> Result<Captured, (Kind, String)> {
        let other = |e: String| (Kind::Other, e);
        let Some(dev) = usb_device_at(location) else {
            return Err(other(format!("The recorder isn't on USB port {location:#010x} any more")));
        };
        let vendor = number(dev.0, "idVendor").unwrap_or(0);
        log(&format!(
            "recorder on port {location:#010x}: {vendor:04x}:{:04x} {}",
            number(dev.0, "idProduct").unwrap_or(0),
            text(dev.0, "USB Product Name").unwrap_or_default()
        ));
        // Only ever a recorder (Sony, or Buffalo's Hi-MD drive), and only its own disk.
        if vendor != 0x054c && vendor != 0x0411 {
            return Err(other(format!("The device on USB port {location:#010x} isn't a Sony recorder (vendor {vendor:04x}); not taking it over")));
        }
        if let Some(own) = dev.disk_below().and_then(|d| whole_disk(&format!("/dev/{d}"))) {
            if own != whole {
                return Err(other(format!("{whole} isn't the recorder's disk (that's {own}); not taking it over")));
            }
        }
        unmount(whole).map_err(other)?;
        // From here on, a failure has to give the disc back.
        let r = match Self::capture_host(location, &dev) {
            Ok(Some(c)) => Ok(c),
            Ok(None) => Self::capture(location, &dev),
            Err(e) => {
                back_to_macos(location);
                Err(e)
            }
        };
        if r.is_err() {
            // Not captured (or given back already): ask for the disc to be mounted.
            let now = usb_device_at(location).and_then(|d| d.disk_below()).and_then(|d| whole_disk(&format!("/dev/{d}"))).unwrap_or(whole.to_string());
            run_diskutil(&["mountDisk", &format!("/dev/{now}")]);
        }
        r
    }

    /// Take the recorder over through Apple's IOUSBHost framework. Ok(None)
    /// if that route couldn't even open the device (nothing was changed, so
    /// the older route can be tried).
    fn capture_host(location: u32, dev: &Service) -> Result<Option<Captured>, (Kind, String)> {
        log(&format!("before taking it over (entry {:#x}): {}", dev.id(), drivers_of(dev)));
        let t = Instant::now();
        match host::HostDevice::take(dev) {
            Ok(h) => {
                log(&format!("taken over through IOUSBHost in {:.1} s", t.elapsed().as_secs_f32()));
                let (number, ep_in, ep_out) = (h.number, h.ep_in, h.ep_out);
                let mut bot = Bot { link: Link::Host(h), number, ep_in, ep_out, tag: 0 };
                bot.settle();
                let handle = Handle::new(dev).map_err(|e| (Kind::Other, e))?;
                Ok(Some(Captured { bot: Some(bot), _device: None, handle, location, entry: dev.id(), host: true }))
            }
            Err((e, false)) => {
                log(&format!("the IOUSBHost way isn't possible here ({e}); trying the older way"));
                Ok(None)
            }
            Err((e, true)) => {
                log(&format!("the IOUSBHost way failed: {e}"));
                Err((Kind::Other, e))
            }
        }
    }

    fn capture(location: u32, dev: &Service) -> Result<Captured, (Kind, String)> {
        let other = |e: String| (Kind::Other, e);
        let old = dev.id();
        log(&format!("before taking it over (entry {old:#x}): {}", drivers_of(dev)));
        let mut h = Handle::new(dev).map_err(other)?;
        let o = h.open();
        log(&format!("opened the USB device: {o:#x}{}", if o == EXCLUSIVE_ACCESS { " (shared: another client has it open)" } else { "" }));
        let t = Instant::now();
        let r = h.re_enumerate(CAPTURE);
        log(&format!("asked macOS to re-enumerate it and keep its drivers off: {r:#x}"));
        if r == NOT_PRIVILEGED {
            return Err((Kind::Root, "macOS only lets the administrator take a USB device over".into()));
        }
        if r != 0 {
            return Err(other(format!("macOS wouldn't hand the recorder over ({r:#x})")));
        }
        // The connection that asked for the take-over is kept open: the
        // take-over belongs to it (0.1.14-0.1.18 closed it straight away,
        // and macOS then refused to open the recorder's interface).
        let Some(dev) = wait_for_capture(location, old, Duration::from_secs(20)) else {
            log(&format!("macOS's drivers stayed on; what's there now: {:?}", usb_devices_at(location).iter().map(|s| format!("{:#x}: {}", s.id(), drivers_of(s))).collect::<Vec<_>>()));
            let r = h.re_enumerate(RELEASE);
            log(&format!("gave it back: {r:#x}"));
            drop(h);
            if r != 0 {
                release_port(location);
            }
            return Err(other("macOS didn't hand the recorder over (its drivers stayed on it). Unplug the recorder, plug it back in and try again".into()));
        };
        log(&format!("free after {:.1} s as entry {:#x}: {}", t.elapsed().as_secs_f32(), dev.id(), drivers_of(&dev)));
        let handle = if dev.id() == old && h.opened {
            log("taken over in place: carrying on with the same connection");
            h
        } else {
            drop(h);
            let mut handle = Handle::new(&dev).map_err(other)?;
            let o = handle.open();
            log(&format!("opened the captured device: {o:#x}"));
            handle
        };
        if handle.location() != Some(location) {
            log(&format!("note: the device now says port {:?}", handle.location()));
        }
        let mut cap = Captured { bot: None, _device: None, handle, location, entry: dev.id(), host: false };
        if let Err(e) = cap.connect() {
            cap.give_back();
            return Err(other(e));
        }
        Ok(cap)
    }

    /// Configure the device and claim its mass-storage interface.
    fn connect(&mut self) -> Result<(), String> {
        self.handle.configure();
        let mut last = String::new();
        for round in 1..=4 {
            match self.try_connect() {
                Ok(()) => return Ok(()),
                Err(e) => {
                    let now: Vec<String> = usb_devices_at(self.location).iter().map(|s| format!("{:#x}: {}", s.id(), drivers_of(s))).collect();
                    log(&format!("connecting, round {round}: {e}; entries on the port now: {now:?}"));
                    last = e;
                    if round == 1 {
                        // The interface left behind may still belong to
                        // macOS's removed driver: make fresh ones. (The
                        // connection stays open throughout: closing it would
                        // end the take-over.)
                        self.handle.configure_afresh();
                        std::thread::sleep(Duration::from_millis(700));
                        if let Some(s) = usb_devices_at(self.location).into_iter().find(|s| s.id() == self.entry) {
                            if !drivers_off(&s) {
                                log(&format!("macOS's driver took the fresh interface ({}); stopping here", drivers_of(&s)));
                                return Err(format!("{last} (and macOS's own driver took the recorder back when it was set up afresh)"));
                            }
                        }
                    }
                    // If a newer entry has turned up, use that one next time.
                    if let Some(newest) = usb_device_at(self.location) {
                        if newest.id() != self.entry {
                            log(&format!("switching to the newer entry {:#x}", newest.id()));
                            if let Ok(mut h) = Handle::new(&newest) {
                                log(&format!("opened it: {:#x}", h.open()));
                                h.configure();
                                self.handle = h;
                                self.entry = newest.id();
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(1000));
                }
            }
        }
        Err(last)
    }

    /// One try at opening the captured entry with nusb and claiming its interface.
    fn try_connect(&mut self) -> Result<(), String> {
        let start = Instant::now();
        let info = loop {
            let all: Vec<nusb::DeviceInfo> = nusb::list_devices().map_err(|e| format!("Couldn't list USB devices: {e}"))?.filter(|d| d.location_id() == self.location).collect();
            if let Some(i) = all.iter().find(|d| d.registry_entry_id() == self.entry) {
                break i.clone();
            }
            if start.elapsed() > Duration::from_secs(5) {
                // Not listed under its entry: settle for whatever's on the port.
                match all.into_iter().max_by_key(|d| d.registry_entry_id()) {
                    Some(i) => {
                        log(&format!("entry {:#x} isn't listed; using {:#x} on the same port", self.entry, i.registry_entry_id()));
                        break i;
                    }
                    None => return Err("The captured recorder isn't listed".into()),
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let device = info.open().map_err(|e| format!("Couldn't open the captured recorder: {e}"))?;
        // Its interfaces can take a moment to appear after configuring.
        let (number, ep_in, ep_out) = loop {
            let found = device.active_configuration().ok().and_then(|c| {
                c.interfaces().find_map(|g| {
                    let alt = g.alt_settings().next()?;
                    if alt.class() != 8 {
                        return None;
                    }
                    let bulk: Vec<_> = alt.endpoints().filter(|e| e.transfer_type() == nusb::transfer::EndpointType::Bulk).collect();
                    let ep_in = bulk.iter().find(|e| e.direction() == nusb::transfer::Direction::In)?.address();
                    let ep_out = bulk.iter().find(|e| e.direction() == nusb::transfer::Direction::Out)?.address();
                    log(&format!(
                        "mass storage interface {} (subclass {:#04x}, protocol {:#04x}), endpoints in {ep_in:#04x} out {ep_out:#04x}",
                        g.interface_number(),
                        alt.subclass(),
                        alt.protocol()
                    ));
                    Some((g.interface_number(), ep_in, ep_out))
                })
            });
            if let Some(f) = found {
                break f;
            }
            if start.elapsed() > Duration::from_secs(8) {
                return Err("The recorder's mass-storage interface didn't appear".into());
            }
            std::thread::sleep(Duration::from_millis(150));
        };
        let mut tries = 0;
        if let Some(s) = usb_devices_at(self.location).iter().find(|s| s.id() == self.entry) {
            log(&format!("claiming interface {number} of entry {:#x} ({})", self.entry, drivers_of(s)));
            log(&format!("step by step: {}", probe_interface(s, number as i64)));
        }
        let link = loop {
            match device.claim_interface(number) {
                Ok(i) => {
                    log("claimed it through the USB library");
                    break Link::Library(i);
                }
                Err(e) if tries < 4 => {
                    tries += 1;
                    log(&format!("claiming interface {number} of entry {:#x}: {e}; trying again", self.entry));
                    std::thread::sleep(Duration::from_millis(300));
                }
                Err(e) => {
                    // The library couldn't: open it directly through IOKit instead.
                    log(&format!("the USB library couldn't claim it ({e}); opening it directly"));
                    let Some(s) = usb_devices_at(self.location).into_iter().find(|s| s.id() == self.entry) else {
                        return Err(format!("Couldn't claim the recorder's interface: {e}"));
                    };
                    let mut say = Vec::new();
                    let own = OwnInterface::open(&s, number as i64, &mut say);
                    log(&format!("directly: {}", say.join(", ")));
                    match own {
                        Some(o) if o.pipe(ep_in) != 0 && o.pipe(ep_out) != 0 => break Link::Direct(o),
                        Some(_) => return Err(format!("Couldn't claim the recorder's interface: {e} (and opened directly, its endpoints weren't found)")),
                        None => return Err(format!("Couldn't claim the recorder's interface: {e} (directly: {})", say.last().cloned().unwrap_or_default())),
                    }
                }
            }
        };
        let mut bot = Bot { link, number, ep_in, ep_out, tag: 0 };
        bot.settle();
        self.bot = Some(bot);
        self._device = Some(device);
        Ok(())
    }

    /// Hand the recorder back to macOS (its drivers attach and the disc mounts).
    fn give_back(&mut self) {
        self.bot = None;
        self._device = None;
        if self.host {
            // Dropping the bot closed the IOUSBHost objects and surrendered the device.
            back_to_macos(self.location);
            return;
        }
        if !self.handle.opened {
            log(&format!("opened the USB device again to give it back: {:#x}", self.handle.open()));
        }
        let r = self.handle.re_enumerate(RELEASE);
        log(&format!("gave the recorder back to macOS: {r:#x}"));
        if r != 0 {
            let r2 = self.handle.re_enumerate(0);
            log(&format!("re-enumerated it instead: {r2:#x} (macOS also takes it back when this helper ends)"));
        }
    }
}

/// `disc-harbor-himd --mac-broker <folder>`: the administrator's USB helper.
/// Through the folder's two pipes the writer asks it to take the recorder
/// over ('L'), passes commands ('C') and asks for it to be given back ('X'),
/// as many times as a job needs. When the writer closes the pipes (or goes
/// away) it gives back anything it still holds and ends.
pub fn serve_broker(dir: &str) -> i32 {
    let dir = Path::new(dir);
    log(&format!("USB helper {} started (as {})", env!("CARGO_PKG_VERSION"), if unsafe { libc::geteuid() } == 0 { "administrator" } else { "the user" }));
    let r = (|| -> std::io::Result<i32> {
        let mut input = std::fs::File::open(dir.join("to"))?;
        let mut out = std::fs::OpenOptions::new().write(true).open(dir.join("from"))?;
        loop {
            let mut tag = [0u8; 1];
            if input.read_exact(&mut tag).is_err() {
                return Ok(0); // the writer closed the pipes: done
            }
            if tag[0] != b'L' {
                log(&format!("unexpected request {:#04x}; stopping", tag[0]));
                return Ok(1);
            }
            let location = read_u32(&mut input)?;
            let whole = String::from_utf8_lossy(&read_bytes(&mut input, 64)?).into_owned();
            if unsafe { libc::geteuid() } != 0 {
                write_text(&mut out, b'E', Some(Kind::Root), "The USB helper needs to run as the administrator")?;
                continue;
            }
            match serve_link(location, &whole, &mut input, &mut out)? {
                Ending::GaveBack => continue,
                Ending::Closed => return Ok(0),
            }
        }
    })();
    let code = match r {
        Ok(c) => c,
        Err(e) => {
            log(&format!("the pipes to the writer failed: {e}"));
            1
        }
    };
    log(HELPER_ENDED);
    code
}

enum Ending {
    /// The writer asked for the recorder to be given back (it was).
    GaveBack,
    /// The writer went away (the recorder was given back).
    Closed,
}

/// One round: take the recorder over, pass on commands, give it back.
fn serve_link(location: u32, whole: &str, input: &mut impl Read, out: &mut impl Write) -> std::io::Result<Ending> {
    let t = Instant::now();
    let mut cap = match Captured::take(location, whole) {
        Ok(c) => c,
        Err((kind, e)) => {
            log(&format!("couldn't take the recorder over: {e}"));
            write_text(out, b'E', Some(kind), &e)?;
            return Ok(Ending::GaveBack);
        }
    };
    let what = format!("captured in {:.1} s", t.elapsed().as_secs_f32());
    if write_text(out, b'R', None, &what).is_err() {
        cap.give_back();
        return Ok(Ending::Closed);
    }
    let mut served = 0u32;
    let ending = loop {
        let mut head = [0u8; 26];
        if input.read_exact(&mut head[..1]).is_err() {
            break Ending::Closed;
        }
        if head[0] == b'X' {
            break Ending::GaveBack;
        }
        if head[0] != b'C' || input.read_exact(&mut head[1..26]).is_err() {
            log("unexpected request; stopping");
            break Ending::Closed;
        }
        let data_in = head[1] != 0;
        let len = u32::from_le_bytes([head[2], head[3], head[4], head[5]]) as usize;
        let out_len = u32::from_le_bytes([head[6], head[7], head[8], head[9]]) as usize;
        let mut cdb = [0u8; 16];
        cdb.copy_from_slice(&head[10..26]);
        if len > MAX_DATA || out_len > MAX_DATA {
            log("request too large; stopping");
            break Ending::Closed;
        }
        let mut data = vec![0u8; out_len];
        if input.read_exact(&mut data).is_err() {
            break Ending::Closed;
        }
        served += 1;
        let Some(bot) = cap.bot.as_mut() else { break Ending::Closed };
        let sent = match bot.command(&cdb, data_in, len, &data) {
            Ok((status, sense, reply)) => {
                let mut v = Vec::with_capacity(38 + reply.len());
                v.push(b'A');
                v.push(status);
                v.extend_from_slice(&sense);
                v.extend_from_slice(&(reply.len() as u32).to_le_bytes());
                v.extend_from_slice(&reply);
                out.write_all(&v).and_then(|_| out.flush())
            }
            Err((kind, e)) => write_text(out, b'E', Some(kind), &e),
        };
        if sent.is_err() {
            break Ending::Closed;
        }
    };
    log(&format!("{served} command(s) passed on in {:.1} s", t.elapsed().as_secs_f32()));
    cap.give_back();
    if matches!(ending, Ending::GaveBack) {
        write_text(out, b'R', None, "given back to macOS")?;
    }
    Ok(ending)
}

/// Started as root for the person: their user id, to give back the log and
/// backups the writer makes (Disc Harbor passes it along).
pub fn as_root_for() -> Option<u32> {
    if unsafe { libc::geteuid() } != 0 {
        return None;
    }
    std::env::var("DH_HIMD_FOR").ok()?.split(':').next()?.parse().ok().filter(|&u| u != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_whole_disk() {
        assert_eq!(whole_disk("/dev/disk4s1").as_deref(), Some("disk4"));
        assert_eq!(whole_disk("/dev/disk12").as_deref(), Some("disk12"));
        assert_eq!(whole_disk("map auto_home"), None);
    }

    #[test]
    fn messages_go_both_ways() {
        let mut v = Vec::new();
        write_text(&mut v, b'E', Some(Kind::Busy), "wait").unwrap();
        write_text(&mut v, b'R', None, "ready").unwrap();
        let mut r = &v[..];
        assert!(matches!(read_message(&mut r).unwrap(), Message::Failed(Kind::Busy, s) if s == "wait"));
        assert!(matches!(read_message(&mut r).unwrap(), Message::Ready(s) if s == "ready"));
    }
}
