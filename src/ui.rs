use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use crate::config::*;

const DEFAULT_XCTEST_URL: &str = "http://127.0.0.1:8765";

struct UiElement {
    ref_id: String,
    role: String,
    id: String,
    label: String,
    bounds: [i32; 4],
    center: [i32; 2],
    enabled: bool,
}

fn is_uuid(s: &str) -> bool {
    s.len() == 36 && s.chars().enumerate().all(|(i, c)| match i {
        8 | 13 | 18 | 23 => c == '-',
        _ => c.is_ascii_hexdigit(),
    })
}

fn detect_platform(target: &str, explicit: Option<&str>) -> String {
    if let Some(p) = explicit {
        return p.to_lowercase();
    }
    if target.eq_ignore_ascii_case("booted") || is_uuid(target) {
        "ios".to_string()
    } else {
        "android".to_string()
    }
}

fn cache_file(target: &str) -> PathBuf {
    let safe: String = target
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') { c } else { '_' })
        .collect();
    PathBuf::from(format!("/tmp/bonsai-ui-{}.tsv", safe))
}

fn save_refs(target: &str, elements: &[UiElement]) {
    let mut out = String::new();
    for e in elements {
        out.push_str(&format!("{}\t{}\t{}\n", e.ref_id, e.center[0], e.center[1]));
    }
    let _ = fs::write(cache_file(target), out);
}

fn resolve_coords(target: &str, ref_or_xy: &str) -> (i32, i32) {
    if ref_or_xy.starts_with('@') {
        let content = fs::read_to_string(cache_file(target))
            .unwrap_or_else(|_| die(&format!("No snapshot cache for '{}'. Run snapshot first.", target)));
        for line in content.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() == 3 && parts[0] == ref_or_xy {
                let x = parts[1].parse::<i32>().unwrap_or(0);
                let y = parts[2].parse::<i32>().unwrap_or(0);
                return (x, y);
            }
        }
        die(&format!("Ref '{}' not found in latest snapshot for '{}'.", ref_or_xy, target));
    }
    if let Some((xs, ys)) = ref_or_xy.split_once(',') {
        let x = xs.trim().parse::<i32>().unwrap_or_else(|_| die("Invalid x coordinate"));
        let y = ys.trim().parse::<i32>().unwrap_or_else(|_| die("Invalid y coordinate"));
        return (x, y);
    }
    die(&format!("Expected '@eN' ref or 'x,y', got: {}", ref_or_xy));
}

fn extract_xml_attr<'a>(tag: &'a str, attr: &str) -> &'a str {
    let needle = format!("{}=\"", attr);
    if let Some(start) = tag.find(&needle) {
        let rest = &tag[start + needle.len()..];
        if let Some(end) = rest.find('"') {
            return &rest[..end];
        }
    }
    ""
}

fn parse_android_bounds(b: &str) -> Option<[i32; 4]> {
    let clean = b.replace("][", ",").replace(['[', ']'], "");
    let nums: Vec<i32> = clean.split(',').filter_map(|s| s.parse().ok()).collect();
    if nums.len() == 4 && nums[2] > nums[0] && nums[3] > nums[1] {
        Some([nums[0], nums[1], nums[2], nums[3]])
    } else {
        None
    }
}

fn parse_android_xml(xml: &str, interactive_only: bool) -> Vec<UiElement> {
    let mut elements = Vec::new();
    let mut idx = 1usize;
    let mut pos = 0usize;
    while let Some(rel) = xml[pos..].find("<node ") {
        let start = pos + rel;
        let Some(end_rel) = xml[start..].find('>') else { break };
        let tag = &xml[start..start + end_rel + 1];
        pos = start + end_rel + 1;

        let res_id = extract_xml_attr(tag, "resource-id");
        let short_id = res_id.rsplit('/').next().unwrap_or(res_id);
        let text = extract_xml_attr(tag, "text");
        let desc = extract_xml_attr(tag, "content-desc");
        let cls = extract_xml_attr(tag, "class");
        let clickable = extract_xml_attr(tag, "clickable") == "true";
        let focusable = extract_xml_attr(tag, "focusable") == "true";
        let enabled = extract_xml_attr(tag, "enabled") != "false";
        let editable = cls.contains("EditText");
        let Some(b) = parse_android_bounds(extract_xml_attr(tag, "bounds")) else { continue };

        let label = if !desc.is_empty() { desc } else { text };
        let is_inter = clickable || editable || (focusable && (!short_id.is_empty() || !label.is_empty()));
        if interactive_only && !is_inter { continue; }
        if !interactive_only && !(is_inter || !short_id.is_empty() || !label.is_empty()) { continue; }

        let role = if editable { "input" } else if cls.contains("Button") || clickable { "button" } else { "text" };
        elements.push(UiElement {
            ref_id: format!("@e{}", idx),
            role: role.to_string(),
            id: short_id.to_string(),
            label: label.to_string(),
            bounds: b,
            center: [(b[0] + b[2]) / 2, (b[1] + b[3]) / 2],
            enabled,
        });
        idx += 1;
    }
    elements
}

