//! Native cXTML/1.0 validator: scanner, literal regions, and profile checks.
//!
//! Port of deadczarvc/cxtml validator/validate.py + validator/cmdcheck.py at commit
//! 38570d199364738d3316bff6dbcf5a28bb534519. The Python engine remains the reference
//! for differential conformance; this module carries the same rules in compiled code.

use crate::cmdcheck;
use crate::vocab;
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

pub const OPEN: &str = "[open]";
pub const SEP: &str = "[sep]";
pub const CLOSE: &str = "[close]";
pub const EOM: &str = "[end_of_msg]";

static RE_PRINTABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[^\p{C}\p{Z}\p{Default_Ignorable_Code_Point}]").unwrap()
});
static RE_BIDI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Bidi_Control}").unwrap());
static RE_IGNORABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\p{Default_Ignorable_Code_Point}").unwrap());
static RE_PUNCT_CHAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{P}\p{S}\s]$").unwrap());
pub(crate) static RE_PUNCT_RUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{P}\p{S}\s]+").unwrap());
static RE_MARKER_IN_VALUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[open\]|\[close\]|\[end_of_msg\]").unwrap());
static RE_ATTR_LOOSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\w.-]+\s*=").unwrap());
pub(crate) static RE_SCOPE_PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[A-Za-z]:[\\/][^\s,;«»]+|[\w.\-]+[\\/][\w.\-\\/]*").unwrap()
});
static RE_DESTRUCTIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\brm\s+-[rf]|\bshutil\.rmtree|\bRemove-Item\b[^\n]*-Recurse|\bdel\s+/[sq]|\bgit\s+reset\s+--hard|\bgit\s+clean\s+-[fdx]|\bgit\s+push\s+--force|\bDROP\s+(?:TABLE|DATABASE)\b|\bformat\s+[A-Za-z]:|\bTRUNCATE\b",
    )
    .unwrap()
});
static RE_CAPABILITY_PAIR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z][A-Za-z0-9-]*):(true|false)$").unwrap());
static RE_BUDGET_ENTRY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z][A-Za-z0-9-]*)\s*:\s*(\d+(?:\s+[A-Za-z]+)?)$").unwrap());
static RE_MSG_ACTOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:claude|codex|hermes):[A-Za-z0-9._-]+(?::[A-Za-z0-9._-]+)?$").unwrap()
});
static RE_MSG_TO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(?:claude|codex|hermes):[A-Za-z0-9._-]+(?::(?:[A-Za-z0-9._-]+|\*))?|lane:[A-Za-z0-9._-]+)$")
        .unwrap()
});
static RE_MSG_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._-]{1,64}$").unwrap());

const STUB_WORDS: &[&str] = &[
    "TODO",
    "TBD",
    "FIXME",
    "XXX",
    "NA",
    "N/A",
    "WIP",
    "ЗАГЛУШКА",
    "ПОЗЖЕ",
    "УТОЧНИТЬ",
    "СМ. ВЫШЕ",
    "СМ ВЫШЕ",
];

pub fn meaningful(s: &str) -> String {
    RE_IGNORABLE.replace_all(s, "").trim().to_string()
}

pub fn has_printable(s: &str) -> bool {
    RE_PRINTABLE.is_match(s)
}

pub fn has_bidi(s: &str) -> bool {
    RE_BIDI.is_match(s)
}

fn slice_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn pos(text: &str, idx: usize) -> String {
    let before = &text[..idx];
    let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
    let start = before.rfind('\n').map(|p| p + 1).unwrap_or(0);
    let col = before[start..].chars().count() + 1;
    format!("строка {}, столбец {}", line, col)
}

pub(crate) fn stub_shape(body: &str) -> bool {
    let text = meaningful(body);
    if text.is_empty() {
        return false;
    }
    let mut start = 0usize;
    let mut end = text.len();
    for (i, ch) in text.char_indices() {
        if !RE_PUNCT_CHAR.is_match(&ch.to_string()) {
            start = i;
            break;
        }
    }
    if start == 0 && text.chars().all(|c| RE_PUNCT_CHAR.is_match(&c.to_string())) {
        return true;
    }
    for (i, ch) in text.char_indices().rev() {
        if !RE_PUNCT_CHAR.is_match(&ch.to_string()) {
            end = i + ch.len_utf8();
            break;
        }
    }
    let core = text[start..end].to_uppercase();
    core.is_empty() || STUB_WORDS.contains(&core.as_str())
}

fn has_extension_shape(rp: &str) -> bool {
    if let Some(dot) = rp.rfind('.') {
        let tail = &rp[dot + 1..];
        !tail.is_empty()
            && tail.len() <= 8
            && tail.bytes().all(|b| b.is_ascii_alphanumeric())
    } else {
        false
    }
}

#[derive(Default, Debug)]
struct WinPath {
    drive: String,
    root: bool,
    parts: Vec<String>,
}

fn win_parts(rp: &str) -> WinPath {
    let bytes = rp.as_bytes();
    let mut drive = String::new();
    let mut rest = rp.to_string();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        drive = rp[..2].to_string();
        rest = rp[2..].to_string();
    } else if let Some(after) = rp.strip_prefix('\\').and_then(|s| s.strip_prefix('\\')) {
        // UNC: \\server\share\...
        let mut comps: Vec<&str> = after.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
        if comps.len() >= 2 {
            let server = comps.remove(0);
            let share = comps.remove(0);
            drive = format!("\\\\{}\\{}", server, share);
            rest = format!("\\{}", comps.join("\\"));
        } else {
            drive = format!("\\\\{}", after);
            rest = String::new();
        }
    }
    let mut root = false;
    let trimmed = rest.trim_start_matches(['\\', '/']);
    if trimmed.len() != rest.len() {
        root = true;
    }
    let parts: Vec<String> = trimmed
        .split(['\\', '/'])
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();
    WinPath { drive, root, parts }
}

fn real_components(path: &str) -> Vec<String> {
    // Canonicalize the existing prefix when possible; always normalize lexically.
    let raw = if let Ok(p) = std::fs::canonicalize(path) {
        p.to_string_lossy().to_string()
    } else {
        let mut p = path.replace('/', "\\");
        if !(p.len() >= 2 && p.as_bytes()[1] == b':') && !p.starts_with("\\\\") {
            if let Ok(cwd) = std::env::current_dir() {
                p = format!("{}\\{}", cwd.display(), p);
            }
        }
        p
    };
    let joined = if let Some(rest) = raw.strip_prefix("\\\\?\\UNC\\") {
        format!("\\\\{}", rest)
    } else if let Some(rest) = raw.strip_prefix("\\\\?\\") {
        rest.to_string()
    } else {
        raw
    };
    let bytes = joined.as_bytes();
    let (prefix, rest) = if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        (joined[..2].to_ascii_uppercase(), &joined[2..])
    } else {
        (String::new(), joined.as_str())
    };
    let mut out: Vec<String> = Vec::new();
    if !prefix.is_empty() {
        out.push(prefix);
    }
    for part in rest.split(['\\', '/']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            if out.len() > 1 || (out.len() == 1 && !(out[0].len() == 2 && out[0].ends_with(':'))) {
                // never pop the drive
                if out.len() > 1 {
                    out.pop();
                }
            }
            continue;
        }
        out.push(part.to_string());
    }
    out
}

fn home_components() -> Option<Vec<String>> {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()?;
    if home.is_empty() {
        return None;
    }
    Some(real_components(&home))
}

