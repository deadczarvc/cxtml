//! cxtml-codec — native cXTML codec CLI (text form -> canonical text or K3 segments).
//!
//! Mirrors validator/codec.py: `cxtml-codec <file> [text|k3]`, rc 2 on parse/IO error.

use cxtml_validate::codec;
use std::process::ExitCode;

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.is_empty() {
        eprintln!("usage: cxtml-codec <file> [text|k3]");
        return ExitCode::from(2);
    }
    let path = &argv[0];
    let target = argv.get(1).map(|s| s.as_str()).unwrap_or("text");
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("codec: {}: {}", path, e);
            return ExitCode::from(2);
        }
    };
    let text = match String::from_utf8(bytes) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("codec: {} is not UTF-8: {}", path, e);
            return ExitCode::from(2);
        }
    };
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let doc = match codec::parse_text(&text) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("codec: {}", e);
            return ExitCode::from(2);
        }
    };
    match codec::render(&doc, target) {
        Ok(codec::Rendered::Text(s)) => {
            println!("{}", s);
            ExitCode::SUCCESS
        }
        Ok(codec::Rendered::K3(segs)) => {
            let joined: Vec<String> = segs.iter().map(codec::py_segment_repr).collect();
            println!("{}", joined.join("\n"));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("codec: {}", e);
            ExitCode::from(2)
        }
    }
}
