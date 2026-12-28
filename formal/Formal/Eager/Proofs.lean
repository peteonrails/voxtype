import Formal.Eager.Spec

/-! # Eager chunking: proofs of `Formal.Eager.Spec` -/

namespace Formal.Eager.Proofs
open Formal.Eager Formal.Eager.Spec

theorem cutInWindow : CutInWindow := fun audio _ _ hle => quietestCut_bounds audio hle

theorem frameEnergy_local {a b : List Float32} {s hi : Nat} (hs : s + FRAME ≤ hi)
    (h : a.take hi = b.take hi) : frameEnergy a s = frameEnergy b s := by
  have key : ∀ l : List Float32, (l.drop s).take FRAME = ((l.take hi).drop s).take FRAME := by
    intro l
    rw [List.drop_take, List.take_take, Nat.min_eq_left (by omega)]
  unfold frameEnergy
  rw [key a, key b, h]

theorem cutIsLocal : CutIsLocal := by
  intro a b lo hi h
  have hmap : (frameStarts lo hi).map (frameEnergy a) = (frameStarts lo hi).map (frameEnergy b) :=
    List.map_congr_left (fun s hs => frameEnergy_local (mem_frameStarts hs).2 h)
  simp only [quietestCut, hmap]

/-- One step of `boundariesFrom` while a full chunk remains. -/
theorem boundariesFrom_cons (cfg : Cfg) (a : List Float32) {start : Nat}
    (h : start + cfg.chunk ≤ a.length) :
    boundariesFrom cfg a start =
      quietestCut a (start + cfg.chunk - cfg.search) (start + cfg.chunk) ::
        boundariesFrom cfg a (quietestCut a (start + cfg.chunk - cfg.search) (start + cfg.chunk)) := by
  rw [boundariesFrom]; simp [h]

theorem boundariesFrom_nil (cfg : Cfg) (a : List Float32) {start : Nat}
    (h : ¬ start + cfg.chunk ≤ a.length) : boundariesFrom cfg a start = [] := by
  rw [boundariesFrom]; simp [h]

theorem boundariesFrom_prefix (cfg : Cfg) (a rest : List Float32) (start : Nat) :
    boundariesFrom cfg a start <+: boundariesFrom cfg (a ++ rest) start := by
  induction start using boundariesFrom.induct cfg a with
  | case1 start h _ _ ih =>
    have hb : start + cfg.chunk ≤ (a ++ rest).length := by simp; omega
    have hc : quietestCut (a ++ rest) (start + cfg.chunk - cfg.search) (start + cfg.chunk)
        = quietestCut a (start + cfg.chunk - cfg.search) (start + cfg.chunk) :=
      cutIsLocal _ _ _ _ (List.take_append_of_le_length h)
    rw [boundariesFrom_cons cfg a h, boundariesFrom_cons cfg (a ++ rest) hb, hc]
    exact List.cons_prefix_cons.mpr ⟨rfl, ih⟩
  | case2 start h =>
    rw [boundariesFrom_nil cfg a h]
    exact List.nil_prefix

theorem prefixStable (cfg : Cfg) : PrefixStable cfg := by
  intro a b ⟨rest, hb⟩
  subst hb
  exact boundariesFrom_prefix cfg a rest 0

theorem boundariesFrom_increasing (cfg : Cfg) (a : List Float32) (start : Nat) :
    IncreasingFrom start (boundariesFrom cfg a start) := by
  induction start using boundariesFrom.induct cfg a with
  | case1 start h _ _ ih =>
    rw [boundariesFrom_cons cfg a h]
    have hc := quietestCut_bounds a (lo := start + cfg.chunk - cfg.search)
      (hi := start + cfg.chunk) (by omega)
    have := cfg.search_lt
    exact ⟨by omega, ih⟩
  | case2 start h =>
    rw [boundariesFrom_nil cfg a h]; trivial

theorem boundariesIncrease (cfg : Cfg) : BoundariesIncrease cfg :=
  fun a => boundariesFrom_increasing cfg a 0

theorem boundariesFrom_le (cfg : Cfg) (a : List Float32) (start : Nat) :
    ∀ b ∈ boundariesFrom cfg a start, b ≤ a.length := by
  induction start using boundariesFrom.induct cfg a with
  | case1 start h _ _ ih =>
    rw [boundariesFrom_cons cfg a h]
    intro b hb
    rcases List.mem_cons.mp hb with rfl | hb
    · have := quietestCut_bounds a (lo := start + cfg.chunk - cfg.search)
        (hi := start + cfg.chunk) (by omega)
      omega
    · exact ih b hb
  | case2 start h =>
    rw [boundariesFrom_nil cfg a h]; simp

