//! The DES-based signing a Hi-MD recorder expects for ATRAC and PCM tracks.
//!
//! Ported from the open-source himd-js library by asivery (GPL-2.0-only), which
//! builds on the linux-minidisc project's documentation of the format.
//! Tracks written this way are encrypted and signed the way the recorder
//! requires, so it will accept and play them.

use des::cipher::generic_array::GenericArray;
use des::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use des::{Des, TdesEde3};

/// The root key of the standard key block (EKB 00010012) used on Hi-MD.
pub const EKB_ROOT: [u8; 24] = [
    0xf5, 0x1e, 0xcb, 0x2a, 0x80, 0x8f, 0x15, 0xfd, 0x54, 0x2e, 0xf5, 0x12, 0x3b, 0xcd, 0xbc, 0xa4, 0xf5, 0x1e, 0xcb,
    0x2a, 0x80, 0x8f, 0x15, 0xfd,
];

pub fn main_key() -> [u8; 16] {
    let mut k = [0u8; 16];
    k.copy_from_slice(&EKB_ROOT[..16]);
    k
}

fn des(key: &[u8]) -> Des {
    Des::new_from_slice(&key[..8]).expect("8-byte key")
}

pub fn des_encrypt(key: &[u8], block: &[u8]) -> [u8; 8] {
    let mut b = GenericArray::clone_from_slice(&block[..8]);
    des(key).encrypt_block(&mut b);
    b.into()
}

pub fn des_decrypt(key: &[u8], block: &[u8]) -> [u8; 8] {
    let mut b = GenericArray::clone_from_slice(&block[..8]);
    des(key).decrypt_block(&mut b);
    b.into()
}

fn tdes() -> TdesEde3 {
    TdesEde3::new_from_slice(&EKB_ROOT).expect("24-byte key")
}

/// DES in CBC mode, no padding (data must be whole 8-byte blocks).
pub fn cbc_encrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Vec<u8> {
    debug_assert!(data.len() % 8 == 0);
    let c = des(key);
    let mut prev: [u8; 8] = iv[..8].try_into().unwrap();
    let mut out = Vec::with_capacity(data.len());
    for chunk in data.chunks_exact(8) {
        let mut b = GenericArray::from([0u8; 8]);
        for i in 0..8 {
            b[i] = chunk[i] ^ prev[i];
        }
        c.encrypt_block(&mut b);
        prev = b.into();
        out.extend_from_slice(&prev);
    }
    out
}

fn last8(v: &[u8]) -> [u8; 8] {
    v[v.len() - 8..].try_into().unwrap()
}

/// ISO 9797-1 "retail MAC" (DES-CBC with key A, then decrypt B, encrypt A).
pub fn retail_mac(message: &[u8], key: &[u8; 16]) -> [u8; 8] {
    let h = last8(&cbc_encrypt(&key[..8], &[0; 8], message));
    let h = des_decrypt(&key[8..], &h);
    des_encrypt(&key[..8], &h)
}

/// Signature of the integrity value sent back to the recorder.
pub fn icv_mac(header_and_icv: &[u8], session_key: &[u8; 8]) -> [u8; 8] {
    last8(&cbc_encrypt(session_key, &[0; 8], header_and_icv))
}

/// A track's key, wrapped with the root key for storing on the disc.
pub fn encrypt_track_key(track_key: &[u8; 8]) -> [u8; 8] {
    let mut b = GenericArray::clone_from_slice(track_key);
    tdes().encrypt_block(&mut b);
    b.into()
}

/// The two 16-byte keys stored (wrapped) in the disc's MAC list file.
pub fn decrypt_maclist_key(key: &[u8]) -> [u8; 16] {
    let c = tdes();
    let mut out = [0u8; 16];
    for (i, chunk) in key[..16].chunks_exact(8).enumerate() {
        let mut b = GenericArray::clone_from_slice(chunk);
        c.decrypt_block(&mut b);
        out[i * 8..i * 8 + 8].copy_from_slice(&b);
    }
    out
}

