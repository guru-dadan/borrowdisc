//! CD images in the CHD format of MAME's `chdman`.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use borrowdisc_core::disc::{self, Disc, SECTOR_SIZE, SectorSource, Track};
use chd::Chd;
use chd::metadata::Metadata;

/// A frame in a CD CHD: the raw sector, then 96 bytes of subchannel.
const FRAME_SIZE: usize = 2448;
/// Each track starts on a multiple of this many frames.
const TRACK_PADDING: u32 = 4;

/// Sectors of the disc that are stored in the file.
struct Extent {
    lba: u32,
    sectors: u32,
    frame: u32,
    audio: bool,
    /// Only the 2048 bytes of data are stored.
    cooked: bool,
}

/// What the metadata says about one track.
#[derive(Debug, Default)]
struct TrackInfo {
    number: u8,
    audio: bool,
    cooked: bool,
    frames: u32,
    pregap: u32,
    /// The pregap is part of `frames`.
    pregap_stored: bool,
    postgap: u32,
}

/// Reads text such as `TRACK:1 TYPE:MODE2_RAW SUBTYPE:NONE FRAMES:300`.
fn parse_track(text: &str) -> Result<TrackInfo, String> {
    let mut track = TrackInfo::default();
    let number = |value: &str| {
        value
            .parse::<u32>()
            .map_err(|_| format!("Bad number in track data: {value}"))
    };
    for field in text.trim_end_matches('\0').split_whitespace() {
        let Some((name, value)) = field.split_once(':') else {
            continue;
        };
        match name {
            "TRACK" => track.number = number(value)?.min(99) as u8,
            "FRAMES" => track.frames = number(value)?,
            "PREGAP" => track.pregap = number(value)?,
            "POSTGAP" => track.postgap = number(value)?,
            "PGTYPE" => track.pregap_stored = value.starts_with('V'),
            "TYPE" => match value {
                "AUDIO" => track.audio = true,
                "MODE1_RAW" | "MODE2_RAW" => {}
                "MODE1" | "MODE2_FORM1" => track.cooked = true,
                other => return Err(format!("Track type {other} is not supported")),
            },
            _ => {}
        }
    }
    if track.number == 0 || track.frames == 0 {
        return Err("Incomplete track data".to_owned());
    }
    Ok(track)
}

/// Places the tracks on the disc. Returns them with where their sectors are in
/// the file, and the length of the disc.
fn layout(infos: &[TrackInfo]) -> (Vec<Track>, Vec<Extent>, u32) {
    let (mut tracks, mut extents) = (Vec::new(), Vec::new());
    let (mut lba, mut frame) = (0, 0);
    for info in infos {
        let (mut first, mut sectors) = (frame, info.frames);
        let mut start = lba;
        let stored = if info.pregap_stored { info.pregap } else { 0 };
        if tracks.is_empty() {
            // LBA 0 is where the first track's data starts.
            first += stored.min(sectors);
            sectors -= stored.min(sectors);
        } else {
            start += info.pregap;
            if !info.pregap_stored {
                lba += info.pregap;
            }
        }
        tracks.push(Track {
            number: info.number,
            audio: info.audio,
            start,
        });
        extents.push(Extent {
            lba,
            sectors,
            frame: first,
            audio: info.audio,
            cooked: info.cooked,
        });
        lba += sectors + info.postgap;
        frame += info.frames.next_multiple_of(TRACK_PADDING);
    }
    (tracks, extents, lba)
}

struct Image {
    chd: Chd<BufReader<File>>,
    extents: Vec<Extent>,
    frames_per_hunk: u32,
    /// The hunk held in `hunk`, decompressed.
    held: Option<u32>,
    hunk: Vec<u8>,
    compressed: Vec<u8>,
}

impl Image {
    fn frame(&mut self, frame: u32) -> Option<&[u8]> {
        let number = frame / self.frames_per_hunk;
        if self.held != Some(number) {
            self.held = None;
            let mut hunk = self.chd.hunk(number).ok()?;
            hunk.read_hunk_in(&mut self.compressed, &mut self.hunk)
                .ok()?;
            self.held = Some(number);
        }
        let at = (frame % self.frames_per_hunk) as usize * FRAME_SIZE;
        self.hunk.get(at..at + SECTOR_SIZE)
    }
}

impl SectorSource for Image {
    fn read(&mut self, lba: u32, sector: &mut [u8; SECTOR_SIZE]) -> bool {
        sector.fill(0);
        let extent = self
            .extents
            .iter()
            .find(|e| (e.lba..e.lba + e.sectors).contains(&lba));
        // A gap that is not stored in the file is silent.
        let Some(extent) = extent else {
            return true;
        };
        let (audio, cooked) = (extent.audio, extent.cooked);
        let Some(bytes) = self.frame(extent.frame + lba - extent.lba) else {
            return false;
        };
        if cooked {
            let mut data = [0; 2048];
            data.copy_from_slice(&bytes[..2048]);
            disc::raw_from_data(lba, &data, sector);
        } else {
            sector.copy_from_slice(bytes);
            // CHD keeps audio samples big-endian.
            if audio {
                let (pairs, _) = sector.as_chunks_mut::<2>();
                pairs.iter_mut().for_each(|pair| pair.swap(0, 1));
            }
        }
        true
    }
}

