import Formal
import Lean

/-!
Fails (non-zero exit) unless every `Formal.*` declaration rests only on
Lean's three standard axioms (no `sorry`, no `axiom` of our own), and every
property in a `Spec` namespace is either proven by a theorem in `Proofs` or
used as a helper by another property.

Run with `lake env lean scripts/CheckAxioms.lean` from `formal/`.
-/

open Lean Elab Command

private def allowedAxioms : List Name := [``propext, ``Classical.choice, ``Quot.sound]

private def inNamespace (part : String) (n : Name) : Bool :=
  n.components.any (· == Name.mkSimple part)

/-- The head constant of a theorem's conclusion, under its `∀` binders. -/
private partial def conclusionHead : Expr → Option Name
  | .forallE _ _ body _ => conclusionHead body
  | e => e.getAppFn.constName?

run_cmd do
  let env ← getEnv
  let ours := env.constants.toList.filter fun (n, _) =>
    (`Formal).isPrefixOf n && !n.isInternalDetail
  let mut failures : Array String := #[]
  for (n, _) in ours do
    for ax in ← collectAxioms n do
      unless allowedAxioms.contains ax do
        failures := failures.push s!"{n} depends on axiom {ax}"
  let specs := ours.filterMap fun (n, ci) =>
    if inNamespace "Spec" n && ci matches .defnInfo _ then some (n, ci) else none
  let proven : NameSet := ours.foldl (init := {}) fun acc (n, ci) =>
    match ci with
    | .thmInfo v =>
      if inNamespace "Proofs" n then
        match conclusionHead v.type with
        | some h => acc.insert h
        | none => acc
      else acc
    | _ => acc
  let helpers : NameSet := specs.foldl (init := {}) fun acc (_, ci) =>
    ci.getUsedConstantsAsSet.foldl (init := acc) fun acc c => acc.insert c
  for (n, _) in specs do
    unless proven.contains n || helpers.contains n do
      failures := failures.push s!"{n} is stated in a Spec but no Proofs theorem proves it"
  let theorems := (ours.filter fun (n, ci) => inNamespace "Proofs" n && ci matches .thmInfo _).length
  if theorems == 0 || specs.isEmpty then
    failures := failures.push "found no Spec properties or Proofs theorems; is `import Formal` empty?"
  if failures.isEmpty then
    logInfo m!"check-axioms: {specs.length} Spec properties, {theorems} theorems, {ours.length} declarations, standard axioms only"
  else
    throwError String.intercalate "\n" failures.toList
