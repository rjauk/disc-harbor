//! Taking the recorder over with Apple's IOUSBHost framework (macOS 10.15 and
//! later), written from Apple's IOUSBHost documentation.
//!
//! The older IOUSBLib route (re-enumerating with the "capture" option, then
//! opening the interface) didn't work on macOS 26: macOS took its drivers off
//! the recorder but then refused to open the recorder's interface ("no
//! resources"), and choosing the configuration again let its storage driver
//! straight back on. IOUSBHost's IOUSBHostDevice can instead choose the
//! configuration with "don't match drivers to the interfaces", so the fresh
//! interface is left for this program alone, and IOUSBHostInterface and
//! IOUSBHostPipe then do the transfers.
//!
//! The framework is Objective-C; it's used here through the Objective-C
//! runtime's C functions, and loaded when first needed, so nothing changes
//! for a Mac that never writes Hi-MD.

use std::ffi::{c_char, c_void, CStr};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::{children, class_of, drivers_of, log, number, Got, Service};

type Id = *mut c_void;
type Sel = *const c_void;
const NIL: Id = std::ptr::null_mut();

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

/// Send an Objective-C message: `msg!(object, c"selector:", arg => Type, ...; ReturnType)`.
/// objc_msgSend has to be called through a pointer of the method's exact type.
macro_rules! msg {
    ($obj:expr, $sel:expr $(, $a:expr => $t:ty)* ; $r:ty) => {{
        let f: unsafe extern "C" fn(Id, Sel $(, $t)*) -> $r = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        f($obj, sel_registerName(($sel as &CStr).as_ptr()) $(, $a)*)
    }};
}

/// IOUSBHostObjectInitOptions.
const INIT_CAPTURE: usize = 1 << 0;
const INIT_SEIZE: usize = 1 << 1;
/// IOUSBHostObjectDestroyOptionsDeviceSurrender: hand a captured device back.
const DESTROY_SURRENDER: usize = 1 << 0;

const PIPE_STALLED: i32 = 0xe000_404f_u32 as i32;
const TRANSACTION_TIMED_OUT: i32 = 0xe000_4051_u32 as i32;
const TIMED_OUT: i32 = 0xe000_02d6_u32 as i32;
const ABORTED: i32 = 0xe000_02eb_u32 as i32;

/// IOUSBDeviceRequest (IOKit/usb/USB.h / IOUSBHost).
#[repr(C)]
#[derive(Clone, Copy)]
struct DeviceRequest {
    request_type: u8,
    request: u8,
    value: u16,
    index: u16,
    length: u16,
}

/// Load the frameworks once. False if they aren't there.
fn load() -> bool {
    static LOADED: OnceLock<bool> = OnceLock::new();
    *LOADED.get_or_init(|| {
        let mut ok = true;
        for path in [c"/System/Library/Frameworks/Foundation.framework/Foundation", c"/System/Library/Frameworks/IOUSBHost.framework/IOUSBHost"] {
            if unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) }.is_null() {
                log(&format!("couldn't load {}", path.to_string_lossy()));
                ok = false;
            }
        }
        ok && !unsafe { objc_getClass(c"IOUSBHostDevice".as_ptr()) }.is_null()
    })
}

/// An autorelease pool for the length of one call into the framework (its
/// error objects are autoreleased).
struct Pool(*mut c_void);

impl Pool {
    fn new() -> Pool {
        Pool(unsafe { objc_autoreleasePoolPush() })
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        unsafe { objc_autoreleasePoolPop(self.0) }
    }
}

fn class(name: &CStr) -> Id {
    unsafe { objc_getClass(name.as_ptr()) }
}

fn release(o: Id) {
    if !o.is_null() {
        unsafe { msg!(o, c"release"; ()) }
    }
}

fn responds(o: Id, selector: &CStr) -> bool {
    unsafe { msg!(o, c"respondsToSelector:", sel_registerName(selector.as_ptr()) => Sel; i8) != 0 }
}

/// An NSError's IOReturn code and description.
fn error_of(err: Id) -> (i32, String) {
    if err.is_null() {
        return (0, "no reason given".into());
    }
    unsafe {
        let code = msg!(err, c"code"; isize);
        let text = msg!(err, c"localizedDescription"; Id);
        let s = if text.is_null() { std::ptr::null() } else { msg!(text, c"UTF8String"; *const c_char) };
        let s = if s.is_null() { String::new() } else { CStr::from_ptr(s).to_string_lossy().into_owned() };
        let code = code as i64 as u32 as i32;
        (code, format!("{s} ({code:#x})"))
    }
}

