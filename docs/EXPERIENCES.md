# Journal des expériences

Tout ce qui a été essayé sur ce projet, avec les chiffres mesurés — les pistes
qui ont marché comme celles qui ont échoué. L'objectif est qu'on ne refasse pas
deux fois la même erreur, et qu'on sache **pourquoi** les réglages par défaut
sont ceux-là.

Le matériel de référence est un enregistrement réel : voix française, plusieurs
locuteurs, fond constant, réverbération de pièce, niveau très faible (−39 LUFS),
crête à −15 dB.

---

## 1. Le résumé, en une table

| technique | résultat mesuré | décision |
|---|---|---|
| DeepFilterNet (DFN) seul | SNR 7,5 → 24,1 dB, 98,6 % des mots préservés | ✅ cœur de la pipeline |
| Remux vidéo `-c:v copy` | image non réencodée | ✅ toujours |
| Gain d'entrée à −23 LUFS | mots modifiés 40,0 % → 28,6 % | ✅ toujours |
| EQ de compensation de DFN | centroïde 2572 → 3144 Hz | ✅ fixe, non exposée |
| Densité multibande 400–4 000 Hz | centroïde +263 Hz, LRA 6,8 → 7,1, mots intacts | ✅ option, **marquée par défaut** |
| Atténuation limitée à 30 dB | 38,7 dB de SNR, contre 56 dB pour l'ancien défaut à 100 dB | ⚠️ audible en bruit résiduel : défaut passé à **60 dB** |
| DFN in-process (`deep-filter-rt`) | 657 Mo → 113 Mo, 25,8 s → 3,0 s CPU | ✅ remplace le Python |
| Progression continue par étape | 48 événements au lieu de 5 sur 40 s | ✅ |
| Resemble Enhance (génératif) | **72,7 %** des mots modifiés | ❌ retiré de l'UI |
| MossFormer2 (clarté) | centroïde −1198 Hz | ❌ retiré |
| Saturation tanh | aucun effet perçu | ❌ retiré |
| `adeclick` | doux : rien ; fort : −6 à −9 dB d'aigu | ❌ retiré |
| Preset « chaud » (+1,2 dB) | inaudible | ❌ remplacé par l'EQ mesurée |
| SI-SDR comme métrique | −12 dB sur un rendu correct | ❌ rejeté |

---

## 2. Ce qui a marché

### 2.1 DeepFilterNet comme étage de débruitage

Modèle **discriminatif** : il applique un masque sur le spectre, il ne
régénère pas de parole. C'est la raison pour laquelle il ne peut pas inventer
de mots, contrairement aux modèles génératifs testés ensuite.

Mesures sur le fixture 5 s à SNR 7,5 dB : bruit −12,2 dB, voix +4,4 dB,
SNR 24,1 dB, **98,6 % des mots identiques** (contrôle ASR).

### 2.2 Le remux vidéo plutôt que le réencodage

`-c:v copy` + piste AAC remplacée : l'image reste bit pour bit celle de
l'utilisateur. Sans cela, le pipeline produisait soit un MP4 illisible (PCM brut
dans un conteneur MP4), soit une vidéo réencodée.

### 2.3 Le gain d'entrée avant les modèles

Un fichier à −39 LUFS n'offre pas de point d'appui suffisant : normalisé à
−23 LUFS (`loudnorm=I=-23:TP=-2`), le taux de mots modifiés par l'étage
génératif passe de **40,0 % à 28,6 %**. C'est le gain le plus rentable de tout
le projet, et il ne coûte rien.

### 2.4 L'EQ de compensation (mesurée, pas devinée)

DFN n'est pas neutre spectralement. Écart mesuré par bande sur un
enregistrement réel (niveau aligné) :

| bande | 100–300 | 300–1k | 1–3k | 3–6k | 6–9k | 9–12k | 12–16k |
|---|---|---|---|---|---|---|---|
| DFN | +3,6 | +4,4 | −1,6 | −4,0 | −0,3 | +1,3 | −3,4 |

Il **ajoute** du bas-médium et **retire** de la présence et de l'air : le
centroïde tombe de 3839 à 2572 Hz, d'où une voix « fermée ». L'EQ appliquée est
l'inverse exact de ce déficit : −3 dB à 420 Hz, +3,5 dB à 3,5 kHz, +2 dB à
9 kHz, +2 dB à 12 kHz. Résultat : centroïde 3144 Hz.

### 2.5 La densité multibande (le réglage validé à l'écoute)

Compression du **médium seul** (400–4 000 Hz) via `acrossover` + `acompressor`,
graves, aigus et silences intacts.

| dosage | centroïde | LRA | mots préservés |
|---|---|---|---|
| aucune | 3144 Hz | 6,80 | 18,4 % (plancher) |
| légère (1,3:1) | 3218 Hz | 6,50 | intact |
| **marquée (2,0:1)** | **3407 Hz** | **7,10** | **18,4 %** |

C'est une opération de dynamique, pas de synthèse : le timbre et les mots sont
ceux de l'enregistrement par construction. C'est pour cela qu'elle a été retenue
comme option, et la version marquée comme défaut.

