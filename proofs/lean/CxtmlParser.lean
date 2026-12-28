/-
cXTML marker-event parser model (Lean 4 core only).

Scope: events are produced by the scanner after literal regions are separated:
  .open tag      complete `[open]tag[sep]` header
  .close tag     complete `[close]tag[sep]` header
  .text          content text outside literal regions
  .literal raw   content inside a closed literal region (raw markers are opaque)
  .sep           stray `[sep]`
  .eom           `[end_of_msg]`

The model is strict-card oriented: text directly inside the root (between sections)
is rejected; preamble text before the root is allowed (warning in the scanner);
text or markup after the root closes is rejected. Literal events never become
structural markers regardless of their raw payload.

What is proven here: state-machine soundness properties of the token-event model.
Byte-level parity with the Python/Rust scanner is covered separately by the
differential conformance evidence (validator 364/364, codec 364/364, deck 548/548).
-/

namespace CxtmlParser

inductive Token where
  | openTag (tag : String)
  | closeTag (tag : String)
  | text
  | literal (raw : String)
  | sep
  | eom
  deriving Repr, DecidableEq

structure State where
  stack : List String
  rootSeen : Bool
  rootTag : Option String
  rootClosed : Bool
  eomSeen : Bool
  failed : Bool
  deriving Repr, DecidableEq

def initial : State :=
  { stack := [], rootSeen := false, rootTag := none, rootClosed := false, eomSeen := false, failed := false }

def errorState (s : State) : State := { s with failed := true }

/-- Text and literal content share the same placement rule; literal payload is opaque. -/
def textStep (s : State) : State :=
  if s.stack.isEmpty && s.rootClosed then errorState s
  else if s.stack.length == 1 then errorState s
  else s

def step (s : State) (t : Token) (maxDepth : Nat := 3) : State :=
  if s.failed || s.eomSeen then errorState s
  else
    match t with
    | .openTag tag =>
      if tag.isEmpty then errorState s
      else if s.rootClosed then errorState s
      else if s.stack.isEmpty && s.rootSeen then errorState s
      else if s.stack.length ≥ maxDepth then errorState s
      else if !s.stack.isEmpty && s.rootTag == some tag then errorState s
      else
        { s with
          stack := tag :: s.stack,
          rootSeen := true,
          rootTag := if s.stack.isEmpty then some tag else s.rootTag }
    | .closeTag tag =>
      match s.stack with
      | [] => errorState s
      | top :: rest =>
        if top == tag then
          { s with stack := rest, rootClosed := rest.isEmpty }
        else errorState s
    | .text => textStep s
    | .literal _ => textStep s
    | .sep => errorState s
    | .eom =>
      if s.stack.isEmpty && s.rootSeen && s.rootClosed then
        { s with eomSeen := true }
      else errorState s

def steps (ts : List Token) (maxDepth : Nat := 3) : State :=
  ts.foldl (fun s t => step s t maxDepth) initial

def accepted (s : State) : Bool :=
  !s.failed && s.rootSeen && s.rootClosed && s.stack.isEmpty

def failed? (s : State) : Bool := s.failed

-- 1. Accepted documents have exactly one closed root, an empty stack and no failure.
theorem accepted_implies_closed_root (s : State) (h : accepted s = true) :
    s.failed = false ∧ s.rootSeen = true ∧ s.rootClosed = true ∧ s.stack = [] := by
  simp [accepted] at h
  rcases h with ⟨⟨⟨hf, hs⟩, hc⟩, hst⟩
  exact ⟨hf, hs, hc, hst⟩

-- 2. A failed state never recovers.
theorem failed_absorbing (s : State) (t : Token) (md : Nat) (h : s.failed = true) :
    (step s t md).failed = true := by
  simp [step, errorState, h]

-- 3. Any token after end-of-message fails.
theorem after_eom_rejected (s : State) (t : Token) (md : Nat) (h : s.eomSeen = true) :
    (step s t md).failed = true := by
  simp [step, errorState, h]

-- 4. A mismatching close tag fails on a live stack.
theorem wrong_close_rejected (s : State) (top : String) (rest : List String) (tag : String) (md : Nat)
    (hf : s.failed = false) (he : s.eomSeen = false)
    (hstack : s.stack = top :: rest) (hne : top ≠ tag) :
    (step s (.closeTag tag) md).failed = true := by
  simp [step, errorState, hf, he, hstack, hne]

