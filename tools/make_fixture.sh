#!/usr/bin/env bash
# Regénère ci-assets/podcast_{clean,noisy}.wav + room_noise.wav.
#
# Le clip : 0,6 s silence + 3,8 s de voix + 0,6 s silence, bruit rose continu
# + ronflement 50 Hz injecté à SNR ≈ 7 dB.
set -euo pipefail

cd "$(dirname "$0")/.."
OUT=ci-assets
VOICE="${VOICE:-$HOME/Users/big/Hermes/crispvoice/demo/woman_crispvoice.mp3}"

if [ ! -f "$VOICE" ]; then
  echo "voix source introuvable : $VOICE (définis VOICE=...)" >&2
  exit 1
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# 1. parole (3,8 s) + silence 0,6 s de chaque côté
ffmpeg -y -hide_banner -loglevel error -ss 3 -t 3.8 -i "$VOICE" \
  -ac 1 -ar 44100 -af "volume=-3dB" -c:a pcm_s16le "$tmp/speech.wav"
ffmpeg -y -hide_banner -loglevel error -f lavfi -i "anullsrc=r=44100:cl=mono" \
  -t 0.6 -c:a pcm_s16le "$tmp/pad.wav"
ffmpeg -y -hide_banner -loglevel error -i "$tmp/pad.wav" -i "$tmp/speech.wav" -i "$tmp/pad.wav" \
  -filter_complex "[0:a][1:a][2:a]concat=n=3:v=0:a=1[o]" -map "[o]" \
  -ac 1 -ar 44100 -c:a pcm_s16le "$OUT/podcast_clean.wav"

# 2. bruit de fond continu
ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i "anoisesrc=color=pink:duration=5:amplitude=0.18:seed=42" \
  -f lavfi -i "sine=frequency=50:duration=5" \
  -filter_complex "[0:a]volume=0.75[a];[1:a]volume=0.06[b];[a][b]amix=inputs=2:duration=first:normalize=0[n]" \
  -map "[n]" -ac 1 -ar 44100 -c:a pcm_s16le "$OUT/room_noise.wav"

# 3. mélange à SNR ≈ 7 dB
ffmpeg -y -hide_banner -loglevel error -i "$OUT/podcast_clean.wav" -i "$OUT/room_noise.wav" \
  -filter_complex "[1:a]volume=1.25[nz];[0:a][nz]amix=inputs=2:duration=first:normalize=0:weights=1 1[m]" \
  -map "[m]" -ac 1 -ar 44100 -c:a pcm_s16le "$OUT/podcast_noisy.wav"

ls -lh "$OUT"/podcast_*.wav "$OUT"/room_noise.wav

# 4. la meme entree dans un conteneur video (pour le test « video preservee »)
ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i "testsrc2=size=320x240:rate=10:duration=5" -i "$OUT/podcast_noisy.wav" \
  -map 0:v -map 1:a -c:v mpeg4 -q:v 16 -c:a aac -b:a 96k -shortest -movflags +faststart \
  "$OUT/podcast_video.mp4"
ls -lh "$OUT"/podcast_video.mp4
