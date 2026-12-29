//! Microsoft's common fonts: Arial, Times New Roman, Verdana and others.
//!
//! Wine has no fonts by these names, so programs that ask for them get
//! whatever the system falls back to. Microsoft never offered the files on
//! their own; they come out of the installers it gave away: the "core fonts
//! for the Web" and Internet Explorer's Tahoma. Those are cabinets, so
//! nothing has to be run. Jenever downloads them from public mirrors, checks
//! them against fixed SHA-256 sums, and does not ship them itself.
//!
//! The fonts are kept under [`Dirs::fonts`], one folder an archive, so a
//! new prefix gets them without another download.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use futures::StreamExt;
use jenever_wine::Prefix;
use jenever_wine::registry::{RegFile, Value};
use sha2::{Digest, Sha256};

use crate::config::Dirs;
use crate::error::{Error, HttpContext, IoContext, Result};
use crate::gin::hex;

/// Where Windows lists its fonts; Wine fills in both keys.
const FONT_KEYS: [&str; 2] = [
    r"HKEY_LOCAL_MACHINE\Software\Microsoft\Windows NT\CurrentVersion\Fonts",
    r"HKEY_LOCAL_MACHINE\Software\Microsoft\Windows\CurrentVersion\Fonts",
];

/// One of Microsoft's installers.
struct Archive {
    /// Its folder under [`Dirs::fonts`].
    name: &'static str,
    /// Where to get it, tried in order.
    urls: &'static [&'static str],
    sha256: &'static str,
    /// File names, in lower case, and the names Windows registers.
    fonts: &'static [(&'static str, &'static str)],
}

/// A core fonts archive, on GitHub and on the SourceForge project.
macro_rules! core {
    ($name:literal, $sha256:literal, $fonts:expr) => {
        Archive {
            name: $name,
            urls: &[
                concat!(
                    "https://github.com/pushcx/corefonts/raw/master/",
                    $name,
                    ".exe"
                ),
                concat!(
                    "https://downloads.sourceforge.net/corefonts/",
                    $name,
                    ".exe"
                ),
            ],
            sha256: $sha256,
            fonts: $fonts,
        }
    };
}

const ARCHIVES: &[Archive] = &[
    core!(
        "arial32",
        "85297a4d146e9c87ac6f74822734bdee5f4b2a722d7eaa584b7f2cbf76f478f6",
        &[
            ("arial.ttf", "Arial"),
            ("arialbd.ttf", "Arial Bold"),
            ("ariali.ttf", "Arial Italic"),
            ("arialbi.ttf", "Arial Bold Italic"),
        ]
    ),
    core!(
        "arialb32",
        "a425f0ffb6a1a5ede5b979ed6177f4f4f4fdef6ae7c302a7b7720ef332fec0a8",
        &[("ariblk.ttf", "Arial Black")]
    ),
    core!(
        "times32",
        "db56595ec6ef5d3de5c24994f001f03b2a13e37cee27bc25c58f6f43e8f807ab",
        &[
            ("times.ttf", "Times New Roman"),
            ("timesbd.ttf", "Times New Roman Bold"),
            ("timesi.ttf", "Times New Roman Italic"),
            ("timesbi.ttf", "Times New Roman Bold Italic"),
        ]
    ),
    core!(
        "courie32",
        "bb511d861655dde879ae552eb86b134d6fae67cb58502e6ff73ec5d9151f3384",
        &[
            ("cour.ttf", "Courier New"),
            ("courbd.ttf", "Courier New Bold"),
            ("couri.ttf", "Courier New Italic"),
            ("courbi.ttf", "Courier New Bold Italic"),
        ]
    ),
    core!(
        "verdan32",
        "c1cb61255e363166794e47664e2f21af8e3a26cb6346eb8d2ae2fa85dd5aad96",
        &[
            ("verdana.ttf", "Verdana"),
            ("verdanab.ttf", "Verdana Bold"),
            ("verdanai.ttf", "Verdana Italic"),
            ("verdanaz.ttf", "Verdana Bold Italic"),
        ]
    ),
    core!(
        "georgi32",
        "2c2c7dcda6606ea5cf08918fb7cd3f3359e9e84338dc690013f20cd42e930301",
        &[
            ("georgia.ttf", "Georgia"),
            ("georgiab.ttf", "Georgia Bold"),
            ("georgiai.ttf", "Georgia Italic"),
            ("georgiaz.ttf", "Georgia Bold Italic"),
        ]
    ),
    core!(
        "trebuc32",
        "5a690d9bb8510be1b8b4fe49f1f2319651fe51bbe54775ddddd8ef0bd07fdac9",
        &[
            ("trebuc.ttf", "Trebuchet MS"),
            ("trebucbd.ttf", "Trebuchet MS Bold"),
            ("trebucit.ttf", "Trebuchet MS Italic"),
            ("trebucbi.ttf", "Trebuchet MS Bold Italic"),
        ]
    ),
    core!(
        "comic32",
        "9c6df3feefde26d4e41d4a4fe5db2a89f9123a772594d7f59afd062625cd204e",
        &[
            ("comic.ttf", "Comic Sans MS"),
            ("comicbd.ttf", "Comic Sans MS Bold"),
        ]
    ),
    core!(
        "impact32",
        "6061ef3b7401d9642f5dfdb5f2b376aa14663f6275e60a51207ad4facf2fccfb",
        &[("impact.ttf", "Impact")]
    ),
    core!(
        "andale32",
        "0524fe42951adc3a7eb870e32f0920313c71f170c859b5f770d82b4ee111e970",
        &[("andalemo.ttf", "Andale Mono")]
    ),
    core!(
        "webdin32",
        "64595b5abc1080fba8610c5c34fab5863408e806aafe84653ca8575bed17d75a",
        &[("webdings.ttf", "Webdings")]
    ),
    Archive {
        name: "tahoma",
        urls: &["https://downloads.sourceforge.net/corefonts/OldFiles/IELPKTH.CAB"],
        sha256: "c1be3fb8f0042570be76ec6daa03a99142c88367c1bc810240b85827c715961a",
        fonts: &[("tahoma.ttf", "Tahoma"), ("tahomabd.ttf", "Tahoma Bold")],
    },
];

