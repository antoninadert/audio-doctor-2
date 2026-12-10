use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::env;
use crate::AppState;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Délai sans aucune sortie du moteur avant de considérer qu'il est bloqué.
/// Le clarity front-end (MossFormer2) n'imprime rien pendant plusieurs minutes.
const STALL_LIMIT: Duration = Duration::from_secs(900);

#[derive(serde::Deserialize, Clone)]
pub struct EnhanceRequest {
    pub input: String,
    pub output: String,
    pub preset: Option<String>,
    pub preview: Option<f64>,
    /// Saute l'etage generatif (diffusion) : on garde la vraie voix, on ne fait
    /// que debruiter. Seul mode sur pour une langue non anglaise.
    #[serde(default)]
    pub denoise_only: bool,
    /// Saute l'etage de clarte (MossFormer2). Modele de restauration : il
    /// ameliore l'intelligibilite mais peut lisser le timbre.
    #[serde(default)]
    pub no_clarity: bool,
}

#[derive(Serialize, Clone)]
pub struct Progress {
    pub pct: u8,
    pub stage: String,
    pub line: String,
}

#[derive(Serialize, Clone)]
pub struct Done {
    pub output: String,
}

/// Ecrit le wrapper Python (shims + lancement d'enhance.py).
fn write_wrapper(path: &std::path::Path) -> Result<(), String> {
    let body = r#"import os
import runpy
import subprocess
import sys
import types

# 1. `resource` is Unix-only: inject a no-op so `import resource` succeeds.
if "resource" not in sys.modules:
    _m = types.ModuleType("resource")

    class _U:
        ru_maxrss = 0

    _m.getrusage = lambda who: _U()
    _m.RUSAGE_SELF = 0
    sys.modules["resource"] = _m

# 2. Optional stages (clarity front-end, DeepFilterNet blend) can fail on a
#    partial install. enhance.py uses check=True, which aborts the whole run.
#    We tolerate failures for those two helpers so the rest of the chain runs.
_orig_run = subprocess.run


def _tolerant_run(cmd, *a, **kw):
    try:
        return _orig_run(cmd, *a, **kw)
    except subprocess.CalledProcessError as e:
        argv = cmd if isinstance(cmd, (list, tuple)) else []
        joined = " ".join(str(x) for x in argv).lower()
        if "deepfilter" in joined or "cv_runner" in joined:
            print(
                "note: optional stage failed (%s), continuing without it"
                % os.path.basename(str(argv[0])) if argv else "note: optional stage failed",
                flush=True,
            )
            return subprocess.CompletedProcess(argv, 0)
        raise


subprocess.run = _tolerant_run

_here = os.path.dirname(os.path.abspath(__file__))
sys.argv = [os.path.join(_here, "enhance.py")] + sys.argv[1:]
runpy.run_path(sys.argv[0], run_name="__main__")
"#;
    std::fs::write(path, body).map_err(|e| format!("ecriture wrapper : {e}"))
}

fn apply_no_window(c: &mut std::process::Command) {
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW);
    #[cfg(not(windows))]
    let _ = c;
}

fn build_command(req: &EnhanceRequest) -> Result<std::process::Command, String> {
    use std::process::Command;

    let root = env::require_root()?;

    // Sous Windows, on invoque le Python du venv directement : le lanceur
    // `enhance` est un script shell POSIX, inutilisable tel quel.
    // Le wrapper injecte les shims manquants (resource) avant enhance.py.
    // On le (re)cree ici si besoin : ainsi le rendu fonctionne meme si
    // l'installation n'a pas eu le temps de l'ecrire.
    // Correctifs appliques a CHAQUE rendu, pas seulement a l'installation :
    // ainsi un utilisateur qui ne relance pas le setup beneficie quand meme des
    // derniers correctifs (chemins Windows, deepspeed, resource, blend).
    crate::installer::patch_enhance_py(&root)?;
    crate::installer::fix_hparams_yaml(&root)?;
    crate::installer::write_deepspeed_stub(&root)?;
    crate::installer::write_resource_shim(&root)?;
    crate::installer::patch_dfn_utils(&root)?;

    // Toujours reecrire : le contenu du wrapper evolue avec les correctifs.
    let wrapper = root.join("_hermes_run.py");
    write_wrapper(&wrapper)?;

    // On appelle toujours le Python du venv avec le wrapper : le lanceur
    // `enhance` est un script shell qui peut perdre son bit +x (clone, copie,
    // montage 9p) et n'existe pas sous Windows.
    let py = if cfg!(windows) {
        root.join(".venv").join("Scripts").join("python.exe")
    } else {
        root.join(".venv").join("bin").join("python")
    };
    if !py.exists() {
        return Err("Python local absent (relance l'installation).".into());
    }
    let mut cmd = Command::new(py);
    apply_no_window(&mut cmd);
    cmd.arg(&wrapper);

    cmd.arg(&req.input).arg(&req.output);
    // Force le device CPU : `auto` n'est pas un device torch et la version
    // publiee le passe brut a load_enhancer (RuntimeError). On ne depend plus
    // d'un correctif applique a enhance.py.
    cmd.arg("--device").arg("cpu");
    if let Some(p) = &req.preset {
        cmd.arg("--preset").arg(p);
    }
    if let Some(sec) = req.preview {
        if sec > 0.0 {
            cmd.arg("--preview").arg(format!("{sec}"));
        }
    }
    if req.denoise_only {
        cmd.arg("--denoise-only");
    }
    if req.no_clarity {
        cmd.arg("--no-clarity");
    }
    let n = thread_budget();
    cmd.arg("--threads").arg(n.to_string());
    cap_threads(&mut cmd, n);
    with_gate(&mut cmd, &req.input);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    Ok(cmd)
}

