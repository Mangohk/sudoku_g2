//! Command-line intake and local web UI for Sudoku Generator 2.
//!
//! `cargo run -- --count 3` generates puzzles once. `cargo run -- serve` opens
//! the loopback UI that starts and stops the same generator.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use rand::rngs::StdRng;
use rand::SeedableRng;
use sudoku_generator::web::{ServeDefaults, Server, DEFAULT_PORT};
use sudoku_generator::{
    generate_into_with, random_seed, request_pause, rescan_status, resume_rescan, start_rescan,
    Bank, EnabledSet, GenerateOptions, InsertResult, RescanControl, RescanRequest, RescanTarget,
    DEFAULT_CLUES, DEFAULT_DATABASE,
};

#[derive(Parser, Debug)]
#[command(
    name = "sudoku-generator",
    version,
    about = "Generate uniquely solvable 9×9 Sudoku puzzles and browse them on this machine"
)]
struct Cli {
    #[command(subcommand)]
    command: CliCommand,
}

#[derive(Subcommand, Debug)]
enum CliCommand {
    /// Generate puzzles once and store the unique ones.
    Generate(GenerateArgs),
    /// Serve the local web UI and a start/stop generate loop.
    Serve(ServeArgs),
    /// Re-solve stored puzzles and replace their traces.
    ///
    /// Givens and the unique solution are not changed. Only a complete,
    /// replayable trace is written, together with skills_used, solvability,
    /// and hardest_technique. Live counts are updated, unfinished (still not
    /// finished by the 32 game skills), skipped, and errors.
    ///
    /// A full bank, including a 50,000 puzzle bank with no steps yet:
    /// `sudoku-generator rescan start --all --database puzzles.sqlite`
    ///
    /// Ctrl-C pauses after the current puzzle. Continue with
    /// `sudoku-generator rescan resume --database puzzles.sqlite`.
    /// Another process can pause the run with `rescan pause`.
    Rescan {
        #[command(subcommand)]
        action: RescanCommand,
    },
}

#[derive(Subcommand, Debug)]
enum RescanCommand {
    /// Start a rescan from the first matching puzzle.
    Start(RescanStartArgs),
    /// Pause a running rescan after the puzzle it is solving.
    Pause(DbArgs),
    /// Continue a paused rescan from the last saved puzzle.
    Resume(DbArgs),
    /// Print updated, unfinished, skipped, and error counts.
    Status(DbArgs),
}

#[derive(Parser, Debug)]
struct GenerateArgs {
    /// How many puzzles to attempt. No maximum. 0 attempts nothing.
    ///
    /// This is the one-shot batch size, not the web UI "This run" field.
    /// On that page, 0 keeps generating until Stop.
    #[arg(short, long, default_value_t = 5)]
    count: u32,

    /// SQLite database path.
    #[arg(short = 'd', long, default_value = DEFAULT_DATABASE)]
    database: PathBuf,

    /// Deterministic seed. The same seed skips puzzles already stored.
    #[arg(short, long)]
    seed: Option<u64>,

    /// Stop digging once this many clues remain.
    #[arg(long, default_value_t = DEFAULT_CLUES)]
    clues: u8,

    /// Keep removing clues until every remaining clue is required for uniqueness.
    #[arg(long)]
    minimal: bool,

    /// Comma-separated game skill ids to enable. The default is all 32.
    #[arg(long)]
    techniques: Option<String>,

    /// Comma-separated game skill ids to turn off. The rest stay enabled.
    #[arg(long)]
    disable: Option<String>,
}

#[derive(Parser, Debug)]
struct DbArgs {
    /// SQLite database path.
    #[arg(short = 'd', long, default_value = DEFAULT_DATABASE)]
    database: PathBuf,
}

#[derive(Parser, Debug)]
struct RescanStartArgs {
    /// SQLite database path.
    #[arg(short = 'd', long, default_value = DEFAULT_DATABASE)]
    database: PathBuf,

    /// Rescan every stored puzzle. Without this, only puzzles with no trace
    /// and puzzles the game skills did not finish are solved again.
    #[arg(long)]
    all: bool,

    /// Rescan one solvability value: game, appendix, or engine_only.
    #[arg(long)]
    solvability: Option<String>,

    /// Rescan one puzzle id.
    #[arg(long)]
    puzzle: Option<String>,

    /// Rewrite a trace even when it was produced by this same enabled set.
    #[arg(long)]
    force: bool,

    /// Start over instead of refusing while a run is paused.
    #[arg(long)]
    restart: bool,

    /// Comma-separated game skill ids to enable. The default is all 32.
    #[arg(long)]
    techniques: Option<String>,

    /// Comma-separated game skill ids to turn off. The rest stay enabled.
    #[arg(long)]
    disable: Option<String>,
}

#[derive(Parser, Debug)]
struct ServeArgs {
    /// SQLite database path.
    #[arg(short = 'd', long, default_value = DEFAULT_DATABASE)]
    database: PathBuf,

