use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use crate::config::*;

#[cfg(target_os = "macos")]
extern "C" {
    fn clonefile(
        src: *const std::os::raw::c_char,
        dst: *const std::os::raw::c_char,
        flags: u32,
    ) -> std::os::raw::c_int;
}

pub fn cow_copy(src: &Path, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        if let (Ok(csrc), Ok(cdst)) = (
            CString::new(src.as_os_str().as_bytes()),
            CString::new(dest.as_os_str().as_bytes()),
        ) {
            // Native APFS clonefile(2) syscall: O(1) metadata clone, ZERO process spawn!
            if unsafe { clonefile(csrc.as_ptr(), cdst.as_ptr(), 0) } == 0 {
                return Ok(());
            }
        }
        let st = Command::new("cp")
            .args(["-Rc"])
            .arg(src)
            .arg(dest)
            .stderr(Stdio::null())
            .status();
        if matches!(st, Ok(s) if s.success()) {
            return Ok(());
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let st = Command::new("cp")
            .args(["-R", "--reflink=auto"])
            .arg(src)
            .arg(dest)
            .stderr(Stdio::null())
            .status();
        if matches!(st, Ok(s) if s.success()) {
            return Ok(());
        }
    }
    let st = Command::new("cp")
        .args(["-R"])
        .arg(src)
        .arg(dest)
        .status()
        .map_err(|e| e.to_string())?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("cp -R failed for {}", src.display()))
    }
}

pub fn copy_worktree_includes(main_root: &Path, wt_path: &Path) {
    let inc = main_root.join(".worktreeinclude");
    let Ok(content) = fs::read_to_string(&inc) else { return };
    let mut copied = 0usize;

    for raw in content.lines() {
        let pat = raw.trim();
        if pat.is_empty() || pat.starts_with('#') {
            continue;
        }
        let out = Command::new("find")
            .current_dir(main_root)
            .args([".", "-path", "./.git", "-prune", "-o", "-path", &format!("./{}", pat), "-print"])
            .output();
        let Ok(o) = out else { continue };
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            let rel = line.trim().trim_start_matches("./");
            if rel.is_empty() {
                continue;
            }
            let src = main_root.join(rel);
            let dst = wt_path.join(rel);
            if src.exists() && !dst.exists() && cow_copy(&src, &dst).is_ok() {
                copied += 1;
            }
        }
    }
    if copied > 0 {
        success(&format!("Copied {} item(s) from .worktreeinclude (CoW)", copied));
    }
}

pub fn run_lifecycle_script(main_root: &Path, wt_path: &Path, ws_name: &str, phase: &str) {
    let cfg = load_config(main_root);
    let Some(script_cmd) = cfg.get("scripts", phase) else { return };
    let port = compute_workspace_port(&cfg, ws_name);
    info(&format!("Running scripts.{}: {}", phase, script_cmd));
    let status = Command::new("bash")
        .args(["-c", script_cmd])
        .current_dir(wt_path)
        .env("BONSAI_WORKTREE_PATH", wt_path)
        .env("BONSAI_ROOT_PATH", main_root)
        .env("BONSAI_WORKSPACE_NAME", ws_name)
        .env("BONSAI_PORT", port.to_string())
        .status();
    match status {
        Ok(s) if s.success() => {}
        Ok(s) => die(&format!("scripts.{} exited with status {}", phase, s)),
        Err(e) => die(&format!("Failed to run scripts.{}: {}", phase, e)),
    }
}

fn detect_preset(root: &Path) -> &'static str {
    if root.join("Package.swift").exists() {
        return "ios";
    }
    if let Ok(entries) = fs::read_dir(root) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.ends_with(".xcodeproj") || name.ends_with(".xcworkspace") {
                return "ios";
            }
        }
    }
    if root.join("build.gradle").exists()
        || root.join("build.gradle.kts").exists()
        || root.join("settings.gradle").exists()
        || root.join("settings.gradle.kts").exists()
    {
        return "android";
    }
    "default"
}

