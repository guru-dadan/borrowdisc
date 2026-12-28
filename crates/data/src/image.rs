//! Opens disc image files for the core.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use borrowdisc_core::disc::{
    self, CueFile, CueTrack, Disc, Extent, SECTOR_SIZE, SectorSource, Track,
};

struct Files {
    files: Vec<File>,
    extents: Vec<Extent>,
}

impl SectorSource for Files {
    fn read(&mut self, lba: u32, sector: &mut [u8; SECTOR_SIZE]) -> bool {
        sector.fill(0);
        let extent = self
            .extents
            .iter()
            .find(|e| (e.lba..e.lba + e.sectors).contains(&lba));
        // A pregap that is not stored in any file is silent.
        let Some(extent) = extent else {
            return true;
        };
        let at = u64::from(extent.file_sector + lba - extent.lba) * u64::from(extent.sector_size);
        let file = &mut self.files[extent.file];
        if file.seek(SeekFrom::Start(at)).is_err() {
            return false;
        }
        if extent.sector_size == 2048 {
            let mut data = [0; 2048];
            let read = file.read_exact(&mut data).is_ok();
            disc::raw_from_data(lba, &data, sector);
            read
        } else {
            file.read_exact(sector).is_ok()
        }
    }
}

/// Opens a `.cue` sheet, a `.chd` or `.iso` image, or a `.bin` without its
/// sheet.
pub fn open_disc(path: &Path) -> Result<Disc, String> {
    let fail = |what: &Path, error: std::io::Error| format!("{}: {error}", what.display());
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if extension == "chd" {
        return crate::chd_image::open(path);
    }
    let (cue, folder) = match extension.as_str() {
        "cue" => {
            let text = fs::read(path).map_err(|error| fail(path, error))?;
            let cue = disc::parse_cue(&String::from_utf8_lossy(&text))?;
            (cue, path.parent())
        }
        // A lone file is one data track. Audio tracks need a sheet.
        "iso" | "bin" => {
            let sector_size = if extension == "iso" { 2048 } else { 2352 };
            let track = CueTrack {
                number: 1,
                audio: false,
                sector_size,
                pregap: 0,
                index0: None,
                index1: 0,
            };
            let file = CueFile {
                name: path.to_string_lossy().into_owned(),
                tracks: vec![track],
            };
            (vec![file], None)
        }
        _ => return Err("Only .cue, .bin, .iso and .chd discs are supported".to_owned()),
    };

    let mut files = Vec::new();
    let mut sizes = Vec::new();
    for entry in &cue {
        let name = folder.map_or_else(|| entry.name.clone().into(), |f| f.join(&entry.name));
        let file = File::open(&name).map_err(|error| fail(&name, error))?;
        sizes.push(file.metadata().map_err(|error| fail(&name, error))?.len());
        files.push(file);
    }
    let (tracks, extents, length): (Vec<Track>, _, _) = disc::layout(&cue, &sizes);
    Disc::new(tracks, length, Box::new(Files { files, extents }))
        .ok_or_else(|| format!("{} has no sectors", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cue_sheet_reads_from_its_files() {
        let folder = std::env::temp_dir().join(format!("borrowdisc-image-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let mut bytes = vec![1; SECTOR_SIZE];
        bytes.extend(vec![2; SECTOR_SIZE]);
        fs::write(folder.join("a.bin"), bytes).unwrap();
        let cue = "FILE \"a.bin\" BINARY\n TRACK 01 MODE2/2352\n  INDEX 01 00:00:00\n";
        fs::write(folder.join("a.cue"), cue).unwrap();

        let mut disc = open_disc(&folder.join("a.cue")).unwrap();
        let mut sector = [0; SECTOR_SIZE];
        assert!(disc.read(1, &mut sector));
        assert_eq!(sector[100], 2);
        assert!(!disc.read(2, &mut sector));
        drop(disc);

        let mut lone = open_disc(&folder.join("a.bin")).unwrap();
        assert_eq!(lone.length(), 2);
        assert!(lone.read(1, &mut sector));
        assert_eq!(sector[100], 2);
        drop(lone);
        fs::remove_dir_all(folder).unwrap();
    }
}
