// Préréglages exposés à l'utilisateur. Les noms correspondent aux choix de
// `enhance.py` (--preset) et aux options de la pipeline.
export const PRESETS = {
  podcast: {
    label: "Podcast (chaud, produit)",
    desc: "Compression 2:1, air +2,5 dB @ 9 kHz, -19 LUFS. Le rendu de référence.",
    args: { preset: "podcast" },
  },
  natural: {
    label: "Naturel (dynamique)",
    desc: "Même tonalité, dynamique plus légère (ratio 1,7). Moins « produit ».",
    args: { preset: "natural" },
  },
};

export const MODES = {
  full: {
    label: "Complet (clarté + restauration)",
    desc: "MossFormer2 → Resemble Enhance → blend DeepFilterNet. Le meilleur résultat, le plus lent.",
    args: {},
  },
  denoise: {
    label: "Débruitage seul",
    desc: "Resemble Enhance denoiser uniquement, sans re-synthèse. Plus rapide, plus subtil.",
    args: { denoiseOnly: true },
  },
};