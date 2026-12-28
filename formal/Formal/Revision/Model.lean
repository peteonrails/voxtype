/-!
# Revision mode typing: model

A Lean copy of `typed_len_from` and `format_typed` in
`src/transcribe/sliding_window.rs`. Revision mode backspaces the first
function's count and types the second function's string, so they must agree.
`String.length` counts Unicode scalar values, like Rust's `chars().count()`.
-/

namespace Formal.Revision

/-- `words[from_idx..].join(" ")`. -/
def tail (words : List String) (fromIdx : Nat) : String :=
  " ".intercalate (words.drop fromIdx)

/-- A separating space was typed before `words[from_idx]` whenever there is
anything before it: an earlier word, or context the caller reports. -/
def leadingSpace (fromIdx : Nat) (hasPrefix : Bool) : Bool :=
  fromIdx > 0 || hasPrefix

/-- `typed_len_from(words, from_idx, has_prefix)`. -/
def typedLenFrom (words : List String) (fromIdx : Nat) (hasPrefix : Bool) : Nat :=
  if words.length ≤ fromIdx then 0
  else (tail words fromIdx).length + (if leadingSpace fromIdx hasPrefix then 1 else 0)

/-- `format_typed(words, from_idx, has_prefix)`. -/
def formatTyped (words : List String) (fromIdx : Nat) (hasPrefix : Bool) : String :=
  if words.length ≤ fromIdx then ""
  else if leadingSpace fromIdx hasPrefix then " " ++ tail words fromIdx
  else tail words fromIdx

end Formal.Revision