-- 5. Opening beyond the depth ceiling fails.
theorem depth_ceiling_rejects (s : State) (tag : String) (md : Nat)
    (hf : s.failed = false) (he : s.eomSeen = false)
    (hnonempty : tag ≠ "") (hclosed : s.rootClosed = false)
    (hne : s.stack ≠ []) (hdepth : s.stack.length ≥ md) :
    (step s (.openTag tag) md).failed = true := by
  have his : s.stack.isEmpty = false := by simp [hne]
  simp [step, errorState, hf, he, hnonempty, hclosed, his, hdepth]

-- 6. A second root from an empty stack after a root was seen fails.
theorem second_root_rejected (s : State) (tag : String) (md : Nat)
    (hf : s.failed = false) (he : s.eomSeen = false)
    (hnonempty : tag ≠ "") (hclosed : s.rootClosed = false)
    (hstack : s.stack.isEmpty = true) (hseen : s.rootSeen = true) :
    (step s (.openTag tag) md).failed = true := by
  simp [step, errorState, hf, he, hnonempty, hclosed, hstack, hseen]

-- 7. Text placed directly between sections of the root is rejected (strict card).
theorem text_between_sections_rejected (s : State) (top : String) (md : Nat)
    (hf : s.failed = false) (he : s.eomSeen = false) (hstack : s.stack = [top]) :
    (step s .text md).failed = true := by
  simp [step, errorState, textStep, hf, he, hstack]

-- 8. A literal event is exactly text: raw marker spellings inside it are never structural.
theorem literal_is_text (s : State) (raw : String) (md : Nat) :
    step s (.literal raw) md = step s .text md := by
  simp [step]

-- 9. A stray separator is always rejected.
theorem stray_sep_rejected (s : State) (md : Nat) (hf : s.failed = false) (he : s.eomSeen = false) :
    (step s .sep md).failed = true := by
  simp [step, errorState, hf, he]

-- 10. End-of-message requires a closed root and an empty stack.
theorem eom_requires_closed_root (s : State) (md : Nat)
    (hf : s.failed = false) (he : s.eomSeen = false)
    (hroot : ¬((s.stack = [] ∧ s.rootSeen = true) ∧ s.rootClosed = true)) :
    (step s .eom md).failed = true := by
  simp [step, errorState, hf, he, hroot]

-- 11. Failure is absorbing across an entire token stream.
theorem steps_failed_absorbing (ts : List Token) (md : Nat) (s : State) (h : s.failed = true) :
    (ts.foldl (fun st t => step st t md) s).failed = true := by
  induction ts generalizing s with
  | nil => exact h
  | cons t rest ih =>
    simp only [List.foldl]
    exact ih (step s t md) (failed_absorbing s t md h)

theorem steps_failed_stays_failed (ts : List Token) (md : Nat) :
    (steps ts md).failed = true → accepted (steps ts md) = false := by
  intro h
  simp [accepted, h]

