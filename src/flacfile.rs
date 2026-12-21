//! Saving ripped audio as FLAC (lossless) with tags and the album cover.

use flacenc::component::BitRepr;
use flacenc::error::Verify;

/// Encode CD audio (interleaved 16-bit stereo at 44.1 kHz) as a FLAC file in
/// memory, with `tags` (e.g. ("TITLE", "...")) and an optional front cover.
pub fn encode(samples: &[i16], tags: &[(String, String)], cover: Option<&[u8]>) -> Result<Vec<u8>, String> {
    encode_at(samples, 44100, tags, cover)
}

/// `encode` for 16-bit stereo at any sample rate (a recording from an input).
pub fn encode_at(samples: &[i16], rate: u32, tags: &[(String, String)], cover: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let config = flacenc::config::Encoder::default()
        .into_verified()
        .map_err(|e| format!("FLAC settings problem: {e:?}"))?;
    use flacenc::source::Fill;
    let wide: Vec<i32> = samples.iter().map(|s| *s as i32).collect();
    // Frame by frame, so the last frame is exactly as long as the audio
    // left (the library's one-call version pads it with silence).
    let fail = |e: &dyn std::fmt::Debug| format!("FLAC encoding failed: {e:?}");
    let mut stream = flacenc::component::Stream::new(rate as usize, 2, 16).map_err(|e| fail(&e))?;
    let (block, wide) = pick_block_size(wide);
    for (n, chunk) in wide.chunks(block * 2).enumerate() {
        let frames = chunk.len() / 2;
        if frames == 0 {
            break;
        }
        let mut fb = flacenc::source::FrameBuf::with_size(2, frames).map_err(|e| fail(&e))?;
        fb.fill_interleaved(chunk).map_err(|e| fail(&e))?;
        let frame = flacenc::encode_fixed_size_frame(&config, &fb, n, stream.stream_info()).map_err(|e| fail(&e))?;
        stream.add_frame(frame);
    }
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|e| format!("FLAC encoding failed: {e:?}"))?;
    add_metadata(sink.as_slice(), tags, cover)
}

/// The smallest frame the FLAC encoder accepts (in samples per channel).
const MIN_FRAME: usize = 64;

/// Choose a block size whose last, shorter frame isn't too small for the
/// encoder: a track whose length left 1-63 samples after the last full
/// 4096-sample block used to fail ("must be greater than or equal to 64").
/// Every frame but the last must be the same size, so the whole track uses
/// the chosen size. Only if no size works (practically never) is the end
/// padded with a few milliseconds of silence.
fn pick_block_size(mut wide: Vec<i32>) -> (usize, Vec<i32>) {
    const SIZES: [usize; 10] = [4096, 4608, 4032, 3584, 4352, 3072, 4800, 2304, 2048, 1152];
    let frames = wide.len() / 2;
    let fits = |b: usize| frames % b == 0 || frames % b >= MIN_FRAME;
    if let Some(&b) = SIZES.iter().find(|&&b| fits(b)) {
        return (b, wide);
    }
    let b = SIZES[0];
    let short = if frames < MIN_FRAME { MIN_FRAME - frames } else { MIN_FRAME - frames % b };
    wide.resize(wide.len() + short * 2, 0);
    (b, wide)
}

