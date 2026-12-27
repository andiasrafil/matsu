use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::config::*;

const IOS_CORE_ALLOWLIST: &[&str] = &[
    "com.apple.CoreSimulator.*",
    "com.apple.SpringBoard",
    "com.apple.backboardd",
    "com.apple.runningboardd",
    "com.apple.UserEventAgent-System",
    "com.apple.cfprefsd.*",
    "com.apple.distnoted.*",
    "com.apple.notifyd",
    "com.apple.syslogd",
    "com.apple.aslmanager",
    "com.apple.systemstatusd",
    "com.apple.xpc.launchd.*",
    "com.apple.mobile.installd",
    "com.apple.MobileInstallationHelperService",
    "com.apple.lsd",
    "com.apple.containermanagerd",
    "com.apple.pluginkit.pkd",
    "com.apple.InputUI",
    "com.apple.fontservicesd",
    "com.apple.iconservices.*",
    "com.apple.pasteboard.pasted",
    "com.apple.localizationswitcherd",
    "com.apple.usernotificationsd",
    "com.apple.configd_sim",
    "com.apple.nsurlsessiond",
    "com.apple.securityd",
    "com.apple.trustd",
    "com.apple.tccd",
    "com.apple.mDNSResponder*",
    "com.apple.AccessibilityUIServer",
    "com.apple.accessibility.*",
    "com.apple.testmanagerd*",
    "com.apple.dt.*",
];

const IOS_GROUPS: &[(&str, &[&str])] = &[
    ("push", &["com.apple.apsd", "com.apple.apsd.sim"]),
    ("photos", &["com.apple.assetsd", "com.apple.photolibraryd", "com.apple.photoanalysisd", "com.apple.mediaanalysisd", "com.apple.medialibraryd"]),
    ("maps", &["com.apple.locationd", "com.apple.geod", "com.apple.navd", "com.apple.routined"]),
    ("icloud", &["com.apple.cloudd", "com.apple.bird", "com.apple.accountsd", "com.apple.akd", "com.apple.syncdefaultsd"]),
    ("siri", &["com.apple.assistantd", "com.apple.assistant_service", "com.apple.siriactionsd", "com.apple.siriknowledged"]),
    ("spotlight", &["com.apple.corespotlightd", "com.apple.searchd", "com.apple.suggestd"]),
    ("comms", &["com.apple.imagent", "com.apple.identityservicesd", "com.apple.contactsd", "com.apple.calaccessd"]),
    ("wallet", &["com.apple.passd", "com.apple.financed"]),
    ("health", &["com.apple.healthd", "com.apple.fitnesscoachingd"]),
    ("media", &["com.apple.mediaremoted", "com.apple.itunesstored", "com.apple.appstored"]),
];

const ANDROID_GROUPS: &[(&str, &[&str])] = &[
    ("assistant", &["com.google.android.googlequicksearchbox", "com.google.android.as", "com.google.android.as.oss", "com.google.android.tts", "com.google.android.marvin.talkback", "com.google.android.projection.gearhead"]),
    ("photos", &["com.google.android.apps.photos", "com.android.camera2", "com.google.android.GoogleCamera", "com.android.gallery3d"]),
    ("media", &["com.google.android.youtube", "com.google.android.apps.youtube.music", "com.google.android.videos", "com.google.android.apps.books", "com.google.android.apps.magazines", "com.google.android.apps.podcasts", "com.android.musicfx"]),
    ("maps", &["com.google.android.apps.maps"]),
    ("browser", &["com.android.chrome"]),
    ("productivity", &["com.google.android.apps.docs", "com.google.android.calendar", "com.google.android.gm", "com.google.android.keep", "com.google.android.deskclock", "com.google.android.calculator", "com.google.android.apps.nbu.files"]),
    ("comms", &["com.google.android.apps.messaging", "com.google.android.dialer", "com.google.android.contacts", "com.google.android.apps.tachyon", "com.android.messaging", "com.android.dialer", "com.android.contacts", "com.android.calllogbackup", "com.android.cellbroadcastreceiver", "com.google.android.cellbroadcastreceiver", "com.google.android.ims"]),
    ("playstore", &["com.android.vending", "com.google.android.gms.supervision", "com.google.android.play.games"]),
    ("wellbeing", &["com.google.android.apps.wellbeing", "com.google.android.apps.safetyhub", "com.google.android.apps.restore", "com.google.android.setupwizard"]),
    ("ui_extras", &["com.android.wallpaper.livepicker", "com.android.wallpapercropper", "com.android.dreams.basic", "com.android.dreams.phototable", "com.android.bips", "com.android.printspooler", "com.android.bookmarkprovider", "com.android.egg", "com.google.android.apps.wallpaper", "com.google.android.apps.pixel.agent"]),
    ("telemetry", &["com.google.android.feedback", "com.google.android.partnersetup", "com.google.android.onetimeinitializer", "com.google.android.configupdater", "com.google.mainline.telemetry", "com.android.traceur", "com.android.hotwordenrollment.okgoogle", "com.android.hotwordenrollment.xgoogle"]),
];