theorem boundariesInRecording (cfg : Cfg) : BoundariesInRecording cfg :=
  fun a => boundariesFrom_le cfg a 0

/-- Each boundary exceeds the one before it (or `s0`, for the first). -/
theorem increasing_getElem : ∀ (bs : List Nat) (s0 k : Nat) (hk : k < bs.length),
    IncreasingFrom s0 bs → (if k = 0 then s0 else bs.getD (k - 1) 0) < bs[k]
  | [], _, _, hk, _ => by simp at hk
  | b :: bs, s0, 0, _, h => by simpa [IncreasingFrom] using h.1
  | b :: bs, s0, k + 1, hk, h => by
    have ih := increasing_getElem bs b k (by simpa using hk) h.2
    cases k with
    | zero => simpa [IncreasingFrom] using ih
    | succ k =>
      simp only [Nat.add_one_ne_zero, ite_false] at ih ⊢
      simpa [List.getD_eq_getElem?_getD] using ih

theorem getD_of_getElem? {bs : List Nat} {k e : Nat} (h : bs[k]? = some e) : bs.getD k 0 = e := by
  simp [List.getD_eq_getElem?_getD, h]

theorem rangesTile (cfg : Cfg) : RangesTile cfg := by
  intro audio k
  simp only
  constructor
  · intro s e h
    unfold chunkRange at h
    split at h
    · simp at h
    · rename_i e' he
      simp only [Option.some.injEq, Prod.mk.injEq] at h
      obtain ⟨rfl, rfl⟩ := h
      obtain ⟨hk, hke⟩ := List.getElem?_eq_some_iff.mp he
      have := increasing_getElem _ 0 k hk (boundariesIncrease cfg audio)
      rw [← hke]; exact this
  · intro s e s' e' h h'
    unfold chunkRange at h h'
    split at h <;> split at h' <;> simp_all

theorem tailFollowsSent (cfg : Cfg) : TailFollowsSent cfg := by
  intro audio
  refine ⟨by simp [tailStart], ?_⟩
  intro n s e h
  unfold chunkRange at h
  split at h
  · simp at h
  · rename_i e' he
    simp only [Option.some.injEq, Prod.mk.injEq] at h
    obtain ⟨-, rfl⟩ := h
    simp [tailStart, List.getD_eq_getElem?_getD, he]

theorem eq_of_nodup_map {α β : Type} {f : α → β} {a b : α} :
    ∀ {l : List α}, (l.map f).Nodup → a ∈ l → b ∈ l → f a = f b → a = b
  | [], _, ha, _, _ => by simp at ha
  | x :: xs, hnd, ha, hb, hf => by
    simp only [List.map_cons, List.nodup_cons, List.mem_map] at hnd
    obtain ⟨hx, hnd⟩ := hnd
    rcases List.mem_cons.mp ha with hax | hax <;> rcases List.mem_cons.mp hb with hbx | hbx
    · rw [hax, hbx]
    · subst hax; exact absurd ⟨b, hbx, hf.symm⟩ hx
    · subst hbx; exact absurd ⟨a, hax, hf⟩ hx
    · exact eq_of_nodup_map hnd hax hbx hf

theorem sortByIndex_eq {rs rs' : List ChunkResult} (hnd : (rs.map (·.index)).Nodup)
    (hp : rs.Perm rs') : sortByIndex rs = sortByIndex rs' := by
  have trans : ∀ a b c : ChunkResult, decide (a.index ≤ b.index) = true →
      decide (b.index ≤ c.index) = true → decide (a.index ≤ c.index) = true := by
    intro a b c; simp; omega
  have total : ∀ a b : ChunkResult, (decide (a.index ≤ b.index) || decide (b.index ≤ a.index)) = true := by
    intro a b; simp; omega
  apply List.Perm.eq_of_pairwise (le := fun a b => decide (a.index ≤ b.index) = true)
  · intro a b ha hb hab hba
    have ha' : a ∈ rs := (List.mergeSort_perm rs _).subset ha
    have hb' : b ∈ rs := hp.symm.subset ((List.mergeSort_perm rs' _).subset hb)
    apply eq_of_nodup_map hnd ha' hb'
    simp at hab hba; omega
  · exact List.pairwise_mergeSort trans total rs
  · exact List.pairwise_mergeSort trans total rs'
  · exact ((List.mergeSort_perm rs _).trans hp).trans (List.mergeSort_perm rs' _).symm

theorem combineOrderIndependent : CombineOrderIndependent := by
  intro finish rs rs' hnd hp
  simp only [combineWith, sortByIndex_eq hnd hp]

end Formal.Eager.Proofs
