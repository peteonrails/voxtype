import Formal.Revision.Spec

/-! # Revision mode typing: proofs of `Formal.Revision.Spec` -/

namespace Formal.Revision.Proofs
open Formal.Revision Formal.Revision.Spec

theorem backspaceMatchesTyped : BackspaceMatchesTyped := by
  intro words fromIdx hasPrefix
  have hsp : (" " : String).length = 1 := by decide
  unfold typedLenFrom formatTyped
  split
  · simp
  · split <;> simp_all [String.length_append] <;> omega

theorem backspaceRestores : BackspaceRestores := by
  intro before words fromIdx hasPrefix
  simp only
  rw [backspaceMatchesTyped]
  simp [String.length]

end Formal.Revision.Proofs
