//! Spotting MiniDisc recorders on USB, and (on Windows) giving them a driver.
//!
//! Windows has no driver for Net MD recorders, so they show up as "Unknown
//! device" (Code 28). Windows does ship a generic, Microsoft-signed USB driver
//! called WinUSB ("WinUsb Device", in winusb.inf). We attach that built-in
//! driver to the recorder ourselves, the same thing Device Manager does when
//! you pick "Universal Serial Bus devices > WinUsb Device" by hand, so no
//! extra tools (like Zadig) and no unsigned drivers are needed.

/// Net MD recorders: USB vendor id, product id, model.
pub const NETMD_IDS: &[(u16, u16, &str)] = &[
    (0x04dd, 0x7202, "Sharp IM-MT899H"),
    (0x04dd, 0x9013, "Sharp IM-DR400"),
    (0x04dd, 0x9014, "Sharp IM-DR80"),
    (0x054c, 0x0034, "Sony PCLK-XX"),
    (0x054c, 0x0036, "Sony Net MD"),
    (0x054c, 0x0075, "Sony MZ-N1"),
    (0x054c, 0x007c, "Sony Net MD"),
    (0x054c, 0x0080, "Sony LAM-1"),
    (0x054c, 0x0081, "Sony MDS-JB980/NT1/JE780"),
    (0x054c, 0x0084, "Sony MZ-N505"),
    (0x054c, 0x0085, "Sony MZ-S1"),
    (0x054c, 0x0086, "Sony MZ-N707"),
    (0x054c, 0x008e, "Sony CMT-C7NT"),
    (0x054c, 0x0097, "Sony PCGA-MDN1"),
    (0x054c, 0x00ad, "Sony CMT-L7HD"),
    (0x054c, 0x00c6, "Sony MZ-N10"),
    (0x054c, 0x00c7, "Sony MZ-N910"),
    (0x054c, 0x00c8, "Sony MZ-N710/NF810"),
    (0x054c, 0x00c9, "Sony MZ-N510/N610"),
    (0x054c, 0x00ca, "Sony MZ-NE410/NF520D"),
    (0x054c, 0x00e7, "Sony CMT-M333NT/M373NT"),
    (0x054c, 0x00eb, "Sony MZ-NE810/NE910"),
    (0x054c, 0x0101, "Sony LAM"),
    (0x054c, 0x0113, "Aiwa AM-NX1"),
    (0x054c, 0x013f, "Sony MDS-S500"),
    (0x054c, 0x014c, "Aiwa AM-NX9"),
    (0x054c, 0x017e, "Sony MZ-NH1"),
    (0x054c, 0x0180, "Sony MZ-NH3D"),
    (0x054c, 0x0182, "Sony MZ-NH900"),
    (0x054c, 0x0184, "Sony MZ-NH700/NH800"),
    (0x054c, 0x0186, "Sony MZ-NH600"),
    (0x054c, 0x0187, "Sony MZ-NH600D"),
    (0x054c, 0x0188, "Sony MZ-N920"),
    (0x054c, 0x018a, "Sony LAM-3"),
    (0x054c, 0x01e9, "Sony MZ-DH10P"),
    (0x054c, 0x0219, "Sony MZ-RH10"),
    (0x054c, 0x021b, "Sony MZ-RH710/RH910"),
    (0x054c, 0x021d, "Sony CMT-AH10"),
    (0x054c, 0x022c, "Sony CMT-AH10"),
    (0x054c, 0x023c, "Sony DS-HMD1"),
    (0x054c, 0x0286, "Sony MZ-RH1"),
    (0x054c, 0x011a, "Sony CMT-SE7"),
    (0x054c, 0x0148, "Sony MDS-A1"),
    (0x0b28, 0x1004, "Kenwood MDX-J9"),
    (0x04da, 0x23b3, "Panasonic SJ-MR250"),
    (0x04da, 0x23b6, "Panasonic SJ-MR270"),
];

/// The MiniDisc recorders on USB right now, in Net MD or Hi-MD mode, by
/// model (whether or not they can be used yet). Sorted.
pub fn recorders_on_usb(list: &[UsbEntry]) -> Vec<String> {
    let mut out: Vec<String> = list
        .iter()
        .filter(|e| !e.instance_id.to_uppercase().contains("&MI_"))
        .filter_map(|e| {
            let (v, p) = (e.vid?, e.pid?);
            NETMD_IDS
                .iter()
                .find(|(a, b, _)| *a == v && *b == p)
                .map(|x| x.2.to_string())
                .or_else(|| crate::himd::HIMD_IDS.iter().find(|(a, b, _)| *a == v && *b == p).map(|x| format!("{} (Hi-MD mode)", x.2)))
        })
        .collect();
    out.sort();
    out
}