/// Déduit un pourcentage et une étape lisibles de la sortie du moteur.
fn interpret(line: &str) -> Option<(u8, String)> {
    if let Some(rest) = line.strip_prefix("[chunk ") {
        let head = rest.split(']').next().unwrap_or("");
        let pct = head
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.strip_suffix('%'))
            .and_then(|s| s.parse::<u8>().ok());
        return pct.map(|p| (p.min(99), format!("Chunk {head}")));
    }
    if line.starts_with("clarity front-end") {
        return Some((2, "Clarté (MossFormer2)".into()));
    }
    if line.starts_with("loading model") {
        return Some((5, "Chargement du modèle".into()));
    }
    if line.starts_with("model loaded") {
        return Some((8, "Modèle chargé".into()));
    }
    if line.starts_with("blending") {
        return Some((92, "Mélange de texture".into()));
    }
    if line.starts_with("wrote:") {
        return Some((100, "Terminé".into()));
    }
    None
}

#[tauri::command]
pub async fn enhance(
    app: AppHandle,
    state: State<'_, AppState>,
    input: String,
    output: String,
    denoise_level: Option<String>,
    density: Option<String>,
    engine: Option<String>,
    eq: Option<String>,
    preview: Option<f64>,
    denoise_only: Option<bool>,
    no_clarity: Option<bool>,
    mode: Option<String>,
) -> Result<String, String> {
    // Mode par defaut : DeepFilterNet seul (aucun modele generatif, ~2 s/fichier).
    if mode.as_deref().unwrap_or("dfn") == "dfn" {
        let app3 = app.clone();
        let final_out = output.clone();
        let denoise = denoise_level.unwrap_or_else(|| DEFAULT_DENOISE.to_string());
        let density = density.unwrap_or_else(|| DEFAULT_DENSITY.to_string());
        let engine = engine.unwrap_or_else(|| DEFAULT_ENGINE.to_string());
        let eq = eq.unwrap_or_else(|| DEFAULT_EQ.to_string());
        return tauri::async_runtime::spawn_blocking(move || {
            let _ = app3.emit(
                "enhance-progress",
                Progress {
                    pct: 2,
                    stage: "DeepFilterNet".into(),
                    line: "[mode] débruitage DeepFilterNet — aucun modèle génératif".into(),
                },
            );
            let prog = |pct: u8, stage: &str| {
                let _ = app3.emit(
                    "enhance-progress",
                    Progress {
                        pct,
                        stage: stage.to_string(),
                        line: format!("[{pct:3}%] {stage}"),
                    },
                );
            };
            let r = render_dfn(&input, &final_out, &engine, &denoise, &density, &eq, preview, &prog);
            match &r {
                Ok(_) => {
                    let _ = app3.emit("enhance-done", Done { output: final_out.clone() });
                }
                Err(e) => {
                    let _ = app3.emit("enhance-error", e.clone());
                }
            }
            r
        })
        .await
        .map_err(|e| format!("Tâche interrompue : {e}"))?;
    }

    // Une cible video (mp4/mkv/mov...) n'est pas un format audio : le pipeline
    // ecrit un AAC temporaire, puis on remuxe par-dessus. Sinon la video de
    // l'utilisateur serait perdue (et le MP4 illisible).
    let final_output = output.clone();
    let mux_needed = crate::mux::is_video_container(&final_output);
    let audio_output = if mux_needed {
        format!("{final_output}.audio.m4a")
    } else {
        final_output.clone()
    };
    let req = EnhanceRequest {
        input,
        output: audio_output.clone(),
        // Le chemin génératif garde son preset de mastering ; le mode par
        // défaut (DFN) n'en utilise plus, la coloration est mesurée et fixe.
        preset: Some("podcast".to_string()),
        preview,
        denoise_only: denoise_only.unwrap_or(false),
        no_clarity: no_clarity.unwrap_or(false),
    };
    state.cancelled.store(false, Ordering::SeqCst);

    // Trace explicite du mode : sans elle, le journal ne permet pas de savoir
    // si le drapeau est bien arrive jusqu'au moteur (les deux modes affichent
    // « blending in denoised original »).
    let _ = app.emit(
        "enhance-progress",
        Progress {
            pct: 0,
            stage: String::new(),
            line: format!(
                "[mode] {} · clarté {} · preset {} · gate {:.4}",
                if req.denoise_only {
                    "débruitage seul — aucune re-synthèse"
                } else {
                    "restauration complète — re-synthèse IA"
                },
                if req.no_clarity { "désactivée" } else { "activée" },
                req.preset.clone().unwrap_or_else(|| "chaud".into()),
                gate_threshold(&req.input).unwrap_or(0.035),
            ),
        },
    );

    let app2 = app.clone();
    let final_for_task = final_output.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Meme gain d'entree que le CLI : un fichier tres faible fait halluciner
        // l'etage generatif (mesure : 40 % des mots changes a -39 LUFS).
        let (model_input, norm_tmp) = prepare_input(&req.input);
        let req_model = EnhanceRequest { input: model_input, ..req.clone() };
        let mut child = build_command(&req_model)?
            .spawn()
            .map_err(|e| format!("Impossible de lancer CrispVoice : {e}"))?;

        let stdout = child.stdout.take().ok_or("pas de stdout")?;
        let stderr = child.stderr.take().ok_or("pas de stderr")?;

        // stderr est remonté dans le journal : le moteur y écrit ses erreurs.
        let app_err = app2.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().flatten() {
                let _ = app_err.emit(
                    "enhance-progress",
                    Progress { pct: 0, stage: "Moteur".into(), line },
                );
            }
        });

        // Drapeau réellement partagé avec `cancel_enhance` (via AppState).
        let flag = app2.state::<AppState>().cancelled.clone();

        // Lecture du stdout dans un thread + recv_timeout : permet de détecter un
        // moteur muet (clarity) et de ne pas rester bloqué à 2 % indéfiniment.
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if tx.send(line.unwrap_or_default()).is_err() {
                    break;
                }
            }
        });

        loop {
            match rx.recv_timeout(STALL_LIMIT) {
                Ok(l) => {
                    if flag.load(Ordering::SeqCst) {
                        let _ = child.kill();
                        return Err("Annulé".into());
                    }
                    if l.is_empty() {
                        continue;
                    }
                    if let Some((pct, stage)) = interpret(&l) {
                        let _ = app2.emit("enhance-progress", Progress { pct, stage, line: l });
                    } else {
                        let _ = app2.emit(
                            "enhance-progress",
                            Progress { pct: 0, stage: String::new(), line: l },
                        );
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let _ = child.kill();
                    return Err(format!(
                        "Le moteur n'a rien produit pendant {} min (blocage probable du \
                         clarity front-end). Réessaie avec un aperçu court.",
                        STALL_LIMIT.as_secs() / 60
                    ));
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }

        let status = child.wait().map_err(|e| e.to_string())?;
        if let Some(t) = norm_tmp {
            let _ = std::fs::remove_file(t);
        }
        if status.success() {
            let out = if mux_needed {
                match crate::mux::remux(&req.input, &req.output, &final_for_task) {
                    Ok(_) => {
                        let _ = std::fs::remove_file(&req.output);
                        final_for_task.clone()
                    }
                    Err(e) => {
                        let _ = std::fs::remove_file(&req.output);
                        return Err(format!("remux vers {final_for_task} : {e}"));
                    }
                }
            } else {
                final_for_task.clone()
            };
            let _ = app2.emit("enhance-done", Done { output: out.clone() });
            Ok(out)
        } else {
            if mux_needed {
                let _ = std::fs::remove_file(&req.output);
            }
            Err("CrispVoice a échoué (voir le journal).".into())
        }
    })
    .await
    .map_err(|e| format!("Tâche interrompue : {e}"))?
}





