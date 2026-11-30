#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // Mode headless : `audio-doctor-2 --check` imprime l'état de l'environnement.
    if args.len() == 2 && args[1] == "--check" {
        let env = audio_doctor2_lib::env::check_environment();
        println!("{}", serde_json::to_string_pretty(&env).unwrap());
        return;
    }
    // Mode headless : `audio-doctor-2 --setup` installe sans interface.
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
    audio_doctor2_lib::run()
}