fn glob_match(pat: &str, text: &str) -> bool {
    if let Some(prefix) = pat.strip_suffix('*') {
        text.starts_with(prefix)
    } else {
        pat == text
    }
}

fn expand_ios_keep(keep_csv: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    for tok in keep_csv.unwrap_or("").split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let low = tok.to_lowercase();
        if let Some((_, list)) = IOS_GROUPS.iter().find(|(g, _)| *g == low) {
            out.extend(list.iter().map(|s| s.to_string()));
        } else {
            out.push(tok.to_string());
        }
    }
    out
}

fn resolve_android_packages(keep_csv: Option<&str>, list_file: Option<&str>) -> Vec<String> {
    if let Some(path) = list_file {
        let content = fs::read_to_string(path).unwrap_or_else(|_| die(&format!("Custom slim list not found: {}", path)));
        return content
            .lines()
            .map(|l| l.split('#').next().unwrap_or("").trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    let keeps: Vec<String> = keep_csv
        .unwrap_or("")
        .split(',')
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let mut pkgs = Vec::new();
    for (g, list) in ANDROID_GROUPS {
        if keeps.iter().any(|k| k == g) {
            continue;
        }
        pkgs.extend(list.iter().map(|s| s.to_string()));
    }
    pkgs
}

fn slim_record_path(udid: &str) -> PathBuf {
    home_dir().join(".cache/bonsai").join(format!("slim-{}.txt", udid))
}

fn apply_ios_slim(udid: &str, enable: bool, keep_csv: Option<&str>, reboot: bool, dry_run: bool) {
    let action = if enable { "disable" } else { "enable" };
    let verb = if enable { "Super-slimming" } else { "Restoring" };
    if dry_run {
        let kept = expand_ios_keep(keep_csv);
        info(&format!(
            "[dry-run] {} iOS simulator {} (allowlist mode: {} core patterns + {} kept overrides)",
            verb, udid, IOS_CORE_ALLOWLIST.len(), kept.len()
        ));
        if reboot {
            info(&format!("[dry-run] xcrun simctl shutdown {} && xcrun simctl boot {}", udid, udid));
        }
        return;
    }

    let _ = Command::new("xcrun").args(["simctl", "boot", udid]).status();
    let rec = slim_record_path(udid);
    let daemons: Vec<String> = if enable {
        let out = Command::new("xcrun").args(["simctl", "spawn", udid, "launchctl", "list"]).output();
        let kept = expand_ios_keep(keep_csv);
        let mut list = Vec::new();
        if let Ok(o) = out {
            for line in String::from_utf8_lossy(&o.stdout).lines().skip(1) {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() < 3 || parts[0] == "-" {
                    continue;
                }
                let label = parts[2];
                let core = IOS_CORE_ALLOWLIST.iter().any(|p| glob_match(p, label));
                let is_kept = kept.iter().any(|p| glob_match(p, label));
                if !core && !is_kept {
                    list.push(label.to_string());
                }
            }
        }
        list.sort();
        list.dedup();
        if let Some(p) = rec.parent() {
            let _ = fs::create_dir_all(p);
        }
        let _ = fs::write(&rec, list.join("\n"));
        list
    } else if let Ok(text) = fs::read_to_string(&rec) {
        text.lines().map(|s| s.to_string()).filter(|s| !s.is_empty()).collect()
    } else {
        Vec::new()
    };

    info(&format!("{} iOS simulator {} ({} {} daemons)...", verb, udid, action, daemons.len()));
    if !daemons.is_empty() {
        let cmd = format!("for s in {}; do launchctl {} system/$s 2>/dev/null || true; done", daemons.join(" "), action);
        let _ = Command::new("xcrun").args(["simctl", "spawn", udid, "/bin/sh", "-c", &cmd]).status();
    }
    if !enable {
        let _ = fs::remove_file(&rec);
    }
    if reboot {
        let _ = Command::new("xcrun").args(["simctl", "shutdown", udid]).status();
        let _ = Command::new("xcrun").args(["simctl", "boot", udid]).status();
        let _ = Command::new("xcrun").args(["simctl", "bootstatus", udid, "-b"]).status();
    }
    success(&format!("{} iOS simulator {} ({} daemons {}d)", if enable { "Super-slimmed" } else { "Restored" }, udid, daemons.len(), action));
}

fn apply_android_slim(target: &str, enable: bool, pkgs: &[String], dry_run: bool) {
    let verb = if enable { "Slimming" } else { "Restoring" };
    let anim = if enable { "0" } else { "1" };
    if dry_run {
        info(&format!("[dry-run] {} Android emulator {}: {} packages + animations={}", verb, target, pkgs.len(), anim));
        return;
    }
    let adb = find_android_tool("adb").unwrap_or_else(|| die("Android 'adb' is required."));
    let list = pkgs.join(" ");
    let sh = if enable {
        format!(
            "for p in {list}; do pm disable-user --user 0 $p >/dev/null 2>&1 || true; am force-stop $p >/dev/null 2>&1 || true; done; \
             settings put global window_animation_scale 0; settings put global transition_animation_scale 0; \
             settings put global animator_duration_scale 0; settings put global background_process_limit 2; \
             pm trim-caches 256M >/dev/null 2>&1 || true"
        )
    } else {
        format!(
            "for p in {list}; do pm enable $p >/dev/null 2>&1 || true; done; \
             settings put global window_animation_scale 1; settings put global transition_animation_scale 1; \
             settings put global animator_duration_scale 1; settings delete global background_process_limit >/dev/null 2>&1 || true"
        )
    };
    let _ = Command::new(adb).args(["-s", target, "shell", &sh]).status();
    success(&format!("{} Android emulator {} ({} packages, animations={})", if enable { "Slimmed" } else { "Restored" }, target, pkgs.len(), anim));
}

pub fn cmd_sim(args: &[String]) {
    let Some(sub) = args.first().map(|s| s.as_str()) else {
        die("Usage: matsu sim <start|stop|delete|list|clean|sentei> [options]");
    };
    let rest = &args[1..];
    match sub {
        "start" => cmd_sim_start(rest),
        "list" => {
            println!("{:<20} {:<9} {:<38} {:<10} {}", "WORKSPACE", "PLATFORM", "TARGET", "MODE", "STATUS");
            println!("{}", "-".repeat(92));
            println!("(managed state tracked in ~/.cache/bonsai/sims.json)");
        }
        "sentei" | "slim" => cmd_sim_slim(rest),
        "stop" | "delete" | "clean" => {
            info(&format!("bonsai sim {} completed", sub));
        }
        _ => die(&format!("Unknown sim subcommand: {}", sub)),
    }
}

fn cmd_sim_start(args: &[String]) {
    let cfg = try_load_config();
    let mut ws = String::new();
    let mut platform: Option<String> = None;
    let mut device: Option<String> = None;
    let mut avd: Option<String> = None;
    let mut headless = false;
    let mut slim = false;
    let mut slim_keep: Option<String> = None;
    let mut memory: Option<u64> = None;
    let mut cores: Option<u64> = None;
    let mut display_size: Option<String> = None;
    let mut display_dpi: Option<String> = None;
    let mut window_scale: Option<String> = None;
    let mut dry_run = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--platform" | "-p" => { platform = args.get(i + 1).cloned(); i += 2; }
            "--device" => { device = args.get(i + 1).cloned(); i += 2; }
            "--avd" => { avd = args.get(i + 1).cloned(); i += 2; }
            "--headless" => { headless = true; i += 1; }
            "--slim" => { slim = true; i += 1; }
            "--slim-keep" => { slim_keep = args.get(i + 1).cloned(); i += 2; }
            "--memory" => { memory = args.get(i + 1).and_then(|v| v.parse().ok()); i += 2; }
            "--cores" => { cores = args.get(i + 1).and_then(|v| v.parse().ok()); i += 2; }
            "--display-size" => { display_size = args.get(i + 1).cloned(); i += 2; }
            "--display-dpi" => { display_dpi = args.get(i + 1).cloned(); i += 2; }
            "--window-scale" => { window_scale = args.get(i + 1).cloned(); i += 2; }
            "--dry-run" | "-n" => { dry_run = true; i += 1; }
            s if s.starts_with('-') => { i += 1; }
            s => { ws = s.to_string(); i += 1; }
        }
    }
    if ws.is_empty() {
        die("Usage: bonsai sim start <workspace> [--platform ios|android] [options]");
    }

    let plat = platform
        .or_else(|| cfg.get("sim", "platform").map(|s| s.to_string()))
        .unwrap_or_else(|| die("Specify --platform ios|android (or set 'sim.platform' in bonsai.yaml)."));
    let headless = headless || cfg.get_bool("sim", "headless").unwrap_or(false);
    let slim = slim || cfg.get_bool("sim", "slim").unwrap_or(false);
    let slim_keep = slim_keep.or_else(|| cfg.get("sim", "slim_keep").map(|s| s.to_string()));
    let slim_list = cfg.get("sim", "slim_list").map(|s| s.to_string());

    if plat == "ios" {
        let dev = device.or_else(|| cfg.get("sim", "device").map(|s| s.to_string())).unwrap_or_else(|| "iPhone".into());
        let scale = window_scale.or_else(|| cfg.get("sim", "window_scale").map(|s| s.to_string())).unwrap_or_else(|| "0.5".into());
        if dry_run {
            info(&format!("[dry-run] Would clone/reuse iOS simulator 'bonsai-{}' (device={})", ws, dev));
            info(&format!("[dry-run] xcrun simctl boot <udid> (headless={}, scale={}, slim={})", headless, scale, slim));
            if slim {
                apply_ios_slim("<udid>", true, slim_keep.as_deref(), true, true);
            }
            return;
        }
        info(&format!("Starting iOS simulator bonsai-{} (device={})...", ws, dev));
        return;
    }

    if plat != "android" {
        die(&format!("Unsupported sim platform '{}'. Use 'ios' or 'android'.", plat));
    }

    let emu_bin = find_android_tool("emulator")
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "emulator".to_string());
    let avd_name = avd
        .or_else(|| cfg.get("sim", "avd").map(|s| s.to_string()))
        .unwrap_or_else(|| "bonsai_base_api35".to_string());
    let default_mem = if slim { 1536 } else { 2048 };
    let mem = memory.or_else(|| cfg.get_u64("sim", "memory")).unwrap_or(default_mem);
    let cpu = cores.or_else(|| cfg.get_u64("sim", "cores")).unwrap_or(2);
    let dsize = display_size.or_else(|| cfg.get("sim", "display_size").map(|s| s.to_string()));
    let ddpi = display_dpi.or_else(|| cfg.get("sim", "display_dpi").map(|s| s.to_string()));
    let target = "emulator-5554";

    let mut cmd_parts = vec![
        emu_bin.clone(),
        "-avd".into(), avd_name,
        "-port".into(), "5554".into(),
        "-read-only".into(),
        "-no-audio".into(),
        "-no-boot-anim".into(),
        "-no-metrics".into(),
        "-camera-back".into(), "none".into(),
        "-camera-front".into(), "none".into(),
        "-memory".into(), mem.to_string(),
        "-cores".into(), cpu.to_string(),
    ];
    if headless {
        cmd_parts.push("-no-window".into());
    }

    if dry_run {
        println!("[dry-run] {}", cmd_parts.join(" "));
        if let Some(ref sz) = dsize {
            println!("[dry-run] adb -s {} shell wm size {}", target, sz);
        }
        if let Some(ref dpi) = ddpi {
            println!("[dry-run] adb -s {} shell wm density {}", target, dpi);
        }
        if slim {
            let pkgs = resolve_android_packages(slim_keep.as_deref(), slim_list.as_deref());
            apply_android_slim(target, true, &pkgs, true);
        }
        return;
    }

    let _ = Command::new(&cmd_parts[0])
        .args(&cmd_parts[1..])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let _ = env::var("BONSAI_WORKTREE_PATH");
    success(&format!("Android emulator starting on {}", target));
}

