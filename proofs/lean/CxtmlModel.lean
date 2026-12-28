/-
cXTML structural/routing model, Lean 4 core only.

Scope: abstract tokens already separated from literal regions by the scanner.
This proves properties of the model, NOT byte-for-byte Python/Rust parser parity.
The state tracks rootSeen, rootClosed, header, and the open-element stack.
-/

namespace CxtmlModel

inductive Token where
  | text
  | sep
  | open (tag : String)
  | close (tag : String)
  | eom
  deriving Repr, DecidableEq

structure State where
  rootSeen : Bool
  rootClosed : Bool
  header : Bool
  stack : List String
  eomSeen : Bool
  deriving Repr, DecidableEq

def initial : State := ⟨false, false, false, [], false⟩
def failed : State := ⟨true, false, false, ["<error>"], false⟩

def validHeader (s : State) : Bool := s.header && !s.eomSeen

def openElement (s : State) (tag : String) (maxDepth : Nat) : State :=
  if !validHeader s || tag.isEmpty || s.rootClosed || s.stack.length ≥ maxDepth then failed
  else if s.stack.isEmpty && s.rootSeen then failed
  else { s with rootSeen := true, header := false, stack := tag :: s.stack }

def closeElement (s : State) (tag : String) : State :=
  if !validHeader s then failed
  else match s.stack with
    | [] => failed
    | top :: rest =>
      if top == tag then
        { s with header := false, stack := rest, rootClosed := rest.isEmpty }
      else failed

def step (s : State) (t : Token) (maxDepth : Nat := 3) : State :=
  if s.eomSeen then failed
  else match t with
    | .text =>
      if s.header then failed else s
    | .sep =>
      if s.header then { s with header := false }
      else if s.stack.isEmpty then failed else { s with header := true }
    | .open tag =>
      if s.header then failed else openElement { s with header := true } tag maxDepth
    | .close tag =>
      if s.header then failed else closeElement { s with header := true } tag
    | .eom =>
      if s.header || !s.rootSeen || !s.rootClosed || !s.stack.isEmpty then failed
      else { s with eomSeen := true }

def steps (ts : List Token) (maxDepth : Nat := 3) : State :=
  ts.foldl (fun s t => step s t maxDepth) initial

def accepted (s : State) : Bool :=
  s.rootSeen && s.rootClosed && !s.header && s.stack.isEmpty

def failed? (s : State) : Bool := s.stack == ["<error>"]

-- A valid document has exactly one root, no unclosed element, and no pending header.
theorem accepted_implies_one_closed_root (s : State) (h : accepted s = true) :
    s.rootSeen = true ∧ s.rootClosed = true ∧ s.header = false ∧ s.stack = [] := by
  have hs : s.rootSeen = true := by
    have := h
    simp [accepted] at this
    exact this.1.1.1
  have hc : s.rootClosed = true := by
    have := h
    simp [accepted] at this
    exact this.1.1.2
  have hh : s.header = false := by
    have := h
    simp [accepted] at this
    exact this.1.2
  have he : s.stack = [] := by
    have := h
    simp [accepted] at this
    exact this.2
  exact ⟨hs, hc, hh, he⟩

-- An open beyond the configured ceiling is rejected.
theorem depth_ceiling_rejects (s : State) (tag : String)
    (hvalid : validHeader s = true) (hnonempty : tag ≠ "")
    (hroot : s.rootClosed = false) (hdepth : s.stack.length ≥ 3) :
    openElement s tag 3 = failed := by
  simp [openElement, hvalid, hnonempty, hroot, hdepth]

-- A close with the wrong name is rejected, even if it is a known tag.
theorem wrong_close_rejected (s : State) (openTag closeTag : String) (rest : List String)
    (hvalid : validHeader s = true) (hne : openTag ≠ closeTag)
    (hstack : s.stack = openTag :: rest) :
    closeElement s closeTag = failed := by
  simp [closeElement, hvalid, hstack, hne]

-- A second root after the first root is closed cannot be accepted.
theorem second_root_rejected (s : State) (tag : String)
    (hvalid : validHeader s = true) (hnonempty : tag ≠ "")
    (hclosed : s.rootClosed = true) :
    openElement s tag 3 = failed := by
  simp [openElement, hvalid, hnonempty, hclosed]

-- EOM is legal only after the root is closed; another token after EOM is illegal.
theorem marker_after_eom_rejected (s : State) (t : Token)
    (heom : s.eomSeen = true) : step s t = failed := by
  simp [step, heom]

-- Closed routing enums, represented by their numeric native projection.
def routingEnumsOk (phase risk scope contract failure : Nat) : Bool :=
  phase < 5 && risk < 4 && scope < 3 && contract < 3 && failure < 3

theorem routing_enums_closed (p r s c f : Nat) (h : routingEnumsOk p r s c f = true) :
    p < 5 ∧ r < 4 ∧ s < 3 ∧ c < 3 ∧ f < 3 := by
  simp [routingEnumsOk] at h
  rcases h with ⟨⟨⟨⟨hp, hr⟩, hs⟩, hc⟩, hf⟩
  exact ⟨hp, hr, hs, hc, hf⟩

-- Quality failure has ID 1 and requires a present previous tier.
def qualityFailureHasTier (failure : Nat) (hasTier : Bool) : Bool :=
  failure != 1 || hasTier

theorem quality_requires_tier (hasTier : Bool)
    (h : qualityFailureHasTier 1 hasTier = true) : hasTier = true := by
  simpa [qualityFailureHasTier] using h

-- Executable witnesses, including negative controls.
def validTokens : List Token :=
  [.open "task", .text, .open "mission", .text, .close "mission", .close "task"]

example : accepted (steps validTokens) = true := rfl
example : failed? (steps [.open "task", .open "a", .open "b", .open "c"]) = true := rfl
example : failed? (steps [.open "task", .close "other", .close "task"]) = true := rfl
example : failed? (steps [.open "task", .close "task", .open "other", .close "other"]) = true := rfl
example : failed? (steps [.open "task", .close "task", .eom, .text]) = true := rfl
example : routingEnumsOk 4 3 2 2 2 = true := rfl
example : routingEnumsOk 5 0 0 0 0 = false := rfl
example : qualityFailureHasTier 1 false = false := rfl

#print axioms accepted_implies_one_closed_root
#print axioms depth_ceiling_rejects
#print axioms wrong_close_rejected
#print axioms second_root_rejected
#print axioms marker_after_eom_rejected
#print axioms routing_enums_closed
#print axioms quality_requires_tier

end CxtmlModel