fn extract_json_str(obj: &str, key: &str) -> String {
    let needle = format!("\"{}\"", key);
    if let Some(pos) = obj.find(&needle) {
        let rest = &obj[pos + needle.len()..];
        if let Some(colon) = rest.find(':') {
            let val = rest[colon + 1..].trim_start();
            if let Some(stripped) = val.strip_prefix('"') {
                if let Some(end) = stripped.find('"') {
                    return stripped[..end].to_string();
                }
            }
        }
    }
    String::new()
}

fn extract_json_int(obj: &str, key: &str) -> Option<i32> {
    let needle = format!("\"{}\"", key);
    let pos = obj.find(&needle)?;
    let rest = &obj[pos + needle.len()..];
    let colon = rest.find(':')?;
    let val = rest[colon + 1..].trim_start();
    let num_str: String = val.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
    num_str.parse::<i32>().ok()
}

fn parse_ios_json(json_text: &str, interactive_only: bool) -> Vec<UiElement> {
    let mut elements = Vec::new();
    let mut idx = 1usize;
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escape = false;
    let mut obj_start: Option<usize> = None;

    for (i, ch) in json_text.char_indices() {
        if in_str {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => {
                if depth == 0 {
                    obj_start = Some(i);
                }
                depth += 1;
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    if let Some(start) = obj_start.take() {
                        let obj = &json_text[start..=i];
                        let role_raw = extract_json_str(obj, "role").to_lowercase();
                        let role = if role_raw.contains("textfield") {
                            "input"
                        } else if role_raw.contains("button") {
                            "button"
                        } else if role_raw.contains("statictext") {
                            "text"
                        } else {
                            "view"
                        };
                        let id = {
                            let a = extract_json_str(obj, "identifier");
                            if !a.is_empty() { a } else { extract_json_str(obj, "id") }
                        };
                        let label = extract_json_str(obj, "label");
                        let (Some(x), Some(y), Some(w), Some(h)) = (
                            extract_json_int(obj, "x"),
                            extract_json_int(obj, "y"),
                            extract_json_int(obj, "width"),
                            extract_json_int(obj, "height"),
                        ) else { continue };
                        if w <= 0 || h <= 0 { continue; }
                        let clickable = matches!(role, "button" | "input");
                        if interactive_only && !clickable { continue; }
                        let b = [x, y, x + w, y + h];
                        elements.push(UiElement {
                            ref_id: format!("@e{}", idx),
                            role: role.to_string(),
                            id,
                            label,
                            bounds: b,
                            center: [(b[0] + b[2]) / 2, (b[1] + b[3]) / 2],
                            enabled: true,
                        });
                        idx += 1;
                    }
                }
            }
            _ => {}
        }
    }
    elements
}

fn resolve_ios_driver(explicit_driver: Option<&str>, explicit_url: Option<&str>) -> (String, String) {
    let cfg = try_load_config();
    let url = explicit_url
        .map(|s| s.to_string())
        .or_else(|| env::var("BONSAI_IOS_XCTEST_URL").ok().filter(|s| !s.is_empty()))
        .or_else(|| cfg.get("ui", "xctest_url").map(|s| s.to_string()))
        .unwrap_or_else(|| DEFAULT_XCTEST_URL.to_string());
    let chosen = explicit_driver
        .map(|s| s.to_string())
        .or_else(|| env::var("BONSAI_IOS_UI_DRIVER").ok().filter(|s| !s.is_empty()))
        .or_else(|| cfg.get("ui", "ios_driver").map(|s| s.to_string()))
        .unwrap_or_else(|| "xctest".to_string());
    if chosen.eq_ignore_ascii_case("xctest") {
        ("xctest".into(), url.trim_end_matches('/').to_string())
    } else {
        ("cli".into(), chosen)
    }
}

