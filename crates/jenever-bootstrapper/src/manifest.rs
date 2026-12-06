//! The `{version}-rbxPkgManifest.txt` package list and where each package
//! is unpacked.

use crate::error::{Error, Result};

/// One package (zip archive) listed in the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// File name on the CDN, without the version prefix, e.g. `RobloxStudio.zip`.
    pub name: String,
    /// Lower-case hex MD5 of the archive.
    pub md5: String,
    /// Size of the archive in bytes.
    pub packed_size: u64,
    /// Size of the unpacked contents in bytes.
    pub size: u64,
}

impl Package {
    /// The folder, relative to the install folder, that this package is
    /// unpacked into, using `/` separators. `""` is the install folder itself.
    /// `None` means the installer does not know the package.
    pub fn destination(&self) -> Option<&'static str> {
        destination(&self.name)
    }
}

/// A parsed `rbxPkgManifest.txt`.
///
/// The format is a `v0` line followed by four lines per package: name, MD5,
/// packed size and unpacked size. Lines end in CRLF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub packages: Vec<Package>,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self> {
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        match lines.next() {
            Some("v0") => {}
            other => {
                return Err(Error::InvalidManifest(format!(
                    "Invalid manifest version {other:?}"
                )));
            }
        }
        let lines: Vec<&str> = lines.collect();
        if !lines.len().is_multiple_of(4) {
            return Err(Error::InvalidManifest(
                "Invalid manifest tuples: line count is not a multiple of 4".into(),
            ));
        }
        let size = |s: &str| {
            s.parse::<u64>()
                .map_err(|_| Error::InvalidManifest(format!("Invalid manifest file size: {s}")))
        };
        let packages = lines
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                let md5 = c[1].to_ascii_lowercase();
                if md5.len() != 32 || !md5.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(Error::InvalidManifest(format!(
                        "invalid MD5 {:?} for {}",
                        c[1], c[0]
                    )));
                }
                Ok(Package {
                    name: c[0].to_owned(),
                    md5,
                    packed_size: size(c[2])?,
                    size: size(c[3])?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self { packages })
    }

    /// Total bytes to download.
    pub fn packed_size(&self) -> u64 {
        self.packages.iter().map(|p| p.packed_size).sum()
    }

    /// Total bytes once unpacked.
    pub fn size(&self) -> u64 {
        self.packages.iter().map(|p| p.size).sum()
    }
}

/// Package-to-folder table, as embedded in `RobloxStudioInstaller.exe`.
pub const PACKAGE_DESTINATIONS: &[(&str, &str)] = &[
    ("ApplicationConfig.zip", "ApplicationConfig/"),
    ("redist.zip", ""),
    ("RobloxStudio.zip", ""),
    ("Libraries.zip", ""),
    ("content-avatar.zip", "content/avatar/"),
    ("content-configs.zip", "content/configs/"),
    ("content-fonts.zip", "content/fonts/"),
    ("content-sky.zip", "content/sky/"),
    ("content-sounds.zip", "content/sounds/"),
    ("content-textures2.zip", "content/textures/"),
    (
        "content-studio_svg_textures.zip",
        "content/studio_svg_textures/",
    ),
    ("content-models.zip", "content/models/"),
    ("content-textures3.zip", "PlatformContent/pc/textures/"),
    ("content-terrain.zip", "PlatformContent/pc/terrain/"),
    ("content-platform-fonts.zip", "PlatformContent/pc/fonts/"),
    (
        "content-platform-dictionaries.zip",
        "PlatformContent/pc/shared_compression_dictionaries/",
    ),
    ("content-qt_translations.zip", "content/qt_translations/"),
    ("content-api-docs.zip", "content/api_docs/"),
    ("extracontent-scripts.zip", "ExtraContent/scripts/"),
    ("extracontent-luapackages.zip", "ExtraContent/LuaPackages/"),
    (
        "extracontent-translations.zip",
        "ExtraContent/translations/",
    ),
    ("extracontent-models.zip", "ExtraContent/models/"),
    ("extracontent-textures.zip", "ExtraContent/textures/"),
    ("studiocontent-models.zip", "StudioContent/models/"),
    ("studiocontent-textures.zip", "StudioContent/textures/"),
    ("shaders.zip", "shaders/"),
    ("BuiltInPlugins.zip", "BuiltInPlugins/"),
    ("BuiltInStandalonePlugins.zip", "BuiltInStandalonePlugins/"),
    ("LibrariesQt5.zip", ""),
    ("Plugins.zip", "Plugins/"),
    ("StudioFonts.zip", "StudioFonts/"),
    ("ssl.zip", "ssl/"),
    ("WebView2.zip", ""),
    ("WebView2RuntimeInstaller.zip", "WebView2RuntimeInstaller/"),
];

/// Looks up where a package is unpacked. See [`Package::destination`].
pub fn destination(package: &str) -> Option<&'static str> {
    PACKAGE_DESTINATIONS
        .iter()
        .find(|(name, _)| *name == package)
        .map(|(_, dest)| *dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "v0\r\nApplicationConfig.zip\r\n9e6ce8a71b433d3e6802b3438b418c2d\r\n407\r\n388\r\nRobloxStudio.zip\r\nF375AF58D24F408C6ABCDA69AD567EE0\r\n122495393\r\n260612667\r\n";

    #[test]
    fn parses() {
        let m = Manifest::parse(SAMPLE).unwrap();
        assert_eq!(m.packages.len(), 2);
        assert_eq!(m.packages[1].md5, "f375af58d24f408c6abcda69ad567ee0");
        assert_eq!(m.packages[1].packed_size, 122495393);
        assert_eq!(m.packed_size(), 407 + 122495393);
        assert_eq!(m.packages[0].destination(), Some("ApplicationConfig/"));
    }

    #[test]
    fn rejects_bad_input() {
        assert!(Manifest::parse("v1\r\n").is_err());
        assert!(Manifest::parse("v0\r\na.zip\r\n").is_err());
        assert!(Manifest::parse("v0\r\na.zip\r\nnothex\r\n1\r\n1\r\n").is_err());
    }
}