pub fn open(path: &Path) -> Result<Disc, String> {
    let fail = |what: &dyn std::fmt::Display| format!("{}: {what}", path.display());
    let file = File::open(path).map_err(|error| fail(&error))?;
    let mut chd = Chd::open(BufReader::new(file), None).map_err(|error| fail(&error))?;
    let hunk_size = chd.header().hunk_size() as usize;
    if hunk_size == 0 || !hunk_size.is_multiple_of(FRAME_SIZE) {
        return Err(fail(&"not a CD image"));
    }
    let entries: Vec<Metadata> = chd
        .metadata_refs()
        .try_into()
        .map_err(|error: chd::Error| fail(&error))?;
    let mut infos = entries
        .iter()
        .filter(|entry| [*b"CHT2", *b"CHTR"].contains(&entry.metatag.to_be_bytes()))
        .map(|entry| parse_track(&String::from_utf8_lossy(&entry.value)))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| fail(&error))?;
    infos.sort_by_key(|info| info.number);
    let (tracks, extents, length) = layout(&infos);
    let image = Image {
        hunk: chd.get_hunksized_buffer(),
        chd,
        extents,
        frames_per_hunk: (hunk_size / FRAME_SIZE) as u32,
        held: None,
        compressed: Vec::new(),
    };
    Disc::new(tracks, length, Box::new(image)).ok_or_else(|| fail(&"no tracks"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// An uncompressed version 5 CHD with a data and an audio track, built by
    /// hand: header, hunk map, metadata, then the hunks.
    fn small_chd() -> Vec<u8> {
        const HUNK: usize = 4 * FRAME_SIZE;
        let tracks = [
            "TRACK:1 TYPE:MODE2_RAW SUBTYPE:NONE FRAMES:3 PREGAP:0 PGTYPE:MODE1",
            "TRACK:2 TYPE:AUDIO SUBTYPE:NONE FRAMES:2 PREGAP:2 PGTYPE:MODE1",
        ];
        let map_at = 124;
        let meta_at = map_at + 2 * 4;
        let mut meta = Vec::new();
        for (index, text) in tracks.iter().enumerate() {
            let next = if index + 1 < tracks.len() {
                meta_at + meta.len() + 16 + text.len() + 1
            } else {
                0
            };
            meta.extend(b"CHT2");
            meta.extend((0x0100_0000 | (text.len() as u32 + 1)).to_be_bytes());
            meta.extend((next as u64).to_be_bytes());
            meta.extend(text.as_bytes());
            meta.push(0);
        }

        let mut file = b"MComprHD".to_vec();
        file.extend(124u32.to_be_bytes());
        file.extend(5u32.to_be_bytes());
        file.extend([0; 16]); // no compressors
        file.extend((2 * HUNK as u64).to_be_bytes());
        file.extend((map_at as u64).to_be_bytes());
        file.extend((meta_at as u64).to_be_bytes());
        file.extend((HUNK as u32).to_be_bytes());
        file.extend((FRAME_SIZE as u32).to_be_bytes());
        file.extend([0; 60]); // checksums
        // The map counts in hunks from the start of the file.
        file.extend(1u32.to_be_bytes());
        file.extend(2u32.to_be_bytes());
        file.extend(meta);
        file.resize(HUNK, 0);

        // Three data frames, one of padding, then two audio frames.
        for frame in 0..8u8 {
            let mut bytes = vec![0; FRAME_SIZE];
            bytes[..2].copy_from_slice(&[frame, 0xAA]);
            file.extend(bytes);
        }
        file
    }

    #[test]
    fn a_chd_reads_its_tracks() {
        let path = std::env::temp_dir().join(format!("borrowdisc-{}.chd", std::process::id()));
        fs::write(&path, small_chd()).unwrap();
        let mut disc = open(&path).unwrap();
        let starts: Vec<_> = disc.tracks().iter().map(|t| (t.audio, t.start)).collect();
        // The pregap of the audio track is not in the file.
        assert_eq!(starts, [(false, 0), (true, 5)]);
        assert_eq!(disc.length(), 7);

        let mut sector = [0; SECTOR_SIZE];
        let mut first_bytes = |lba| {
            assert!(disc.read(lba, &mut sector), "sector {lba}");
            [sector[0], sector[1]]
        };
        assert_eq!(first_bytes(2), [2, 0xAA]);
        assert_eq!(first_bytes(3), [0, 0]);
        // Audio is swapped back, and starts after the padding frame.
        assert_eq!(first_bytes(5), [0xAA, 4]);
        drop(disc);
        fs::remove_file(path).unwrap();
    }
}
