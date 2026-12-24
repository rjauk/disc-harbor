//! MP3 files for Hi-MD discs: Hi-MD recorders play MP3 themselves, so an MP3
//! goes onto the disc exactly as it is (its frames, without the tags).
//!
//! How the frames are packed into the disc's blocks, the per-track key and
//! the codec bytes follow himd-js's uploadMP3Track (asivery, GPL-2.0-only).

/// One MP3 frame in the file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub start: usize,
    pub len: usize,
    /// Header fields as stored: version (3 = MPEG-1), layer (1 = Layer III),
    /// bitrate index, sample-rate index, channel mode, emphasis.
    pub version: u8,
    pub layer: u8,
    pub bitrate: u8,
    pub rate: u8,
    pub channels: u8,
    pub emphasis: u8,
}

/// kbit/s for MPEG-1 Layer III by bitrate index.
const KBPS: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
/// Hz by sample-rate index (MPEG-1).
pub const RATES: [u32; 3] = [44100, 48000, 32000];
/// Samples in one MPEG-1 Layer III frame.
pub const SAMPLES_PER_FRAME: u32 = 1152;

/// Read the frame header at `at`, if there's a valid MPEG-1 Layer III one.
fn header(data: &[u8], at: usize) -> Option<Frame> {
    let h = data.get(at..at + 4)?;
    if h[0] != 0xFF || h[1] & 0xE0 != 0xE0 {
        return None;
    }
    let version = (h[1] >> 3) & 3;
    let layer = (h[1] >> 1) & 3;
    let bitrate = h[2] >> 4;
    let rate = (h[2] >> 2) & 3;
    let padding = ((h[2] >> 1) & 1) as usize;
    if version != 3 || layer != 1 || bitrate == 0 || bitrate == 15 || rate == 3 {
        return None;
    }
    let len = (144 * KBPS[bitrate as usize] * 1000 / RATES[rate as usize]) as usize + padding;
    Some(Frame { start: at, len, version, layer, bitrate, rate, channels: h[3] >> 6, emphasis: h[3] & 3 })
}

/// Is this frame the encoder's information frame ("Xing", "Info", "VBRI"),
/// which holds no music?
fn is_info_frame(data: &[u8], f: &Frame) -> bool {
    let side = if f.channels == 3 { 17 } else { 32 };
    let at = |o: usize, tag: &[u8]| data.get(f.start + 4 + o..f.start + 4 + o + 4) == Some(tag);
    at(side, b"Xing") || at(side, b"Info") || at(32, b"VBRI")
}

/// The music frames of an MP3 file, in order: tags at either end, the
/// encoder's information frame and a cut-off last frame are left out.
pub fn frames(data: &[u8]) -> Result<Vec<Frame>, String> {
    let mut pos = 0;
    // ID3v2 tag(s) at the start.
    while data.len() >= pos + 10 && &data[pos..pos + 3] == b"ID3" {
        let size = data[pos + 6..pos + 10].iter().fold(0usize, |a, &b| (a << 7) | (b & 0x7f) as usize);
        let footer = if data[pos + 5] & 0x10 != 0 { 10 } else { 0 };
        pos += 10 + size + footer;
    }
    // The first frame: one whose next frame is also where it should be (so
    // stray bytes that look like a header aren't taken for one).
    let limit = (pos + 256 * 1024).min(data.len());
    let first = (pos..limit)
        .find_map(|at| {
            let f = header(data, at)?;
            let next = at + f.len;
            (next == data.len() || header(data, next).is_some()).then_some(f)
        })
        .ok_or("This isn't a standard MP3 (MPEG-1 Layer 3) file, so it can't go onto the disc as it is")?;
    let mut out = Vec::new();
    let mut at = first.start;
    while let Some(f) = header(data, at) {
        if f.start + f.len > data.len() {
            break;
        }
        if !(out.is_empty() && is_info_frame(data, &f)) {
            out.push(f);
        }
        at += f.len;
    }
    if out.is_empty() {
        return Err("This MP3 file has no music in it".into());
    }
    Ok(out)
}

/// The three codec bytes the track list keeps for an MP3 track: a flags
/// byte saying which header fields change between frames, then the version,
/// layer, bitrate, sample rate, channel mode and emphasis (the highest
/// bitrate when it varies).
pub fn codec_bytes(frames: &[Frame]) -> [u8; 3] {
    const VAR_VERSION: u8 = 0x40;
    const VAR_LAYER: u8 = 0x20;
    const VAR_BITRATE: u8 = 0x10;
    const VAR_RATE: u8 = 0x08;
    const VAR_CHANNELS: u8 = 0x04;
    const VAR_EMPHASIS: u8 = 0x02;
    let mut flags = 0x80u8;
    let Some(f0) = frames.first() else { return [flags, 0, 0] };
    let (mut version, mut layer, mut bitrate, mut rate) = (f0.version, f0.layer, f0.bitrate, f0.rate);
    let (channels, emphasis) = (f0.channels, f0.emphasis);
    for f in &frames[1..] {
        if f.version != version {
            flags |= VAR_VERSION;
            version = version.min(f.version);
        }
        if f.layer != layer {
            flags |= VAR_LAYER;
            layer = layer.min(f.layer);
        }
        if f.bitrate != bitrate {
            flags |= VAR_BITRATE;
            bitrate = bitrate.max(f.bitrate);
        }
        if f.rate != rate {
            flags |= VAR_RATE;
            // 1 (48 kHz) is the highest, then 0 (44.1), then 2 (32).
            if rate != 1 {
                rate = if f.rate == 1 { 1 } else { rate.min(f.rate) };
            }
        }
        if f.channels != channels {
            flags |= VAR_CHANNELS;
        }
        if f.emphasis != emphasis {
            flags |= VAR_EMPHASIS;
        }
    }
    [flags, (version << 6) | (layer << 4) | bitrate, (rate << 6) | (channels << 4) | (emphasis << 2)]
}

