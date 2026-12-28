//! Component installation is opt-in. Verify the entire archive before
//! parsing it, stage only the four shared libraries and legal notice,
//! then publish the directory in one rename.
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read},
    path::Path,
    process::Command,
};

/// BtbN's retained 2026-11-30 shared LGPL release, FFmpeg 8.1.3.
/// Pin the asset itself, never the rotating "latest" build.
struct Archive {
    asset: u32,
    length: u64,
    digest: &'static str,
}
#[cfg(windows)]
const ARCHIVE: Archive = Archive {
    asset: 812_654_102,
    length: 81_589_449,
    digest: "ee25bbe9f737686b2184ff119cada3f3db3371e73d9a5839c63feaee84537d4e",
};
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const ARCHIVE: Archive = Archive {
    asset: 812_656_397,
    length: 48_784_172,
    digest: "179ac9ed630bb93420b17fd21a4c790cf32e10e6a171ea40decff096d103f727",
};
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const ARCHIVE: Archive = Archive {
    asset: 812_656_944,
    length: 42_190_804,
    digest: "beee96a1bfa055d68367d582e1d260b81c74ae3b9cdc2685d97f47df89e50cc9",
};
const URL: &str = "https://api.github.com/repos/BtbN/FFmpeg-Builds/releases/assets/";

/// How much [`install`] downloads, in MB.
#[cfg(target_os = "linux")]
pub fn download_size() -> u64 {
    ARCHIVE.length.div_ceil(1_000_000)
}

/// The archive's page address, to download it with a browser.
#[cfg(target_os = "linux")]
pub fn download_url() -> String {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "linuxarm64",
        _ => "linux64",
    };
    format!(
        "https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45/ffmpeg-n8.1.3-1018-g945159fc5b-{arch}-lgpl-shared-8.1.tar.xz"
    )
}

fn verify(path: &Path) -> io::Result<()> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 16384];
    if file.metadata()?.len() != ARCHIVE.length {
        return Err(io::Error::other("Incomplete decoder download"));
    }
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let mut digest = String::with_capacity(64);
    for b in hasher.finalize() {
        use std::fmt::Write as _;
        write!(digest, "{b:02x}").unwrap();
    }
    if digest != ARCHIVE.digest {
        return Err(io::Error::other("Decoder archive integrity check failed"));
    }
    Ok(())
}

#[cfg(windows)]
fn unpack(path: &Path, output: &Path) -> io::Result<()> {
    use std::io::Write as _;
    const FILES: &[&str] = &[
        "bin/avcodec-62.dll",
        "bin/avutil-60.dll",
        "bin/avformat-62.dll",
        "bin/swresample-6.dll",
        "LICENSE.txt",
    ];
    verify(path)?;
    let archive = bae_model::project::open_zip(fs::File::open(path)?);
    let mut archive = archive.map_err(io::Error::other)?;
    fs::create_dir_all(output.join("bin"))?;
    for &name in FILES {
        let entry = archive
            .file_names()
            .filter_map(Result::ok)
            .find(|s| s.split_once('/').is_some_and(|(_, tail)| tail == name))
            .map(|s| s.into_owned())
            .ok_or_else(|| io::Error::other("Missing decoder file"))?;
        let mut item = archive.by_name(&entry).map_err(io::Error::other)?;
        let mut out = fs::File::create_new(output.join(name))?;
        io::copy(&mut item, &mut out)?;
        out.flush()?;
    }
    Ok(())
}

/// The system's `tar` reads the `.tar.xz`. (`lib…so.62` is a link to the file
/// with the whole version in its name: both come along.)
#[cfg(target_os = "linux")]
fn unpack(path: &Path, output: &Path) -> io::Result<()> {
    verify(path)?;
    fs::create_dir_all(output)?;
    let status = Command::new("tar")
        .arg("-xJf")
        .arg(path)
        .arg("-C")
        .arg(output)
        .args(["--strip-components=1", "--no-same-owner", "--wildcards"])
        .args(["*/lib/libavutil.so.60*", "*/lib/libswresample.so.6*"])
        .args(["*/lib/libavcodec.so.62*", "*/lib/libavformat.so.62*"])
        .arg("*/LICENSE.txt")
        .status()?;
    match status.success() {
        true => Ok(()),
        false => Err(io::Error::other("Cannot unpack the decoder archive")),
    }
}

/// Downloads the archive to `to`.
fn fetch(to: &Path) -> io::Result<()> {
    let url = format!("{URL}{}", ARCHIVE.asset);
    let length = ARCHIVE.length.to_string();
    #[cfg(windows)]
    let mut curl = {
        use std::os::windows::process::CommandExt as _;
        let system = std::env::var_os("SystemRoot")
            .ok_or_else(|| io::Error::other("Missing system directory"))?;
        let mut curl = Command::new(Path::new(&system).join("System32/curl.exe"));
        curl.creation_flags(0x0800_0000);
        curl
    };
    #[cfg(target_os = "linux")]
    let mut curl = Command::new("curl");
    curl.args([
        "-q",
        "--fail",
        "--silent",
        "--location",
        "--proto",
        "=https",
    ])
    .args(["--connect-timeout", "15", "--max-time", "300"])
    .args(["--max-filesize", &length])
    .args(["-H", "Accept: application/octet-stream", "-o"])
    .arg(to)
    .arg(&url);
    let status = match curl.status() {
        // Ubuntu's desktop comes with wget only.
        #[cfg(target_os = "linux")]
        Err(error) if error.kind() == io::ErrorKind::NotFound => Command::new("wget")
            .args(["--quiet", "--https-only", "--timeout=15", "--tries=2"])
            .args(["--header", "Accept: application/octet-stream", "-O"])
            .arg(to)
            .arg(&url)
            .status()?,
        status => status?,
    };
    match status.success() {
        true => Ok(()),
        false => Err(io::Error::other("Decoder download failed")),
    }
}

/// Download on a worker thread after explicit confirmation in the import dialog.
pub fn install() -> io::Result<()> {
    if super::installed() {
        return Ok(());
    }
    place(fetch)
}

/// Installs the archive in the file `archive`, downloaded by other means.
#[cfg(target_os = "linux")]
pub fn install_from(archive: &Path) -> io::Result<()> {
    place(|to| fs::copy(archive, to).map(|_| ()))
}

fn place(get: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let output =
        super::directory().ok_or_else(|| io::Error::other("Missing component directory"))?;
    let parent = output.parent().unwrap();
    fs::create_dir_all(parent)?;
    let tmp = tempfile::tempdir_in(parent)?;
    let archive = tmp.path().join("decoder");
    let staged = tmp.path().join("ffmpeg");
    get(&archive)?;
    unpack(&archive, &staged)?;
    if output.is_dir() && output.read_dir()?.next().is_none() {
        fs::remove_dir(&output)?
    }
    fs::rename(staged, output)?;
    if !super::installed() {
        return Err(io::Error::other(
            "Cannot load the installed decoder libraries",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn truncated_component_never_installs() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("invalid.zip");
        fs::write(&file, b"PK").unwrap();
        let output = temp.path().join("ffmpeg");
        assert!(unpack(&file, &output).is_err());
        assert!(!output.exists());
    }

    #[test]
    #[ignore = "downloads the component into BAE_HOME"]
    fn the_component_is_downloaded_and_loads() {
        install().unwrap();
        assert!(super::super::installed());
    }
}
