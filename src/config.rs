use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{exit, Command};

pub const VERSION: &str = "0.3.0";
pub const MARKER_FILE: &str = ".bonsai-bootstrapped";
pub const DEFAULT_MIN_DISK_GB: u64 = 20;
pub const DEFAULT_PORT_BASE: u32 = 4100;

pub fn info(msg: &str) {
    println!("▸ {}", msg);
}

pub fn success(msg: &str) {
    println!("✓ {}", msg);
}

pub fn warn(msg: &str) {
    eprintln!("! {}", msg);
}

pub fn die(msg: &str) -> ! {
    eprintln!("✗ {}", msg);
    exit(1);
}

pub fn home_dir() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

/// Resolve the bonsai repo home directory (contains `templates/`).
pub fn bonsai_home() -> PathBuf {
    if let Ok(v) = env::var("BONSAI_HOME") {
        let p = PathBuf::from(v);
        if p.join("templates").is_dir() {
            return p;
        }
    }
    if let Ok(exe) = env::current_exe() {
        let real = fs::canonicalize(&exe).unwrap_or(exe);
        // Walk up from bin/bonsai or target/release/bonsai
        let mut cur = real.parent();
        for _ in 0..4 {
            if let Some(dir) = cur {
                if dir.join("templates").is_dir() {
                    return dir.to_path_buf();
                }
                cur = dir.parent();
            }
        }
    }
    PathBuf::from(".")
}

pub fn run_git_capture(dir: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    if let Some(d) = dir {
        cmd.arg("-C").arg(d);
    }
    let out = cmd
        .args(args)
        .output()
        .map_err(|e| format!("failed to run git: {}", e))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn find_git_info_fast() -> Option<(PathBuf, PathBuf, PathBuf)> {
    if env::var_os("GIT_DIR").is_some() {
        return None;
    }
    let mut cur = env::current_dir().ok()?;
    loop {
        let dot_git = cur.join(".git");
        if dot_git.is_dir() {
            let root = fs::canonicalize(&cur).unwrap_or(cur);
            let gd = root.join(".git");
            return Some((root, gd.clone(), gd));
        }
        if dot_git.is_file() {
            let content = fs::read_to_string(&dot_git).ok()?;
            let raw = content.trim().strip_prefix("gitdir:")?.trim();
            let gd_path = {
                let p = PathBuf::from(raw);
                if p.is_absolute() { p } else { cur.join(p) }
            };
            let gd = fs::canonicalize(&gd_path).unwrap_or(gd_path);
            let common = if let Ok(cd_txt) = fs::read_to_string(gd.join("commondir")) {
                let rel = cd_txt.trim();
                let cp = PathBuf::from(rel);
                let resolved = if cp.is_absolute() { cp } else { gd.join(cp) };
                fs::canonicalize(&resolved).unwrap_or(resolved)
            } else if gd.parent().and_then(|p| p.file_name()).and_then(|s| s.to_str()) == Some("worktrees") {
                let p = gd.parent().and_then(|p| p.parent()).unwrap_or(&gd);
                fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
            } else {
                gd.clone()
            };
            let root = fs::canonicalize(&cur).unwrap_or(cur);
            return Some((root, gd, common));
        }
        if !cur.pop() {
            return None;
        }
    }
}

pub fn require_git_repo() {
    if find_git_info_fast().is_some() {
        return;
    }
    if run_git_capture(None, &["rev-parse", "--git-dir"]).is_err() {
        die("Not inside a git repository.");
    }
}

pub fn main_repo_root() -> PathBuf {
    if let Some((_, _, common)) = find_git_info_fast() {
        let parent = common.parent().unwrap_or(&common);
        return fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    }
    let common = run_git_capture(None, &["rev-parse", "--git-common-dir"])
        .unwrap_or_else(|_| die("Not inside a git repository."));
    let p = PathBuf::from(&common);
    let abs = if p.is_absolute() {
        p
    } else {
        env::current_dir().unwrap_or_default().join(p)
    };
    let parent = abs.parent().unwrap_or(&abs);
    fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf())
}