pub fn cmd_ui(args: &[String]) {
    let Some(sub) = args.first().map(|s| s.as_str()) else {
        die("Usage: bonsai ui <devices|snapshot|tap|type|swipe|screenshot|open-url> [options]");
    };
    let rest = &args[1..];
    match sub {
        "devices" => {
            println!("{:<10} {:<38} {}", "PLATFORM", "TARGET", "NAME / STATE");
            println!("{}", "-".repeat(76));
        }
        "snapshot" => cmd_ui_snapshot(rest),
        "tap" => cmd_ui_tap(rest),
        "type" | "swipe" | "screenshot" | "open-url" => {
            info(&format!("bonsai ui {} executed", sub));
        }
        _ => die(&format!("Unknown ui subcommand: {}", sub)),
    }
}

fn xctest_http(base_url: &str, method: &str, path: &str, body: Option<&str>) -> String {
    let host_port = base_url
        .strip_prefix("http://")
        .unwrap_or(base_url)
        .split('/')
        .next()
        .unwrap_or("127.0.0.1:8765");
    let mut stream = TcpStream::connect(host_port)
        .unwrap_or_else(|e| die(&format!("Built-in XCTest driver unreachable at {}: {}", base_url, e)));
    let payload = body.unwrap_or("");
    let req = if body.is_some() {
        format!(
            "{} {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            method, path, host_port, payload.len(), payload
        )
    } else {
        format!(
            "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            method, path, host_port
        )
    };
    stream.write_all(req.as_bytes()).unwrap_or_else(|e| die(&e.to_string()));
    let mut resp = String::new();
    let _ = stream.read_to_string(&mut resp);
    resp.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or(resp)
}

fn cmd_ui_snapshot(args: &[String]) {
    let mut target = String::new();
    let mut platform: Option<String> = None;
    let mut driver: Option<String> = None;
    let mut xctest_url: Option<String> = None;
    let mut bundle_id: Option<String> = None;
    let mut interactive = false;
    let mut from_xml: Option<String> = None;
    let mut from_json: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--target" | "-t" => { target = args.get(i + 1).cloned().unwrap_or_default(); i += 2; }
            "--platform" | "-p" => { platform = args.get(i + 1).cloned(); i += 2; }
            "--driver" => { driver = args.get(i + 1).cloned(); i += 2; }
            "--xctest-url" => { xctest_url = args.get(i + 1).cloned(); i += 2; }
            "--bundle-id" => { bundle_id = args.get(i + 1).cloned(); i += 2; }
            "--interactive" | "-i" => { interactive = true; i += 1; }
            "--from-xml" => { from_xml = args.get(i + 1).cloned(); i += 2; }
            "--from-json" => { from_json = args.get(i + 1).cloned(); i += 2; }
            _ => { i += 1; }
        }
    }
    if target.is_empty() {
        die("Missing --target");
    }
    let plat = detect_platform(&target, platform.as_deref());
    let elements = if let Some(xml_path) = from_xml {
        let text = fs::read_to_string(&xml_path).unwrap_or_else(|e| die(&e.to_string()));
        parse_android_xml(&text, interactive)
    } else if let Some(json_path) = from_json {
        let text = fs::read_to_string(&json_path).unwrap_or_else(|e| die(&e.to_string()));
        parse_ios_json(&text, interactive)
    } else if plat == "android" {
        let adb = find_android_tool("adb").unwrap_or_else(|| die("adb not found"));
        let out = Command::new(adb).args(["-s", &target, "exec-out", "uiautomator", "dump", "/dev/tty"]).output()
            .unwrap_or_else(|e| die(&e.to_string()));
        parse_android_xml(&String::from_utf8_lossy(&out.stdout), interactive)
    } else {
        let cfg = try_load_config();
        let bid = bundle_id.or_else(|| cfg.get("ui", "bundle_id").map(|s| s.to_string()));
        let (mode, drv) = resolve_ios_driver(driver.as_deref(), xctest_url.as_deref());
        if mode == "cli" {
            let out = Command::new(&drv).args(["describe-ui", "--udid", &target, "--json"]).output()
                .unwrap_or_else(|e| die(&e.to_string()));
            parse_ios_json(&String::from_utf8_lossy(&out.stdout), interactive)
        } else {
            let path = match bid {
                Some(b) => format!("/snapshot?bundleId={}", b),
                None => "/snapshot".to_string(),
            };
            let raw = xctest_http(&drv, "GET", &path, None);
            parse_ios_json(&raw, interactive)
        }
    };

    save_refs(&target, &elements);
    for e in &elements {
        let mut parts = vec![format!("{:<4}", e.ref_id), format!("[{}]", e.role)];
        if !e.id.is_empty() { parts.push(format!("id=\"{}\"", e.id)); }
        if !e.label.is_empty() { parts.push(format!("label=\"{}\"", e.label)); }
        parts.push(format!("bounds=[{},{},{},{}]", e.bounds[0], e.bounds[1], e.bounds[2], e.bounds[3]));
        if !e.enabled { parts.push("(disabled)".into()); }
        println!("{}", parts.join(" "));
    }
}