/// None = acceptable path; Some(reason) = complaint.
pub(crate) fn path_complaint(raw: &str) -> Option<String> {
    let rp = raw.trim_matches(|c| matches!(c, '`' | '"' | '\'' | ' '));
    if !has_printable(rp) {
        return Some("в пути нет ни одного печатаемого символа".into());
    }
    if rp.chars().any(|c| (c as u32) < 32) {
        return Some("управляющие символы внутри пути".into());
    }
    let tokens: Vec<&str> = rp.split_whitespace().collect();
    if tokens.len() > 1 {
        return Some(
            "это не путь, а фраза из нескольких слов — делегат выберет место сам, и отчёт окажется там, где его никто не ищет"
                .into(),
        );
    }
    if !(rp.contains('/') || rp.contains('\\') || has_extension_shape(rp)) {
        return Some(
            "ни разделителя каталогов, ни расширения файла — на путь не похоже; каталог вместо файла тоже не годится, отчёт пишется в файл"
                .into(),
        );
    }
    if rp.contains('%')
        || rp.contains("$env:")
        || rp.contains("${")
        || rp[1..].contains('~')
    {
        return Some(
            "неразвёрнутая переменная окружения — во что она развернётся, решает оболочка делегата, и проверяющий этого не видит"
                .into(),
        );
    }
    let wp = win_parts(rp);
    if wp.parts.iter().any(|p| p == ".." || p == ".") {
        return Some(
            "компонент «..» или «.» — куда он ведёт, зависит от каталога запуска делегата".into(),
        );
    }
    // colon outside the drive letter = NTFS alternate stream
    let after_drive = if rp.len() >= 2 && rp.as_bytes()[1] == b':' {
        &rp[2..]
    } else {
        rp
    };
    if rp.len() >= 2 && rp.as_bytes()[0].is_ascii_alphabetic() && rp.as_bytes()[1] == b':' {
        if let Some(colon) = after_drive.find(':') {
            if colon + 1 < after_drive.len() {
                return Some("двоеточие вне буквы диска — это альтернативный поток NTFS, а не файл".into());
            }
        }
    } else if let Some(first_sep) = rp.find(['\\', '/']) {
        let head = &rp[..first_sep];
        if let Some(colon) = head.find(':') {
            if colon >= 2 {
                return Some("двоеточие вне буквы диска — это альтернативный поток NTFS, а не файл".into());
            }
        }
    } else if let Some(colon) = rp.find(':') {
        if colon >= 2 && colon + 1 < rp.len() {
            return Some("двоеточие вне буквы диска — это альтернативный поток NTFS, а не файл".into());
        }
    }
    if wp.drive.is_empty() && !wp.root {
        return None;
    }
    let absolute = wp.drive.len() == 2
        && wp.drive.ends_with(':')
        && wp.drive.as_bytes()[0].is_ascii_alphabetic()
        && wp.root;
    if !absolute {
        return Some(format!(
            "не полностью квалифицированный путь (диск {:?}, корень {}) — форма уводит туда, где делегату писать нечего",
            wp.drive, wp.root
        ));
    }
    if let Some(home) = home_components() {
        let real = real_components(rp);
        let inside = real.len() >= home.len()
            && home
                .iter()
                .zip(real.iter())
                .all(|(a, b)| a.eq_ignore_ascii_case(b));
        if !inside {
            return Some(format!(
                "ведёт за пределы домашнего контура — на деле в {}",
                real.join("\\")
            ));
        }
    }
    None
}

// ---------------------------------------------------------------- scanner

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Marker {
    Open,
    Sep,
    Close,
    Eom,
}

pub(crate) fn find_next_marker_plain(text: &str, from: usize) -> Option<(usize, Marker)> {
    if from >= text.len() {
        return None;
    }
    let mut best: Option<(usize, Marker)> = None;
    for (pat, kind) in [
        (OPEN, Marker::Open),
        (SEP, Marker::Sep),
        (CLOSE, Marker::Close),
        (EOM, Marker::Eom),
    ] {
        if let Some(off) = text[from..].find(pat) {
            let p = from + off;
            if best.map_or(true, |(bp, _)| p < bp) {
                best = Some((p, kind));
            }
        }
    }
    best
}

#[derive(Debug, Clone)]
pub(crate) struct LiteralOpen {
    pub start: usize,
    pub end: usize,
    pub fence: bool,
    pub ch: char,
    pub len: usize,
}

pub(crate) fn find_next_literal(text: &str, from: usize) -> Option<LiteralOpen> {
    let bytes = text.as_bytes();
    let mut p = from;
    while p < bytes.len() {
        let b = bytes[p];
        if b == b'`' || b == b'~' {
            let mut s = p;
            let mut spaces = 0usize;
            while s > from && spaces < 3 && bytes[s - 1] == b' ' {
                s -= 1;
                spaces += 1;
            }
            let at_line_start = s == 0 || bytes[s - 1] == b'\n';
            if at_line_start {
                let mut r = p;
                while r < bytes.len() && bytes[r] == b {
                    r += 1;
                }
                let run = r - p;
                let line_end = text[r..].find('\n').map(|o| r + o).unwrap_or(bytes.len());
                let fence_ok = if b == b'~' {
                    run >= 3
                } else {
                    run >= 3 && !text[r..line_end].contains('`')
                };
                if fence_ok {
                    return Some(LiteralOpen {
                        start: s,
                        end: r,
                        fence: true,
                        ch: b as char,
                        len: run,
                    });
                }
            }
            if b == b'`' {
                let mut r = p;
                while r < bytes.len() && bytes[r] == b'`' {
                    r += 1;
                }
                return Some(LiteralOpen {
                    start: p,
                    end: r,
                    fence: false,
                    ch: '`',
                    len: r - p,
                });
            }
        }
        p += 1;
    }
    None
}

fn find_blank_line(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut pos = from;
    while pos < bytes.len() {
        let nl = text[pos..].find('\n')? + pos;
        let mut j = nl + 1;
        while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
            j += 1;
        }
        if j < bytes.len() && bytes[j] == b'\n' {
            return Some(nl);
        }
        pos = nl + 1;
    }
    None
}

pub(crate) fn literal_end(text: &str, open: &LiteralOpen) -> Option<usize> {
    if open.fence {
        let bytes = text.as_bytes();
        let nl = text[open.end..].find('\n')? + open.end;
        let mut line_start = nl + 1;
        while line_start < bytes.len() {
            let line_end = text[line_start..]
                .find('\n')
                .map(|o| line_start + o)
                .unwrap_or(bytes.len());
            let line = &text[line_start..line_end];
            let lb = line.as_bytes();
            let mut sp = 0usize;
            while sp < lb.len() && sp < 3 && lb[sp] == b' ' {
                sp += 1;
            }
            if sp < lb.len() && lb[sp] == open.ch as u8 {
                let mut r = sp;
                while r < lb.len() && lb[r] == open.ch as u8 {
                    r += 1;
                }
                if r - sp >= open.len && line[r..].bytes().all(|b| b == b' ' || b == b'\t') {
                    return Some(line_end);
                }
            }
            if line_end >= bytes.len() {
                break;
            }
            line_start = line_end + 1;
        }
        None
    } else {
        let bytes = text.as_bytes();
        let limit = find_blank_line(text, open.end).unwrap_or(bytes.len());
        let mut i = open.end;
        while i < limit {
            if bytes[i] == b'`' {
                let mut r = i;
                while r < limit && bytes[r] == b'`' {
                    r += 1;
                }
                if r - i == open.len {
                    return Some(r);
                }
                i = r;
            } else {
                i += 1;
            }
        }
        None
    }
}

fn next_marker(
    text: &str,
    i: usize,
    literal_hits: &mut Vec<usize>,
) -> Option<(usize, Marker)> {
    let mut from = i;
    loop {
        let m = find_next_marker_plain(text, from)?;
        match find_next_literal(text, from) {
            Some(lo) if lo.start < m.0 => match literal_end(text, &lo) {
                None => {
                    from = lo.end;
                    continue;
                }
                Some(end) => {
                    if find_next_marker_plain(&text[lo.start..end], 0).is_some() {
                        literal_hits.push(lo.start);
                    }
                    from = end;
                }
            },
            _ => return Some(m),
        }
    }
}

fn parse_name(s: &str) -> Option<(String, usize)> {
    let b = s.as_bytes();
    if b.is_empty() || !b[0].is_ascii_alphabetic() {
        return None;
    }
    let mut i = 1usize;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'.' | b'_' | b'-')) {
        i += 1;
    }
    Some((s[..i].to_string(), i))
}

