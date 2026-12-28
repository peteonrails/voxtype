#!/usr/bin/env bash
# Build the Lean proofs, then fail on `sorry`, extra axioms, or an unproven
# Spec property. Run from anywhere; CI runs it in the `lean` job.
set -euo pipefail
cd "$(dirname "$0")/.."
lake build
lake env lean scripts/CheckAxioms.lean