/// Budget CPU : 60 % des coeurs, jamais moins de 1.
///
/// Sur une machine a 8 coeurs -> 4 threads. Applique aux etages neuronaux
/// (torch respecte OMP_NUM_THREADS a l'import) et a ffmpeg.
fn thread_budget() -> usize {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    ((cores * 6) / 10).max(1)
}

/// Plafonne les threads des bibliotheques de calcul d'un processus enfant.
fn cap_threads(cmd: &mut std::process::Command, n: usize) {
    for var in [
        "OMP_NUM_THREADS",
        "MKL_NUM_THREADS",
        "OPENBLAS_NUM_THREADS",
        "VECLIB_MAXIMUM_THREADS",
        "NUMEXPR_NUM_THREADS",
    ] {
        cmd.env(var, n.to_string());
    }
}


/// Fait avancer la barre a l'interieur d'une etape longue.
///
/// Le pourcentage monte vers `to` avec une asymptote (1 - exp(-t/tau)) : il
/// progresse franchement au debut puis ralentit, sans jamais depasser l'etape
/// suivante. La valeur exacte est posee par l'appelant a la fin du travail.
fn with_ticker<F, R>(progress: &F, from: u8, to: u8, label: &str, work: impl FnOnce() -> R) -> R
where
    F: Fn(u8, &str) + Sync + ?Sized,
{
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let start = std::time::Instant::now();
            let tau = 2.5f64; // secondes : 63 % du chemin en 2,5 s
            while !stop.load(AtomicOrdering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(400));
                if stop.load(AtomicOrdering::Relaxed) {
                    break;
                }
                let t = start.elapsed().as_secs_f64();
                let frac = 1.0 - (-t / tau).exp();
                let raw = from as f64 + (to as f64 - from as f64) * frac;
                let pct = (raw as u8).min(to.saturating_sub(1)).max(from);
                progress(pct, label);
            }
        });
        let r = work();
        stop.store(true, AtomicOrdering::Relaxed);
        r
    })
}

