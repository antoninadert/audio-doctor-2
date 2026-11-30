#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // `audio-doctor-2 --check` : etat de l'environnement.
    if args.len() == 2 && args[1] == "--check" {
        let env = audio_doctor2_lib::env::check_environment();
        println!("{}", serde_json::to_string_pretty(&env).unwrap());
        return;
    }

    // `audio-doctor-2 --setup` : installe CrispVoice sans interface.
    if args.len() == 2 && args[1] == "--setup" {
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

    // `audio-doctor-2 --render <in> <out> [--preview N]` : rendu sans interface.
    // Meme code que l'UI, pour valider le pipeline en CI.
    if args.len() >= 4 && args[1] == "--render" {
        let input = args[2].clone();
        let output = args[3].clone();
        let mut preview: Option<f64> = None;
        let mut preset: Option<String> = None;
        let mut i = 4;
        while i < args.len() {
            match args[i].as_str() {
                "--preview" => {
                    i += 1;
                    preview = args.get(i).and_then(|s| s.parse().ok());
                }
                "--preset" => {
                    i += 1;
                    preset = args.get(i).cloned();
                }
                _ => {}
            }
            i += 1;
        }
        let _ = (preset, preview); // pas encore utilises par le rendu headless
        match audio_doctor2_lib::engine::render_headless(&input, &output) {
            Ok(out) => println!("OK: {out}"),
            Err(e) => {
                eprintln!("ERREUR: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    audio_doctor2_lib::run()
}