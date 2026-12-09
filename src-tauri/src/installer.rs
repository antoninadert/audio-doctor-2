//! Installation **native** de CrispVoice, sans aucune ligne de commande.
//!
//! Objectif « consumer » : l'utilisateur clique, l'app télécharge et installe.
//! Pour ça on n'utilise ni `git` ni `bash` ni le `setup.sh` du dépôt :
//!   1. téléchargement du dépôt en .zip (API GitHub codeload) + extraction
//!   2. `uv` embarqué (xz) dans l'exe, extrait au premier usage
//!   3. création des venvs et installation des dépendances via `uv`
//!   4. téléchargement des poids du modèle
//!
//! Tout est piloté depuis Rust : aucun shell n'est invoqué.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::env;
use crate::AppState;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Dépôt source (zip de la branche par défaut, pas besoin de git).
const REPO_ZIP: &str =
    "https://codeload.github.com/Francium-Tech/CrispVoice/zip/refs/heads/main";
/// Poids du modèle (hparams + checkpoint).
const HF_BASE: &str =
    "https://huggingface.co/ResembleAI/resemble-enhance/resolve/main/enhancer_stage2";
/// `uv` embarqué (binaire Windows x64, compressé xz).
#[cfg(windows)]
const UV_XZ: &[u8] = include_bytes!("../assets/uv.exe.xz");

#[derive(Serialize, Clone)]
pub struct SetupProgress {
    pub pct: u8,
    pub stage: String,
    pub line: String,
}

fn apply_no_window(c: &mut Command) {
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW);
    #[cfg(not(windows))]
    let _ = c;
}

fn cmd(program: &str) -> Command {
    let mut c = Command::new(program);
    apply_no_window(&mut c);
    c
}

/// Où l'on installe : `CRISPVOICE_HOME`, sinon `CrispVoice/` à côté de l'exe.
fn install_root() -> PathBuf {
    env::root_for_setup()
}

/// Chemin du Python à l'intérieur d'un venv.
/// Windows : `.venv/Scripts/python.exe` (pas `bin/python`, qui n'existe pas).
fn venv_python(venv: &str) -> String {
    if cfg!(windows) {
        format!("{venv}/Scripts/python.exe")
    } else {
        format!("{venv}/bin/python")
    }
}

/// Cache des binaires embarqués (uv), par utilisateur.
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

/// Extrait `uv` (embarqué) et renvoie son chemin.
#[cfg(windows)]
fn ensure_uv() -> Result<PathBuf, String> {
    let dir = cache_dir().ok_or("cache local introuvable")?;
    let exe = dir.join("uv.exe");
    if exe.exists() {
        return Ok(exe);
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut dec = xz2::read::XzDecoder::new(UV_XZ);
    let mut buf = Vec::with_capacity(UV_XZ.len() * 3);
    dec.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    std::fs::write(&exe, buf).map_err(|e| e.to_string())?;
    Ok(exe)
}

#[cfg(not(windows))]
fn ensure_uv() -> Result<PathBuf, String> {
    // Hors Windows, on suppose uv déjà installé (dev/test).
    Ok(PathBuf::from("uv"))
}

/// Télécharge une URL vers un fichier, avec progression 0..1.
fn download(url: &str, dest: &Path, prog: &dyn Fn(f64)) -> Result<(), String> {
    let resp: ureq::http::Response<ureq::Body> = ureq::get(url)
        .call()
        .map_err(|e| format!("téléchargement impossible ({url}) : {e}"))?;
    let total = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    let mut reader = resp.into_body().into_reader();
    let mut file = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 64 * 1024];
    let mut done: u64 = 0;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut file, &buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if let Some(t) = total {
            if t > 0 {
                prog(done as f64 / t as f64);
            }
        }
    }
    Ok(())
}

/// Extrait une archive zip dans `dest`.
fn unzip(src: &Path, dest: &Path) -> Result<(), String> {
    let f = std::fs::File::open(src).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| format!("zip invalide : {e}"))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().to_string();
        // Ignore les traversées de chemin.
        if name.contains("..") {
            continue;
        }
        let out = dest.join(&name);
        if entry.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut w = std::fs::File::create(&out).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut w).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Renvoie le dossier de la branche extraite (CrispVoice-main).
fn single_dir(parent: &Path) -> Option<PathBuf> {
    let mut it = std::fs::read_dir(parent).ok()?.flatten();
    let first = it.next()?;
    if first.path().is_dir() && it.next().is_none() {
        Some(first.path())
    } else {
        None
    }
}