/// A recorder (or a Sony device that might be one) seen on USB.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub name: String,
    pub vid: u16,
    pub pid: u16,
    /// In the Net MD list above.
    pub known: bool,
    /// The driver Windows uses for it (None = no driver, "Unknown device").
    pub driver: Option<String>,
    /// Windows device instance id, used to install the driver.
    pub instance_id: String,
    /// The app can open it (on Windows: the driver is WinUSB).
    pub ready: bool,
}

/// Brands whose USB vendor ids belong to MiniDisc recorders (Sony/Aiwa, Sharp, Kenwood, Panasonic).
pub const MD_VENDORS: &[u16] = &[0x054c, 0x04dd, 0x0b28, 0x04da];

/// One USB device as Windows' Device Manager sees it (used for the device list view).
#[derive(Clone, Debug, PartialEq)]
pub struct UsbEntry {
    pub name: String,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    pub instance_id: String,
    /// The driver service (e.g. "WINUSB", "usbccgp"); None = no driver.
    pub service: Option<String>,
    /// Device Manager problem code (0 = working, 28 = no driver installed).
    pub problem: u32,
    /// Net MD model name when the ids are in our list.
    pub known: Option<&'static str>,
}

impl UsbEntry {
    pub fn ids(&self) -> String {
        match (self.vid, self.pid) {
            (Some(v), Some(p)) => format!("{v:04X}:{p:04X}"),
            _ => "unreadable".into(),
        }
    }
    pub fn has_driver(&self) -> bool {
        self.service.is_some() && self.problem == 0
    }
    pub fn is_winusb(&self) -> bool {
        self.service.as_deref().map(|s| s.eq_ignore_ascii_case("winusb")).unwrap_or(false) && self.problem == 0
    }
    /// Could this be a MiniDisc recorder that still needs a driver?
    pub fn md_candidate(&self) -> bool {
        !self.has_driver()
            && !self.instance_id.to_uppercase().contains("&MI_")
            && (self.known.is_some() || self.vid.map(|v| MD_VENDORS.contains(&v)).unwrap_or(false))
    }
}

fn hex_after(s: &str, tag: &str) -> Option<u16> {
    let i = s.find(tag)? + tag.len();
    u16::from_str_radix(s.get(i..i + 4)?, 16).ok()
}