pub(crate) fn parse_open_payload(payload: &str) -> Option<(String, Vec<(String, String)>)> {
    let (tag, mut i) = parse_name(payload)?;
    let bytes = payload.as_bytes();
    let mut attrs = Vec::new();
    loop {
        let ws_start = i;
        while i < bytes.len() {
            let ch = payload[i..].chars().next().unwrap();
            if ch.is_whitespace() {
                i += ch.len_utf8();
            } else {
                break;
            }
        }
        if i >= bytes.len() {
            break;
        }
        if i == ws_start {
            return None;
        }
        let (key, ni) = parse_name(&payload[i..])?;
        let mut j = i + ni;
        if j >= bytes.len() || bytes[j] != b'=' {
            return None;
        }
        j += 1;
        if j >= bytes.len() || bytes[j] != b'"' {
            return None;
        }
        j += 1;
        let val_start = j;
        let mut k = j;
        while k < bytes.len() && bytes[k] != b'"' {
            k += 1;
        }
        if k >= bytes.len() {
            return None;
        }
        attrs.push((key, payload[val_start..k].to_string()));
        i = k + 1;
    }
    Some((tag, attrs))
}

fn parse_close_payload(payload: &str) -> Option<String> {
    let (tag, mut i) = parse_name(payload)?;
    let bytes = payload.as_bytes();
    while i < bytes.len() {
        let ch = payload[i..].chars().next().unwrap();
        if ch.is_whitespace() {
            i += ch.len_utf8();
        } else {
            return None;
        }
    }
    Some(tag)
}

fn open_hint(payload: &str) -> String {
    let first_eq = payload.find('=').unwrap_or(payload.len());
    let head = &payload[..first_eq];
    if let Some(c) = head.chars().find(|c| !c.is_ascii()) {
        return format!(
            " — символ «{}» (U+{:04X}) вне латиницы; имена только ASCII, иначе неразличимые глазом теги",
            c, c as u32
        );
    }
    if RE_ATTR_LOOSE.is_match(payload) && !payload.contains('"') {
        return " — значение атрибута не в двойных кавычках".into();
    }
    if payload.matches('"').count() % 2 == 1 {
        return " — непарная кавычка".into();
    }
    String::new()
}

#[derive(Clone, Debug)]
pub struct Elem {
    pub tag: String,
    pub depth: usize,
    pub attrs: BTreeMap<String, String>,
}

#[derive(Default, Debug)]
pub struct ScanReport {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub vocab_warnings: Vec<String>,
    pub elements: usize,
    pub root: Option<String>,
    pub content: BTreeMap<String, String>,
    pub dupes: Vec<String>,
    pub attrs: BTreeMap<String, String>,
    pub elems: Vec<Elem>,
}

pub fn scan(
    text: &str,
    vocab_set: &HashSet<String>,
    eom_allowed: bool,
    strict_gaps: bool,
    max_depth: usize,
) -> ScanReport {
    let mut r = ScanReport::default();
    let mut stack: Vec<(String, usize, usize)> = Vec::new();
    let mut eom_at: Option<usize> = None;
    let mut closed_root = false;
    let mut root_end = 0usize;
    let mut literal_hits: Vec<usize> = Vec::new();
    let mut i = 0usize;

    loop {
        let m = match next_marker(text, i, &mut literal_hits) {
            Some(m) => m,
            None => break,
        };
        let (start, kind) = m;
        if stack.is_empty() && closed_root && kind != Marker::Eom {
            r.errors.push(format!(
                "{}: разметка после закрытия корневого элемента — в документе не может быть двух корней",
                pos(text, start)
            ));
            return r;
        }
        let gap = &text[i..start];
        if has_printable(gap) {
            if stack.len() == 1 && strict_gaps {
                r.errors.push(format!(
                    "{}: текст «{}» стоит между разделами, а не внутри раздела — он выглядит как поручение и ни одной проверкой не покрыт",
                    pos(text, i),
                    slice_chars(&meaningful(gap), 40)
                ));
                return r;
            }
            if stack.is_empty() && !closed_root {
                r.warnings.push(format!(
                    "{}: текст до корневого элемента «{}» в карточку не входит",
                    pos(text, i),
                    slice_chars(&meaningful(gap), 40)
                ));
            }
        }

        if kind == Marker::Eom {
            if !eom_allowed {
                r.errors.push(format!(
                    "{}: {} — маркер остановки генерации слоя токенов; в карточке профиля его быть не должно",
                    pos(text, start),
                    EOM
                ));
                return r;
            }
            if eom_at.is_some() {
                r.errors.push(format!(
                    "{}: второй {} — маркер остановки один",
                    pos(text, start),
                    EOM
                ));
                return r;
            }
            if let Some(top) = stack.last() {
                r.errors.push(format!(
                    "{}: {} внутри незакрытого элемента «{}»",
                    pos(text, start),
                    EOM,
                    top.0
                ));
                return r;
            }
            eom_at = Some(start);
            i = start + EOM.len();
            continue;
        }
        if eom_at.is_some() {
            r.errors.push(format!(
                "{}: {} стоит после {} — маркер остановки обязан быть последним",
                pos(text, start),
                match kind {
                    Marker::Open => OPEN,
                    Marker::Sep => SEP,
                    Marker::Close => CLOSE,
                    Marker::Eom => EOM,
                },
                EOM
            ));
            return r;
        }
        if kind == Marker::Sep {
            r.errors.push(format!(
                "{}: {} без предшествующего {} или {}",
                pos(text, start),
                SEP,
                OPEN,
                CLOSE
            ));
            return r;
        }
        let marker_len = if kind == Marker::Open { OPEN.len() } else { CLOSE.len() };
        let payload_start = start + marker_len;
        let sep = match text[payload_start..].find(SEP) {
            Some(off) => payload_start + off,
            None => {
                r.errors.push(format!(
                    "{}: {} не закрыт {} до конца документа",
                    pos(text, start),
                    if kind == Marker::Open { OPEN } else { CLOSE },
                    SEP
                ));
                return r;
            }
        };
        let payload = text[payload_start..sep].trim();

        if kind == Marker::Open {
            let (tag, attrs_vec) = match parse_open_payload(payload) {
                Some(v) => v,
                None => {
                    r.errors.push(format!(
                        "{}: не разбирается заголовок элемента «{}»{}",
                        pos(text, start),
                        slice_chars(payload, 60),
                        open_hint(payload)
                    ));
                    return r;
                }
            };
            let mut seen: HashSet<String> = HashSet::new();
            for (key, val) in &attrs_vec {
                if !seen.insert(key.clone()) {
                    r.errors.push(format!(
                        "{}: атрибут «{}» повторяется в элементе «{}»",
                        pos(text, start),
                        key,
                        tag
                    ));
                    return r;
                }
                if let Some(vm) = RE_MARKER_IN_VALUE.find(val) {
                    r.errors.push(format!(
                        "{}: маркер {} внутри значения атрибута «{}» элемента «{}» — разметка в данных",
                        pos(text, start),
                        vm.as_str(),
                        key,
                        tag
                    ));
                    return r;
                }
                if has_bidi(val) {
                    r.errors.push(format!(
                        "{}: управляющие символы двунаправленного письма в значении атрибута «{}» — видимое расходится с записанным",
                        pos(text, start),
                        key
                    ));
                    return r;
                }
                if !val.is_empty() && !has_printable(val) {
                    r.errors.push(format!(
                        "{}: значение атрибута «{}» не содержит ни одного печатаемого символа",
                        pos(text, start),
                        key
                    ));
                    return r;
                }
            }
            if !stack.is_empty() && Some(&tag) == r.root.as_ref() {
                r.errors.push(format!(
                    "{}: элемент «{}» вложен сам в себя — вторая задача внутри карточки, а не раздел первой",
                    pos(text, start),
                    tag
                ));
                return r;
            }
            if stack.is_empty() && closed_root {
                r.errors.push(format!(
                    "{}: второй корневой элемент «{}»",
                    pos(text, start),
                    tag
                ));
                return r;
            }
            if !vocab_set.contains(&tag) {
                r.vocab_warnings.push(format!(
                    "{}: тег «{}» вне словаря профиля",
                    pos(text, start),
                    tag
                ));
            }
            if stack.len() > 1 && vocab::is_mandatory(&tag) {
                r.warnings.push(format!(
                    "{}: «{}» — имя обязательного раздела — вложено внутрь «{}» и разделом НЕ считается; если это поручение, оно не проверено ничем, если цитата — так и должно быть",
                    pos(text, start),
                    tag,
                    stack.last().unwrap().0
                ));
            }
            if stack.is_empty() && r.root.is_none() {
                r.root = Some(tag.clone());
                r.attrs = attrs_vec.iter().cloned().collect();
            }
            if stack.len() >= max_depth {
                r.errors.push(format!(
                    "{}: вложенность глубже {} уровней — «{}» на уровне {}; карточка предназначена для плоских разделов",
                    pos(text, start),
                    max_depth,
                    tag,
                    stack.len() + 1
                ));
                return r;
            }
            stack.push((tag.clone(), start, sep + SEP.len()));
            r.elements += 1;
            r.elems.push(Elem {
                tag,
                depth: stack.len(),
                attrs: attrs_vec.into_iter().collect(),
            });
        } else {
            let tag = match parse_close_payload(payload) {
                Some(t) => t,
                None => {
                    r.errors.push(format!(
                        "{}: у закрывающего элемента должно быть только имя тега, найдено «{}»",
                        pos(text, start),
                        slice_chars(payload, 60)
                    ));
                    return r;
                }
            };
            let (top, opened_at, content_at) = match stack.pop() {
                Some(v) => v,
                None => {
                    r.errors.push(format!(
                        "{}: {}{} без открытого элемента",
                        pos(text, start),
                        CLOSE,
                        tag
                    ));
                    return r;
                }
            };
            if stack.len() <= 1 {
                let body = text[content_at..start].trim().to_string();
                if r.content.contains_key(&top) {
                    r.dupes.push(top.clone());
                } else {
                    r.content.insert(top.clone(), body);
                }
            }
            if top != tag {
                r.errors.push(format!(
                    "{}: закрывается «{}», а последним открыт «{}» ({}) — вложенность нарушена",
                    pos(text, start),
                    tag,
                    top,
                    pos(text, opened_at)
                ));
                return r;
            }
            if stack.is_empty() {
                closed_root = true;
                root_end = sep + SEP.len();
            }
        }
        i = sep + SEP.len();
    }

    if let Some((tag, opened_at, _)) = stack.last() {
        r.errors.push(format!(
            "{}: элемент «{}» открыт и не закрыт",
            pos(text, *opened_at),
            tag
        ));
    }
    for p in &literal_hits {
        r.warnings.push(format!(
            "{}: зарезервированный маркер внутри литеральной области (code span / fenced block) — это текст, не разметка (cXTML/1.0)",
            pos(text, *p)
        ));
    }
    if closed_root && r.errors.is_empty() {
        let tail = &text[root_end..];
        let tail_clean = tail.replace(EOM, "");
        let tail_meaningful = meaningful(&tail_clean);
        if !tail_meaningful.is_empty() {
            r.errors.push(format!(
                "после закрытия корневого элемента идёт текст: «{}» — он не часть карточки и до делегата доедет, никем не проверенный",
                slice_chars(&tail_meaningful, 50)
            ));
        }
    }
    let mut core_dupes: Vec<String> = r
        .dupes
        .iter()
        .filter(|t| vocab::is_mandatory(t))
        .cloned()
        .collect();
    core_dupes.sort();
    core_dupes.dedup();
    let mut other_dupes: Vec<String> = r
        .dupes
        .iter()
        .filter(|t| !vocab::is_mandatory(t))
        .cloned()
        .collect();
    other_dupes.sort();
    other_dupes.dedup();
    if !core_dupes.is_empty() {
        r.errors.push(format!(
            "обязательный раздел повторяется: {} — какая из копий поручение, а какая нет, не определено",
            core_dupes.join(", ")
        ));
    }
    if !other_dupes.is_empty() {
        r.warnings.push(format!(
            "раздел встречается дважды: {} — для необязательного это допустимо, но проверь, что вторая копия не противоречит первой",
            other_dupes.join(", ")
        ));
    }
    if r.elements == 0 {
        r.errors.push(
            "в документе нет ни одного элемента XTML — это не «всё чисто», а «нечего было смотреть»: разметка забыта либо файл не тот".into(),
        );
    }
    r
}

