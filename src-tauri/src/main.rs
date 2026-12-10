#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Point d'entree : trois modes CLI headless (utilises par la CI et le
// diagnostic) + l'interface graphique par defaut.

fn usage() -> ! {
    eprintln!(
        "Usage :
  audio-doctor-2                       interface graphique
  audio-doctor-2 --check               etat de l'environnement (JSON)
  audio-doctor-2 --setup               installe CrispVoice sans interface
  audio-doctor-2 --render <in> <out>   rendu headless
  audio-doctor-2 --analyze <in>        rendu + mesures avant/apres (JSON)

Options de rendu : --mode dfn|denoise|full (defaut : dfn)
  --preview <s>  --engine dfn2|dfn3 (defaut : dfn2)  --denoise leger|equilibre|fort|max (defaut : max)
  --density aucune|legere|marquee (defaut : marquee)  --no-clarity"
    );
    std::process::exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let sub = args.get(1).map(|s| s.as_str()).unwrap_or("");

    // Options communes aux modes headless (`--preview 4`, `--preset natural`).
    let mut preview: Option<f64> = None;
    let mut preset: Option<String> = None;
    let mut out: Option<String> = None;
    let mut denoise_only = false;
    let mut no_clarity = false;
    // Mode par defaut : DeepFilterNet seul.
    let mut mode: String = "dfn".to_string();
    let mut engine_name = audio_doctor2_lib::engine::DEFAULT_ENGINE.to_string();
    let mut denoise = audio_doctor2_lib::engine::DEFAULT_DENOISE.to_string();
    let mut density = audio_doctor2_lib::engine::DEFAULT_DENSITY.to_string();
    let mut eq = audio_doctor2_lib::engine::DEFAULT_EQ.to_string();
    let mut positional: Vec<String> = Vec::new();
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--preview" => {
                preview = args.get(i + 1).and_then(|s| s.parse().ok());
                i += 2;
            }
            "--preset" => {
                preset = args.get(i + 1).cloned();
                i += 2;
            }
            "--engine" => {
                engine_name = args.get(i + 1).cloned().unwrap_or(engine_name);
                i += 1;
            }
            "--eq" => {
                eq = args.get(i + 1).cloned().unwrap_or(eq);
                i += 1;
            }
            "--denoise" => {
                denoise = args.get(i + 1).cloned().unwrap_or(denoise);
                i += 1;
            }
            "--density" => {
                density = args.get(i + 1).cloned().unwrap_or(density);
                i += 1;
            }
            "--mode" => {
                mode = args.get(i + 1).cloned().unwrap_or_else(|| "dfn".into());
                i += 2;
            }
            "--denoise-only" => {
                denoise_only = true;
                mode = "denoise".to_string();
                i += 1;
            }
            "--no-clarity" => {
                no_clarity = true;
                i += 1;
            }
            "--out" | "-o" => {
                out = args.get(i + 1).cloned();
                i += 2;
            }
            other => {
                positional.push(other.to_string());
                i += 1;
            }
        }
    }

    match sub {
        // `--check` : etat de l'environnement.
        "--check" => {
            let env = audio_doctor2_lib::env::check_environment();
            println!("{}", serde_json::to_string_pretty(&env).unwrap());
            return;
        }

        // `--setup` : installe CrispVoice sans interface.
        "--setup" => {
            match audio_doctor2_lib::installer::run_setup_with(|pct, stage, line| {
                if stage.is_empty() {
                    println!("{line}");
                } else {
                    println!("[{pct:3}%] {stage}");
                }
            }) {
                Ok(msg) => println!("OK: {msg}"),
                Err(e) => {
                    eprintln!("ERREUR: {e}");
                    std::process::exit(1);
                }
            }
            return;
        }

        // `--render <in> <out>` : rendu sans interface, meme code que l'UI.
        "--render" => {
            if positional.len() < 2 {
                usage();
            }
            let (input, output) = (&positional[0], &positional[1]);
            let preset = preset.unwrap_or_else(|| "neutre".to_string());
            // Mode par defaut : DeepFilterNet seul.
            let r = if mode == "dfn" {
                audio_doctor2_lib::engine::render_dfn(input, output, &engine_name, &denoise, &density, &eq, preview, &|pct, stage| {
                    eprintln!("[{pct:3}%] {stage}");
                })
            } else {
                audio_doctor2_lib::engine::render_output(
                    input,
                    output,
                    Some(&preset),
                    preview,
                    denoise_only,
                    no_clarity,
                )
            };
            match r {
                Ok(o) => println!("OK: {o}"),
                Err(e) => {
                    eprintln!("ERREUR: {e}");
                    std::process::exit(1);
                }
            }
            return;
        }

        // `--analyze <in> [--out x.mp3]` : rendu + mesures avant/apres.
        "--analyze" => {
            let Some(input) = positional.first() else {
                usage();
            };
            let preset = preset.unwrap_or_else(|| "chaud".to_string());
            match audio_doctor2_lib::analyze::run(
                input,
                out.as_deref(),
                Some(&preset),
                preview,
                denoise_only,
                no_clarity,
                Some(&mode),
            ) {
                Ok(report) => match serde_json::to_string_pretty(&report) {
                    Ok(j) => println!("{j}"),
                    Err(e) => {
                        eprintln!("ERREUR: {e}");
                        std::process::exit(1);
                    }
                },
                Err(e) => {
                    eprintln!("ERREUR: {e}");
                    std::process::exit(1);
                }
            }
            return;
        }

        "" => {}
        "--help" | "-h" => usage(),
        other => {
            eprintln!("argument inconnu : {other}");
            usage();
        }
    }

    audio_doctor2_lib::run()
}