/// Limite d'atténuation du masque, en dB, selon le cran choisi dans l'UI.
///
/// 30 dB (équilibré) garde ~3 % de bruit résiduel ; 100 dB (= aucune limite)
/// met les silences au silence numérique et fait perdre aux mots leur souffle.
pub const DEFAULT_DENOISE: &str = "max";
/// Densité validée à l'écoute sur un enregistrement réel.
pub const DEFAULT_DENSITY: &str = "aucune";

/// Moteur de débruitage.
///
/// `dfn2` (défaut) : DeepFilterNet2 via le binaire Python du venv — le moteur
/// historique. Mesuré sur un enregistrement réel : il laisse un fond de pièce
/// qui respire pendant les pauses (−93,8 dBFS, variation 3,6 dB).
/// `dfn3` : DeepFilterNet3 embarqué dans la crate `deep-filter-rt`, 13× moins de
/// mémoire et 8× moins de CPU — mais il coupe les silences au silence
/// numérique (−240 dBFS, variation 0 dB), ce qui s'entend comme un
/// portillonnage autour de chaque mot.
pub const DEFAULT_ENGINE: &str = "dfn2";

/// Coloration appliquée après le débruitage.
///
/// `ancienne` (défaut) : le preset « chaud » historique (+1,2 dB à 180 Hz,
/// +1,5 dB à 3 kHz), celui de l'exe de référence.
/// `mesuree` : l'inverse du dégât spectral mesuré de DeepFilterNet (−3 dB à
/// 420 Hz, +3,5 dB à 3,5 kHz, +2 dB à 9 et 12 kHz).
pub const DEFAULT_EQ: &str = "ancienne";

fn eq_chain(kind: &str) -> &'static str {
    match kind {
        "mesuree" => DFN_EQ,
        _ => "highpass=f=70,equalizer=f=180:t=q:w=1.0:g=1.2,equalizer=f=3000:t=q:w=1.0:g=1.5",
    }
}

fn atten_lim_db(level: &str) -> f32 {
    match level {
        "leger" => 15.0,
        // 40 dB est le dernier cran avant la falaise : à 60 dB le masque met
        // déjà les silences au silence numérique, exactement comme à 100.
        // Mesuré : silence 40 dB = -85 dBFS (variation 9,9 dB), 60 dB = -240
        // dBFS (variation 0). 60 et 100 sont donc indiscernables et 40 est le
        // seul réglage « fort » qui garde un fond.
        "fort" => 40.0,
        // 100 dB = aucune limite d'atténuation : c'est le comportement
        // historique de la pipeline Python, et le seul cran qui étouffe un
        // fond continu sur un enregistrement long.
        "max" => 100.0,
        _ => 30.0,
    }
}

/// Chemin du binaire DeepFilterNet dans son venv.
fn dfn_bin(root: &Path) -> Result<PathBuf, String> {
    let candidate = if cfg!(windows) {
        root.join(".venv-dfn").join("Scripts").join("deepFilter.exe")
    } else {
        root.join(".venv-dfn").join("bin").join("deepFilter")
    };
    if candidate.exists() {
        Ok(candidate)
    } else {
        Err("DeepFilterNet2 absent (relance l'installation).".to_string())
    }
}

