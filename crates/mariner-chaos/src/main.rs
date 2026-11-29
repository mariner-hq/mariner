//! `mariner-chaos` — run the R5 fault-injection scenarios.
//!
//! Usage:
//!   cargo run -p mariner-chaos -- --scenario all
//!   cargo run -p mariner-chaos -- --scenario shutdown_sigterm_reaps_child
//!   cargo run -p mariner-chaos -- --list

use std::process::ExitCode;
use std::time::Instant;

use mariner_chaos::scenarios::{self, Scenario};

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut selected: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--list" => {
                print_list(&scenarios::all());
                return ExitCode::SUCCESS;
            }
            "--scenario" => {
                index += 1;
                match args.get(index) {
                    Some(name) => selected = Some(name.clone()),
                    None => {
                        eprintln!("--scenario requires a name (or `all`)");
                        return ExitCode::from(2);
                    }
                }
            }
            "--help" | "-h" => {
                print_help();
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown argument: {other}");
                print_help();
                return ExitCode::from(2);
            }
        }
        index += 1;
    }

    let all = scenarios::all();
    let chosen: Vec<Scenario> = match selected.as_deref() {
        None | Some("all") => all,
        Some(name) => all
            .into_iter()
            .filter(|scenario| scenario.name == name)
            .collect(),
    };
    if chosen.is_empty() {
        eprintln!("unknown scenario; use --list");
        return ExitCode::from(2);
    }

    let total = chosen.len();
    let mut failed = 0usize;
    for scenario in chosen {
        let started = Instant::now();
        match (scenario.run)().await {
            Ok(()) => println!(
                "PASS  {:<42} {:>5} ms",
                scenario.name,
                started.elapsed().as_millis()
            ),
            Err(error) => {
                failed += 1;
                eprintln!(
                    "FAIL  {:<42} {:>5} ms\n      {error}",
                    scenario.name,
                    started.elapsed().as_millis()
                );
            }
        }
    }

    if failed == 0 {
        println!("\nAll {total} chaos scenarios passed.");
        ExitCode::SUCCESS
    } else {
        eprintln!("\n{failed} of {total} chaos scenarios failed.");
        ExitCode::FAILURE
    }
}

fn print_list(scenarios: &[Scenario]) {
    for scenario in scenarios {
        println!("{:<42} {}", scenario.name, scenario.description);
    }
}

fn print_help() {
    println!(
        "mariner-chaos — R5 failure-injection harness\n\n\
         Options:\n\
           --scenario <name|all>  run one scenario or every scenario (default: all)\n\
           --list                 list scenario names and descriptions\n\
           --help                 show this help\n\n\
         This tool is manual/scheduled, not part of the blocking verify gates.\n\
         See docs/chaos.md for the R5 matrix and the FUSE/hardware gaps."
    );
}
