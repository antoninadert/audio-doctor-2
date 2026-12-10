# Audio Doctor 2

Restauration audio locale (Windows, Tauri + Svelte). Débruite une voix, la rend
plus claire et plus dense, et remplace la piste son **sans toucher à l'image**.

Le mode par défaut n'utilise **aucun modèle génératif** : DeepFilterNet applique
un masque sur le spectre, il ne ré-synthétise pas la parole — donc il ne peut pas
inventer de mots, quel que soit la langue.

> Tout ce qui a été essayé, réussi ou non, avec les chiffres : **[docs/EXPERIENCES.md](docs/EXPERIENCES.md)**.

## Prérequis

- Node 18+
- Rust stable (rustc ≥ 1.90 pour Tauri 2.12)
- WebView2 (présent sur Windows 10/11)
- CrispVoice : installable depuis l'app (« Installer CrispVoice ») ou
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

## Les deux réglages

L'interface n'expose que ce dont l'effet est mesuré.

### Moteur de débruitage

| moteur | modèle | mémoire | comportement des silences |
|---|---|---|---|
| **DFN2 (défaut)** | DeepFilterNet2, binaire Python du venv | ~700 Mo | fond naturel qui respire (−94 dBFS) |
| DFN3 (Rust) | DeepFilterNet3 embarqué (`deep-filter-rt`) | ~110 Mo | coupe au silence numérique (−240 dBFS) |

DFN3 est 13× plus léger et 8× plus rapide, mais son portillonnage s'entend comme
un artefact autour des mots : DFN2 reste le défaut.

### Débruitage

| cran | atténuation | usage |
|---|---|---|
| Léger | 15 dB | garde le maximum de voix et de respirations |
| Équilibré | 30 dB | ~3 % de bruit résiduel : les fins de mots restent naturelles |
| **Fort (défaut)** | **60 dB** | reproduit le niveau de bruit des versions précédentes |
| Maximum | 100 dB | aucune limite : silences au silence numérique |

Attention à la falaise : au-delà de 40 dB, le masque de DFN3 coupe les silences
au silence numérique — mesuré **−240 dBFS à 60 dB comme à 100 dB**. Entre 40 et
60 dB, il n'y a donc pas de dégradé, seulement un saut.

Sur le fixture bruité (SNR 12,5 dB), la sortie monte à 38,7 dB (30 dB) / 71,1 dB
(60 dB) / 225,6 dB (100 dB) ; l'ancien chemin Python donnait 56 dB. Sur un
enregistrement réel, 60 dB et 100 dB ramènent déjà les trames les plus calmes au
silence : au-delà de 60 dB, la différence s'entend surtout dans les respirations.

Le modèle retarde sa sortie de 1440 échantillons (30 ms, mesuré en mode
passe-plat). Elles sont retirées pour que la piste audio reste synchrone avec la
vidéo ; il reste ~5 ms de lookahead du limiteur.

### Coloration

| | filtres |
|---|---|
| **Ancienne (défaut)** | `+1,2 dB @180` `+1,5 dB @3k` — le preset « chaud » historique |
| Mesurée | `−3 @420` `+3,5 @3,5k` `+2 @9k` `+2 @12k` — l'inverse du dégât spectral de DFN |

### Densité de la voix

Compression du **médium seul** (400–4 000 Hz) : graves, aigus et silences ne
sont pas touchés.

| cran | ratio | centroïde | LRA | mots |
|---|---|---|---|---|
| **Aucune (défaut)** | — | 3144 Hz | 6,80 | 18,4 % |
| Légère | 1,3:1 | 3218 Hz | 6,50 | intact |
| Marquée | 2,0:1 | 3407 Hz | 7,10 | 18,4 % |

La compression remonte le fond sonore pendant les pauses (+1,4 dB mesuré) :
elle est donc **désactivée par défaut** et réservée aux prises déjà propres.

« 18,4 % » est le **plancher de mesure** de Whisper sur cet enregistrement
(contrôle : DFN seul). Autrement dit : la parole est intacte.

## Ce que fait la pipeline

1. **Normalisation d'entrée** à −23 LUFS : un fichier trop faible n'offre pas de
   point d'appui aux modèles (c'est la cause du « charabia » des étages
   génératifs).
2. **DeepFilterNet3**, dans le processus, modèle embarqué (crate
   `deep-filter-rt`, MIT/Apache).
3. **EQ de compensation** : DFN ajoute +4,4 dB de bas-médium et retire 4,0 dB de
   présence ainsi que 3,4 dB d'air. L'EQ applique l'inverse exact — elle n'est
   pas un goût, elle n'est donc pas exposée.
4. **Densité** (option) puis limiteur et `loudnorm I=-19`.

La vidéo n'est jamais réencodée : voir plus bas.

## Modes CLI headless

