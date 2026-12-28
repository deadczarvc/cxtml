# Integrating cXTML into a parser or renderer

cXTML is the XTML dialect for prompts delivered to models that do not have Kimi K3's reserved tokens.
This note lists the minimum a parser or renderer must do to consume or emit cXTML without turning
quoted text into structure. Normative text: [`spec/SPEC.md`](../spec/SPEC.md) sections 1.6, 1.7 and 1.8.

## Three invariants

1. **Literal regions come first.** At each content position the earliest of `{reserved marker, literal opener}`
   wins. A reserved marker inside a closed CommonMark code span or fenced block is text, not structure.
   Unclosed openers escape nothing. Literal regions exist only in element content, never in tags or attributes.
2. **Escaped spellings round-trip.**
   - Attribute values: readers decode `&#91;`, `&quot;`, `&amp;` in that order; writers escape `&`, then `"`,
     then `[` where it begins a reserved marker. A marker opening bracket inside an attribute value MUST be
     written `&#91;`.
   - Element content outside quotes: readers decode `&#96;`, `&#126;`, `&#38;` in one left-to-right pass;
     quote content is never decoded; `&#91;` stays literal in content.
3. **K3 token mode stays separated.** In token form, structure is carried by control tokens and quoted text by
   text tokens. An encoder MUST emit literal-region content as text tokens, never control tokens. Decoders MUST
   NOT re-interpret marker spellings inside text tokens as control.

## Integration checklist

- Scan each content slice with literal-region awareness before mapping markers to tags or channels; do not use a
  raw string search for a marker opener.
- Keep the profile in the validation call: `kimi`, `delegation`, `message`, `doc`, or `any`.
- Reject a document before delivery to a model without reserved tokens if validation exits `2`; exit `1` is advisory.
- When the input language may be XML or token markup, detect the dialect with the literal-aware detector
  ([`spec/DIALECTS.md`](../spec/DIALECTS.md)) rather than a first-character heuristic.

## Reference tools

- Native validator and codec: `native/cxtml-validate/` (`cxtml-validate`, `cxtml-codec`; Rust, no runtime interpreter).
- Python reference: `validator/validate.py`, `validator/codec.py`, `tools/cxtml_deck.py`.
- Conformance corpus: `corpus/valid/`, `corpus/invalid/` with one `.expect.json` verdict per card.
- Exit-code contract: `0` clean, `1` advisory, `2` malformed.

```sh
cxtml-validate card.xtml --profile delegation --strict
cxtml-validate deck.xml --deck --profile delegation --strict --allow-no-routing
```

## Parser-type notes

| parser shape | what to add |
|---|---|
| plain-character parser (markers are ordinary text) | literal-region scan on content; entity decoding/encoding per 1.6/1.7; validate before delivery |
| token-attributed parser (control tokens are distinct) | keep control-vs-text separation; add literal-region scan only for unattributed/raw-text channels |
| renderer / chat template | emit quote content as text tokens in K3 mode; in plain text mode use code spans/fences for quoted markers and `&#91;` in attribute values |

External implementations observed on 2026-12-28 are token-only XTML (HF `encoding_k3.py`, vLLM Kimi K3
Rust/Python parsers, llm-tokenizer renderer); none implements literal regions or `&#91;` escaping yet.
