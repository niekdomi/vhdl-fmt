use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};

use clap::{Arg, ArgAction, ArgMatches, Command};
use rayon::prelude::*;
use vhdl_lang::VHDLStandard;

use vhdl_fmt::config::FormatConfig;
use vhdl_fmt::format_and_verify;

fn main() {
    let matches = cli().get_matches();
    let config = load_config(matches.get_one::<String>("location").map(Path::new));
    let standard = parse_standard(&matches);

    let arguments: Vec<&String> = matches.get_many("files").into_iter().flatten().collect();
    let files = resolve_paths(&arguments);
    if files.is_empty() {
        fail("no .vhd or .vhdl files found");
    }

    let pool = rayon::ThreadPoolBuilder::new()
        .stack_size(WORKER_STACK_SIZE)
        .build()
        .unwrap_or_else(|error| fail(&format!("could not start worker threads: {error}")));
    let mode = if matches.get_flag("check") {
        Mode::Check
    } else if matches.get_flag("write") {
        Mode::Write
    } else {
        Mode::Print
    };
    let succeeded = pool.install(|| match mode {
        Mode::Print => print_formatted(&files, &config, standard),
        Mode::Check | Mode::Write => format_in_place(&files, &config, standard, mode),
    });
    if !succeeded {
        process::exit(1);
    }
}

/// Stack size of the formatting threads.  Deeply nested source (such as a
/// chain of thousands of `&` operands) is parsed and formatted recursively.
const WORKER_STACK_SIZE: usize = 64 << 20;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Print the formatted files to stdout.
    Print,
    /// Report the files that are not formatted.
    Check,
    /// Overwrite the files with their formatted text.
    Write,
}

/// Format the files in parallel and print them in order, up to the first one
/// that fails.  Returns whether all succeeded.
fn print_formatted(files: &[PathBuf], config: &FormatConfig, standard: VHDLStandard) -> bool {
    let outputs: Vec<Option<String>> = files
        .par_iter()
        .map(|path| {
            let source = read_file(path)?;
            format_file(path, &source, config, standard)
        })
        .collect();
    for output in outputs {
        let Some(formatted) = output else {
            return false;
        };
        print!("{formatted}");
    }
    true
}

/// Check or overwrite the files, in parallel.  Returns whether all were
/// formatted already (check) or written (write).
fn format_in_place(
    files: &[PathBuf],
    config: &FormatConfig,
    standard: VHDLStandard,
    mode: Mode,
) -> bool {
    let failed = AtomicBool::new(false);
    files.par_iter().for_each(|path| {
        let Some(source) = read_file(path) else {
            failed.store(true, Ordering::Relaxed);
            return;
        };
        println!("file: {}", path.display());
        let Some(formatted) = format_file(path, &source, config, standard) else {
            failed.store(true, Ordering::Relaxed);
            return;
        };
        if source == formatted {
            return;
        }
        if mode == Mode::Check {
            eprintln!("{} is not formatted", path.display());
            failed.store(true, Ordering::Relaxed);
        } else if let Err(error) = fs::write(path, &formatted) {
            eprintln!("error: could not write {}: {error}", path.display());
            failed.store(true, Ordering::Relaxed);
        }
    });
    !failed.load(Ordering::Relaxed)
}

fn cli() -> Command {
    Command::new("vhdl-fmt")
        .version(env!("CARGO_PKG_VERSION"))
        .about("A fast and opinionated VHDL code formatter")
        .arg(
            Arg::new("files")
                .help(
                    "VHDL files or directories to format (directories are searched \
                     recursively for .vhd/.vhdl)",
                )
                .num_args(1..)
                .required(true),
        )
        .arg(
            Arg::new("write")
                .long("write")
                .short('w')
                .help("Overwrite the input file(s) with the formatted output")
                .action(ArgAction::SetTrue),
        )
        .arg(
            Arg::new("check")
                .long("check")
                .short('c')
                .help("Check whether file(s) are already formatted; exit non-zero if not")
                .action(ArgAction::SetTrue),
        )
        .arg(
            Arg::new("location")
                .long("location")
                .short('l')
                .help("Path to a vhdl-fmt.toml configuration file")
                .value_name("path"),
        )
        .arg(
            Arg::new("standard")
                .long("standard")
                .short('s')
                .help("VHDL standard to use for parsing (93, 08, 19)")
                .value_name("std")
                .default_value("08"),
        )
}

/// Print `message` as an error and exit with status 1.
fn fail(message: &str) -> ! {
    eprintln!("error: {message}");
    process::exit(1);
}

fn parse_standard(matches: &ArgMatches) -> VHDLStandard {
    let standard = matches.get_one::<String>("standard").map_or("08", String::as_str);
    match standard {
        "93" | "1993" => VHDLStandard::VHDL1993,
        "08" | "2008" => VHDLStandard::VHDL2008,
        "19" | "2019" => VHDLStandard::VHDL2019,
        other => fail(&format!("unknown VHDL standard '{other}' (use 93, 08, or 19)")),
    }
}

/// The contents of `path`; errors are reported on stderr.
fn read_file(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .inspect_err(|error| eprintln!("error: could not read {}: {error}", path.display()))
        .ok()
}

/// Format `source` (read from `path`) and verify the result (it parses, is
/// stable, and keeps every comment).  Errors are reported on stderr.
fn format_file(
    path: &Path,
    source: &str,
    config: &FormatConfig,
    standard: VHDLStandard,
) -> Option<String> {
    format_and_verify(source, config, standard)
        .inspect_err(|error| eprintln!("error: could not format {}: {error}", path.display()))
        .ok()
}

// -----------------------------------------------------------------------------
// Path resolution (files + recursive directory traversal)
// -----------------------------------------------------------------------------

fn is_vhdl_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == "vhd" || extension == "vhdl")
}

fn resolve_paths(arguments: &[&String]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for argument in arguments {
        let path = Path::new(argument);
        if path.is_dir() {
            collect_vhdl_files(path, &mut files);
        } else if is_vhdl_file(path) {
            files.push(path.to_path_buf());
        } else {
            fail(&format!(
                "{} is not a VHDL file (expected .vhd or .vhdl extension)",
                path.display()
            ));
        }
    }
    files.sort();
    files
}

fn collect_vhdl_files(directory: &Path, files: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            eprintln!("warning: could not read directory {}: {error}", directory.display());
            return;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_vhdl_files(&path, files);
        } else if is_vhdl_file(&path) {
            files.push(path);
        }
    }
}

// -----------------------------------------------------------------------------
// Config loading
// -----------------------------------------------------------------------------

/// The configuration at `location`, else `vhdl-fmt.toml` or `.vhdl-fmt.toml`
/// in the working directory, else the defaults.
fn load_config(location: Option<&Path>) -> FormatConfig {
    let path = location.map(Path::to_path_buf).or_else(|| {
        ["vhdl-fmt.toml", ".vhdl-fmt.toml"]
            .into_iter()
            .map(PathBuf::from)
            .find(|path| path.exists())
    });
    let Some(path) = path else {
        return FormatConfig::default();
    };
    let content = fs::read_to_string(&path).unwrap_or_else(|error| {
        fail(&format!("could not read config {}: {error}", path.display()))
    });
    toml::from_str(&content).unwrap_or_else(|error| {
        fail(&format!("could not parse config {}: {error}", path.display()))
    })
}
