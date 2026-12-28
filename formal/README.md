# Lean proofs of voxtype invariants

The tests show that chosen inputs work. The proofs here show that a property
holds for every input. They cover pure decision logic where a bug would
silently damage the user's text or audio. The test suites stay, and cover
I/O, engines, GPUs and packaging, which a proof cannot reach.

## Layout

Each target has three files under `Formal/<Target>/`:

- `Model.lean`: a Lean copy of the Rust functions listed in `targets.toml`.
- `Spec.lean`: the properties, as `Prop` definitions, each quoting the doc
  comment it formalizes. **Review this file.** It is what is being claimed.
- `Proofs.lean`: proofs of the properties. The Lean kernel checks them, so a
  reviewer only needs to read the statements in `Spec.lean`.

Targets so far:

| Target | Rust | Proven |
|--------|------|--------|
| `Eager` | `src/eager.rs` | cuts stay in their window and read no later audio; boundaries are prefix-stable, strictly increasing and inside the recording; chunks tile with no gap or overlap; the tail starts where the last sent chunk ends; combining results does not depend on arrival order |
| `Revision` | `src/transcribe/sliding_window.rs` | the revision-mode backspace count equals the typed length, so backspacing never deletes text voxtype did not type |

## Running

Install [elan](https://github.com/leanprover/elan), then from this directory:

```bash
./scripts/check-axioms.sh
```

That builds everything and fails if any declaration uses `sorry` or an axiom
beyond Lean's standard three (`propext`, `Classical.choice`, `Quot.sound`), or
if a `Spec` property has no proof. The toolchain is pinned in `lean-toolchain`
and the project uses core Lean only. CI runs the same script in the `lean` job,
which `ci-success` requires.

## When you change a modeled Rust function

Update its model in the same PR, then run the check. If a proof breaks,
either the change broke a promise the code makes (fix the code) or the
promise changed (update `Spec.lean`, and say so in the PR).

## Limits

The proofs are about the models. Until the conformance oracle (phase 2)
compares each model against its Rust function on generated inputs, the link
between them rests on review. Floating-point energies are modeled as
`Float32` but no proof depends on their values, only on the index arithmetic
around them.
