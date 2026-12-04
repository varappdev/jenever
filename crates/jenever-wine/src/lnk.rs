//! Reading Windows shortcut (`.lnk`) files, as described in [MS-SHLLINK].
//! Only the parts that say what a shortcut runs are read.
//!
//! [MS-SHLLINK]: https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-shllink/

use crate::registry::utf16_units;

const HEADER_SIZE: u32 = 0x4C;
const CLSID: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

const HAS_ID_LIST: u32 = 0x01;
const HAS_LINK_INFO: u32 = 0x02;
const HAS_NAME: u32 = 0x04;
const HAS_RELATIVE_PATH: u32 = 0x08;
const HAS_WORKING_DIR: u32 = 0x10;
const HAS_ARGUMENTS: u32 = 0x20;
const HAS_ICON_LOCATION: u32 = 0x40;
const IS_UNICODE: u32 = 0x80;

const VOLUME_ID_AND_LOCAL_BASE_PATH: u32 = 0x01;
const ENVIRONMENT_BLOCK: u32 = 0xA000_0001;

/// What a shortcut points at. Paths are Windows paths, as stored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellLink {
    /// The absolute target path from the link's `LinkInfo`.
    pub target: Option<String>,
    /// The target with `%VARIABLES%`, from the environment data block.
    pub target_unexpanded: Option<String>,
    /// The target relative to the `.lnk` file.
    pub relative_path: Option<String>,
    pub description: Option<String>,
    pub working_dir: Option<String>,
    pub arguments: Option<String>,
    pub icon_location: Option<String>,
    pub icon_index: i32,
}

pub fn parse(data: &[u8]) -> Result<ShellLink, &'static str> {
    let r = Reader(data);
    if r.u32(0)? != HEADER_SIZE || r.bytes(4, 16)? != CLSID {
        return Err("not a shell link");
    }
    let flags = r.u32(0x14)?;
    let mut link = ShellLink {
        icon_index: r.u32(0x38)? as i32,
        ..Default::default()
    };
    let mut pos = HEADER_SIZE as usize;

    if flags & HAS_ID_LIST != 0 {
        pos += 2 + r.u16(pos)? as usize;
    }

    if flags & HAS_LINK_INFO != 0 {
        let start = pos;
        let size = r.u32(start)? as usize;
        let header_size = r.u32(start + 4)?;
        let info_flags = r.u32(start + 8)?;
        if info_flags & VOLUME_ID_AND_LOCAL_BASE_PATH != 0 {
            let (base, suffix) = if header_size >= 0x24 {
                let base = r.u32(start + 0x1C)? as usize;
                let suffix = r.u32(start + 0x20)? as usize;
                (r.wide_z(start + base)?, r.wide_z(start + suffix)?)
            } else {
                let base = r.u32(start + 0x10)? as usize;
                let suffix = r.u32(start + 0x18)? as usize;
                (r.ansi_z(start + base)?, r.ansi_z(start + suffix)?)
            };
            let mut target = base;
            if !suffix.is_empty() && !target.ends_with('\\') {
                target.push('\\');
            }
            target.push_str(&suffix);
            link.target = Some(target).filter(|t| !t.is_empty());
        }
        pos = start + size;
    }

    let unicode = flags & IS_UNICODE != 0;
    for (flag, field) in [
        (HAS_NAME, &mut link.description),
        (HAS_RELATIVE_PATH, &mut link.relative_path),
        (HAS_WORKING_DIR, &mut link.working_dir),
        (HAS_ARGUMENTS, &mut link.arguments),
        (HAS_ICON_LOCATION, &mut link.icon_location),
    ] {
        if flags & flag == 0 {
            continue;
        }
        let count = r.u16(pos)? as usize;
        pos += 2;
        // Wine counts the terminating NUL and writes it; Windows does not.
        let (text, len) = if unicode {
            (r.wide(pos, count)?, count * 2)
        } else {
            (r.ansi(pos, count)?, count)
        };
        pos += len;
        *field = Some(text.trim_end_matches('\0').to_owned()).filter(|s| !s.is_empty());
    }

    // Extra data blocks run until a block shorter than 4 bytes.
    while let Ok(size) = r.u32(pos) {
        let size = size as usize;
        if size < 8 {
            break;
        }
        if r.u32(pos + 4)? == ENVIRONMENT_BLOCK && size >= 0x314 {
            let wide = r.wide(pos + 8 + 260, 260)?;
            let wide = wide.split('\0').next().unwrap_or("");
            let ansi = r.ansi(pos + 8, 260)?;
            let ansi = ansi.split('\0').next().unwrap_or("");
            let target = if wide.is_empty() { ansi } else { wide };
            link.target_unexpanded = Some(target.to_owned()).filter(|t| !t.is_empty());
        }
        pos += size;
    }
    Ok(link)
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn bytes(&self, at: usize, len: usize) -> Result<&[u8], &'static str> {
        at.checked_add(len)
            .and_then(|end| self.0.get(at..end))
            .ok_or("truncated shell link")
    }

    fn u16(&self, at: usize) -> Result<u16, &'static str> {
        Ok(u16::from_le_bytes(self.bytes(at, 2)?.try_into().unwrap()))
    }

    fn u32(&self, at: usize) -> Result<u32, &'static str> {
        Ok(u32::from_le_bytes(self.bytes(at, 4)?.try_into().unwrap()))
    }

    fn wide(&self, at: usize, units: usize) -> Result<String, &'static str> {
        let bytes = self.bytes(at, units * 2)?;
        Ok(String::from_utf16_lossy(&utf16_units(bytes)))
    }

    fn ansi(&self, at: usize, len: usize) -> Result<String, &'static str> {
        Ok(String::from_utf8_lossy(self.bytes(at, len)?).into_owned())
    }

    fn wide_z(&self, at: usize) -> Result<String, &'static str> {
        let rest = self.0.get(at..).ok_or("truncated shell link")?;
        let mut units = utf16_units(rest);
        units.truncate(units.iter().position(|&u| u == 0).unwrap_or(units.len()));
        Ok(String::from_utf16_lossy(&units))
    }

    fn ansi_z(&self, at: usize) -> Result<String, &'static str> {
        let rest = self.0.get(at..).ok_or("truncated shell link")?;
        let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
        Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Written by Wine 11.23's `WScript.Shell.CreateShortcut`.
    const WINE_LNK: &[u8] = include_bytes!("../tests/data/wine.lnk");

    #[test]
    fn parses_wine_shortcut() {
        let link = parse(WINE_LNK).unwrap();
        assert_eq!(
            link,
            ShellLink {
                target: Some(r"C:\Program Files\Fake App\FakeApp.exe".into()),
                target_unexpanded: None,
                relative_path: None,
                description: Some("A fake app".into()),
                working_dir: Some(r"C:\Program Files\Fake App".into()),
                arguments: Some(r#"--flag "quoted""#.into()),
                icon_location: Some(r"C:\Program Files\Fake App\FakeApp.exe".into()),
                icon_index: 0,
            }
        );
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse(b"hello").is_err());
        assert!(parse(&WINE_LNK[..100]).is_err());
    }
}
