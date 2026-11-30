# ci-assets — le clip de test « podcast bruité »

Ce dossier contient l'échantillon audio sur lequel la CI prouve que la pipeline
améliore réellement une voix de podcast, et pas seulement qu'un fichier est
produit.

| Fichier | Rôle |
|---|---|
| `podcast_clean.wav` | référence : 0,6 s de silence + 3,8 s de voix + 0,6 s de silence |
| `room_noise.wav` | le bruit injecté (rose + ronflement 50 Hz), 5 s |
| `podcast_noisy.wav` | l'entrée testée : `clean + noise`, SNR ≈ 7 dB |
| `podcast_video.mp4` | la même entrée dans un conteneur vidéo (mpeg4 320×240 + cet audio) |

5 s, mono 44,1 kHz, PCM 16 bits — assez court pour tourner en CI, assez long
pour contenir de la parole continue et des zones de bruit pur.

Les 0,6 s de silence en début et fin ne sont pas décoratifs : ce sont des zones
de **bruit seul** dans `podcast_noisy.wav`. `tools/score.py` s'en sert pour
mesurer le niveau de bruit avant/après sans avoir besoin d'un détecteur
d'activité vocale (la référence propre définit quelles trames sont de la
parole).

## Régénérer

```bash
tools/make_fixture.sh          # depuis n'importe où, ffmpeg requis
```

La source de la voix est `woman_crispvoice.mp3` du dépôt CrispVoice (démo
publique, prise 3,0 s → 6,8 s). La pré-normalisation à -3 dB laisse de la marge
pour que l'addition du bruit ne sature pas.

## Pourquoi pas SI-SDR

La pipeline re-synthétise la parole (diffusion). Sur un bon rendu la sortie est
alignée temporellement et son enveloppe suit la référence, mais la forme d'onde
est légitimement décorrélée (corrélation ≈ 0,25) : SI-SDR mesurerait la
re-synthèse, pas la qualité. D'où la mesure SNR sur zones de bruit + contrôle
que le niveau de voix ne s'effondre pas.
