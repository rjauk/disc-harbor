//! Talking to a Hi-MD recorder's drive with Sony's own disc commands. The
//! drive stays mounted: on Windows they go through Windows' SCSI pass-through,
//! on Linux through the kernel's SG_IO call on the recorder's disk device.
//! (macOS has neither, so there the recorder is taken over for the commands:
//! see mac.rs.)
//!
//! The command layout is ported from the open-source himd-js library
//! (GPL-2.0), which follows the linux-minidisc project's notes.

/// Why the commands couldn't be sent.
#[derive(Debug)]
pub enum ScsiError {
    /// The system wants admin rights for these commands (Windows), or the
    /// person's password (Linux, without the permission rule). Not on a Mac,
    /// where the writer asks for the password itself.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    NeedsAdmin,
    /// The recorder is still busy (usually saving music it was just sent);
    /// asking again a little later works.
    Busy(String),
    Other(String),
}

impl std::fmt::Display for ScsiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScsiError::NeedsAdmin if cfg!(target_os = "windows") => write!(f, "Windows needs permission to talk to the recorder"),
            ScsiError::NeedsAdmin => write!(f, "The computer needs your password to talk to the recorder"),
            ScsiError::Busy(s) | ScsiError::Other(s) => write!(f, "{s}"),
        }
    }
}

/// What the recorder sends in the second step of the handshake.
pub struct Stage2 {
    pub disc_id: [u8; 16],
    pub mac: [u8; 8],
}

/// The recorder's integrity value for the disc.
pub struct Icv {
    pub header: [u8; 8],
}

/// The answer to one command, before it's judged.
struct Reply {
    /// SCSI status (0 = good, 2 = check condition, 8 = busy).
    status: u8,
    sense: [u8; 32],
    data: Vec<u8>,
}