-- 12. Every token step preserves the depth bound (or fails).
theorem step_preserves_depth_bound (s : State) (t : Token) (md : Nat)
    (h : s.failed = true ∨ s.stack.length ≤ md) :
    (step s t md).failed = true ∨ (step s t md).stack.length ≤ md := by
  by_cases hf : s.failed = true
  · exact Or.inl (failed_absorbing s t md hf)
  · have hf' : s.failed = false := by simpa using hf
    by_cases he : s.eomSeen = true
    · exact Or.inl (by simp [step, errorState, he])
    · have he' : s.eomSeen = false := by simpa using he
      have hd : s.stack.length ≤ md := by
        rcases h with hfail | hlen
        · exact absurd hfail hf
        · exact hlen
      have htext : (step s .text md).failed = true ∨ (step s .text md).stack.length ≤ md := by
        by_cases h1 : (s.stack.isEmpty && s.rootClosed) = true
        · left; simp [step, errorState, textStep, hf', he', h1]
        · by_cases h2 : (s.stack.length == 1) = true
          · left; simp [step, errorState, textStep, hf', he', h1, h2]
          · right; simpa [step, textStep, hf', he', h1, h2] using hd
      cases t with
      | openTag tag =>
        by_cases h1 : tag.isEmpty = true
        · left; simp [step, errorState, hf', he', h1]
        · by_cases h2 : s.rootClosed = true
          · left; simp [step, errorState, hf', he', h1, h2]
          · by_cases h3 : (s.stack.isEmpty && s.rootSeen) = true
            · left; simp [step, errorState, hf', he', h1, h2, h3]
            · by_cases h4 : s.stack.length ≥ md
              · left; simp [step, errorState, hf', he', h1, h2, h3, h4]
              · by_cases h5 : ((!s.stack.isEmpty) && s.rootTag == some tag) = true
                · left; simp [step, errorState, hf', he', h1, h2, h3, h4, h5]
                · right
                  simp [step, hf', he', h1, h2, h3, h4, h5]
                  omega
      | closeTag tag =>
        cases hs : s.stack with
        | nil => left; simp [step, errorState, hf', he', hs]
        | cons top rest =>
          by_cases hm : (top == tag) = true
          · right
            simp [step, hf', he', hs, hm]
            simp [hs] at hd
            omega
          · left; simp [step, errorState, hf', he', hs, hm]
      | text => exact htext
      | literal raw => simpa [literal_is_text s raw md] using htext
      | sep => left; simp [step, errorState, hf', he']
      | eom =>
        by_cases hroot : (s.stack.isEmpty && s.rootSeen && s.rootClosed) = true
        · right; simpa [step, errorState, hf', he', hroot] using hd
        · left; simp [step, errorState, hf', he', hroot]

theorem steps_preserve_depth_bound (ts : List Token) (md : Nat) :
    (steps ts md).failed = true ∨ (steps ts md).stack.length ≤ md := by
  unfold steps
  exact aux ts md initial (Or.inr (by simp [initial]))
where
  aux (ts : List Token) (md : Nat) (s : State)
      (h : s.failed = true ∨ s.stack.length ≤ md) :
      (ts.foldl (fun st t => step st t md) s).failed = true ∨
      (ts.foldl (fun st t => step st t md) s).stack.length ≤ md := by
    induction ts generalizing s with
    | nil => exact h
    | cons t rest ih =>
      simp only [List.foldl]
      exact ih (step s t md) (step_preserves_depth_bound s t md h)

-- 13. Accepted streams respect the depth ceiling.
theorem accepted_depth_bound (ts : List Token) (md : Nat) (h : accepted (steps ts md) = true) :
    (steps ts md).stack.length ≤ md := by
  have hv := steps_preserve_depth_bound ts md
  rcases hv with hf | hd
  · have hnf := (accepted_implies_closed_root (steps ts md) h).1
    simp [hf] at hnf
  · exact hd

-- Executable witnesses and negative controls.
def validCard : List Token :=
  [.openTag "task", .openTag "mission", .literal "raw [close]task[sep]", .closeTag "mission", .closeTag "task"]

example : accepted (steps validCard) = true := by decide
example : failed? (steps [.openTag "task", .openTag "a", .openTag "b", .openTag "c"]) = true := by decide
example : failed? (steps [.openTag "task", .closeTag "other", .closeTag "task"]) = true := by decide
example : failed? (steps [.openTag "task", .closeTag "task", .openTag "other", .closeTag "other"]) = true := by decide
example : failed? (steps [.openTag "task", .closeTag "task", .eom, .text]) = true := by decide
example : failed? (steps [.openTag "task", .openTag "m", .sep]) = true := by decide
example : failed? (steps [.openTag "task", .text]) = true := by decide

#print axioms accepted_implies_closed_root
#print axioms failed_absorbing
#print axioms after_eom_rejected
#print axioms wrong_close_rejected
#print axioms depth_ceiling_rejects
#print axioms second_root_rejected
#print axioms text_between_sections_rejected
#print axioms literal_is_text
#print axioms stray_sep_rejected
#print axioms eom_requires_closed_root
#print axioms steps_failed_absorbing
#print axioms steps_failed_stays_failed
#print axioms step_preserves_depth_bound
#print axioms steps_preserve_depth_bound
#print axioms accepted_depth_bound

end CxtmlParser
