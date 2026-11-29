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
    generate_into, random_seed, Bank, GenerateOptions, InsertResult, DEFAULT_CLUES,
    DEFAULT_DATABASE,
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
}

#[derive(Parser, Debug)]
struct GenerateArgs {
    /// How many puzzles to generate this run.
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

    println!("seed {seed}");
    println!("database {}", args.database.display());
    match options.target_clues {
        Some(clues) => println!("dig until {clues} clues, or until no further clue can be removed"),
        None => println!("dig until the puzzle is minimal for this removal order"),
    }

    let mut bank = Bank::open(&args.database)?;
    let mut rng = StdRng::seed_from_u64(seed);
    let report = generate_into(&mut bank, &mut rng, args.count, &options)?;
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
            CliCommand::Generate(_) => panic!("expected serve"),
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
            CliCommand::Serve(_) => panic!("expected generate"),
        }
    }
}
