//! Rendu final quand la cible est un conteneur video.
//!
//! La pipeline CrispVoice ne produit que de l'audio : elle decode la piste
//! son, la restaure, et ecrit un fichier audio. Donner un `.mp4` en sortie
//! produisait donc un MP4 avec du PCM brut et sans image — illisible dans le
//! Lecteur multimédia Windows, et la video de l'utilisateur disparaissait.
//!
//! Ici : on rend l'audio dans un AAC temporaire, puis on remuxe la video
//! d'origine **copiee sans reencodage** dans la cible. Seul le son est traite.

use std::path::Path;

use serde::Serialize;

use crate::{audio, probe};

/// Conteneurs ou l'on sait remuxer une piste video sans reencodage.
pub fn is_video_container(path: &str) -> bool {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(ext.as_str(), "mp4" | "m4v" | "mov" | "mkv" | "avi")
}

#[derive(Serialize)]
pub struct MuxReport {
    pub output: String,
    pub video_copied: bool,
    pub duration_s: f64,
}

/// Remuxe `input` (dont on garde l'image) avec `audio_file` (deja encode).
///
/// `-c:v copy` : aucune perte ni temps de calcul cote video.
/// `-c:a copy` : le rendu est deja un AAC, pas de double encodage.
/// `-shortest` : l'audio restaure fait parfois quelques dizaines de ms de plus
/// que l'image ; on cale sur la piste video.
pub fn remux(input: &str, audio_file: &str, output: &str) -> Result<MuxReport, String> {
    let ffmpeg = audio::best_ffmpeg();
    let args: Vec<String> = [
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-i",
        input,
        "-i",
        audio_file,
        "-map",
        "0:v:0?",
        "-map",
        "1:a:0",
        "-c:v",
        "copy",
        "-c:a",
        "copy",
        "-shortest",
        "-movflags",
        "+faststart",
        output,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();

    let out = audio::command(&ffmpeg)
        .args(&args)
        .output()
        .map_err(|e| format!("ffmpeg (remux): {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "remux echoue : {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }

    let p = probe::probe(output).map_err(|e| format!("sortie illisible : {e}"))?;
    Ok(MuxReport {
        output: output.to_string(),
        video_copied: p.has_video,
        duration_s: p.duration,
    })
}