/// Débruitage par le binaire Python (DeepFilterNet2) : le moteur historique.
///
/// Il écrit sa sortie à côté de l'entrée, dans un fichier nommé d'après le
/// checkpoint qu'il choisit — d'où la recherche par motif plutôt qu'un nom fixe.
fn dfn_enhance_python(
    root: &Path,
    in_wav: &Path,
    atten_db: f32,
    progress: &(dyn Fn(u8, &str) + Sync),
) -> Result<PathBuf, String> {
    let bin = dfn_bin(root)?;
    let dir = in_wav.parent().ok_or("chemin d'entrée invalide")?;
    let mut cmd = crate::audio::command(&bin.to_string_lossy());
    cap_threads(&mut cmd, thread_budget());
    let out = with_ticker(progress, 12, 68, "DeepFilterNet (débruitage)", || {
        cmd.arg(in_wav)
            .arg("-o")
            .arg(dir)
            .arg("-a")
            .arg(format!("{atten_db:.0}"))
            .env("XDG_CACHE_HOME", root.join("models").join("dfn-cache"))
            .output()
    })
    .map_err(|e| format!("DeepFilterNet ne démarre pas : {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "DeepFilterNet : {}",
            err.lines().last().unwrap_or("échec").trim()
        ));
    }
    let stem = in_wav.file_stem().and_then(|s| s.to_str()).unwrap_or("in48");
    let mut produced: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with(stem) && n.contains("DeepFilterNet"))
                .unwrap_or(false)
        })
        .collect();
    produced.sort();
    produced.pop().ok_or_else(|| "DeepFilterNet n'a produit aucun fichier".to_string())
}

/// Débruitage DeepFilterNet3 dans le processus : le modèle est embarqué dans la
/// crate `deep-filter-rt`, il n'y a donc ni Python, ni venv, ni torch.
///
/// Mesuré sur 40 s d'audio : 49 Mo de pic mémoire et 3,0 s de CPU, contre
/// 657 Mo et 25,8 s pour le script Python — et la sortie corrèle à 0,996 avec
/// la sienne.
fn dfn_enhance(in_wav: &Path, out_wav: &Path, atten_db: f32) -> Result<(), String> {
    use hound::{SampleFormat, WavSpec, WavWriter};
    use ndarray::Array2;

    let mut df = deep_filter_rt::tract::DfTract::default();
    df.set_atten_lim(atten_db);
    let (hop, ch) = (df.hop_size, df.ch);
    let spec = hound::WavReader::open(in_wav)
        .map_err(|e| format!("lecture {} : {e}", in_wav.display()))?
        .spec();
    if spec.channels != 1 || spec.sample_rate != 48000 {
        return Err(format!(
            "DeepFilterNet attend 48 kHz mono, reçu {} Hz {} canal(aux)",
            spec.sample_rate, spec.channels
        ));
    }
    let mut r = hound::WavReader::open(in_wav).map_err(|e| e.to_string())?;
    // Le modèle retarde sa sortie de `delay` échantillons (1440 = 30 ms,
    // mesuré en mode passe-plat) : on jette ces échantillons en tête et on
    // prolonge l'entrée d'autant pour ne pas tronquer la fin.
    let delay = df.delay();
    let mut s: Vec<f32> = r.samples::<i16>().map(|x| x.unwrap_or(0) as f32 / 32768.0).collect();
    // Longueur exacte a restituer : un rendu plus long que l'entree decale la
    // piste audio de la video et fait echouer le scoring (masque de reference).
    let total = s.len();
    s.resize(total + hop + delay, 0.0);

    let mut out: Vec<f32> = Vec::with_capacity(s.len());
    let mut i = 0;
    while i + hop <= s.len() {
        let mut noisy = Array2::<f32>::zeros((ch, hop));
        for k in 0..hop {
            noisy[[0, k]] = s[i + k];
        }
        let mut enh = Array2::<f32>::zeros((ch, hop));
        df.process(noisy.view(), enh.view_mut())
            .map_err(|e| format!("DeepFilterNet : {e}"))?;
        for k in 0..hop {
            out.push(enh[[0, k]]);
        }
        i += hop;
    }

    let mut w = WavWriter::create(
        out_wav,
        WavSpec { channels: 1, sample_rate: 48000, bits_per_sample: 16, sample_format: SampleFormat::Int },
    )
    .map_err(|e| format!("écriture {} : {e}", out_wav.display()))?;
    let mut written = 0usize;
    for v in out[delay.min(out.len())..].iter().take(total) {
        w.write_sample((v.clamp(-1.0, 1.0) * 32767.0) as i16)
            .map_err(|e| e.to_string())?;
        written += 1;
    }
    while written < total {
        w.write_sample(0i16).map_err(|e| e.to_string())?;
        written += 1;
    }
    w.finalize().map_err(|e| e.to_string())?;
    Ok(())
}