/// Every present USB device, including ones without a driver ("Unknown device").
/// Devices with no driver are never started by Windows, so USB libraries can't
/// see them; Device Manager's own list (SetupAPI) can.
#[cfg(target_os = "windows")]
pub fn list_usb() -> Vec<UsbEntry> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows_sys::Win32::Devices::Properties::{DEVPKEY_Device_BusReportedDeviceDesc, DEVPROPTYPE};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    fn from_wide_bytes(b: &[u8]) -> String {
        let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let end = w.iter().position(|c| *c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..end])
    }

    let mut out = Vec::new();
    unsafe {
        let enumerator = wide("USB");
        let set = SetupDiGetClassDevsW(std::ptr::null(), enumerator.as_ptr(), std::ptr::null_mut(), DIGCF_ALLCLASSES | DIGCF_PRESENT);
        if set == -1 {
            return out;
        }
        let reg = |dev: &SP_DEVINFO_DATA, prop: u32| -> Option<String> {
            let mut buf = vec![0u8; 1024];
            let mut kind = 0u32;
            let mut need = 0u32;
            if SetupDiGetDeviceRegistryPropertyW(set, dev, prop, &mut kind, buf.as_mut_ptr(), buf.len() as u32, &mut need) == 0 {
                return None;
            }
            let s = from_wide_bytes(&buf[..(need as usize).min(buf.len())]);
            if s.trim().is_empty() { None } else { Some(s) }
        };
        for i in 0..512 {
            let mut dev: SP_DEVINFO_DATA = std::mem::zeroed();
            dev.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
            if SetupDiEnumDeviceInfo(set, i, &mut dev) == 0 {
                break;
            }
            let mut idbuf = [0u16; 512];
            let mut need = 0u32;
            if SetupDiGetDeviceInstanceIdW(set, &dev, idbuf.as_mut_ptr(), idbuf.len() as u32, &mut need) == 0 {
                continue;
            }
            let end = idbuf.iter().position(|c| *c == 0).unwrap_or(idbuf.len());
            let instance_id = String::from_utf16_lossy(&idbuf[..end]);
            let upper = instance_id.to_uppercase();
            // Skip root hubs and host controllers.
            if upper.starts_with("USB\\ROOT_HUB") {
                continue;
            }
            let (vid, pid) = (hex_after(&upper, "VID_"), hex_after(&upper, "PID_"));

            let mut bus_name = None;
            let mut buf = vec![0u8; 512];
            let mut ptype: DEVPROPTYPE = 0;
            let mut need = 0u32;
            if SetupDiGetDevicePropertyW(set, &dev, &DEVPKEY_Device_BusReportedDeviceDesc, &mut ptype, buf.as_mut_ptr(), buf.len() as u32, &mut need, 0) != 0 {
                let s = from_wide_bytes(&buf[..(need as usize).min(buf.len())]);
                if !s.trim().is_empty() {
                    bus_name = Some(s);
                }
            }
            let name = reg(&dev, SPDRP_FRIENDLYNAME)
                .or(bus_name)
                .or_else(|| reg(&dev, SPDRP_DEVICEDESC))
                .unwrap_or_else(|| "Unknown device".into());
            let service = reg(&dev, SPDRP_SERVICE);
            let mut status = 0u32;
            let mut problem = 0u32;
            if CM_Get_DevNode_Status(&mut status, &mut problem, dev.DevInst, 0) != CR_SUCCESS {
                problem = 0;
            } else if status & DN_HAS_PROBLEM == 0 {
                problem = 0;
            }
            let known = match (vid, pid) {
                (Some(v), Some(p)) => NETMD_IDS.iter().find(|(a, b, _)| *a == v && *b == p).map(|x| x.2),
                _ => None,
            };
            out.push(UsbEntry { name, vid, pid, instance_id, service, problem, known });
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    // Recorders and devices without a driver first.
    out.sort_by_key(|e| (e.known.is_none() && !e.md_candidate(), e.has_driver(), e.name.to_lowercase()));
    out
}

#[cfg(not(target_os = "windows"))]
pub fn list_usb() -> Vec<UsbEntry> {
    let Ok(list) = nusb::list_devices() else { return Vec::new() };
    list.map(|d| UsbEntry {
        name: d.product_string().unwrap_or("USB device").to_string(),
        vid: Some(d.vendor_id()),
        pid: Some(d.product_id()),
        instance_id: String::new(),
        service: Some("os".into()),
        problem: 0,
        known: NETMD_IDS.iter().find(|(a, b, _)| *a == d.vendor_id() && *b == d.product_id()).map(|x| x.2),
    })
    .collect()
}

/// List Net MD recorders, plus driverless devices from MiniDisc brands.
#[cfg(target_os = "windows")]
pub fn scan() -> Vec<Seen> {
    seen_in(list_usb())
}

/// What `scan` gives, the recorders on USB, and a Hi-MD Walkman stuck on the
/// WinUSB driver (Windows only), from one look at USB.
pub fn scan_with_recorders() -> (Vec<Seen>, Vec<String>, Option<(String, String)>) {
    #[cfg(target_os = "windows")]
    {
        let all = list_usb();
        let recs = recorders_on_usb(&all);
        let wrong = himd_on_winusb(&all);
        (seen_in(all), recs, wrong)
    }
    #[cfg(not(target_os = "windows"))]
    {
        (scan(), recorders_on_usb(&list_usb()), None)
    }
}

#[cfg(target_os = "windows")]
fn seen_in(list: Vec<UsbEntry>) -> Vec<Seen> {
    list.into_iter()
        .filter(|e| e.known.is_some() || e.md_candidate())
        .map(|e| Seen {
            name: e.known.map(|s| s.to_string()).unwrap_or_else(|| e.name.clone()),
            vid: e.vid.unwrap_or(0),
            pid: e.pid.unwrap_or(0),
            known: e.known.is_some(),
            driver: if e.has_driver() { e.service.clone() } else { None },
            ready: e.is_winusb(),
            instance_id: e.instance_id,
        })
        .collect()
}

/// List Net MD recorders (other systems need no driver).
#[cfg(not(target_os = "windows"))]
pub fn scan() -> Vec<Seen> {
    let Ok(list) = nusb::list_devices() else { return Vec::new() };
    let mut out = Vec::new();
    for d in list {
        let (vid, pid) = (d.vendor_id(), d.product_id());
        let known = NETMD_IDS.iter().find(|(v, p, _)| *v == vid && *p == pid);
        #[cfg(target_os = "windows")]
        let (driver, instance_id) = (
            d.driver().map(|s| s.to_string()),
            d.instance_id().to_string_lossy().to_string(),
        );
        #[cfg(not(target_os = "windows"))]
        let (driver, instance_id): (Option<String>, String) = (None, String::new());

        #[cfg(target_os = "windows")]
        let ready = driver.as_deref().map(|s| s.eq_ignore_ascii_case("winusb")).unwrap_or(false);
        #[cfg(not(target_os = "windows"))]
        let ready = true;

        match known {
            Some((_, _, name)) => out.push(Seen {
                name: name.to_string(),
                vid,
                pid,
                known: true,
                driver,
                instance_id,
                ready,
            }),
            // A Sony device with no driver that isn't a Net MD recorder:
            // probably a Hi-MD recorder in Hi-MD mode.
            None if vid == 0x054c && driver.is_none() && cfg!(target_os = "windows") => out.push(Seen {
                name: d.product_string().unwrap_or("Sony USB device").to_string(),
                vid,
                pid,
                known: false,
                driver,
                instance_id,
                ready: false,
            }),
            None => {}
        }
    }
    out
}

/// Install the built-in WinUSB driver for a device, asking Windows for admin
/// rights (one "Do you want to allow this app..." prompt). Blocks until done.
#[cfg(target_os = "windows")]
pub fn install_with_prompt(instance_id: &str) -> Result<(), String> {
    // A Walkman in Hi-MD mode is a USB drive: WinUSB would stop it showing
    // up as one. Its driver comes with Windows and needs no setting up.
    if is_himd_instance(instance_id) {
        return Err("This is a Hi-MD Walkman in Hi-MD mode: it uses Windows' own USB storage driver, so no driver needs setting up.".into());
    }
    run_elevated_helper("--install-winusb", instance_id)
}

/// Give a Hi-MD Walkman (in Hi-MD mode) its normal USB storage driver back
/// after WinUSB was put on it: Windows forgets the device and finds it again,
/// choosing the storage driver. Asks for admin rights. Blocks until done.
#[cfg(target_os = "windows")]
pub fn restore_with_prompt(instance_id: &str) -> Result<(), String> {
    run_elevated_helper("--restore-driver", instance_id)
}

/// The USB id in a Windows device instance id ("USB\VID_054C&PID_0185\...").
pub fn ids_of_instance(instance_id: &str) -> Option<(u16, u16)> {
    let up = instance_id.to_uppercase();
    Some((hex_after(&up, "VID_")?, hex_after(&up, "PID_")?))
}

/// The device is a Walkman in Hi-MD mode (by its USB id).
pub fn is_himd_ids(vid: u16, pid: u16) -> bool {
    crate::himd::HIMD_IDS.iter().any(|(v, p, _)| *v == vid && *p == pid)
}

pub fn is_himd_instance(instance_id: &str) -> bool {
    ids_of_instance(instance_id).is_some_and(|(v, p)| is_himd_ids(v, p))
}

/// A Walkman in Hi-MD mode that has the WinUSB driver (so it can't show up as
/// a drive): (model, Windows instance id).
#[cfg(target_os = "windows")]
pub fn himd_on_winusb(list: &[UsbEntry]) -> Option<(String, String)> {
    list.iter().find_map(|e| {
        let (v, p) = (e.vid?, e.pid?);
        let model = crate::himd::HIMD_IDS.iter().find(|(a, b, _)| *a == v && *b == p)?.2;
        e.is_winusb().then(|| (model.to_string(), e.instance_id.clone()))
    })
}

/// Run this program again with admin rights (Windows asks) for one job.
#[cfg(target_os = "windows")]
fn run_elevated_helper(flag: &str, instance_id: &str) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};

    let exe = std::env::current_exe().map_err(|e| format!("Couldn't find the app's own program file: {e}"))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let result_file = std::env::temp_dir().join(format!("disc-harbor-driver-{stamp}.txt"));
    let params = format!("{flag} \"{}\" \"{}\"", instance_id, result_file.display());

    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let verb = wide("runas".as_ref());
    let file = wide(exe.as_os_str());
    let args = wide(params.as_ref());

    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = args.as_ptr();
        info.nShow = 0; // hidden
        if ShellExecuteExW(&mut info) == 0 {
            let err = GetLastError();
            return Err(if err == 1223 {
                "The driver setup was cancelled (Windows asked for permission and it wasn't given).".into()
            } else {
                format!("Couldn't start the driver setup (Windows error {err}).")
            });
        }
        if info.hProcess.is_null() {
            return Err("Couldn't follow the driver setup.".into());
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        let msg = std::fs::read_to_string(&result_file).unwrap_or_default();
        let _ = std::fs::remove_file(&result_file);
        if code == 0 {
            Ok(())
        } else if msg.trim().is_empty() {
            Err(format!("The driver setup failed (code {code})."))
        } else {
            Err(msg.trim().to_string())
        }
    }
}

