//! Native RFC-0015 delegation deck validator (`--deck`).
//!
//! Mirrors the semantics of tools/cxtml_deck.py at the cXTML v1.1.0 level:
//! XML deck envelope, xtml_card CDATA spans, task/card id identity, closed
//! vocabulary, routing v2 and the explicit historical compatibility rules.
//! Card bodies are checked by the native validator (no interpreter at runtime).

use crate::cmdcheck;
use crate::validate::{self, has_bidi, has_printable, meaningful, scan};
use crate::vocab;

#[derive(Clone, Debug)]
pub struct Diag {
    pub severity: &'static str,
    pub code: &'static str,
    pub message: String,
}

#[derive(Clone, Debug, Default)]
pub struct DeckResult {
    pub cards: usize,
    pub ok: bool,
    pub advisory: bool,
    pub exit: i32,
    pub diagnostics: Vec<Diag>,
    pub validator_cmd: String,
}

fn diag_sev(strict: bool) -> &'static str {
    if strict {
        "error"
    } else {
        "warning"
    }
}

fn py_opt(root: &Option<String>) -> String {
    match root {
        Some(s) => s.clone(),
        None => "None".to_string(),
    }
}

struct Span {
    id: Option<String>,
    cdata: Option<String>,
    has_cdata: bool,
}

fn find_id(header: &str) -> Option<String> {
    let bytes = header.as_bytes();
    let mut i = 0usize;
    while let Some(off) = header[i..].find("id=\"") {
        let p = i + off;
        let boundary = p == 0 || {
            let prev = bytes[p - 1];
            !(prev.is_ascii_alphanumeric() || prev == b'_')
        };
        if boundary {
            let val_start = p + 4;
            if let Some(end_off) = header[val_start..].find('"') {
                if end_off > 0 {
                    return Some(header[val_start..val_start + end_off].to_string());
                }
            }
        }
        i = p + 3;
    }
    None
}

fn extract_cdata(body: &str) -> Option<String> {
    let start = body.find("<![CDATA[")?;
    let content_start = start + "<![CDATA[".len();
    let end = body[content_start..].find("]]>")?;
    Some(body[content_start..content_start + end].to_string())
}

fn card_spans(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut pos = 0usize;
    while let Some(off) = text[pos..].find("<xtml_card") {
        let start = pos + off;
        let after = start + "<xtml_card".len();
        let boundary = text[after..]
            .chars()
            .next()
            .map_or(false, |c| c.is_whitespace() || c == '>');
        if boundary {
            let end = text[start..]
                .find("</xtml_card>")
                .map(|o| start + o)
                .unwrap_or(text.len());
            let open_end = text[start..]
                .find('>')
                .map(|o| start + o)
                .unwrap_or(text.len());
            let header = if open_end < text.len() {
                &text[start..=open_end]
            } else {
                &text[start..]
            };
            let id = find_id(header);
            let body = if open_end < text.len() && open_end + 1 <= end {
                &text[open_end + 1..end]
            } else {
                ""
            };
            let cdata = extract_cdata(body);
            spans.push(Span {
                id,
                has_cdata: cdata.is_some(),
                cdata,
            });
        }
        pos = after;
    }
    spans
}

