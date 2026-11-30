use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::bundled;

/// CREATE_NO_WINDOW = 0x08000000 : empêche l'ouverture d'une fenêtre console.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Prépare une commande sans fenêtre console (Windows).
pub fn command(program: &str) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

/// Résout ffmpeg : variable d'env, binaire à côté de l'exe, embarqué auto-extrait, PATH.
pub fn ffmpeg() -> String {
    resolve("AUDIO_DOCTOR_FFMPEG", "ffmpeg.exe", "ffmpeg", bundled::ffmpeg_path)
}

pub fn ffprobe() -> String {
    resolve("AUDIO_DOCTOR_FFPROBE", "ffprobe.exe", "ffprobe", bundled::ffprobe_path)
}

fn resolve(
    env_key: &str,
    bundled_name: &str,
    path_name: &str,
    embedded: fn() -> Option<std::path::PathBuf>,
) -> String {
    if let Ok(v) = std::env::var(env_key) {
        if !v.is_empty() {
            return v;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join(bundled_name);
            if p.exists() {
                return p.to_string_lossy().to_string();
            }
        }
    }
    if let Some(p) = embedded() {
        return p.to_string_lossy().to_string();
    }
    path_name.to_string()
}

pub fn available() -> bool {
    command(&ffmpeg())
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// ffmpeg le plus fiable pour mesurer/muxer : celui du venv CrispVoice
/// (imageio-ffmpeg), c'est exactement le binaire qu'utilise la pipeline ; a
/// defaut la resolution embarquee (assets .xz) puis le PATH.
pub fn best_ffmpeg() -> String {
    if let Some(p) = venv_ffmpeg() {
        return p;
    }
    ffmpeg()
}

fn venv_ffmpeg() -> Option<String> {
    let root = crate::env::root();
    let py = if cfg!(windows) {
        root.join(".venv").join("Scripts").join("python.exe")
    } else {
        root.join(".venv").join("bin").join("python")
    };
    if !py.exists() {
        return None;
    }
    let out = command(&py.to_string_lossy())
        .args(["-c", "import imageio_ffmpeg;print(imageio_ffmpeg.get_ffmpeg_exe())"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if p.is_empty() || !std::path::Path::new(&p).exists() {
        return None;
    }
    Some(p)
}

/// Capture stderr (astats/loudnorm logent sur stderr).
pub fn capture_stderr(program: &str, args: &[String]) -> String {
    command(program)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stderr).to_string())
        .unwrap_or_default()
}