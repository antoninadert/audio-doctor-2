# Audio Doctor 2

Interface Tauri/Svelte pour la pipeline **CrispVoice** (restauration vocale studio,
100 % locale). Le wrapper n'implémente aucun traitement audio : il pilote le moteur
CrispVoice et affiche sa progression.

## Prérequis

- Node 18+
- Rust stable (rustc ≥ 1.90 pour Tauri 2.12)
- **CrispVoice** cloné et installé (`./setup.sh`, ~9 Go)
- WebView2 (présent sur Windows 10/11)

## Lancer

```bash
npm install
npm run tauri dev      # fenêtre + hot reload
npm run tauri build    # .exe
```

## Localisation de CrispVoice

Le wrapper cherche dans cet ordre :

1. variable d'environnement `CRISPVOICE_HOME`
2. sous-dossier `CrispVoice/` à côté de l'exe (mode portable)
3. `./CrispVoice` relatif au répertoire de travail

## Mode headless

```bash
cargo build --manifest-path src-tauri/Cargo.toml
./src-tauri/target/debug/audio-doctor-2 --check
```

Imprime l'état de l'environnement (launcher, Python, modèle, ffmpeg).

## Ce que fait le moteur

`enhance` lance `enhance.py` en `spawn_blocking` (l'UI reste réactive), parse la
sortie `[chunk i/n] xx%` pour la barre de progression, et relaie les erreurs.
Sous Windows, il appelle directement `.venv/Scripts/python.exe` car le lanceur
`enhance` est un script shell POSIX.

## Limites

- Le premier lancement prend ~2 min pour 10 s d'audio (CPU, 6 threads).
- La pipeline CrispVoice est CPU-only par défaut (choix de l'amont, pas du wrapper).
- Les poids du modèle (~9 Go) ne sont pas inclus : `./setup.sh` les télécharge.