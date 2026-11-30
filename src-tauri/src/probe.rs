use serde::Serialize;

#[derive(Serialize, Clone)]
pub struct Probe {
    pub path: String,
    pub duration: f64,
    pub has_video: bool,
    pub sample_rate: u32,
    pub channels: u32,
    pub codec: String,
}

/// Métadonnées d'un fichier via ffprobe.
#[tauri::command]
pub fn probe_file(path: String) -> Result<Probe, String> {
    probe(&path)
}

/// Métadonnées d'un fichier via ffprobe.
pub fn probe(path: &str) -> Result<Probe, String> {
    let args = vec![
        "-v".to_string(),
        "quiet".to_string(),
        "-print_format".to_string(),
        "json".to_string(),
        "-show_format".to_string(),
        "-show_streams".to_string(),
        path.to_string(),
    ];
    let out = crate::audio::command(&crate::audio::ffprobe())
        .args(&args)
        .output()
        .map_err(|e| format!("ffprobe: {e}"))?;
    let v: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let duration = v["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.0);
    let streams = v["streams"].as_array().cloned().unwrap_or_default();
    let has_video = streams.iter().any(|s| s["codec_type"] == "video");
    let audio = streams.iter().find(|s| s["codec_type"] == "audio");
    let sample_rate = audio
        .and_then(|s| s["sample_rate"].as_str().and_then(|x| x.parse().ok()))
        .unwrap_or(0);
    let channels = audio
        .and_then(|s| s["channels"].as_u64())
        .unwrap_or(0) as u32;
    let codec = audio
        .and_then(|s| s["codec_name"].as_str())
        .unwrap_or("?")
        .to_string();
    Ok(Probe {
        path: path.to_string(),
        duration,
        has_video,
        sample_rate,
        channels,
        codec,
    })
}