/// Runs in the elevated helper process: attach winusb.inf's "WinUsb Device"
/// driver to the device with this instance id. Returns true if Windows wants a restart.
#[cfg(target_os = "windows")]
pub fn install_winusb(instance_id: &str) -> Result<bool, String> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows_sys::Win32::Foundation::GetLastError;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    fn from_wide(w: &[u16]) -> String {
        let end = w.iter().position(|c| *c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..end])
    }
    let fail = |what: &str| format!("{what} (Windows error {})", unsafe { GetLastError() });

    let windir = std::env::var("SystemRoot").or_else(|_| std::env::var("windir")).unwrap_or_else(|_| "C:\\Windows".into());
    let inf = format!("{windir}\\INF\\winusb.inf");
    if !std::path::Path::new(&inf).exists() {
        return Err(format!("Windows' built-in WinUSB driver wasn't found at {inf}"));
    }

    unsafe {
        let set = SetupDiCreateDeviceInfoList(std::ptr::null(), std::ptr::null_mut());
        if set == -1 {
            return Err(fail("Couldn't open the device list"));
        }
        struct Guard(HDEVINFO);
        impl Drop for Guard {
            fn drop(&mut self) {
                unsafe {
                    SetupDiDestroyDeviceInfoList(self.0);
                }
            }
        }
        let _guard = Guard(set);

        let mut dev: SP_DEVINFO_DATA = std::mem::zeroed();
        dev.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
        let id = wide(instance_id);
        if SetupDiOpenDeviceInfoW(set, id.as_ptr(), std::ptr::null_mut(), 0, &mut dev) == 0 {
            return Err(fail("Couldn't find the recorder in Windows' device list - is it still plugged in?"));
        }

        // Put the device in the "Universal Serial Bus devices" class so the
        // WinUSB driver shows up as a choice for it (as in Device Manager).
        let class = wide("{88BAE032-5A81-49F0-BC3D-A4FF138216D6}");
        SetupDiSetDeviceRegistryPropertyW(set, &mut dev, SPDRP_CLASSGUID, class.as_ptr() as *const u8, (class.len() * 2) as u32);

        // Look for drivers only in winusb.inf.
        let mut params: SP_DEVINSTALL_PARAMS_W = std::mem::zeroed();
        params.cbSize = std::mem::size_of::<SP_DEVINSTALL_PARAMS_W>() as u32;
        if SetupDiGetDeviceInstallParamsW(set, &dev, &mut params) == 0 {
            return Err(fail("Couldn't read the device's install settings"));
        }
        params.Flags |= DI_ENUMSINGLEINF;
        params.FlagsEx |= DI_FLAGSEX_ALLOWEXCLUDEDDRVS;
        let inf_w = wide(&inf);
        params.DriverPath = [0; 260];
        params.DriverPath[..inf_w.len().min(259)].copy_from_slice(&inf_w[..inf_w.len().min(259)]);
        if SetupDiSetDeviceInstallParamsW(set, &dev, &params) == 0 {
            return Err(fail("Couldn't set the device's install settings"));
        }
        if SetupDiBuildDriverInfoList(set, &mut dev, SPDIT_CLASSDRIVER) == 0 {
            return Err(fail("Couldn't list the WinUSB driver"));
        }

        // Pick "WinUsb Device" (the plain one, not ADB/Billboard variants).
        let mut chosen: Option<SP_DRVINFO_DATA_V2_W> = None;
        let mut seen = Vec::new();
        for i in 0..64 {
            let mut drv: SP_DRVINFO_DATA_V2_W = std::mem::zeroed();
            drv.cbSize = std::mem::size_of::<SP_DRVINFO_DATA_V2_W>() as u32;
            if SetupDiEnumDriverInfoW(set, &dev, SPDIT_CLASSDRIVER, i, &mut drv) == 0 {
                break;
            }
            let desc = from_wide(&drv.Description);
            let lower = desc.to_lowercase();
            if lower == "winusb device" {
                chosen = Some(drv);
                break;
            }
            if chosen.is_none() && lower.contains("winusb") && !lower.contains("adb") && !lower.contains("billboard") {
                chosen = Some(drv);
            }
            seen.push(desc);
        }
        let Some(mut drv) = chosen else {
            SetupDiDestroyDriverInfoList(set, &dev, SPDIT_CLASSDRIVER);
            return Err(format!("Windows didn't offer the WinUSB driver (found: {})", seen.join(", ")));
        };
        if SetupDiSetSelectedDriverW(set, &mut dev, &mut drv) == 0 {
            SetupDiDestroyDriverInfoList(set, &dev, SPDIT_CLASSDRIVER);
            return Err(fail("Couldn't choose the WinUSB driver"));
        }
        let mut reboot = 0;
        let ok = DiInstallDevice(std::ptr::null_mut(), set, &dev, &drv, 0, &mut reboot);
        let err = if ok == 0 { Some(fail("Windows refused to install the WinUSB driver")) } else { None };
        SetupDiDestroyDriverInfoList(set, &dev, SPDIT_CLASSDRIVER);
        match err {
            Some(e) => Err(e),
            None => Ok(reboot != 0),
        }
    }
}

