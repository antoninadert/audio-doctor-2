<script>
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    checkEnv, enhance, cancelEnhance, onEnhanceProgress, onEnhanceDone,
    runSetup, cancelSetup, onSetupProgress,
  } from "./lib/api.js";

  let file = "";
  let out = "";
  // Deux réglages seulement. La coloration (EQ) est une compensation mesurée
  // du dégât spectral de DeepFilterNet : elle s'applique toujours, sans choix.
  // La restauration générative a été retirée de l'UI : elle réécrit la parole
  // (72,7 % des mots modifiés sur nos mesures).
  let engine = "dfn2";
  let denoise = "max";
  let density = "aucune";
  let eq = "ancienne";
  let preview = "";
  let running = false;
  let pct = 0;
  let stage = "";
  let log = [];
  let error = "";
  let env = null;

  // État de l'installation
  let installing = false;
  let setupPct = 0;
  let setupStage = "";
  let setupLog = [];
  let setupDone = false;

  onMount(() => {
    refreshEnv();

    onEnhanceProgress((p) => {
      pct = p.pct;
      if (p.line) log = [...log.slice(-160), p.line];
      if (p.stage) stage = p.stage;
    });
    onEnhanceDone((d) => {
      running = false;
      pct = 100;
      stage = "Terminé";
      log = [...log, `OK → ${d.output}`];
    });

    onSetupProgress((p) => {
      setupPct = p.pct;
      // On alimente les DEUX journaux : celui de l'installation et le journal
      // principal, sinon l'utilisateur voit « en attente » pendant l'install.
      if (p.line) {
        setupLog = [...setupLog.slice(-200), p.line];
        log = [...log.slice(-160), p.line];
      }
      if (p.stage) setupStage = p.stage;
    });
  });

  async function refreshEnv() {
    try { env = await checkEnv(); } catch (e) { error = String(e); }
  }

  async function pick() {
    const sel = await open({
      multiple: false,
      filters: [{ name: "Audio", extensions: ["mp3","wav","m4a","aac","flac","ogg","mp4","mov","mkv"] }],
    });
    if (sel) {
      file = sel;
      out = sel.replace(/(\.[^.]+)$/, "_studio$1");
      error = "";
      log = [];
      pct = 0;
    }
  }

  async function go() {
    if (!file) return;
    running = true;
    error = "";
    log = [];
    pct = 0;
    stage = "Préparation…";
    try {
      await enhance({
        input: file,
        output: out,
        engine,
        denoiseLevel: denoise,
        density,
        eq,
        preview: preview ? Number(preview) : null,
      });
    } catch (e) {
      error = String(e);
      running = false;
      stage = "Échec";
    }
  }

  async function stop() {
    try { await cancelEnhance(); } catch (e) { error = String(e); }
  }

  async function install() {
    installing = true;
    setupDone = false;
    setupLog = [];
    log = [];
    setupPct = 0;
    setupStage = "Démarrage…";
    error = "";
    try {
      await runSetup();
      setupDone = true;
      await refreshEnv();
    } catch (e) {
      error = String(e);
    }
    installing = false;
  }

  async function stopInstall() {
    try { await cancelSetup(); } catch (e) { error = String(e); }
  }

  $: ready = env && env.launcher && env.python && env.model_ready && env.ffmpeg_ready;
</script>

<main>
  {#if error}
    <p class="err">{error}</p>
  {/if}

  {#if env && !ready}
    <section class="card">
      <h2>Installation requise</h2>
      <p class="sub">{env.hint}</p>
      <div class="row" style="margin-top:16px">
        <button class="primary" on:click={install} disabled={installing}>
          {installing ? "Installation…" : "Installer CrispVoice"}
        </button>
        {#if installing}<button class="ghost" on:click={stopInstall}>Annuler</button>{/if}
      </div>
      {#if installing || setupPct > 0}
        <div class="bar"><div class="fill" style={`width:${setupPct}%`}></div></div>
        <div class="status"><span>{setupStage}</span><b>{setupPct}%</b></div>
      {/if}
      {#if setupLog.length}<pre class="log">{setupLog.join("\n")}</pre>{/if}
    </section>
  {/if}

  <section class="card">
    <div class="row">
      <button on:click={pick} disabled={running || installing}>Choisir un fichier…</button>
      <span class="path">{file || "Aucun fichier"}</span>
    </div>
  </section>

  <section class="grid">
    <div class="card">
      <h2>Réglages</h2>
      <div class="row">
        <label class="field">Moteur de débruitage
          <select bind:value={engine} disabled={running}>
            <option value="dfn2">DFN2 (Python) — précis, fond naturel (défaut)</option>
            <option value="dfn3">DFN3 (Rust) — rapide, portillonne les silences</option>
          </select>
        </label>
      </div>
      <div class="row" style="margin-top:12px">
        <label class="field">Débruitage
          <select bind:value={denoise} disabled={running}>
            <option value="leger">Léger — 15 dB, garde le plus de voix</option>
            <option value="equilibre">Équilibré — 30 dB, garde le souffle</option>
            <option value="fort">Fort — 60 dB</option>
            <option value="max">Maximum — 100 dB (défaut, comme avant)</option>
          </select>
        </label>
      </div>
      <div class="row" style="margin-top:12px">
        <label class="field">Coloration
          <select bind:value={eq} disabled={running}>
            <option value="ancienne">Ancienne (défaut) — +1,2@180 +1,5@3k</option>
            <option value="mesuree">Mesurée — compense DFN, plus claire</option>
          </select>
        </label>
        <label class="field">Densité de la voix
          <select bind:value={density} disabled={running}>
            <option value="aucune">Aucune (défaut) — dynamique d'origine</option>
            <option value="legere">Légère</option>
            <option value="marque">Marquée — remonte le fond, à éviter sur du bruit</option>
          </select>
        </label>
        <label class="field">Aperçu
          <input bind:value={preview} placeholder="secondes (vide = tout)" disabled={running}
                 style="width:150px;background:var(--card);color:var(--fg);border:1px solid var(--border);border-radius:9px;padding:9px 12px;font-size:14px" />
        </label>
      </div>
      <div class="row" style="margin-top:16px">
        <button class="primary" on:click={go} disabled={!file || running || installing || !ready}>
          {running ? "Traitement…" : "Restaurer la voix"}
        </button>
        {#if running}<button class="ghost" on:click={stop}>Annuler</button>{/if}
      </div>
      {#if running || pct > 0}
        <div class="bar"><div class="fill" style={`width:${pct}%`}></div></div>
        <div class="status"><span>{stage}</span><b>{pct}%</b></div>
      {/if}
      {#if !ready && !installing}
        <p class="sub" style="margin-top:12px">Installe CrispVoice pour activer la restauration.</p>
      {/if}
    </div>

    <div class="card">
      <h2>Journal {installing ? "de l'installation" : "du moteur"}</h2>
      <pre class="log">{log.length ? log.join("\n") : (installing ? "Démarrage…" : "En attente…")}</pre>
    </div>
  </section>
</main>
