# Formal models and checked evidence

Two model layers are published with cXTML:

- **Lean 4** — token-event parser model and structural/routing properties. Checked with Lean 4 core;
  every theorem depends only on standard axioms (`propext`, `Classical.choice`, `Quot.sound`), no
  `sorryAx`. Files: [`lean/CxtmlModel.lean`](lean/CxtmlModel.lean) (original structural/routing model) and
  [`lean/CxtmlParser.lean`](lean/CxtmlParser.lean) (token-event parser model with literal events).
- **Rattle** — parser admission predicates over the same event model. Positive crate `cxtml_parser`
  passes `contracts`, `theorem` and `typing`; negative control `neg_cxtml_parser` has a false spec
  (opening allowed after root close) and its `theorem` check fails with a counterexample while
  `contracts` still passes. Files under [`rattle/`](rattle/). The Rattle toolchain itself is not bundled.

## What the Lean parser model proves (`lean/CxtmlParser.lean`)

The model consumes scanner events: complete open/close headers, content text, literal regions, stray
separators and end-of-message. Strict-card placement is modelled: text directly inside the root is
rejected; preamble text is allowed; text after root close is rejected; literal payload is opaque.

| theorem | property |
|---|---|
| `accepted_implies_closed_root` | accepted state has no failure, root seen and closed, empty stack |
| `failed_absorbing`, `steps_failed_absorbing` | failure is permanent across tokens and token streams |
| `after_eom_rejected` | any token after end-of-message fails |
| `wrong_close_rejected` | close tag mismatch on a live stack fails |
| `depth_ceiling_rejects` | opening at or beyond the depth ceiling fails |
| `second_root_rejected` | opening from an empty stack after a root was seen fails |
| `text_between_sections_rejected` | text directly in the root fails in strict-card mode |
| `literal_is_text` | a literal event behaves exactly as text; raw markers inside are never structural |
| `stray_sep_rejected` | a stray separator fails |
| `eom_requires_closed_root` | end-of-message requires a closed root and empty stack |
| `steps_failed_stays_failed` | a failed stream cannot be accepted |
| `step_preserves_depth_bound`, `steps_preserve_depth_bound`, `accepted_depth_bound` | non-failed states stay within the depth ceiling |

Executable witnesses in the file include valid cards, depth overflow, mismatched close, second root,
token after EOM, stray separator, root-level text and a literal containing `[close]task[sep]`.

## Scope boundary

The Lean/Rattle models prove properties of the **token-event model**, not byte-for-byte equivalence of
the Python/Rust regex scanners. Implementation parity is checked by conformance differentials:
validator 364 runs (base and `--strict`), codec 364 runs (text and K3), deck mode 548 runs, and
`--log` 30 decks, all with zero mismatches; the conformance corpus and differential harness are in
`tests/` and `native/cxtml-validate/`.

## Check commands

```sh
lean proofs/lean/CxtmlParser.lean
python tools/sync_validator.py
python tools/render_spec.py --check
python -m unittest discover tests -q
python tools/sanitize_scan.py
```

File hashes at publication (`v1.2.0`):

- `proofs/lean/CxtmlModel.lean` sha256 `112fb2853fe8781ce3cbe6d536b4a753b0e2650bd85474a8d91f538ae7cc816d`
- `proofs/lean/CxtmlParser.lean` sha256 `fffe0d3fb57436df7a3c9bf486734100cec344e29ec7911a0f14722ae080b527`