/// Runs in the elevated helper process: take the device off Windows' list
/// and look for devices again, so Windows chooses its driver afresh (for a
/// Hi-MD Walkman: the USB storage driver, as WinUSB only goes on by hand).
#[cfg(target_os = "windows")]
pub fn restore_driver(instance_id: &str) -> Result<bool, String> {
    if !is_himd_instance(instance_id) {
        return Err("Only a Hi-MD Walkman's driver can be put back this way.".into());
    }
    let pnputil = |args: &[&str]| -> Result<String, String> {
        let mut cmd = std::process::Command::new("pnputil");
        cmd.args(args);
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // no console window
        }
        let out = cmd.output().map_err(|e| format!("Couldn't run Windows' pnputil: {e}"))?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() { Ok(text) } else { Err(format!("pnputil {}: {text}", args.join(" "))) }
    };
    pnputil(&["/remove-device", instance_id])?;
    pnputil(&["/scan-devices"])?;
    Ok(false)
}

/// Entry point of the elevated helper: `--install-winusb <instance id> <result file>`
/// (or `--restore-driver ...`).
#[cfg(target_os = "windows")]
pub fn helper_main(instance_id: &str, result_file: &str) -> i32 {
    if is_himd_instance(instance_id) {
        let _ = std::fs::write(result_file, "A Hi-MD Walkman in Hi-MD mode needs no driver setting up.");
        return 1;
    }
    helper_finish(install_winusb(instance_id), result_file)
}

#[cfg(target_os = "windows")]
pub fn restore_main(instance_id: &str, result_file: &str) -> i32 {
    helper_finish(restore_driver(instance_id), result_file)
}

#[cfg(target_os = "windows")]
fn helper_finish(r: Result<bool, String>, result_file: &str) -> i32 {
    match r {
        Ok(reboot) => {
            let _ = std::fs::write(result_file, if reboot { "reboot" } else { "ok" });
            0
        }
        Err(e) => {
            let _ = std::fs::write(result_file, e);
            1
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn scan_runs() {
        // No recorder is attached on the build machine; this just must not fail.
        let seen = super::scan();
        assert!(seen.iter().all(|s| !s.name.is_empty()));
        for s in &seen {
            println!("RECORDER: {} | ready {} | {}", s.name, s.ready, s.instance_id);
        }
    }
}

/// Open Windows' Device Manager (for setting the driver by hand).
pub fn open_device_manager() {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("mmc").arg("devmgmt.msc").spawn();
    }
}
