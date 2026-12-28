/-!
# Eager chunking: model

A Lean copy of the pure logic in `src/eager.rs`. Each definition names the
Rust function it mirrors. Audio samples are `Float32`, like Rust's `f32`, so
the same definitions can later serve as an executable conformance oracle.
-/

namespace Formal.Eager

/-- `FRAME_SAMPLES`: energy frames are 20 ms at 16 kHz. -/
def FRAME : Nat := 320

/-- `QUIET_SPAN_FRAMES`: a cut sits in a quiet stretch of 6 frames (120 ms). -/
def SPAN : Nat := 6

/-- Start of every full frame in `lo..hi`, stepping by `FRAME`.
Mirrors `(lo..hi.saturating_sub(FRAME_SAMPLES - 1)).step_by(FRAME_SAMPLES)`
in `frame_energies`: a start `s` is kept exactly when `s + FRAME ≤ hi`. -/
def frameStarts (lo hi : Nat) : List Nat :=
  if lo + FRAME ≤ hi then lo :: frameStarts (lo + FRAME) hi else []
termination_by hi - lo
decreasing_by simp [FRAME] at *; omega

/-- Mean square of `audio[s..s + FRAME]` (`frame_energies`). -/
def frameEnergy (audio : List Float32) (s : Nat) : Float32 :=
  (((audio.drop s).take FRAME).map (fun x => x * x)).foldl (· + ·) 0 / 320

/-- Sum of `es[i..i + span]` (the inner sum in `quietest_cut`). -/
def windowSum (es : List Float32) (i span : Nat) : Float32 :=
  ((es.drop i).take span).foldl (· + ·) 0

/-- One step of the search in `quietest_cut`: `<=` keeps the latest of tied
stretches. -/
def pickStep (es : List Float32) (span : Nat) (best : Nat × Float32) (i : Nat) : Nat × Float32 :=
  let s := windowSum es i span
  if s ≤ best.2 then (i, s) else best

/-- Index of the quietest `span`-frame stretch, starting from
`(0, f32::INFINITY)` as `quietest_cut` does. -/
def pickWindow (es : List Float32) (span : Nat) : Nat :=
  ((List.range (es.length - span + 1)).foldl (pickStep es span) (0, (1 : Float32) / 0)).1

/-- `quietest_cut(audio, lo, hi)`: the middle of the quietest stretch of
frames in `audio[lo..hi]`, or `hi` when the window holds no full frame. -/
def quietestCut (audio : List Float32) (lo hi : Nat) : Nat :=
  let starts := frameStarts lo hi
  if starts = [] then hi else
    let es := starts.map (frameEnergy audio)
    let span := min SPAN starts.length
    let i := pickWindow es span
    let first := starts.getD i 0
    let last := starts.getD (i + span - 1) 0 + FRAME
    (first + last) / 2

/-- `EagerConfig`, reduced to the two sample counts `chunk_boundaries` uses.
`search < chunk` is what makes every cut land past the previous one. -/
structure Cfg where
  chunk : Nat
  search : Nat
  search_lt : search < chunk

/-- `chunk_samples()` and `search_samples()`, from the nominal chunk length
and the 1.5 s search cap, both already converted to samples:
`chunk = max(nominal, FRAME)` and `search = min(cap, chunk / 2)`. -/
def Cfg.ofSamples (nominal cap : Nat) : Cfg where
  chunk := max nominal FRAME
  search := min cap (max nominal FRAME / 2)
  search_lt := by simp [FRAME]; omega

/-! ## Cut bounds

`chunk_boundaries` only terminates because every cut lands inside its search
window, so this lemma lives with the model rather than with the other proofs. -/

theorem mem_frameStarts {lo hi s : Nat} (h : s ∈ frameStarts lo hi) :
    lo ≤ s ∧ s + FRAME ≤ hi := by
  induction lo using frameStarts.induct hi with
  | case1 lo hle ih =>
    rw [frameStarts] at h; simp only [hle, ite_true] at h
    rcases List.mem_cons.mp h with rfl | h
    · exact ⟨Nat.le_refl _, hle⟩
    · have := ih h; simp [FRAME] at *; omega
  | case2 lo hle =>
    rw [frameStarts] at h; simp [hle] at h

