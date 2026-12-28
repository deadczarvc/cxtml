//! cxtml-validate — native cXTML/1.0 validator (E01: no interpreter at runtime).
//!
//! CLI mirrors deadczarvc/cxtml validator/validate.py:
//!   cxtml-validate <file|-> [--profile delegation|kimi|message|doc|any]
//!                  [--strict] [--allow-no-routing]
//! rc: 0 valid; 1 advisory (kimi/any, or strict dictionary warnings); 2 invalid/usage.
//! The Python engine stays the reference for differential conformance.

use cxtml_validate::{deck, man, validate};
use serde_json::json;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::process::ExitCode;

const PROFILES: &[&str] = &["delegation", "kimi", "message", "doc", "any"];
const DECK_PROFILES: &[&str] = &["delegation", "kimi", "message", "doc"];

fn usage() -> &'static str {
    "usage: cxtml-validate <file|-> [--profile delegation|kimi|message|doc|any] [--strict] [--allow-no-routing] [--deck]"
}

fn print_man(profile: Option<&str>, tag: Option<&str>) -> ExitCode {
    match tag {
        None => {
            println!("{}", man::index(profile));
            ExitCode::SUCCESS
        }
        Some(tag) => {
            let found = man::articles(Some(tag), profile);
            if found.is_empty() {
                let mut known: Vec<&str> = man::articles(None, profile).iter().map(|m| m.tag).collect();
                known.sort();
                known.dedup();
                let suffix = match profile {
                    Some(p) => format!(" в профиле {}", p),
                    None => String::new(),
                };
                eprintln!(
                    "ОШИБКА: статьи «{}» нет{} — есть: {}",
                    tag,
                    suffix,
                    known.join(", ")
                );
                ExitCode::from(2)
            } else {
                let bodies: Vec<String> = found.iter().map(|m| man::render(m)).collect();
                println!("{}", bodies.join("\n\n"));
                ExitCode::SUCCESS
            }
        }
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut source: Option<String> = None;
    let mut profile_arg: Option<String> = None;
    let mut strict = false;
    let mut allow_no_routing = false;
    let mut deck_mode = false;
    let mut log_path: Option<String> = None;
    let mut man: Option<Option<String>> = None;
    let mut i = 0usize;
    while i < argv.len() {
        match argv[i].as_str() {
            "--profile" => {
                match argv.get(i + 1) {
                    Some(p) if PROFILES.contains(&p.as_str()) => profile_arg = Some(p.clone()),
                    Some(p) => {
                        eprintln!("cxtml-validate: неизвестный профиль '{p}'");
                        return ExitCode::from(2);
                    }
                    None => {
                        eprintln!("cxtml-validate: --profile требует значение");
                        return ExitCode::from(2);
                    }
                }
                i += 1;
            }
            "--strict" => strict = true,
            "--allow-no-routing" => allow_no_routing = true,
            "--deck" => deck_mode = true,
            "--log" => match argv.get(i + 1) {
                Some(p) => {
                    log_path = Some(p.clone());
                    i += 1;
                }
                None => {
                    eprintln!("cxtml-validate: --log требует значение");
                    return ExitCode::from(2);
                }
            },
            "--man" => {
                if let Some(next) = argv.get(i + 1) {
                    if !next.starts_with("--") {
                        man = Some(Some(next.clone()));
                        i += 1;
                    } else {
                        man = Some(None);
                    }
                } else {
                    man = Some(None);
                }
            }
            "--help" | "-h" => {
                println!("{}", usage());
                return ExitCode::SUCCESS;
            }
            other => {
                if other.starts_with("--") {
                    eprintln!("cxtml-validate: неизвестный аргумент '{other}'");
                    return ExitCode::from(2);
                }
                if source.is_some() {
                    eprintln!("cxtml-validate: лишний аргумент '{other}'");
                    return ExitCode::from(2);
                }
                source = Some(other.to_string());
            }
        }
        i += 1;
    }
    if let Some(tag) = man {
        if source.is_some() {
            eprintln!("cxtml-validate: файл (или - для stdin) и --man нельзя использовать вместе");
            return ExitCode::from(2);
        }
        return print_man(profile_arg.as_deref(), tag.as_deref());
    }
    let Some(source) = source else {
        eprintln!("{}", usage());
        return ExitCode::from(2);
    };
    let profile = profile_arg.unwrap_or_else(|| "delegation".to_string());

    let text = if source == "-" {
        let mut buf = Vec::new();
        match std::io::stdin().read_to_end(&mut buf) {
            Ok(_) => match String::from_utf8(buf) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!(
                        "ОШИБКА: stdin не читается как UTF-8 (байт {}) — это про кодировку файла, а не про разметку внутри него",
                        e.utf8_error().valid_up_to()
                    );
                    return ExitCode::from(2);
                }
            },
            Err(e) => {
                eprintln!("ОШИБКА: stdin не читается: {e}");
                return ExitCode::from(2);
            }
        }
    } else {
        match std::fs::read(&source) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!(
                        "ОШИБКА: {} не читается как UTF-8 (байт {}) — это про кодировку файла, а не про разметку внутри него",
                        source,
                        e.utf8_error().valid_up_to()
                    );
                    return ExitCode::from(2);
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("ОШИБКА: файла нет: {}", source);
                return ExitCode::from(2);
            }
            Err(e) => {
                eprintln!("ОШИБКА: файл не читается: {}: {}", source, e);
                return ExitCode::from(2);
            }
        }
    };

    // Python Path.read_text/TextIOWrapper uses universal newlines: CRLF and lone CR become LF.
    let text = text.replace("\r\n", "\n").replace('\r', "\n");

    if deck_mode {
        if !DECK_PROFILES.contains(&profile.as_str()) {
            eprintln!("error: cxtml engine unavailable: unknown cXTML profile {}", profile);
            return ExitCode::from(2);
        }
        let res = deck::validate_deck(&text, strict, allow_no_routing, &profile);
        let errors = res.diagnostics.iter().filter(|d| d.severity == "error").count();
        let warnings = res
            .diagnostics
            .iter()
            .filter(|d| d.severity == "warning")
            .count();
        for d in &res.diagnostics {
            eprintln!("{} {}: {}", d.severity.to_uppercase(), d.code, d.message);
        }
        println!(
            "{} cards | ok={} | errors={} warnings={}",
            res.cards, res.ok, errors, warnings
        );
        if res.advisory {
            println!("advisory: profile kimi checks the original K3 format, not a delegation card");
        }
        if let Some(lp) = &log_path {
            let diag_json = |d: &deck::Diag| {
                json!({"severity": d.severity, "code": d.code, "message": d.message})
            };
            let all: Vec<_> = res.diagnostics.iter().map(diag_json).collect();
            let errs: Vec<_> = res
                .diagnostics
                .iter()
                .filter(|d| d.severity == "error")
                .map(diag_json)
                .collect();
            let warns: Vec<_> = res
                .diagnostics
                .iter()
                .filter(|d| d.severity == "warning")
                .map(diag_json)
                .collect();
            let record = json!({
                "profile": profile,
                "strict": strict,
                "cards": res.cards,
                "ok": res.ok,
                "advisory": res.advisory,
                "exit": res.exit,
                "errors": errs,
                "warnings": warns,
                "diagnostics": all,
                "validator_cmd": res.validator_cmd,
            });
            let write_res = OpenOptions::new()
                .create(true)
                .append(true)
                .open(lp)
                .and_then(|mut f| writeln!(f, "{}", record));
            if let Err(e) = write_res {
                eprintln!("cxtml-validate: log write error: {}", e);
                return ExitCode::from(2);
            }
        }
        return ExitCode::from(if res.ok { 0 } else { 1 });
    }

    let outcome = validate::validate_text(&text, &profile, strict, allow_no_routing);
    print!("{}", outcome.stdout);
    if !outcome.stderr.is_empty() {
        eprint!("{}", outcome.stderr);
    }
    ExitCode::from(outcome.rc as u8)
}
