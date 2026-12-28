//! Acceptance criterion check, ported from validator/cmdcheck.py.
//!
//! The module answers one question: does this text contain an executable command?
//! It never checks whether the command exists or its flags are real.

use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;

const EXEC_NAMES: &str = "\
python python3 py pytest tox uv uvx pip poetry ruff mypy black isort flake8 pylint \
pwsh powershell cmd bash sh zsh fish ksh dash \
node npm npx pnpm yarn bun deno tsc vitest jest eslint prettier \
git gh hg svn \
cargo rustc rustup go dotnet java javac mvn gradle \
make cmake ctest ninja meson bazel \
docker podman kubectl helm terraform ansible \
rg grep egrep fgrep sed awk jq yq fd find xargs curl wget \
gcc clang cl msbuild dart flutter swift kotlinc \
robocopy scp rsync ssh \
ruby gem bundle rake perl php composer artisan lua Rscript julia \
ls cat head tail wc sort uniq diff cut tr tee stat du df tar zip unzip 7z \
restic rclone borg duplicati systemctl journalctl schtasks netsh ip ping traceroute \
psql mysql sqlite3 mongosh redis-cli";

const WRAPPERS: &[&str] = &[
    "env", "sudo", "time", "timeout", "nice", "ionice", "nohup", "stdbuf", "xargs", "doas",
];

static KNOWN_EXECS: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| EXEC_NAMES.split_whitespace().collect());

static RE_PS_VERB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:Get|Set|New|Test|Remove|Start|Stop|Invoke|Select|Measure|Import|Export|ConvertTo|ConvertFrom|Write|Read|Out|Compare)-[A-Za-z]",
    )
    .unwrap()
});

static RE_SCRIPT_LIKE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\./|\.\\|\$|~/|/)|[/\\]|\.(?:py|sh|ps1|bat|cmd|exe|js|mjs|ts)$").unwrap()
});

static RE_WRAPPER_ARG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[A-Za-z_][A-Za-z0-9_]*=|-|\d+[smhd]?$)").unwrap());

/// Strip version suffixes right to left: `python3.12.1` -> `python3.12` -> `python3` -> `python`.
fn known_exec(head: &str) -> bool {
    let set = &*KNOWN_EXECS;
    let mut name = head.to_string();
    for _ in 0..4 {
        if set.contains(name.as_str()) {
            return true;
        }
        let stripped = strip_version_tail(&name);
        if stripped == name {
            return false;
        }
        name = stripped;
    }
    set.contains(name.as_str())
}

fn strip_version_tail(name: &str) -> String {
    // VERSION_TAIL = r"\.\d[\d.]*$|(?<=[a-z])\d+(?:\.\d+)*$"
    let bytes = name.as_bytes();
    // First alternative: .digits[digits.]*$
    if let Some(dot) = name.rfind('.') {
        let tail = &name[dot + 1..];
        if !tail.is_empty() && tail.as_bytes()[0].is_ascii_digit()
            && tail.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        {
            return name[..dot].to_string();
        }
    }
    // Second alternative: digits(.digits)* after a lowercase ASCII letter.
    let mut start = bytes.len();
    while start > 0 && (bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b'.') {
        start -= 1;
    }
    if start < bytes.len() && start > 0 && bytes[start - 1].is_ascii_lowercase() {
        // must end with a digit
        if bytes[bytes.len() - 1].is_ascii_digit() {
            return name[..start].to_string();
        }
    }
    name.to_string()
}

fn strip_quotes(s: &str) -> &str {
    s.trim_matches(|c| c == '`' || c == '"' || c == '\'')
}

fn line_is_command(line: &str) -> bool {
    let mut parts: Vec<&str> = line.trim().split_whitespace().collect();
    let mut depth = 0usize;
    while !parts.is_empty() && depth < 3 {
        let head = strip_quotes(parts[0]);
        if head.is_empty() || head.chars().any(|c| c as u32 > 127) {
            return false;
        }
        if RE_SCRIPT_LIKE.is_match(head) || RE_PS_VERB.is_match(head) {
            return true;
        }
        if WRAPPERS.contains(&head) && parts.len() > 1 {
            let mut rest = &parts[1..];
            while !rest.is_empty() && RE_WRAPPER_ARG.is_match(rest[0]) {
                rest = &rest[1..];
            }
            parts = rest.to_vec();
            depth += 1;
            continue;
        }
        return known_exec(head) && (parts.len() > 1 || depth > 0);
    }
    false
}

/// Split a line on `&&`, `||`, `;`, `|` (same alternation order as cmdcheck.CHAIN).
fn split_chain(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&' && i + 1 < bytes.len() && bytes[i + 1] == b'&' {
            out.push(&line[start..i]);
            i += 2;
            start = i;
        } else if bytes[i] == b'|' && i + 1 < bytes.len() && bytes[i + 1] == b'|' {
            out.push(&line[start..i]);
            i += 2;
            start = i;
        } else if bytes[i] == b';' || bytes[i] == b'|' {
            out.push(&line[start..i]);
            i += 1;
            start = i;
        } else {
            i += 1;
        }
    }
    out.push(&line[start..]);
    out
}

fn starts_with_assign(seg: &str) -> Option<usize> {
    // ^(?:set\s+)?[A-Za-z_][A-Za-z0-9_]*=
    let mut s = seg;
    let mut offset = 0usize;
    if let Some(rest) = s.strip_prefix("set") {
        if rest.starts_with(|c: char| c.is_whitespace()) {
            let ws = rest.len() - rest.trim_start_matches(|c: char| c.is_whitespace()).len();
            offset += 3 + ws;
            s = &seg[offset..];
        }
    }
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let first = bytes[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return None;
    }
    let mut i = 1usize;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'=' {
        Some(offset + i + 1)
    } else {
        None
    }
}

/// ANY segment of ANY line qualifies.
pub fn is_command(text: &str) -> bool {
    for line in text.lines() {
        for raw_seg in split_chain(line) {
            let mut seg = raw_seg.trim();
            while let Some(eq_end) = starts_with_assign(seg) {
                let rest = &seg[eq_end..];
                seg = if let Some(space) = rest.find(' ') {
                    let tail = &rest[space + 1..];
                    match tail.split_whitespace().next() {
                        Some(_) => tail,
                        None => "",
                    }
                } else {
                    ""
                };
            }
            if !seg.is_empty() && line_is_command(seg) {
                return true;
            }
        }
    }
    false
}