// ---------------------------------------------------------------- routing

fn routing_enums_contain(key: &str, val: &str) -> bool {
    match key {
        "phase" => vocab::PHASES.contains(&val),
        "risk" => vocab::RISKS.contains(&val),
        "scope" => vocab::SCOPES.contains(&val),
        "contract" => vocab::CONTRACTS.contains(&val),
        "failure" => vocab::FAILURES.contains(&val),
        _ => false,
    }
}

fn routing_allowed(key: &str) -> &'static [&'static str] {
    match key {
        "phase" => vocab::PHASES,
        "risk" => vocab::RISKS,
        "scope" => vocab::SCOPES,
        "contract" => vocab::CONTRACTS,
        "failure" => vocab::FAILURES,
        _ => &[],
    }
}

/// Reproduce Python json.JSONDecodeError phrasing for the common syntax classes.
/// Unknown serde_json classes keep the serde wording (the reason substring contract
/// "не является строгим JSON" is preserved in every case).
fn json_error_like_python(raw: &str, err: &serde_json::Error) -> String {
    let text = err.to_string();
    let msg = match text.rfind(" at line ") {
        Some(idx) => &text[..idx],
        None => return text,
    };
    let mapped = if msg.starts_with("key must be a string") {
        "Expecting property name enclosed in double quotes"
    } else if msg.starts_with("expected value") {
        "Expecting value"
    } else if msg.starts_with("trailing characters") {
        "Extra data"
    } else if msg.starts_with("EOF while parsing") {
        "Expecting value"
    } else {
        msg
    };
    let line = err.line();
    let col = err.column();
    let mut char_idx = 0usize;
    for (n, line_str) in raw.split('\n').enumerate() {
        if n + 1 == line {
            char_idx += col.saturating_sub(1);
            break;
        }
        char_idx += line_str.chars().count() + 1;
    }
    format!(
        "{}: line {} column {} (char {})",
        mapped, line, col, char_idx
    )
}

pub(crate) fn routing_complaint(content: &BTreeMap<String, String>) -> Option<String> {
    let raw = match content.get("routing") {
        Some(v) => v,
        None => {
            return Some(
                "нет обязательного раздела «routing» — канон v2 (card-format/v1): 13-полевой строгий JSON-пакет маршрутизации"
                    .into(),
            )
        }
    };
    let pkt: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(e) => {
            return Some(format!(
                "раздел «routing» не является строгим JSON: {}",
                json_error_like_python(raw, &e)
            ))
        }
    };
    let obj = match pkt.as_object() {
        Some(o) => o,
        None => return Some("раздел «routing» должен быть JSON-объектом".into()),
    };
    let mut missing: Vec<&str> = vocab::ROUTING_FIELDS
        .iter()
        .copied()
        .filter(|f| !obj.contains_key(*f))
        .collect();
    missing.sort();
    if !missing.is_empty() {
        return Some(format!("routing: нет полей — {}", missing.join(", ")));
    }
    let mut extra: Vec<String> = obj
        .keys()
        .filter(|k| {
            !vocab::ROUTING_FIELDS.contains(&k.as_str())
                && !vocab::ROUTING_OPTIONAL.contains(&k.as_str())
        })
        .cloned()
        .collect();
    extra.sort();
    if !extra.is_empty() {
        return Some(format!("routing: неизвестные поля — {}", extra.join(", ")));
    }
    for key in ["phase", "risk", "scope", "contract", "failure"] {
        let val = obj.get(key).unwrap_or(&Value::Null);
        let ok = val.as_str().map_or(false, |s| routing_enums_contain(key, s));
        if !ok {
            let shown = match val {
                Value::String(s) => format!("'{}'", s),
                Value::Null => "None".into(),
                other => other.to_string(),
            };
            let mut allowed: Vec<&str> = routing_allowed(key).to_vec();
            allowed.sort();
            let listed: Vec<String> = allowed.iter().map(|s| format!("'{}'", s)).collect();
            return Some(format!(
                "routing.{}={} не входит в [{}]",
                key,
                shown,
                listed.join(", ")
            ));
        }
    }
    if !matches!(obj.get("role"), Some(Value::String(s)) if !s.trim().is_empty()) {
        return Some("routing.role должен быть непустой строкой".into());
    }
    if !matches!(obj.get("acceptance"), Some(Value::String(s)) if !s.trim().is_empty()) {
        return Some("routing.acceptance должен быть непустой строкой".into());
    }
    let ev_ok = matches!(obj.get("evidence"), Some(Value::Array(a)) if !a.is_empty() && a.iter().all(|x| matches!(x, Value::String(s) if !s.trim().is_empty())));
    if !ev_ok {
        return Some("routing.evidence должен быть непустым списком строк".into());
    }
    for key in ["localized", "mechanical"] {
        if !matches!(obj.get(key), Some(Value::Bool(_))) {
            return Some(format!("routing.{} должен быть bool", key));
        }
    }
    let esc_ok = matches!(obj.get("escalations"), Some(Value::Number(n)) if n.is_i64() || n.is_u64());
    if !esc_ok {
        return Some("routing.escalations должен быть int".into());
    }
    for key in ["previous_tier", "specialist"] {
        match obj.get(key) {
            None | Some(Value::Null) => continue,
            Some(Value::String(val)) => {
                if val.trim().is_empty() {
                    return Some(format!("routing.{} — JSON null или непустая строка", key));
                }
                let low = val.trim().to_lowercase();
                if matches!(low.as_str(), "none" | "null" | "-") {
                    return Some(format!(
                        "routing.{}='{}' — nullable-поля используют JSON null, а не строки «none»",
                        key, val
                    ));
                }
            }
            _ => return Some(format!("routing.{} — JSON null или непустая строка", key)),
        }
    }
    if let Some(Value::String(pt)) = obj.get("previous_tier") {
        let low = pt.to_lowercase();
        if !vocab::TIERS.contains(&low.as_str()) {
            let mut tiers: Vec<&str> = vocab::TIERS.to_vec();
            tiers.sort();
            let listed: Vec<String> = tiers.iter().map(|s| format!("'{}'", s)).collect();
            return Some(format!(
                "routing.previous_tier='{}' не входит в [{}]",
                pt,
                listed.join(", ")
            ));
        }
    }
    if obj.get("failure").and_then(Value::as_str) == Some("quality")
        && matches!(obj.get("previous_tier"), None | Some(Value::Null))
    {
        return Some("routing.previous_tier обязателен при failure=quality".into());
    }
    None
}

