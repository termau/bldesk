//! Static security, PTY, mutation, internal-marker, `unsafe`, and bundled-help guards.
//!
//! Ports the checks from BLDesk's:
//! - `scripts/check-mutation-guards.mjs`
//! - `scripts/check-pty-guards.mjs`
//! - `scripts/check-security-guards.mjs`
//! - `scripts/check-help-guards.mjs`
//! - `scripts/check-ui-guards.mjs`

use std::fs;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use bldesk_core::help::{RAW_HELP_PAGES, help_pages, resolve_help_link};

fn workspace_rust_crates_dir() -> PathBuf {
    // CARGO_MANIFEST_DIR is .../rust/crates/bldesk-core
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .to_path_buf()
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().and_then(|n| n.to_str()) == Some("target") {
                continue;
            }
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

/// Strips `//` line comments and `/* ... */` block comments (preserving newlines)
/// so prose in comments does not trigger source guards.
fn strip_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    let mut in_str = false;
    let mut escape = false;
    while i < bytes.len() {
        if in_str {
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_str = false;
            }
            i += ch.len_utf8();
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < bytes.len() {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    break;
                }
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            continue;
        }
        let ch = src[i..].chars().next().unwrap();
        if ch == '"' {
            in_str = true;
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn rel_from_crates(crates_dir: &Path, path: &Path) -> String {
    path.strip_prefix(crates_dir)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

#[test]
fn guard_pty_only_in_pty_rs_and_uses_ssh_argv() {
    let crates_dir = workspace_rust_crates_dir();
    let mut files = Vec::new();
    collect_rs_files(&crates_dir, &mut files);
    assert!(!files.is_empty());

    let pty_owner = "bldesk-core/src/pty.rs";
    let mut saw_owner = false;
    let mut violations = Vec::new();

    for path in files {
        let rel = rel_from_crates(&crates_dir, &path);
        // Skip this guard test file itself.
        if rel == "bldesk-core/tests/guards.rs" {
            continue;
        }
        let raw = fs::read_to_string(&path).unwrap();
        let code = strip_comments(&raw);

        if rel == pty_owner {
            saw_owner = true;
            assert!(
                code.contains("ssh_argv("),
                "{pty_owner} must build arguments through ssh_argv()"
            );
            assert!(
                code.contains("find_on_path(\"ssh\")"),
                "{pty_owner} must resolve ssh via find_on_path(\"ssh\")"
            );
            assert!(
                code.contains("MAX_SESSIONS: usize = 32"),
                "{pty_owner} must retain 32-session cap"
            );
            assert!(
                code.contains("MAX_INPUT_BYTES: usize = 64 * 1024"),
                "{pty_owner} must retain 64 KiB write cap"
            );
            continue;
        }

        if code.contains("native_pty_system(") || code.contains("portable_pty::") {
            violations.push(format!(
                "{rel}: creates or references PTY outside {pty_owner}"
            ));
        }
        if code.contains("Command::new(\"ssh\")")
            || code.contains("CommandBuilder::new(\"ssh\")")
            || code.contains("Command::new(\"/bin/sh\")")
            || code.contains("Command::new(\"sh\")")
            || code.contains("Command::new(\"bash\")")
        {
            violations.push(format!(
                "{rel}: spawns ssh or shell directly outside {pty_owner}"
            ));
        }
    }

    assert!(saw_owner, "expected to inspect {pty_owner}");
    assert!(
        violations.is_empty(),
        "PTY guard violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn guard_no_raw_mutating_http_outside_api_module() {
    let crates_dir = workspace_rust_crates_dir();
    let mut files = Vec::new();
    collect_rs_files(&crates_dir, &mut files);

    let mut violations = Vec::new();
    for path in files {
        let rel = rel_from_crates(&crates_dir, &path);
        if rel.starts_with("bldesk-core/src/api/") || rel == "bldesk-core/tests/guards.rs" {
            continue;
        }
        let raw = fs::read_to_string(&path).unwrap();
        let code = strip_comments(&raw);
        for pat in [".post(", ".put(", ".delete(", ".patch("] {
            if code.contains(pat) && (code.contains("ureq") || code.contains("agent")) {
                violations.push(format!(
                    "{rel}: raw mutating HTTP call `{pat}` outside bldesk-core/src/api/"
                ));
            }
        }
    }

    assert!(
        violations.is_empty(),
        "Mutation HTTP guard violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn guard_no_internal_binarylane_markers_in_rust_crates() {
    // Exact base64 markers ported from scripts/check-security-guards.mjs so this
    // public file does not itself spell internal BinaryLane names.
    const ENCODED_MARKERS: &[&str] = &[
        "dnBzXC92cHM=",
        "XGJ2cHMgI1xkKw==",
        "cHJvZHVjdFwvd2Vic2l0ZQ==",
        "UGFuZWxTaXRl",
        "SG9zdERhZW1vbg==",
        "V2ViQXBpXC9TZXJ2aWNlcw==",
        "W0EtWmEtel0rQXBpU2VydmljZVwuY3M=",
        "aW1wbGVtZW50YXRpb24gc291cmNl",
        "c291cmNlIGNoZWNrb3V0",
        "U2l6ZUhlbHBlcg==",
        "Q29uZmlnU3RvcmVcLg==",
        "W0EtWmEtel1BcGlTZXJ2aWNl",
        "bnVtYmVyT2ZCYWNrdXBz",
        "OWZjNDllZA==",
        "cGFuZWwucyAob3duICk/c291cmNl",
        "V2ViQVBJ",
    ];

    let markers: Vec<String> = ENCODED_MARKERS
        .iter()
        .map(|b64| {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64)
                .expect("valid base64 marker");
            String::from_utf8(bytes)
                .expect("utf8 marker")
                .to_ascii_lowercase()
        })
        .collect();

    // Exact literal checks derived from decoded simple patterns + regex-free substring matching.
    let literal_checks: Vec<String> = markers
        .into_iter()
        .map(|m| m.replace("\\/", "/").replace("\\.", "."))
        .filter(|m| {
            !m.contains('[') && !m.contains("\\b") && !m.contains("\\d") && !m.contains("(own")
        })
        .collect();

    let crates_dir = workspace_rust_crates_dir();
    let mut files = Vec::new();
    collect_rs_files(&crates_dir, &mut files);

    let mut violations = Vec::new();
    for path in files {
        let rel = rel_from_crates(&crates_dir, &path);
        if rel == "bldesk-core/tests/guards.rs" {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap().to_ascii_lowercase();
        for needle in &literal_checks {
            if text.contains(needle) {
                violations.push(format!("{rel}: contains forbidden internal marker"));
                break;
            }
        }
        if text.contains("implementation source") || text.contains("source checkout") {
            violations.push(format!("{rel}: contains forbidden internal marker phrase"));
        }
        if text.contains("apiservice.cs") {
            violations.push(format!("{rel}: references forbidden internal file"));
        }
    }

    assert!(
        violations.is_empty(),
        "Internal marker violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn guard_no_unsafe_blocks_in_rust_crates() {
    let crates_dir = workspace_rust_crates_dir();
    let mut files = Vec::new();
    collect_rs_files(&crates_dir, &mut files);

    let mut violations = Vec::new();
    for path in files {
        let rel = rel_from_crates(&crates_dir, &path);
        if rel == "bldesk-core/tests/guards.rs" {
            continue;
        }
        let raw = fs::read_to_string(&path).unwrap();
        let code = strip_comments(&raw);
        // Flag `unsafe {`, `unsafe fn`, `unsafe impl`, `unsafe trait`, `unsafe extern`.
        for kw in [
            "unsafe {",
            "unsafe{",
            "unsafe fn ",
            "unsafe impl ",
            "unsafe trait ",
            "unsafe extern ",
        ] {
            if code.contains(kw) {
                violations.push(format!("{rel}: contains `{kw}`"));
            }
        }
    }

    assert!(
        violations.is_empty(),
        "Unsafe code guard violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn guard_all_34_bundled_help_pages_have_valid_front_matter_and_links() {
    assert_eq!(
        RAW_HELP_PAGES.len(),
        34,
        "expected all 34 docs/help/*.md pages"
    );
    let pages = help_pages();
    assert_eq!(pages.len(), 34);

    let mut violations = Vec::new();
    for page in pages {
        if page.title.trim().is_empty() {
            violations.push(format!("{}: empty title", page.slug));
        }
        if page.summary.trim().is_empty() {
            violations.push(format!("{}: empty summary", page.slug));
        }
        if page.keywords.is_empty() {
            violations.push(format!("{}: empty keywords", page.slug));
        }
        if !page.headings.iter().any(|h| h.level == 1) {
            violations.push(format!("{}: missing `# ` page heading", page.slug));
        }

        // Check every `](help:...)` link resolves to an existing page (and heading if anchored).
        let mut rest = page.body.as_str();
        while let Some(idx) = rest.find("](help:") {
            let after = &rest[idx + 2..];
            let Some(end) = after.find(')') else {
                break;
            };
            let href = &after[..end];
            if resolve_help_link(href).is_none() {
                violations.push(format!("{}: broken internal link `{href}`", page.slug));
            }
            rest = &after[end + 1..];
        }
    }

    assert!(
        violations.is_empty(),
        "Help page guard violations:\n{}",
        violations.join("\n")
    );
}