fn install_git_hook(main_root: &Path) {
    let hooks_dir = main_root.join(".git/hooks");
    let _ = fs::create_dir_all(&hooks_dir);
    let hook_file = hooks_dir.join("post-checkout");
    let begin = "# >>> bonsai post-checkout >>>";
    let end = "# <<< bonsai post-checkout <<<";

    let existing = fs::read_to_string(&hook_file).unwrap_or_default();
    if existing.contains(begin) {
        success("Git post-checkout hook already installed");
        return;
    }

    let mut content = if existing.is_empty() {
        "#!/usr/bin/env bash\n".to_string()
    } else {
        existing
    };
    content.push_str(&format!(
        "\n{begin}\n# Auto-bootstrap newly created linked worktrees\nif [ \"${{3:-0}}\" = \"1\" ] && command -v bonsai >/dev/null 2>&1; then\n  bonsai cache bootstrap --quiet-if-done || true\nfi\n{end}\n"
    ));
    fs::write(&hook_file, content).unwrap_or_else(|e| die(&format!("Failed writing hook: {}", e)));
    let _ = fs::set_permissions(&hook_file, fs::Permissions::from_mode(0o755));
    success("Installed Git post-checkout hook at .git/hooks/post-checkout");
}

pub fn cmd_init(args: &[String]) {
    require_git_repo();
    let main_root = main_repo_root();
    let mut preset = String::new();
    let mut force = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--preset" | "--stack" => {
                preset = args.get(i + 1).cloned().unwrap_or_default();
                i += 2;
            }
            "--force" => {
                force = true;
                i += 1;
            }
            "-h" | "--help" => {
                println!("Usage: bonsai init [--preset default|ios|android|backend] [--force]");
                return;
            }
            other => die(&format!("Unknown option for init: {}", other)),
        }
    }

    if preset.is_empty() {
        preset = detect_preset(&main_root).to_string();
        info(&format!("Using preset: {} (override anytime with --preset)", preset));
    }

    let tpl_dir = bonsai_home().join("templates").join(&preset);
    if !tpl_dir.is_dir() {
        die(&format!("Unknown preset '{}'. Available: default, ios, android, backend", preset));
    }

    let dst_yaml = main_root.join("bonsai.yaml");
    if !dst_yaml.exists() || force {
        fs::copy(tpl_dir.join("bonsai.yaml"), &dst_yaml).unwrap_or_else(|e| die(&e.to_string()));
        success(&format!("Created bonsai.yaml ({} preset)", preset));
    } else {
        warn("bonsai.yaml already exists (use --force to overwrite)");
    }

    let src_inc = tpl_dir.join(".worktreeinclude");
    let dst_inc = main_root.join(".worktreeinclude");
    if src_inc.exists() {
        if !dst_inc.exists() || force {
            fs::copy(&src_inc, &dst_inc).unwrap_or_else(|e| die(&e.to_string()));
            success(&format!("Created .worktreeinclude ({} preset)", preset));
        } else {
            warn(".worktreeinclude already exists (skipped)");
        }
    }

    let scripts_dst = main_root.join("scripts");
    let _ = fs::create_dir_all(&scripts_dst);
    if let Ok(entries) = fs::read_dir(tpl_dir.join("scripts")) {
        for e in entries.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let base = e.file_name();
            let dst = scripts_dst.join(&base);
            if !dst.exists() || force {
                fs::copy(&p, &dst).unwrap_or_else(|e| die(&e.to_string()));
                let _ = fs::set_permissions(&dst, fs::Permissions::from_mode(0o755));
                success(&format!("Created scripts/{}", base.to_string_lossy()));
            }
        }
    }

    let exclude = main_root.join(".git/info/exclude");
    if let Some(par) = exclude.parent() {
        let _ = fs::create_dir_all(par);
    }
    let mut ex_text = fs::read_to_string(&exclude).unwrap_or_default();
    for item in [MARKER_FILE, "bonsai.local.yaml"] {
        if !ex_text.lines().any(|l| l == item) {
            if !ex_text.ends_with('\n') && !ex_text.is_empty() {
                ex_text.push('\n');
            }
            ex_text.push_str(item);
            ex_text.push('\n');
            success(&format!("Added {} to .git/info/exclude", item));
        }
    }
    let _ = fs::write(&exclude, ex_text);

    install_git_hook(&main_root);
    println!();
    success(&format!("bonsai initialized ({} preset)!", preset));
}