/// The per-track signature, over the second half of its track list entry.
pub fn track_mac(track_key: &[u8; 8], entry_tail: &[u8]) -> [u8; 8] {
    let mac_key = des_encrypt(track_key, &[0; 8]);
    last8(&cbc_encrypt(&mac_key, &[0; 8], entry_tail))
}

/// Encrypt one block of audio for the disc.
pub fn encrypt_block(track_key: &[u8; 8], fragment_key: &[u8; 8], block_key: &[u8; 8], iv: &[u8; 8], audio: &[u8]) -> Vec<u8> {
    let mut k = [0u8; 8];
    for i in 0..8 {
        k[i] = track_key[i] ^ fragment_key[i];
    }
    let main = des_encrypt(&k, block_key);
    cbc_encrypt(&main, iv, audio)
}

/// A track's key, unwrapped from its track list entry.
pub fn decrypt_track_key(wrapped: &[u8]) -> [u8; 8] {
    let mut b = GenericArray::clone_from_slice(&wrapped[..8]);
    tdes().decrypt_block(&mut b);
    b.into()
}

/// Decrypt one block's audio (the reverse of `encrypt_block`). `audio` is a
/// whole number of 8-byte pieces.
pub fn decrypt_block(track_key: &[u8; 8], fragment_key: &[u8; 8], block_key: &[u8; 8], iv: &[u8; 8], audio: &[u8]) -> Vec<u8> {
    let mut k = [0u8; 8];
    for i in 0..8 {
        k[i] = track_key[i] ^ fragment_key[i];
    }
    let main = des_encrypt(&k, block_key);
    let mut prev = *iv;
    let mut out = Vec::with_capacity(audio.len());
    for c in audio.chunks_exact(8) {
        let p = des_decrypt(&main, c);
        out.extend(p.iter().zip(&prev).map(|(a, b)| a ^ b));
        prev.copy_from_slice(c);
    }
    out
}

pub fn random8() -> [u8; 8] {
    let mut b = [0u8; 8];
    getrandom::getrandom(&mut b).expect("random numbers");
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn des_known_answer() {
        // The classic worked example of DES.
        let key = [0x13, 0x34, 0x57, 0x79, 0x9B, 0xBC, 0xDF, 0xF1];
        let pt = [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF];
        assert_eq!(des_encrypt(&key, &pt), [0x85, 0xE8, 0x13, 0x54, 0x0F, 0x0A, 0xB4, 0x05]);
        assert_eq!(des_decrypt(&key, &des_encrypt(&key, &pt)), pt);
    }

    #[test]
    fn retail_mac_known_answer() {
        // ANSI X9.19 example: "Now is the time for all " with keys 0123..EF / FEDC..10.
        let key = [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, 0xFE, 0xDC, 0xBA, 0x98, 0x76, 0x54, 0x32, 0x10];
        let mac = retail_mac(b"Now is the time for all ", &key);
        assert_eq!(mac, [0xA1, 0xC7, 0x2E, 0x74, 0xEA, 0x3F, 0xA9, 0xB6]);
    }

    #[test]
    fn cbc_chains_blocks() {
        let key = [1u8; 8];
        let data = [7u8; 24];
        let c = cbc_encrypt(&key, &[0; 8], &data);
        assert_eq!(c.len(), 24);
        assert_eq!(&c[..8], &des_encrypt(&key, &data[..8]));
        let mut x = [0u8; 8];
        for i in 0..8 {
            x[i] = c[i] ^ data[8 + i];
        }
        assert_eq!(&c[8..16], &des_encrypt(&key, &x));
    }

    #[test]
    fn wrapped_keys_round_trip() {
        let k = [9u8, 8, 7, 6, 5, 4, 3, 2];
        let w = encrypt_track_key(&k);
        let mut both = [0u8; 16];
        both[..8].copy_from_slice(&w);
        both[8..].copy_from_slice(&w);
        let back = decrypt_maclist_key(&both);
        assert_eq!(&back[..8], &k);
    }
}