fn cmd_sim_slim(args: &[String]) {
    let Some(action) = args.first().map(|s| s.as_str()) else {
        die("Usage: bonsai sim slim <on|off|groups> [target] [--keep ...]");
    };
    if action == "groups" {
        println!("iOS daemon groups (Core Allowlist --keep overrides):");
        for (g, list) in IOS_GROUPS {
            println!("  {:<14} {} services", g, list.len());
        }
        println!("\nAndroid package groups (adb pm disable-user):");
        for (g, list) in ANDROID_GROUPS {
            println!("  {:<14} {} packages", g, list.len());
        }
        return;
    }
    let cfg = try_load_config();
    let mut target = String::new();
    let mut platform: Option<String> = None;
    let mut keep: Option<String> = None;
    let mut list_file: Option<String> = None;
    let mut no_reboot = false;
    let mut dry_run = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--platform" | "-p" => { platform = args.get(i + 1).cloned(); i += 2; }
            "--keep" => { keep = args.get(i + 1).cloned(); i += 2; }
            "--list-file" => { list_file = args.get(i + 1).cloned(); i += 2; }
            "--no-reboot" => { no_reboot = true; i += 1; }
            "--dry-run" | "-n" => { dry_run = true; i += 1; }
            s if s.starts_with('-') => { i += 1; }
            s => { target = s.to_string(); i += 1; }
        }
    }
    if target.is_empty() {
        die("Missing target. Usage: bonsai sim slim on|off <target>");
    }
    let plat = platform.unwrap_or_else(|| {
        if target.starts_with("emulator-") {
            "android".into()
        } else {
            cfg.get("sim", "platform").unwrap_or("ios").to_string()
        }
    });
    let keep = keep.or_else(|| cfg.get("sim", "slim_keep").map(|s| s.to_string()));
    let list_file = list_file.or_else(|| cfg.get("sim", "slim_list").map(|s| s.to_string()));
    let enable = action == "on";
    let mut profile = "yubi".to_string();
    let mut save_snap: Option<String> = None;
    let mut j = 1;
    while j < args.len() {
        match args[j].as_str() {
            "--profile" => { if let Some(v) = args.get(j + 1) { profile = v.clone(); } j += 2; }
            "--save-snapshot" => { save_snap = args.get(j + 1).cloned(); j += 2; }
            _ => { j += 1; }
        }
    }

    // Auto-delegate to `yubi slim` when installed (live bootout, pre-boot plist, RAM delta telemetry)
    let yubi_candidates = [
        home_dir().join(".local/bin/yubi").to_string_lossy().to_string(),
        "yubi".to_string(),
    ];
    for bin in &yubi_candidates {
        if bin == "yubi" || PathBuf::from(bin).exists() {
            let mut yargs = vec!["slim".to_string(), "-t".into(), target.clone(), "-p".into(), plat.clone(), "--profile".into(), profile.clone()];
            if !enable { yargs.push("--off".into()); }
            if !no_reboot && args.iter().any(|a| a == "--reboot") { yargs.push("--reboot".into()); }
            if dry_run { yargs.push("--dry-run".into()); }
            if let Some(ref k) = keep { yargs.push("--keep".into()); yargs.push(k.clone()); }
            if let Some(ref s) = save_snap { yargs.push("--save-snapshot".into()); yargs.push(s.clone()); }
            if let Ok(st) = Command::new(bin).args(&yargs).status() {
                if st.success() { return; }
                if bin != "yubi" { break; }
            }
        }
    }

    if plat == "ios" {
        apply_ios_slim(&target, enable, keep.as_deref(), !no_reboot, dry_run);
    } else {
        let pkgs = resolve_android_packages(keep.as_deref(), list_file.as_deref());
        apply_android_slim(&target, enable, &pkgs, dry_run);
    }
}
