//! Lancement de la pipeline CrispVoice (`enhance.py`) en arrière-plan.
//!
//! Le Python reste la source de vérité : on ne réimplémente rien, on appelle
//! `./enhance` et on parse ses lignes de progression.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::audio;

/// Options envoyées par l'UI. Les noms restent volontairement simples : la
/// conversion en arguments CLI se fait ici, dans un seul endroit.
#[derive(serde::Deserialize, Clone)]
pub struct EnhanceOptions {
    pub input: String,
    pub output: String,
    #[serde(default = "default_preset")]
    pub preset: String,
    #[serde(default)]
    pub denoise_only: bool,
    #[serde(default)]
    pub no_clarity: bool,
    #[serde(default)]
    pub no_blend: bool,
    #[serde(default = "default_threads")]
    pub threads: u32,
    #[serde(default)]
    pub preview: Option<f64>,
}

fn default_preset() -> String {
    "podcast".to_string()
}
fn default_threads() -> u32 {
    4
}

#[derive(Serialize, Clone)]
pub struct Progress {
    pub pct: u8,
    pub eta: String,
    pub chunk: String,
}

#[derive(Serialize, Clone)]
pub struct Done {
    pub output: String,
}

#[derive(Serialize, Clone)]
pub struct Failure {
    pub message: String,
}

/// État partagé : drapeau d'annulation + handle du process courant.
#[derive(Default)]
pub struct RunState {
    pub cancelled: AtomicBool,
    pub child: Mutex<Option<std::process::Child>>,
}

/// Dossier contenant `enhance.py` : variable d'env, sinon `crispvoice/` à côté
/// de l'exe, sinon `./crispvoice`.
pub fn crisp_dir() -> PathBuf {
    if let Ok(v) = std::env::var("AUDIO_DOCTOR_CRISP_DIR") {
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join("crispvoice");
            if p.join("enhance.py").exists() {
                return p;
            }
        }
    }
    PathBuf::from("crispvoice")
}

/// `enhance` est un wrapper shell ; sous Windows on appelle le Python du venv
/// directement, avec le même `nice` qu'emptive le wrapper (noop sous Windows).
fn build_command(opts: &EnhanceOptions) -> Command {
    let dir = crisp_dir();
    let mut cmd = if cfg!(windows) {
        let py = dir.join(".venv").join("Scripts").join("python.exe");
        let mut c = audio::command(&py.to_string_lossy());
        c.arg(dir.join("enhance.py"));
        c
    } else {
        let mut c = audio::command(&dir.join("enhance").to_string_lossy());
        c;
        c
    };

    cmd.arg(&opts.input).arg(&opts.output);
    cmd.arg("--preset").arg(&opts.preset);
    cmd.arg("--threads").arg(opts.threads.to_string());
    if opts.denoise_only {
        cmd.arg("--denoise-only");
    }
    if opts.no_clarity {
        cmd.arg("--no-clarity");
    }
    if opts.no_blend {
        cmd.arg("--no-blend");
    }
    if let Some(p) = opts.preview {
        cmd.arg("--preview").arg(p.to_string());
    }
    cmd
}

/// Extrait le pourcentage et l'ETA d'une ligne `[chunk 3/10]  30% | elapsed … | eta 1m20s | rss …`.
fn parse_progress(line: &str) -> Option<Progress> {
    let pct = line.split('%').next()?.rsplit(' ').next()?.trim().parse::<u8>().ok()?;
    let eta = line
        .split("eta ")
        .nth(1)
        .and_then(|s| s.split('|').next())
        .unwrap_or("")
        .trim()
        .to_string();
    let chunk = line
        .split('[')
        .nth(1)
        .and_then(|s| s.split(']').next())
        .unwrap_or("")
        .trim()
        .to_string();
    Some(Progress { pct, eta, chunk })
}

#[tauri::command]
pub async fn start_enhance(
    app: AppHandle,
    state: State<'_, RunState>,
    opts: EnhanceOptions,
) -> Result<(), String> {
    state.cancelled.store(false, Ordering::SeqCst);

    let app2 = app.clone();
    let threads = opts.threads;

    tauri::async_runtime::spawn_blocking(move || {
        let state = app2.state::<RunState>();
        let mut cmd = build_command(&opts);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = app2.emit(
                    "enhance-error",
                    Failure { message: format!("Impossible de lancer la pipeline : {e}") },
                );
                return;
            }
        };

        // On garde le handle pour pouvoir tuer le process.
        if let Ok(mut guard) = state.child.lock() {
            *guard = Some(child.try_clone().expect("try_clone"));
        }

        let stdout = child.stdout.take().expect("stdout");
        for line in BufReader::new(stdout).lines().flatten() {
            if state.cancelled.load(Ordering::SeqCst) {
                let _ = child.kill();
                let _ = app2.emit("enhance-error", Failure { message: "Annulé".into() });
                return;
            }
            if let Some(p) = parse_progress(&line) {
                let _ = app2.emit("enhance-progress", p);
            }
        }

        let status = child.wait();
        if let Ok(mut guard) = state.child.lock() {
            *guard = None;
        }

        match status {
            Ok(s) if s.success() => {
                let _ = app2.emit("enhance-done", Done { output: opts.output.clone() });
            }
            Ok(_) => {
                let _ = app2.emit(
                    "enhance-error",
                    Failure { message: "La pipeline a échoué (voir les logs)".into() },
                );
            }
            Err(e) => {
                let _ = app2.emit("enhance-error", Failure { message: e.to_string() });
            }
        }
        let _ = threads;
    })
    .await
    .map_err(|e| format!("Tâche interrompue : {e}"))
}

#[tauri::command]
pub fn cancel_enhance(state: State<RunState>) {
    state.cancelled.store(true, Ordering::SeqCst);
    if let Ok(mut guard) = state.child.lock() {
        if let Some(child) = guard.as_mut() {
            let _ = child.kill();
        }
    }
}

/// Vérifie que la pipeline est prête (venv + poids présents).
#[tauri::command]
pub fn check_setup() -> Result<serde_json::Value, String> {
    let dir = crisp_dir();
    let venv = if cfg!(windows) {
        dir.join(".venv").join("Scripts").join("python.exe")
    } else {
        dir.join(".venv").join("bin").join("python")
    };
    let weights = dir.join("models").join("enhancer_stage2");
    Ok(serde_json::json!({
        "dir": dir.to_string_lossy(),
        "venv": venv.exists(),
        "weights": weights.exists(),
        "ready": venv.exists() && weights.exists(),
    }))
}