### 2.6 DeepFilterNet dans le processus (Rust)

`deep_filter` (crates.io) ne contient que le DSP ; `deep-filter-rt` embarque le
modèle DFN3 complet (MIT/Apache, poids inclus) via `tract`.

| | pic mémoire | CPU (40 s d'audio) |
|---|---|---|
| Python `deepFilter` | 657 Mo | 25,8 s |
| `deep-filter-rt` | **113 Mo** | **3,0 s** |

Corrélation avec la sortie Python : 0,996. Le modèle retarde sa sortie de 1440
échantillons (30 ms, mesuré en mode passe-plat) ; elles sont retirées pour
garder la synchro, il reste ~5 ms de lookahead de limiteur.

### 2.7 La progression continue

Chaque étape longue fait avancer la barre en continu (`1 − exp(−t/2,5 s)`, un
événement toutes les 400 ms, plafonné sous l'étape suivante) au lieu de rester
bloquée à 2 % pendant 95 % du temps.

---

## 3. Ce qui n'a pas marché

### 3.1 Resemble Enhance (diffusion) — le charabia

Le modèle reconstruit la parole depuis des mel-spectrogrammes. Sur un
enregistrement français réel, il **réécrit les mots** :

> original : « Justement faudrait quelqu'un pour parler… Si le relatif c'est l'absolute… »
> enhance : « Soit il faudrait qu'elles commettent pour t'arrêter, pour l'air, pour l'hum… »

| variante | écart de mots |
|---|---|
| contrôle (DFN seul) | 18,4 % |
| 32 pas de diffusion | 72,7 % |
| 64 pas de diffusion | 73,5 % |
| température `tau` 0,2 | 69,4 % |
| sans le débruiteur du modèle (`_eval_lambd = 0`) | 72,7 % |

Aucun réglage ne corrige le problème : la sortie n'a **aucune relation de forme
d'onde** avec l'entrée (corrélation mesurée : 0,005). C'est structurel.

### 3.2 Le dosage temporel — l'écho

Parce que la corrélation est nulle, un mélange « 50 % original + 50 % modèle »
n'est pas un compromis : ce sont **deux voix superposées**. C'est l'explication
mesurée des doublons et de l'écho signalés à l'écoute. Le dosage n'est possible
que spectralement.

### 3.3 Le dosage spectral — les mots reviennent, la clarté non

Appliquer le modèle **uniquement au-dessus de 4 kHz** (poids complémentaires en
cosinus surélevé) préserve la parole : 30,6 % d'écart ASR, soit le niveau du
contrôle, et le texte redevient le bon. Mais le centroïde **baisse** (2973 Hz
contre 3144) : la bande haute du modèle est plus sombre que celle de notre EQ.
Il n'apporte donc rien dans la seule zone où il est utilisable.

### 3.4 MossFormer2 (clarté)

Centroïde 3839 → 2641 Hz : il assombrit lui aussi. Appliqué **après** DFN, il ne
change presque rien (2557 Hz contre 2572). Retiré.

### 3.5 La saturation harmonique

Un waveshaper `tanh` (drive 1,6) a été testé pour la « chaleur » : aucun effet
perçu à l'écoute, et les harmoniques ajoutées ne sont pas mesurables par nos
indicateurs spectraux. Retiré.

### 3.6 `adeclick` (clics et bruits de bouche)

| réglage | centroïde | effet |
|---|---|---|
| doux (seuil 2) | 3122 Hz | aucun changement mesurable |
| fort (seuil 1,2) | 2580 Hz | aigu détruit (−6 à −9 dB de 6 à 16 kHz) |

Il confond de l'air avec des clics. À réglage utile, il ne fait rien. Retiré.

### 3.7 Les presets « chaud » et « présence »

Le preset « chaud » historique appliquait +1,2 dB à 180 Hz et +1,5 dB à 3 kHz :
**inaudible**, et il coupait en plus l'aigu alors que DFN en retire déjà. Le
preset « chaud » de l'étage génératif élargissait la LRA de 11,1 à 26,2 : la
gate se refermait sur les voix faibles. Tous remplacés par l'EQ mesurée.

### 3.8 SI-SDR comme métrique principale

−12 dB sur un rendu jugé bon : la sortie générative n'est pas corrélée en forme
d'onde avec la référence. Remplacé par des mesures de niveau bruit/voix par
trames, puis par l'écart de mots ASR avec contrôle.

### 3.9 DeepSpeed

`resemble_enhance` l'importe au chargement, mais ne l'utilise jamais en
inférence : c'est un framework d'entraînement distribué. Un stub suffit ; le
vrai paquet coûterait 500 Mo à 1 Go pour rien.

### 3.10 Le binaire autonome `deep-filter.exe`

L'archive de release fournit un binaire Windows de 27 Mo, mais il **exige un
modèle `.tar.gz` en argument** (`Could not open model tar entry`) que la release
ne fournit pas, et sa build Linux n'écrit aucun fichier dans notre conteneur.
Chemin abandonné au profit de la crate Rust, vérifiable et sans dépendance
externe.


### 3.12 Le crate Rust (DFN3) : équivalent en bruit, différent en silences

La crate `deep-filter-rt` a remplacé le binaire Python en `a9d4af8`. Sur les
sorties **brutes**, les deux modèles sont quasi équivalents en énergie :

| | 8–16 kHz | silence moyen | variabilité du silence |
|---|---|---|---|
| Python DFN2 | −53,7 dB | −93,8 dB | 3,6 dB |
| Rust DFN3 | −53,0 dB | **−240 dB** | **0,0 dB** |

Le crate n'ajoute donc pas de souffle mesurable, mais il **portillonne** : le
fond de pièce disparaît complètement entre les mots, puis revient. À l'écoute,
ce comportement s'entend comme un artefact autour de chaque mot, plus gênant
qu'un léger fond constant. Décision : les deux moteurs restent disponibles,
**DFN2 par défaut**.

### 3.13 La compression de densité remonte le fond

Sur un enregistrement réel, comparé à la même chaîne sans compression
(écoute de l'utilisateur, confirmée par la mesure) :

| | 8–16 kHz |
|---|---|
| DFN2 + ancienne EQ (référence) | −47,8 dB |
| + densité marquée | **−46,4 dB** (+1,4 dB de fond) |

Une compression réduit l'écart entre passages forts et faibles : elle remonte
donc mécaniquement le bruit pendant les pauses. Décision : densité **désactivée
par défaut** ; elle reste utile sur un enregistrement déjà propre, jamais sur
une prise bruitée.

### 3.14 Identifier l'exe de référence plutôt que se fier au souvenir

L'exe fourni par l'utilisateur (« 1.9 ») a été daté par ses chaînes :

| marqueur | présence |
|---|---|
| `equalizer=f=180:t=q:w=1.0:g=1.2` (ancien chaud) | oui |
| `equalizer=f=3500` (EQ mesurée) | non |
| `deepFilter` (Python) | oui |
| `deep_filter_rt` (crate) | non |

Conclusion : il s'agit de `f129553`, **avant** la crate et avant l'EQ mesurée.
Deux itérations avaient été perdues à supposer que `45df24e` était la référence
alors qu'il contenait déjà les deux changements.

### 3.11 Le blend « original débruité » de l'étage génératif

Mélanger 75 % de sortie générative et 25 % d'original débruité n'a pas corrigé
les mots inventés — même cause que 3.2 : les deux signaux sont incohérents.

---

## 4. Protocole de mesure

- **Écart de mots** : transcription Whisper (`small`, français) de l'original et
  du rendu, distance de Levenshtein sur les mots. **Toujours accompagné d'un
  contrôle** (DFN seul), qui donne le plancher de mesure : 18,4 % sur ce
  matériel. Un rendu sous ~25 % est considéré comme fidèle.
- **Centroïde spectral** et **LTAS par bandes** : déplacement du timbre.
- **LRA** (`loudnorm`) : dynamique conservée.
- **SNR par trames** : 90e percentile (voix) contre 10e percentile (bruit).
- La perception reste l'arbitre final : plusieurs variantes ont été écoutées
  avant d'être retenues ou écartées.

---

## 5. Licences et modèles écartés

Étude des dépôts open source qui préserveraient l'accent :

| modèle | dépôt | type | taux | licence | pourquoi écarté |
|---|---|---|---|---|---|
| **SAWT v4/v5** | `Quran-Lab/sawt-v4` | flow-matching ancré (Whisper + vecteur locuteur) | 48 kHz | **SAWT 2.1, non commercial** | licence incompatible |
| **PASE** | `cisco-open/pase` | génératif ancré phonologiquement | **16 kHz** | Apache-2.0 | perte de la bande 16–20 kHz |
| **StoRM** | `sp-uhh/storm` | diffusion, régénération stochastique | 16 kHz | MIT | 16 kHz, recherche |
| **SGMSE+** | `sp-uhh/sgmse` | diffusion score-based | 16 kHz | MIT | 16 kHz, recherche |
| **Sidon** | `sarulab-speech/Sidon` | w2v-BERT 2.0 + vocodeur | 48 kHz | à vérifier | régénère la forme d'onde |
| **LavaSR** | (via `audiosronnx`) | restauration par LLM audio | — | à vérifier | régénère la forme d'onde |
| **GTCRN / OpenNC** | sherpa-onnx, `MAkcanca/OpenNC` | ONNX minuscule, masque | 16–48 kHz | ouvertes | piste CPU légère, qualité inférieure à DFN3 |

Conclusion : aucun modèle **génératif** open source ne garantit la préservation
de l'accent ; les seuls sûrs sont discriminatifs (masque), et DFN3 est le
meilleur d'entre eux sur ce matériel.

---

## 6. Pistes non explorées

- **Séparation de sources** pour le crosstalk (plusieurs voix simultanées) :
  la chaîne actuelle ne peut pas traiter ce cas.
- **Déréverbération dédiée** : la pièce reste présente ; aucun étage dédié n'a
  été validé.
- **Sidon / LavaSR** avec le protocole du § 4 (écart de mots < 25 %) : ce sont
  des vocodeurs, donc le risque est de la même nature que Resemble Enhance, mais
  ce n'est pas mesuré.
