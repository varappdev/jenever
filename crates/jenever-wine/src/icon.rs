//! Takes a Windows program's icon out of its `.exe`, as a PNG.
//!
//! Reads only the headers and the resources it needs, so a 200 MB
//! executable costs a few small reads. The program's icon is the first
//! `RT_GROUP_ICON`, as Explorer shows it; of its images, the largest one
//! with the most colours is taken. Images stored as PNG (usual for 256 px)
//! are returned as they are; 24- and 32-bit bitmaps are converted.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

use crate::{Error, Result};

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RESOURCE_DIRECTORY: usize = 2;
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
/// No icon image is anywhere near this; anything bigger is a broken file.
const MAX_IMAGE: u32 = 16 << 20;

/// Why reading failed, before the path is attached.
#[derive(Debug)]
enum Fail {
    Io(std::io::Error),
    Invalid(&'static str),
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        Fail::Io(e)
    }
}

type R<T> = std::result::Result<T, Fail>;

fn invalid(what: &'static str) -> Fail {
    Fail::Invalid(what)
}

fn u16_at(b: &[u8], at: usize) -> R<u16> {
    b.get(at..at + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| invalid("truncated header"))
}

fn u32_at(b: &[u8], at: usize) -> R<u32> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| invalid("truncated header"))
}

struct Section {
    rva: u32,
    size: u32,
    offset: u32,
}

struct Pe {
    file: File,
    sections: Vec<Section>,
    /// RVA of the resource directory's root.
    resources: u32,
}

impl Pe {
    fn open(path: &Path) -> R<Self> {
        let file = File::open(path)?;
        let mut dos = [0; 64];
        file.read_exact_at(&mut dos, 0)?;
        if &dos[..2] != b"MZ" {
            return Err(invalid("not a Windows executable"));
        }
        let pe = u32_at(&dos, 0x3c)? as u64;

        let mut head = [0; 24];
        file.read_exact_at(&mut head, pe)?;
        if &head[..4] != b"PE\0\0" {
            return Err(invalid("not a PE executable"));
        }
        let sections = u16_at(&head, 6)? as usize;
        let optional_size = u16_at(&head, 20)? as usize;

        let mut optional = vec![0; optional_size];
        file.read_exact_at(&mut optional, pe + 24)?;
        let (count_at, dirs_at) = match u16_at(&optional, 0)? {
            0x10b => (92, 96),
            0x20b => (108, 112),
            _ => return Err(invalid("unknown optional header")),
        };
        if (u32_at(&optional, count_at)? as usize) <= RESOURCE_DIRECTORY {
            return Err(invalid("no resources"));
        }
        let resources = u32_at(&optional, dirs_at + RESOURCE_DIRECTORY * 8)?;
        if resources == 0 {
            return Err(invalid("no resources"));
        }

        let mut table = vec![0; sections * 40];
        file.read_exact_at(&mut table, pe + 24 + optional_size as u64)?;
        let sections = table
            .as_chunks::<40>()
            .0
            .iter()
            .map(|s| {
                Ok(Section {
                    rva: u32_at(s, 12)?,
                    size: u32_at(s, 8)?.max(u32_at(s, 16)?),
                    offset: u32_at(s, 20)?,
                })
            })
            .collect::<R<_>>()?;
        Ok(Pe {
            file,
            sections,
            resources,
        })
    }

    fn read(&self, rva: u32, len: u32) -> R<Vec<u8>> {
        let section = self
            .sections
            .iter()
            .find(|s| rva >= s.rva && rva - s.rva < s.size)
            .ok_or_else(|| invalid("address outside every section"))?;
        let mut buf = vec![0; len as usize];
        self.file
            .read_exact_at(&mut buf, (section.offset + (rva - section.rva)) as u64)?;
        Ok(buf)
    }

    /// The entries of the resource directory at `offset` from the root, as
    /// (name or id, offset field) pairs. Named entries have the high bit
    /// set in the first field.
    fn directory(&self, offset: u32) -> R<Vec<(u32, u32)>> {
        let head = self.read(self.resources + offset, 16)?;
        let count = u16_at(&head, 12)? as u32 + u16_at(&head, 14)? as u32;
        let entries = self.read(self.resources + offset + 16, count * 8)?;
        entries
            .as_chunks::<8>()
            .0
            .iter()
            .map(|e| Ok((u32_at(e, 0)?, u32_at(e, 4)?)))
            .collect()
    }

    fn subdirectory(&self, entry: u32) -> R<u32> {
        if entry & 0x8000_0000 == 0 {
            return Err(invalid("broken resource tree"));
        }
        Ok(entry & 0x7fff_ffff)
    }