/// A new NSMutableData (owned: release it).
fn data_with_length(len: usize) -> Id {
    unsafe {
        let o = msg!(class(c"NSMutableData"), c"alloc"; Id);
        msg!(o, c"initWithLength:", len => usize; Id)
    }
}

fn data_with_bytes(bytes: &[u8]) -> Id {
    unsafe {
        let o = msg!(class(c"NSMutableData"), c"alloc"; Id);
        msg!(o, c"initWithBytes:length:", bytes.as_ptr().cast::<c_void>() => *const c_void, bytes.len() => usize; Id)
    }
}

/// The recorder taken over through IOUSBHost, with its mass-storage
/// interface and bulk pipes open.
pub(super) struct HostDevice {
    device: Id,
    interface: Id,
    pipe_in: Id,
    pipe_out: Id,
    pub number: u8,
    pub ep_in: u8,
    pub ep_out: u8,
}

impl HostDevice {
    /// Take the recorder over. Err(reason, whether anything was changed:
    /// if not, the older route can still be tried).
    pub fn take(dev: &Service) -> Result<HostDevice, (String, bool)> {
        if !load() {
            return Err(("Apple's IOUSBHost framework isn't available".into(), false));
        }
        let _pool = Pool::new();
        // Sending a message an object doesn't understand would end this
        // helper, so check first that this macOS has everything used here.
        let needed: [(&CStr, &CStr); 8] = [
            (c"IOUSBHostDevice", c"initWithIOService:options:queue:error:interestHandler:"),
            (c"IOUSBHostDevice", c"configureWithValue:matchInterfaces:error:"),
            (c"IOUSBHostDevice", c"configurationDescriptorWithIndex:error:"),
            (c"IOUSBHostInterface", c"copyPipeWithAddress:error:"),
            (c"IOUSBHostInterface", c"configurationDescriptor"),
            (c"IOUSBHostInterface", c"sendDeviceRequest:data:bytesTransferred:completionTimeout:error:"),
            (c"IOUSBHostPipe", c"sendIORequestWithData:bytesTransferred:completionTimeout:error:"),
            (c"IOUSBHostPipe", c"clearStallWithError:"),
        ];
        for (cls, selector) in needed {
            let c = class(cls);
            if c.is_null() || unsafe { msg!(c, c"instancesRespondToSelector:", sel_registerName(selector.as_ptr()) => Sel; i8) } == 0 {
                return Err((format!("this macOS's IOUSBHost has no {}.{}", cls.to_string_lossy(), selector.to_string_lossy()), false));
            }
        }
        // Open the device: capture it from macOS's drivers if macOS allows
        // that, or at least take it from other programs.
        let mut device = NIL;
        let mut last = String::new();
        for (options, what) in [(INIT_CAPTURE, "capture"), (INIT_CAPTURE | INIT_SEIZE, "capture and seize"), (INIT_SEIZE, "seize"), (0, "plain")] {
            let mut err = NIL;
            let d = unsafe {
                let o = msg!(class(c"IOUSBHostDevice"), c"alloc"; Id);
                msg!(o, c"initWithIOService:options:queue:error:interestHandler:", dev.0 => u32, options => usize, NIL => Id, &mut err => *mut Id, NIL => Id; Id)
            };
            if d.is_null() {
                let (_, e) = error_of(err);
                log(&format!("IOUSBHost: opening the device ({what}): {e}"));
                last = e;
                continue;
            }
            log(&format!("IOUSBHost: opened the device ({what}); now {}", drivers_of(dev)));
            device = d;
            break;
        }
        if device.is_null() {
            return Err((format!("macOS wouldn't let this program open the recorder ({last})"), false));
        }
        let mut me = HostDevice { device, interface: NIL, pipe_in: NIL, pipe_out: NIL, number: 0, ep_in: 0, ep_out: 0 };
        match me.set_up(dev) {
            Ok(()) => Ok(me),
            Err(e) => {
                me.give_back();
                Err((e, true))
            }
        }
    }

