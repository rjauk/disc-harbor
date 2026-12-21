//! Stands in for Hi-MD writing in builds made without it (the downloads).
//!
//! Disc Harbor's Hi-MD writing (himd_write.rs, himd_crypto.rs, himd_scsi.rs)
//! is ported from himd-js, which is licensed under the GPL version 2 only.
//! That licence can't be combined with some libraries the app needs
//! (Apache-2.0 and GPL-3.0 ones), so programs given to other people are
//! built without the "himd-write" feature: Hi-MD discs can still be viewed
//! and played, and this file answers the rest with a friendly "not in this
//! build". Build with the feature (the default) for your own use.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Hi-MD writing is part of this build.
pub const AVAILABLE: bool = false;

const NOT_HERE: &str = "Writing to Hi-MD discs isn't part of this version of Disc Harbor (its code has a different licence). Viewing Hi-MD discs works.";

/// The formats Hi-MD discs hold (shown in the picker, greyed out here).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HimdMode {
    Pcm,
    Atrac3Plus352,
    Lp2,
    Lp4,
}

impl HimdMode {
    pub const ALL: [HimdMode; 4] = [HimdMode::Pcm, HimdMode::Atrac3Plus352, HimdMode::Lp2, HimdMode::Lp4];

    pub fn short(self) -> &'static str {
        match self {
            HimdMode::Pcm => "PCM",
            HimdMode::Atrac3Plus352 => "ATRAC3plus 352",
            HimdMode::Lp2 => "LP2",
            HimdMode::Lp4 => "LP4",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            HimdMode::Pcm => "PCM (lossless, CD quality)",
            HimdMode::Atrac3Plus352 => "ATRAC3plus 352 kbps",
            HimdMode::Lp2 => "LP2 (ATRAC3 132 kbps)",
            HimdMode::Lp4 => "LP4 (ATRAC3 66 kbps)",
        }
    }
    pub fn note(self) -> &'static str {
        NOT_HERE
    }
    /// Bytes of disc per second of music (for estimates).
    pub fn bytes_per_sec(self) -> f64 {
        match self {
            HimdMode::Pcm => 176_400.0,
            HimdMode::Atrac3Plus352 => 44_100.0,
            HimdMode::Lp2 => 16_538.0,
            HimdMode::Lp4 => 8_269.0,
        }
    }
    pub fn needs_encoder(self) -> bool {
        self != HimdMode::Pcm
    }
}

/// A track ready for the disc (never made in this build).
#[derive(Clone, Debug)]
pub struct Prepared {
    /// Where its audio would be kept.
    pub data_file: PathBuf,
}

pub enum BatchError {
    #[allow(dead_code)]
    NeedsAdmin,
    Failed(String),
}

pub fn prepare(_: &Path, _: HimdMode, _: &str, _: &str, _: &str, _: &str) -> Result<Prepared, String> {
    Err(NOT_HERE.into())
}

pub fn write_batch(_: &Path, _: &[Prepared], _: &mut dyn FnMut(usize, f32), _: &dyn Fn(usize) -> bool) -> Result<Vec<Result<(), String>>, BatchError> {
    Err(BatchError::Failed(NOT_HERE.into()))
}

pub fn rename_disc(_: &Path, _: &str) -> Result<(), String> {
    Err(NOT_HERE.into())
}

pub fn rename_track(_: &Path, _: usize, _: &str) -> Result<(), String> {
    Err(NOT_HERE.into())
}

pub fn wipe(_: &Path) -> Result<(), BatchError> {
    Err(BatchError::Failed(NOT_HERE.into()))
}

#[cfg(target_os = "windows")]
pub fn wipe_elevated(_: &Path) -> Result<(), String> {
    Err(NOT_HERE.into())
}

#[cfg(target_os = "windows")]
pub fn write_batch_elevated(_: &Path, _: &[Prepared], _: &dyn Fn(usize) -> bool) -> Result<Vec<Result<(), String>>, String> {
    Err(NOT_HERE.into())
}

pub fn helper_main(_: &str, _: &str) -> i32 {
    1
}

/// Where the Hi-MD writer keeps its log and backups.
pub fn safety_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("DiscHarbor").join("himd"))
}

/// (free, total) bytes on the drive.
pub fn disk_space(root: &Path) -> Option<(u64, u64)> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let w: Vec<u16> = root.as_os_str().to_string_lossy().encode_utf16().chain(Some(0)).collect();
        let (mut free, mut total) = (0u64, 0u64);
        // SAFETY: a null-terminated path and two out-values.
        let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
        return (ok != 0).then_some((free, total));
    }
    #[allow(unreachable_code)]
    {
        let _ = root;
        None
    }
}
