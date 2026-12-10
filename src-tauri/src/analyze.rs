//! Mode headless `--analyze` : rendu + mesures objectives avant/après.
//!
//! Sert deux buts :
//!   * la CI : prouver que la pipeline améliore réellement un extrait de voix
//!     bruité, sans interface ni oreille humaine ;
//!   * le diagnostic utilisateur : un rapport JSON lisible quand un rendu
//!     « a l'air » bon ou mauvais sans qu'on sache pourquoi.
//!
//! Toutes les mesures passent par ffmpeg (EBU R128 via `loudnorm`, crête et
//! RMS via `astats`) : ce sont exactement les outils qu'utilise la pipeline,
//! donc pas de divergence entre la mesure et le rendu.

use std::path::Path;

use serde::Serialize;

use crate::{audio, engine, probe};

/// Mesures d'un fichier audio.
#[derive(Serialize, Clone, Default)]
pub struct Metrics {
    pub duration_s: f64,
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u32,
    /// Une piste video est presente (elle doit survivre au rendu).
    pub has_video: bool,
    /// Loudness intégrée (LUFS, EBU R128).
    pub lufs: Option<f64>,
    pub true_peak_db: Option<f64>,
    /// Plage dynamique de loudness.
    pub lra: Option<f64>,
    pub peak_db: Option<f64>,
    pub rms_db: Option<f64>,
}

#[derive(Serialize)]
pub struct Report {
    pub input: String,
    pub output: String,
    pub preset: String,
    pub preview_s: Option<f64>,
    /// Mode demande : "dfn" (defaut), "denoise" ou "full".
    pub mode: String,
    /// true = etage generatif saute (debrutage seul).
    pub denoise_only: bool,
    /// true = etage de clarte (MossFormer2) saute.
    pub no_clarity: bool,
    pub before: Metrics,
    pub after: Metrics,
    /// Gain de loudness appliqué par le mastering (positif = plus fort).
    pub loudness_gain_db: Option<f64>,
}

/// `ffprobe.json` -> durée / codec / fréquence / canaux.
fn probe_metrics(path: &Path, m: &mut Metrics) {
    if let Ok(p) = probe::probe(&path.to_string_lossy()) {
        m.duration_s = p.duration;
        m.codec = p.codec;
        m.sample_rate = p.sample_rate;
        m.channels = p.channels;
        m.has_video = p.has_video;
    }
}

/// Loudness EBU R128 : `loudnorm` écrit son rapport JSON sur stderr.
fn loudness(ffmpeg: &str, path: &Path, m: &mut Metrics) {
    let args: Vec<String> = [
        "-hide_banner",
        "-nostats",
        "-i",
        &path.to_string_lossy(),
        "-af",
        "loudnorm=print_format=json",
        "-f",
        "null",
        "-",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let err = audio::capture_stderr(ffmpeg, &args);
    // Le rapport est le dernier objet JSON du flux.
    let (Some(start), Some(end)) = (err.rfind('{'), err.rfind('}')) else {
        return;
    };
    if end <= start {
        return;
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&err[start..=end]) {
        let num = |k: &str| {
            v.get(k)
                .and_then(|x| x.as_str())
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|f| f.is_finite())
        };
        m.lufs = num("input_i");
        m.true_peak_db = num("input_tp");
        m.lra = num("input_lra");
    }
}

/// Crête et RMS globaux via `astats` (dernière occurrence = « Overall »).
fn levels(ffmpeg: &str, path: &Path, m: &mut Metrics) {
    let args: Vec<String> = [
        "-hide_banner",
        "-nostats",
        "-i",
        &path.to_string_lossy(),
        "-af",
        "astats=metadata=0:measure_overall=Peak_level+RMS_level",
        "-f",
        "null",
        "-",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let err = audio::capture_stderr(ffmpeg, &args);
    for line in err.lines() {
        if let Some(v) = line.split("Peak level dB:").nth(1) {
            if let Ok(f) = v.trim().parse::<f64>() {
                m.peak_db = Some(f);
            }
        }
        if let Some(v) = line.split("RMS level dB:").nth(1) {
            if let Ok(f) = v.trim().parse::<f64>() {
                m.rms_db = Some(f);
            }
        }
    }
}

fn measure(ffmpeg: &str, path: &Path) -> Metrics {
    let mut m = Metrics::default();
    probe_metrics(path, &mut m);
    loudness(ffmpeg, path, &mut m);
    levels(ffmpeg, path, &mut m);
    m
}

/// Chemin de sortie par défaut : `<nom>_studio.<ext>` à côté de l'entrée.
/// Une entrée vidéo garde son extension : l'image doit revenir avec le son.
fn default_output(input: &Path) -> String {
    let stem = input.file_stem().unwrap_or_default().to_string_lossy();
    let ext = if crate::mux::is_video_container(&input.to_string_lossy()) {
        input
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("mp4")
            .to_string()
    } else {
        "mp3".to_string()
    };
    input
        .with_file_name(format!("{stem}_studio.{ext}"))
        .to_string_lossy()
        .to_string()
}

/// Rend `input` puis mesure avant/après. Le rendu passe par le même chemin
/// que l'UI (`engine::render_headless`), donc c'est bien la vraie pipeline
/// qui est testée ici.
pub fn run(
    input: &str,
    output: Option<&str>,
    preset: Option<&str>,
    preview: Option<f64>,
    denoise_only: bool,
    no_clarity: bool,
    mode: Option<&str>,
) -> Result<Report, String> {
    let input_path = Path::new(input);
    if !input_path.exists() {
        return Err(format!("fichier introuvable : {input}"));
    }
    let out = output
        .map(|s| s.to_string())
        .unwrap_or_else(|| default_output(input_path));

    let ffmpeg = audio::best_ffmpeg();
    let preset = preset.unwrap_or("podcast").to_string();

    let before = measure(&ffmpeg, input_path);
    if mode.unwrap_or("dfn") == "dfn" {
        engine::render_dfn(
            input,
            &out,
            engine::DEFAULT_ENGINE,
            engine::DEFAULT_DENOISE,
            engine::DEFAULT_DENSITY,
            engine::DEFAULT_EQ,
            preview,
            &|pct, stage| {
            eprintln!("[{pct:3}%] {stage}");
        })?;
    } else {
        engine::render_output(input, &out, Some(&preset), preview, denoise_only, no_clarity)?;
    }

    let out_path = Path::new(&out);
    if !out_path.exists() {
        return Err(format!("le rendu n'a produit aucun fichier : {out}"));
    }
    let after = measure(&ffmpeg, out_path);

    let loudness_gain_db = match (before.lufs, after.lufs) {
        (Some(a), Some(b)) => Some(round1(b - a)),
        _ => None,
    };

    Ok(Report {
        input: input.to_string(),
        output: out,
        preset,
        preview_s: preview,
        mode: mode.unwrap_or("dfn").to_string(),
        denoise_only,
        no_clarity,
        before,
        after,
        loudness_gain_db,
    })
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}