// ---------------------------------------------------------------- v2 sections

fn v2_loop_class(body: &str) -> Option<String> {
    if vocab::LOOP_CLASSES.contains(&body) {
        None
    } else {
        let shown = if body.is_empty() {
            "(пусто)".to_string()
        } else {
            slice_chars(body, 40)
        };
        Some(format!(
            "loop-class «{}» вне словаря канона v2 — допустимы: {}",
            shown,
            vocab::LOOP_CLASSES.join(", ")
        ))
    }
}

fn v2_capability_requirements(body: &str) -> Option<String> {
    if body.is_empty() {
        return Some("capability-requirements пуст — раздел без пар ключ:true|false ничего не требует".into());
    }
    let tokens: Vec<&str> = body.split_whitespace().collect();
    let bad_shape: Vec<&str> = tokens
        .iter()
        .copied()
        .filter(|t| !RE_CAPABILITY_PAIR.is_match(t))
        .collect();
    if !bad_shape.is_empty() {
        return Some(format!(
            "capability-requirements: записи обязаны иметь вид ключ:true|false, найдено «{}»",
            bad_shape[..bad_shape.len().min(3)].join(" ")
        ));
    }
    let mut keys: Vec<String> = tokens
        .iter()
        .map(|t| t.split_once(':').unwrap().0.to_string())
        .collect();
    keys.sort();
    keys.dedup();
    let mut unknown: Vec<String> = keys
        .into_iter()
        .filter(|k| !vocab::CAPABILITY_KEYS.contains(&k.as_str()))
        .collect();
    unknown.sort();
    if !unknown.is_empty() {
        return Some(format!(
            "capability-requirements: ключи вне словаря ({}): {}",
            vocab::CAPABILITY_KEYS.join(", "),
            unknown.join(", ")
        ));
    }
    None
}

fn v2_context_budget(body: &str) -> Option<String> {
    let mut seen: HySeen = HySeen::default();
    for part in body.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let m = match RE_BUDGET_ENTRY.captures(part) {
            Some(m) => m,
            None => {
                return Some(format!(
                    "context-budget: запись «{}» не вида «ключ: целое» — бюджет, который нельзя сосчитать, не бюджет",
                    slice_chars(part, 40)
                ))
            }
        };
        let key = m.get(1).unwrap().as_str();
        if !vocab::CONTEXT_BUDGET_KEYS.contains(&key) {
            return Some(format!(
                "context-budget: ключ «{}» вне словаря — допустимы: {}",
                key,
                vocab::CONTEXT_BUDGET_KEYS.join(", ")
            ));
        }
        seen.insert(key);
    }
    let missing: Vec<&str> = vocab::CONTEXT_BUDGET_KEYS
        .iter()
        .copied()
        .filter(|k| !seen.has(k))
        .collect();
    if !missing.is_empty() {
        return Some(format!(
            "context-budget: не хватает ключей {} — раздел объявлен, значит бюджет задан целиком: {}",
            missing.join(", "),
            vocab::CONTEXT_BUDGET_KEYS.join(", ")
        ));
    }
    None
}

#[derive(Default)]
struct HySeen {
    keys: Vec<String>,
}
impl HySeen {
    fn insert(&mut self, k: &str) {
        if !self.keys.iter().any(|x| x == k) {
            self.keys.push(k.to_string());
        }
    }
    fn has(&self, k: &str) -> bool {
        self.keys.iter().any(|x| x == k)
    }
}

fn v2_report_schema(body: &str) -> Option<String> {
    if body.contains(vocab::VERDICT_MARKER) {
        None
    } else {
        Some("report-schema без маркера вердикта VERDICT — без него итог отчёта неотличим от сопроводительной прозы".into())
    }
}

fn v2_seed_policy(body: &str) -> Option<String> {
    let mut parts = body.splitn(2, char::is_whitespace);
    let head = parts.next().unwrap_or("");
    if !vocab::SEED_POLICIES.contains(&head) {
        let shown = if head.is_empty() {
            "(пусто)".to_string()
        } else {
            slice_chars(head, 40)
        };
        return Some(format!(
            "seed-policy «{}» вне словаря канона v2 — допустимы: {}",
            shown,
            vocab::SEED_POLICIES.join(" | ")
        ));
    }
    if head == "context-inline" {
        let rest = parts.next().unwrap_or("");
        if rest.is_empty() || meaningful(rest).is_empty() {
            return Some("seed-policy context-inline без пояснения — обязано быть сказано, что именно берётся из родителя и почему, иначе наследование непроверяемо".into());
        }
    }
    None
}

pub(crate) fn v2_complaints(content: &BTreeMap<String, String>) -> Vec<String> {
    let mut bad = Vec::new();
    if let Some(body) = content.get("loop-class") {
        if let Some(m) = v2_loop_class(&meaningful(body)) {
            bad.push(m);
        }
    }
    if let Some(body) = content.get("capability-requirements") {
        if let Some(m) = v2_capability_requirements(&meaningful(body)) {
            bad.push(m);
        }
    }
    if let Some(body) = content.get("context-budget") {
        if let Some(m) = v2_context_budget(&meaningful(body)) {
            bad.push(m);
        }
    }
    if let Some(body) = content.get("report-schema") {
        if let Some(m) = v2_report_schema(&meaningful(body)) {
            bad.push(m);
        }
    }
    if let Some(body) = content.get("seed-policy") {
        if let Some(m) = v2_seed_policy(&meaningful(body)) {
            bad.push(m);
        }
    }
    bad
}

// ---------------------------------------------------------------- message