fn semantic_diagnostics(rep: &validate::ScanReport) -> (Vec<String>, Vec<String>) {
    let mut errors: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    if rep.root.as_deref() != Some("task") {
        errors.push(format!(
            "cxtml.root: expected task, found {}",
            py_opt(&rep.root)
        ));
    }
    let missing: Vec<&str> = vocab::CORE
        .iter()
        .copied()
        .filter(|t| !rep.content.contains_key(*t))
        .collect();
    if !missing.is_empty() {
        errors.push(format!("cxtml.core.missing: {}", missing.join(", ")));
    }
    let empty: Vec<&str> = vocab::CORE
        .iter()
        .copied()
        .filter(|t| {
            rep.content
                .get(*t)
                .map_or(false, |body| !has_printable(body))
        })
        .collect();
    if !empty.is_empty() {
        errors.push(format!("cxtml.core.empty: {}", empty.join(", ")));
    }
    let bidi: Vec<&str> = rep
        .content
        .iter()
        .filter(|(_, body)| has_bidi(body))
        .map(|(t, _)| t.as_str())
        .collect();
    if !bidi.is_empty() {
        errors.push(format!("cxtml.unicode.bidi: {}", bidi.join(", ")));
    }
    let stubs: Vec<&str> = vocab::CORE
        .iter()
        .copied()
        .filter(|t| validate::stub_shape(rep.content.get(*t).map(|s| s.as_str()).unwrap_or("")))
        .collect();
    if !stubs.is_empty() {
        errors.push(format!("cxtml.core.stub: {}", stubs.join(", ")));
    }
    if let Some(c) = validate::routing_complaint(&rep.content) {
        errors.push(format!("cxtml.routing: {}", c));
    }
    let acc = rep.content.get("acceptance").cloned().unwrap_or_default();
    if !acc.is_empty() {
        if !cmdcheck::is_command(&meaningful(&acc)) {
            errors.push("cxtml.acceptance: not an executable command".into());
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
                warnings.push("cxtml.acceptance: checks report existence, not report content".into());
            }
        }
    }
    let rp = meaningful(rep.content.get("report-path").map(|s| s.as_str()).unwrap_or(""));
    if !rp.is_empty() {
        if let Some(bad) = validate::path_complaint(&rp) {
            if bad.contains("ведёт за пределы домашнего контура") {
                warnings.push(format!("cxtml.report-path: {}", bad));
            } else {
                errors.push(format!("cxtml.report-path: {}", bad));
            }
        }
        let scope = meaningful(rep.content.get("write-scope").map(|s| s.as_str()).unwrap_or(""));
        let paths: Vec<&str> = validate::RE_SCOPE_PATH
            .find_iter(&scope)
            .map(|m| m.as_str())
            .collect();
        if !paths.is_empty() {
            let norm = |value: &str| -> String {
                value
                    .replace('\\', "/")
                    .trim_end_matches(|c| c == '.' || c == '/' || c == ' ')
                    .to_lowercase()
            };
            let norm_rp = norm(&rp);
            if !paths.iter().any(|p| norm_rp.contains(&norm(p))) {
                let residue_raw = validate::RE_SCOPE_PATH.replace_all(&scope, " ").to_string();
                let residue = validate::RE_PUNCT_RUN.replace_all(&residue_raw, "").to_string();
                let shown: Vec<&str> = paths.iter().take(3).copied().collect();
                let msg = format!(
                    "cxtml.report-path: {} outside write-scope ({})",
                    rp,
                    shown.join(", ")
                );
                if paths.len() == 1 && residue.is_empty() {
                    errors.push(msg);
                } else {
                    warnings.push(msg);
                }
            }
        }
    }
    errors.extend(
        validate::v2_complaints(&rep.content)
            .into_iter()
            .map(|x| format!("cxtml.v2: {}", x)),
    );
    (errors, warnings)
}

