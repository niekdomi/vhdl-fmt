#![cfg(test)]

//! End-to-end tests of the `vhdl-fmt` binary: files and directories on disk,
//! the output modes, exit codes, and configuration loading.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const UNFORMATTED: &str = "entity a is\nport(x:in bit;yy:out bit);\nend;\n";

const FORMATTED: &str = "\
entity a is
    port (
        x  : in  bit;
        yy : out bit
    );
end entity a;
";

/// A fresh directory for one test, removed again when the test ends.
struct Workspace {
    root: PathBuf,
}

impl Workspace {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli_test").join(name);
        if root.exists() {
            fs::remove_dir_all(&root)
                .unwrap_or_else(|error| panic!("could not clear {}: {error}", root.display()));
        }
        fs::create_dir_all(&root)
            .unwrap_or_else(|error| panic!("could not create {}: {error}", root.display()));
        Self { root }
    }

    /// Write `contents` to `relative` (creating its directories).
    fn write(&self, relative: &str, contents: &str) -> PathBuf {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .unwrap_or_else(|error| panic!("could not create {}: {error}", parent.display()));
        }
        fs::write(&path, contents)
            .unwrap_or_else(|error| panic!("could not write {}: {error}", path.display()));
        path
    }

    fn read(&self, relative: &str) -> String {
        let path = self.root.join(relative);
        fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("could not read {}: {error}", path.display()))
    }

    /// Run `vhdl-fmt` with `arguments` in the workspace directory.
    fn run(&self, arguments: &[&str]) -> Run {
        let output = Command::new(env!("CARGO_BIN_EXE_vhdl-fmt"))
            .args(arguments)
            .current_dir(&self.root)
            .output()
            .unwrap_or_else(|error| panic!("could not run vhdl-fmt: {error}"));
        Run {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        // Best effort: a leftover directory is cleared by the next run.
        drop(fs::remove_dir_all(&self.root));
    }
}

/// The result of one run of the binary.
struct Run {
    success: bool,
    stdout: String,
    stderr: String,
}

impl Run {
    #[track_caller]
    fn assert_success(&self) {
        assert!(self.success, "vhdl-fmt failed:\n{}", self.stderr);
    }

    /// The run failed with an error message containing `message`.
    #[track_caller]
    fn assert_failure(&self, message: &str) {
        assert!(!self.success, "vhdl-fmt succeeded unexpectedly:\n{}", self.stdout);
        assert!(
            self.stderr.contains(message),
            "expected an error containing {message:?}, got:\n{}",
            self.stderr
        );
    }
}

// -----------------------------------------------------------------------------
// Printing to stdout
// -----------------------------------------------------------------------------

#[test]
fn prints_formatted_file() {
    let workspace = Workspace::new("prints_formatted_file");
    workspace.write("a.vhd", UNFORMATTED);

    let run = workspace.run(&["a.vhd"]);

    run.assert_success();
    assert_eq!(run.stdout, FORMATTED);
    assert_eq!(workspace.read("a.vhd"), UNFORMATTED, "printing must not modify the file");
}

#[test]
fn prints_files_in_sorted_path_order() {
    let workspace = Workspace::new("prints_files_in_sorted_path_order");
    workspace.write("b.vhd", "entity b is end;");
    workspace.write("a.vhd", "entity a is end;");
    workspace.write("c.vhd", "entity c is end;");

    let run = workspace.run(&["c.vhd", "a.vhd", "b.vhd"]);

    run.assert_success();
    assert_eq!(
        run.stdout,
        "entity a is\nend entity a;\nentity b is\nend entity b;\nentity c is\nend entity c;\n"
    );
}

#[test]
fn keeps_crlf_line_endings() {
    let workspace = Workspace::new("keeps_crlf_line_endings");
    workspace.write("a.vhd", &UNFORMATTED.replace('\n', "\r\n"));

    let run = workspace.run(&["a.vhd"]);

    run.assert_success();
    assert_eq!(run.stdout, FORMATTED.replace('\n', "\r\n"));
}

#[test]
fn accepts_every_supported_standard() {
    let workspace = Workspace::new("accepts_every_supported_standard");
    workspace.write("a.vhd", UNFORMATTED);

    for standard in ["93", "1993", "08", "2008", "19", "2019"] {
        let run = workspace.run(&["--standard", standard, "a.vhd"]);
        run.assert_success();
        assert_eq!(run.stdout, FORMATTED, "standard {standard}");
    }
}