    /// The bytes of the first language of the resource `type_`/`name`,
    /// or of the first resource of the type when `name` is `None`.
    fn resource(&self, type_: u32, name: Option<u32>) -> R<Option<Vec<u8>>> {
        let Some(&(_, types)) = self.directory(0)?.iter().find(|(id, _)| *id == type_) else {
            return Ok(None);
        };
        let names = self.directory(self.subdirectory(types)?)?;
        let found = match name {
            Some(name) => names.iter().find(|(id, _)| *id == name),
            None => names.first(),
        };
        let Some(&(_, langs)) = found else {
            return Ok(None);
        };
        let Some(&(_, data)) = self.directory(self.subdirectory(langs)?)?.first() else {
            return Ok(None);
        };
        if data & 0x8000_0000 != 0 {
            return Err(invalid("broken resource tree"));
        }
        let entry = self.read(self.resources + data, 8)?;
        let (rva, size) = (u32_at(&entry, 0)?, u32_at(&entry, 4)?);
        if size > MAX_IMAGE {
            return Err(invalid("oversized resource"));
        }
        self.read(rva, size).map(Some)
    }
}

/// The program's icon at `exe`, at its largest, as PNG bytes.
pub fn extract_png(exe: &Path) -> Result<Vec<u8>> {
    extract(exe).map_err(|fail| match fail {
        Fail::Io(source) => Error::Io {
            path: exe.into(),
            source,
        },
        Fail::Invalid(reason) => Error::Icon {
            path: exe.into(),
            reason,
        },
    })
}

fn extract(exe: &Path) -> R<Vec<u8>> {
    let pe = Pe::open(exe)?;
    let group = pe
        .resource(RT_GROUP_ICON, None)?
        .ok_or_else(|| invalid("the program has no icon"))?;

    // GRPICONDIR: reserved, type, count, then 14-byte entries.
    let count = u16_at(&group, 4)? as usize;
    let mut images = (0..count)
        .map(|i| {
            let e = group
                .get(6 + i * 14..6 + (i + 1) * 14)
                .ok_or_else(|| invalid("truncated icon group"))?;
            let side = |b: u8| if b == 0 { 256 } else { b as u32 };
            let size = side(e[0]).max(side(e[1]));
            Ok((size, u16_at(e, 6)?, u16_at(e, 12)? as u32))
        })
        .collect::<R<Vec<_>>>()?;
    images.sort_by_key(|&(size, bits, _)| std::cmp::Reverse((size, bits)));

    let mut last = invalid("the program's icon has no usable image");
    for (_, _, id) in images {
        let image = match pe.resource(RT_ICON, Some(id)) {
            Ok(Some(image)) => image,
            Ok(None) => continue,
            Err(e) => {
                last = e;
                continue;
            }
        };
        if image.starts_with(PNG_SIGNATURE) {
            return Ok(image);
        }
        match bitmap_to_png(&image) {
            Ok(png) => return Ok(png),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Converts an icon's bitmap (a BITMAPINFOHEADER, the colour rows and an
/// AND mask, all bottom-up) to PNG. Only 24- and 32-bit bitmaps.
fn bitmap_to_png(dib: &[u8]) -> R<Vec<u8>> {
    let header = u32_at(dib, 0)? as usize;
    let width = u32_at(dib, 4)? as i32;
    // The height counts the colour rows and the mask's.
    let height = u32_at(dib, 8)? as i32 / 2;
    let bits = u16_at(dib, 14)? as usize;
    let compression = u32_at(dib, 16)?;
    if width <= 0 || height <= 0 || width > 1024 || height > 1024 {
        return Err(invalid("odd icon size"));
    }
    if compression != 0 || !matches!(bits, 24 | 32) {
        return Err(invalid("unsupported icon bitmap"));
    }
    let (w, h) = (width as usize, height as usize);
    let stride = (w * bits / 8).div_ceil(4) * 4;
    let mask_stride = w.div_ceil(32) * 4;
    let colours = dib
        .get(header..header + stride * h)
        .ok_or_else(|| invalid("truncated icon bitmap"))?;
    let mask = dib.get(header + stride * h..header + stride * h + mask_stride * h);

    let has_alpha = bits == 32 && colours.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in (0..h).rev() {
        let row = &colours[y * stride..];
        for x in 0..w {
            let p = &row[x * bits / 8..];
            let alpha = if has_alpha {
                p[3]
            } else {
                let masked = mask
                    .map(|m| m[y * mask_stride + x / 8] & (0x80 >> (x % 8)) != 0)
                    .unwrap_or(false);
                if masked { 0 } else { 255 }
            };
            rgba.extend_from_slice(&[p[2], p[1], p[0], alpha]);
        }
    }

    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&rgba))
        .map_err(|_| invalid("could not encode the icon as PNG"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_bitmaps() {
        // A 2×1 32-bit icon: a red pixel and a half-transparent blue one.
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&2i32.to_le_bytes());
        dib.extend_from_slice(&2i32.to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&[0; 24]);
        dib.extend_from_slice(&[0, 0, 255, 255, 255, 0, 0, 128]);
        dib.extend_from_slice(&[0; 4]);

        let png = bitmap_to_png(&dib).unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(png));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut buf).unwrap();
        assert_eq!(buf, [255, 0, 0, 255, 0, 0, 255, 128]);
    }

    #[test]
    fn rejects_non_executables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.exe");
        std::fs::write(&path, [0u8; 128]).unwrap();
        assert!(extract_png(&path).is_err());
    }
}