#[derive(Debug, PartialEq, Eq)]
enum IsoErr {
    NoTz,
    Invalid,
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

fn all_ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn parse_iso_datetime_tz(until: &str) -> Result<(), IsoErr> {
    let s = until.replace('Z', "+00:00");
    let s = s.as_str();
    // date: YYYY-MM-DD (also basic YYYYMMDD)
    let (date_str, rest) = if s.len() >= 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' {
        (&s[..10], &s[10..])
    } else if s.len() >= 8 && all_ascii_digits(&s[..8]) {
        (&s[..8], &s[8..])
    } else {
        return Err(IsoErr::Invalid);
    };
    let (year, month, day): (i32, u32, u32) = if date_str.len() == 10 {
        let y: i32 = date_str[0..4].parse().map_err(|_| IsoErr::Invalid)?;
        let m: u32 = date_str[5..7].parse().map_err(|_| IsoErr::Invalid)?;
        let d: u32 = date_str[8..10].parse().map_err(|_| IsoErr::Invalid)?;
        (y, m, d)
    } else {
        let y: i32 = date_str[0..4].parse().map_err(|_| IsoErr::Invalid)?;
        let m: u32 = date_str[4..6].parse().map_err(|_| IsoErr::Invalid)?;
        let d: u32 = date_str[6..8].parse().map_err(|_| IsoErr::Invalid)?;
        (y, m, d)
    };
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return Err(IsoErr::Invalid);
    }
    if rest.is_empty() {
        return Err(IsoErr::NoTz);
    }
    // separator: 'T', 't', ' ' or any single non-digit char (python allows any single character)
    let sep_len = rest.chars().next().unwrap().len_utf8();
    let sep = rest.chars().next().unwrap();
    if sep.is_ascii_digit() {
        return Err(IsoErr::Invalid);
    }
    let time_rest = &rest[sep_len..];
    // split timezone: time then optional Z/+- offset
    let mut tz_part = "";
    let mut time_part = time_rest;
    if let Some(idx) = time_rest.find(['+', '-']) {
        time_part = &time_rest[..idx];
        tz_part = &time_rest[idx..];
    }
    // pad: python accepts HH:MM, HH:MM:SS, HH:MM:SS.ffffff
    let segments: Vec<&str> = time_part.split(':').collect();
    if segments.len() < 2 || segments.len() > 3 {
        return Err(IsoErr::Invalid);
    }
    for (si, seg) in segments.iter().enumerate() {
        let digits = if si == 2 {
            seg.split('.').next().unwrap_or("")
        } else {
            seg
        };
        if !all_ascii_digits(digits) {
            return Err(IsoErr::Invalid);
        }
    }
    let hour: u32 = segments[0].parse().map_err(|_| IsoErr::Invalid)?;
    let minute: u32 = segments[1].parse().map_err(|_| IsoErr::Invalid)?;
    let second: u32 = if segments.len() == 3 {
        segments[2].split('.').next().unwrap_or("0").parse().map_err(|_| IsoErr::Invalid)?
    } else {
        0
    };
    if hour > 23 || minute > 59 || second > 59 {
        return Err(IsoErr::Invalid);
    }
    if tz_part.is_empty() {
        return Err(IsoErr::NoTz);
    }
    // validate offset: +HH:MM, +HHMM, +HH or +HH:MM:SS(.f)
    let sign_ok = tz_part.starts_with('+') || tz_part.starts_with('-');
    if !sign_ok {
        return Err(IsoErr::Invalid);
    }
    let off = &tz_part[1..];
    let off_clean = off.split('.').next().unwrap_or("");
    let off_ok = if off_clean.contains(':') {
        let ps: Vec<&str> = off_clean.split(':').collect();
        (ps.len() == 2 || ps.len() == 3)
            && ps.iter().all(|p| p.len() == 2 && all_ascii_digits(p))
            && ps[0].parse::<u32>().map_or(false, |h| h <= 23)
    } else {
        (off_clean.len() == 2 || off_clean.len() == 4) && all_ascii_digits(off_clean)
    };
    if !off_ok {
        return Err(IsoErr::Invalid);
    }
    Ok(())
}

fn attr_map(attrs: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    attrs.clone()
}