pub fn current_repo_root() -> PathBuf {
    if let Some((root, _, _)) = find_git_info_fast() {
        return root;
    }
    let top = run_git_capture(None, &["rev-parse", "--show-toplevel"])
        .unwrap_or_else(|_| die("Not inside a git repository."));
    fs::canonicalize(&top).unwrap_or_else(|_| PathBuf::from(top))
}

pub fn is_linked_worktree() -> bool {
    if let Some((_, gd, common)) = find_git_info_fast() {
        return gd != common;
    }
    let git_dir = run_git_capture(None, &["rev-parse", "--git-dir"]).unwrap_or_default();
    let common_dir = run_git_capture(None, &["rev-parse", "--git-common-dir"]).unwrap_or_default();
    let g = fs::canonicalize(&git_dir).unwrap_or_else(|_| PathBuf::from(git_dir));
    let c = fs::canonicalize(&common_dir).unwrap_or_else(|_| PathBuf::from(common_dir));
    g != c
}

pub fn read_ref_sha(git_dir: &Path, full_ref: &str) -> Option<String> {
    let loose = git_dir.join(full_ref);
    if let Ok(s) = fs::read_to_string(&loose) {
        let t = s.trim();
        if !t.is_empty() && !t.starts_with("ref:") {
            return Some(t.to_string());
        }
    }
    if let Ok(packed) = fs::read_to_string(git_dir.join("packed-refs")) {
        for line in packed.lines() {
            if line.starts_with('#') || line.starts_with('^') {
                continue;
            }
            if let Some((sha, name)) = line.split_once(' ') {
                if name.trim() == full_ref {
                    return Some(sha.trim().to_string());
                }
            }
        }
    }
    None
}

pub fn read_head_branch(git_dir: &Path) -> String {
    if let Ok(s) = fs::read_to_string(git_dir.join("HEAD")) {
        let t = s.trim();
        if let Some(b) = t.strip_prefix("ref: refs/heads/") {
            return b.to_string();
        }
    }
    "(detached)".to_string()
}

pub fn default_branch(main_root: &Path) -> String {
    let git_dir = main_root.join(".git");
    if git_dir.is_dir() {
        if let Ok(sym) = fs::read_to_string(git_dir.join("refs/remotes/origin/HEAD")) {
            if let Some(b) = sym.trim().strip_prefix("ref: refs/remotes/origin/") {
                if !b.is_empty() {
                    return b.to_string();
                }
            }
        }
        for cand in ["main", "master", "develop"] {
            if read_ref_sha(&git_dir, &format!("refs/heads/{}", cand)).is_some() {
                return cand.to_string();
            }
        }
        let head = read_head_branch(&git_dir);
        if head != "(detached)" {
            return head;
        }
    }
    if let Ok(sym) = run_git_capture(Some(main_root), &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]) {
        if !sym.is_empty() {
            return sym.strip_prefix("origin/").unwrap_or(&sym).to_string();
        }
    }
    for cand in ["main", "master", "develop"] {
        if run_git_capture(Some(main_root), &["show-ref", "--verify", "--quiet", &format!("refs/heads/{}", cand)]).is_ok() {
            return cand.to_string();
        }
    }
    run_git_capture(Some(main_root), &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_else(|_| "main".to_string())
}

#[derive(Default, Clone, Debug)]
pub struct BonsaiConfig {
    pub top: HashMap<String, String>,
    pub sections: HashMap<String, HashMap<String, String>>,
}

