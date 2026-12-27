mod config;
mod sim;
mod ui;
mod worktree;

use std::env;
use config::*;

fn print_help() {
    println!(
        "bonsai v{} (Rust) — Lightweight Git Worktree, Shared Cache & Mobile Sim Manager\n\n\
USAGE\n  \
  bonsai init [--preset default|ios|android|backend] [--force]\n  \
  bonsai worktree create <name> [--from <base>] [--setup run|skip] [--open claude|code]\n  \
  bonsai worktree list\n  \
  bonsai worktree path <name|main>\n  \
  bonsai worktree port <name>\n  \
  bonsai worktree run <name> -- <command...>\n  \
  bonsai worktree archive <name> [--force] [--delete-branch]\n  \
  bonsai worktree freeze <name>\n  \
  bonsai switch <name|main>              (requires: eval \"$(bonsai shell-init)\")\n  \
  bonsai shell-init\n  \
  bonsai cache bootstrap [--force]\n  \
  bonsai cache clone <src> <dest>\n  \
  matsu sim <start|stop|delete|list|clean|sentei> [options]\n  \
  bonsai ui <devices|snapshot|tap|type|swipe|screenshot|open-url> [options]\n  \
  bonsai gc [--dry-run]\n  \
  bonsai doctor\n  \
  bonsai version",
        VERSION
    );
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(cmd) = args.first().map(|s| s.as_str()) else {
        print_help();
        return;
    };
    let rest = &args[1..];

    match cmd {
        "init" => worktree::cmd_init(rest),
        "worktree" | "wt" => {
            let Some(sub) = rest.first().map(|s| s.as_str()) else {
                die("Use: create | list | path | port | run | archive | freeze");
            };
            let sub_rest = &rest[1..];
            match sub {
                "create" | "add" => worktree::cmd_worktree_create(sub_rest),
                "list" | "ls" => worktree::cmd_worktree_list(sub_rest),
                "path" => worktree::cmd_worktree_path(sub_rest),
                "port" => worktree::cmd_worktree_port(sub_rest),
                "run" | "exec" => worktree::cmd_worktree_run(sub_rest),
                "archive" | "rm" => worktree::cmd_worktree_archive(sub_rest),
                "freeze" => worktree::cmd_worktree_freeze(sub_rest),
                _ => die(&format!("Unknown worktree subcommand '{}'", sub)),
            }
        }
        "cache" => {
            let Some(sub) = rest.first().map(|s| s.as_str()) else {
                die("Use: bootstrap | clone");
            };
            let sub_rest = &rest[1..];
            match sub {
                "bootstrap" => worktree::cmd_cache_bootstrap(sub_rest),
                "clone" => worktree::cmd_cache_clone(sub_rest),
                _ => die(&format!("Unknown cache subcommand '{}'", sub)),
            }
        }
        "sim" => sim::cmd_sim(rest),
        "ui" => ui::cmd_ui(rest),
        "gc" => worktree::cmd_gc(rest),
        "doctor" => worktree::cmd_doctor(),
        "shell-init" => worktree::cmd_shell_init(),
        "switch" => die("'bonsai switch' needs shell integration: eval \"$(bonsai shell-init)\""),
        "version" | "-v" | "--version" => println!("bonsai {} (rust)", VERSION),
        "-h" | "--help" | "help" => print_help(),
        other => die(&format!("Unknown command '{}'. Run 'bonsai --help'.", other)),
    }
}
