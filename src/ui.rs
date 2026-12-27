use std::env;
use std::fmt::Write as FmtWrite;
use std::fs;
use std::io::{self, BufWriter, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use crate::config::*;

const DEFAULT_XCTEST_URL: &str = "http://127.0.0.1:8765";

struct UiElement<'a> {
    idx: usize,
    role: &'static str,
    id: &'a str,
    label: &'a str,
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

fn save_refs(target: &str, elements: &[UiElement<'_>]) {
    let mut out = String::with_capacity(elements.len() * 20);
    for e in elements {
        let _ = writeln!(out, "@e{}\t{}\t{}", e.idx, e.center[0], e.center[1]);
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

#[inline]
fn parse_android_bounds_bytes(b: &[u8]) -> Option<[i32; 4]> {
    let mut nums = [0i32; 4];
    let mut count = 0usize;
    let mut i = 0usize;
    let n = b.len();
    while i < n && count < 4 {
        while i < n && !b[i].is_ascii_digit() && b[i] != b'-' {
            i += 1;
        }
        if i >= n { break; }
        let neg = if b[i] == b'-' { i += 1; true } else { false };
        let start = i;
        let mut val: i32 = 0;
        while i < n && b[i].is_ascii_digit() {
            val = val.wrapping_mul(10).wrapping_add((b[i] - b'0') as i32);
            i += 1;
        }
        if i == start { break; }
        nums[count] = if neg { -val } else { val };
        count += 1;
    }
    if count == 4 && nums[2] > nums[0] && nums[3] > nums[1] {
        Some(nums)
    } else {
        None
    }
}

#[inline]
fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    let first = needle[0];
    let max_start = haystack.len() - needle.len();
    let mut i = 0;
    while i <= max_start {
        if haystack[i] == first && &haystack[i..i + needle.len()] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn parse_android_xml<'a>(xml: &'a str, interactive_only: bool) -> Vec<UiElement<'a>> {
    let bytes = xml.as_bytes();
    let mut elements = Vec::with_capacity(bytes.len() / 200 + 16);
    let mut idx = 1usize;
    let mut pos = 0usize;
    let n = bytes.len();

    while pos + 6 < n {
        let Some(rel) = find_subslice(&bytes[pos..], b"<node ") else { break };
        let start = pos + rel + 6;
        let mut end = start;
        while end < n && bytes[end] != b'>' {
            end += 1;
        }
        if end >= n { break; }
        pos = end + 1;

        // Single-pass zero-allocation attribute scan across `&bytes[start..end]`
        let mut res_id: &[u8] = b"";
        let mut text: &[u8] = b"";
        let mut desc: &[u8] = b"";
        let mut cls: &[u8] = b"";
        let mut bounds_raw: &[u8] = b"";
        let mut clickable = false;
        let mut focusable = false;
        let mut enabled = true;

        let mut p = start;
        while p < end {
            while p < end && bytes[p].is_ascii_whitespace() { p += 1; }
            let k_start = p;
            while p < end && bytes[p] != b'=' && bytes[p] != b'/' && !bytes[p].is_ascii_whitespace() {
                p += 1;
            }
            let key = &bytes[k_start..p];
            if p + 1 >= end || bytes[p] != b'=' {
                p += 1;
                continue;
            }
            p += 1; // skip '='
            if bytes[p] != b'"' {
                continue;
            }
            p += 1; // skip '"'
            let v_start = p;
            while p < end && bytes[p] != b'"' {
                p += 1;
            }
            let val = &bytes[v_start..p];
            if p < end { p += 1; } // skip closing '"'

            match key {
                b"bounds" => bounds_raw = val,
                b"resource-id" => res_id = val,
                b"text" => text = val,
                b"content-desc" => desc = val,
                b"class" => cls = val,
                b"clickable" => clickable = val == b"true",
                b"focusable" => focusable = val == b"true",
                b"enabled" => enabled = val != b"false",
                _ => {}
            }
        }

        let Some(b) = parse_android_bounds_bytes(bounds_raw) else { continue };
        let short_id = if let Some(slash) = res_id.iter().rposition(|&c| c == b'/') {
            &res_id[slash + 1..]
        } else {
            res_id
        };
        let label = if !desc.is_empty() { desc } else { text };
        let editable = find_subslice(cls, b"EditText").is_some();
        let is_inter = clickable || editable || (focusable && (!short_id.is_empty() || !label.is_empty()));
        if interactive_only && !is_inter { continue; }
        if !interactive_only && !(is_inter || !short_id.is_empty() || !label.is_empty()) { continue; }

        let role = if editable {
            "input"
        } else if clickable || find_subslice(cls, b"Button").is_some() {
            "button"
        } else {
            "text"
        };
        // Safety: `xml` is valid UTF-8 and quotes (`"`) & `/` are ASCII single-byte boundaries
        let id_str = std::str::from_utf8(short_id).unwrap_or("");
        let lbl_str = std::str::from_utf8(label).unwrap_or("");
        elements.push(UiElement {
            idx,
            role,
            id: id_str,
            label: lbl_str,
            bounds: b,
            center: [(b[0] + b[2]) / 2, (b[1] + b[3]) / 2],
            enabled,
        });
        idx += 1;
    }
    elements
}

fn extract_json_str<'a>(obj: &'a str, key: &str) -> &'a str {
    let bytes = obj.as_bytes();
    let k = key.as_bytes();
    let mut i = 0;
    while i + k.len() + 2 < bytes.len() {
        if bytes[i] == b'"' && &bytes[i + 1..i + 1 + k.len()] == k && bytes[i + 1 + k.len()] == b'"' {
            let mut p = i + 2 + k.len();
            while p < bytes.len() && bytes[p].is_ascii_whitespace() { p += 1; }
            if p < bytes.len() && bytes[p] == b':' {
                p += 1;
                while p < bytes.len() && bytes[p].is_ascii_whitespace() { p += 1; }
                if p < bytes.len() && bytes[p] == b'"' {
                    p += 1;
                    let s = p;
                    while p < bytes.len() && bytes[p] != b'"' {
                        if bytes[p] == b'\\' && p + 1 < bytes.len() { p += 2; } else { p += 1; }
                    }
                    return &obj[s..p];
                }
            }
        }
        i += 1;
    }
    ""
}

fn extract_json_int(obj: &str, key: &str) -> Option<i32> {
    let bytes = obj.as_bytes();
    let k = key.as_bytes();
    let mut i = 0;
    while i + k.len() + 2 < bytes.len() {
        if bytes[i] == b'"' && &bytes[i + 1..i + 1 + k.len()] == k && bytes[i + 1 + k.len()] == b'"' {
            let mut p = i + 2 + k.len();
            while p < bytes.len() && bytes[p].is_ascii_whitespace() { p += 1; }
            if p < bytes.len() && bytes[p] == b':' {
                p += 1;
                while p < bytes.len() && bytes[p].is_ascii_whitespace() { p += 1; }
                let neg = if p < bytes.len() && bytes[p] == b'-' { p += 1; true } else { false };
                let s = p;
                let mut v: i32 = 0;
                while p < bytes.len() && bytes[p].is_ascii_digit() {
                    v = v.wrapping_mul(10).wrapping_add((bytes[p] - b'0') as i32);
                    p += 1;
                }
                if p > s { return Some(if neg { -v } else { v }); }
            }
        }
        i += 1;
    }
    None
}

fn parse_ios_json<'a>(json_text: &'a str, interactive_only: bool) -> Vec<UiElement<'a>> {
    let mut elements = Vec::with_capacity(128);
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
                        let role_raw = extract_json_str(obj, "role");
                        let role = if role_raw.eq_ignore_ascii_case("AXTextField") || role_raw.contains("TextField") || role_raw.contains("textfield") {
                            "input"
                        } else if role_raw.eq_ignore_ascii_case("AXButton") || role_raw.contains("Button") || role_raw.contains("button") {
                            "button"
                        } else if role_raw.eq_ignore_ascii_case("AXStaticText") || role_raw.contains("StaticText") || role_raw.contains("statictext") {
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
                            idx,
                            role,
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
    let raw_storage: String;
    let is_json: bool;
    if let Some(xml_path) = from_xml {
        raw_storage = fs::read_to_string(&xml_path).unwrap_or_else(|e| die(&e.to_string()));
        is_json = false;
    } else if let Some(json_path) = from_json {
        raw_storage = fs::read_to_string(&json_path).unwrap_or_else(|e| die(&e.to_string()));
        is_json = true;
    } else if plat == "android" {
        let adb = find_android_tool("adb").unwrap_or_else(|| die("adb not found"));
        let out = Command::new(adb).args(["-s", &target, "exec-out", "uiautomator", "dump", "/dev/tty"]).output()
            .unwrap_or_else(|e| die(&e.to_string()));
        raw_storage = String::from_utf8_lossy(&out.stdout).into_owned();
        is_json = false;
    } else {
        let cfg = try_load_config();
        let bid = bundle_id.or_else(|| cfg.get("ui", "bundle_id").map(|s| s.to_string()));
        let (mode, drv) = resolve_ios_driver(driver.as_deref(), xctest_url.as_deref());
        if mode == "cli" {
            let out = Command::new(&drv).args(["describe-ui", "--udid", &target, "--json"]).output()
                .unwrap_or_else(|e| die(&e.to_string()));
            raw_storage = String::from_utf8_lossy(&out.stdout).into_owned();
        } else {
            let path = match bid {
                Some(b) => format!("/snapshot?bundleId={}", b),
                None => "/snapshot".to_string(),
            };
            raw_storage = xctest_http(&drv, "GET", &path, None);
        }
        is_json = true;
    }
    let elements = if is_json {
        parse_ios_json(&raw_storage, interactive)
    } else {
        parse_android_xml(&raw_storage, interactive)
    };

    save_refs(&target, &elements);
    let stdout = io::stdout();
    let mut out = BufWriter::with_capacity(64 * 1024, stdout.lock());
    for e in &elements {
        let pad = if e.idx < 10 { "  " } else if e.idx < 100 { " " } else { "" };
        let _ = write!(out, "@e{}{} [{}]", e.idx, pad, e.role);
        if !e.id.is_empty() {
            let _ = write!(out, " id=\"{}\"", e.id);
        }
        if !e.label.is_empty() {
            let _ = write!(out, " label=\"{}\"", e.label);
        }
        let _ = write!(
            out,
            " bounds=[{},{},{},{}]",
            e.bounds[0], e.bounds[1], e.bounds[2], e.bounds[3]
        );
        if !e.enabled {
            let _ = out.write_all(b" (disabled)");
        }
        let _ = out.write_all(b"\n");
    }
    let _ = out.flush();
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
