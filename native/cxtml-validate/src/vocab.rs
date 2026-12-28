//! Vocabulary of cXTML/1.0 profiles, ported from deadczarvc/cxtml validator/vocab.py
//! at commit 38570d199364738d3316bff6dbcf5a28bb534519 (card-format/v1).
//!
//! Single source in upstream is vocab.py; this file is a native projection and is
//! expected to stay byte-equivalent in behavior with the Python engine.

pub const CORE: &[&str] = &[
    "task",
    "mission",
    "invariants",
    "source-of-truth",
    "acceptance",
    "write-scope",
    "stop-conditions",
    "report-path",
];

pub const OPTIONAL: &[&str] = &[
    "role",
    "context",
    "input",
    "constraints",
    "forbid",
    "require",
    "response-format",
    "queries",
    "q",
    "targets",
    "t",
    "steps",
    "step",
    "note",
    "handoff",
    "budget",
    "routing",
    "prior",
    "channel",
    "deviation",
    "counter-example",
    "escalate",
    "peer",
    "sync",
    "depends-on",
    "evidence",
    "timebox",
];

pub const V2: &[&str] = &[
    "loop-class",
    "capability-requirements",
    "context-budget",
    "report-schema",
    "seed-policy",
];

pub const KIMI: &[&str] = &["message", "think", "response", "tools", "call", "argument"];

pub const MSG_SECTIONS: &[&str] = &["subject", "body", "evidence", "needs", "until"];
pub const MSG_ATTRS: &[&str] = &["role", "id", "from", "to", "type", "re"];
pub const MSG_OPTIONAL_ATTRS: &[&str] = &["tool", "index"];
pub const MSG_TYPES: &[&str] = &[
    "REQ", "ACK", "NACK", "INFO", "CLAIM", "CONFLICT", "HANDOFF", "ESCALATE",
];
pub const MSG_UNTIL_REQUIRED: &[&str] = &["REQ", "CLAIM", "CONFLICT"];
pub const MSG_NEEDS_NONE_OK: &[&str] = &["INFO", "ACK"];
pub const MSG_RE_REQUIRED: &[&str] = &["ACK", "NACK"];
pub const MSG_CLOSING_TYPES: &[&str] = &["ACK", "NACK", "HANDOFF"];
pub const MSG_CALL_TYPES: &[&str] = &["REQ", "CLAIM", "CONFLICT"];
pub const MSG_CALL_ATTRS: &[&str] = &["tool", "index"];
pub const MSG_ARG_ATTRS: &[&str] = &["key", "type"];

pub const DOC_ROOTS: &[&str] = &["doc", "handoff", "task"];
pub const DOC_ELEMENTS: &[&str] = &[
    "done-this-wave",
    "evidence",
    "git-blocker",
    "invariants",
    "item",
    "items",
    "mission",
    "next-action",
    "note",
    "peers",
    "remaining",
    "section",
    "status",
    "step",
    "steps",
    "t",
    "targets",
    "track-dir",
    "verify",
];

pub const LOOP_CLASSES: &[&str] = &["one-shot", "continuable", "ralph-round"];
pub const CAPABILITY_KEYS: &[&str] = &["terminal", "vision", "reasoning", "long-context", "mechanical"];
pub const CONTEXT_BUDGET_KEYS: &[&str] = &["max-input-tokens", "report-inline-max"];
pub const SEED_POLICIES: &[&str] = &["none", "context-inline"];
pub const VERDICT_MARKER: &str = "VERDICT";

pub const ROUTING_FIELDS: &[&str] = &[
    "phase",
    "role",
    "risk",
    "scope",
    "contract",
    "evidence",
    "acceptance",
    "localized",
    "mechanical",
    "failure",
    "previous_tier",
    "escalations",
    "specialist",
];
pub const ROUTING_OPTIONAL: &[&str] = &["requirements"];
pub const PHASES: &[&str] = &["collect", "diagnose", "implement", "verify", "arbitrate"];
pub const RISKS: &[&str] = &["low", "elevated", "critical", "unknown"];
pub const SCOPES: &[&str] = &["local", "cross_system", "unknown"];
pub const CONTRACTS: &[&str] = &["clear", "ambiguous", "unknown"];
pub const FAILURES: &[&str] = &["none", "quality", "infrastructure"];
pub const TIERS: &[&str] = &["luna", "terra", "sol", "astra"];

/// tag -> reason printed when the section is missing (vocab.MANDATORY).
pub const MANDATORY: &[(&str, &str)] = &[
    ("task", "корень: без него это не карточка"),
    ("mission", "единственная задача; без неё делегат выберет её сам"),
    ("invariants", "что обязано остаться правдой; голая цель решается занулением"),
    ("source-of-truth", "факты и пути; без них «не нашёл» неотличимо от «не искал»"),
    ("acceptance", "команда приёмки; единственное место, где отчёт опровержим"),
    ("write-scope", "границы записи; делает «не тронул» проверяемым"),
    ("stop-conditions", "когда доложить, а не дожимать любой ценой"),
    ("report-path", "куда класть результат"),
];

pub fn mandatory_reason(tag: &str) -> Option<&'static str> {
    MANDATORY.iter().find(|(t, _)| *t == tag).map(|(_, r)| *r)
}

pub fn is_mandatory(tag: &str) -> bool {
    MANDATORY.iter().any(|(t, _)| *t == tag)
}
