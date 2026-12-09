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
`--preset podcast|natural`, `--denoise-only` (saute l'étage génératif). `--analyze` accepte `--out <fichier>` et écrit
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

## Français (et autres langues non anglaises) : mode « débruitage seul »

L'étage 2 (diffusion) est **génératif** et entraîné majoritairement sur de
l'anglais : sur une voix française il « anglicise » la parole et peut inventer
des mots plausibles. Ce n'est pas un réglage à corriger, c'est la nature du
modèle.

Les deux autres étages sont **discriminatifs** — ils ne fabriquent aucun mot :

| étage | rôle | langue |
|---|---|---|
| Clarté (MossFormer2 / ClearerVoice) | intelligibilité des mots | indépendant |
| DeepFilterNet | débruitage préservant la phase (blend 25 %) | indépendant |
| diffusion (Resemble Enhance) | re-synthèse studio | anglais |

D'où le mode **Débruitage seul** (UI : *Mode* → « Débruitage seul », CLI :
`--denoise-only`) : il garde le débruitage et le mastering (EQ, compresseur,
−19 LUFS) mais saute la diffusion. La voix reste la vôtre, au mot près.

Mesuré sur le clip de test (5 s, SNR 7,5 dB) : bruit **−12,2 dB**, voix +4,4 dB,
SNR **7,5 → 24,1 dB**, loudness −17,7 LUFS — mieux que la restauration complète
sur ce cas, et sans aucun risque d'hallucination.

## Préserver le timbre de la voix

Trois éléments colorent la voix, par ordre d'impact :

| élément | effet sur le timbre | comment le couper |
|---|---|---|
| diffusion (Resemble Enhance) | remplit le spectre : **+16 dB au-dessus de 12 kHz** mesuré, centroïde +862 Hz → voix brillante, méconnaissable | `--denoise-only` |
| clarté (MossFormer2) | restauration neuronale : lisse la voix, peut la « dégraisser » | `--no-clarity` |
| mastering `podcast` | EQ basses +3,5 dB @160 Hz, air +2,5 dB @9 kHz, compresseur 2:1, `loudnorm LRA=6` | `--preset neutre` |

Le preset **neutre** ne fait que normaliser le niveau (`alimiter` + `loudnorm
I=-19:LRA=20`), sans EQ ni compression.

Réglage « timbre d'origine » — UI : Mode *Débruitage seul*, Clarté *Désactivée*,
Preset *Neutre* ; CLI :

```bash
audio-doctor-2 --render in.wav out.wav --denoise-only --no-clarity --preset neutre
```

Mesuré sur une voix française bruitée (SNR 11 dB), écart de spectre par bande
vs l'original propre, 0 → 16 kHz : **±0,5 dB** (sauf +4,8 dB à 12-16 kHz),
centroïde +327 Hz, bruit **−28,8 dB**, niveau de voix inchangé (−0,6 dB).

## Niveau d'entrée : la cause du charabia

Les modèles attendent une source autour de **−23 LUFS**. Sur un enregistrement
très faible (mesuré sur un fichier réel : **−39 LUFS**, crête −15 dB), le modèle
de diffusion n'a plus aucun point d'appui et **invente des mots** — vérifié sur
ce fichier : **40 % des mots changent** après traitement, 1,4 % avec un gain
d'entrée correct.

Le moteur normalise donc l'entrée (`loudnorm I=-23:TP=-2`) dans un WAV PCM sans
perte avant de lancer la pipeline. Un fichier bien calibré n'est pas modifié de
façon audible (gain appliqué ≈ 0), un fichier faible est simplement remis à
niveau.

## L'écho de pièce (réverbération)

Mesuré sur un enregistrement réel : la queue de réverbération (énergie restante
120-400 ms après chaque fin de mot, relative à la parole) passe de **−18,3 dB**
à **−30,2 dB** — le débruitage en retire déjà l'essentiel.

Ce qui reste est fait de **réflexions précoces** (le côté « carton » de la
pièce) : aucun débruiteur ne les enlève, il faudrait un modèle de
déréverbération dédié (WPE multicanal, ou réseau entraîné sur parole
réverbérante). Activer la clarté n'apporte que 0,6 dB et assombrit le timbre
(−300 Hz de centroïde) : ce n'est pas le bon levier.

Les valeurs par défaut sont la recette validée à l'écoute : *Débruitage seul ·
Clarté désactivée · **Preset chaud*** (chaleur + anti-réverbération). Tout est
modifiable : *Preset → Neutre* rend le timbre strictement d'origine, *Podcast /
Naturel* reviennent à la coloration « produite », et le mode *Restauration
complète* reste accessible pour les enregistrements bien calibrés.

## Ressources et progression

- **CPU** : plafonné à 60 % des cœurs (`thread_budget()`), appliqué au binaire
  DeepFilterNet (variables `OMP/MKL/OPENBLAS`), à l'étage Python (`--threads`)
  et à ffmpeg. Mesuré sur 12 cœurs : 40 s d'audio en 23 s de temps réel pour
  7,5 s de CPU.
- **Mémoire** : le débruitage tourne *dans le processus* via la crate
  `deep-filter-rt` (DeepFilterNet3, modèle embarqué, MIT/Apache). Mesuré sur un
  rendu complet : **113 Mo de pic**, contre ~700 Mo pour le script Python ;
  CPU 3,0 s contre 25,8 s pour 40 s d'audio. Plus de Python, plus de venv, plus
  de torch dans ce chemin.
- **Latence** : le modèle retarde sa sortie de 1440 échantillons (30 ms,
  mesuré en mode passe-plat). Les 30 ms sont retirées ; il reste ~5 ms de
  lookahead du limiteur, sous le seuil de perception.
- **Atténuation** : `DFN_ATTEN_LIM_DB = 30` garde ~3 % de bruit résiduel plutôt
  que de réduire les silences au silence numérique.
- **Progression** : chaque étape longue fait avancer la barre en continu
  (asymptote `1 - exp(-t/2.5s)`, un événement toutes les 400 ms, plafonné juste
  sous l'étape suivante) au lieu d'un saut unique.

## Preset « chaud » : chaleur + anti-réverbération

Troisième preset, en DSP pur (aucun modèle) : un **gate à seuil adaptatif** en tête de chaîne
(le seuil est calculé par fichier : 10e percentile des trames RMS + 8 dB,
toujours borné à 20 dB sous la parole, puis 0,002-0,08), réduction de la queue
de réverbération avant qu'elle ne soit remontée par le reste,
un léger renfort dans le grave (190 Hz +2 dB), un creux à 380 Hz, et une
atténuation de l'aigu (9-11 kHz) pour retirer le côté métallique. Pas de
compresseur : c'est lui qui ramenait la réverbération dans un premier essai.

Mesuré sur un enregistrement réel (voix + pièce réverbérante) :

| réglage | queue de réverb | centroïde | mots |
|---|---|---|---|
| preset neutre (validé) | −30,2 dB | −191 Hz | 1,4 % |
| preset chaud, seuil fixe | −41,7 dB | −536 Hz | 2,9 % |
| **preset chaud, seuil adaptatif** | **−41,9 dB** | −536 Hz | **1,4 %** |
| original | −18,3 dB | 0 | — |

Soit **23 dB de queue en moins** qu'à l'origine et une voix nettement plus
chaude. Le seuil adaptatif supprime le coût du gate : les mots restent à 1,4 %
là où un seuil fixe en modifiait 2,9 %. Sur un enregistrement bien nivelé
(voix française à −17 dB), le seuil descend tout seul et la voix reste sèche
(−53,9 dB de queue) sans pompage.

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