/// Exécute `uv` en relayant sa sortie (progression).
fn run_uv<S: AsRef<str>>(uv: &Path, args: &[S], cwd: &Path, prog: &dyn Fn(String)) -> Result<(), String> {
    // `venv` doit être idempotent : une installation relancée après une coupure
    // laisse un dossier incomplet. `--clear` ne suffit pas s'il n'est pas un venv
    // (erreur « will not clear a directory that is not a virtual environment ») :
    // on retire donc le dossier avant de recréer.
    let mut owned: Vec<String> = args.iter().map(|a| a.as_ref().to_string()).collect();
    if owned.first().map(|s| s.as_str()) == Some("venv") {
        if let Some(pos) = owned.iter().position(|a| a == "--python") {
            if let Some(target) = owned.get(pos + 2) {
                let _ = std::fs::remove_dir_all(cwd.join(target));
            }
        }
        if !owned.iter().any(|a| a == "--clear") {
            owned.insert(1, "--clear".to_string());
        }
    }
    let refs: Vec<&str> = owned.iter().map(|s| s.as_str()).collect();
    let out = cmd(&uv.to_string_lossy())
        .args(&refs)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("uv a échoué à démarrer : {e}"))?;
    let text = String::from_utf8_lossy(&out.stderr);
    let tail: Vec<&str> = text.lines().rev().take(10).collect();
    for line in tail.iter().rev() {
        prog((*line).to_string());
    }
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("uv a échoué : {}", text.trim()))
    }
}

