<script>
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    checkEnv, enhance, cancelEnhance, onEnhanceProgress, onEnhanceDone,
    runSetup, cancelSetup, onSetupProgress,
  } from "./lib/api.js";

  let file = "";
  let out = "";
  let preset = "neutre";
  // "full" = restauration generative (stage diffusion), "denoise" = debruitage
  // seul : la voix reelle est preservee, seul le bruit part. Seul mode sur pour
  // une langue non anglaise (le stage diffusion anglicise la parole).
  let mode = "dfn";
  let clarity = false;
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
        preset,
        preview: preview ? Number(preview) : null,
        denoiseOnly: mode === "denoise",
        noClarity: !clarity,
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
  <header>
    <h1>Audio <span>Doctor</span> 2</h1>
    <p class="sub">Restauration vocale studio par CrispVoice — 100 % local, aucun envoi réseau</p>
    {#if env}
      <span class="badge">modèle : {env.model_ready ? "prêt" : "absent"}</span>
      <span class="badge">ffmpeg : {env.ffmpeg_ready ? "prêt" : "absent"}</span>
    {/if}
  </header>

  {#if error}
    <p class="err">{error}</p>
  {/if}

  {#if env && !ready}
    <section class="card">
      <h2>Installation requise</h2>
      <p class="sub">{env.hint}</p>
      <p class="sub" style="margin-top:6px">
        Télécharge ~4 Go (modèles + PyTorch CPU). Durée : 5 à 15 min selon la connexion.
      </p>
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
      {#if setupDone}
        <div class="status"><span>Installation terminée</span><b>Prêt</b></div>
      {/if}
      {#if setupLog.length}
        <pre class="log">{setupLog.join("\n")}</pre>
      {/if}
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
        <label class="field">Mode
          <select bind:value={mode} disabled={running}>
            <option value="dfn">Débruitage DeepFilterNet — rapide, voix intacte (défaut)</option>
            <option value="denoise">Débruitage Resemble — sans re-synthèse</option>
            <option value="full">Restauration complète (IA générative — voix unique)</option>
          </select>
        </label>
      </div>
      <div class="row" style="margin-top:12px">
        <label class="field">Preset
          <select bind:value={preset} disabled={running}>
            <option value="neutre">Neutre — aucune coloration (défaut)</option>
            <option value="chaud">Chaud — chaleur + présence</option>
            <option value="presence">Présence — rattrape un timbre sombre</option>
          </select>
        </label>
        <label class="field">Clarté (MossFormer2)
          <select bind:value={clarity} disabled={running}>
            <option value={true}>Activée (intelligibilité)</option>
            <option value={false}>Désactivée (timbre d'origine)</option>
          </select>
        </label>
        <label class="field">Aperçu
          <input bind:value={preview} placeholder="secondes (vide = tout)" disabled={running}
                 style="width:150px;background:var(--card);color:var(--fg);border:1px solid var(--border);border-radius:9px;padding:9px 12px;font-size:14px" />
        </label>
      </div>
      <div class="row" style="margin-top:16px">
        <button class="primary" on:click={go} disabled={!file || running || installing || !ready}>
          {running ? "Traitement…" : (mode === "denoise" ? "Débruitage seul" : "Restaurer la voix")}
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