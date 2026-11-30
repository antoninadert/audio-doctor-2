//! Détection de l'environnement CrispVoice.
//!
//! Le wrapper ne remplace pas la pipeline : il vérifie que tout est en place
//! (Python local, modèle, ffmpeg) et remonte un état lisible à l'UI.

use serde::Serialize;
use std::path::Path;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// URL du dépôt, utilisée par l'installation intégrée.
pub const REPO_URL: &str = "https://github.com/Francium-Tech/CrispVoice.git";

#[derive(Serialize, Clone)]
pub struct Environment {
    /// Racine du clone CrispVoice.
    pub root: String,
    /// Le dossier existe.
    pub root_exists: bool,
    /// `enhance` (le lanceur) est présent.
    pub launcher: bool,
    /// L'interpréteur Python local existe.
    pub python: bool,
    /// Les poids du modèle sont téléchargés.
    pub model_ready: bool,
    /// ffmpeg est utilisable (via imageio-ffmpeg dans le venv).
    pub ffmpeg_ready: bool,
    /// Le stub `deepspeed` est importable dans le venv.
    ///
    /// `resemble_enhance` importe deepspeed (dependance d'entrainement) au
    /// chargement du modele. Le vrai paquet exige un compilateur : on installe
    /// a la place un stub d'inference. S'il manque, le rendu echoue juste
    /// apres le chargement du modele — d'ou ce drapeau explicite.
    pub deepspeed_stub: bool,
    /// Le modele DeepFilterNet est en cache (blend disponible).
    ///
    /// Sans lui, `dfn_denoise` renvoie un chemin mort, le blend est saute et la
    /// sortie est 100 % regeneree par le modele de diffusion : la voix derive et
    /// les mots peuvent devenir du charabia plausible.
    pub dfn_ready: bool,
    /// `git` est disponible (requis pour l'installation).
    pub git_ready: bool,
    /// `bash` est disponible (requis pour setup.sh sous Windows).
    pub bash_ready: bool,
    /// Message d'aide si quelque chose manque.
    pub hint: String,
}

fn cmd_no_window(program: &str) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

fn has(program: &str) -> bool {
    cmd_no_window(program)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Vrai si ce bout de Python s'execute sans erreur dans l'interpreteur donne.
/// Sert aux verifications qui ne sont fiables que par execution (un shim
/// present sur disque peut etre du code mort).
fn py_ok(py: &Path, code: &str) -> bool {
    cmd_no_window(&py.to_string_lossy())
        .args(["-c", code])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Racine du projet CrispVoice.
///
/// Ordre de résolution :
/// 1. `CRISPVOICE_HOME` (usage portable / tests)
/// 2. `CrispVoice/` à côté de l'exe s'il existe déjà
/// 3. `CrispVoice/` dans le dossier de travail courant (créé par l'install)
pub fn root() -> std::path::PathBuf {
    if let Ok(v) = std::env::var("CRISPVOICE_HOME") {
        if !v.is_empty() {
            return std::path::PathBuf::from(v);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let bundled = dir.join("CrispVoice");
            if bundled.join("enhance.py").exists() {
                return bundled;
            }
        }
    }
    std::path::PathBuf::from("CrispVoice")
}

#[tauri::command]
pub fn check_env() -> Environment {
    check_environment()
}

pub fn check_environment() -> Environment {
    let root = root();
    let root_exists = root.exists();
    let launcher = root.join("enhance").exists() || root.join("enhance.py").exists();
    let python = root.join(".venv").join("bin").join("python").exists()
        || root.join(".venv").join("Scripts").join("python.exe").exists();
    let model_ready = root.join("models").join("enhancer_stage2").exists();
    let git_ready = has("git");
    let bash_ready = has("bash");

    // ffmpeg : imageio-ffmpeg est embarqué dans le venv CrispVoice.
    let venv_py = if root.join(".venv").join("bin").join("python").exists() {
        Some(root.join(".venv").join("bin").join("python"))
    } else if root.join(".venv").join("Scripts").join("python.exe").exists() {
        Some(root.join(".venv").join("Scripts").join("python.exe"))
    } else {
        None
    };

    let ffmpeg_ready = venv_py
        .as_ref()
        .map(|py| py_ok(py, "import imageio_ffmpeg;imageio_ffmpeg.get_ffmpeg_exe()"))
        .unwrap_or(false);

    // Un vrai deepspeed exige un compilateur : on veut le stub, et on veut
    // qu'il s'importe (pas seulement qu'il existe sur disque).
    let deepspeed_stub = venv_py
        .as_ref()
        .map(|py| py_ok(py, "import deepspeed;assert deepspeed.__version__.endswith('stub')"))
        .unwrap_or(false);

    // Blend : le modele DeepFilterNet est telecharge par le binaire au premier
    // lancement. Absent, la sortie devient 100 % regeneree.
    let dfn_ready = crate::installer::dfn_model_ready(&root);

    let hint = if !root_exists {
        "CrispVoice absent : clique sur « Installer CrispVoice » pour le télécharger.".to_string()
    } else if !launcher {
        "Dossier CrispVoice incomplet. Relance l'installation.".to_string()
    } else if !python {
        "Environnement Python absent. Lance ./setup.sh dans le dossier CrispVoice.".to_string()
    } else if !model_ready {
        "Poids du modèle absents. Télécharge-les (~900 Mo) via ./setup.sh.".to_string()
    } else if !ffmpeg_ready {
        "ffmpeg indisponible dans le venv. Relance ./setup.sh.".to_string()
    } else if !deepspeed_stub {
        "Patch deepspeed absent : il est reposé au prochain rendu.".to_string()
    } else if !dfn_ready {
        "Blend DeepFilterNet indisponible (modèle non téléchargé) : la sortie sera 100 % régénérée et la voix peut dériver. Relance l'installation.".to_string()
    } else {
        "Prêt.".to_string()
    };

    Environment {
        root: root.to_string_lossy().to_string(),
        root_exists,
        launcher,
        python,
        model_ready,
        ffmpeg_ready,
        deepspeed_stub,
        dfn_ready,
        git_ready,
        bash_ready,
        hint,
    }
}

/// Racine pour l'installation : tolère un dossier absent (il sera créé).
pub fn root_for_setup() -> std::path::PathBuf {
    root()
}

/// Vérifie que le clone est utilisable (dossier + enhance.py).
pub fn require_root() -> Result<std::path::PathBuf, String> {
    let r = root();
    if !r.exists() {
        return Err(format!("Dossier CrispVoice introuvable : {}", r.display()));
    }
    if !r.join("enhance.py").exists() {
        return Err("enhance.py absent du dossier CrispVoice.".into());
    }
    Ok(r)
}

#[allow(dead_code)]
fn is_file(p: &Path) -> bool {
    p.is_file()
}