/// Cœur testable : installe tout, sans shell.
pub fn run_setup_with<F>(prog: F) -> Result<String, String>
where
    F: Fn(u8, String, String),
{
    let root = install_root();
    prog(0, "Préparation".into(), format!("Dossier : {}", root.display()));

    // 1. uv embarqué.
    prog(2, "Préparation de l'installeur".into(), "uv".into());
    let uv = ensure_uv()?;

    // 2. Dépôt CrispVoice : adopté s'il existe déjà, téléchargé sinon.
    let marker = root.join(".installed_repo");
    if !marker.exists() {
        if root.join("enhance.py").exists() {
            // Un arbre CrispVoice est déjà là (clone git, copie manuelle). On
            // l'adopte en place : le supprimer pour le re-télécharger effaçait
            // au passage les venvs et les ~900 Mo de modèles de l'utilisateur.
            prog(5, "CrispVoice existant".into(), "adopté en place".into());
            std::fs::write(&marker, b"ok").map_err(|e| e.to_string())?;
        } else {
            if root.exists() {
                return Err(format!(
                    "{} existe mais n'est pas un clone CrispVoice. Supprime-le ou fixe CRISPVOICE_HOME.",
                    root.display()
                ));
            }
            prog(5, "Téléchargement de CrispVoice".into(), "GitHub".into());
            let tmp = root.with_extension("zip");
            if let Some(p) = tmp.parent() {
                std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            let p2 = prog_ref(&prog);
            download(REPO_ZIP, &tmp, &|f| p2(5 + (f * 10.0) as u8))?;
            prog(15, "Extraction".into(), "zip".into());
            let extract_to = root.with_extension("extract");
            let _ = std::fs::remove_dir_all(&extract_to);
            unzip(&tmp, &extract_to)?;
            let _ = std::fs::remove_file(&tmp);
            let inner = single_dir(&extract_to).ok_or("archive CrispVoice illisible")?;
            if root.exists() {
                std::fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
            }
            std::fs::rename(&inner, &root).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_dir_all(&extract_to);

            // 2b. Rendre CrispVoice multiplateforme.
            //
            // Le dépôt encode des chemins POSIX (`{venv}/bin/python`) qui n'existent
            // pas sous Windows (`Scripts/python.exe`). On réécrit enhance.py avant
            // toute exécution, sinon la clarity front-end et le blend sont sautés.
            std::fs::write(&marker, b"ok").map_err(|e| e.to_string())?;
        }
    }

    // 2c. Correctifs appliqués À CHAQUE installation, pas seulement à la première.
    //
    // Le dépôt encode des chemins POSIX (`{venv}/bin/python`) inexistants sous
    // Windows (`Scripts/python.exe`), et `resemble-enhance` importe deepspeed
    // (entraînement uniquement) au chargement. Sans ces deux correctifs,
    // l'inférence échoue — même sur un dossier déjà installé.
    patch_enhance_py(&root)?;

    // Si tout est deja installe, on ne refait rien : les correctifs ci-dessus
    // suffisent. Evite de supprimer CrispVoice a chaque release.
    let already = root.join(".venv").join(if cfg!(windows) { "Scripts" } else { "bin" }).exists()
        && root.join("models").join("enhancer_stage2").join("hparams.yaml").exists()
        && root.join("models").join("clearvoice").join("checkpoints").exists();

    if already {
        patch_enhance_py(&root)?;
        fix_hparams_yaml(&root)?;
        write_deepspeed_stub(&root)?;
        write_resource_shim(&root)?;
        write_python_wrapper(&root)?;
        // Reparer le blend est justement la raison de relancer l'installation.
        if !dfn_ready(&root) {
            // `df` importe pkg_resources ; un venv uv n'embarque pas setuptools.
            let uv2 = ensure_uv()?;
            let _ = run_uv(
                &uv2,
                &["pip", "install", "--python", &venv_python(".venv-dfn"), "setuptools<81"],
                &root,
                &|_l| {},
            );
        }
        patch_dfn_utils(&root)?;
        if let Err(e) = warm_dfn_model(&root) {
            prog(99, "Attention".into(), e);
        }
        prog(100, "Déjà installé".into(), "Rien à faire.".into());
        return Ok("CrispVoice déjà installé.".into());
    }

    // 3. Environnements Python + dépendances (ce que faisait setup.sh).
    let py = "3.11";
    // Deux arguments distincts : `--extra-index-url` et l'URL. Les passer en une
    // seule chaîne fait échouer uv (« unexpected argument »).
    let cpu = ["--extra-index-url", "https://download.pytorch.org/whl/cpu"];

    prog(20, "Environnement Python".into(), "venv".into());
    run_uv(&uv, &["venv", "--python", py, ".venv"], &root, &|l| prog(20, "Environnement Python".into(), l))?;

    prog(30, "PyTorch".into(), "installation".into());
    run_uv(&uv, &["pip", "install", "--python", &venv_python(".venv"), cpu[0], cpu[1], "torch==2.2.2", "torchaudio==2.2.2", "torchvision==0.17.2"], &root, &|l| prog(30, "PyTorch".into(), l))?;

    prog(45, "Dépendances".into(), "installation".into());
    run_uv(&uv, &["pip", "install", "--python", &venv_python(".venv"), "numpy<2", "librosa", "omegaconf", "rich", "soundfile", "tqdm", "resampy", "tabulate", "pandas", "matplotlib", "celluloid", "ptflops", "imageio-ffmpeg"], &root, &|l| prog(45, "Dépendances".into(), l))?;
    run_uv(&uv, &["pip", "install", "--python", &venv_python(".venv"), "--no-deps", "resemble-enhance==0.0.1"], &root, &|l| prog(45, "Dépendances".into(), l))?;

    // Le stub deepspeed doit etre cree APRES le venv : `uv venv` recree le dossier
    // et effacerait un stub pose plus tot. resemble-enhance importe deepspeed au
    // chargement (train.py), donc sans stub l'inference echoue.
    write_deepspeed_stub(&root)?;
    write_resource_shim(&root)?;
    write_python_wrapper(&root)?;

    prog(55, "DeepFilterNet".into(), "venv".into());
    run_uv(&uv, &["venv", "--python", py, ".venv-dfn"], &root, &|l| prog(55, "DeepFilterNet".into(), l))?;
    run_uv(&uv, &["pip", "install", "--python", &venv_python(".venv-dfn"), cpu[0], cpu[1], "deepfilternet", "torch==2.1.2", "torchaudio==2.1.2", "numpy<2", "soundfile", "setuptools<81"], &root, &|l| prog(55, "DeepFilterNet".into(), l))?;

    // Le binaire DeepFilterNet telecharge son modele au premier lancement.
    // S'il echoue, le blend est saute EN SILENCE et la sortie devient 100 %
    // regeneree (voix qui derive) : on pre-telecharge ici, et on signale.
    patch_dfn_utils(&root)?;
    if let Err(e) = warm_dfn_model(&root) {
        prog(56, "Attention".into(), e);
    }

    prog(65, "ClearerVoice".into(), "venv".into());
    run_uv(&uv, &["venv", "--python", py, ".venv-cv"], &root, &|l| prog(65, "ClearerVoice".into(), l))?;
    run_uv(&uv, &["pip", "install", "--python", &venv_python(".venv-cv"), cpu[0], cpu[1], "clearvoice"], &root, &|l| prog(65, "ClearerVoice".into(), l))?;

    // 4. Modèles.
    prog(80, "Modèles".into(), "téléchargement".into());
    let mdir = root.join("models").join("enhancer_stage2");
    std::fs::create_dir_all(mdir.join("ds/G/default")).map_err(|e| e.to_string())?;
    let hp = mdir.join("hparams.yaml");
    if !hp.exists() {
        let p3 = prog_ref(&prog);
        download(&format!("{HF_BASE}/hparams.yaml"), &hp, &|f| p3(80 + (f * 8.0) as u8))?;
    }
    let ck = mdir.join("ds/G/default/mp_rank_00_model_states.pt");
    if !ck.exists() {
        let p4 = prog_ref(&prog);
        download(&format!("{HF_BASE}/ds/G/default/mp_rank_00_model_states.pt"), &ck, &|f| p4(88 + (f * 10.0) as u8))?;
    }

    // hparams.yaml encode des PosixPath : Windows refuse de les instancier.
    // A appeler APRES le telechargement, sinon le fichier n'existe pas encore.
    fix_hparams_yaml(&root)?;

    // Modele clarity (MossFormer2) : precharge pour eviter un echec au 1er run.
    prog(96, "Modèle Clarté".into(), "téléchargement".into());
    download_clearvoice_model(&root)?;
    prog(99, "Modèle Clarté".into(), "prêt".into());

    prog(100, "Terminé".into(), "Installation terminée.".into());
    Ok("CrispVoice installé.".into())
}


/// Réécrit les chemins POSIX codés en dur dans `enhance.py`.
///
/// Le dépôt CrispVoice utilise `.venv-*/bin/python`, ce qui n'existe pas sous
/// Windows (`Scripts/python.exe`). On injecte un helper multiplateforme et on
/// remplace les usages, sinon la clarity front-end et le blend sont ignorés.
pub fn patch_enhance_py(root: &Path) -> Result<(), String> {
    let file = root.join("enhance.py");
    let src = std::fs::read_to_string(&file).map_err(|e| format!("lecture enhance.py : {e}"))?;
    let mut out = src.clone();

    // 1. Helper multiplateforme (injecte une seule fois).
    //
    // Le depot encode des chemins POSIX (`.venv-*/bin/python`) inexistants sous
    // Windows (`Scripts/python.exe`). On injecte un helper et on remplace les
    // usages, sinon la clarity front-end et le blend sont ignores.
    if !src.contains("def venv_exe(") {
        let helper = r#"

def venv_bin(name: str) -> Path:
    """Binary directory inside a venv: Scripts on Windows, bin elsewhere."""
    sub = "Scripts" if os.name == "nt" else "bin"
    return PROJECT_DIR / name / sub


def venv_exe(name: str, binary: str) -> Path:
    """Path to an executable inside a venv, with .exe suffix on Windows."""
    exe = f"{binary}.exe" if os.name == "nt" else binary
    return venv_bin(name) / exe
"#;
        if let Some(pos) = src.find("RUN_DIR = PROJECT_DIR") {
            let endline = src[pos..].find('\n').map(|i| pos + i + 1).unwrap_or(src.len());
            out = format!("{}{}{}", &out[..endline], helper, &out[endline..]);
        }
    }

    // 2. Chemins POSIX codes en dur.
    let repls: [(&str, &str); 4] = [
        (r#"PROJECT_DIR / ".venv-cv" / "bin" / "python""#, r#"venv_exe(".venv-cv", "python")"#),
        (r#"PROJECT_DIR / ".venv-dfn" / "bin" / "deepFilter""#, r#"venv_exe(".venv-dfn", "deepFilter")"#),
        (r#"PROJECT_DIR / ".venv-gpu" / "bin" / "python""#, r#"venv_exe(".venv-gpu", "python")"#),
        (r#"PROJECT_DIR / ".venv" / "bin" / "python""#, r#"venv_exe(".venv", "python")"#),
    ];
    for (from, to) in repls {
        out = out.replace(from, to);
    }

    // 3. Rendre les erreurs du clarity visibles dans le journal UI.
    out = out.replace(
        r#"print(f"  {line}", flush=True)"#,
        r#"print(f"clarity-error: {line}", flush=True)"#,
    );

    // 4. `resource` n'existe pas sous Windows.
    //
    // rss_gb() fait `import resource` (Unix only) : le rendu plante juste apres
    // le chargement du modele avec ModuleNotFoundError. On le rend portable.
    out = out.replace(
        r#"def rss_gb():
    import resource

    return resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024**3"#,
        r#"def rss_gb():
    try:
        import resource

        return resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024**3
    except Exception:
        return 0.0"#,
    );

    // 5. Le blend DeepFilterNet peut echouer sans que le fichier de sortie
    //
    // existe. `dfn_denoise` renvoie alors un chemin mort, et enhance.py plante
    // sur sf.read(). On le fait renvoyer None : le blend est simplement saute.
    out = out.replace(
        "    return out44",
        "    return out44 if out44.exists() else None",
    );

    // 6. `auto` n'est pas un device torch.
    //
    // La version publiee passe args.device brut a load_enhancer, ce qui fait
    // echouer `enhancer.to("auto")` :
    //   Expected one of cpu, cuda, ... at start of device string: auto
    // La version publiee n'a pas forcement `resolve_device` : on ne l'appelle
    // que s'il existe, sinon on retombe sur un device valide.
    if out.contains("def resolve_device(") {
        out = out.replace(
            "enhancer = load_enhancer(RUN_DIR, args.device)",
            "enhancer = load_enhancer(RUN_DIR, resolve_device(args.device))",
        );
    } else {
        out = out.replace(
            "enhancer = load_enhancer(RUN_DIR, args.device)",
            "enhancer = load_enhancer(RUN_DIR, 'cpu')",
        );
    }
    // Variante sans resolve_device defini : on retombe sur cpu.
    out = out.replace(
        "enhancer = load_enhancer(RUN_DIR, args.device)",
        "enhancer = load_enhancer(RUN_DIR, 'cpu')",
    );

    // 7. Le binaire DeepFilterNet nomme sa sortie d'apres le modele qu'il
    //    choisit (`_DeepFilterNet2.wav`, `_DeepFilterNet3.wav` selon les
    //    checkpoints disponibles), alors que le script attend un nom en dur :
    //    le blend etait saute en silence. On prend la sortie produite.
    out = out.replace(
        r#"    out48 = tmp / "dfn_in_DeepFilterNet3.wav""#,
        r#"    outs = sorted(tmp.glob("dfn_in_*DeepFilterNet*.wav"), key=lambda p: p.stat().st_mtime)
    out48 = outs[-1] if outs else tmp / "dfn_in_DeepFilterNet3.wav""#,
    );

    // 7b. Preset « neutre » : aucune coloration. L'EQ du preset podcast
    //     (basses +3,5 dB, air +2,5 dB) et la compression changent le timbre ;
    //     ce preset ne fait que normaliser le niveau.
    if !out.contains("MASTER_PRESETS[\"neutre\"]") {
        out = out.replace(
            "def parse_args():",
            "MASTER_PRESETS[\"neutre\"] = (\n    \"alimiter=limit=0.95:level=false,\"\n    \"loudnorm=I=-19:TP=-1.5:LRA=20,\"\n    \"aresample=44100\"\n)\n\n\ndef parse_args():",
        );
    }

    // 7c. Preset « chaud » : chaleur + reduction de la queue de reverberation.
    //     Le gate passe AVANT l'EQ (sinon la compression ramene la queue) et il
    //     n'y a volontairement pas de compresseur : mesure sur un fichier reel,
    //     queue -30,2 -> -40,1 dB, centroide -475 Hz, mots intacts.
    if !out.contains("MASTER_PRESETS[\"chaud\"]") {
        out = out.replace(
            "MASTER_PRESETS[\"neutre\"]",
            "MASTER_PRESETS[\"chaud\"] = (\n    \"agate=threshold=%s:ratio=2.5:attack=3:release=120:range=0.2,\" % os.environ.get(\"AUDIO_DOCTOR_GATE_THRESHOLD\", \"0.035\") +\n    \"\"\n    \"highpass=f=75,\"\n    \"equalizer=f=190:t=q:w=1.0:g=2.0,\"\n    \"equalizer=f=380:t=q:w=1.2:g=-1.0,\"\n    \"treble=g=-2.5:f=8500,\"\n    \"treble=g=-1.5:f=11000,\"\n    \"deesser,\"\n    \"alimiter=limit=0.95:level=false,\"\n    \"loudnorm=I=-19:TP=-1.5:LRA=20,\"\n    \"aresample=44100\"\n)\n\nMASTER_PRESETS[\"neutre\"]",
        )
    }

    // 8. Blend DeepFilterNet : c'est l'ancre qui garde la voix reelle. Sauter
    //    en silence donne une sortie 100 % regeneree (mots plausibles mais
    //    vides) : on le dit fort dans le journal de l'UI.
    out = out.replace(
        r#"print("note: .venv-dfn missing, skipping blend (rerun setup.sh)", flush=True)"#,
        r#"print("ATTENTION: blend DeepFilterNet indisponible -> sortie 100% regeneree, la voix peut deriver. Relance l'installation.", flush=True)"#,
    );

    std::fs::write(&file, out).map_err(|e| format!("ecriture enhance.py : {e}"))?;
    Ok(())
}

/// Ecrit un wrapper Python qui injecte les shims manquants puis lance enhance.py.
///
/// Approche robuste : on ne touche pas a enhance.py et on ne depend pas du
/// chemin du venv. Le wrapper est appele a la place de enhance.py, avec les
/// memes arguments.
pub fn write_python_wrapper(root: &Path) -> Result<(), String> {
    let body = r#"import os
import runpy
import sys
import types

# `resource` is Unix-only: inject a no-op so `import resource` succeeds.
if "resource" not in sys.modules:
    _m = types.ModuleType("resource")

    class _U:
        ru_maxrss = 0

    _m.getrusage = lambda who: _U()
    _m.RUSAGE_SELF = 0
    sys.modules["resource"] = _m

_here = os.path.dirname(os.path.abspath(__file__))
sys.argv = [os.path.join(_here, "enhance.py")] + sys.argv[1:]
runpy.run_path(sys.argv[0], run_name="__main__")
"#;
    std::fs::write(root.join("_hermes_run.py"), body).map_err(|e| e.to_string())?;
    Ok(())
}

/// Cree un faux module `resource` dans le venv.
///
/// `enhance.py` fait `import resource` (Unix uniquement) pour afficher la RAM.
/// Plutot que de patcher le script par remplacement de texte (fragile), on
/// fournit le module : l'import reussit partout, et l'affichage retombe sur 0.
pub fn write_resource_shim(root: &Path) -> Result<(), String> {
    let sp = if cfg!(windows) {
        root.join(".venv").join("Lib").join("site-packages")
    } else {
        root.join(".venv").join("lib").join("python3.11").join("site-packages")
    };
    std::fs::create_dir_all(&sp).map_err(|e| e.to_string())?;
    let body = concat!(
        "\"\"\"shim: `resource` is Unix-only; provide a no-op so imports succeed.\"\"\"\n",
        "\n",
        "class RUSAGE_SELF:\n",
        "    pass\n",
        "\n",
        "\n",
        "def getrusage(_who):\n",
        "    class _U:\n",
        "        ru_maxrss = 0\n",
        "\n",
        "    return _U()\n",
    );
    std::fs::write(sp.join("resource.py"), body).map_err(|e| e.to_string())?;
    Ok(())
}

/// Cree le stub `deepspeed` (dependance d'entrainement, inutilisee a l'inference).
///
/// `resemble_enhance.enhancer.train` fait `from deepspeed import DeepSpeedConfig`
/// au chargement : sans stub, l'inference echoue avec ModuleNotFoundError.
pub fn write_deepspeed_stub(root: &Path) -> Result<(), String> {
    let sp = if cfg!(windows) {
        root.join(".venv").join("Lib").join("site-packages")
    } else {
        root.join(".venv").join("lib").join("python3.11").join("site-packages")
    };
    let ds = sp.join("deepspeed");
    std::fs::create_dir_all(ds.join("runtime")).map_err(|e| e.to_string())?;

    let msg = "raise RuntimeError(\"deepspeed stub: training is not supported in this install\")";
    let init = format!(
        "# Stub for inference-only use of resemble-enhance.\n__version__ = '0.0.0-stub'\n\nclass DeepSpeedConfig:\n    def __init__(self, *a, **k):\n        {msg}\n\ndef init_distributed(*a, **k):\n    {msg}\n"
    );
    let accel = format!("def get_accelerator():\n    {msg}\n");
    let engine = format!("class DeepSpeedEngine:\n    def __init__(self, *a, **k):\n        {msg}\n");
    let utils = format!("def clip_grad_norm_(*a, **k):\n    {msg}\n");

    std::fs::write(ds.join("__init__.py"), init).map_err(|e| e.to_string())?;
    std::fs::write(ds.join("accelerator.py"), accel).map_err(|e| e.to_string())?;
    std::fs::write(ds.join("runtime").join("__init__.py"), "").map_err(|e| e.to_string())?;
    std::fs::write(ds.join("runtime").join("engine.py"), engine).map_err(|e| e.to_string())?;
    std::fs::write(ds.join("runtime").join("utils.py"), utils).map_err(|e| e.to_string())?;
    Ok(())
}


/// Rend `hparams.yaml` compatible Windows.
///
/// Le fichier du modele encode trois chemins en `pathlib.PosixPath`
/// (fg_dir/bg_dir/rir_dir). Sous Windows, `yaml` refuse de l'instancier :
///   NotImplementedError: cannot instantiate 'PosixPath' on your system
/// Ces dossiers ne servent qu'a l'entrainement : on les remplace par de simples
/// listes, ce qui n'affecte pas l'inference.
pub fn fix_hparams_yaml(root: &Path) -> Result<(), String> {
    let file = root
        .join("models")
        .join("enhancer_stage2")
        .join("hparams.yaml");
    if !file.exists() {
        return Ok(());
    }
    let src = std::fs::read_to_string(&file).map_err(|e| format!("lecture hparams : {e}"))?;
    if !src.contains("PosixPath") {
        return Ok(());
    }

    // HParams declare ces champs en `pathlib.Path` : une liste brute echoue
    // (ValidationError: could not be converted to Path). On ecrit donc un chemin
    // sous forme de chaine, qu'OmegaConf convertit sans erreur.
    let mut out = src.clone();
    for (key, sub) in [("fg_dir", "fg"), ("bg_dir", "bg"), ("rir_dir", "rir")] {
        let block = format!("{key}: !!python/object/apply:pathlib.PosixPath\n- data\n- {sub}");
        if out.contains(&block) {
            out = out.replace(&block, &format!("{key}: data/{sub}"));
        }
    }

    std::fs::write(&file, out).map_err(|e| format!("ecriture hparams : {e}"))?;
    Ok(())
}

/// Precharge le modele ClearerVoice (MossFormer2_SE_48K, ~212 Mo).
///
/// `cv_runner.py` le telecharge au premier lancement via huggingface_hub. Sans
/// prechargement, le clarity echoue silencieusement sur une machine sans acces
/// direct a HuggingFace. On le met donc en cache a l'installation.
fn download_clearvoice_model(root: &Path) -> Result<(), String> {
    let dir = root
        .join("models")
        .join("clearvoice")
        .join("checkpoints")
        .join("MossFormer2_SE_48K");
    let ckpt = dir.join("last_best_checkpoint.pt");
    if ckpt.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    let base = "https://huggingface.co/alibabasglab/MossFormer2_SE_48K/resolve/main";
    let noop = |_f: f64| {};
    download(&format!("{base}/last_best_checkpoint.pt"), &ckpt, &noop)?;
    let marker = dir.join("last_best_checkpoint");
    if !marker.exists() {
        download(&format!("{base}/last_best_checkpoint"), &marker, &noop)?;
    }
    Ok(())
}

/// `df/utils.py` importe `torch._six`, supprime dans torch >= 2.0.
///
/// deepfilternet 0.5.6 est le seul paquet disponible, et Python 3.11 impose
/// torch >= 2.0 : sans ce correctif `deepFilter` ne demarre pas du tout,
/// `.venv-dfn` a l'air installe mais le blend est saute et la sortie devient
/// 100 % regeneree (la voix derive, les mots deviennent du charabia).
pub fn patch_dfn_utils(root: &Path) -> Result<(), String> {
    let sp = if cfg!(windows) {
        root.join(".venv-dfn").join("Lib").join("site-packages")
    } else {
        root.join(".venv-dfn")
            .join("lib")
            .join("python3.11")
            .join("site-packages")
    };
    let file = sp.join("df").join("utils.py");
    if !file.exists() {
        return Ok(());
    }
    let src = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    // Deja corrige ? (le correctif laisse `string_classes = (str, bytes)`)
    if !src.contains("from torch._six import string_classes")
        || src.contains("string_classes = (str, bytes)")
    {
        return Ok(());
    }
    let out = src.replace(
        "from torch._six import string_classes",
        "try:\n    from torch._six import string_classes\nexcept ModuleNotFoundError:  # torch >= 2.0\n    string_classes = (str, bytes)",
    );
    std::fs::write(&file, out).map_err(|e| format!("ecriture df/utils.py : {e}"))?;
    Ok(())
}

/// Le blend DeepFilterNet est-il réellement utilisable ?
///
/// On ne devine pas l'emplacement du modele : sous Windows le binaire ignore
/// `XDG_CACHE_HOME` et ecrit dans `%LOCALAPPDATA%`. La seule preuve fiable est
/// le marqueur ecrit apres un passage reussi du binaire (voir
/// `warm_dfn_model`). L'ancienne heuristique (`checkpoints/` dans le projet)
/// reste acceptee pour les installs ou le modele est bien la.
pub fn dfn_ready(root: &Path) -> bool {
    // Le modèle DFN3 est embarqué dans la crate `deep-filter-rt` : le mode
    // `dfn` ne dépend plus ni de Python ni d'un téléchargement. Le cache n'est
    // encore utile qu'au mode `full`, dont le blend appelle le venv.
    let dir = root.join("models").join("dfn-cache");
    if dir.join("OK").exists() {
        return true;
    }
    dir.join("DeepFilterNet")
        .join("DeepFilterNet3")
        .join("checkpoints")
        .is_dir()
}

/// Force le telechargement du modele DeepFilterNet (~8 Mo) en lancant le
/// binaire sur 1 s de bruit, puis marque le resultat.
///
/// Le binaire le recupere lui-meme au premier lancement ; s'il n'y arrive pas,
/// `dfn_denoise` renvoie un chemin mort, le blend est saute et la sortie
/// devient 100 % regeneree (voix qui derive). On prefere le savoir a
/// l'installation qu'a l'ecoute.
pub fn warm_dfn_model(root: &Path) -> Result<(), String> {
    let bin = if cfg!(windows) {
        root.join(".venv-dfn").join("Scripts").join("deepFilter.exe")
    } else {
        root.join(".venv-dfn").join("bin").join("deepFilter")
    };
    if !bin.exists() {
        return Ok(());
    }
    let cache = root.join("models").join("dfn-cache");
    std::fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    if cache.join("OK").exists() && !cache.join("FAILED").exists() {
        return Ok(());
    }

    let models = root.join("models");
    let py = if cfg!(windows) {
        root.join(".venv").join("Scripts").join("python.exe")
    } else {
        root.join(".venv").join("bin").join("python")
    };
    if !py.exists() {
        return Err("Python du venv absent : DeepFilterNet ne peut pas etre prechauffe".into());
    }

    // 1 s de bruit faible en 48 kHz : entree minimale valide pour le binaire.
    let probe = models.join("dfn-probe.wav");
    let code = format!(
        "import wave,struct,random\n\
         w=wave.open(r'{}','wb')\n\
         w.setnchannels(1);w.setsampwidth(2);w.setframerate(48000)\n\
         w.writeframes(b''.join(struct.pack('<h', random.randint(-300,300)) for _ in range(48000)))\n\
         w.close()",
        probe.display()
    );
    let made = cmd(&py.to_string_lossy())
        .args(["-c", &code])
        .output()
        .map_err(|e| format!("probe wav : {e}"))?;
    if !made.status.success() {
        return Err(format!(
            "probe wav : {}",
            String::from_utf8_lossy(&made.stderr).trim()
        ));
    }

    let out = cmd(&bin.to_string_lossy())
        .arg(&probe)
        .args(["-o", &models.to_string_lossy()])
        .env("XDG_CACHE_HOME", &cache)
        .output()
        .map_err(|e| format!("DeepFilterNet ne demarre pas : {e}"))?;
    let _ = std::fs::remove_file(&probe);
    let _ = std::fs::remove_file(models.join("dfn-probe_DeepFilterNet3.wav"));

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let last = err.lines().last().unwrap_or("code de sortie non nul");
        let msg = format!(
            "DeepFilterNet : modele non telechargeable ({}) — le blend sera indisponible",
            last.trim()
        );
        let _ = std::fs::write(cache.join("FAILED"), &msg);
        return Err(msg);
    }
    let _ = std::fs::write(cache.join("OK"), b"blend operationnel\n");
    let _ = std::fs::remove_file(cache.join("FAILED"));
    Ok(())
}

/// Petit utilitaire : `prog` est `Fn`, donc on le capture par reference dans
/// une closure qui, elle, est `Fn`.
fn prog_ref<F: Fn(u8, String, String)>(f: &F) -> impl Fn(u8) + '_ {
    move |pct: u8| f(pct, String::new(), String::new())
}

#[tauri::command]
pub async fn run_setup(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    state.setup_cancelled.store(false, Ordering::SeqCst);
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        run_setup_with(|pct, stage, line| {
            let _ = app2.emit("setup-progress", SetupProgress { pct, stage, line });
        })
    })
    .await
    .map_err(|e| format!("Tâche d'installation interrompue : {e}"))?
}

#[tauri::command]
pub fn cancel_setup(state: State<AppState>) {
    state.setup_cancelled.store(true, Ordering::SeqCst);
}