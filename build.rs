//! Gives the Windows program file its MiniDisc icon (what Explorer, the
//! Start menu and a pinned taskbar button show). The icon is drawn by
//! src/icon.rs and stored as a Windows resource inside a small object file
//! that is linked into the program, so no resource compiler is needed.

#[path = "src/icon.rs"]
#[allow(dead_code)]
mod icon;

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-changed=build.rs");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    // The object written here is for the GNU linker on 64-bit Intel/AMD.
    if os != "windows" || env != "gnu" || arch != "x86_64" {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("disc-harbor-icon.o");
    std::fs::write(&out, resource_object()).expect("write the icon resource");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const LANG_EN_US: u32 = 0x0409;

/// A COFF object with one ".rsrc" section: the icon images (RT_ICON 1..n)
/// and the group that lists them (RT_GROUP_ICON 1).
fn resource_object() -> Vec<u8> {
    let sizes = [16u32, 24, 32, 48, 64, 128, 256];
    let images: Vec<Vec<u8>> = sizes.iter().map(|s| icon::bmp_entry(*s)).collect();
    let mut group = Vec::new();
    group.extend(0u16.to_le_bytes());
    group.extend(1u16.to_le_bytes());
    group.extend((sizes.len() as u16).to_le_bytes());
    for (i, (s, img)) in sizes.iter().zip(&images).enumerate() {
        group.extend(icon::dir_entry(*s, img.len() as u32));
        group.extend((i as u16 + 1).to_le_bytes());
    }
    // (type, id, data) for every resource.
    let mut res: Vec<(u32, u32, Vec<u8>)> = images.into_iter().enumerate().map(|(i, d)| (RT_ICON, i as u32 + 1, d)).collect();
    res.push((RT_GROUP_ICON, 1, group));

    // Where everything goes in the section: the directory tree, then one
    // data entry per resource, then the data itself.
    let n = res.len() as u32;
    let types = [RT_ICON, RT_GROUP_ICON];
    let root = 0u32;
    let root_len = 16 + 8 * types.len() as u32;
    let mut type_dir = Vec::new();
    let mut at = root + root_len;
    for t in types {
        type_dir.push(at);
        at += 16 + 8 * res.iter().filter(|r| r.0 == t).count() as u32;
    }
    let lang_dir: Vec<u32> = (0..n).map(|i| at + i * 24).collect();
    at += n * 24;
    let data_entry: Vec<u32> = (0..n).map(|i| at + i * 16).collect();
    at += n * 16;
    let mut blob = Vec::new();
    for r in &res {
        at = (at + 7) & !7;
        blob.push(at);
        at += r.2.len() as u32;
    }
    let size = (at + 7) & !7;

    let mut sec = vec![0u8; size as usize];
    let put32 = |sec: &mut Vec<u8>, off: u32, v: u32| sec[off as usize..off as usize + 4].copy_from_slice(&v.to_le_bytes());
    let dir_head = |sec: &mut Vec<u8>, off: u32, ids: u16| {
        // Characteristics, date, version: 0; no named entries; `ids` id entries.
        sec[off as usize + 14..off as usize + 16].copy_from_slice(&ids.to_le_bytes());
    };
    const SUBDIR: u32 = 0x8000_0000;
    dir_head(&mut sec, root, types.len() as u16);
    for (i, t) in types.iter().enumerate() {
        put32(&mut sec, root + 16 + 8 * i as u32, *t);
        put32(&mut sec, root + 20 + 8 * i as u32, SUBDIR | type_dir[i]);
        let mine: Vec<usize> = (0..res.len()).filter(|j| res[*j].0 == *t).collect();
        dir_head(&mut sec, type_dir[i], mine.len() as u16);
        for (k, j) in mine.iter().enumerate() {
            put32(&mut sec, type_dir[i] + 16 + 8 * k as u32, res[*j].1);
            put32(&mut sec, type_dir[i] + 20 + 8 * k as u32, SUBDIR | lang_dir[*j]);
        }
    }
    let mut relocs = Vec::new();
    for (j, r) in res.iter().enumerate() {
        dir_head(&mut sec, lang_dir[j], 1);
        put32(&mut sec, lang_dir[j] + 16, LANG_EN_US);
        put32(&mut sec, lang_dir[j] + 20, data_entry[j]);
        // The data's address, relative to the section: the linker adds
        // where the section lands in the program.
        put32(&mut sec, data_entry[j], blob[j]);
        put32(&mut sec, data_entry[j] + 4, r.2.len() as u32);
        relocs.push(data_entry[j]);
        sec[blob[j] as usize..blob[j] as usize + r.2.len()].copy_from_slice(&r.2);
    }

    // The COFF file: header, one section header, the section, its
    // relocations, one symbol (the section itself), an empty string table.
    let raw_at = 20 + 40;
    let reloc_at = raw_at + size;
    let sym_at = reloc_at + 10 * relocs.len() as u32;
    let mut o = Vec::new();
    o.extend(0x8664u16.to_le_bytes()); // x86-64
    o.extend(1u16.to_le_bytes());
    o.extend(0u32.to_le_bytes());
    o.extend(sym_at.to_le_bytes());
    o.extend(1u32.to_le_bytes());
    o.extend(0u16.to_le_bytes());
    o.extend(0u16.to_le_bytes());
    o.extend(*b".rsrc\0\0\0");
    o.extend(0u32.to_le_bytes());
    o.extend(0u32.to_le_bytes());
    o.extend(size.to_le_bytes());
    o.extend(raw_at.to_le_bytes());
    o.extend(reloc_at.to_le_bytes());
    o.extend(0u32.to_le_bytes());
    o.extend((relocs.len() as u16).to_le_bytes());
    o.extend(0u16.to_le_bytes());
    // Initialised data, readable, 4-byte aligned.
    o.extend(0x4030_0040u32.to_le_bytes());
    o.extend(&sec);
    for r in relocs {
        o.extend(r.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        o.extend(3u16.to_le_bytes()); // IMAGE_REL_AMD64_ADDR32NB
    }
    o.extend(*b".rsrc\0\0\0");
    o.extend(0u32.to_le_bytes());
    o.extend(1i16.to_le_bytes());
    o.extend(0u16.to_le_bytes());
    o.push(3); // static
    o.push(0);
    o.extend(4u32.to_le_bytes());
    o
}
