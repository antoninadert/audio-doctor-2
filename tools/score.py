#!/usr/bin/env python3
"""Score a restoration against the clean reference of the test clip.

Why not SI-SDR: the pipeline re-synthesises speech (diffusion model), so the
output is time-aligned with the reference but its waveform is legitimately
decorrelated (correlation ~0.25 on a good render). SI-SDR punishes that.

What is measured instead, on frames that the *clean* reference labels as
speech vs noise-only (the clip has 0.6 s of room tone at each end):

    snr_db              speech energy minus noise energy, both relative to the
                        same signal -> directly comparable before/after
    noise_reduction_db  how much the relative noise level dropped
    speech_change_db    how much the relative speech level moved (sanity: a
                        render that mutes the voice would look "clean")

Usage:
    python tools/score.py --reference clean.wav --baseline noisy.wav \
        --require-noise-reduction 6 processed.mp3
"""

import argparse
import json
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np

FRAME = 441          # 10 ms @ 44.1 kHz
SILENCE_MARGIN = 40  # dB below the loudest frame => not speech


def ffmpeg_exe() -> str:
    try:
        import imageio_ffmpeg

        return imageio_ffmpeg.get_ffmpeg_exe()
    except Exception:  # noqa: BLE001 - fall back to PATH
        return "ffmpeg"


def decode(path: Path, dst: Path) -> np.ndarray:
    """Decode anything ffmpeg understands to mono 44.1 kHz float32."""
    subprocess.run(
        [ffmpeg_exe(), "-hide_banner", "-loglevel", "error", "-y", "-i", str(path),
         "-ac", "1", "-ar", "44100", "-c:a", "pcm_f32le", str(dst)],
        check=True,
    )
    import soundfile as sf

    audio, _ = sf.read(str(dst), dtype="float32")
    return np.asarray(audio, dtype=np.float64)


def frame_db(x: np.ndarray) -> np.ndarray:
    n = len(x) // FRAME
    frames = x[: n * FRAME].reshape(n, FRAME)
    rms = np.sqrt(np.mean(frames**2, axis=1)) + 1e-12
    return 20 * np.log10(rms)


def levels_db(x: np.ndarray, mask: np.ndarray) -> tuple[float, float]:
    """Absolute dB of the speech frames and of the noise-only frames."""
    # Le masque vient de la reference ; un rendu legerement plus long (ou plus
    # court) ne doit pas faire echouer la mesure.
    m = min(len(x) // FRAME, len(mask))
    frames = x[: m * FRAME].reshape(m, FRAME)
    speech = frames[mask[:m]]
    noise = frames[~mask[:m]]
    db = lambda a: 10 * np.log10(float(np.mean(a**2)) + 1e-20)  # noqa: E731
    return db(speech), db(noise)


def loudness(path: Path) -> dict:
    proc = subprocess.run(
        [ffmpeg_exe(), "-hide_banner", "-nostats", "-i", str(path),
         "-af", "loudnorm=print_format=json", "-f", "null", "-"],
        capture_output=True, text=True, check=True,
    )
    text = proc.stderr
    start, end = text.rfind("{"), text.rfind("}")
    if start == -1 or end <= start:
        return {}
    try:
        raw = json.loads(text[start:end + 1])
        return {
            "lufs": float(raw.get("input_i", "nan")),
            "true_peak_db": float(raw.get("input_tp", "nan")),
        }
    except (ValueError, TypeError):
        return {}


def measure(path: Path, mask: np.ndarray) -> dict:
    with tempfile.TemporaryDirectory() as tmp:
        x = decode(path, Path(tmp) / "a.wav")
    speech_db, noise_db = levels_db(x, mask)
    return {
        "speech_db": round(speech_db, 2),
        "noise_db": round(noise_db, 2),
        "snr_db": round(speech_db - noise_db, 2),
        "duration_s": round(len(x) / 44100, 2),
        **{k: round(v, 2) for k, v in loudness(path).items()},
    }


def speech_mask(reference: Path) -> np.ndarray:
    """Frames the clean reference calls speech (everything else is room tone)."""
    with tempfile.TemporaryDirectory() as tmp:
        ref = decode(reference, Path(tmp) / "ref.wav")
    db = frame_db(ref)
    return db > (db.max() - SILENCE_MARGIN)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--reference", required=True, type=Path,
                    help="clean speech, defines which frames are speech")
    ap.add_argument("--baseline", type=Path, help="the noisy input, for comparison")
    ap.add_argument("--require-noise-reduction", type=float, default=None,
                    help="exit 1 unless relative noise drops by this many dB")
    ap.add_argument("processed", type=Path)
    args = ap.parse_args()

    files = [args.reference, args.processed] + ([args.baseline] if args.baseline else [])
    for p in files:
        if not p.exists():
            print(json.dumps({"error": f"missing file: {p}"}))
            return 2

    mask = speech_mask(args.reference)
    report = {"reference": str(args.reference), "processed": str(args.processed)}
    after = measure(args.processed, mask)

    if args.baseline:
        before = measure(args.baseline, mask)
        report["noisy"] = before
        report["noise_reduction_db"] = round(before["noise_db"] - after["noise_db"], 2)
        report["speech_change_db"] = round(after["speech_db"] - before["speech_db"], 2)
        report["snr_before_db"] = before["snr_db"]
        report["snr_after_db"] = after["snr_db"]
    report["output"] = after
    print(json.dumps(report, indent=2))

    if args.require_noise_reduction is not None:
        if not args.baseline:
            print("--require-noise-reduction needs --baseline", file=sys.stderr)
            return 2
        if report["noise_reduction_db"] < args.require_noise_reduction:
            print(
                f"FAIL: noise only dropped {report['noise_reduction_db']:+.2f} dB "
                f"(required {args.require_noise_reduction:+.2f} dB)",
                file=sys.stderr,
            )
            return 1
        if not -30.0 < report["speech_change_db"] < 30.0:
            print(f"FAIL: speech level moved {report['speech_change_db']:+.2f} dB", file=sys.stderr)
            return 1
        print(
            f"OK: noise {report['noise_reduction_db']:+.2f} dB, "
            f"speech {report['speech_change_db']:+.2f} dB, "
            f"SNR {report['snr_before_db']:.1f} -> {report['snr_after_db']:.1f} dB",
            file=sys.stderr,
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