pub fn validate_deck(
    text: &str,
    strict: bool,
    allow_no_routing: bool,
    profile: &str,
) -> DeckResult {
    let severity = diag_sev(strict);
    let mut diagnostics: Vec<Diag> = Vec::new();
    let cleaned = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = match roxmltree::Document::parse(cleaned) {
        Ok(d) => d,
        Err(e) => {
            diagnostics.push(Diag {
                severity,
                code: "xml.parse",
                message: e.to_string(),
            });
            return finish(0, diagnostics, profile, String::new());
        }
    };
    let root_name = doc.root_element().tag_name().name();
    if root_name != "astra_laptop_delegation_deck" {
        diagnostics.push(Diag {
            severity,
            code: "root.mismatch",
            message: format!("unexpected root {}", root_name),
        });
    }
    let cards_el = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "xtml_cards");
    let validator_cmd = match cards_el {
        Some(el) => {
            let cmd = el.attribute("validator_cmd").unwrap_or("").trim().to_string();
            if cmd.is_empty() {
                diagnostics.push(Diag {
                    severity,
                    code: "cards.validator-cmd",
                    message: "missing validator_cmd".into(),
                });
            } else if !cmd.contains("delegation") {
                diagnostics.push(Diag {
                    severity,
                    code: "cards.validator-cmd-profile",
                    message: "validator_cmd lacks delegation".into(),
                });
            }
            cmd
        }
        None => {
            diagnostics.push(Diag {
                severity,
                code: "cards.missing",
                message: "missing xtml_cards".into(),
            });
            String::new()
        }
    };
    let spans = card_spans(text);
    let mut ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    for span in &spans {
        match &span.id {
            None => diagnostics.push(Diag {
                severity,
                code: "card.missing-id",
                message: "card has no id".into(),
            }),
            Some(cid) => {
                if !ids.insert(cid.clone()) {
                    diagnostics.push(Diag {
                        severity,
                        code: "card.duplicate-id",
                        message: cid.clone(),
                    });
                }
            }
        }
    }
    let known = validate::profile_vocab(profile);
    let eom_allowed = matches!(profile, "kimi" | "message");
    let strict_gaps = matches!(profile, "delegation" | "message" | "doc");
    let max_depth = if profile == "kimi" { 4 } else { 3 };
    for span in &spans {
        let cid = span.id.clone().unwrap_or_else(|| "<missing>".to_string());
        let cdata = match &span.cdata {
            Some(c) if span.has_cdata => c,
            _ => {
                diagnostics.push(Diag {
                    severity,
                    code: "card.no-cdata",
                    message: cid,
                });
                continue;
            }
        };
        let rep = scan(cdata, &known, eom_allowed, strict_gaps, max_depth);
        for msg in &rep.errors {
            diagnostics.push(Diag {
                severity: "error",
                code: "cxtml.structure",
                message: format!("{}: {}", cid, msg),
            });
        }
        for msg in &rep.vocab_warnings {
            diagnostics.push(Diag {
                severity: if strict { "error" } else { "warning" },
                code: "cxtml.vocabulary",
                message: format!("{}: {}", cid, msg),
            });
        }
        for msg in &rep.warnings {
            diagnostics.push(Diag {
                severity: "warning",
                code: "cxtml.warning",
                message: format!("{}: {}", cid, msg),
            });
        }
        if profile == "delegation" && rep.root.as_deref() != Some("task") {
            diagnostics.push(Diag {
                severity: "error",
                code: "task.missing",
                message: format!("{}: root is {}", cid, py_opt(&rep.root)),
            });
            continue;
        }
        if profile == "delegation" {
            let task_id = rep.attrs.get("id").cloned();
            if task_id.as_deref() != Some(cid.as_str()) {
                diagnostics.push(Diag {
                    severity: "error",
                    code: "task.id-mismatch",
                    message: format!(
                        "{}: task id={}",
                        cid,
                        match &task_id {
                            Some(v) => v.clone(),
                            None => "None".to_string(),
                        }
                    ),
                });
            }
        }
        let (errors, warnings): (Vec<String>, Vec<String>) = if profile == "delegation" {
            semantic_diagnostics(&rep)
        } else if profile == "message" {
            let errors = validate::message_complaints(&rep);
            let mut warnings = rep.warnings.clone();
            warnings.extend(validate::message_warnings(&rep));
            (errors, warnings)
        } else if profile == "doc" {
            let mut e = Vec::new();
            let root = rep.root.clone().unwrap_or_default();
            if !vocab::DOC_ROOTS.contains(&root.as_str()) {
                e.push(format!("document root is {}", py_opt(&rep.root)));
            }
            e.extend(
                rep.vocab_warnings
                    .iter()
                    .map(|x| format!("closed vocabulary: {}", x)),
            );
            (e, rep.warnings.clone())
        } else {
            (Vec::new(), rep.warnings.clone())
        };
        for msg in errors {
            diagnostics.push(Diag {
                severity: "error",
                code: "cxtml.semantic",
                message: format!("{}: {}", cid, msg),
            });
        }
        for msg in warnings {
            diagnostics.push(Diag {
                severity: "warning",
                code: "cxtml.semantic-warning",
                message: format!("{}: {}", cid, msg),
            });
        }
    }
    if allow_no_routing {
        for d in &mut diagnostics {
            if d.code == "cxtml.semantic" && d.message.contains("нет обязательного раздела «routing»") {
                d.severity = "warning";
            }
        }
    }
    finish(spans.len(), diagnostics, profile, validator_cmd)
}

fn finish(cards: usize, diagnostics: Vec<Diag>, profile: &str, validator_cmd: String) -> DeckResult {
    let errors = diagnostics.iter().filter(|d| d.severity == "error").count();
    let advisory = profile == "kimi";
    let ok = errors == 0;
    let exit = if ok && !advisory {
        0
    } else if ok {
        1
    } else {
        2
    };
    DeckResult {
        cards,
        ok,
        advisory,
        exit,
        diagnostics,
        validator_cmd,
    }
}

