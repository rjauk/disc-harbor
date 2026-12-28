//! Ending a Hi-MD session: the same as "Safely remove" in Windows (or Eject
//! on a Mac or Linux). The recorder finishes saving, stops the disc and
//! leaves its computer-connection mode, so it doesn't keep spinning while
//! it's plugged in.

use std::path::Path;

/// Safely remove the recorder whose disc shows up at this drive.
pub fn disconnect(root: &Path) -> Result<(), String> {
    imp::disconnect(root)
}

#[cfg(target_os = "windows")]
mod imp {
    use std::path::Path;
    use windows_sys::core::GUID;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows_sys::Win32::System::IO::DeviceIoControl;

    const IOCTL_STORAGE_GET_DEVICE_NUMBER: u32 = 0x002D_1080;
    const GUID_DEVINTERFACE_DISK: GUID = GUID::from_u128(0x53f5_6307_b6bf_11d0_94f2_00a0_c91e_fb8b);

    #[repr(C)]
    #[derive(Default, PartialEq, Clone, Copy)]
    struct DeviceNumber {
        kind: u32,
        number: u32,
        partition: u32,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// Which disk a volume or disk path is (asking doesn't need any access rights).
    fn device_number(path: &[u16]) -> Option<DeviceNumber> {
        // SAFETY: a null-terminated path; the handle is closed below.
        unsafe {
            let h = CreateFileW(path.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
            if h == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut n = DeviceNumber::default();
            let mut got = 0u32;
            let ok = DeviceIoControl(
                h,
                IOCTL_STORAGE_GET_DEVICE_NUMBER,
                std::ptr::null(),
                0,
                &mut n as *mut _ as *mut core::ffi::c_void,
                std::mem::size_of::<DeviceNumber>() as u32,
                &mut got,
                std::ptr::null_mut(),
            );
            CloseHandle(h);
            (ok != 0).then_some(n)
        }
    }

    /// The device (in Windows' device tree) of the disk behind a drive letter.
    pub(super) fn disk_device(letter: char) -> Result<u32, String> {
        let want = device_number(&wide(&format!("\\\\.\\{letter}:"))).ok_or("Windows couldn't tell which device the drive belongs to")?;
        // SAFETY: the device list is destroyed before returning; buffers are sized as asked.
        unsafe {
            let set = SetupDiGetClassDevsW(&GUID_DEVINTERFACE_DISK, std::ptr::null(), std::ptr::null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
            if set == -1 {
                return Err("Couldn't list the computer's disks".into());
            }
            let mut found = None;
            for i in 0..256 {
                let mut iface: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
                iface.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
                if SetupDiEnumDeviceInterfaces(set, std::ptr::null(), &GUID_DEVINTERFACE_DISK, i, &mut iface) == 0 {
                    break;
                }
                let mut need = 0u32;
                SetupDiGetDeviceInterfaceDetailW(set, &iface, std::ptr::null_mut(), 0, &mut need, std::ptr::null_mut());
                if need == 0 {
                    continue;
                }
                // u32s keep the buffer aligned for the structure.
                let mut buf = vec![0u32; (need as usize).div_ceil(4) + 1];
                let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
                (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
                let mut dev: SP_DEVINFO_DATA = std::mem::zeroed();
                dev.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
                if SetupDiGetDeviceInterfaceDetailW(set, &iface, detail, need, std::ptr::null_mut(), &mut dev) == 0 {
                    continue;
                }
                let path_ptr = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
                let mut len = 0usize;
                while *path_ptr.add(len) != 0 {
                    len += 1;
                }
                let mut path: Vec<u16> = std::slice::from_raw_parts(path_ptr, len).to_vec();
                path.push(0);
                if device_number(&path).is_some_and(|n| n.kind == want.kind && n.number == want.number) {
                    found = Some(dev.DevInst);
                    break;
                }
            }
            SetupDiDestroyDeviceInfoList(set);
            found.ok_or_else(|| "Couldn't find the recorder among the computer's disks".into())
        }
    }

    pub fn disconnect(root: &Path) -> Result<(), String> {
        let letter = root.to_string_lossy().chars().next().filter(|c| c.is_ascii_alphabetic()).ok_or("Not a drive letter")?;
        let disk = disk_device(letter)?;
        // SAFETY: plain calls with out-values.
        unsafe {
            // The USB device the disk belongs to is what's safely removed.
            let mut parent = 0u32;
            let target = if CM_Get_Parent(&mut parent, disk, 0) == CR_SUCCESS { parent } else { disk };
            let mut last_veto = 0;
            for attempt in 0..3 {
                if attempt > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(800));
                }
                let mut veto: PNP_VETO_TYPE = 0;
                let mut name = [0u16; 260];
                let r = CM_Request_Device_EjectW(target, &mut veto, name.as_mut_ptr(), name.len() as u32, 0);
                if r == CR_SUCCESS && veto == 0 {
                    return Ok(());
                }
                last_veto = veto;
            }
            Err(if last_veto != 0 {
                "Windows says the recorder is still in use: close any window or program showing its files (such as File Explorer) and press Disconnect again.".into()
            } else {
                "Windows couldn't stop the recorder. Try \"Safely remove\" in Windows instead.".into()
            })
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use std::path::Path;

    pub fn disconnect(root: &Path) -> Result<(), String> {
        let tries: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
            &[("diskutil", &["eject"])]
        } else {
            &[("gio", &["mount", "-e"]), ("umount", &[])]
        };
        let mut why = String::from("No eject tool was found");
        for (prog, args) in tries {
            match std::process::Command::new(prog).args(*args).arg(root).output() {
                Ok(o) if o.status.success() => return Ok(()),
                Ok(o) => why = String::from_utf8_lossy(&o.stderr).trim().to_string(),
                Err(_) => continue,
            }
        }
        Err(format!("Couldn't eject the recorder's drive: {why}"))
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    /// Finding the disk behind a drive letter works (the system drive, which
    /// is only looked up, never removed).
    #[test]
    fn finds_the_disk_behind_a_drive() {
        let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let letter = sys.chars().next().unwrap();
        assert!(super::imp::disk_device(letter).is_ok());
    }
}