    fn set_up(&mut self, dev: &Service) -> Result<(), String> {
        // The configuration to choose (usually 1).
        let value = unsafe {
            let mut err = NIL;
            let d = msg!(self.device, c"configurationDescriptorWithIndex:error:", 0usize => usize, &mut err => *mut Id; *const u8);
            if d.is_null() {
                1
            } else {
                *d.add(5) as usize
            }
        };
        // Choose it afresh, without letting macOS match drivers to the
        // interfaces it makes: they're left for this program.
        let mut tries = 0;
        loop {
            let mut err = NIL;
            let ok = unsafe { msg!(self.device, c"configureWithValue:matchInterfaces:error:", value => usize, 0i8 => i8, &mut err => *mut Id; i8) } != 0;
            if ok {
                log(&format!("IOUSBHost: chose configuration {value} with no drivers for its interfaces"));
                break;
            }
            let (_, e) = error_of(err);
            tries += 1;
            log(&format!("IOUSBHost: choosing configuration {value}: {e} (try {tries}); {}", drivers_of(dev)));
            if tries >= 3 {
                return Err(format!("macOS wouldn't let this program set the recorder up ({e})"));
            }
            std::thread::sleep(Duration::from_millis(700));
        }
        // The fresh mass-storage interface.
        let start = Instant::now();
        let intf = loop {
            let found = children(dev.0).into_iter().find(|c| class_of(c.0).contains("Interface") && number(c.0, "bInterfaceClass") == Some(8));
            if let Some(i) = found {
                break i;
            }
            if start.elapsed() > Duration::from_secs(5) {
                return Err(format!("The recorder's mass-storage interface didn't appear ({})", drivers_of(dev)));
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        self.number = number(intf.0, "bInterfaceNumber").unwrap_or(0) as u8;
        log(&format!("IOUSBHost: interface {} is entry {:#x}; {}", self.number, intf.id(), drivers_of(dev)));
        let mut tries = 0;
        self.interface = loop {
            let mut err = NIL;
            let i = unsafe {
                let o = msg!(class(c"IOUSBHostInterface"), c"alloc"; Id);
                msg!(o, c"initWithIOService:options:queue:error:interestHandler:", intf.0 => u32, 0usize => usize, NIL => Id, &mut err => *mut Id, NIL => Id; Id)
            };
            if !i.is_null() {
                log("IOUSBHost: opened the interface");
                break i;
            }
            let (_, e) = error_of(err);
            tries += 1;
            log(&format!("IOUSBHost: opening the interface: {e} (try {tries}); {}", drivers_of(dev)));
            if tries >= 4 {
                return Err(format!("macOS wouldn't let this program open the recorder's interface ({e})"));
            }
            std::thread::sleep(Duration::from_millis(500));
        };
        // Its bulk endpoints, from the configuration descriptor.
        let (ep_in, ep_out) = unsafe {
            let c = msg!(self.interface, c"configurationDescriptor"; *const u8);
            if c.is_null() {
                (0, 0)
            } else {
                let total = u16::from_le_bytes([*c.add(2), *c.add(3)]) as usize;
                bulk_endpoints(std::slice::from_raw_parts(c, total), self.number)
            }
        };
        let (ep_in, ep_out) = if ep_in == 0 || ep_out == 0 {
            log("IOUSBHost: couldn't read the endpoints; trying the usual 0x81 and 0x02");
            (0x81, 0x02)
        } else {
            (ep_in, ep_out)
        };
        self.ep_in = ep_in;
        self.ep_out = ep_out;
        for (ep, slot) in [(ep_in, 0), (ep_out, 1)] {
            let mut err = NIL;
            let p = unsafe { msg!(self.interface, c"copyPipeWithAddress:error:", ep as usize => usize, &mut err => *mut Id; Id) };
            if p.is_null() {
                let (_, e) = error_of(err);
                return Err(format!("Couldn't open the recorder's endpoint {ep:#04x} ({e})"));
            }
            if slot == 0 {
                self.pipe_in = p;
            } else {
                self.pipe_out = p;
            }
        }
        log(&format!("IOUSBHost: endpoints in {ep_in:#04x} out {ep_out:#04x} open"));
        Ok(())
    }

    fn transfer(&self, pipe: Id, data: Id, timeout: Duration) -> (Result<(), i32>, usize, String) {
        let _pool = Pool::new();
        let mut done = 0usize;
        let mut err = NIL;
        let ok = unsafe {
            msg!(pipe, c"sendIORequestWithData:bytesTransferred:completionTimeout:error:", data => Id, &mut done => *mut usize, timeout.as_secs_f64() => f64, &mut err => *mut Id; i8)
        } != 0;
        if ok {
            (Ok(()), done, String::new())
        } else {
            let (code, e) = error_of(err);
            (Err(code), done, e)
        }
    }

    fn judge<T>(r: Result<(), i32>, e: String, done: impl FnOnce() -> T) -> Got<T> {
        match r {
            Ok(()) => Got::Done(done()),
            Err(PIPE_STALLED) => Got::Stall,
            Err(TRANSACTION_TIMED_OUT | TIMED_OUT | ABORTED) => Got::Late,
            Err(_) => Got::Broken(e),
        }
    }

    pub fn write(&self, data: &[u8], timeout: Duration) -> Got<usize> {
        let d = data_with_bytes(data);
        let (r, done, e) = self.transfer(self.pipe_out, d, timeout);
        release(d);
        Self::judge(r, e, || done)
    }

    pub fn read(&self, len: usize, timeout: Duration) -> Got<Vec<u8>> {
        let d = data_with_length(len);
        let (r, done, e) = self.transfer(self.pipe_in, d, timeout);
        let got = Self::judge(r, e, || {
            let p = unsafe { msg!(d, c"mutableBytes"; *const u8) };
            if p.is_null() {
                Vec::new()
            } else {
                unsafe { std::slice::from_raw_parts(p, done.min(len)) }.to_vec()
            }
        });
        release(d);
        got
    }

    /// Clear a halted endpoint (both ends).
    pub fn clear(&self, ep: u8) -> Result<(), String> {
        let pipe = if ep == self.ep_in { self.pipe_in } else { self.pipe_out };
        let _pool = Pool::new();
        let mut err = NIL;
        if unsafe { msg!(pipe, c"clearStallWithError:", &mut err => *mut Id; i8) } != 0 {
            Ok(())
        } else {
            Err(error_of(err).1)
        }
    }

    /// A class request with no data to the interface (the mass storage reset).
    pub fn class_out(&self, request: u8) -> Result<(), String> {
        let _pool = Pool::new();
        let req = DeviceRequest { request_type: 0x21, request, value: 0, index: self.number as u16, length: 0 };
        let mut err = NIL;
        let ok = unsafe {
            msg!(self.interface, c"sendDeviceRequest:data:bytesTransferred:completionTimeout:error:", req => DeviceRequest, NIL => Id, std::ptr::null_mut::<usize>() => *mut usize, 5.0f64 => f64, &mut err => *mut Id; i8)
        } != 0;
        if ok {
            Ok(())
        } else {
            Err(error_of(err).1)
        }
    }

    /// Close everything and hand the recorder back to macOS.
    pub fn give_back(&mut self) {
        let _pool = Pool::new();
        for p in [&mut self.pipe_in, &mut self.pipe_out] {
            release(*p);
            *p = NIL;
        }
        if !self.interface.is_null() {
            unsafe { msg!(self.interface, c"destroy"; ()) };
            release(self.interface);
            self.interface = NIL;
        }
        if !self.device.is_null() {
            if responds(self.device, c"destroyWithOptions:") {
                unsafe { msg!(self.device, c"destroyWithOptions:", DESTROY_SURRENDER => usize; ()) };
                log("IOUSBHost: closed the device and surrendered it to macOS");
            } else {
                unsafe { msg!(self.device, c"destroy"; ()) };
                log("IOUSBHost: closed the device");
            }
            release(self.device);
            self.device = NIL;
        }
    }
}

impl Drop for HostDevice {
    fn drop(&mut self) {
        self.give_back();
    }
}

/// The bulk IN and OUT endpoint addresses of interface `number` (alternate
/// setting 0) in a configuration descriptor. 0 where not found.
fn bulk_endpoints(desc: &[u8], number: u8) -> (u8, u8) {
    let (mut ep_in, mut ep_out) = (0u8, 0u8);
    let mut ours = false;
    let mut i = 0;
    while i + 2 <= desc.len() {
        let len = desc[i] as usize;
        if len < 2 || i + len > desc.len() {
            break;
        }
        match desc[i + 1] {
            4 if len >= 4 => ours = desc[i + 2] == number && desc[i + 3] == 0,
            5 if ours && len >= 4 => {
                let (address, attributes) = (desc[i + 2], desc[i + 3]);
                if attributes & 3 == 2 {
                    if address & 0x80 != 0 {
                        ep_in = address;
                    } else {
                        ep_out = address;
                    }
                }
            }
            _ => {}
        }
        i += len;
    }
    (ep_in, ep_out)
}

#[cfg(test)]
mod tests {
    use super::bulk_endpoints;

    #[test]
    fn finds_the_bulk_endpoints() {
        // Configuration, interface 0 (mass storage), bulk IN 0x81, bulk OUT 0x02,
        // then an interface 1 with an interrupt endpoint that mustn't count.
        let desc = [
            9, 2, 48, 0, 2, 1, 0, 0x80, 50, //
            9, 4, 0, 0, 2, 8, 5, 0x50, 0, //
            7, 5, 0x81, 2, 0, 2, 0, //
            7, 5, 0x02, 2, 0, 2, 0, //
            9, 4, 1, 0, 1, 0xff, 0, 0, 0, //
            7, 5, 0x83, 3, 8, 0, 10,
        ];
        assert_eq!(bulk_endpoints(&desc, 0), (0x81, 0x02));
        assert_eq!(bulk_endpoints(&desc, 1), (0, 0));
    }
}
