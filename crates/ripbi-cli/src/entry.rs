//! Process entry shared by the `ripbi` and `rib` binaries: grab the real
//! stdio, run one command, set the exit code.

use std::io::{self, IsTerminal, Write};

use clap::{CommandFactory, Parser};

use crate::deps;
use crate::scan::{self, Streams};
use crate::{Cli, Command, fetch, notify, report, search, stub, update};

/// Parse argv, run one command, produce the process exit code, and then give
/// the ambient update notifier its post-command turn (every command except
/// `update` and `mcp`; see `ambient_notice_follows`). The notifier never changes the
/// exit code.
pub fn run() -> std::process::ExitCode {
    if std::env::args_os().nth(1).is_none() {
        let mut command = Cli::command();
        return match command.print_help() {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(_) => std::process::ExitCode::FAILURE,
        };
    }
    let cli = Cli::parse();
    let quiet = match &cli.command {
        Command::Scan(args) => args.quiet,
        Command::Cleanup(args) => args.quiet,
        Command::Lint(args) => args.quiet,
        Command::Deps(args) => args.quiet,
        Command::Search(args) => args.quiet,
        Command::FilterPaths(args) => args.quiet,
        Command::Inventory(args) => args.quiet,
        Command::Similarity(args) => args.quiet,
        Command::Report(args) => args.quiet,
        Command::Fetch(args) => args.quiet,
        Command::StubReport(args) => args.quiet,
        Command::Update(args) => args.quiet,
        Command::Mcp { .. } | Command::__UpdateCheck(_) => true,
    };
    let mut stdout = io::stdout().lock();
    // Unlocked: the scan's stage ticker (`progress.rs`) draws from its own
    // thread, and a lock held for the whole run would block it forever.
    let mut stderr = io::stderr();
    let mut stdin = io::stdin().lock();
    let mut streams = Streams {
        out: &mut stdout,
        err: &mut stderr,
        input: &mut stdin,
        stdin_is_tty: io::stdin().is_terminal(),
        stdout_is_tty: io::stdout().is_terminal(),
        stderr_is_tty: io::stderr().is_terminal(),
    };
    let code = match &cli.command {
        Command::Mcp { root } => crate::mcp::run(root, &mut streams),
        Command::Scan(args) => scan::run(args, &mut streams),
        Command::Cleanup(args) => crate::cleanup::run(args, &mut streams),
        Command::Lint(args) => crate::lint::run(args, &mut streams),
        Command::Deps(args) => deps::run(args, &mut streams),
        Command::Search(args) => search::run(args, &mut streams),
        Command::FilterPaths(args) => crate::filter_paths::run(args, &mut streams),
        Command::Inventory(args) => crate::inventory::run(args, &mut streams),
        Command::Similarity(args) => crate::similarity::run(args, &mut streams),
        Command::Report(args) => report::run(args, &mut streams),
        Command::Fetch(args) => fetch::run(args, &mut streams),
        Command::StubReport(args) => stub::run(args, &mut streams),
        Command::Update(args) => update::run(args, &mut streams),
        Command::__UpdateCheck(_) => notify::run_check(),
    };
    if ambient_notice_follows(&cli.command) {
        notify::after_command(quiet, &mut streams);
    }
    let _ = io::stdout().flush();
    std::process::ExitCode::from(code as u8)
}

/// Whether the ambient update notice may follow this command. `update` is the
/// version command and is never followed: after a successful self-update the
/// running process still answers version questions with its old compile-time
/// constant, so the notice would claim the just-installed release is missing
/// (and `--check` already prints both versions). The hidden check child is the
/// notifier's own process and never notifies. The offline MCP server must
/// never spawn an update check or write a notice to the protocol transport.
fn ambient_notice_follows(command: &Command) -> bool {
    !matches!(
        command,
        Command::Mcp { .. } | Command::Update(_) | Command::__UpdateCheck(_)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{UpdateArgs, UpdateCheckArgs};

    #[test]
    fn ambient_notice_excludes_update_and_mcp() {
        assert!(!ambient_notice_follows(&Command::Mcp { root: ".".into() }));
        assert!(ambient_notice_follows(&Command::Scan(Default::default())));
        assert!(!ambient_notice_follows(&Command::Update(
            UpdateArgs::default()
        )));
        assert!(!ambient_notice_follows(&Command::Update(UpdateArgs {
            check: true,
            ..UpdateArgs::default()
        })));
        assert!(!ambient_notice_follows(&Command::__UpdateCheck(
            UpdateCheckArgs::default()
        )));
    }
}