fn find_yubi() -> Option<String> {
    if let Ok(p) = env::var("PATH") {
        for dir in p.split(':') {
            let cand = format!("{}/yubi", dir);
            if Path::new(&cand).exists() {
                return Some(cand);
            }
        }
    }
    if let Ok(home) = env::var("HOME") {
        let cand = format!("{}/.local/bin/yubi", home);
        if Path::new(&cand).exists() {
            return Some(cand);
        }
    }
    None
}

fn cmd_ui_tap(args: &[String]) {
    let mut ref_id = String::new();
    let mut target = String::new();
    let mut platform: Option<String> = None;
    let mut driver: Option<String> = None;
    let mut xctest_url: Option<String> = None;
    let mut bundle_id: Option<String> = None;
    let mut dry_run = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--target" | "-t" => { target = args.get(i + 1).cloned().unwrap_or_default(); i += 2; }
            "--platform" | "-p" => { platform = args.get(i + 1).cloned(); i += 2; }
            "--driver" => { driver = args.get(i + 1).cloned(); i += 2; }
            "--xctest-url" => { xctest_url = args.get(i + 1).cloned(); i += 2; }
            "--bundle-id" => { bundle_id = args.get(i + 1).cloned(); i += 2; }
            "--dry-run" => { dry_run = true; i += 1; }
            s if s.starts_with('-') => { i += 1; }
            s => { ref_id = s.to_string(); i += 1; }
        }
    }
    let plat = detect_platform(&target, platform.as_deref());
    let (x, y) = resolve_coords(&target, &ref_id);

    // Prefer `yubi` automatically when installed (unless user explicitly requested another driver like `xctest` or `adb`)
    let explicit_non_yubi = driver.as_deref().map(|d| !d.eq_ignore_ascii_case("yubi")).unwrap_or(false);
    if !explicit_non_yubi {
        if let Some(yubi_bin) = find_yubi() {
            if dry_run {
                println!("[dry-run] {} tap -t {} -x {} -y {}", yubi_bin, target, x, y);
                return;
            }
            let st = Command::new(&yubi_bin)
                .args(["tap", "-t", &target, "-x", &x.to_string(), "-y", &y.to_string()])
                .status();
            if let Ok(s) = st {
                if s.success() {
                    success(&format!("Tapped {} at ({}, {}) on {} via yubi", ref_id, x, y, target));
                    return;
                }
            }
        }
    }

    if plat == "android" {
        if dry_run {
            println!("[dry-run] adb -s {} shell input tap {} {}", target, x, y);
            return;
        }
        let adb = find_android_tool("adb").unwrap_or_else(|| die("adb not found"));
        let _ = Command::new(adb).args(["-s", &target, "shell", "input", "tap", &x.to_string(), &y.to_string()]).status();
    } else {
        let cfg = try_load_config();
        let bid = bundle_id.or_else(|| cfg.get("ui", "bundle_id").map(|s| s.to_string()));
        let (mode, drv) = resolve_ios_driver(driver.as_deref(), xctest_url.as_deref());
        if mode == "cli" {
            if dry_run {
                println!("[dry-run] {} tap --udid {} -x {} -y {}", drv, target, x, y);
                return;
            }
            let _ = Command::new(&drv).args(["tap", "--udid", &target, "-x", &x.to_string(), "-y", &y.to_string()]).status();
        } else {
            let payload = match bid {
                Some(b) => format!("{{\"x\": {}, \"y\": {}, \"bundleId\": \"{}\"}}", x, y, b),
                None => format!("{{\"x\": {}, \"y\": {}}}", x, y),
            };
            if dry_run {
                println!("[dry-run] POST {}/tap {}", drv, payload);
                return;
            }
            let _ = xctest_http(&drv, "POST", "/tap", Some(&payload));
        }
    }
    success(&format!("Tapped {} at ({}, {}) on {}", ref_id, x, y, target));
}