/// Turn a refused command into an error, telling "busy, ask again" apart.
fn judge(r: Reply) -> Result<Vec<u8>, ScsiError> {
    if r.status == 0 {
        return Ok(r.data);
    }
    let key = r.sense[2] & 0x0f;
    let msg = format!("The recorder refused a command (status {}, sense {key:x}/{:02x}/{:02x})", r.status, r.sense[12], r.sense[13]);
    // Busy status, or "not ready" while it becomes ready or an operation
    // (saving to the disc) is in progress (sense 2/04/xx).
    let busy = r.status == 0x08 || (key == 2 && r.sense[12] == 0x04);
    Err(if busy { ScsiError::Busy(msg) } else { ScsiError::Other(msg) })
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FlushFileBuffers};
    use windows_sys::Win32::System::IO::DeviceIoControl;

    const IOCTL_SCSI_PASS_THROUGH: u32 = 0x0004_D004;
    const DATA_OUT: u8 = 0;
    const DATA_IN: u8 = 1;

    #[repr(C)]
    struct ScsiPassThrough {
        length: u16,
        scsi_status: u8,
        path_id: u8,
        target_id: u8,
        lun: u8,
        cdb_length: u8,
        sense_info_length: u8,
        data_in: u8,
        data_transfer_length: u32,
        timeout_value: u32,
        data_buffer_offset: usize,
        sense_info_offset: u32,
        cdb: [u8; 16],
    }

    #[repr(C)]
    struct Request {
        spt: ScsiPassThrough,
        sense: [u8; 32],
        data: [u8; 0x1000],
    }

    pub struct Drive {
        h: HANDLE,
    }

    unsafe impl Send for Drive {}

    impl Drop for Drive {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.h) };
        }
    }

    impl Drive {
        /// Open the drive (e.g. "E:\") for commands.
        pub fn open(root: &std::path::Path) -> Result<Drive, ScsiError> {
            let s = root.display().to_string();
            let letter = s.chars().next().filter(|c| c.is_ascii_alphabetic()).ok_or_else(|| ScsiError::Other("Not a drive letter".into()))?;
            let name: Vec<u16> = format!("\\\\.\\{letter}:").encode_utf16().chain(Some(0)).collect();
            let h = unsafe {
                CreateFileW(name.as_ptr(), 0x8000_0000 | 0x4000_0000, 1 | 2, std::ptr::null(), 3, 0, std::ptr::null_mut())
            };
            if h == INVALID_HANDLE_VALUE {
                let e = unsafe { GetLastError() };
                return Err(if e == 5 { ScsiError::NeedsAdmin } else { ScsiError::Other(format!("Couldn't open the drive (Windows error {e})")) });
            }
            Ok(Drive { h })
        }

        /// Make Windows write everything it has cached for this drive.
        pub fn flush(&self) {
            unsafe { FlushFileBuffers(self.h) };
        }

        pub(super) fn command(&self, cdb: &[u8; 16], data_in: bool, len: usize, out: &[u8]) -> Result<Vec<u8>, ScsiError> {
            let mut req: Box<Request> = Box::new(unsafe { std::mem::zeroed() });
            req.spt.length = std::mem::size_of::<ScsiPassThrough>() as u16;
            req.spt.cdb_length = 16;
            req.spt.sense_info_length = 32;
            req.spt.data_in = if data_in { DATA_IN } else { DATA_OUT };
            req.spt.data_transfer_length = len as u32;
            req.spt.timeout_value = 60;
            req.spt.data_buffer_offset = std::mem::offset_of!(Request, data);
            req.spt.sense_info_offset = std::mem::offset_of!(Request, sense) as u32;
            req.spt.cdb = *cdb;
            if !data_in {
                req.data[..out.len()].copy_from_slice(out);
            }
            let size = std::mem::size_of::<Request>() as u32;
            let mut got = 0u32;
            let p = &mut *req as *mut Request as *mut core::ffi::c_void;
            let ok = unsafe { DeviceIoControl(self.h, IOCTL_SCSI_PASS_THROUGH, p, size, p, size, &mut got, std::ptr::null_mut()) };
            if ok == 0 {
                let e = unsafe { GetLastError() };
                let msg = format!("The recorder didn't take a command (Windows error {e})");
                return Err(match e {
                    5 => ScsiError::NeedsAdmin,
                    // ERROR_SEM_TIMEOUT: no answer in time, the recorder was busy.
                    121 => ScsiError::Busy(msg),
                    _ => ScsiError::Other(msg),
                });
            }
            judge(Reply { status: req.spt.scsi_status, sense: req.sense, data: req.data[..len].to_vec() })
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::os::unix::io::AsRawFd;

    /// The kernel's SG_IO request (include/scsi/sg.h, struct sg_io_hdr).
    #[repr(C)]
    struct SgIoHdr {
        interface_id: i32,
        dxfer_direction: i32,
        cmd_len: u8,
        mx_sb_len: u8,
        iovec_count: u16,
        dxfer_len: u32,
        dxferp: *mut libc::c_void,
        cmdp: *const u8,
        sbp: *mut u8,
        timeout: u32,
        flags: u32,
        pack_id: i32,
        usr_ptr: *mut libc::c_void,
        status: u8,
        masked_status: u8,
        msg_status: u8,
        sb_len_wr: u8,
        host_status: u16,
        driver_status: u16,
        resid: i32,
        duration: u32,
        info: u32,
    }

    const SG_IO: libc::c_ulong = 0x2285;
    const SG_DXFER_TO_DEV: i32 = -2;
    const SG_DXFER_FROM_DEV: i32 = -3;

    pub struct Drive {
        dev: std::fs::File,
        /// Where the disc is mounted, for flushing its files.
        root: std::path::PathBuf,
    }

    impl Drive {
        /// Open the recorder's disk device (e.g. /dev/sdb) behind the folder
        /// the disc is mounted on.
        pub fn open(root: &std::path::Path) -> Result<Drive, ScsiError> {
            let m = crate::mounts::mount_of(root).ok_or_else(|| ScsiError::Other(format!("Couldn't tell which device {} is", root.display())))?;
            let disk = crate::mounts::whole_disk(&m.dev).ok_or_else(|| ScsiError::Other(format!("Couldn't find the disk device for {}", root.display())))?;
            use std::os::unix::fs::OpenOptionsExt;
            match std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(&disk) {
                Ok(dev) => Ok(Drive { dev, root: m.point }),
                Err(e) if matches!(e.raw_os_error(), Some(libc::EACCES) | Some(libc::EPERM)) => Err(ScsiError::NeedsAdmin),
                Err(e) => Err(ScsiError::Other(format!("Couldn't open {}: {e}", disk.display()))),
            }
        }

        /// Make Linux write everything it has cached for the disc.
        pub fn flush(&self) {
            if let Ok(d) = std::fs::File::open(&self.root) {
                unsafe { libc::syncfs(d.as_raw_fd()) };
            }
            let _ = self.dev.sync_all();
        }

        pub(super) fn command(&self, cdb: &[u8; 16], data_in: bool, len: usize, out: &[u8]) -> Result<Vec<u8>, ScsiError> {
            let mut data = vec![0u8; len];
            if !data_in {
                data[..out.len()].copy_from_slice(out);
            }
            let mut sense = [0u8; 32];
            // SAFETY: plain data; every pointer below outlives the call.
            let mut h: SgIoHdr = unsafe { std::mem::zeroed() };
            h.interface_id = b'S' as i32;
            h.dxfer_direction = if data_in { SG_DXFER_FROM_DEV } else { SG_DXFER_TO_DEV };
            h.cmd_len = 16;
            h.mx_sb_len = sense.len() as u8;
            h.dxfer_len = len as u32;
            h.dxferp = data.as_mut_ptr().cast();
            h.cmdp = cdb.as_ptr();
            h.sbp = sense.as_mut_ptr();
            h.timeout = 60_000;
            let r = unsafe { libc::ioctl(self.dev.as_raw_fd(), SG_IO as _, &mut h as *mut SgIoHdr) };
            if r < 0 {
                let e = std::io::Error::last_os_error();
                let msg = format!("The recorder didn't take a command ({e})");
                return Err(match e.raw_os_error() {
                    Some(libc::EACCES) | Some(libc::EPERM) => ScsiError::NeedsAdmin,
                    Some(libc::EBUSY) | Some(libc::ETIMEDOUT) => ScsiError::Busy(msg),
                    _ => ScsiError::Other(msg),
                });
            }
            // DID_TIME_OUT (3): no answer in time, the recorder was busy.
            if h.host_status == 3 {
                return Err(ScsiError::Busy("The recorder didn't answer in time".into()));
            }
            if h.host_status != 0 && h.status == 0 {
                return Err(ScsiError::Other(format!("The recorder didn't take a command (host status {})", h.host_status)));
            }
            judge(Reply { status: h.status, sense, data })
        }
    }
}

/// macOS: the disc is unmounted and the recorder taken over from macOS for
/// the commands, and given back for the file work (see mac.rs).
#[cfg(target_os = "macos")]
mod imp {
    use super::*;

    pub struct Drive(crate::mac::Drive);

    impl Drive {
        pub fn open(root: &std::path::Path) -> Result<Drive, ScsiError> {
            crate::mac::Drive::open(root).map(Drive)
        }
        pub fn flush(&self) {
            self.0.flush()
        }
        pub(super) fn command(&self, cdb: &[u8; 16], data_in: bool, len: usize, out: &[u8]) -> Result<Vec<u8>, ScsiError> {
            let (status, sense, data) = self.0.command(cdb, data_in, len, out)?;
            judge(Reply { status, sense, data })
        }
        /// The next steps use the disc's files: give the recorder back to
        /// macOS and wait for the disc to be mounted again.
        pub fn use_files(&self) -> Result<(), String> {
            self.0.use_files()
        }
        pub fn note_handshake(&self) {
            self.0.note_handshake()
        }
        /// Is the last handshake's session still open (the recorder hasn't
        /// been given back to macOS since)?
        pub fn handshake_valid(&self) -> bool {
            self.0.handshake_valid()
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
mod imp {
    use super::*;

    pub struct Drive;

    impl Drive {
        pub fn open(_root: &std::path::Path) -> Result<Drive, ScsiError> {
            Err(ScsiError::Other("Writing this format to Hi-MD discs needs Windows, Linux or macOS".into()))
        }
        pub fn flush(&self) {}
        pub(super) fn command(&self, _: &[u8; 16], _: bool, _: usize, _: &[u8]) -> Result<Vec<u8>, ScsiError> {
            unreachable!()
        }
    }
}

pub use imp::Drive;

/// Elsewhere the commands go to the mounted disc, so its files can always be
/// used and a handshake stays good: nothing to do.
#[cfg(not(target_os = "macos"))]
impl Drive {
    pub fn use_files(&self) -> Result<(), String> {
        Ok(())
    }
    pub fn note_handshake(&self) {}
    pub fn handshake_valid(&self) -> bool {
        true
    }
}

/// Sony's disc commands, the same everywhere.
impl Drive {
    fn drm_read(&self, param: u8, len: usize) -> Result<Vec<u8>, ScsiError> {
        let cdb = [0xa4, 0, 0, 0, 0, 0, 0, 0xbd, (len >> 8) as u8, len as u8, param, 0, 0, 0, 0, 0];
        let r = self.command(&cdb, true, len, &[])?;
        Ok(r[2..].to_vec())
    }

    fn drm_write(&self, param: u8, data: &[u8]) -> Result<(), ScsiError> {
        let mut buf = Vec::with_capacity(data.len() + 2);
        buf.extend_from_slice(&(data.len() as u16).to_be_bytes());
        buf.extend_from_slice(data);
        let len = buf.len();
        let cdb = [0xa3, 0, 0, 0, 0, 0, 0, 0xbd, (len >> 8) as u8, len as u8, param, 0, 0, 0, 0, 0];
        self.command(&cdb, false, len, &buf).map(|_| ())
    }

    pub fn write_host_leaf_id(&self, leaf: &[u8; 8], nonce: &[u8; 8]) -> Result<(), ScsiError> {
        let mut b = [0u8; 18];
        b[2..10].copy_from_slice(leaf);
        b[10..18].copy_from_slice(nonce);
        self.drm_write(0x30, &b)
    }

    pub fn auth_stage2(&self) -> Result<(Stage2, [u8; 8]), ScsiError> {
        let d = self.drm_read(0x31, 0x43c)?;
        if d[0] != 0 || d[1] != 0 {
            return Err(ScsiError::Other("The recorder gave an unexpected answer (step 2)".into()));
        }
        let r = &d[2..];
        let ekb = &r[48..52];
        if ekb != [0, 1, 0, 0x12] {
            return Err(ScsiError::Other("This disc uses a key set Disc Harbor doesn't know".into()));
        }
        let mut disc_id = [0u8; 16];
        disc_id.copy_from_slice(&r[0..16]);
        let mut mac = [0u8; 8];
        mac.copy_from_slice(&r[16..24]);
        let mut nonce = [0u8; 8];
        nonce.copy_from_slice(&r[32..40]);
        Ok((Stage2 { disc_id, mac }, nonce))
    }

    pub fn auth_stage3(&self, host_mac: &[u8; 8]) -> Result<(), ScsiError> {
        let mut b = vec![0u8; 0x41a];
        b[2..10].copy_from_slice(host_mac);
        b[10..42].copy_from_slice(&[
            0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x09, 0x00, 0x01, 0x00, 0x12, 0x00, 0x00, 0x00, 0x00, 0xec, 0xd2, 0x63,
            0xdb, 0xfe, 0xc8, 0x3d, 0xd3, 0x25, 0x28, 0x4b, 0x7b, 0x8c, 0xe4, 0xdf, 0xd1,
        ]);
        self.drm_write(0x32, &b)
    }

    pub fn read_icv(&self) -> Result<Icv, ScsiError> {
        let d = self.drm_read(0x33, 0x404)?;
        let mut header = [0u8; 8];
        header.copy_from_slice(&d[2..10]);
        Ok(Icv { header })
    }

    pub fn write_icv(&self, header: &[u8; 8], icv: &[u8; 16], mac: &[u8; 8]) -> Result<(), ScsiError> {
        let mut b = vec![0u8; 0x402];
        b[2..10].copy_from_slice(header);
        b[10..26].copy_from_slice(icv);
        b[26..34].copy_from_slice(mac);
        self.drm_write(0x34, &b)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// By hand, as root: send one read-only query (the disc's signature) to
    /// the disk holding "/" (or DH_HIMD_ROOT, a mounted Hi-MD disc). A
    /// recorder answers; any other disk refuses it, which still shows the
    /// command went through SG_IO and the reply was understood.
    #[test]
    #[ignore]
    fn sends_a_command_through_sg_io() {
        let root = std::env::var("DH_HIMD_ROOT").unwrap_or_else(|_| "/".into());
        let m = crate::mounts::mount_of(std::path::Path::new(&root)).expect("mount");
        println!("{root}: {m:?} -> {:?}", crate::mounts::whole_disk(&m.dev));
        let drive = match Drive::open(std::path::Path::new(&root)) {
            Ok(d) => d,
            Err(e) => panic!("open: {e:?}"),
        };
        match drive.read_icv() {
            Ok(icv) => println!("answered: header {:02x?}", icv.header),
            Err(e) => println!("refused: {e:?}"),
        }
    }
}
