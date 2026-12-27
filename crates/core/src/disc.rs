//! Disc images: tracks, CUE sheets and raw sectors.
//!
//! The core never opens files. A frontend provides the sectors through
//! [`SectorSource`].
//!
//! Source: <https://psx-spx.consoledev.net/cdromformat/>

/// Bytes in a raw sector.
pub const SECTOR_SIZE: usize = 2352;
/// Sectors per second at single speed.
pub const SECTORS_PER_SECOND: u32 = 75;
/// LBA 0 is at 00:02:00.
pub const PREGAP: u32 = 2 * SECTORS_PER_SECOND;

pub trait SectorSource {
    /// Reads the raw sector at `lba`. Returns false past the end of the disc.
    fn read(&mut self, lba: u32, sector: &mut [u8; SECTOR_SIZE]) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Track {
    pub number: u8,
    pub audio: bool,
    /// Where index 1 starts.
    pub start: u32,
}

pub struct Disc {
    tracks: Vec<Track>,
    length: u32,
    source: Box<dyn SectorSource>,
}

impl Disc {
    /// `tracks` must be in disc order and not empty.
    pub fn new(tracks: Vec<Track>, length: u32, source: Box<dyn SectorSource>) -> Option<Self> {
        (!tracks.is_empty() && length > 0).then_some(Self {
            tracks,
            length,
            source,
        })
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// Sectors before the lead-out.
    pub fn length(&self) -> u32 {
        self.length
    }

    pub fn read(&mut self, lba: u32, sector: &mut [u8; SECTOR_SIZE]) -> bool {
        lba < self.length && self.source.read(lba, sector)
    }

    /// The track that `lba` is in.
    pub fn track_at(&self, lba: u32) -> Track {
        let after = self.tracks.partition_point(|track| track.start <= lba);
        self.tracks[after.saturating_sub(1)]
    }

    /// The region named by the license text in sector 4, or `None` if the disc
    /// has no license.
    ///
    /// UNVERIFIED: the drive really reads this from the wobble groove, which an
    /// image does not store.
    pub fn license_region(&mut self) -> Option<&'static [u8; 4]> {
        let mut sector = [0; SECTOR_SIZE];
        if !self.read(4, &mut sector) {
            return None;
        }
        let has = |word: &[u8]| sector.windows(word.len()).any(|window| window == word);
        if !has(b"Sony") {
            None
        } else if has(b"Amer") {
            Some(b"SCEA")
        } else if has(b"Euro") {
            Some(b"SCEE")
        } else {
            Some(b"SCEI")
        }
    }
}

pub fn to_bcd(value: u8) -> u8 {
    (value / 10) << 4 | (value % 10)
}

pub fn from_bcd(value: u8) -> Option<u8> {
    let (tens, ones) = (value >> 4, value & 0xF);
    (tens < 10 && ones < 10).then_some(tens * 10 + ones)
}

/// Splits a sector count into BCD minutes, seconds and frames.
pub fn msf(sectors: u32) -> [u8; 3] {
    let part = |value: u32| to_bcd((value % 100) as u8);
    [
        part(sectors / (60 * SECTORS_PER_SECOND)),
        part(sectors / SECTORS_PER_SECOND % 60),
        part(sectors % SECTORS_PER_SECOND),
    ]
}

/// Builds a raw Mode 2 Form 1 sector around 2048 bytes of data, for images
/// that store only the data. The error correction bytes stay zero.
pub fn raw_from_data(lba: u32, data: &[u8; 2048], sector: &mut [u8; SECTOR_SIZE]) {
    sector.fill(0);
    sector[1..11].fill(0xFF);
    sector[12..15].copy_from_slice(&msf(lba + PREGAP));
    sector[15] = 2;
    // Subheader, stored twice: a data sector.
    sector[18] = 0x08;
    sector[22] = 0x08;
    sector[24..24 + 2048].copy_from_slice(data);
}

#[derive(Debug, PartialEq, Eq)]
pub struct CueTrack {
    pub number: u8,
    pub audio: bool,
    /// Bytes per sector in the file: 2352 or 2048.
    pub sector_size: u32,
    /// Silence that is on the disc but not in the file.
    pub pregap: u32,
    /// Position of index 0 (if any) and index 1, in sectors from the file start.
    pub index0: Option<u32>,
    pub index1: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct CueFile {
    pub name: String,
    pub tracks: Vec<CueTrack>,
}

fn parse_time(text: &str) -> Option<u32> {
    let mut parts = text.split(':').map(|part| part.parse::<u32>().ok());
    let (minutes, seconds, frames) = (parts.next()??, parts.next()??, parts.next()??);
    (seconds < 60 && frames < SECTORS_PER_SECOND && minutes < 100)
        .then_some((minutes * 60 + seconds) * SECTORS_PER_SECOND + frames)
}

/// Parses the parts of a CUE sheet that affect what the drive reads.
pub fn parse_cue(text: &str) -> Result<Vec<CueFile>, String> {
    let mut files: Vec<CueFile> = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim_start_matches('\u{FEFF}').trim();
        let error = |what: &str| format!("CUE line {}: {what}", number + 1);
        let (command, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        match command.to_ascii_uppercase().as_str() {
            "FILE" => {
                let (name, kind) = rest
                    .rsplit_once(char::is_whitespace)
                    .ok_or_else(|| error("FILE needs a name and a type"))?;
                if !kind.eq_ignore_ascii_case("BINARY") {
                    return Err(error("only BINARY files are supported"));
                }
                files.push(CueFile {
                    name: name.trim().trim_matches('"').to_owned(),
                    tracks: Vec::new(),
                });
            }
            "TRACK" => {
                let file = files.last_mut().ok_or_else(|| error("TRACK before FILE"))?;
                let (track, mode) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| error("TRACK needs a number and a mode"))?;
                let (audio, sector_size) = match mode.trim().to_ascii_uppercase().as_str() {
                    "AUDIO" => (true, 2352),
                    "MODE1/2352" | "MODE2/2352" => (false, 2352),
                    "MODE1/2048" | "MODE2/2048" => (false, 2048),
                    _ => return Err(error("unsupported track mode")),
                };
                file.tracks.push(CueTrack {
                    number: track.parse().map_err(|_| error("bad track number"))?,
                    audio,
                    sector_size,
                    pregap: 0,
                    index0: None,
                    index1: 0,
                });
            }
            "INDEX" | "PREGAP" => {
                let track = files
                    .last_mut()
                    .and_then(|file| file.tracks.last_mut())
                    .ok_or_else(|| error("no TRACK yet"))?;
                let time = rest.split_whitespace().next_back().and_then(parse_time);
                let time = time.ok_or_else(|| error("bad time"))?;
                if command.eq_ignore_ascii_case("PREGAP") {
                    track.pregap = time;
                } else {
                    match rest.split_whitespace().next().map(str::parse::<u8>) {
                        Some(Ok(0)) => track.index0 = Some(time),
                        Some(Ok(1)) => track.index1 = time,
                        Some(Ok(_)) => {}
                        _ => return Err(error("bad index number")),
                    }
                }
            }
            // Titles, comments and the like do not change the data.
            _ => {}
        }
    }
    if files.iter().all(|file| file.tracks.is_empty()) {
        return Err("The CUE sheet has no tracks".to_owned());
    }
    Ok(files)
}

/// A run of sectors stored in one file.
#[derive(Debug, PartialEq, Eq)]
pub struct Extent {
    pub lba: u32,
    pub sectors: u32,
    pub file: usize,
    pub file_sector: u32,
    pub sector_size: u32,
}

/// Places the files of a CUE sheet on the disc. `sizes` are the file lengths in
/// bytes. Returns the tracks, the file extents and the disc length. Sectors in
/// no extent are silent pregaps.
pub fn layout(files: &[CueFile], sizes: &[u64]) -> (Vec<Track>, Vec<Extent>, u32) {
    let mut tracks = Vec::new();
    let mut extents = Vec::new();
    let mut lba = 0;
    for (index, (file, &size)) in files.iter().zip(sizes).enumerate() {
        let Some(first) = file.tracks.first() else {
            continue;
        };
        // All tracks of one file share a sector size.
        let sector_size = first.sector_size;
        let sectors = u32::try_from(size / u64::from(sector_size)).unwrap_or(u32::MAX / 2);
        let mut copied = 0;
        for track in &file.tracks {
            if track.pregap > 0 {
                let until = track.index0.unwrap_or(track.index1).min(sectors);
                extents.push(Extent {
                    lba,
                    sectors: until.saturating_sub(copied),
                    file: index,
                    file_sector: copied,
                    sector_size,
                });
                lba += until.saturating_sub(copied) + track.pregap;
                copied = copied.max(until);
            }
            tracks.push(Track {
                number: track.number,
                audio: track.audio,
                start: lba + track.index1.saturating_sub(copied),
            });
        }
        extents.push(Extent {
            lba,
            sectors: sectors.saturating_sub(copied),
            file: index,
            file_sector: copied,
            sector_size,
        });
        lba += sectors.saturating_sub(copied);
    }
    extents.retain(|extent| extent.sectors > 0);
    (tracks, extents, lba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_multi_track_sheet_is_laid_out_in_order() {
        let cue = "FILE \"Game (Track 1).bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n\
                   FILE \"t2.bin\" BINARY\n  TRACK 02 AUDIO\n    INDEX 00 00:00:00\n    INDEX 01 00:02:00\n";
        let files = parse_cue(cue).unwrap();
        assert_eq!(files[0].name, "Game (Track 1).bin");
        let (tracks, extents, length) = layout(&files, &[2352 * 1000, 2352 * 500]);
        assert_eq!(tracks[1].start, 1150);
        assert_eq!(extents[1].lba, 1000);
        assert_eq!(length, 1500);
    }

    #[test]
    fn a_pregap_takes_no_room_in_the_file() {
        let cue = "FILE a.bin BINARY\n TRACK 01 MODE2/2352\n  INDEX 01 00:00:00\n\
                   TRACK 02 AUDIO\n  PREGAP 00:02:00\n  INDEX 01 00:04:00\n";
        let files = parse_cue(cue).unwrap();
        let (tracks, extents, length) = layout(&files, &[2352 * 400]);
        assert_eq!(tracks[1].start, 450);
        assert_eq!((extents[1].lba, extents[1].file_sector), (450, 300));
        assert_eq!(length, 550);
    }

    #[test]
    fn times_and_bcd() {
        assert_eq!(msf(PREGAP + 16), [0x00, 0x02, 0x16]);
        assert_eq!(from_bcd(0x59), Some(59));
        assert_eq!(from_bcd(0x5A), None);
        assert!(parse_cue("FILE a.wav WAVE").is_err());
    }
}