Les mêmes commandes que celles utilisées par la CI.

```bash
audio-doctor-2 --check                  # état de l'environnement (JSON)
audio-doctor-2 --setup                  # installe CrispVoice sans interface
audio-doctor-2 --render in.wav out.mp3  # rendu simple
audio-doctor-2 --analyze in.wav         # rendu + mesures avant/après (JSON)
```

Options de rendu : `--preview <secondes>`, `--denoise leger|equilibre|fort`,
`--density aucune|legere|marquee`. `--analyze` accepte `--out <fichier>` et écrit
`<nom>_studio.mp3` à côté de l'entrée par défaut.

`--analyze` mesure chaque fichier avec les mêmes outils que la pipeline (EBU R128
via `loudnorm`, crête/RMS via `astats`, durée/codec via `ffprobe` — l'ffprobe
embarqué dans l'exe) et imprime un rapport JSON : loudness, true peak, LRA,
crête, RMS, durée, et le gain de loudness appliqué par le mastering.

## Français (et autres langues non anglaises)

Le seul étage qui posait problème est **génératif** : la restauration par
diffusion de Resemble Enhance re-synthétise la parole et **réécrit les mots**
(72,7 % d'écart mesuré sur un enregistrement français réel, 73,5 % avec deux fois
plus de pas de diffusion). Il a donc été **retiré de l'interface** ; il reste
accessible en CLI pour la recherche (`--mode full`).

Les étages retenus sont **discriminatifs** — ils ne fabriquent aucun mot :

| étage | rôle | langue |
|---|---|---|
| DeepFilterNet | débruitage préservant la phase | indépendant |
| EQ de compensation | corrige le dégât spectral de DFN | indépendant |
| Densité multibande | clarté sans re-synthèse | indépendant |

Mesuré sur le clip de test (5 s, SNR 7,5 dB) : bruit **−12,2 dB**, voix +4,4 dB,
SNR **7,5 → 24,1 dB**, et **98,6 % des mots identiques**.

## Vidéo : le son change, l'image reste

Quand tu choisis une sortie `.mp4`, `.m4v`, `.mov`, `.mkv` ou `.avi` :

1. la piste son est restaurée dans un AAC temporaire,
2. la **piste vidéo d'origine est copiée telle quelle** (`-c:v copy`, aucun
   réencodage),
3. le temporaire est supprimé.

`--analyze` signale `has_video` avant/après, et une entrée vidéo garde son
extension dans le nom de sortie par défaut (`clip_studio.mp4`).

## Ressources et progression

- **CPU** : plafonné à 60 % des cœurs (`thread_budget()`), appliqué à
  DeepFilterNet, aux étages Python et à ffmpeg.
- **Mémoire** : le débruitage tourne *dans le processus* via `deep-filter-rt`
  (DeepFilterNet3, modèle embarqué). Mesuré sur un rendu complet : **113 Mo de
  pic** contre ~700 Mo pour le script Python ; CPU 3,0 s contre 25,8 s pour 40 s
  d'audio.
- **Progression** : chaque étape longue fait avancer la barre en continu
  (asymptote `1 − exp(−t/2,5 s)`, un événement toutes les 400 ms, plafonné sous
  l'étape suivante) au lieu d'un saut unique.

## Tests

`.github/workflows/windows.yml` construit l'exe sur un vrai runner Windows,
installe CrispVoice avec notre installeur natif, puis restaure un extrait de 5 s
de voix bruitée (`ci-assets/`, voir son README) et vérifie objectivement que le
bruit baisse sans toucher au niveau de la voix (`tools/score.py`).

En local, la notation d'un rendu existant :

```bash
python tools/score.py --reference ci-assets/podcast_clean.wav \
    --baseline ci-assets/podcast_noisy.wav --require-noise-reduction 4 out.mp3
```

## Journal des expériences

Toutes les pistes explorées — y compris celles qui ont échoué — sont
documentées dans **[docs/EXPERIENCES.md](docs/EXPERIENCES.md)** : chiffres,
protocole de mesure, modèles écartés (et leurs licences), et ce qui reste à
explorer. C'est le document à lire avant de proposer un nouveau réglage :
plusieurs pistes évidentes (saturation, dé-click, clarté MossFormer2, dosage du
génératif) y sont déjà mesurées comme non concluantes.

## Limites

- Le premier lancement prend ~1 min pour 10 s d'audio (CPU, 6 threads).
- La pipeline est CPU-only par défaut (choix de l'amont, pas du wrapper).
- Les poids du modèle (~900 Mo) ne sont pas inclus : l'installation les télécharge.
- Le crosstalk (plusieurs voix simultanées) n'est pas traité : il faudrait un
  modèle de séparation de sources.
- La réverbération de pièce est atténuée mais pas supprimée : aucun étage de
  déréverbération dédié n'a été validé.