theorem foldl_pickStep_le (es : List Float32) (span n : Nat) :
    ∀ (l : List Nat) (init : Nat × Float32), (∀ i ∈ l, i ≤ n) → init.1 ≤ n →
      (l.foldl (pickStep es span) init).1 ≤ n := by
  intro l
  induction l with
  | nil => intro init _ h; simpa using h
  | cons x xs ih =>
    intro init hl hinit
    simp only [List.foldl_cons]
    apply ih
    · intro i hi; exact hl i (List.mem_cons_of_mem _ hi)
    · unfold pickStep; dsimp only; split
      · exact hl x (List.mem_cons_self ..)
      · exact hinit

theorem pickWindow_le (es : List Float32) (span : Nat) :
    pickWindow es span ≤ es.length - span := by
  unfold pickWindow
  apply foldl_pickStep_le
  · intro i hi; simp at hi; omega
  · simp

theorem getD_mem {l : List Nat} {i : Nat} (h : i < l.length) : l.getD i 0 ∈ l := by
  simp [List.getD_eq_getElem?_getD, List.getElem?_eq_getElem h, List.getElem_mem]

/-- A cut never leaves its window `[lo, hi]`. -/
theorem quietestCut_bounds (audio : List Float32) {lo hi : Nat} (hle : lo ≤ hi) :
    lo ≤ quietestCut audio lo hi ∧ quietestCut audio lo hi ≤ hi := by
  unfold quietestCut
  simp only
  split
  · exact ⟨hle, Nat.le_refl _⟩
  · rename_i hne
    have hlen : 0 < (frameStarts lo hi).length := List.length_pos_iff.mpr hne
    have hpick := pickWindow_le ((frameStarts lo hi).map (frameEnergy audio))
      (min SPAN (frameStarts lo hi).length)
    simp only [List.length_map] at hpick
    have hspan : 0 < min SPAN (frameStarts lo hi).length := by simp [SPAN]; omega
    have h1 := mem_frameStarts (getD_mem (l := frameStarts lo hi)
      (i := pickWindow ((frameStarts lo hi).map (frameEnergy audio))
        (min SPAN (frameStarts lo hi).length)) (by omega))
    have h2 := mem_frameStarts (getD_mem (l := frameStarts lo hi)
      (i := pickWindow ((frameStarts lo hi).map (frameEnergy audio))
        (min SPAN (frameStarts lo hi).length) + min SPAN (frameStarts lo hi).length - 1)
      (by omega))
    simp [FRAME] at *
    omega

/-- `chunk_boundaries(audio, config)`: the end of every complete chunk. -/
def boundariesFrom (cfg : Cfg) (audio : List Float32) (start : Nat) : List Nat :=
  if start + cfg.chunk ≤ audio.length then
    let nominal := start + cfg.chunk
    let cut := quietestCut audio (nominal - cfg.search) nominal
    cut :: boundariesFrom cfg audio cut
  else []
termination_by audio.length - start
decreasing_by
  have h := quietestCut_bounds audio (lo := start + cfg.chunk - cfg.search)
    (hi := start + cfg.chunk) (by omega)
  have := cfg.search_lt
  omega

def chunkBoundaries (cfg : Cfg) (audio : List Float32) : List Nat :=
  boundariesFrom cfg audio 0

/-- `chunk_range(boundaries, index)`: chunk `k` spans the previous boundary
(or 0) to boundary `k`, or `none` if chunk `k` is not complete yet. -/
def chunkRange (bs : List Nat) (k : Nat) : Option (Nat × Nat) :=
  match bs[k]? with
  | none => none
  | some e => some (if k = 0 then 0 else bs.getD (k - 1) 0, e)

/-- `tail_start(boundaries, chunks_sent)`. -/
def tailStart (bs : List Nat) (chunksSent : Nat) : Nat :=
  if chunksSent = 0 then 0 else bs.getD (chunksSent - 1) 0

/-- `ChunkResult`. -/
structure ChunkResult where
  text : String
  index : Nat
  deriving DecidableEq, Repr

/-- `results.sort_by_key(|r| r.chunk_index)`: a stable sort by index. -/
def sortByIndex (rs : List ChunkResult) : List ChunkResult :=
  rs.mergeSort (fun a b => decide (a.index ≤ b.index))

/-- `combine_chunk_results`, split into the sort (modeled exactly) and
everything after it (trim, skip empty, smooth each boundary, join), given as
`finish`. The order-independence proof holds for every `finish`, so it does
not depend on the text details. -/
def combineWith (finish : List String → String) (rs : List ChunkResult) : String :=
  finish ((sortByIndex rs).map (·.text))

end Formal.Eager