impl Archive {
    fn dir(&self) -> PathBuf {
        Dirs::get().fonts().join(self.name)
    }

    fn has_all(&self, dir: &Path) -> bool {
        self.fonts.iter().all(|(file, _)| dir.join(file).is_file())
    }
}

fn windows_fonts(prefix: &Prefix) -> PathBuf {
    prefix.drive_c().join("windows/Fonts")
}

/// Whether every font is in the prefix, whoever put it there.
pub fn installed(prefix: &Prefix) -> bool {
    let dir = windows_fonts(prefix);
    ARCHIVES.iter().all(|a| a.has_all(&dir))
}

/// Downloads the fonts that are not here yet. `progress` gets the archive's
/// number, how many there are, and its bytes done and in total.
///
/// One archive failing does not stop the others; the first error is
/// returned at the end, and [`install`] can still use the rest.
pub async fn download(
    client: &reqwest::Client,
    progress: impl Fn(usize, usize, u64, u64),
) -> Result<()> {
    let missing: Vec<&'static Archive> = ARCHIVES.iter().filter(|a| !a.has_all(&a.dir())).collect();
    let mut first_error = None;
    for (i, archive) in missing.iter().copied().enumerate() {
        let progress = |done, total| progress(i + 1, missing.len(), done, total);
        if let Err(e) = download_archive(client, archive, progress).await {
            tracing::warn!("fonts from {}: {e:#}", archive.name);
            first_error.get_or_insert(e);
        }
    }
    first_error.map_or(Ok(()), Err)
}

async fn download_archive(
    client: &reqwest::Client,
    archive: &'static Archive,
    progress: impl Fn(u64, u64),
) -> Result<()> {
    let mut result = Err(Error::NoFontSource(archive.name));
    for url in archive.urls {
        result = fetch(client, archive, url, &progress).await;
        match &result {
            Ok(_) => break,
            Err(e) => tracing::debug!("{e:#}"),
        }
    }
    let bytes = result?;
    tokio::task::spawn_blocking(move || unpack(archive, &bytes, &archive.dir())).await?
}