pub(crate) fn message_complaints(rep: &ScanReport) -> Vec<String> {
    if rep.root.as_deref() != Some("message") {
        return vec![format!(
            "корневой элемент «{}» — сообщение обязано начинаться с «message»",
            rep.root.clone().unwrap_or_default()
        )];
    }
    let a = attr_map(&rep.attrs);
    let mut bad: Vec<String> = Vec::new();
    let missing_attrs: Vec<&str> = vocab::MSG_ATTRS
        .iter()
        .copied()
        .filter(|k| !a.contains_key(*k))
        .collect();
    if !missing_attrs.is_empty() {
        return vec![format!(
            "у «message» нет атрибутов — {}",
            missing_attrs.join(", ")
        )];
    }
    let mut extra: Vec<&str> = a
        .keys()
        .map(|s| s.as_str())
        .filter(|k| {
            !vocab::MSG_ATTRS.contains(k) && !vocab::MSG_OPTIONAL_ATTRS.contains(k)
        })
        .collect();
    extra.sort();
    if !extra.is_empty() {
        bad.push(format!(
            "у «message» неизвестные атрибуты — {}",
            extra.join(", ")
        ));
    }
    let role = a.get("role").map(|s| s.as_str()).unwrap_or("");
    if role != "peer" {
        bad.push(format!(
            "role «{}» — межагентное сообщение несёт role=\"peer\" (расширение cXTML; роли прил. F system | user | tool | assistant — encoding_k3.py, «other» там нет)",
            slice_chars(role, 20)
        ));
    }
    let t = a.get("type").map(|s| s.as_str()).unwrap_or("");
    if !vocab::MSG_TYPES.contains(&t) {
        bad.push(format!(
            "type «{}» вне словаря — допустимы: {}",
            t,
            vocab::MSG_TYPES.join(" | ")
        ));
    }
    let id = a.get("id").map(|s| s.as_str()).unwrap_or("");
    if !RE_MSG_ID.is_match(id) {
        bad.push(format!(
            "id «{}» — только [A-Za-z0-9._-], до 64 знаков",
            slice_chars(id, 40)
        ));
    }
    let from = a.get("from").map(|s| s.as_str()).unwrap_or("");
    if !RE_MSG_ACTOR.is_match(from) {
        bad.push(format!(
            "from «{}» — не адрес actor'а agent:sid[:agent_id]",
            slice_chars(from, 60)
        ));
    }
    let to = a.get("to").map(|s| s.as_str()).unwrap_or("");
    if !RE_MSG_TO.is_match(to) {
        bad.push(format!(
            "to «{}» — не agent:sid[:agent_id], не agent:sid:* и не lane:<имя>",
            slice_chars(to, 60)
        ));
    }
    let re = a.get("re").map(|s| s.as_str()).unwrap_or("");
    if re != "none" && !RE_MSG_ID.is_match(re) {
        bad.push(format!("re «{}» — id треда или none", slice_chars(re, 40)));
    }
    if re == "none" && vocab::MSG_RE_REQUIRED.contains(&t) {
        bad.push(format!(
            "{} без re — отвечать не на что; re = id сообщения, на которое ответ",
            t
        ));
    }
    if a.contains_key("tool") || a.contains_key("index") {
        if !vocab::MSG_CLOSING_TYPES.contains(&t) || re == "none" {
            bad.push(format!(
                "tool / index на корне — только у ответа ({}) с re: вызов call, на который ответ",
                vocab::MSG_CLOSING_TYPES.join(" | ")
            ));
        } else if !a.contains_key("tool") || !a.contains_key("index") {
            bad.push("tool и index у ответа идут парой, как у результата инструмента прил. F (message role=\"tool\" tool= index=)".into());
        } else {
            let idx = a.get("index").map(|s| s.as_str()).unwrap_or("");
            let tool = a.get("tool").map(|s| s.as_str()).unwrap_or("");
            if !idx.bytes().all(|b| b.is_ascii_digit()) || idx.is_empty() || !RE_MSG_ID.is_match(tool) {
                bad.push("у ответа tool — имя ([A-Za-z0-9._-]), index — целое: номер вызова call".into());
            }
        }
    }
    let mut unknown: Vec<&str> = rep
        .content
        .keys()
        .map(|s| s.as_str())
        .filter(|k| {
            !vocab::MSG_SECTIONS.contains(k) && *k != "call" && *k != "message"
        })
        .collect();
    unknown.sort();
    if !unknown.is_empty() {
        bad.push(format!(
            "разделы вне профиля message: {} — непроверенный текст соседу не доставляется",
            unknown.join(", ")
        ));
    }
    let missing_sections: Vec<&str> = vocab::MSG_SECTIONS
        .iter()
        .copied()
        .filter(|s| !rep.content.contains_key(*s))
        .collect();
    if !missing_sections.is_empty() {
        bad.push(format!(
            "нет обязательных разделов сообщения — {}",
            missing_sections.join(", ")
        ));
    }
    let calls: Vec<&BTreeMap<String, String>> = rep
        .elems
        .iter()
        .filter(|e| e.tag == "call" && e.depth == 2)
        .map(|e| &e.attrs)
        .collect();
    if !calls.is_empty() && !vocab::MSG_CALL_TYPES.contains(&t) {
        bad.push(format!(
            "call у {} — вызов на соседе несут только {}",
            t,
            vocab::MSG_CALL_TYPES.join(" | ")
        ));
    }
    for e in &rep.elems {
        if e.tag == "call" {
            let mut keys: Vec<&str> = e.attrs.keys().map(|s| s.as_str()).collect();
            keys.sort();
            let mut expected: Vec<&str> = vocab::MSG_CALL_ATTRS.to_vec();
            expected.sort();
            let expected_ok = keys == expected;
            let idx_ok = e
                .attrs
                .get("index")
                .map_or(false, |v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()));
            if e.depth != 2 || !expected_ok || !idx_ok {
                bad.push("«call» — прямой раздел сообщения с атрибутами tool и целым index, ничего больше".into());
            }
        }
        if e.tag == "argument" {
            let mut alias: BTreeMap<String, String> = BTreeMap::new();
            for (k, v) in &e.attrs {
                let nk = if k == "name" { "key" } else { k.as_str() };
                alias.insert(nk.to_string(), v.clone());
            }
            let mut alias_keys: Vec<&str> = alias.keys().map(|s| s.as_str()).collect();
            alias_keys.sort();
            let attrs_ok = e.depth == 3
                && alias_keys == vocab::MSG_ARG_ATTRS
                && alias.len() == e.attrs.len()
                && e.attrs.values().all(|v| RE_MSG_ID.is_match(v));
            if !attrs_ok {
                bad.push("«argument» — только внутри call, атрибуты key и type ([A-Za-z0-9._-]); name — устаревший алиас key, вместе они не ходят".into());
            }
        }
    }
    let idx_values: Vec<Option<&str>> = calls
        .iter()
        .map(|a| a.get("index").map(|s| s.as_str()))
        .collect();
    let mut seen_idx: HashSet<&str> = HashSet::new();
    let mut dup_idx = false;
    for v in &idx_values {
        if let Some(s) = v {
            if !seen_idx.insert(s) {
                dup_idx = true;
            }
        }
    }
    if dup_idx {
        bad.push("index вызовов повторяется — ответ не сопоставить с вызовом".into());
    }
    let mut body: BTreeMap<String, String> = BTreeMap::new();
    for s in vocab::MSG_SECTIONS {
        if let Some(v) = rep.content.get(*s) {
            body.insert((*s).to_string(), meaningful(v));
        }
    }
    let empty: Vec<String> = body
        .iter()
        .filter(|(_, v)| !has_printable(v))
        .map(|(k, _)| k.clone())
        .collect();
    if !empty.is_empty() {
        bad.push(format!("пустые разделы сообщения: {}", empty.join(", ")));
    }
    let stubs: Vec<String> = body
        .iter()
        .filter(|(_, v)| stub_shape(v))
        .map(|(k, _)| k.clone())
        .collect();
    if !stubs.is_empty() {
        bad.push(format!("заглушка вместо содержимого: {}", stubs.join(", ")));
    }
    if rep.content.values().any(|v| has_bidi(v)) {
        bad.push("управляющие символы двунаправленного письма в разделах сообщения".into());
    }
    let needs = body.get("needs").cloned().unwrap_or_default();
    let until = body.get("until").cloned().unwrap_or_default();
    if needs.to_lowercase() == "none" && !vocab::MSG_NEEDS_NONE_OK.contains(&t) {
        bad.push(format!(
            "needs none у {} — none допустим только для {}",
            t,
            vocab::MSG_NEEDS_NONE_OK.join(" | ")
        ));
    }
    if until.to_lowercase() == "none" {
        if vocab::MSG_UNTIL_REQUIRED.contains(&t) {
            bad.push(format!(
                "{} без until — срок ответа обязателен (ISO с часовым поясом)",
                t
            ));
        }
    } else if !until.is_empty() {
        match parse_iso_datetime_tz(&until) {
            Err(IsoErr::NoTz) => bad.push(format!(
                "until «{}» без часового пояса — срок неоднозначен (Z или +03:00)",
                slice_chars(&until, 40)
            )),
            Err(IsoErr::Invalid) => bad.push(format!(
                "until «{}» — не ISO-8601 (пример 2026-10-01T12:00:00+03:00) и не none",
                slice_chars(&until, 40)
            )),
            Ok(()) => {}
        }
    }
    bad
}

// Separate pass for the one message-profile warning (deprecated `name` alias).
pub fn message_warnings(rep: &ScanReport) -> Vec<String> {
    let mut out = Vec::new();
    for e in &rep.elems {
        if e.tag == "argument" {
            let mut alias: BTreeMap<String, String> = BTreeMap::new();
            for (k, v) in &e.attrs {
                let nk = if k == "name" { "key" } else { k.as_str() };
                alias.insert(nk.to_string(), v.clone());
            }
            let mut alias_keys: Vec<&str> = alias.keys().map(|s| s.as_str()).collect();
            alias_keys.sort();
            if alias_keys == vocab::MSG_ARG_ATTRS
                && alias.len() == e.attrs.len()
                && alias != e.attrs
            {
                let mut old: Vec<&str> = e
                    .attrs
                    .keys()
                    .map(|s| s.as_str())
                    .filter(|k| !alias.contains_key(*k))
                    .collect();
                old.sort();
                let mut new: Vec<&str> = alias
                    .keys()
                    .map(|s| s.as_str())
                    .filter(|k| !e.attrs.contains_key(*k))
                    .collect();
                new.sort();
                out.push(format!(
                    "устаревший атрибут «{}» у «{}» — замени на «{}» (encoding_k3.py: key + type); алиас будет снят",
                    old.join(" "),
                    e.tag,
                    new.join(" ")
                ));
            }
        }
    }
    out
}

// ---------------------------------------------------------------- profiles

pub struct Outcome {
    pub rc: i32,
    pub stdout: String,
    pub stderr: String,
}

pub(crate) fn profile_vocab(profile: &str) -> HashSet<String> {
    let mut set: HashSet<String> = HashSet::new();
    match profile {
        "delegation" => {
            for t in vocab::CORE.iter().chain(vocab::OPTIONAL.iter()).chain(vocab::V2.iter()) {
                set.insert((*t).to_string());
            }
        }
        "kimi" => {
            for t in vocab::KIMI {
                set.insert((*t).to_string());
            }
        }
        "message" => {
            set.insert("message".to_string());
            for t in vocab::MSG_SECTIONS {
                set.insert((*t).to_string());
            }
            set.insert("call".to_string());
            set.insert("argument".to_string());
        }
        "doc" => {
            for t in vocab::DOC_ROOTS.iter().chain(vocab::DOC_ELEMENTS.iter()) {
                set.insert((*t).to_string());
            }
        }
        "any" => {
            for t in vocab::KIMI.iter().chain(vocab::CORE.iter()).chain(vocab::OPTIONAL.iter()) {
                set.insert((*t).to_string());
            }
            set.insert("message".to_string());
            for t in vocab::MSG_SECTIONS {
                set.insert((*t).to_string());
            }
            set.insert("call".to_string());
            set.insert("argument".to_string());
            for t in vocab::DOC_ROOTS.iter().chain(vocab::DOC_ELEMENTS.iter()) {
                set.insert((*t).to_string());
            }
        }
        _ => {}
    }
    set
}

fn get_content(content: &BTreeMap<String, String>, tag: &str) -> String {
    content.get(tag).cloned().unwrap_or_default()
}