pub fn cmd_cache_bootstrap(args: &[String]) {
    require_git_repo();
    let quiet = args.iter().any(|a| a == "--quiet-if-done");
    let force = args.iter().any(|a| a == "--force");

    let cur_root = current_repo_root();
    let main_root = main_repo_root();

    if !is_linked_worktree() && !force {
        if !quiet {
            warn("You are in the main checkout (not a linked worktree). Pass --force to run anyway.");
        }
        return;
    }
    let marker = cur_root.join(MARKER_FILE);
    if marker.exists() && !force {
        if !quiet {
            success(&format!("Worktree already bootstrapped ({} exists).", MARKER_FILE));
        }
        return;
    }

    let ws_name = cur_root.file_name().unwrap_or_default().to_string_lossy().to_string();
    info(&format!("Bootstrapping worktree {}...", ws_name));
    copy_worktree_includes(&main_root, &cur_root);
    run_lifecycle_script(&main_root, &cur_root, &ws_name, "setup");
    let _ = fs::write(&marker, "bootstrapped\n");
    success(&format!("Worktree bootstrapped ({} written)", MARKER_FILE));
}

pub fn cmd_cache_clone(args: &[String]) {
    if args.len() < 2 {
        die("Usage: bonsai cache clone <src> <dest>");
    }
    let src = Path::new(&args[0]);
    let dst = Path::new(&args[1]);
    if !src.exists() {
        die(&format!("Source path does not exist: {}", src.display()));
    }
    if dst.exists() {
        warn(&format!("Destination already exists (skipped): {}", dst.display()));
        return;
    }
    cow_copy(src, dst).unwrap_or_else(|e| die(&e));
    success(&format!("Cloned (CoW) {} -> {}", src.display(), dst.display()));
}

fn resolve_worktree_dir(main_root: &Path, cfg: &BonsaiConfig) -> PathBuf {
    if let Some(dir) = cfg.get("", "worktree_dir") {
        let p = PathBuf::from(dir);
        return if p.is_absolute() { p } else { main_root.join(p) };
    }
    let parent = main_root.parent().unwrap_or(main_root);
    let repo_name = main_root.file_name().unwrap_or_default().to_string_lossy();
    parent.join(format!("{}-worktrees", repo_name))
}

#[derive(Clone)]
struct WorktreeEntry {
    path: PathBuf,
    branch: String,
}

fn list_worktrees_raw(main_root: &Path) -> Vec<WorktreeEntry> {
    let git_dir = main_root.join(".git");
    if git_dir.is_dir() {
        let mut entries = Vec::with_capacity(8);
        entries.push(WorktreeEntry {
            path: main_root.to_path_buf(),
            branch: read_head_branch(&git_dir),
        });
        let wt_meta_dir = git_dir.join("worktrees");
        if let Ok(rd) = fs::read_dir(&wt_meta_dir) {
            let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            dirs.sort();
            for meta in dirs {
                let Ok(gitdir_txt) = fs::read_to_string(meta.join("gitdir")) else { continue };
                let p = PathBuf::from(gitdir_txt.trim());
                let wt_path = if p.file_name().and_then(|s| s.to_str()) == Some(".git") {
                    p.parent().unwrap_or(&p).to_path_buf()
                } else {
                    p
                };
                if wt_path.exists() {
                    entries.push(WorktreeEntry {
                        path: wt_path,
                        branch: read_head_branch(&meta),
                    });
                }
            }
        }
        return entries;
    }

    let out = run_git_capture(Some(main_root), &["worktree", "list", "--porcelain"]).unwrap_or_default();
    let mut entries = Vec::new();
    let mut cur_path: Option<PathBuf> = None;
    let mut cur_branch = "(detached)".to_string();

    for line in out.lines().chain(std::iter::once("")) {
        if let Some(p) = line.strip_prefix("worktree ") {
            cur_path = Some(PathBuf::from(p));
            cur_branch = "(detached)".to_string();
        } else if let Some(b) = line.strip_prefix("branch refs/heads/") {
            cur_branch = b.to_string();
        } else if line.is_empty() {
            if let Some(p) = cur_path.take() {
                entries.push(WorktreeEntry { path: p, branch: cur_branch.clone() });
            }
        }
    }
    entries
}