async fn fetch(
    client: &reqwest::Client,
    archive: &Archive,
    url: &str,
    progress: impl Fn(u64, u64),
) -> Result<Vec<u8>> {
    let response = client
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .for_url(url)?;
    let total = response.content_length().unwrap_or(0);
    let mut bytes = Vec::new();
    let mut body = response.bytes_stream();
    progress(0, total);
    while let Some(chunk) = body.next().await {
        bytes.extend_from_slice(&chunk.for_url(url)?);
        progress(bytes.len() as u64, total);
    }
    let actual = hex(&Sha256::digest(&bytes));
    if actual != archive.sha256 {
        return Err(Error::ChecksumMismatch {
            name: url.to_owned(),
            expected: archive.sha256.to_owned(),
            actual,
        });
    }
    Ok(bytes)
}

/// Writes an archive's fonts to `dest`, through a hidden folder, so an
/// interrupted unpack never looks downloaded.
fn unpack(archive: &Archive, bytes: &[u8], dest: &Path) -> Result<()> {
    let unpack_error = |source| Error::Unpack {
        archive: archive.name.into(),
        source,
    };
    let files = read_files(cabinet_in(bytes), |name| {
        archive.fonts.iter().any(|(file, _)| *file == name)
    })
    .map_err(unpack_error)?;
    for (font, _) in archive.fonts {
        if !files.iter().any(|(name, _)| name == font) {
            return Err(Error::IncompleteArchive {
                archive: archive.name.into(),
                file: font,
            });
        }
    }

    let staging = dest.with_file_name(format!(".unpack-{}", archive.name));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).at(&staging)?;
    for (name, data) in files {
        let path = staging.join(name);
        std::fs::write(&path, data).at(path)?;
    }
    let _ = std::fs::remove_dir_all(dest);
    std::fs::rename(&staging, dest).at(dest)
}

/// The cabinet in a self-extracting installer, or the bytes as they are if
/// they start with one. Empty if there is none, which then fails to open.
fn cabinet_in(bytes: &[u8]) -> &[u8] {
    // The signature and the reserved field after it, always zero.
    const MAGIC: &[u8] = b"MSCF\0\0\0\0";
    bytes
        .windows(MAGIC.len())
        .position(|w| w == MAGIC)
        .map_or(&[], |at| &bytes[at..])
}

/// Reads the files whose lower-case names are `wanted`.
fn read_files(
    cabinet: &[u8],
    wanted: impl Fn(&str) -> bool,
) -> std::io::Result<Vec<(String, Vec<u8>)>> {
    let mut cabinet = cab::Cabinet::new(Cursor::new(cabinet))?;
    let names: Vec<String> = cabinet
        .folder_entries()
        .flat_map(|folder| folder.file_entries())
        .map(|file| file.name().to_owned())
        .filter(|name| wanted(&name.to_ascii_lowercase()))
        .collect();
    names
        .into_iter()
        .map(|name| {
            let mut data = Vec::new();
            cabinet.read_file(&name)?.read_to_end(&mut data)?;
            Ok((name.to_ascii_lowercase(), data))
        })
        .collect()
}

