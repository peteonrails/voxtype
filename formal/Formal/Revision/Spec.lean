import Formal.Revision.Model

/-!
# Revision mode typing: specification

The module doc of `sliding_window.rs` names the risk: "a wrong backspace count
doesn't just look bad, it can delete characters that were never ours to begin
with". These properties rule that out for the two helpers.
-/

namespace Formal.Revision.Spec
open Formal.Revision

/-- The backspace count is exactly the number of characters typed. -/
def BackspaceMatchesTyped : Prop :=
  ∀ (words : List String) (fromIdx : Nat) (hasPrefix : Bool),
    typedLenFrom words fromIdx hasPrefix = (formatTyped words fromIdx hasPrefix).length

/-- Typing the tail after any existing text and then backspacing
`typed_len_from` characters leaves exactly the existing text. -/
def BackspaceRestores : Prop :=
  ∀ (before : List Char) (words : List String) (fromIdx : Nat) (hasPrefix : Bool),
    let screen := before ++ (formatTyped words fromIdx hasPrefix).toList
    screen.take (screen.length - typedLenFrom words fromIdx hasPrefix) = before

end Formal.Revision.Spec