/// Insert a VORBIS_COMMENT block (and a PICTURE block) after STREAMINFO.
fn add_metadata(flac: &[u8], tags: &[(String, String)], cover: Option<&[u8]>) -> Result<Vec<u8>, String> {
    if flac.len() < 8 || &flac[..4] != b"fLaC" {
        return Err("The FLAC encoder made something unexpected".into());
    }
    // Walk the existing metadata blocks to find where the audio starts.
    let mut pos = 4;
    let mut blocks: Vec<(u8, &[u8])> = Vec::new();
    loop {
        if pos + 4 > flac.len() {
            return Err("The FLAC encoder made something unexpected".into());
        }
        let head = flac[pos];
        let len = u32::from_be_bytes([0, flac[pos + 1], flac[pos + 2], flac[pos + 3]]) as usize;
        let body = flac.get(pos + 4..pos + 4 + len).ok_or("The FLAC encoder made something unexpected")?;
        blocks.push((head & 0x7f, body));
        pos += 4 + len;
        if head & 0x80 != 0 {
            break;
        }
    }
    let audio = &flac[pos..];

    // Vorbis comments: little-endian lengths.
    let mut vc = Vec::new();
    let vendor = b"Disc Harbor";
    vc.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    vc.extend_from_slice(vendor);
    let tags: Vec<&(String, String)> = tags.iter().filter(|(_, v)| !v.trim().is_empty()).collect();
    vc.extend_from_slice(&(tags.len() as u32).to_le_bytes());
    for (k, v) in tags {
        let entry = format!("{}={}", k.to_uppercase(), v.trim());
        vc.extend_from_slice(&(entry.len() as u32).to_le_bytes());
        vc.extend_from_slice(entry.as_bytes());
    }
    blocks.push((4, &[]));
    let vc_index = blocks.len() - 1;

    // Picture: big-endian fields, type 3 = front cover.
    let mut pic = Vec::new();
    if let Some(img) = cover {
        let mime: &[u8] = if img.starts_with(&[0x89, b'P', b'N', b'G']) { b"image/png" } else { b"image/jpeg" };
        pic.extend_from_slice(&3u32.to_be_bytes());
        pic.extend_from_slice(&(mime.len() as u32).to_be_bytes());
        pic.extend_from_slice(mime);
        pic.extend_from_slice(&0u32.to_be_bytes()); // no description
        for _ in 0..4 {
            pic.extend_from_slice(&0u32.to_be_bytes()); // width, height, depth, colours: unknown
        }
        pic.extend_from_slice(&(img.len() as u32).to_be_bytes());
        pic.extend_from_slice(img);
    }

    let mut out = Vec::with_capacity(flac.len() + vc.len() + pic.len() + 16);
    out.extend_from_slice(b"fLaC");
    let count = blocks.len() + usize::from(cover.is_some());
    let write_block = |out: &mut Vec<u8>, kind: u8, body: &[u8], n: usize| -> Result<(), String> {
        if body.len() >= 1 << 24 {
            return Err("The album cover is too big to put in the file".into());
        }
        let last = if n + 1 == count { 0x80 } else { 0 };
        out.push(kind | last);
        out.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
        out.extend_from_slice(body);
        Ok(())
    };
    for (n, (kind, body)) in blocks.iter().enumerate() {
        let mut info;
        let body: &[u8] = if n == vc_index {
            &vc
        } else if *kind == 0 && body.len() >= 4 {
            // STREAMINFO: the smallest block size doesn't count the
            // (shorter) last block, so it equals the largest.
            info = body.to_vec();
            info[0] = info[2];
            info[1] = info[3];
            &info
        } else {
            body
        };
        write_block(&mut out, *kind, body, n)?;
    }
    if cover.is_some() {
        write_block(&mut out, 6, &pic, count - 1)?;
    }
    out.extend_from_slice(audio);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_flac_that_reads_back_with_tags() {
        // One second of a quiet two-tone signal.
        let samples: Vec<i16> = (0..44100)
            .flat_map(|i| {
                let t = i as f32 / 44100.0;
                [((t * 440.0 * 6.283).sin() * 4000.0) as i16, ((t * 660.0 * 6.283).sin() * 4000.0) as i16]
            })
            .collect();
        let tags = vec![
            ("TITLE".to_string(), "Test Tone".to_string()),
            ("ARTIST".to_string(), "Disc Harbor".to_string()),
            ("ALBUM".to_string(), "Rip Test".to_string()),
            ("TRACKNUMBER".to_string(), "3".to_string()),
        ];
        let fake_cover = [0xFFu8, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4];
        let bytes = encode(&samples, &tags, Some(&fake_cover)).unwrap();
        let path = std::env::temp_dir().join(format!("dh-flac-test-{}.flac", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();

        let meta = crate::audio::read_meta(&path).unwrap();
        assert_eq!(meta.title, "Test Tone");
        assert_eq!(meta.artist, "Disc Harbor");
        assert_eq!(meta.album, "Rip Test");
        let back = crate::audio::decode_to_cd_pcm(&path).unwrap();
        let first_diff = back.iter().zip(&samples).position(|(a, b)| a != b);
        assert_eq!((back.len(), first_diff), (samples.len(), None), "lossless");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn any_track_length_encodes() {
        // Lengths that leave 1-63 samples after the last 4096 block used
        // to fail part way through a rip. CD tracks are whole sectors (588).
        for frames in [4096 * 3 + 10, 4096 * 40 + 63, 588 * 450, 4096 * 2 + 1, 4096 * 5] {
            let samples: Vec<i16> = (0..frames * 2).map(|i| ((i * 37) % 2000) as i16 - 1000).collect();
            let bytes = encode(&samples, &[], None).unwrap_or_else(|e| panic!("{frames} samples: {e}"));
            let path = std::env::temp_dir().join(format!("dh-flac-len-{}-{frames}.flac", std::process::id()));
            std::fs::write(&path, &bytes).unwrap();
            let back = crate::audio::decode_to_cd_pcm(&path).unwrap();
            let _ = std::fs::remove_file(&path);
            assert!(back == samples, "{frames} samples: not lossless (got {} values)", back.len());
        }
        // Even a uselessly short track doesn't fail.
        assert!(encode(&[1, 2, 3, 4], &[], None).is_ok());
    }
}
