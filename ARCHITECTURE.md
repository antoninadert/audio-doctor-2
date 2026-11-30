# audio-doctor-2 — Architecture

## Objectif

Envelopper la pipeline **CrispVoice** (Python, locale, privée) dans une UI Tauri v2
soignée, et valider que ça tourne sur notre machine (Linux x86_64, CPU).

## Ce que fait CrispVoice (ne pas réinventer)

`enhance.py` : décodage ffmpeg → clarté MossFormer2 (`.venv-cv`) → Resemble Enhance
(UNet denoise + CFM, `.venv`) → blend 25 % DeepFilterNet (`.venv-dfn`) → mastering
ffmpeg → encodage mp3/wav/m4a.

Sortie par défaut : `<nom>_studio.mp3`. Options utiles : `--preset podcast|natural`,
`--denoise-only`, `--preview N`, `--threads N`, `--no-clarity`, `--no-blend`.

## Principe directeur

**Le Python reste la source de vérité.** L'UI ne réimplémente rien : elle appelle
`./enhance` en subprocess et parse sa sortie. Tout changement de la pipeline se
répercute sans toucher au Rust.

## Découpage

```
audio-doctor-2/
├── package.json / vite.config.js / index.html
├── src/                      # UI Svelte
│   ├── main.js  app.css  App.svelte
│   └── lib/api.js  chains.js
├── src-tauri/
│   ├── Cargo.toml  build.rs  tauri.conf.json  capabilities/
│   ├── icons/
│   └── src/
│       ├── main.rs  lib.rs
│       ├── audio.rs      # découverte ffmpeg/ffprobe (PATH, portable, embarqué)
│       ├── probe.rs      # ffprobe : durée, codec, sample rate, canaux
│       ├── enhance.rs    # lance ./enhance, parse la progression, annulation
│       └── bundled.rs    # auto-extraction des binaires embarqués
└── crispvoice/             # la pipeline, clonée telle quelle
```

## Contrat Rust ↔ Python

`enhance.py` écrit sur stdout des lignes `[chunk i/total] NN% | elapsed … | eta … | rss …`.
Le Rust les relit, en extrait le pourcentage et l'ETA, et émet `enhance-progress`.

| Événement Tauri | Charge utile |
|---|---|
| `enhance-progress` | `{pct: u8, eta: String, chunk: String}` |
| `enhance-done` | `{output: String}` |
| `enhance-error` | `{message: String}` |

Commandes :

| Commande | Rôle |
|---|---|
| `probe_file(path)` | métadonnées du fichier source |
| `start_enhance(opts)` | lance la pipeline en arrière-plan |
| `cancel_enhance()` | tue le subprocess |

## Décisions structurantes

1. **Un seul `.exe`** : binaires ffmpeg embarqués en xz, auto-extraits dans
   `%LOCALAPPDATA%\AudioDoctor\bin` (patterns déjà validés sur audio-doctor v1).
2. **`CREATE_NO_WINDOW`** sur tous les subprocess : pas de fenêtre console.
3. **`spawn_blocking`** pour tout ce qui est long : l'UI ne gèle jamais.
4. **`custom-protocol`** activé au build : sinon l'exe cherche `localhost:5173`.
5. **Python embarqué** : `crispvoice/` est copié dans le paquet ; l'UI pointe dessus
   via `AUDIO_DOCTOR_CRISP_DIR` ou le dossier `crispvoice/` à côté de l'exe.

## Limite assumée

La première exécution télécharge ~1 Go de poids (HuggingFace) et installe torch.
C'est le prix de la qualité « studio ». L'UI doit l'annoncer clairement et afficher
la progression du setup, pas un spinner muet.