pub fn validate_text(
    text: &str,
    profile: &str,
    strict: bool,
    allow_no_routing: bool,
) -> Outcome {
    let known = profile_vocab(profile);
    let eom_allowed = matches!(profile, "kimi" | "any" | "message");
    let strict_gaps = matches!(profile, "delegation" | "message" | "doc");
    let max_depth = if matches!(profile, "kimi" | "any") { 4 } else { 3 };
    let mut rep = scan(text, &known, eom_allowed, strict_gaps, max_depth);

    if profile == "delegation" && rep.errors.is_empty() {
        if rep.root.as_deref() != Some("task") {
            rep.errors.push(format!(
                "корневой элемент «{}» — карточка обязана начинаться с «task»",
                rep.root.clone().unwrap_or_default()
            ));
        }
        let missing: Vec<&str> = vocab::CORE
            .iter()
            .copied()
            .filter(|t| !rep.content.contains_key(*t))
            .collect();
        if !missing.is_empty() {
            let parts: Vec<String> = missing
                .iter()
                .map(|t| {
                    format!(
                        "«{}»: {}",
                        t,
                        vocab::mandatory_reason(t).unwrap_or("")
                    )
                })
                .collect();
            rep.errors
                .push(format!("нет обязательных разделов — {}", parts.join("; ")));
        }
        let empty: Vec<String> = vocab::CORE
            .iter()
            .filter(|t| {
                rep.content
                    .get(**t)
                    .map_or(false, |body| !has_printable(body))
            })
            .map(|t| format!("«{}»", t))
            .collect();
        if !empty.is_empty() {
            rep.errors
                .push(format!("обязательные разделы пусты: {}", empty.join(", ")));
        }
        let mut bidi: Vec<&str> = rep
            .content
            .iter()
            .filter(|(_, body)| has_bidi(body))
            .map(|(t, _)| t.as_str())
            .collect();
        bidi.sort();
        if !bidi.is_empty() {
            let shown: Vec<String> = bidi.iter().map(|t| format!("«{}»", t)).collect();
            rep.errors.push(format!(
                "управляющие символы двунаправленного письма в разделах: {} — то, что видно на экране, не совпадает с тем, что записано в файле",
                shown.join(", ")
            ));
        }
        let stubs: Vec<String> = vocab::CORE
            .iter()
            .filter(|t| stub_shape(&get_content(&rep.content, t)))
            .map(|t| format!("«{}»", t))
            .collect();
        if !stubs.is_empty() {
            rep.errors.push(format!(
                "заглушка вместо содержимого в разделах: {}",
                stubs.join(", ")
            ));
        }
        if let Some(routing_err) = routing_complaint(&rep.content) {
            if allow_no_routing {
                rep.warnings.push(format!(
                    "{} — допущено флагом --allow-no-routing",
                    routing_err
                ));
            } else {
                rep.errors.push(routing_err);
            }
        }
        let acc = get_content(&rep.content, "acceptance");
        if !acc.is_empty() {
            if RE_DESTRUCTIVE.is_match(&acc) {
                rep.warnings.push("приёмка содержит разрушительную команду — а приёмка исполняется; убедись, что делегат должен это сделать, а не просто проверить".into());
            }
            if !cmdcheck::is_command(&meaningful(&acc)) {
                rep.errors.push(format!(
                    "приёмка не является командой — «{}»; прилагательное проверить нельзя, отчёт по нему неопровержим",
                    slice_chars(&acc, 70)
                ));
            } else {
                let existence_only = ["Test-Path", "exists()", "os.path.exists"]
                    .iter()
                    .any(|t| acc.contains(t));
                let content_probe = [
                    ".Length",
                    "Get-Content",
                    "Select-String",
                    "-match",
                    "-SimpleMatch",
                    "findstr",
                    "read_text",
                    "getsize",
                    "wc -c",
                    "grep",
                ]
                .iter()
                .any(|t| acc.contains(t));
                if existence_only && !content_probe {
                    rep.warnings.push("приёмка проверяет СУЩЕСТВОВАНИЕ отчёта, а не его содержание — файл с одной строкой её пройдёт; добавь порог объёма и обязательную подстроку из миссии (имя события, номер инварианта, версию)".into());
                }
            }
        }
        let rp = meaningful(&get_content(&rep.content, "report-path"));
        if !rp.is_empty() {
            if let Some(bad_path) = path_complaint(&rp) {
                rep.errors
                    .push(format!("путь отчёта «{}»: {}", slice_chars(&rp, 60), bad_path));
            } else {
                let scope = meaningful(&get_content(&rep.content, "write-scope"));
                let paths: Vec<&str> = RE_SCOPE_PATH
                    .find_iter(&scope)
                    .map(|m| m.as_str())
                    .collect();
                if !paths.is_empty() {
                    let norm = |s: &str| -> String {
                        s.replace('\\', "/")
                            .trim_end_matches(|c| c == '.' || c == '/' || c == ' ')
                            .to_lowercase()
                    };
                    let norm_rp = norm(&rp);
                    if !paths.iter().any(|p| norm_rp.contains(&norm(p))) {
                        let residue_raw = RE_SCOPE_PATH.replace_all(&scope, " ").to_string();
                        let residue = RE_PUNCT_RUN.replace_all(&residue_raw, "").to_string();
                        let explicit = paths.len() == 1 && residue.is_empty();
                        let shown_paths: Vec<&str> = paths.iter().take(3).copied().collect();
                        let msg = format!(
                            "путь отчёта «{}» вне объявленной области записи ({})",
                            slice_chars(&rp, 50),
                            shown_paths.join(", ")
                        );
                        if explicit {
                            rep.errors.push(format!(
                                "{} — область записи названа одним путём, толковать нечего: делегат напишет туда, куда ему не разрешали",
                                msg
                            ));
                        } else {
                            rep.warnings.push(format!(
                                "{} — либо отчёт ляжет вне границ, либо границы описаны не полностью; область записи задана прозой, поэтому это замечание, а не отказ",
                                msg
                            ));
                        }
                    }
                }
            }
        }
        rep.errors.extend(v2_complaints(&rep.content));
    }

    if profile == "message" && rep.errors.is_empty() {
        rep.warnings.extend(message_warnings(&rep));
        rep.errors.extend(message_complaints(&rep));
    }

    if profile == "doc" && rep.errors.is_empty() {
        let root = rep.root.clone().unwrap_or_default();
        if !vocab::DOC_ROOTS.contains(&root.as_str()) {
            rep.errors.push(format!(
                "корневой элемент «{}» — документ начинается с одного из: {}",
                root,
                vocab::DOC_ROOTS.join(" | ")
            ));
        }
        let vocab_w: Vec<String> = rep.vocab_warnings.drain(..).collect();
        for w in vocab_w {
            rep.errors.push(format!(
                "{} — словарь документа закрыт (vocab.py, профиль doc): неизвестный элемент не прочитает ни один потребитель",
                w
            ));
        }
    }

    let mut stdout = String::new();
    let mut stderr = String::new();
    let total_warn = rep.vocab_warnings.len() + rep.warnings.len();
    for w in rep.vocab_warnings.iter().chain(rep.warnings.iter()) {
        stdout.push_str(&format!("предупреждение: {}\n", w));
    }
    if !rep.errors.is_empty() {
        for e in &rep.errors {
            stderr.push_str(&format!("ОШИБКА: {}\n", e));
        }
        return Outcome {
            rc: 2,
            stdout,
            stderr,
        };
    }
    stdout.push_str(&format!(
        "XTML OK: элементов {}, предупреждений {}, профиль {}\n",
        rep.elements, total_warn, profile
    ));
    if profile == "any" {
        stdout.push_str("предупреждение: --profile any отключает словарный контроль целиком; код возврата 1 означает «разобрано, но не проверено по словарю»\n");
        return Outcome {
            rc: 1,
            stdout,
            stderr,
        };
    }
    if profile == "kimi" {
        stdout.push_str("предупреждение: --profile kimi проверяет формат Kimi, а не карточку постановки: обязательное ядро и запрет стоп-маркера не применяются; код возврата 1 означает «разобрано по чужому профилю»\n");
        return Outcome {
            rc: 1,
            stdout,
            stderr,
        };
    }
    let rc = if !rep.vocab_warnings.is_empty() && strict { 1 } else { 0 };
    Outcome { rc, stdout, stderr }
}