/// Chaine de finition du mode DFN. Aucun etage generatif, aucune coupe d'aigu
/// (mesure : les coupes rendaient la voix sourde), aucun de-esseur (il produisait
/// des trainees metalliques sur les bruits large bande).
const DFN_EQ: &str = concat!(
    "highpass=f=70,",
    "equalizer=f=420:t=q:w=1.0:g=-3.0,",
    "equalizer=f=3500:t=q:w=1.2:g=3.5,",
    "equalizer=f=9000:t=q:w=1.0:g=2.0,",
    "treble=g=2.0:f=12000"
);

const DFN_TAIL: &str = "alimiter=limit=0.95:level=false,loudnorm=I=-19:TP=-1.5:LRA=18";

/// Compression du médium seul (400–4 000 Hz), pour la « densité ».
///
/// Mesuré sur un enregistrement réel : clarté +263 Hz, dynamique 6,8 → 7,1 et
/// **parole intacte** (18,4 % d'écart ASR = le plancher de mesure). Graves,
/// aigus et silences ne sont pas touchés.
fn density_stage(density: &str) -> Option<&'static str> {
    match density {
        "legere" => Some(
            "[mid]acompressor=threshold=-20dB:ratio=1.3:attack=15:release=250:makeup=1[cm]",
        ),
        "marquee" => Some(
            "[mid]acompressor=threshold=-24dB:ratio=2.0:attack=10:release=200:makeup=1[cm]",
        ),
        _ => None,
    }
}

fn dfn_chain(eq: &str) -> String {
    format!("{},{}", eq_chain(eq), DFN_TAIL)
}

/// Rendu par DeepFilterNet seul : le mode par defaut.
///
/// Mesure sur les enregistrements reels : meme reduction de bruit que la
/// pipeline generative (ecart parole/bruit 27,6 dB) sans aucune re-synthese,
/// donc les mots ne peuvent pas etre inventes. 1,9 s pour 40 s d'audio, contre
/// 4 min pour la diffusion — et aucun modele Python n'est charge.
pub fn render_dfn(
    input: &str,
    output: &str,
    engine: &str,
    denoise: &str,
    density: &str,
    eq: &str,
    preview: Option<f64>,
    progress: &(dyn Fn(u8, &str) + Sync),
) -> Result<String, String> {
    let root = env::require_root()?;
    let ffmpeg = crate::audio::best_ffmpeg();
    let tmp = std::env::temp_dir().join(format!("ad2_dfn_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;

    let finish = |res: Result<String, String>| {
        let _ = std::fs::remove_dir_all(&tmp);
        res
    };

    let threads = thread_budget();
    // 1. Gain d'entree : les modeles et le masque attendent -23 LUFS.
    progress(3, "Normalisation du niveau");
    let norm = tmp.join("in48.wav");
    let mut a: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into(), "-y".into()];
    a.extend(["-i".to_string(), input.to_string()]);
    if let Some(sec) = preview {
        if sec > 0.0 {
            a.extend(["-t".to_string(), format!("{sec}")]);
        }
    }
    a.extend(
        ["-af", "loudnorm=I=-23:TP=-2:LRA=11", "-ac", "1", "-ar", "48000", "-c:a", "pcm_s16le"]
            .iter()
            .map(|x| x.to_string()),
    );
    a.push(norm.to_string_lossy().to_string());
    let o = with_ticker(progress, 3, 12, "Normalisation du niveau", || {
        crate::audio::command(&ffmpeg).args(&a).output()
    })
    .map_err(|e| e.to_string())?;
    if !o.status.success() {
        return finish(Err(format!("normalisation : {}", String::from_utf8_lossy(&o.stderr).trim())));
    }

    // 2. Debruitage DeepFilterNet3, en processus.
    let atten = atten_lim_db(denoise);
    let dfn_out = if engine == "dfn3" {
        let out = tmp.join("dfn3.wav");
        with_ticker(progress, 12, 68, "DeepFilterNet3 (Rust)", || {
            dfn_enhance(&norm, &out, atten)
        })?;
        out
    } else {
        // Le binaire Python écrit sa sortie à côté de son entrée.
        dfn_enhance_python(&root, &norm, atten, progress)?
    };

    // 3. Finition + encodage (ou mux si la cible est un conteneur video).
    progress(70, "Finition (EQ, limiteur, loudness)");
    let mux_needed = crate::mux::is_video_container(output);
    let audio_target = if mux_needed {
        tmp.join("post.m4a").to_string_lossy().to_string()
    } else {
        output.to_string()
    };
    let mut a: Vec<String> = vec![
        "-hide_banner".into(), "-loglevel".into(), "error".into(), "-y".into(),
        "-i".into(), dfn_out.to_string_lossy().to_string(),
    ];
    match density_stage(density) {
        None => a.extend(["-af".into(), dfn_chain(eq)]),
        Some(comp) => a.extend([
            "-filter_complex".into(),
            format!(
                "[0:a]acrossover=split=400 4000:order=1[lo][mid][hi];{comp};\
                 [lo][cm][hi]amix=inputs=3:normalize=0[mix];\
                 [mix]{},{DFN_TAIL}[out]", eq_chain(eq)
            ),
            "-map".into(), "[out]".into(),
        ]),
    }
    a.extend(["-ac".into(), "1".into(), "-ar".into(), "44100".into(), "-threads".into(), threads.to_string()]);
    if audio_target.to_lowercase().ends_with(".mp3") {
        a.extend(["-c:a".into(), "libmp3lame".into(), "-b:a".into(), "192k".into()]);
    } else if audio_target.to_lowercase().ends_with(".m4a") || audio_target.to_lowercase().ends_with(".aac") {
        a.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()]);
    } else {
        a.extend(["-c:a".into(), "pcm_s16le".into()]);
    }
    a.push(audio_target.clone());
    let o = with_ticker(progress, 70, 90, "Finition (EQ, limiteur, loudness)", || {
        crate::audio::command(&ffmpeg).args(&a).output()
    })
    .map_err(|e| e.to_string())?;
    if !o.status.success() {
        return finish(Err(format!("encodage : {}", String::from_utf8_lossy(&o.stderr).trim())));
    }

    if mux_needed {
        progress(92, "Remux de la vidéo");
        if let Err(e) = crate::mux::remux(input, &audio_target, output) {
            return finish(Err(e));
        }
    }
    progress(100, "Terminé");
    finish(Ok(output.to_string()))
}