    /// Loopback port. The server binds 127.0.0.1 only.
    #[arg(long, default_value_t = DEFAULT_PORT)]
    port: u16,

    /// Clue target filled into the Start form.
    #[arg(long, default_value_t = DEFAULT_CLUES)]
    clues: u8,

    /// Fill the Start form with minimal digging.
    #[arg(long)]
    minimal: bool,
}

fn main() {
    let cli = match Cli::try_parse_from(prepare_args(std::env::args())) {
        Ok(cli) => cli,
        Err(err) => {
            let _ = err.print();
            std::process::exit(err.exit_code());
        }
    };
    if let Err(err) = dispatch(cli) {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

fn dispatch(cli: Cli) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    match cli.command {
        CliCommand::Generate(args) => generate(args),
        CliCommand::Serve(args) => serve(args),
        CliCommand::Rescan { action } => rescan(action),
    }
}

/// Keep `sudoku-generator --count 3` working by treating those flags as `generate`.
fn prepare_args(args: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut args: Vec<String> = args.into_iter().collect();
    match args.get(1).map(String::as_str) {
        Some("--help" | "-h" | "--version" | "-V" | "generate" | "serve") => args,
        Some(other) if !other.starts_with('-') => args,
        _ => {
            args.insert(1, "generate".to_string());
            args
        }
    }
}

fn generate(args: GenerateArgs) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if args.clues > 81 {
        return Err("clues must be from 0 to 81".into());
    }
    let seed = args.seed.unwrap_or_else(random_seed);
    let options = GenerateOptions {
        target_clues: if args.minimal { None } else { Some(args.clues) },
    };
    let solver = enabled_solver(args.techniques.as_deref(), args.disable.as_deref())?;

    println!("seed {seed}");
    println!("database {}", args.database.display());
    match options.target_clues {
        Some(clues) => println!("dig until {clues} clues, or until no further clue can be removed"),
        None => println!("dig until the puzzle is minimal for this removal order"),
    }

    let mut bank = Bank::open(&args.database)?;
    let mut rng = StdRng::seed_from_u64(seed);
    let report = generate_into_with(&mut bank, &mut rng, args.count, &options, &solver)?;
    for (index, result) in report.results.iter().enumerate() {
        match result {
            InsertResult::Stored {
                puzzle_id,
                clue_count,
            } => {
                println!(
                    "  {:>3} stored   clues {clue_count:<2}  {}",
                    index + 1,
                    short_id(puzzle_id)
                );
            }
            InsertResult::Duplicate {
                puzzle_id,
                clue_count,
            } => {
                println!(
                    "  {:>3} skipped  clues {clue_count:<2}  {}  same canonical form",
                    index + 1,
                    short_id(puzzle_id)
                );
            }
        }
    }
    println!(
        "done: stored {}, skipped {}, rows {}",
        report.stored(),
        report.skipped(),
        bank.puzzle_count()?
    );
    Ok(())
}

fn rescan(action: RescanCommand) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    match action {
        RescanCommand::Start(args) => rescan_start(args),
        RescanCommand::Pause(args) => {
            request_pause(&args.database)?;
            println!("pause requested; the running rescan stops after the current puzzle");
            Ok(())
        }
        RescanCommand::Resume(args) => {
            let control = RescanControl::new();
            arm_pause(&control);
            let status = resume_rescan(&args.database, &control, print_rescan)?;
            println!("rescan {}", status.status);
            Ok(())
        }
        RescanCommand::Status(args) => {
            match rescan_status(&args.database)? {
                Some(status) => print_rescan(&status),
                None => println!("no rescan has been started"),
            }
            Ok(())
        }
    }
}

fn rescan_start(args: RescanStartArgs) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let target = if args.all {
        RescanTarget::All
    } else if let Some(id) = args.puzzle {
        RescanTarget::Puzzle(id)
    } else if let Some(value) = args.solvability {
        RescanTarget::Solvability(value)
    } else {
        RescanTarget::Missing
    };
    let request = RescanRequest {
        target,
        force: args.force,
        enabled: enabled_solver(args.techniques.as_deref(), args.disable.as_deref())?
            .enabled()
            .clone(),
    };
    println!(
        "rescan {}  database {}",
        target_label(&request.target),
        args.database.display()
    );
    println!("Ctrl-C pauses after the current puzzle; `rescan resume` continues");
    let control = RescanControl::new();
    arm_pause(&control);
    let status = start_rescan(
        &args.database,
        &request,
        &control,
        args.restart,
        print_rescan,
    )?;
    println!("rescan {}", status.status);
    Ok(())
}

fn target_label(target: &RescanTarget) -> String {
    match target {
        RescanTarget::Missing => {
            "puzzles with no trace, and puzzles the game skills did not finish".into()
        }
        RescanTarget::All => "every stored puzzle".into(),
        RescanTarget::Solvability(value) => format!("solvability {value}"),
        RescanTarget::Puzzle(id) => format!("puzzle {id}"),
    }
}

