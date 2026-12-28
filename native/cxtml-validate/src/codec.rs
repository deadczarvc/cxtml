//! Native cXTML codec: one AST, two surface forms (text and K3 segments).
//!
//! Port of deadczarvc/cxtml validator/codec.py at commit
//! 38570d199364738d3316bff6dbcf5a28bb534519. Structural validation (vocabulary,
//! profiles) stays in validate.rs; this module is the parser/renderer.

use crate::validate::{find_next_literal, find_next_marker_plain, literal_end, parse_open_payload, Marker};
use regex::Regex;
use std::sync::LazyLock;

pub const OPEN: &str = "[open]";
pub const SEP: &str = "[sep]";
pub const CLOSE: &str = "[close]";
pub const EOM: &str = "[end_of_msg]";

const K3_OPEN: &str = "<|open|>";
const K3_SEP: &str = "<|sep|>";
const K3_CLOSE: &str = "<|close|>";
const K3_EOM: &str = "<|end_of_msg|>";

static RE_NAME_FULL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9._-]*$").unwrap());

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodecError(pub String);

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for CodecError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Text(String),
    Elem(Element),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Element {
    pub fn new(name: &str, attrs: Vec<(String, String)>, children: Vec<Node>) -> Self {
        let mut merged: Vec<Node> = Vec::new();
        for c in children {
            match c {
                Node::Text(t) => {
                    if t.is_empty() {
                        continue;
                    }
                    if let Some(Node::Text(prev)) = merged.last_mut() {
                        prev.push_str(&t);
                    } else {
                        merged.push(Node::Text(t));
                    }
                }
                other => merged.push(other),
            }
        }
        Element {
            name: name.to_string(),
            attrs,
            children: merged,
        }
    }

    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for c in &self.children {
            if let Node::Text(t) = c {
                out.push_str(t);
            }
        }
        out
    }

    pub fn find(&self, name: &str) -> Vec<&Element> {
        self.children
            .iter()
            .filter_map(|c| match c {
                Node::Elem(e) if e.name == name => Some(e),
                _ => None,
            })
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct Doc {
    pub root: Element,
    pub eom: bool,
    pub warnings: Vec<String>,
}

impl PartialEq for Doc {
    fn eq(&self, other: &Self) -> bool {
        self.root == other.root && self.eom == other.eom
    }
}

fn pos(text: &str, i: usize) -> String {
    let before = &text[..i];
    let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
    let start = before.rfind('\n').map(|p| p + 1).unwrap_or(0);
    let col = before[start..].chars().count() + 1;
    format!("line {}, col {}", line, col)
}

fn dec(v: &str, text_form: bool) -> String {
    let mut s = v.to_string();
    if text_form {
        s = s.replace("&#91;", "[");
    }
    s = s.replace("&quot;", "\"");
    s = s.replace("&amp;", "&");
    s
}

fn marker_bracket_at(s: &str, i: usize) -> bool {
    let rest = &s[i + 1..];
    rest.starts_with("open]")
        || rest.starts_with("sep]")
        || rest.starts_with("close]")
        || rest.starts_with("end_of_msg]")
}

fn enc(v: &str, text_form: bool) -> String {
    let base = v.replace('&', "&amp;").replace('"', "&quot;");
    if !text_form {
        return base;
    }
    let mut out = String::with_capacity(base.len());
    let bytes = base.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'[' && marker_bracket_at(&base, i) {
            out.push_str("&#91;");
            i += 1;
        } else {
            let ch = base[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

pub fn tdec(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with("&#96;") {
            out.push('`');
            i += 5;
        } else if rest.starts_with("&#126;") {
            out.push('~');
            i += 6;
        } else if rest.starts_with("&#38;") {
            out.push('&');
            i += 5;
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn header(payload: &str, text_form: bool, where_: &str) -> Result<(String, Vec<(String, String)>), CodecError> {
    let trimmed = payload.trim();
    let (name, attrs) = match parse_open_payload(trimmed) {
        Some(v) => v,
        None => {
            return Err(CodecError(format!(
                "{}: element header does not parse: {:?}",
                where_,
                short(trimmed, 60)
            )))
        }
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for (k, v) in attrs {
        if out.iter().any(|(a, _)| *a == k) {
            return Err(CodecError(format!(
                "{}: attribute {:?} repeated in element {:?}",
                where_, k, name
            )));
        }
        if text_form && contains_reserved_marker(&v) {
            return Err(CodecError(format!(
                "{}: reserved marker inside the value of {:?}; write &#91; for its bracket",
                where_, k
            )));
        }
        out.push((k, dec(&v, text_form)));
    }
    Ok((name, out))
}

fn contains_reserved_marker(s: &str) -> bool {
    s.contains(OPEN) || s.contains(CLOSE) || s.contains(EOM)
}

fn short(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn marker_text(k: Marker) -> &'static str {
    match k {
        Marker::Open => OPEN,
        Marker::Sep => SEP,
        Marker::Close => CLOSE,
        Marker::Eom => EOM,
    }
}

fn text_ref_amp(s: &str) -> String {
    // replace '&' when it begins &#96; / &#126; / &#38;
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with("&#96;") || rest.starts_with("&#126;") || rest.starts_with("&#38;") {
            out.push_str("&#38;");
            i += 1;
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn unquote(region: &str, fence: bool) -> String {
    if fence {
        let first = region.find('\n');
        let last = region.rfind('\n');
        match (first, last) {
            (Some(f), Some(l)) if l > f => region[f + 1..l].to_string(),
            _ => String::new(),
        }
    } else {
        let n = region.bytes().take_while(|b| *b == b'`').count();
        if region.len() < 2 * n {
            return region.to_string();
        }
        let c = &region[n..region.len() - n];
        let chars: Vec<char> = c.chars().collect();
        if chars.len() > 1
            && chars[0] == ' '
            && chars[chars.len() - 1] == ' '
            && !c.trim_matches(' ').is_empty()
        {
            chars[1..chars.len() - 1].iter().collect()
        } else {
            c.to_string()
        }
    }
}

struct Frame {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
}

impl Frame {
    fn finish(self) -> Element {
        Element::new(&self.name, self.attrs, self.children)
    }
}

fn push_text(frame: &mut Frame, t: String) {
    if t.is_empty() {
        return;
    }
    if let Some(Node::Text(prev)) = frame.children.last_mut() {
        prev.push_str(&t);
    } else {
        frame.children.push(Node::Text(t));
    }
}

fn push_child(frame: &mut Frame, e: Element) {
    frame.children.push(Node::Elem(e));
}

pub fn parse_text(text: &str) -> Result<Doc, CodecError> {
    let mut stack: Vec<Frame> = Vec::new();
    let mut root: Option<Element> = None;
    let mut eom = false;
    let mut warns: Vec<String> = Vec::new();
    let mut pend: Vec<String> = Vec::new();
    let mut i = 0usize;
    let mut mark = 0usize;

    let flush_gap = |upto: usize,
                     at: usize,
                     mark: &mut usize,
                     pend: &mut Vec<String>,
                     stack: &mut Vec<Frame>,
                     root: &Option<Element>,
                     eom: bool,
                     warns: &mut Vec<String>|
     -> Result<(), CodecError> {
        pend.push(tdec(&text[*mark..upto]));
        let g: String = pend.concat();
        pend.clear();
        if let Some(top) = stack.last_mut() {
            push_text(top, g);
        } else if !g.trim().is_empty() {
            if root.is_some() || eom {
                return Err(CodecError(format!(
                    "{}: text after the root element: {:?}",
                    pos(text, at),
                    short(&g.trim().to_string(), 50)
                )));
            }
            warns.push(format!(
                "{}: text before the root is not part of the document",
                pos(text, at)
            ));
        }
        Ok(())
    };

    loop {
        let m = find_next_marker_plain(text, i);
        let lo = if m.is_some() {
            find_next_literal(text, i)
        } else {
            None
        };
        if let (Some(lo), Some((mstart, _))) = (lo.clone(), m) {
            if lo.start < mstart {
                match literal_end(text, &lo) {
                    None => {
                        i = lo.end;
                        continue;
                    }
                    Some(end) => {
                        let region = &text[lo.start..end];
                        if find_next_marker_plain(region, 0).is_some() {
                            pend.push(tdec(&text[mark..lo.start]));
                            pend.push(unquote(region, lo.fence));
                            mark = end;
                            warns.push(format!(
                                "{}: reserved marker inside a literal region: text, not markup",
                                pos(text, lo.start)
                            ));
                        }
                        i = end;
                        continue;
                    }
                }
            }
        }
        let at = m.map(|(p, _)| p).unwrap_or(text.len());
        flush_gap(at, at, &mut mark, &mut pend, &mut stack, &root, eom, &mut warns)?;
        let Some((mstart, kind)) = m else {
            break;
        };
        let kind_text = marker_text(kind);
        if eom {
            return Err(CodecError(format!(
                "{}: {} after {}; the stop marker must be last",
                pos(text, mstart),
                kind_text,
                EOM
            )));
        }
        if kind == Marker::Eom {
            if !stack.is_empty() || root.is_none() {
                return Err(CodecError(format!(
                    "{}: {} only after the closed root element",
                    pos(text, mstart),
                    EOM
                )));
            }
            eom = true;
            let next = mstart + EOM.len();
            i = next;
            mark = next;
            continue;
        }
        if root.is_some() && stack.is_empty() {
            return Err(CodecError(format!(
                "{}: markup after the root element was closed",
                pos(text, mstart)
            )));
        }
        if kind == Marker::Sep {
            return Err(CodecError(format!(
                "{}: {} without a preceding {} or {}",
                pos(text, mstart),
                SEP,
                OPEN,
                CLOSE
            )));
        }
        let marker_len = kind_text.len();
        let sep = match text[mstart + marker_len..].find(SEP) {
            Some(off) => mstart + marker_len + off,
            None => {
                return Err(CodecError(format!(
                    "{}: {} is not closed by {}",
                    pos(text, mstart),
                    kind_text,
                    SEP
                )))
            }
        };
        if kind == Marker::Open {
            let payload = &text[mstart + OPEN.len()..sep];
            let (name, attrs) = header(payload, true, &pos(text, mstart))?;
            stack.push(Frame {
                name,
                attrs,
                children: Vec::new(),
            });
        } else {
            let name = text[mstart + CLOSE.len()..sep].trim().to_string();
            if !RE_NAME_FULL.is_match(&name) {
                return Err(CodecError(format!(
                    "{}: a close tag holds only the element name, found {:?}",
                    pos(text, mstart),
                    short(&name, 60)
                )));
            }
            let top_match = stack.last().map(|f| f.name == name).unwrap_or(false);
            if !top_match {
                let open = stack.last().map(|f| f.name.clone());
                return Err(CodecError(format!(
                    "{}: {}{} does not match the open element {:?}",
                    pos(text, mstart),
                    CLOSE,
                    name,
                    open
                )));
            }
            let done = stack.pop().unwrap().finish();
            if let Some(parent) = stack.last_mut() {
                push_child(parent, done);
            } else {
                root = Some(done);
            }
        }
        let next = sep + SEP.len();
        i = next;
        mark = next;
    }
    if let Some(top) = stack.last() {
        return Err(CodecError(format!(
            "element {:?} is opened and never closed",
            top.name
        )));
    }
    match root {
        Some(root) => Ok(Doc {
            root,
            eom,
            warnings: warns,
        }),
        None => Err(CodecError("no element in the document".into())),
    }
}

pub fn parse_k3(segments: &[(String, bool)]) -> Result<Doc, CodecError> {
    let mut stack: Vec<Frame> = Vec::new();
    let mut root: Option<Element> = None;
    let mut eom = false;
    let mut head: Option<(&'static str, Vec<String>)> = None;
    let mut buf: Vec<String> = Vec::new();

    let flush = |buf: &mut Vec<String>, stack: &mut Vec<Frame>| -> Result<(), CodecError> {
        let g: String = buf.concat();
        buf.clear();
        if let Some(top) = stack.last_mut() {
            push_text(top, g);
        } else if !g.trim().is_empty() {
            return Err(CodecError(format!(
                "text outside the root element: {:?}",
                short(&g.trim().to_string(), 50)
            )));
        }
        Ok(())
    };

    for (n, (text, special)) in segments.iter().enumerate() {
        if !special {
            if let Some((_, parts)) = head.as_mut() {
                parts.push(text.clone());
            } else {
                buf.push(text.clone());
            }
            continue;
        }
        let tok = match text.as_str() {
            s if s == K3_OPEN => OPEN,
            s if s == K3_SEP => SEP,
            s if s == K3_CLOSE => CLOSE,
            s if s == K3_EOM => EOM,
            _ => {
                return Err(CodecError(format!(
                    "segment {}: unexpected control segment {:?}",
                    n, text
                )))
            }
        };
        if head.is_some() && tok != SEP {
            return Err(CodecError(format!(
                "segment {}: unexpected control segment {:?}",
                n, text
            )));
        }
        if eom {
            return Err(CodecError(format!(
                "segment {}: unexpected control segment {:?}",
                n, text
            )));
        }
        if tok == SEP {
            let (kind, parts) = match head.take() {
                Some(h) => h,
                None => {
                    return Err(CodecError(format!(
                        "segment {}: {} without an open or close token",
                        n, text
                    )))
                }
            };
            if kind == OPEN {
                let (name, attrs) = header(&parts.concat(), false, &format!("segment {}", n))?;
                stack.push(Frame {
                    name,
                    attrs,
                    children: Vec::new(),
                });
            } else {
                let name = parts.concat().trim().to_string();
                let top_match = stack.last().map(|f| f.name == name).unwrap_or(false);
                if !top_match {
                    let open = stack.last().map(|f| f.name.clone());
                    return Err(CodecError(format!(
                        "segment {}: close {:?} does not match {:?}",
                        n, name, open
                    )));
                }
                let done = stack.pop().unwrap().finish();
                if let Some(parent) = stack.last_mut() {
                    push_child(parent, done);
                } else {
                    root = Some(done);
                }
            }
            continue;
        }
        flush(&mut buf, &mut stack)?;
        if tok == EOM {
            if !stack.is_empty() || root.is_none() {
                return Err(CodecError(format!(
                    "segment {}: {} only after the closed root element",
                    n, text
                )));
            }
            eom = true;
        } else if root.is_some() && stack.is_empty() {
            return Err(CodecError(format!(
                "segment {}: markup after the root element was closed",
                n
            )));
        } else {
            head = Some((tok, Vec::new()));
        }
    }
    flush(&mut buf, &mut stack)?;
    if head.is_some() || !stack.is_empty() || root.is_none() {
        return Err(CodecError(
            "K3 segments end inside an element or carry no element".into(),
        ));
    }
    Ok(Doc {
        root: root.unwrap(),
        eom,
        warnings: Vec::new(),
    })
}

fn check(e: &Element) -> Result<(), CodecError> {
    if !RE_NAME_FULL.is_match(&e.name) {
        return Err(CodecError(format!(
            "element name {:?} is not [A-Za-z][A-Za-z0-9._-]*",
            e.name
        )));
    }
    let keys: Vec<&str> = e.attrs.iter().map(|(k, _)| k.as_str()).collect();
    let mut unique = keys.clone();
    unique.sort();
    unique.dedup();
    if unique.len() != keys.len() || !keys.iter().all(|k| RE_NAME_FULL.is_match(k)) {
        return Err(CodecError(format!(
            "attribute names of {:?} must be unique names: {:?}",
            e.name, keys
        )));
    }
    for c in &e.children {
        if let Node::Elem(child) = c {
            check(child)?;
        }
    }
    Ok(())
}

fn max_backtick_run(s: &str) -> usize {
    let mut max = 0usize;
    let mut cur = 0usize;
    for ch in s.chars() {
        if ch == '`' {
            cur += 1;
            if cur > max {
                max = cur;
            }
        } else {
            cur = 0;
        }
    }
    max
}

fn quote(piece: &str) -> String {
    let core = piece.trim_matches(|c| c == ' ' || c == '\t' || c == '\r' || c == '\n');
    if core.is_empty() {
        return piece.to_string();
    }
    let at = piece.find(core).unwrap_or(0);
    let n = max_backtick_run(core) + 1;
    let pad = if core.starts_with('`') || core.ends_with('`') {
        " "
    } else {
        ""
    };
    let ticks: String = "`".repeat(n);
    format!(
        "{}{}{}{}{}{}{}",
        &piece[..at],
        ticks,
        pad,
        core,
        pad,
        ticks,
        &piece[at + core.len()..]
    )
}

fn split_blank_lines(s: &str) -> Vec<String> {
    // re.split(r"(\n[ \t]*\n)", s): separators are returned as their own elements.
    let mut out: Vec<String> = Vec::new();
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let mut pos = 0usize;
    while pos < bytes.len() {
        if bytes[pos] == b'\n' {
            let mut j = pos + 1;
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'\n' {
                out.push(s[start..pos].to_string());
                out.push(s[pos..j + 1].to_string());
                start = j + 1;
                pos = j + 1;
                continue;
            }
        }
        pos += 1;
    }
    out.push(s[start..].to_string());
    out
}

fn text_leaf(s: &str) -> String {
    let parts = split_blank_lines(s);
    let mut out = String::new();
    for (i, p) in parts.iter().enumerate() {
        if i % 2 == 1 || find_next_marker_plain(p, 0).is_none() {
            out.push_str(p);
        } else {
            out.push_str(&quote(p));
        }
    }
    out
}

fn marker_runs(s: &str) -> Vec<(String, bool)> {
    // split on ((?:\[open\]|\[sep\]|\[close\]|\[end_of_msg\])+) keeping separators
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut buf = String::new();
    let mut i = 0usize;
    while i < s.len() {
        let rest = &s[i..];
        let mut matched = 0usize;
        loop {
            if rest[matched..].starts_with(OPEN) {
                matched += OPEN.len();
            } else if rest[matched..].starts_with(SEP) {
                matched += SEP.len();
            } else if rest[matched..].starts_with(CLOSE) {
                matched += CLOSE.len();
            } else if rest[matched..].starts_with(EOM) {
                matched += EOM.len();
            } else {
                break;
            }
        }
        if matched > 0 {
            if !buf.is_empty() {
                out.push((std::mem::take(&mut buf), false));
            }
            out.push((rest[..matched].to_string(), true));
            i += matched;
        } else {
            let ch = rest.chars().next().unwrap();
            buf.push(ch);
            i += ch.len_utf8();
        }
    }
    if !buf.is_empty() {
        out.push((buf, false));
    }
    out
}

fn escaped_leaf(s: &str) -> String {
    let mut out = String::new();
    for (p, is_marker) in marker_runs(s) {
        if is_marker {
            out.push('`');
            out.push_str(&p);
            out.push('`');
        } else {
            let amp = text_ref_amp(&p);
            let tick = amp.replace('`', "&#96;");
            out.push_str(&tick.replace('~', "&#126;"));
        }
    }
    out
}

fn text_el(e: &Element, out: &mut String, escaped: bool) {
    out.push_str(OPEN);
    out.push_str(&e.name);
    for (k, v) in &e.attrs {
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        out.push_str(&enc(v, true));
        out.push('"');
    }
    out.push_str(SEP);
    for c in &e.children {
        match c {
            Node::Text(t) => out.push_str(&if escaped { escaped_leaf(t) } else { text_leaf(t) }),
            Node::Elem(child) => text_el(child, out, escaped),
        }
    }
    out.push_str(CLOSE);
    out.push_str(&e.name);
    out.push_str(SEP);
}

fn k3_add(out: &mut Vec<(String, bool)>, s: &str, special: bool) {
    if !s.is_empty() {
        out.push((s.to_string(), special));
    }
}

fn k3_el(e: &Element, out: &mut Vec<(String, bool)>) {
    k3_add(out, K3_OPEN, true);
    k3_add(out, &e.name, false);
    for (k, v) in &e.attrs {
        k3_add(out, &format!(" {}", k), false);
        k3_add(out, "=\"", false);
        k3_add(out, &enc(v, false), false);
        k3_add(out, "\"", false);
    }
    k3_add(out, K3_SEP, true);
    for c in &e.children {
        match c {
            Node::Text(t) => k3_add(out, t, false),
            Node::Elem(child) => k3_el(child, out),
        }
    }
    k3_add(out, K3_CLOSE, true);
    k3_add(out, &e.name, false);
    k3_add(out, K3_SEP, true);
}

pub enum Rendered {
    Text(String),
    K3(Vec<(String, bool)>),
}

pub fn render(doc: &Doc, target: &str) -> Result<Rendered, CodecError> {
    check(&doc.root)?;
    if target == "k3" {
        let mut out: Vec<(String, bool)> = Vec::new();
        k3_el(&doc.root, &mut out);
        if doc.eom {
            k3_add(&mut out, K3_EOM, true);
        }
        return Ok(Rendered::K3(out));
    }
    if target != "text" {
        return Err(CodecError(format!(
            "unknown target {:?}: text | k3",
            target
        )));
    }
    let mut why = String::new();
    for escaped in [false, true] {
        let mut out = String::new();
        text_el(&doc.root, &mut out, escaped);
        if doc.eom {
            out.push('\n');
            out.push_str(EOM);
        }
        out.push('\n');
        match parse_text(&out) {
            Ok(reparsed) => {
                if reparsed == *doc {
                    return Ok(Rendered::Text(out));
                }
                why = "the re-parsed text differs from the AST".to_string();
            }
            Err(e) => why = e.0,
        }
    }
    Err(CodecError(format!(
        "no faithful text form (plain and escaped spellings both fail the self-check): {}",
        why
    )))
}

static RE_NONPRINTABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{C}\p{Z}]$").unwrap());

/// Python-style repr of a string (enough for K3 segment printing).
pub fn py_str_repr(s: &str) -> String {
    let has_single = s.contains('\'');
    let has_double = s.contains('"');
    let quote = if has_single && !has_double { '"' } else { '\'' };
    let mut out = String::new();
    out.push(quote);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            ' ' => out.push(' '),
            c if RE_NONPRINTABLE.is_match(&c.to_string()) => {
                let cp = c as u32;
                if cp <= 0xFF {
                    out.push_str(&format!("\\x{:02x}", cp));
                } else if cp <= 0xFFFF {
                    out.push_str(&format!("\\u{:04x}", cp));
                } else {
                    out.push_str(&format!("\\U{:08x}", cp));
                }
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

pub fn py_segment_repr(seg: &(String, bool)) -> String {
    format!(
        "({}, {})",
        py_str_repr(&seg.0),
        if seg.1 { "True" } else { "False" }
    )
}