fn find_worktree_path(main_root: &Path, target: &str) -> Option<PathBuf> {
    let p = Path::new(target);
    if p.is_dir() {
        return fs::canonicalize(p).ok();
    }
    for e in list_worktrees_raw(main_root) {
        let canon = fs::canonicalize(&e.path).unwrap_or(e.path.clone());
        if canon == main_root {
            continue;
        }
        let base = canon.file_name().unwrap_or_default().to_string_lossy();
        if base == target || e.branch == target {
            return Some(canon);
        }
    }
    None
}

fn resolve_worktree_git_dir(wt_path: &Path) -> Option<PathBuf> {
    let dot_git = wt_path.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    if dot_git.is_file() {
        let txt = fs::read_to_string(&dot_git).ok()?;
        let raw = txt.trim().strip_prefix("gitdir:")?.trim();
        let p = PathBuf::from(raw);
        return Some(if p.is_absolute() { p } else { wt_path.join(p) });
    }
    None
}

/// Pure-Rust Git index v2/v3 fast-path: detects modified or deleted tracked files
/// via lstat(2) without spawning `git`. Returns `true` only when definitely dirty.
fn has_modified_tracked_file_fast(wt_path: &Path) -> bool {
    let Some(git_dir) = resolve_worktree_git_dir(wt_path) else { return false };
    let Ok(data) = fs::read(git_dir.join("index")) else { return false };
    if data.len() < 12 || &data[0..4] != b"DIRC" {
        return false;
    }
    let version = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
    if version != 2 && version != 3 {
        return false;
    }
    let count = u32::from_be_bytes([data[8], data[9], data[10], data[11]]) as usize;
    let mut off = 12usize;
    for _ in 0..count {
        if off + 62 > data.len() { break; }
        let entry_start = off;
        let mtime_sec = u32::from_be_bytes([data[off + 8], data[off + 9], data[off + 10], data[off + 11]]) as i64;
        let file_size = u32::from_be_bytes([data[off + 36], data[off + 37], data[off + 38], data[off + 39]]) as u64;
        let flags = u16::from_be_bytes([data[off + 60], data[off + 61]]);
        let extended = version >= 3 && (flags & 0x4000) != 0;
        let mut path_off = off + 62;
        if extended {
            path_off += 2;
        }
        if path_off >= data.len() { break; }
        let mut path_end = path_off;
        while path_end < data.len() && data[path_end] != 0 {
            path_end += 1;
        }
        if let Ok(rel) = std::str::from_utf8(&data[path_off..path_end]) {
            let full = wt_path.join(rel);
            match fs::symlink_metadata(&full) {
                Err(_) => return true, // tracked file deleted
                Ok(md) => {
                    if md.is_file() && (md.len() != file_size || md.mtime() != mtime_sec) {
                        if md.len() != file_size {
                            return true; // definitely modified
                        }
                    }
                }
            }
        }
        // Pad to 8-byte boundary from entry_start (including at least 1 NUL byte)
        let raw_len = (path_end - entry_start) + 1;
        let padded = (raw_len + 7) & !7;
        off = entry_start + padded;
    }
    false
}

fn is_dirty(wt_path: &Path) -> bool {
    if has_modified_tracked_file_fast(wt_path) {
        return true;
    }
    !run_git_capture(Some(wt_path), &["status", "--porcelain", "--untracked-files=normal"])
        .unwrap_or_default()
        .is_empty()
}