impl BonsaiConfig {
    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        if section.is_empty() {
            self.top.get(key).map(|s| s.as_str())
        } else {
            self.sections.get(section).and_then(|m| m.get(key)).map(|s| s.as_str())
        }
    }

    pub fn get_u64(&self, section: &str, key: &str) -> Option<u64> {
        self.get(section, key).and_then(|v| v.parse::<u64>().ok())
    }

    pub fn get_bool(&self, section: &str, key: &str) -> Option<bool> {
        self.get(section, key).and_then(|v| match v.to_lowercase().as_str() {
            "true" | "yes" | "1" => Some(true),
            "false" | "no" | "0" => Some(false),
            _ => None,
        })
    }

    fn parse_into(&mut self, path: &Path) {
        let Ok(content) = fs::read_to_string(path) else { return };
        let mut current_sec: Option<String> = None;
        for raw in content.lines() {
            let line = raw.split('#').next().unwrap_or("").trim_end();
            if line.trim().is_empty() {
                continue;
            }
            let indent = line.len() - line.trim_start_matches(' ').len();
            let stripped = line.trim();
            let Some((k, v)) = stripped.split_once(':') else { continue };
            let key = k.trim().to_string();
            let val = v.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
            if indent == 0 {
                if val.is_empty() {
                    current_sec = Some(key.clone());
                    self.sections.entry(key).or_default();
                } else {
                    current_sec = None;
                    self.top.insert(key, val);
                }
            } else if let Some(ref sec) = current_sec {
                self.sections.entry(sec.clone()).or_default().insert(key, val);
            }
        }
    }
}

pub fn load_config(main_root: &Path) -> BonsaiConfig {
    let mut cfg = BonsaiConfig::default();
    cfg.parse_into(&main_root.join("bonsai.yaml"));
    cfg.parse_into(&main_root.join("bonsai.local.yaml"));
    cfg
}

pub fn try_load_config() -> BonsaiConfig {
    if let Some((_, _, common)) = find_git_info_fast() {
        let root = common.parent().unwrap_or(&common);
        return load_config(root);
    }
    if run_git_capture(None, &["rev-parse", "--git-common-dir"]).is_ok() {
        let root = main_repo_root();
        load_config(&root)
    } else {
        BonsaiConfig::default()
    }
}

pub fn compute_workspace_port(cfg: &BonsaiConfig, ws_name: &str) -> u32 {
    let base = cfg
        .get_u64("", "port_base")
        .map(|v| v as u32)
        .unwrap_or(DEFAULT_PORT_BASE);
    // Deterministic FNV-1a 32-bit hash (zero external commands)
    let mut h: u32 = 2166136261;
    for b in ws_name.as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(16777619);
    }
    base + (h % 1000)
}

#[cfg(target_os = "macos")]
#[repr(C)]
struct StatVfsMac {
    f_bsize: u64,
    f_frsize: u64,
    f_blocks: u32,
    f_bfree: u32,
    f_bavail: u32,
    _pad: [u8; 36],
}

#[cfg(target_os = "macos")]
extern "C" {
    fn statvfs(path: *const std::os::raw::c_char, buf: *mut StatVfsMac) -> std::os::raw::c_int;
}

pub fn free_disk_gb(target: &Path) -> u64 {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        if let Ok(cpath) = CString::new(target.as_os_str().as_bytes()) {
            let mut st = std::mem::MaybeUninit::<StatVfsMac>::zeroed();
            if unsafe { statvfs(cpath.as_ptr(), st.as_mut_ptr()) } == 0 {
                let st = unsafe { st.assume_init() };
                let avail_bytes = (st.f_bavail as u64).saturating_mul(st.f_frsize);
                return avail_bytes / (1024 * 1024 * 1024);
            }
        }
    }
    let out = Command::new("df").args(["-k"]).arg(target).output();
    if let Ok(o) = out {
        let text = String::from_utf8_lossy(&o.stdout);
        if let Some(line) = text.lines().nth(1) {
            if let Some(avail_kb) = line.split_whitespace().nth(3).and_then(|s| s.parse::<u64>().ok()) {
                return avail_kb / 1_048_576;
            }
        }
    }
    999
}

pub fn which(bin: &str) -> Option<PathBuf> {
    if let Some(paths) = env::var_os("PATH") {
        for dir in env::split_paths(&paths) {
            let cand = dir.join(bin);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

pub fn find_android_tool(name: &str) -> Option<PathBuf> {
    if let Some(p) = which(name) {
        return Some(p);
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Ok(v) = env::var(var) {
            if !v.is_empty() {
                roots.push(PathBuf::from(v));
            }
        }
    }
    roots.push(home_dir().join("Library/Android/sdk"));
    for r in roots {
        for sub in ["platform-tools", "emulator", "cmdline-tools/latest/bin"] {
            let cand = r.join(sub).join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}