/// A chain of thousands of operands is parsed and formatted recursively; it
/// used to overflow the stack of the worker threads and abort.
#[test]
fn formats_deeply_nested_expression() {
    let workspace = Workspace::new("formats_deeply_nested_expression");
    let operands = vec!["\"01\""; 50_000].join(" &\n");
    workspace.write(
        "deep.vhd",
        &format!("architecture a of e is\nconstant c : bit_vector := ({operands});\nbegin\nend;\n"),
    );

    let run = workspace.run(&["deep.vhd"]);

    run.assert_success();
    assert!(
        run.stdout.starts_with("architecture a of e is\n"),
        "got:\n{}",
        &run.stdout[..200]
    );
}

// -----------------------------------------------------------------------------
// Directories
// -----------------------------------------------------------------------------

#[test]
fn searches_directories_recursively() {
    let workspace = Workspace::new("searches_directories_recursively");
    workspace.write("src/a.vhd", "entity a is end;");
    workspace.write("src/nested/deeper/b.vhdl", "entity b is end;");
    workspace.write("src/notes.txt", "not vhdl");
    workspace.write("src/nested/README.md", "# not vhdl");

    let run = workspace.run(&["src"]);

    run.assert_success();
    assert_eq!(run.stdout, "entity a is\nend entity a;\nentity b is\nend entity b;\n");
}

#[test]
fn mixes_files_and_directories() {
    let workspace = Workspace::new("mixes_files_and_directories");
    workspace.write("dir/b.vhd", "entity b is end;");
    workspace.write("a.vhd", "entity a is end;");

    let run = workspace.run(&["dir", "a.vhd"]);

    run.assert_success();
    assert_eq!(run.stdout, "entity a is\nend entity a;\nentity b is\nend entity b;\n");
}

#[test]
fn rejects_directory_without_vhdl_files() {
    let workspace = Workspace::new("rejects_directory_without_vhdl_files");
    workspace.write("docs/notes.txt", "not vhdl");

    workspace.run(&["docs"]).assert_failure("no .vhd or .vhdl files found");
}

// -----------------------------------------------------------------------------
// Check and write modes
// -----------------------------------------------------------------------------

#[test]
fn check_passes_formatted_file() {
    let workspace = Workspace::new("check_passes_formatted_file");
    workspace.write("a.vhd", FORMATTED);

    let run = workspace.run(&["--check", "a.vhd"]);

    run.assert_success();
    assert_eq!(run.stderr, "");
}

#[test]
fn check_passes_file_with_upper_case_keywords() {
    let workspace = Workspace::new("check_passes_file_with_upper_case_keywords");
    workspace.write("a.vhd", "ENTITY a IS END;");

    workspace.run(&["--write", "a.vhd"]).assert_success();

    assert_eq!(workspace.read("a.vhd"), "ENTITY a IS\nEND ENTITY a;\n");
    workspace.run(&["--check", "a.vhd"]).assert_success();
}

#[test]
fn check_reports_unformatted_file() {
    let workspace = Workspace::new("check_reports_unformatted_file");
    workspace.write("good.vhd", FORMATTED);
    workspace.write("bad.vhd", UNFORMATTED);

    let run = workspace.run(&["--check", "."]);

    run.assert_failure("bad.vhd is not formatted");
    assert!(!run.stderr.contains("good.vhd"), "got:\n{}", run.stderr);
    assert_eq!(workspace.read("bad.vhd"), UNFORMATTED, "check must not modify files");
}

#[test]
fn write_formats_files_in_place() {
    let workspace = Workspace::new("write_formats_files_in_place");
    workspace.write("a.vhd", UNFORMATTED);
    workspace.write("sub/b.vhdl", "entity b is end;");

    workspace.run(&["--write", "."]).assert_success();

    assert_eq!(workspace.read("a.vhd"), FORMATTED);
    assert_eq!(workspace.read("sub/b.vhdl"), "entity b is\nend entity b;\n");
    workspace.run(&["--check", "."]).assert_success();
}

#[test]
fn write_continues_after_a_bad_file() {
    let workspace = Workspace::new("write_continues_after_a_bad_file");
    workspace.write("a.vhd", UNFORMATTED);
    workspace.write("broken.vhd", "entity is\n");

    let run = workspace.run(&["--write", "."]);

    run.assert_failure("broken.vhd: 1:8:");
    assert_eq!(workspace.read("a.vhd"), FORMATTED);
    assert_eq!(workspace.read("broken.vhd"), "entity is\n", "a bad file is left untouched");
}

// -----------------------------------------------------------------------------
// Errors
// -----------------------------------------------------------------------------