fn is_merged(main_root: &Path, branch: &str, def_branch: &str) -> bool {
    if branch.is_empty() || branch == def_branch || branch == "(detached)" {
        return false;
    }
    let git_dir = main_root.join(".git");
    if let (Some(b_sha), Some(d_sha)) = (
        read_ref_sha(&git_dir, &format!("refs/heads/{}", branch)),
        read_ref_sha(&git_dir, &format!("refs/heads/{}", def_branch)),
    ) {
        if b_sha == d_sha {
            return true;
        }
    }
    Command::new("git")
        .arg("-C")
        .arg(main_root)
        .args(["merge-base", "--is-ancestor", branch, def_branch])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn dir_size_bytes(path: &Path) -> u64 {
    let mut total: u64 = 0;
    let mut stack: Vec<PathBuf> = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            if let Ok(md) = entry.metadata() {
                total = total.saturating_add(md.blocks().saturating_mul(512));
            }
            if ft.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    total
}

fn format_bytes_human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1}G", b / GB)
    } else if b >= MB {
        format!("{:.1}M", b / MB)
    } else if b >= KB {
        format!("{:.0}K", b / KB)
    } else {
        format!("{}B", bytes)
    }
}

fn du_human(path: &Path) -> String {
    format_bytes_human(dir_size_bytes(path))
}

pub fn cmd_worktree_create(args: &[String]) {
    require_git_repo();
    let mut name = String::new();
    let mut base_branch = String::new();
    let mut setup_mode = "run".to_string();
    let mut open_cmd = String::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--from" => { base_branch = args.get(i + 1).cloned().unwrap_or_default(); i += 2; }
            "--setup" => { setup_mode = args.get(i + 1).cloned().unwrap_or_else(|| "run".into()); i += 2; }
            "--open" => { open_cmd = args.get(i + 1).cloned().unwrap_or_default(); i += 2; }
            "-h" | "--help" => {
                println!("Usage: bonsai worktree create <name> [--from <base>] [--setup run|skip] [--open claude|code]");
                return;
            }
            s if s.starts_with('-') => die(&format!("Unknown option: {}", s)),
            s => { name = s.to_string(); i += 1; }
        }
    }
    if name.is_empty() {
        die("Missing worktree name. Usage: bonsai worktree create <name>");
    }

    let main_root = main_repo_root();
    let cfg = load_config(&main_root);

    let min_gb = cfg.get_u64("", "disk_min_gb").unwrap_or(DEFAULT_MIN_DISK_GB);
    let free_gb = free_disk_gb(&main_root);
    if free_gb < min_gb {
        warn(&format!("Low disk space: {} GB free (threshold: {} GB).", free_gb, min_gb));
    }

    let wt_base = resolve_worktree_dir(&main_root, &cfg);
    let _ = fs::create_dir_all(&wt_base);
    let safe_dir = name.replace('/', "-");
    let wt_path = wt_base.join(&safe_dir);
    let prefix = cfg.get("", "branch_prefix").unwrap_or("");
    let branch_name = format!("{}{}", prefix, name);

    if wt_path.exists() {
        die(&format!("Worktree path already exists: {}", wt_path.display()));
    }
    if base_branch.is_empty() {
        base_branch = cfg
            .get("", "base_branch")
            .map(|s| s.to_string())
            .unwrap_or_else(|| default_branch(&main_root));
    }

    info(&format!("Creating worktree {} from {}...", name, base_branch));
    let branch_exists = run_git_capture(
        Some(&main_root),
        &["show-ref", "--verify", "--quiet", &format!("refs/heads/{}", branch_name)],
    )
    .is_ok();

    let status = if branch_exists {
        Command::new("git")
            .arg("-C").arg(&main_root)
            .args(["worktree", "add"])
            .arg(&wt_path)
            .arg(&branch_name)
            .status()
    } else {
        Command::new("git")
            .arg("-C").arg(&main_root)
            .args(["worktree", "add", "-b", &branch_name])
            .arg(&wt_path)
            .arg(&base_branch)
            .status()
    };
    if !matches!(status, Ok(s) if s.success()) {
        die("git worktree add failed");
    }

    if setup_mode == "run" {
        if !wt_path.join(MARKER_FILE).exists() {
            copy_worktree_includes(&main_root, &wt_path);
            run_lifecycle_script(&main_root, &wt_path, &safe_dir, "setup");
            let _ = fs::write(wt_path.join(MARKER_FILE), "bootstrapped\n");
        }
    } else {
        info("Skipping setup (--setup skip)");
    }

    success(&format!("Worktree ready at: {}", wt_path.display()));

    if open_cmd == "code" {
        let _ = Command::new("code").arg(&wt_path).status();
    } else if open_cmd == "claude" {
        let _ = Command::new("claude").current_dir(&wt_path).status();
    }
}

