import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

// Toutes les commandes CrispVoice sont async côté Rust : l'UI ne gèle jamais.
export const checkEnv = () => invoke("check_env");

export const enhance = (args) => invoke("enhance", args);

export const cancelEnhance = () => invoke("cancel_enhance");

// Installation de CrispVoice (setup.sh) en arrière-plan.
export const runSetup = () => invoke("run_setup");
export const cancelSetup = () => invoke("cancel_setup");
export const onSetupProgress = (cb) =>
  listen("setup-progress", (e) => cb(e.payload));

// Progression : { pct, line, stage }
export const onEnhanceProgress = (cb) =>
  listen("enhance-progress", (e) => cb(e.payload));

export const onEnhanceDone = (cb) =>
  listen("enhance-done", (e) => cb(e.payload));