/// The 4-byte key an MP3 track's audio is scrambled with: from the track's
/// slot in the track list and the disc's id.
pub fn track_key(slot: u16, disc_id: &[u8; 16]) -> [u8; 4] {
    let id = u32::from_be_bytes([disc_id[12], disc_id[13], disc_id[14], disc_id[15]]);
    ((slot as u32).wrapping_mul(0x6953_b2ed).wrapping_add(0x6b_aab1) ^ id).to_be_bytes()
}

/// Group the frames into the disc's blocks: as many whole frames as fit in
/// one block's audio area (`room` bytes). Gives each block's frames.
pub fn blocks(frames: &[Frame], room: usize) -> Vec<&[Frame]> {
    let mut out = Vec::new();
    let mut from = 0;
    let mut size = 0;
    for (i, f) in frames.iter().enumerate() {
        if size + f.len >= room - 1 && i > from {
            out.push(&frames[from..i]);
            from = i;
            size = 0;
        }
        size += f.len;
    }
    if from < frames.len() {
        out.push(&frames[from..]);
    }
    out
}

/// Scramble (or unscramble) a block's audio: every whole 8 bytes, XORed with the key.
pub fn scramble(audio: &mut [u8], len: usize, key: &[u8; 4]) {
    for (i, b) in audio[..len & !7].iter_mut().enumerate() {
        *b ^= key[i & 3];
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A made-up MP3: an ID3 tag, an info frame, `n` frames at 128 kbps
    /// (frame `i` padded when `i` is odd), and a tag at the end.
    pub fn sample_mp3(n: usize) -> Vec<u8> {
        let mut d = b"ID3\x03\x00\x00\x00\x00\x00\x05hello".to_vec();
        let frame = |pad: bool, fill: u8| {
            let mut f = vec![0xFF, 0xFB, 0x90 | if pad { 2 } else { 0 }, 0x44];
            f.resize(417 + pad as usize, fill);
            f
        };
        let mut info = frame(false, 0);
        info[4 + 32..4 + 36].copy_from_slice(b"Xing");
        d.extend(info);
        for i in 0..n {
            d.extend(frame(i % 2 == 1, i as u8 + 1));
        }
        d.extend_from_slice(b"TAG");
        d.resize(d.len() + 125, b' ');
        d
    }

    /// Reads real MP3 files (read only) named in DH_MP3S, separated by "|".
    /// Run: DH_MP3S="a.mp3|b.mp3" cargo test -p disc-harbor-himd real_mp3s -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_mp3s() {
        for p in std::env::var("DH_MP3S").unwrap_or_default().split('|').filter(|p| !p.is_empty()) {
            let d = std::fs::read(p).unwrap();
            match frames(&d) {
                Ok(f) => {
                    let used: usize = f.iter().map(|f| f.len).sum();
                    let secs = f.len() as f64 * 1152.0 / RATES[f[0].rate as usize] as f64;
                    println!("{p}: {} frames, {:.1} s, codec {:02X?}, {} of {} bytes are music, {} blocks", f.len(), secs, codec_bytes(&f), used, d.len(), blocks(&f, 0x3fc0).len());
                }
                Err(e) => println!("{p}: {e}"),
            }
        }
    }

    #[test]
    fn finds_the_music_frames() {
        let d = sample_mp3(5);
        let f = frames(&d).unwrap();
        assert_eq!(f.len(), 5);
        assert_eq!(f[0].start, 15 + 417);
        assert_eq!(f.iter().map(|f| f.len).collect::<Vec<_>>(), vec![417, 418, 417, 418, 417]);
        assert!(f.iter().all(|f| f.bitrate == 9 && f.rate == 0 && f.channels == 1));
        // Constant 128 kbps, 44.1 kHz, joint stereo.
        assert_eq!(codec_bytes(&f), [0x80, (3 << 6) | (1 << 4) | 9, 1 << 4]);
        assert!(frames(b"not an mp3 at all, just some words").is_err());
    }

    #[test]
    fn variable_bitrate_is_marked() {
        let mut f = frames(&sample_mp3(3)).unwrap();
        f[1].bitrate = 11;
        let c = codec_bytes(&f);
        assert_eq!(c[0], 0x80 | 0x10);
        assert_eq!(c[1] & 0x0f, 11);
    }

    #[test]
    fn packs_whole_frames_into_blocks() {
        let f = frames(&sample_mp3(100)).unwrap();
        let b = blocks(&f, 0x3fc0);
        assert_eq!(b.iter().map(|b| b.len()).sum::<usize>(), 100);
        for blk in &b {
            assert!(blk.iter().map(|f| f.len).sum::<usize>() < 0x3fc0 - 1);
        }
        assert_eq!(b[0].len(), 39);
    }

    #[test]
    fn key_and_scrambling() {
        let mut id = [0u8; 16];
        id[12..].copy_from_slice(&[0x12, 0x34, 0x56, 0x78]);
        let k = track_key(3, &id);
        let want = (3u32.wrapping_mul(0x6953b2ed).wrapping_add(0x6baab1) ^ 0x1234_5678).to_be_bytes();
        assert_eq!(k, want);
        let mut a: Vec<u8> = (0..20).collect();
        scramble(&mut a, 20, &k);
        assert_eq!(a[16..], [16, 17, 18, 19]); // the last 4 (not a whole 8) stay
        scramble(&mut a, 20, &k);
        assert_eq!(a, (0..20).collect::<Vec<u8>>());
    }
}