pub fn cmd_worktree_list(args: &[String]) {
    let fast = args.iter().any(|a| a == "--fast" || a == "-f");
    require_git_repo();
    let main_root = main_repo_root();
    let cfg = load_config(&main_root);
    let def_branch = default_branch(&main_root);
    let entries = list_worktrees_raw(&main_root);

    // Parallel inspection across worktrees using std::thread::scope!
    let rows: Vec<(String, String, String, String, String, String, String)> = thread::scope(|s| {
        let handles: Vec<_> = entries
            .iter()
            .map(|e| {
                let main_r = &main_root;
                let cfg_r = &cfg;
                let def_b = &def_branch;
                s.spawn(move || {
                    let canon = fs::canonicalize(&e.path).unwrap_or(e.path.clone());
                    let is_main = canon == *main_r;
                    let base = canon.file_name().unwrap_or_default().to_string_lossy().to_string();
                    let disp_name = if is_main { format!("{} (main)", base) } else { base.clone() };
                    let port = if is_main {
                        "-".to_string()
                    } else {
                        compute_workspace_port(cfg_r, &base).to_string()
                    };
                    let (state, merged, size) = if fast {
                        let st = if has_modified_tracked_file_fast(&canon) { "dirty" } else { "clean" }.to_string();
                        (st, "-".to_string(), "-".to_string())
                    } else {
                        thread::scope(|inner| {
                            let h_dirty = inner.spawn(|| if is_dirty(&canon) { "dirty" } else { "clean" }.to_string());
                            let h_merged = inner.spawn(|| {
                                if is_main {
                                    "-".to_string()
                                } else if is_merged(main_r, &e.branch, def_b) {
                                    "yes".to_string()
                                } else {
                                    "no".to_string()
                                }
                            });
                            let sz = du_human(&canon);
                            (h_dirty.join().unwrap(), h_merged.join().unwrap(), sz)
                        })
                    };
                    (disp_name, e.branch.clone(), state, merged, port, size, canon.display().to_string())
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    println!("{:<24} {:<22} {:<8} {:<8} {:<7} {:<8} {}", "NAME", "BRANCH", "STATE", "MERGED", "PORT", "SIZE", "PATH");
    println!("{}", "-".repeat(108));
    for (n, b, st, m, p, sz, path) in rows {
        println!("{:<24} {:<22} {:<8} {:<8} {:<7} {:<8} {}", n, b, st, m, p, sz, path);
    }
}

pub fn cmd_worktree_path(args: &[String]) {
    require_git_repo();
    let target = args.first().map(|s| s.as_str()).unwrap_or_else(|| die("Usage: bonsai worktree path <name|main>"));
    let main_root = main_repo_root();
    if target == "main" || target == "root" {
        println!("{}", main_root.display());
        return;
    }
    let wt = find_worktree_path(&main_root, target).unwrap_or_else(|| die(&format!("Worktree not found: {}", target)));
    println!("{}", wt.display());
}

pub fn cmd_worktree_port(args: &[String]) {
    require_git_repo();
    let target = args.first().map(|s| s.as_str()).unwrap_or_else(|| die("Usage: bonsai worktree port <name>"));
    let main_root = main_repo_root();
    let cfg = load_config(&main_root);
    let wt = find_worktree_path(&main_root, target).unwrap_or_else(|| die(&format!("Worktree not found: {}", target)));
    let ws = wt.file_name().unwrap_or_default().to_string_lossy().to_string();
    println!("{}", compute_workspace_port(&cfg, &ws));
}

pub fn cmd_worktree_run(args: &[String]) {
    require_git_repo();
    if args.is_empty() {
        die("Usage: bonsai worktree run <name> -- <command...>");
    }
    let target = &args[0];
    let rest = if args.get(1).map(|s| s.as_str()) == Some("--") { &args[2..] } else { &args[1..] };
    if rest.is_empty() {
        die("Missing command. Usage: bonsai worktree run <name> -- <command...>");
    }
    let main_root = main_repo_root();
    let cfg = load_config(&main_root);
    let wt = if target == "main" || target == "root" {
        main_root.clone()
    } else {
        find_worktree_path(&main_root, target).unwrap_or_else(|| die(&format!("Worktree not found: {}", target)))
    };
    let ws = wt.file_name().unwrap_or_default().to_string_lossy().to_string();
    let port = compute_workspace_port(&cfg, &ws);
    let st = Command::new(&rest[0])
        .args(&rest[1..])
        .current_dir(&wt)
        .env("BONSAI_WORKTREE_PATH", &wt)
        .env("BONSAI_ROOT_PATH", &main_root)
        .env("BONSAI_WORKSPACE_NAME", &ws)
        .env("BONSAI_PORT", port.to_string())
        .status()
        .unwrap_or_else(|e| die(&format!("Failed to execute {}: {}", rest[0], e)));
    if !st.success() {
        std::process::exit(st.code().unwrap_or(1));
    }
}

pub fn cmd_worktree_freeze(args: &[String]) {
    require_git_repo();
    let target = args.first().map(|s| s.as_str()).unwrap_or_else(|| die("Usage: bonsai worktree freeze <name>"));
    let main_root = main_repo_root();
    let wt = find_worktree_path(&main_root, target).unwrap_or_else(|| die(&format!("Worktree not found: {}", target)));
    let ws = wt.file_name().unwrap_or_default().to_string_lossy().to_string();
    let before = du_human(&wt);
    info(&format!("Freezing worktree {} (keeping source code, dropping local build caches)...", ws));
    run_lifecycle_script(&main_root, &wt, &ws, "freeze");
    let _ = fs::remove_file(wt.join(MARKER_FILE));
    let after = du_human(&wt);
    success(&format!("Frozen {} ({} -> {}). Source code untouched.", ws, before, after));
}

pub fn cmd_worktree_archive(args: &[String]) {
    require_git_repo();
    let mut target = String::new();
    let mut force = false;
    let mut del_branch = false;
    for a in args {
        match a.as_str() {
            "--force" | "-f" => force = true,
            "--delete-branch" | "-d" => del_branch = true,
            s if s.starts_with('-') => die(&format!("Unknown option: {}", s)),
            s => target = s.to_string(),
        }
    }
    if target.is_empty() {
        die("Usage: bonsai worktree archive <name> [--force] [--delete-branch]");
    }
    let main_root = main_repo_root();
    let wt = find_worktree_path(&main_root, &target).unwrap_or_else(|| die(&format!("Worktree not found: {}", target)));
    if wt == main_root {
        die("Cannot archive the main repository checkout.");
    }
    if is_dirty(&wt) && !force {
        die(&format!("Worktree '{}' has uncommitted changes! Commit/stash first or pass --force.", target));
    }
    let branch = run_git_capture(Some(&wt), &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_default();
    let ws = wt.file_name().unwrap_or_default().to_string_lossy().to_string();

    run_lifecycle_script(&main_root, &wt, &ws, "archive");
    let mut rm_cmd = Command::new("git");
    rm_cmd.arg("-C").arg(&main_root).args(["worktree", "remove"]);
    if force {
        rm_cmd.arg("--force");
    }
    rm_cmd.arg(&wt);
    if !matches!(rm_cmd.status(), Ok(s) if s.success()) {
        die("git worktree remove failed");
    }
    let _ = Command::new("git").arg("-C").arg(&main_root).args(["worktree", "prune"]).status();

    if del_branch && !branch.is_empty() && branch != "HEAD" {
        let flag = if force { "-D" } else { "-d" };
        let _ = Command::new("git").arg("-C").arg(&main_root).args(["branch", flag, &branch]).status();
    }
    success(&format!("Archived worktree {}", ws));
}

pub fn cmd_gc(args: &[String]) {
    require_git_repo();
    let dry_run = args.iter().any(|a| a == "--dry-run" || a == "-n");
    let main_root = main_repo_root();
    let def_branch = default_branch(&main_root);
    let mut cleaned = 0usize;

    for e in list_worktrees_raw(&main_root) {
        let canon = fs::canonicalize(&e.path).unwrap_or(e.path.clone());
        if canon == main_root {
            continue;
        }
        if !is_dirty(&canon) && is_merged(&main_root, &e.branch, &def_branch) {
            let ws = canon.file_name().unwrap_or_default().to_string_lossy().to_string();
            if dry_run {
                info(&format!("[dry-run] Would archive merged & clean worktree: {} ({})", ws, e.branch));
            } else {
                info(&format!("Archiving merged & clean worktree: {} ({})", ws, e.branch));
                run_lifecycle_script(&main_root, &canon, &ws, "archive");
                let _ = Command::new("git").arg("-C").arg(&main_root).args(["worktree", "remove"]).arg(&canon).status();
                let _ = Command::new("git").arg("-C").arg(&main_root).args(["branch", "-d", &e.branch]).stdout(Stdio::null()).stderr(Stdio::null()).status();
            }
            cleaned += 1;
        }
    }

    if dry_run {
        info(&format!("[dry-run] Found {} merged & clean worktree(s) eligible for cleanup.", cleaned));
    } else {
        let _ = Command::new("git").arg("-C").arg(&main_root).args(["worktree", "prune"]).status();
        run_lifecycle_script(&main_root, &main_root, "main", "gc");
        success(&format!("GC complete: archived {} merged worktree(s).", cleaned));
    }
}

pub fn cmd_doctor() {
    require_git_repo();
    let main_root = main_repo_root();
    let cfg = load_config(&main_root);
    let min_gb = cfg.get_u64("", "disk_min_gb").unwrap_or(DEFAULT_MIN_DISK_GB);
    let free = free_disk_gb(&main_root);

    println!("bonsai doctor (v{} — Rust)\n", VERSION);
    success(&format!("Git repo root: {}", main_root.display()));
    if main_root.join("bonsai.yaml").exists() {
        success("bonsai.yaml found");
    } else {
        warn("bonsai.yaml not found (run 'bonsai init')");
    }
    if main_root.join("bonsai.local.yaml").exists() {
        success("bonsai.local.yaml active (personal overrides enabled)");
    }
    let hook = main_root.join(".git/hooks/post-checkout");
    if fs::read_to_string(&hook).map(|s| s.contains("bonsai post-checkout")).unwrap_or(false) {
        success("Git post-checkout hook installed");
    } else {
        warn("Git post-checkout hook not installed (run 'bonsai init')");
    }
    if main_root.join(".worktreeinclude").exists() {
        success(".worktreeinclude found");
    }
    if free >= min_gb {
        success(&format!("Free disk space: {} GB (threshold: {} GB)", free, min_gb));
    } else {
        warn(&format!("Low disk space: {} GB (threshold: {} GB)", free, min_gb));
    }
    if let Some(c) = which("claude") {
        success(&format!("claude CLI found: {}", c.display()));
    }
    let _ = io::stdout().flush();
}

pub fn cmd_shell_init() {
    print!(
        r#"# Add this to ~/.zshrc or ~/.bashrc:
#   eval "$(bonsai shell-init)"
bonsai() {{
  if [ "${{1:-}}" = "switch" ]; then
    shift
    local target_path
    target_path="$(command bonsai worktree path "$@")" || return $?
    cd "$target_path" || return $?
    return 0
  fi
  command bonsai "$@"
}}
"#
    );
}
