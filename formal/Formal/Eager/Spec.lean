import Formal.Eager.Model

/-!
# Eager chunking: specification

The properties `src/eager.rs` promises, stated over the model. Read these to
review the verification; `Proofs.lean` proves them and the kernel checks the
proofs. Each property quotes the promise it formalizes.
-/

namespace Formal.Eager.Spec
open Formal.Eager

/-- `quietest_cut`: the cut lands inside the window it searches. -/
def CutInWindow : Prop :=
  ∀ (audio : List Float32) (lo hi : Nat), lo ≤ hi →
    lo ≤ quietestCut audio lo hi ∧ quietestCut audio lo hi ≤ hi

/-- "A boundary depends only on the audio before it": a cut reads nothing at
or after `hi`. -/
def CutIsLocal : Prop :=
  ∀ (a b : List Float32) (lo hi : Nat), a.take hi = b.take hi →
    quietestCut a lo hi = quietestCut b lo hi

/-- "The result for a shorter prefix of the same recording is always a prefix
of the result for the longer one. That lets the daemon recompute boundaries
on every poll and trust that chunks it already sent keep the same bounds." -/
def PrefixStable (cfg : Cfg) : Prop :=
  ∀ (a b : List Float32), a <+: b → chunkBoundaries cfg a <+: chunkBoundaries cfg b

/-- Strictly increasing from `start`. -/
def IncreasingFrom : Nat → List Nat → Prop
  | _, [] => True
  | s, b :: bs => s < b ∧ IncreasingFrom b bs

/-- "Chunks are contiguous and never overlap", and none is empty: the
boundaries strictly increase from 0. -/
def BoundariesIncrease (cfg : Cfg) : Prop :=
  ∀ audio : List Float32, IncreasingFrom 0 (chunkBoundaries cfg audio)

/-- Every chunk lies inside the recording, so `audio[start..end]` never
panics. -/
def BoundariesInRecording (cfg : Cfg) : Prop :=
  ∀ (audio : List Float32), ∀ b ∈ chunkBoundaries cfg audio, b ≤ audio.length

/-- `chunk_range`: chunk `k + 1` starts exactly where chunk `k` ends, and every
complete chunk is non-empty. -/
def RangesTile (cfg : Cfg) : Prop :=
  ∀ (audio : List Float32) (k : Nat),
    let bs := chunkBoundaries cfg audio
    (∀ s e, chunkRange bs k = some (s, e) → s < e) ∧
    (∀ s e s' e', chunkRange bs k = some (s, e) → chunkRange bs (k + 1) = some (s', e') →
      e = s')

/-- `tail_start`: before anything is sent the tail is the whole recording,
and after chunk `n` is sent the tail starts exactly where chunk `n` ends, so
no sample is transcribed twice or skipped. -/
def TailFollowsSent (cfg : Cfg) : Prop :=
  ∀ (audio : List Float32),
    let bs := chunkBoundaries cfg audio
    tailStart bs 0 = 0 ∧
    ∀ (n s e : Nat), chunkRange bs n = some (s, e) → tailStart bs (n + 1) = e

/-- `combine_chunk_results` takes "results (may be in any order)": when chunk
indices are distinct, as the daemon assigns them, the arrival order does not
change the combined text, whatever the text processing after the sort. -/
def CombineOrderIndependent : Prop :=
  ∀ (finish : List String → String) (rs rs' : List ChunkResult),
    (rs.map (·.index)).Nodup → rs.Perm rs' → combineWith finish rs = combineWith finish rs'

end Formal.Eager.Spec