fn print_rescan(status: &sudoku_generator::RescanStatus) {
    println!(
        "updated {}  unfinished {}  skipped {}  errors {}  {}",
        status.updated, status.unfinished, status.skipped, status.errors, status.status
    );
    if let Some(error) = &status.last_error {
        println!("last error: {error}");
    }
    let _ = std::io::Write::flush(&mut std::io::stdout());
}

fn arm_pause(control: &RescanControl) {
    let flag = control.flag();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        if let Ok(runtime) = runtime {
            runtime.block_on(async {
                if tokio::signal::ctrl_c().await.is_ok() {
                    flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            });
        }
    });
}

fn enabled_solver(
    techniques: Option<&str>,
    disable: Option<&str>,
) -> Result<sudoku_generator::SkillSolver, Box<dyn std::error::Error + Send + Sync>> {
    if techniques.is_some() && disable.is_some() {
        return Err("pass either --techniques or --disable, not both".into());
    }
    let enabled = if let Some(list) = techniques {
        EnabledSet::only(&split_ids(list))?
    } else if let Some(list) = disable {
        EnabledSet::without(&split_ids(list))?
    } else {
        EnabledSet::all()
    };
    Ok(sudoku_generator::SkillSolver::new(enabled))
}

fn split_ids(list: &str) -> Vec<&str> {
    list.split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .collect()
}

fn serve(args: ServeArgs) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if args.clues > 81 {
        return Err("clues must be from 0 to 81".into());
    }
    let server = Server::new(
        &args.database,
        ServeDefaults {
            clues: args.clues,
            minimal: args.minimal,
        },
    )?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(server.listen(args.port))?;
    Ok(())
}

fn short_id(puzzle_id: &str) -> &str {
    let end = puzzle_id.len().min(12);
    &puzzle_id[..end]
}

#[cfg(test)]
mod cli_tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn legacy_flags_become_the_generate_command() {
        assert_eq!(
            prepare_args(args(&["sudoku-generator", "--count", "3", "--seed", "1"])),
            args(&[
                "sudoku-generator",
                "generate",
                "--count",
                "3",
                "--seed",
                "1"
            ])
        );
    }

    #[test]
    fn help_and_serve_are_left_alone() {
        assert_eq!(
            prepare_args(args(&["sudoku-generator", "--help"])),
            args(&["sudoku-generator", "--help"])
        );
        assert_eq!(
            prepare_args(args(&["sudoku-generator", "serve", "--port", "9"])),
            args(&["sudoku-generator", "serve", "--port", "9"])
        );
    }

    #[test]
    fn no_args_still_generates() {
        assert_eq!(
            prepare_args(args(&["sudoku-generator"])),
            args(&["sudoku-generator", "generate"])
        );
    }

    #[test]
    fn serve_defaults_to_the_loopback_port_and_database() {
        let cli = Cli::try_parse_from(prepare_args(args(&["sudoku-generator", "serve"]))).unwrap();
        match cli.command {
            CliCommand::Serve(serve_args) => {
                assert_eq!(serve_args.port, 8876);
                assert_eq!(serve_args.database, PathBuf::from("puzzles.sqlite"));
                assert_eq!(serve_args.clues, 36);
                assert!(!serve_args.minimal);
            }
            CliCommand::Generate(_) | CliCommand::Rescan { .. } => panic!("expected serve"),
        }
    }

    #[test]
    fn generate_count_accepts_zero_and_values_above_1000() {
        let zero =
            Cli::try_parse_from(prepare_args(args(&["sudoku-generator", "--count", "0"]))).unwrap();
        match zero.command {
            CliCommand::Generate(generate_args) => assert_eq!(generate_args.count, 0),
            CliCommand::Serve(_) | CliCommand::Rescan { .. } => panic!("expected generate"),
        }
        let wide =
            Cli::try_parse_from(prepare_args(args(&["sudoku-generator", "--count", "1001"])))
                .unwrap();
        match wide.command {
            CliCommand::Generate(generate_args) => assert_eq!(generate_args.count, 1001),
            CliCommand::Serve(_) | CliCommand::Rescan { .. } => panic!("expected generate"),
        }
    }

    #[test]
    fn generate_defaults_match_the_one_shot_cli() {
        let cli = Cli::try_parse_from(prepare_args(args(&[
            "sudoku-generator",
            "--count",
            "2",
            "--minimal",
        ])))
        .unwrap();
        match cli.command {
            CliCommand::Generate(generate_args) => {
                assert_eq!(generate_args.count, 2);
                assert!(generate_args.minimal);
                assert_eq!(generate_args.clues, 36);
                assert!(generate_args.seed.is_none());
                assert_eq!(generate_args.database, PathBuf::from("puzzles.sqlite"));
            }
            CliCommand::Serve(_) | CliCommand::Rescan { .. } => panic!("expected generate"),
        }
    }
}