/// Copies the downloaded fonts into the prefix and registers them. Fonts
/// already there are kept: they may be newer ones of the user's own.
///
/// Wine looks for fonts when a session starts, so programs in a session
/// that is already running see them only after it ends.
pub async fn install(prefix: &Prefix) -> Result<()> {
    if !prefix.is_initialised() {
        return Err(Error::PrefixNotSetUp);
    }
    let dir = windows_fonts(prefix);
    tokio::fs::create_dir_all(&dir).await.at(&dir)?;
    let mut added = Vec::new();
    for archive in ARCHIVES {
        let source = archive.dir();
        if !archive.has_all(&source) {
            continue;
        }
        for (file, name) in archive.fonts {
            let to = dir.join(file);
            if to.is_file() {
                continue;
            }
            let from = source.join(file);
            // Renamed into place, so a font is never there half copied.
            let part = dir.join(format!("{file}.part"));
            tokio::fs::copy(&from, &part)
                .await
                .map_err(|source| Error::Copy {
                    from,
                    to: part.clone(),
                    source,
                })?;
            added.push((part, to, *file, *name));
        }
    }
    if added.is_empty() {
        return Ok(());
    }
    for (part, to, _, _) in &added {
        tokio::fs::rename(part, to).await.at(to)?;
    }

    let mut reg = RegFile::new();
    for key in FONT_KEYS {
        reg.key(key);
        for (_, _, file, name) in &added {
            reg.set(
                &format!("{name} (TrueType)"),
                &Value::String((*file).into()),
            );
        }
    }
    let result = prefix.import_registry(&reg).await;
    if result.is_err() {
        // Without this they would look installed and never be registered.
        for (_, to, _, _) in &added {
            let _ = tokio::fs::remove_file(to).await;
        }
    }
    result.map_err(|source| Error::Registry {
        what: "the fonts",
        source,
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn cabinet(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = cab::CabinetBuilder::new();
        let folder = builder.add_folder(cab::CompressionType::MsZip);
        for (name, _) in files {
            folder.add_file(*name);
        }
        let mut writer = builder.build(Cursor::new(Vec::new())).unwrap();
        for (_, data) in files {
            writer
                .next_file()
                .unwrap()
                .unwrap()
                .write_all(data)
                .unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn installer(cabinet: &[u8]) -> Vec<u8> {
        [b"MZ stub that names MSCF".as_slice(), cabinet].concat()
    }

    const PLAIN: Archive = Archive {
        name: "plain",
        urls: &[],
        sha256: "",
        fonts: &[("arial.ttf", "Arial"), ("arialbd.ttf", "Arial Bold")],
    };

    #[test]
    fn unpacks_only_the_fonts() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("plain");
        let exe = installer(&cabinet(&[
            ("Arial.TTF", b"regular"),
            ("fontinst.exe", b"no"),
            ("Arialbd.TTF", b"bold"),
        ]));
        unpack(&PLAIN, &exe, &dest).unwrap();
        assert_eq!(std::fs::read(dest.join("arial.ttf")).unwrap(), b"regular");
        assert_eq!(std::fs::read(dest.join("arialbd.ttf")).unwrap(), b"bold");
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 2);
    }

    #[test]
    fn refuses_an_archive_without_every_font() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("plain");
        let exe = installer(&cabinet(&[("Arial.TTF", b"regular")]));
        assert!(matches!(
            unpack(&PLAIN, &exe, &dest),
            Err(Error::IncompleteArchive {
                file: "arialbd.ttf",
                ..
            })
        ));
        assert!(unpack(&PLAIN, b"not a cabinet", &dest).is_err());
        assert!(!dest.exists());
    }

    /// Downloads about 4 MB: `cargo test -p jenever real_fonts -- --ignored`
    #[tokio::test]
    #[ignore = "downloads the real fonts"]
    async fn real_fonts() {
        let dir = tempfile::tempdir().unwrap();
        let client = crate::gin::client();
        for archive in ARCHIVES {
            for url in archive.urls {
                match fetch(&client, archive, url, |_, _| {}).await {
                    Ok(bytes) => {
                        let start = std::time::Instant::now();
                        let dest = dir.path().join(archive.name);
                        unpack(archive, &bytes, &dest).unwrap();
                        assert!(archive.has_all(&dest));
                        println!("{url}: unpacked in {:?}", start.elapsed());
                        break;
                    }
                    Err(e) => println!("{url}: {e:#}"),
                }
            }
            assert!(archive.has_all(&dir.path().join(archive.name)));
        }
    }

    /// Downloads the fonts and puts them in a new prefix. Set
    /// `XDG_DATA_HOME` to an empty folder and `JENEVER_TEST_WINE` to a
    /// Wine build.
    #[tokio::test]
    #[ignore = "needs Wine and downloads the real fonts"]
    async fn real_install() {
        let wine = std::env::var_os("JENEVER_TEST_WINE").expect("JENEVER_TEST_WINE is set");
        let runtime = jenever_wine::WineRuntime::from_path(Path::new(&wine)).unwrap();
        let prefix = Prefix::new(Dirs::get().data.join("prefix"), runtime);
        prefix.create(&Default::default()).await.unwrap();
        assert!(!installed(&prefix));
        download(&crate::gin::client(), |_, _, _, _| {})
            .await
            .unwrap();
        install(&prefix).await.unwrap();
        assert!(installed(&prefix));
        prefix.kill().await.unwrap();
        let snapshot = prefix.snapshot().unwrap();
        for key in FONT_KEYS {
            let key = snapshot.registry().key(key).unwrap();
            assert_eq!(key.string("Arial (TrueType)"), Some("arial.ttf"));
        }
    }
}
