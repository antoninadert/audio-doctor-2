//! Auto-extraction des binaires FFmpeg embarqués (format .xz).
//!
//! Objectif : un seul `.exe` à distribuer. Au premier lancement, on décompresse
//! `ffmpeg.exe` / `ffprobe.exe` dans un dossier de cache par utilisateur.

use std::path::PathBuf;

/// Version des binaires embarqués. Incrémenter pour forcer une ré-extraction.
const BUNDLED_VERSION: &str = "9.1";

const FFMPEG_XZ: &[u8] = include_bytes!("../assets/ffmpeg.exe.xz");
const FFPROBE_XZ: &[u8] = include_bytes!("../assets/ffprobe.exe.xz");

fn cache_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(|v| PathBuf::from(v).join("AudioDoctor").join("bin"))
    } else {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
        Some(base.join("audio-doctor").join("bin"))
    }
}

fn is_current(dir: &PathBuf, name: &str) -> bool {
    let marker = dir.join(format!("{name}.{BUNDLED_VERSION}"));
    marker.exists() && dir.join(name).exists()
}

fn decompress_xz(data: &[u8], dest: &std::path::Path) -> std::io::Result<()> {
    use std::io::Read;
    let mut dec = xz2::read::XzDecoder::new(data);
    let mut out = Vec::with_capacity(data.len() * 4);
    dec.read_to_end(&mut out)?;
    std::fs::write(dest, out)
}

/// Décompresse (si besoin) et renvoie le chemin du binaire.
pub fn ensure(name: &str, data: &[u8]) -> Option<PathBuf> {
    let dir = cache_dir()?;
    if is_current(&dir, name) {
        return Some(dir.join(name));
    }
    std::fs::create_dir_all(&dir).ok()?;
    let dest = dir.join(name);
    decompress_xz(data, &dest).ok()?;
    let _ = std::fs::write(dir.join(format!("{name}.{BUNDLED_VERSION}")), b"ok");
    Some(dest)
}

pub fn ffmpeg_path() -> Option<PathBuf> {
    ensure("ffmpeg.exe", FFMPEG_XZ)
}

pub fn ffprobe_path() -> Option<PathBuf> {
    ensure("ffprobe.exe", FFPROBE_XZ)
}