#[test]
fn reports_parse_errors_with_position() {
    let workspace = Workspace::new("reports_parse_errors_with_position");
    workspace.write("broken.vhd", "entity is\n");

    let run = workspace.run(&["broken.vhd"]);

    run.assert_failure("could not format broken.vhd: 1:8:");
    assert_eq!(run.stdout, "");
}

#[test]
fn reports_missing_file() {
    let workspace = Workspace::new("reports_missing_file");

    workspace.run(&["missing.vhd"]).assert_failure("could not read missing.vhd");
}

#[test]
fn rejects_non_vhdl_file() {
    let workspace = Workspace::new("rejects_non_vhdl_file");
    workspace.write("notes.txt", "not vhdl");

    workspace
        .run(&["notes.txt"])
        .assert_failure("notes.txt is not a VHDL file (expected .vhd or .vhdl extension)");
}

#[test]
fn rejects_file_without_extension() {
    let workspace = Workspace::new("rejects_file_without_extension");
    workspace.write("Makefile", "all:");

    workspace.run(&["Makefile"]).assert_failure("Makefile is not a VHDL file");
}

#[test]
fn rejects_unknown_standard() {
    let workspace = Workspace::new("rejects_unknown_standard");
    workspace.write("a.vhd", UNFORMATTED);

    workspace
        .run(&["--standard", "42", "a.vhd"])
        .assert_failure("unknown VHDL standard '42' (use 93, 08, or 19)");
}

#[test]
fn requires_a_path() {
    let workspace = Workspace::new("requires_a_path");

    let run = workspace.run(&[]);

    assert!(!run.success);
    assert!(run.stderr.contains("<files>"), "got:\n{}", run.stderr);
}

// -----------------------------------------------------------------------------
// Configuration
// -----------------------------------------------------------------------------

const UPPER_CASE_KEYWORDS: &str = "[casing]\nkeywords = \"upper_case\"\n";

#[test]
fn reads_config_from_working_directory() {
    let workspace = Workspace::new("reads_config_from_working_directory");
    workspace.write("vhdl-fmt.toml", UPPER_CASE_KEYWORDS);
    workspace.write("a.vhd", "entity a is end;");

    let run = workspace.run(&["a.vhd"]);

    run.assert_success();
    assert_eq!(run.stdout, "ENTITY a IS\nEND ENTITY a;\n");
}

#[test]
fn reads_hidden_config_file() {
    let workspace = Workspace::new("reads_hidden_config_file");
    workspace.write(".vhdl-fmt.toml", UPPER_CASE_KEYWORDS);
    workspace.write("a.vhd", "entity a is end;");

    let run = workspace.run(&["a.vhd"]);

    run.assert_success();
    assert_eq!(run.stdout, "ENTITY a IS\nEND ENTITY a;\n");
}

#[test]
fn prefers_visible_config_file() {
    let workspace = Workspace::new("prefers_visible_config_file");
    workspace.write("vhdl-fmt.toml", UPPER_CASE_KEYWORDS);
    workspace.write(".vhdl-fmt.toml", "[casing]\nidentifiers = \"upper_case\"\n");
    workspace.write("a.vhd", "entity a is end;");

    let run = workspace.run(&["a.vhd"]);

    run.assert_success();
    assert_eq!(run.stdout, "ENTITY a IS\nEND ENTITY a;\n");
}

#[test]
fn location_overrides_working_directory_config() {
    let workspace = Workspace::new("location_overrides_working_directory_config");
    workspace.write("vhdl-fmt.toml", UPPER_CASE_KEYWORDS);
    workspace.write("configs/narrow.toml", "[indentation]\nsize = 2\n");
    workspace.write("a.vhd", UNFORMATTED);

    let run = workspace.run(&["--location", "configs/narrow.toml", "a.vhd"]);

    run.assert_success();
    assert_eq!(run.stdout, FORMATTED.replace("    ", "  "));
}

#[test]
fn rejects_invalid_config() {
    let workspace = Workspace::new("rejects_invalid_config");
    workspace.write("bad.toml", "line_lenght = 80\n");
    workspace.write("a.vhd", UNFORMATTED);

    let run = workspace.run(&["--location", "bad.toml", "a.vhd"]);

    run.assert_failure("could not parse config bad.toml");
    assert!(run.stderr.contains("unknown field `line_lenght`"), "got:\n{}", run.stderr);
}

#[test]
fn reports_missing_config() {
    let workspace = Workspace::new("reports_missing_config");
    workspace.write("a.vhd", UNFORMATTED);

    workspace
        .run(&["--location", "missing.toml", "a.vhd"])
        .assert_failure("could not read config missing.toml");
}
