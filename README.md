# Audio Doctor 2

Interface Tauri/Svelte pour la pipeline **CrispVoice** (restauration vocale studio,
100 % locale). Le wrapper n'implémente aucun traitement audio : il pilote le moteur
CrispVoice et affiche sa progression.

## Prérequis

- Node 18+
- Rust stable (rustc ≥ 1.90 pour Tauri 2.12)
- WebView2 (présent sur Windows 10/11)
- CrispVoice : instalable depuis l'app (« Installer CrispVoice ») ou
  `audio-doctor-2 --setup`. Aucun git, aucun bash requis.

## Lancer

```bash
npm install
npm run tauri dev      # fenêtre + hot reload
npm run tauri build    # .exe (les installeurs msi/nsis en plus)
npm run tauri build -- --no-bundle   # juste l'exe
```

## Localisation de CrispVoice

Le wrapper cherche dans cet ordre :

1. variable d'environnement `CRISPVOICE_HOME`
2. sous-dossier `CrispVoice/` à côté de l'exe (mode portable)
3. `./CrispVoice` relatif au répertoire de travail

## Modes CLI headless

Les mêmes commandes que celles utilisées par la CI (`--no-bundle` puis
`--setup`, `--analyze`). Utiles pour diagnostiquer une machine sans ouvrir l'UI.

```bash
audio-doctor-2 --check                  # état de l'environnement (JSON)
audio-doctor-2 --setup                  # installe CrispVoice sans interface
audio-doctor-2 --render in.wav out.mp3  # rendu simple
audio-doctor-2 --analyze in.wav         # rendu + mesures avant/après (JSON)
```

Options de rendu : `--preview <secondes>` (traite seulement le début du fichier),
`--preset podcast|natural`. `--analyze` accepte `--out <fichier>` et écrit
`<nom>_studio.mp3` à côté de l'entrée par défaut.

`--analyze` mesure chaque fichier avec les mêmes outils que la pipeline (EBU R128
via `loudnorm`, crête/RMS via `astats`, durée/codec via `ffprobe` — l'ffprobe
embarqué dans l'exe) et imprime un rapport JSON : loudness, true peak, LRA,
crête, RMS, durée, et le gain de loudness appliqué par le mastering.

## Ce que fait le moteur

`enhance` lance `enhance.py` en `spawn_blocking` (l'UI reste réactive), parse la
sortie `[chunk i/n] xx%` pour la barre de progression, et relaie les erreurs.
Sous Windows, il appelle directement `.venv/Scripts/python.exe` car le lanceur
`enhance` est un script shell POSIX.

`resemble_enhance` importe `deepspeed` au chargement du modèle, alors que
deepspeed ne sert qu'à l'entraînement et exige un compilateur C++. L'installeur
écrit donc un **stub** `deepspeed` dans le venv (inference uniquement) ; il est
reposé à chaque rendu, et `--check` expose `"deepspeed_stub": true` seulement si
`import deepspeed` réussit réellement.

Le deuxième étage du modèle est **génératif** : il ne « nettoie » pas le signal,
il le **re-synthétise** (diffusion), donc il peut produire une voix propre aux
mots vides. L'ancre qui garde la voix réelle est le blend DeepFilterNet (25 %
de l'original débruité, préservant la phase). `dfn_ready` dans `--check` dit si
ce blend est disponible ; sans lui la sortie est 100 % régénérée.

## Vidéo : le son change, l'image reste

Le moteur CrispVoice ne produit que de l'audio. Quand tu choisis une sortie
`.mp4`, `.m4v`, `.mov`, `.mkv` ou `.avi`, l'app :

1. restaure le son dans un AAC temporaire,
2. remuxe la **piste vidéo d'origine copiée telle quelle** (`-c:v copy`, aucun
   réencodage, md5 du flux identique) par-dessus ce nouvel audio,
3. supprime le temporaire.

La vidéo est donc bit pour bit celle d'entrée, seule la bande-son est traitée.
Sans ça, une sortie MP4 contenait du PCM brut sans image — illisible dans le
Lecteur multimédia Windows. `--analyze` signale `has_video` avant/après, et
une entrée vidéo garde son extension dans le nom de sortie par défaut
(`clip_studio.mp4`).

## Tests

`.github/workflows/windows.yml` construit l'exe sur un vrai runner Windows,
installe CrispVoice avec notre installeur natif, puis restaure un extrait de
5 s de voix bruitée (`ci-assets/`, voir son README) et vérifie objectivement que
le bruit baisse sans toucher au niveau de la voix (`tools/score.py`).

En local, la notation d'un rendu existant :

```bash
python tools/score.py --reference ci-assets/podcast_clean.wav \
    --baseline ci-assets/podcast_noisy.wav --require-noise-reduction 4 out.mp3
```

## Limites

- Le premier lancement prend ~1 min pour 10 s d'audio (CPU, 6 threads).
- La pipeline CrispVoice est CPU-only par défaut (choix de l'amont, pas du wrapper).
- Les poids du modèle (~900 Mo) ne sont pas inclus : l'installation les télécharge.