/// Seuil de gate adaptatif, calcule sur le fichier.
///
/// Le plancher de bruit n'est pas une constante d'une machine a l'autre : on
/// prend le 10e percentile des trames RMS (le fond), on le releve de 8 dB, et
/// on garde toujours 20 dB de marge sous la parole (90e percentile) pour ne
/// jamais manger les consonnes faibles. Borne finale : 0,002 a 0,08.
fn gate_threshold(path: &str) -> Option<f64> {
    let ffmpeg = crate::audio::best_ffmpeg();
    let args: Vec<String> = [
        "-hide_banner", "-nostats", "-i", path,
        "-af",
        "astats=metadata=1:reset=1:length=0.05,\
         ametadata=print:key=lavfi.astats.Overall.RMS_level:file=-",
        "-f", "null", "-",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let out = crate::audio::command(&ffmpeg).args(&args).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut v: Vec<f64> = text
        .lines()
        .filter_map(|l| l.split('=').nth(1))
        .filter_map(|s| s.trim().parse::<f64>().ok())
        .filter(|f| f.is_finite())
        .collect();
    if v.len() < 20 {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let floor = v[v.len() / 10];
    let speech = v[(v.len() * 9) / 10];
    let thr_db = (floor + 8.0).min(speech - 20.0);
    Some(10f64.powf(thr_db / 20.0).clamp(0.002, 0.08))
}

/// Applique le seuil adaptatif (ou le defaut du preset s'il n'est pas mesurable).
fn with_gate(cmd: &mut std::process::Command, path: &str) {
    if let Some(t) = gate_threshold(path) {
        cmd.env("AUDIO_DOCTOR_GATE_THRESHOLD", format!("{t:.4}"));
        eprintln!("[gate] seuil adaptatif = {t:.4} ({:.1} dB)", 20.0 * t.log10());
    }
}

/// Gain d'entree avant les etages neuronaux.
///
/// Ils attendent une source autour de -23 LUFS. Sur un enregistrement tres
/// faible (mesure sur un fichier reel : -39 LUFS, crete -15 dB), le modele de
/// diffusion n'a plus aucun point d'appui et **invente des mots** : verifie,
/// 40 % des mots changent sur ce fichier. On normalise donc le niveau avant
/// de lancer la pipeline (WAV PCM, sans perte).
fn prepare_input(input: &str) -> (String, Option<std::path::PathBuf>) {
    let ffmpeg = crate::audio::best_ffmpeg();
    let tmp = std::env::temp_dir().join(format!("ad2_norm_{}.wav", std::process::id()));
    let args: Vec<String> = [
        "-hide_banner", "-loglevel", "error", "-y", "-i", input,
        "-af", "loudnorm=I=-23:TP=-2:LRA=11",
        "-ac", "1", "-ar", "44100", "-c:a", "pcm_s16le",
        &tmp.to_string_lossy(),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let ok = crate::audio::command(&ffmpeg)
        .args(&args)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        return (input.to_string(), None);
    }
    (tmp.to_string_lossy().to_string(), Some(tmp))
}

/// Rendu headless (sans Tauri) : lance la restauration et renvoie le chemin.
///
/// Utilise par `--render` et `--analyze` dans main.rs, donc testable en CI sans
/// interface. La sortie du moteur est relayee en direct (les longs rendus sont
/// muets pendant plusieurs minutes : sans ca, un echec en CI est illisible).
pub fn render_headless(
    input: &str,
    output: &str,
    preset: Option<&str>,
    preview: Option<f64>,
    denoise_only: bool,
    no_clarity: bool,
) -> Result<String, String> {
    let root = env::require_root()?;
    crate::installer::patch_enhance_py(&root)?;
    crate::installer::fix_hparams_yaml(&root)?;
    crate::installer::write_deepspeed_stub(&root)?;
    crate::installer::write_resource_shim(&root)?;
    crate::installer::patch_dfn_utils(&root)?;
    let wrapper = root.join("_hermes_run.py");
    write_wrapper(&wrapper)?;

    // On appelle toujours le Python du venv avec le wrapper : le lanceur
    // `enhance` est un script shell qui peut perdre son bit +x (clone, copie,
    // montage 9p) et n'existe pas sous Windows.
    let py = if cfg!(windows) {
        root.join(".venv").join("Scripts").join("python.exe")
    } else {
        root.join(".venv").join("bin").join("python")
    };
    if !py.exists() {
        return Err("Python local absent (relance l'installation).".into());
    }
    let (model_input, norm_tmp) = prepare_input(input);
    let mut cmd = Command::new(py);
    apply_no_window(&mut cmd);
    cmd.arg(&wrapper);
    cmd.arg(&model_input).arg(output).arg("--device").arg("cpu");
    if let Some(p) = preset {
        cmd.arg("--preset").arg(p);
    }
    if let Some(sec) = preview {
        if sec > 0.0 {
            cmd.arg("--preview").arg(format!("{sec}"));
        }
    }
    if denoise_only {
        cmd.arg("--denoise-only");
    }
    if no_clarity {
        cmd.arg("--no-clarity");
    }
    with_gate(&mut cmd, &model_input);
    eprintln!(
        "[mode] {}",
        if denoise_only {
            "débruitage seul (sans diffusion)"
        } else {
            "restauration complète (diffusion)"
        }
    );
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("spawn: {e}"))?;

    // stderr est journalise ET conserve : c'est la que ffmpeg et torch
    // ecrivent la cause d'un echec.
    let tail: Arc<std::sync::Mutex<std::collections::VecDeque<String>>> =
        Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()));
    let tail_for_err = tail.clone();
    let stderr = child.stderr.take().ok_or("pas de stderr")?;
    let err_thread = std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().flatten() {
            eprintln!("[engine] {line}");
            let mut g = tail_for_err.lock().unwrap();
            g.push_back(line);
            if g.len() > 60 {
                g.pop_front();
            }
        }
    });

    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().flatten() {
            eprintln!("{line}");
        }
    }

    let status = child.wait().map_err(|e| e.to_string())?;
    let _ = err_thread.join();
    if let Some(t) = norm_tmp {
        let _ = std::fs::remove_file(t);
    }
    if status.success() {
        Ok(output.to_string())
    } else {
        let g = tail.lock().map_err(|e| e.to_string())?;
        Err(format!(
            "la pipeline a echoue ({}). Dernieres lignes :\n{}",
            status,
            g.iter().cloned().collect::<Vec<_>>().join("\n")
        ))
    }
}

#[tauri::command]
pub fn cancel_enhance(state: State<AppState>) {
    state.cancelled.store(true, Ordering::SeqCst);
}

/// Rendu complet, format de sortie compris.
///
/// Cible audio (mp3/wav/m4a) : la pipeline ecrit directement dedans.
/// Cible video (mp4/mkv/mov/avi) : la pipeline ecrit un AAC temporaire, puis la
/// video d'origine est remuxee **sans reencodage** — l'image reste intacte.
pub fn render_output(
    input: &str,
    output: &str,
    preset: Option<&str>,
    preview: Option<f64>,
    denoise_only: bool,
    no_clarity: bool,
) -> Result<String, String> {
    if !crate::mux::is_video_container(output) {
        return render_headless(input, output, preset, preview, denoise_only, no_clarity);
    }
    let tmp = format!("{output}.audio.m4a");
    if let Err(e) = render_headless(input, &tmp, preset, preview, denoise_only, no_clarity) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    let res = crate::mux::remux(input, &tmp, output);
    let _ = std::fs::remove_file(&tmp);
    res.map(|_| output.to_string())
}
