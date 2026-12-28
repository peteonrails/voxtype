//! Native pure-Rust ELECTRA-base int8 keep/delete disfluency cleaner.
//!
//! Ported from Omarchy's `clean.c` (MIT) and binary format (`DCL1`, magic
//! `0x314c4344`). Each spoken word is scored with a keep probability by an
//! int8-quantized ELECTRA encoder; words below the model's threshold are
//! dropped while preserving sentence capitalization and trailing punctuation.
//! Because the model can only delete words, it never hallucinates or rewrites.
//!
//! The model is English-only and must be gated on English dictation by its
//! caller (see [`crate::setup::lard`]).

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use thiserror::Error;

/// File magic (`0x314c4344` little-endian = `"DCL1"`).
pub const MAGIC: [u8; 4] = *b"DCL1";
/// File magic as a little-endian `u32`.
pub const MAGIC_U32: u32 = 0x314c_4344;
/// Fixed header size in bytes (`9 * i32 + f32`).
pub const HEADER_LEN: usize = 40;
/// Maximum WordPiece tokens per inference window (including `[CLS]` and `[SEP]`).
pub const MAX_TOKENS: usize = 256;
/// Maximum input characters per WordPiece sub-word (matches BERT `max_input_chars_per_word`).
const MAX_WORDPIECE_CHARS: usize = 100;
/// Default thread cap (matches `clean.c` OpenMP cap of 6 threads).
const MAX_THREADS: usize = 6;
/// LayerNorm epsilon (matches BERT/ELECTRA and `clean.c`).
const LAYER_NORM_EPS: f32 = 1e-12;

/// Errors returned while validating or loading a `DCL1` ELECTRA cleanup model.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ElectraError {
    #[error("ELECTRA cleanup model is truncated")]
    Truncated,
    #[error("unsupported ELECTRA cleanup model format")]
    Format,
    #[error("ELECTRA cleanup model has invalid header dimensions: {0}")]
    InvalidHeader(&'static str),
    #[error(
        "ELECTRA cleanup model size does not match its header (expected {expected} bytes, got {actual})"
    )]
    Size { expected: usize, actual: usize },
    #[error("ELECTRA cleanup model vocabulary is malformed: {0}")]
    Vocab(&'static str),
    #[error("failed to read ELECTRA cleanup model: {0}")]
    Io(String),
}

#[derive(Debug, Clone, Copy)]
struct Header {
    vocab: usize,
    emb: usize,
    dim: usize,
    layers: usize,
    heads: usize,
    ffn: usize,
    positions: usize,
    vocab_bytes: usize,
    threshold: f32,
}

#[inline]
fn align4(n: usize) -> Option<usize> {
    n.checked_add(3).map(|v| v & !3)
}

fn vec_bytes(n: usize) -> Option<usize> {
    n.checked_mul(4)
}

fn mat_bytes(rows: usize, cols: usize) -> Option<usize> {
    let scales = vec_bytes(rows)?;
    let q_raw = rows.checked_mul(cols)?;
    let q_aligned = align4(q_raw)?;
    scales.checked_add(q_aligned)
}

fn lin_bytes(in_dim: usize, out_dim: usize) -> Option<usize> {
    let w = mat_bytes(out_dim, in_dim)?;
    let b = vec_bytes(out_dim)?;
    w.checked_add(b)
}

fn norm_bytes(dim: usize) -> Option<usize> {
    vec_bytes(dim)?.checked_mul(2)
}

impl Header {
    fn parse(bytes: &[u8]) -> Result<Self, ElectraError> {
        if bytes.len() < HEADER_LEN {
            return Err(ElectraError::Truncated);
        }
        let magic = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
        if magic != MAGIC_U32 {
            return Err(ElectraError::Format);
        }
        let read_pos = |offset: usize, name: &'static str| -> Result<usize, ElectraError> {
            let v = i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
            if v <= 0 {
                return Err(ElectraError::InvalidHeader(name));
            }
            usize::try_from(v).map_err(|_| ElectraError::InvalidHeader(name))
        };

        let vocab = read_pos(4, "vocab")?;
        let emb = read_pos(8, "emb")?;
        let dim = read_pos(12, "dim")?;
        let layers = read_pos(16, "layers")?;
        let heads = read_pos(20, "heads")?;
        let ffn = read_pos(24, "ffn")?;
        let positions = read_pos(28, "positions")?;
        let vocab_bytes = read_pos(32, "vocab_bytes")?;
        let threshold = f32::from_le_bytes(bytes[36..40].try_into().unwrap());

        if dim % heads != 0 {
            return Err(ElectraError::InvalidHeader(
                "dim must be divisible by heads",
            ));
        }
        if positions < 3 {
            return Err(ElectraError::InvalidHeader("positions must be >= 3"));
        }
        if !threshold.is_finite() {
            return Err(ElectraError::InvalidHeader("threshold must be finite"));
        }

        Ok(Self {
            vocab,
            emb,
            dim,
            layers,
            heads,
            ffn,
            positions,
            vocab_bytes,
            threshold,
        })
    }

    /// Compute the exact expected file size in bytes using checked arithmetic.
    fn expected_file_size(&self) -> Result<usize, ElectraError> {
        let mut total = HEADER_LEN;
        let add = |acc: usize, delta: Option<usize>| -> Result<usize, ElectraError> {
            let d = delta.ok_or(ElectraError::InvalidHeader("tensor size overflow"))?;
            acc.checked_add(d)
                .ok_or(ElectraError::InvalidHeader("file size overflow"))
        };

        total = add(total, align4(self.vocab_bytes))?;
        // Embeddings: word_emb, pos_emb, token_type[0], emb_norm, emb_project
        total = add(total, mat_bytes(self.vocab, self.emb))?;
        total = add(total, mat_bytes(self.positions, self.emb))?;
        total = add(total, vec_bytes(self.emb))?;
        total = add(total, norm_bytes(self.emb))?;
        total = add(total, lin_bytes(self.emb, self.dim))?;

        // Encoder layers
        let qkvo = lin_bytes(self.dim, self.dim)
            .and_then(|x| x.checked_mul(4))
            .ok_or(ElectraError::InvalidHeader("layer size overflow"))?;
        let n1 = norm_bytes(self.dim);
        let up = lin_bytes(self.dim, self.ffn);
        let down = lin_bytes(self.ffn, self.dim);
        let n2 = norm_bytes(self.dim);

        let mut layer_size = qkvo;
        layer_size = add(layer_size, n1)?;
        layer_size = add(layer_size, up)?;
        layer_size = add(layer_size, down)?;
        layer_size = add(layer_size, n2)?;

        let all_layers = layer_size.checked_mul(self.layers);
        total = add(total, all_layers)?;

        // Classification head: lin(dim, 1)
        total = add(total, lin_bytes(self.dim, 1))?;
        Ok(total)
    }
}

/// Row-wise int8 quantized matrix: `scale` holds one `f32` per row and
/// `q_range` points into `ElectraCleaner::raw` for `rows * cols` signed bytes.
#[derive(Debug, Clone)]
struct Mat {
    scale: Vec<f32>,
    q_range: Range<usize>,
    rows: usize,
    cols: usize,
}

#[derive(Debug, Clone)]
struct Lin {
    w: Mat,
    b: Vec<f32>,
}

#[derive(Debug, Clone)]
struct Norm {
    g: Vec<f32>,
    b: Vec<f32>,
}

#[derive(Debug, Clone)]
struct Layer {
    q: Lin,
    k: Lin,
    v: Lin,
    o: Lin,
    n1: Norm,
    up: Lin,
    down: Lin,
    n2: Norm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SimdKind {
    Scalar,
    #[cfg(target_arch = "x86_64")]
    Avx2,
    #[cfg(target_arch = "x86_64")]
    Avx512,
}

fn detect_simd() -> SimdKind {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx512f") {
            return SimdKind::Avx512;
        }
        if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
        {
            return SimdKind::Avx2;
        }
    }
    SimdKind::Scalar
}

fn default_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, MAX_THREADS)
}

/// Cursor over validated binary bytes that pre-decodes `f32` vectors into
/// aligned `Vec<f32>` while indexing int8 matrix payloads by byte range.
struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8], pos: usize) -> Self {
        Self { bytes, pos }
    }

    fn vec(&mut self, n: usize) -> Result<Vec<f32>, ElectraError> {
        let len = vec_bytes(n).ok_or(ElectraError::InvalidHeader("vec overflow"))?;
        let end = self
            .pos
            .checked_add(len)
            .filter(|&e| e <= self.bytes.len())
            .ok_or(ElectraError::Truncated)?;
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        let (chunks, _) = slice.as_chunks::<4>();
        Ok(chunks.iter().copied().map(f32::from_le_bytes).collect())
    }

    fn mat(&mut self, rows: usize, cols: usize) -> Result<Mat, ElectraError> {
        let scale = self.vec(rows)?;
        let raw_len = rows
            .checked_mul(cols)
            .ok_or(ElectraError::InvalidHeader("mat overflow"))?;
        let aligned_len = align4(raw_len).ok_or(ElectraError::InvalidHeader("mat align"))?;
        let q_start = self.pos;
        let q_end = q_start
            .checked_add(raw_len)
            .filter(|&e| e <= self.bytes.len())
            .ok_or(ElectraError::Truncated)?;
        let next_pos = q_start
            .checked_add(aligned_len)
            .filter(|&e| e <= self.bytes.len())
            .ok_or(ElectraError::Truncated)?;
        self.pos = next_pos;
        Ok(Mat {
            scale,
            q_range: q_start..q_end,
            rows,
            cols,
        })
    }

    fn lin(&mut self, in_dim: usize, out_dim: usize) -> Result<Lin, ElectraError> {
        let w = self.mat(out_dim, in_dim)?;
        let b = self.vec(out_dim)?;
        Ok(Lin { w, b })
    }

    fn norm(&mut self, dim: usize) -> Result<Norm, ElectraError> {
        let g = self.vec(dim)?;
        let b = self.vec(dim)?;
        Ok(Norm { g, b })
    }
}

fn parse_vocab(
    vocab_slice: &[u8],
    expected_count: usize,
) -> Result<(HashMap<String, usize>, usize, usize, usize), ElectraError> {
    let mut map = HashMap::with_capacity(expected_count);
    let mut pos = 0usize;
    for id in 0..expected_count {
        let Some(rel_nul) = vocab_slice[pos..].iter().position(|&b| b == 0) else {
            return Err(ElectraError::Vocab("missing NUL terminator"));
        };
        let piece = std::str::from_utf8(&vocab_slice[pos..pos + rel_nul])
            .map_err(|_| ElectraError::Vocab("invalid UTF-8 token"))?;
        map.entry(piece.to_owned()).or_insert(id);
        pos += rel_nul + 1;
    }
    if pos != vocab_slice.len() {
        return Err(ElectraError::Vocab(
            "vocab_bytes does not match NUL-terminated entries",
        ));
    }

    let resolve_special = |name: &str, fallback: usize| -> Result<usize, ElectraError> {
        if let Some(&id) = map.get(name) {
            Ok(id)
        } else if fallback < expected_count {
            Ok(fallback)
        } else {
            Err(ElectraError::Vocab("missing special token"))
        }
    };
    let unk_id = resolve_special("[UNK]", 100)?;
    let cls_id = resolve_special("[CLS]", 101)?;
    let sep_id = resolve_special("[SEP]", 102)?;
    Ok((map, unk_id, cls_id, sep_id))
}

/// Resident int8 ELECTRA keep/delete disfluency cleaner.
pub struct ElectraCleaner {
    header: Header,
    raw: Vec<u8>,
    vocab: HashMap<String, usize>,
    unk_id: usize,
    cls_id: usize,
    sep_id: usize,
    word_emb: Mat,
    pos_emb: Mat,
    token_type: Vec<f32>,
    emb_norm: Norm,
    emb_project: Lin,
    layers: Vec<Layer>,
    head: Lin,
    simd: SimdKind,
    num_threads: usize,
}

impl std::fmt::Debug for ElectraCleaner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ElectraCleaner")
            .field("vocab", &self.header.vocab)
            .field("emb", &self.header.emb)
            .field("dim", &self.header.dim)
            .field("layers", &self.header.layers)
            .field("heads", &self.header.heads)
            .field("ffn", &self.header.ffn)
            .field("positions", &self.header.positions)
            .field("threshold", &self.header.threshold)
            .field("simd", &self.simd)
            .field("num_threads", &self.num_threads)
            .finish()
    }
}

impl ElectraCleaner {
    /// Load a `DCL1` model from a file on disk.
    pub fn from_file(path: &Path) -> Result<Self, ElectraError> {
        // Validate header + size before allocating the full buffer so a
        // corrupt or mismatched file never causes a huge allocation.
        Self::validate_file(path)?;
        let bytes = std::fs::read(path).map_err(|e| ElectraError::Io(e.to_string()))?;
        Self::from_vec(bytes)
    }

    /// Fast validation of a `DCL1` file's header, exact byte length, and
    /// vocabulary without loading the ~110 MB int8 weight payload into RAM.
    pub fn validate_file(path: &Path) -> Result<(), ElectraError> {
        let mut file = File::open(path).map_err(|e| ElectraError::Io(e.to_string()))?;
        let file_len = file
            .metadata()
            .map_err(|e| ElectraError::Io(e.to_string()))?
            .len();
        if file_len < HEADER_LEN as u64 {
            return Err(ElectraError::Truncated);
        }
        let mut hdr_buf = [0u8; HEADER_LEN];
        file.read_exact(&mut hdr_buf)
            .map_err(|e| ElectraError::Io(e.to_string()))?;
        let header = Header::parse(&hdr_buf)?;
        let expected = header.expected_file_size()?;
        let actual = usize::try_from(file_len).map_err(|_| ElectraError::Size {
            expected,
            actual: usize::MAX,
        })?;
        if actual != expected {
            return Err(ElectraError::Size { expected, actual });
        }
        let mut vocab_buf = vec![0u8; header.vocab_bytes];
        file.read_exact(&mut vocab_buf)
            .map_err(|e| ElectraError::Io(e.to_string()))?;
        let _ = parse_vocab(&vocab_buf, header.vocab)?;
        Ok(())
    }

    /// Load a `DCL1` model from a borrowed byte slice.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ElectraError> {
        Self::from_vec(bytes.to_vec())
    }

    /// Load a `DCL1` model taking ownership of `bytes` without copying the
    /// quantized weight payload.
    pub fn from_vec(raw: Vec<u8>) -> Result<Self, ElectraError> {
        let header = Header::parse(&raw)?;
        let expected = header.expected_file_size()?;
        if raw.len() != expected {
            return Err(ElectraError::Size {
                expected,
                actual: raw.len(),
            });
        }

        let vocab_end = HEADER_LEN + header.vocab_bytes;
        let (vocab, unk_id, cls_id, sep_id) =
            parse_vocab(&raw[HEADER_LEN..vocab_end], header.vocab)?;

        let tensors_start = HEADER_LEN
            + align4(header.vocab_bytes).ok_or(ElectraError::InvalidHeader("vocab align"))?;
        let mut cur = Cursor::new(&raw, tensors_start);

        let word_emb = cur.mat(header.vocab, header.emb)?;
        let pos_emb = cur.mat(header.positions, header.emb)?;
        let token_type = cur.vec(header.emb)?;
        let emb_norm = cur.norm(header.emb)?;
        let emb_project = cur.lin(header.emb, header.dim)?;

        let mut layers = Vec::with_capacity(header.layers);
        for _ in 0..header.layers {
            let q = cur.lin(header.dim, header.dim)?;
            let k = cur.lin(header.dim, header.dim)?;
            let v = cur.lin(header.dim, header.dim)?;
            let o = cur.lin(header.dim, header.dim)?;
            let n1 = cur.norm(header.dim)?;
            let up = cur.lin(header.dim, header.ffn)?;
            let down = cur.lin(header.ffn, header.dim)?;
            let n2 = cur.norm(header.dim)?;
            layers.push(Layer {
                q,
                k,
                v,
                o,
                n1,
                up,
                down,
                n2,
            });
        }
        let head = cur.lin(header.dim, 1)?;
        debug_assert_eq!(cur.pos, raw.len());

        Ok(Self {
            header,
            raw,
            vocab,
            unk_id,
            cls_id,
            sep_id,
            word_emb,
            pos_emb,
            token_type,
            emb_norm,
            emb_project,
            layers,
            head,
            simd: detect_simd(),
            num_threads: default_threads(),
        })
    }

    /// Keep-probability threshold from the model header.
    pub fn threshold(&self) -> f32 {
        self.header.threshold
    }

    /// Override thread count (primarily for tests and benchmarks).
    #[cfg(test)]
    pub(crate) fn with_threads(mut self, threads: usize) -> Self {
        self.num_threads = threads.max(1);
        self
    }

    /// Tokenize a single whitespace-delimited word into WordPiece IDs.
    pub fn tokenize_word(&self, word: &str, out: &mut Vec<usize>) {
        let folded = fold_word(word);
        let mut stack_buf = String::with_capacity(64);
        let mut iter = folded.char_indices().peekable();

        while let Some(&(span_start, ch)) = iter.peek() {
            let span_end = if is_wordpiece_punct(ch) {
                iter.next();
                span_start + ch.len_utf8()
            } else {
                let mut end = span_start;
                while let Some(&(idx, c)) = iter.peek() {
                    if is_wordpiece_punct(c) {
                        break;
                    }
                    iter.next();
                    end = idx + c.len_utf8();
                }
                end
            };

            let sub = &folded[span_start..span_end];
            if sub.chars().count() > MAX_WORDPIECE_CHARS {
                out.push(self.unk_id);
                continue;
            }

            let first_out = out.len();
            let mut start = 0usize;
            let mut bad = false;
            while start < sub.len() {
                let mut found = None;
                let mut end = sub.len();
                while end > start {
                    let candidate = if start == 0 {
                        &sub[start..end]
                    } else {
                        stack_buf.clear();
                        stack_buf.push_str("##");
                        stack_buf.push_str(&sub[start..end]);
                        stack_buf.as_str()
                    };
                    if let Some(&id) = self.vocab.get(candidate) {
                        found = Some((id, end));
                        break;
                    }
                    // Step back by one UTF-8 scalar value.
                    let prev_char = sub[start..end].chars().next_back().unwrap();
                    end -= prev_char.len_utf8();
                }
                match found {
                    Some((id, next_start)) => {
                        out.push(id);
                        start = next_start;
                    }
                    None => {
                        bad = true;
                        break;
                    }
                }
            }
            if bad {
                out.truncate(first_out);
                out.push(self.unk_id);
            }
        }
    }

    /// Score each word in `words` with its keep probability in `[0.0, 1.0]`.
    /// Returns `None` if a single word exceeds the window token capacity.
    pub fn score_words(&self, words: &[&str]) -> Option<Vec<f32>> {
        if words.is_empty() {
            return Some(Vec::new());
        }
        let max_tok = self.header.positions.min(MAX_TOKENS);
        let max_word_toks = max_tok.checked_sub(2)?;

        let mut all_pieces = Vec::with_capacity(words.len() * 2);
        let mut word_ranges = Vec::with_capacity(words.len());
        for &w in words {
            let start = all_pieces.len();
            self.tokenize_word(w, &mut all_pieces);
            let end = all_pieces.len();
            if end == start || end - start > max_word_toks {
                return None;
            }
            word_ranges.push(start..end);
        }

        let mut scores = vec![1.0f32; words.len()];
        let mut ids = Vec::with_capacity(max_tok);
        let mut first_pos = Vec::with_capacity(max_tok);

        let mut from = 0usize;
        while from < words.len() {
            let mut tok_count = 2usize; // [CLS] + [SEP]
            let mut to = from;
            let mut stop = 0usize;

            while to < words.len() {
                let k = word_ranges[to].len();
                if tok_count + k > max_tok {
                    break;
                }
                tok_count += k;
                to += 1;
                if words[to - 1].chars().next_back().is_some_and(ends_sentence) {
                    stop = to;
                }
            }
            if to < words.len() && stop > from {
                to = stop;
            }
            if to == from {
                return None;
            }

            ids.clear();
            first_pos.clear();
            ids.push(self.cls_id);
            for range in &word_ranges[from..to] {
                first_pos.push(ids.len());
                ids.extend_from_slice(&all_pieces[range.clone()]);
            }
            ids.push(self.sep_id);

            let hidden = self.encode(&ids);
            let dim = self.header.dim;
            let head_w = self.mat_q(&self.head.w);
            let head_scale = self.head.w.scale[0];
            let head_bias = self.head.b[0];

            for (offset, &tok_idx) in first_pos.iter().enumerate() {
                let h = &hidden[tok_idx * dim..(tok_idx + 1) * dim];
                let logit = dot1_dispatch(self.simd, h, head_w) * head_scale + head_bias;
                scores[from + offset] = 1.0 / (1.0 + (-logit).exp());
            }

            from = to;
        }

        Some(scores)
    }

    /// Clean `text` by removing words whose keep score falls below `threshold`,
    /// preserving sentence capitalization and trailing punctuation. Fails open
    /// (returns `text` unchanged) if nothing would remain or a word cannot fit
    /// the model window.
    pub fn clean(&self, text: &str) -> String {
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() {
            return text.to_string();
        }
        let Some(scores) = self.score_words(&words) else {
            return text.to_string();
        };
        reconstruct_text(text, &words, &scores, self.header.threshold)
    }

    #[inline]
    fn mat_q(&self, m: &Mat) -> &[u8] {
        &self.raw[m.q_range.clone()]
    }

    fn encode(&self, ids: &[usize]) -> Vec<f32> {
        let n = ids.len();
        let emb = self.header.emb;
        let dim = self.header.dim;
        let heads = self.header.heads;
        let head_dim = dim / heads;
        let ffn = self.header.ffn;

        let mut x = vec![0.0f32; n * dim];
        let mut q = vec![0.0f32; n * dim];
        let mut k = vec![0.0f32; n * dim];
        let mut v = vec![0.0f32; n * dim];
        let mut o = vec![0.0f32; n * dim];

        let threads = self.num_threads.min(n.max(1)).max(1);
        if threads <= 1 {
            let mut e_buf = vec![0.0f32; emb];
            let mut tmp_tile = vec![0.0f32; 4 * dim];
            let mut f_tile = vec![0.0f32; 4 * ffn];
            self.embed_tokens(0..n, ids, &mut x, &mut e_buf);
            for layer in &self.layers {
                self.apply_tokens_tiled(0..n, &layer.q, &x, &mut q, false);
                self.apply_tokens_tiled(0..n, &layer.k, &x, &mut k, false);
                self.apply_tokens_tiled(0..n, &layer.v, &x, &mut v, false);
                attention_range(0..(heads * n), &q, &k, &v, &mut o, n, dim, head_dim);
                self.ffn_and_norm_tokens(0..n, layer, &o, &mut x, &mut tmp_tile, &mut f_tile);
            }
            return x;
        }

        // Single thread scope across embeddings + all encoder layers with a
        // lightweight spin-barrier (3 barriers per layer instead of 7 futex
        // barriers, and small L1/L2-resident per-thread 4-token FFN tiles).
        let barrier = SpinBarrier::new(threads);
        let x_buf = SharedMutBuf::new(&mut x);
        let q_buf = SharedMutBuf::new(&mut q);
        let k_buf = SharedMutBuf::new(&mut k);
        let v_buf = SharedMutBuf::new(&mut v);
        let o_buf = SharedMutBuf::new(&mut o);
        let attn_items = heads * n;

        let worker = |tid: usize| {
            let tok_rows = split_range(n, threads, tid);
            let attn_range = split_range(attn_items, threads, tid);
            let mut e_buf = vec![0.0f32; emb];
            let mut tmp_tile = vec![0.0f32; 4 * dim];
            let mut f_tile = vec![0.0f32; 4 * ffn];

            // Phase 0: Embeddings + projection (disjoint token rows of `x`).
            {
                // SAFETY: Each thread writes only its disjoint `tok_rows` in `x`.
                let x_slice = unsafe { x_buf.slice_mut(tok_rows.start * dim..tok_rows.end * dim) };
                self.embed_tokens_into(tok_rows.clone(), ids, x_slice, &mut e_buf);
            }
            barrier.wait();

            for layer in &self.layers {
                // Phase 1: Q, K, V projections (disjoint token rows of q, k, v).
                {
                    // SAFETY: `x` is read-only after barrier; each thread owns
                    // strictly disjoint `tok_rows` in `q`, `k`, `v`.
                    let x_ro = unsafe { x_buf.as_slice() };
                    let x_sub = &x_ro[tok_rows.start * dim..tok_rows.end * dim];
                    let q_sub =
                        unsafe { q_buf.slice_mut(tok_rows.start * dim..tok_rows.end * dim) };
                    let k_sub =
                        unsafe { k_buf.slice_mut(tok_rows.start * dim..tok_rows.end * dim) };
                    let v_sub =
                        unsafe { v_buf.slice_mut(tok_rows.start * dim..tok_rows.end * dim) };
                    let count = tok_rows.len();
                    self.apply_slice_tiled(&layer.q, x_sub, q_sub, count, false);
                    self.apply_slice_tiled(&layer.k, x_sub, k_sub, count, false);
                    self.apply_slice_tiled(&layer.v, x_sub, v_sub, count, false);
                }
                barrier.wait();

                // Phase 2: Multi-head self-attention (disjoint `(h, i)` blocks of `o`).
                {
                    // SAFETY: `q`, `k`, `v` are read-only after Phase 1 barrier;
                    // each `(h, i)` item writes a disjoint `head_dim` slice of `o`.
                    let q_ro = unsafe { q_buf.as_slice() };
                    let k_ro = unsafe { k_buf.as_slice() };
                    let v_ro = unsafe { v_buf.as_slice() };
                    attention_range_shared(
                        attn_range.clone(),
                        q_ro,
                        k_ro,
                        v_ro,
                        &o_buf,
                        n,
                        dim,
                        head_dim,
                    );
                }
                barrier.wait();

                // Phase 3: Fused O-proj + residual + LN1 + FFN-up+GELU +
                // FFN-down + residual + LN2 per 4-token tile in L1/L2 cache.
                {
                    // SAFETY: `o` is read-only after Phase 2 barrier; each
                    // thread mutates only its disjoint `tok_rows` of `x`.
                    let o_ro = unsafe { o_buf.as_slice() };
                    let o_sub = &o_ro[tok_rows.start * dim..tok_rows.end * dim];
                    let x_sub =
                        unsafe { x_buf.slice_mut(tok_rows.start * dim..tok_rows.end * dim) };
                    self.ffn_and_norm_slice(
                        tok_rows.len(),
                        layer,
                        o_sub,
                        x_sub,
                        &mut tmp_tile,
                        &mut f_tile,
                    );
                }
                barrier.wait();
            }
        };

        std::thread::scope(|s| {
            for tid in 1..threads {
                s.spawn(move || worker(tid));
            }
            worker(0);
        });

        x
    }

    fn embed_tokens(&self, tokens: Range<usize>, ids: &[usize], x: &mut [f32], e: &mut [f32]) {
        let dim = self.header.dim;
        self.embed_tokens_into(
            tokens.clone(),
            ids,
            &mut x[tokens.start * dim..tokens.end * dim],
            e,
        );
    }

    fn embed_tokens_into(
        &self,
        tokens: Range<usize>,
        ids: &[usize],
        x_out: &mut [f32],
        e: &mut [f32],
    ) {
        let emb = self.header.emb;
        let dim = self.header.dim;
        let we_q = self.mat_q(&self.word_emb);
        let pe_q = self.mat_q(&self.pos_emb);
        let proj_q = self.mat_q(&self.emb_project.w);
        for (local_i, i) in tokens.enumerate() {
            let tid = ids[i];
            let we_row = &we_q[tid * emb..(tid + 1) * emb];
            let we_s = self.word_emb.scale[tid];
            let pe_row = &pe_q[i * emb..(i + 1) * emb];
            let pe_s = self.pos_emb.scale[i];
            for j in 0..emb {
                e[j] = (we_row[j] as i8) as f32 * we_s
                    + (pe_row[j] as i8) as f32 * pe_s
                    + self.token_type[j];
            }
            layer_norm(&self.emb_norm, e);
            let dst = &mut x_out[local_i * dim..(local_i + 1) * dim];
            for r in 0..dim {
                let w_row = &proj_q[r * emb..(r + 1) * emb];
                dst[r] = dot1_dispatch(self.simd, e, w_row) * self.emb_project.w.scale[r]
                    + self.emb_project.b[r];
            }
        }
    }

    fn apply_tokens_tiled(
        &self,
        tokens: Range<usize>,
        lin: &Lin,
        x: &[f32],
        y: &mut [f32],
        apply_gelu: bool,
    ) {
        let in_dim = lin.w.cols;
        let out_dim = lin.w.rows;
        self.apply_slice_tiled(
            lin,
            &x[tokens.start * in_dim..tokens.end * in_dim],
            &mut y[tokens.start * out_dim..tokens.end * out_dim],
            tokens.len(),
            apply_gelu,
        );
    }

    /// Compute `y[0..count, 0..out_dim] = x[0..count, 0..in_dim] @ W^T + b` in
    /// 4-token tiles so inputs stay hot in L1 cache and each weight row is
    /// dequantized once per 4 tokens.
    fn apply_slice_tiled(
        &self,
        lin: &Lin,
        x: &[f32],
        y: &mut [f32],
        count: usize,
        apply_gelu: bool,
    ) {
        let in_dim = lin.w.cols;
        let out_dim = lin.w.rows;
        let q = self.mat_q(&lin.w);

        let mut t = 0usize;
        while t + 4 <= count {
            let x0 = &x[t * in_dim..(t + 1) * in_dim];
            let x1 = &x[(t + 1) * in_dim..(t + 2) * in_dim];
            let x2 = &x[(t + 2) * in_dim..(t + 3) * in_dim];
            let x3 = &x[(t + 3) * in_dim..(t + 4) * in_dim];
            let (y01, y23) = y[t * out_dim..(t + 4) * out_dim].split_at_mut(2 * out_dim);
            let (y0, y1) = y01.split_at_mut(out_dim);
            let (y2, y3) = y23.split_at_mut(out_dim);
            for r in 0..out_dim {
                let w_row = &q[r * in_dim..(r + 1) * in_dim];
                let scale = lin.w.scale[r];
                let bias = lin.b[r];
                let [s0, s1, s2, s3] = dot4_dispatch(self.simd, x0, x1, x2, x3, w_row);
                let mut v0 = s0 * scale + bias;
                let mut v1 = s1 * scale + bias;
                let mut v2 = s2 * scale + bias;
                let mut v3 = s3 * scale + bias;
                if apply_gelu {
                    v0 = gelu(v0);
                    v1 = gelu(v1);
                    v2 = gelu(v2);
                    v3 = gelu(v3);
                }
                y0[r] = v0;
                y1[r] = v1;
                y2[r] = v2;
                y3[r] = v3;
            }
            t += 4;
        }
        while t < count {
            let xt = &x[t * in_dim..(t + 1) * in_dim];
            let yt = &mut y[t * out_dim..(t + 1) * out_dim];
            for r in 0..out_dim {
                let w_row = &q[r * in_dim..(r + 1) * in_dim];
                let mut val = dot1_dispatch(self.simd, xt, w_row) * lin.w.scale[r] + lin.b[r];
                if apply_gelu {
                    val = gelu(val);
                }
                yt[r] = val;
            }
            t += 1;
        }
    }

    fn ffn_and_norm_tokens(
        &self,
        tokens: Range<usize>,
        layer: &Layer,
        o: &[f32],
        x: &mut [f32],
        tmp_tile: &mut [f32],
        f_tile: &mut [f32],
    ) {
        let dim = self.header.dim;
        self.ffn_and_norm_slice(
            tokens.len(),
            layer,
            &o[tokens.start * dim..tokens.end * dim],
            &mut x[tokens.start * dim..tokens.end * dim],
            tmp_tile,
            f_tile,
        );
    }

    fn ffn_and_norm_slice(
        &self,
        count: usize,
        layer: &Layer,
        o: &[f32],
        x: &mut [f32],
        tmp_tile: &mut [f32],
        f_tile: &mut [f32],
    ) {
        let dim = self.header.dim;
        let ffn = self.header.ffn;
        let mut t = 0usize;
        while t < count {
            let b = (count - t).min(4);
            let o_blk = &o[t * dim..(t + b) * dim];
            let x_blk = &mut x[t * dim..(t + b) * dim];
            let tmp_blk = &mut tmp_tile[..b * dim];
            let f_blk = &mut f_tile[..b * ffn];

            self.apply_slice_tiled(&layer.o, o_blk, tmp_blk, b, false);
            for i in 0..b {
                let xr = &mut x_blk[i * dim..(i + 1) * dim];
                let tr = &tmp_blk[i * dim..(i + 1) * dim];
                for j in 0..dim {
                    xr[j] += tr[j];
                }
                layer_norm(&layer.n1, xr);
            }

            self.apply_slice_tiled(&layer.up, x_blk, f_blk, b, true);
            self.apply_slice_tiled(&layer.down, f_blk, tmp_blk, b, false);
            for i in 0..b {
                let xr = &mut x_blk[i * dim..(i + 1) * dim];
                let tr = &tmp_blk[i * dim..(i + 1) * dim];
                for j in 0..dim {
                    xr[j] += tr[j];
                }
                layer_norm(&layer.n2, xr);
            }

            t += b;
        }
    }
}

/// Low-latency spinning barrier for short-lived `std::thread::scope` phases.
/// Avoids futex/condvar wakeup overhead across the 36 barriers per encode call.
struct SpinBarrier {
    threads: usize,
    arrived: AtomicUsize,
    generation: AtomicUsize,
}

impl SpinBarrier {
    fn new(threads: usize) -> Self {
        Self {
            threads,
            arrived: AtomicUsize::new(0),
            generation: AtomicUsize::new(0),
        }
    }

    #[inline]
    fn wait(&self) {
        let gen = self.generation.load(Ordering::Acquire);
        if self.arrived.fetch_add(1, Ordering::AcqRel) + 1 == self.threads {
            self.arrived.store(0, Ordering::Relaxed);
            self.generation
                .store(gen.wrapping_add(1), Ordering::Release);
        } else {
            let mut spins = 0u32;
            while self.generation.load(Ordering::Acquire) == gen {
                spins = spins.wrapping_add(1);
                if spins < 2048 {
                    std::hint::spin_loop();
                } else {
                    std::thread::yield_now();
                }
            }
        }
    }
}

/// Thin wrapper permitting barrier-synchronized threads to write strictly
/// disjoint index ranges of a pre-allocated scratch `Vec<f32>`.
#[derive(Clone, Copy)]
struct SharedMutBuf {
    ptr: *mut f32,
    len: usize,
}

// SAFETY: Accesses are strictly partitioned into disjoint index ranges per
// thread and separated from shared reads by `std::sync::Barrier`.
unsafe impl Send for SharedMutBuf {}
unsafe impl Sync for SharedMutBuf {}

impl SharedMutBuf {
    fn new(slice: &mut [f32]) -> Self {
        Self {
            ptr: slice.as_mut_ptr(),
            len: slice.len(),
        }
    }

    /// SAFETY: Caller must guarantee no thread is concurrently mutating any
    /// element of this buffer.
    #[inline]
    unsafe fn as_slice(&self) -> &[f32] {
        std::slice::from_raw_parts(self.ptr, self.len)
    }

    /// SAFETY: Caller must guarantee `range.end <= self.len` and no other
    /// thread concurrently reads or writes any index in `range`.
    #[inline]
    #[allow(clippy::mut_from_ref)]
    unsafe fn slice_mut(&self, range: Range<usize>) -> &mut [f32] {
        debug_assert!(range.end <= self.len);
        std::slice::from_raw_parts_mut(self.ptr.add(range.start), range.end - range.start)
    }
}

fn split_range(total: usize, parts: usize, idx: usize) -> Range<usize> {
    let base = total / parts;
    let rem = total % parts;
    let start = idx * base + idx.min(rem);
    let len = base + usize::from(idx < rem);
    start..start + len
}

#[allow(clippy::too_many_arguments)]
fn attention_range(
    items: Range<usize>,
    q: &[f32],
    k: &[f32],
    v: &[f32],
    o: &mut [f32],
    n: usize,
    dim: usize,
    head_dim: usize,
) {
    let inv_sqrt = 1.0 / (head_dim as f32).sqrt();
    let mut attn = [0.0f32; MAX_TOKENS];

    for item in items {
        let h = item / n;
        let i = item % n;
        let h_off = h * head_dim;
        let qi = &q[i * dim + h_off..i * dim + h_off + head_dim];

        let mut top = f32::NEG_INFINITY;
        for j in 0..n {
            let kj = &k[j * dim + h_off..j * dim + h_off + head_dim];
            let score = dot_f32(qi, kj) * inv_sqrt;
            attn[j] = score;
            if score > top {
                top = score;
            }
        }
        let mut sum = 0.0f32;
        for a in &mut attn[..n] {
            *a = (*a - top).exp();
            sum += *a;
        }
        let inv_sum = 1.0 / sum;
        let out = &mut o[i * dim + h_off..i * dim + h_off + head_dim];
        out.fill(0.0);
        for (j, &a) in attn[..n].iter().enumerate() {
            let w = a * inv_sum;
            let vj = &v[j * dim + h_off..j * dim + h_off + head_dim];
            for c in 0..head_dim {
                out[c] += w * vj[c];
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn attention_range_shared(
    items: Range<usize>,
    q: &[f32],
    k: &[f32],
    v: &[f32],
    o: &SharedMutBuf,
    n: usize,
    dim: usize,
    head_dim: usize,
) {
    let inv_sqrt = 1.0 / (head_dim as f32).sqrt();
    let mut attn = [0.0f32; MAX_TOKENS];

    for item in items {
        let h = item / n;
        let i = item % n;
        let h_off = h * head_dim;
        let qi = &q[i * dim + h_off..i * dim + h_off + head_dim];

        let mut top = f32::NEG_INFINITY;
        for j in 0..n {
            let kj = &k[j * dim + h_off..j * dim + h_off + head_dim];
            let score = dot_f32(qi, kj) * inv_sqrt;
            attn[j] = score;
            if score > top {
                top = score;
            }
        }
        let mut sum = 0.0f32;
        for a in &mut attn[..n] {
            *a = (*a - top).exp();
            sum += *a;
        }
        let inv_sum = 1.0 / sum;
        // SAFETY: Each `item = h * n + i` maps bijectively to the disjoint
        // slice `[i * dim + h * head_dim .. +head_dim]`.
        let out = unsafe { o.slice_mut(i * dim + h_off..i * dim + h_off + head_dim) };
        out.fill(0.0);
        for (j, &a) in attn[..n].iter().enumerate() {
            let w = a * inv_sum;
            let vj = &v[j * dim + h_off..j * dim + h_off + head_dim];
            for c in 0..head_dim {
                out[c] += w * vj[c];
            }
        }
    }
}

#[inline]
fn layer_norm(norm: &Norm, x: &mut [f32]) {
    let d = x.len() as f32;
    let mut mean = 0.0f32;
    for &v in x.iter() {
        mean += v;
    }
    mean /= d;
    let mut var = 0.0f32;
    for &v in x.iter() {
        let diff = v - mean;
        var += diff * diff;
    }
    let inv_std = 1.0 / (var / d + LAYER_NORM_EPS).sqrt();
    for ((v, &g), &b) in x.iter_mut().zip(&norm.g).zip(&norm.b) {
        *v = (*v - mean) * inv_std * g + b;
    }
}

/// Pure-Rust single-precision `erf(x)` via Abramowitz & Stegun 7.1.26
/// (max absolute error < 1.5e-7 across all real inputs).
#[inline]
fn erf_f32(x: f32) -> f32 {
    let sign = if x < 0.0 { -1.0f32 } else { 1.0f32 };
    let a = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * a);
    let poly = t
        * (0.254_829_6
            + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152 + t * 1.061_405_4))));
    sign * (1.0 - poly * (-a * a).exp())
}

#[inline]
fn gelu(x: f32) -> f32 {
    0.5 * x * (1.0 + erf_f32(x * std::f32::consts::FRAC_1_SQRT_2))
}

#[inline]
fn dot_f32(a: &[f32], b: &[f32]) -> f32 {
    let mut s = 0.0f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        s += x * y;
    }
    s
}

#[inline]
fn dot1_scalar(x: &[f32], w: &[u8]) -> f32 {
    let mut s = 0.0f32;
    for (&xv, &wv) in x.iter().zip(w.iter()) {
        s += xv * (wv as i8) as f32;
    }
    s
}

#[inline]
fn dot4_scalar(x0: &[f32], x1: &[f32], x2: &[f32], x3: &[f32], w: &[u8]) -> [f32; 4] {
    let mut s0 = 0.0f32;
    let mut s1 = 0.0f32;
    let mut s2 = 0.0f32;
    let mut s3 = 0.0f32;
    for c in 0..w.len() {
        let wf = (w[c] as i8) as f32;
        s0 += x0[c] * wf;
        s1 += x1[c] * wf;
        s2 += x2[c] * wf;
        s3 += x3[c] * wf;
    }
    [s0, s1, s2, s3]
}

#[inline]
fn dot1_dispatch(simd: SimdKind, x: &[f32], w: &[u8]) -> f32 {
    debug_assert_eq!(x.len(), w.len());
    match simd {
        SimdKind::Scalar => dot1_scalar(x, w),
        #[cfg(target_arch = "x86_64")]
        SimdKind::Avx2 => {
            // SAFETY: `SimdKind::Avx2` is only set when `avx2` and `fma` are
            // detected at runtime.
            unsafe { dot1_avx2(x, w) }
        }
        #[cfg(target_arch = "x86_64")]
        SimdKind::Avx512 => {
            // SAFETY: `SimdKind::Avx512` is only set when `avx512f` is
            // detected at runtime.
            unsafe { dot1_avx512(x, w) }
        }
    }
}

#[inline]
fn dot4_dispatch(
    simd: SimdKind,
    x0: &[f32],
    x1: &[f32],
    x2: &[f32],
    x3: &[f32],
    w: &[u8],
) -> [f32; 4] {
    debug_assert_eq!(x0.len(), w.len());
    debug_assert_eq!(x1.len(), w.len());
    debug_assert_eq!(x2.len(), w.len());
    debug_assert_eq!(x3.len(), w.len());
    match simd {
        SimdKind::Scalar => dot4_scalar(x0, x1, x2, x3, w),
        #[cfg(target_arch = "x86_64")]
        SimdKind::Avx2 => {
            // SAFETY: `SimdKind::Avx2` is only set when `avx2` and `fma` are
            // detected at runtime.
            unsafe { dot4_avx2(x0, x1, x2, x3, w) }
        }
        #[cfg(target_arch = "x86_64")]
        SimdKind::Avx512 => {
            // SAFETY: `SimdKind::Avx512` is only set when `avx512f` is
            // detected at runtime.
            unsafe { dot4_avx512(x0, x1, x2, x3, w) }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn hsum256_ps(v: std::arch::x86_64::__m256) -> f32 {
    use std::arch::x86_64::*;
    let hi = _mm256_extractf128_ps(v, 1);
    let lo = _mm256_castps256_ps128(v);
    let sum = _mm_add_ps(lo, hi);
    let shuf = _mm_movehl_ps(sum, sum);
    let sum = _mm_add_ps(sum, shuf);
    let shuf = _mm_shuffle_ps(sum, sum, 1);
    _mm_cvtss_f32(_mm_add_ss(sum, shuf))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot1_avx2(x: &[f32], w: &[u8]) -> f32 {
    use std::arch::x86_64::*;
    let len = w.len();
    let mut acc0 = _mm256_setzero_ps();
    let mut acc1 = _mm256_setzero_ps();
    let mut c = 0usize;
    let xp = x.as_ptr();
    let wp = w.as_ptr();
    while c + 16 <= len {
        let w8_0 = _mm_loadl_epi64(wp.add(c).cast::<__m128i>());
        let wf_0 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(w8_0));
        acc0 = _mm256_fmadd_ps(_mm256_loadu_ps(xp.add(c)), wf_0, acc0);

        let w8_1 = _mm_loadl_epi64(wp.add(c + 8).cast::<__m128i>());
        let wf_1 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(w8_1));
        acc1 = _mm256_fmadd_ps(_mm256_loadu_ps(xp.add(c + 8)), wf_1, acc1);
        c += 16;
    }
    let mut acc = _mm256_add_ps(acc0, acc1);
    while c + 8 <= len {
        let w8 = _mm_loadl_epi64(wp.add(c).cast::<__m128i>());
        let wf = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(w8));
        acc = _mm256_fmadd_ps(_mm256_loadu_ps(xp.add(c)), wf, acc);
        c += 8;
    }
    let mut sum = hsum256_ps(acc);
    while c < len {
        sum += *xp.add(c) * (*wp.add(c) as i8) as f32;
        c += 1;
    }
    sum
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot4_avx2(x0: &[f32], x1: &[f32], x2: &[f32], x3: &[f32], w: &[u8]) -> [f32; 4] {
    use std::arch::x86_64::*;
    let len = w.len();
    let mut a0 = _mm256_setzero_ps();
    let mut a1 = _mm256_setzero_ps();
    let mut a2 = _mm256_setzero_ps();
    let mut a3 = _mm256_setzero_ps();
    let mut c = 0usize;
    let p0 = x0.as_ptr();
    let p1 = x1.as_ptr();
    let p2 = x2.as_ptr();
    let p3 = x3.as_ptr();
    let wp = w.as_ptr();
    while c + 8 <= len {
        let w8 = _mm_loadl_epi64(wp.add(c).cast::<__m128i>());
        let wf = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(w8));
        a0 = _mm256_fmadd_ps(_mm256_loadu_ps(p0.add(c)), wf, a0);
        a1 = _mm256_fmadd_ps(_mm256_loadu_ps(p1.add(c)), wf, a1);
        a2 = _mm256_fmadd_ps(_mm256_loadu_ps(p2.add(c)), wf, a2);
        a3 = _mm256_fmadd_ps(_mm256_loadu_ps(p3.add(c)), wf, a3);
        c += 8;
    }
    let mut s0 = hsum256_ps(a0);
    let mut s1 = hsum256_ps(a1);
    let mut s2 = hsum256_ps(a2);
    let mut s3 = hsum256_ps(a3);
    while c < len {
        let wf = (*wp.add(c) as i8) as f32;
        s0 += *p0.add(c) * wf;
        s1 += *p1.add(c) * wf;
        s2 += *p2.add(c) * wf;
        s3 += *p3.add(c) * wf;
        c += 1;
    }
    [s0, s1, s2, s3]
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn dot1_avx512(x: &[f32], w: &[u8]) -> f32 {
    use std::arch::x86_64::*;
    let len = w.len();
    let mut acc0 = _mm512_setzero_ps();
    let mut acc1 = _mm512_setzero_ps();
    let mut c = 0usize;
    let xp = x.as_ptr();
    let wp = w.as_ptr();
    while c + 32 <= len {
        let w16_0 = _mm_loadu_si128(wp.add(c).cast::<__m128i>());
        let wf_0 = _mm512_cvtepi32_ps(_mm512_cvtepi8_epi32(w16_0));
        acc0 = _mm512_fmadd_ps(_mm512_loadu_ps(xp.add(c)), wf_0, acc0);

        let w16_1 = _mm_loadu_si128(wp.add(c + 16).cast::<__m128i>());
        let wf_1 = _mm512_cvtepi32_ps(_mm512_cvtepi8_epi32(w16_1));
        acc1 = _mm512_fmadd_ps(_mm512_loadu_ps(xp.add(c + 16)), wf_1, acc1);
        c += 32;
    }
    let mut acc = _mm512_add_ps(acc0, acc1);
    while c + 16 <= len {
        let w16 = _mm_loadu_si128(wp.add(c).cast::<__m128i>());
        let wf = _mm512_cvtepi32_ps(_mm512_cvtepi8_epi32(w16));
        acc = _mm512_fmadd_ps(_mm512_loadu_ps(xp.add(c)), wf, acc);
        c += 16;
    }
    let mut sum = _mm512_reduce_add_ps(acc);
    while c < len {
        sum += *xp.add(c) * (*wp.add(c) as i8) as f32;
        c += 1;
    }
    sum
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn dot4_avx512(x0: &[f32], x1: &[f32], x2: &[f32], x3: &[f32], w: &[u8]) -> [f32; 4] {
    use std::arch::x86_64::*;
    let len = w.len();
    let mut a0 = _mm512_setzero_ps();
    let mut a1 = _mm512_setzero_ps();
    let mut a2 = _mm512_setzero_ps();
    let mut a3 = _mm512_setzero_ps();
    let mut c = 0usize;
    let p0 = x0.as_ptr();
    let p1 = x1.as_ptr();
    let p2 = x2.as_ptr();
    let p3 = x3.as_ptr();
    let wp = w.as_ptr();
    while c + 16 <= len {
        let w16 = _mm_loadu_si128(wp.add(c).cast::<__m128i>());
        let wf = _mm512_cvtepi32_ps(_mm512_cvtepi8_epi32(w16));
        a0 = _mm512_fmadd_ps(_mm512_loadu_ps(p0.add(c)), wf, a0);
        a1 = _mm512_fmadd_ps(_mm512_loadu_ps(p1.add(c)), wf, a1);
        a2 = _mm512_fmadd_ps(_mm512_loadu_ps(p2.add(c)), wf, a2);
        a3 = _mm512_fmadd_ps(_mm512_loadu_ps(p3.add(c)), wf, a3);
        c += 16;
    }
    let mut s0 = _mm512_reduce_add_ps(a0);
    let mut s1 = _mm512_reduce_add_ps(a1);
    let mut s2 = _mm512_reduce_add_ps(a2);
    let mut s3 = _mm512_reduce_add_ps(a3);
    while c < len {
        let wf = (*wp.add(c) as i8) as f32;
        s0 += *p0.add(c) * wf;
        s1 += *p1.add(c) * wf;
        s2 += *p2.add(c) * wf;
        s3 += *p3.add(c) * wf;
        c += 1;
    }
    [s0, s1, s2, s3]
}

// ---------------------------------------------------------------------------
// WordPiece normalization & text reconstruction
// ---------------------------------------------------------------------------

/// Fold accents in Latin-1 Supplement (`U+00C0..=U+00FF`) and Latin Extended-A
/// (`U+0100..=U+017F`) matching Unicode NFD + strip combining marks + lowercase.
/// Letters without an ASCII NFD decomposition (`ß`, `æ`, `ø`, `ð`, `þ`, `œ`,
/// `ł`, `đ`) are preserved as lowercase because they exist directly in BERT's
/// WordPiece vocabulary.
#[inline]
fn fold_latin_accent(c: char) -> Option<char> {
    match c as u32 {
        0x00C0..=0x00C5 | 0x00E0..=0x00E5 | 0x0100..=0x0105 => Some('a'),
        0x00C7 | 0x00E7 | 0x0106..=0x010D => Some('c'),
        0x010E..=0x010F => Some('d'),
        0x00C8..=0x00CB | 0x00E8..=0x00EB | 0x0112..=0x011B => Some('e'),
        0x011C..=0x0123 => Some('g'),
        0x0124..=0x0125 => Some('h'),
        0x00CC..=0x00CF | 0x00EC..=0x00EF | 0x0128..=0x0130 => Some('i'),
        0x0134..=0x0135 => Some('j'),
        0x0136..=0x0137 => Some('k'),
        0x0139..=0x013E => Some('l'),
        0x00D1 | 0x00F1 | 0x0143..=0x0148 => Some('n'),
        0x00D2..=0x00D6 | 0x00F2..=0x00F6 | 0x014C..=0x0151 => Some('o'),
        0x0154..=0x0159 => Some('r'),
        0x015A..=0x0161 => Some('s'),
        0x0162..=0x0165 => Some('t'),
        0x00D9..=0x00DC | 0x00F9..=0x00FC | 0x0168..=0x0173 => Some('u'),
        0x0174..=0x0175 => Some('w'),
        0x00DD | 0x00FD | 0x00FF | 0x0176..=0x0178 => Some('y'),
        0x0179..=0x017E => Some('z'),
        _ => None,
    }
}

/// Lowercase a word, fold Latin-1 & Latin Extended-A accents, strip combining
/// diacritical marks, and normalize curly apostrophes (`‘`/`’`) to `'`.
pub(crate) fn fold_word(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for c in word.chars() {
        if ('\u{0300}'..='\u{036F}').contains(&c) {
            continue;
        }
        if c == '\u{2018}' || c == '\u{2019}' {
            out.push('\'');
        } else if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
        } else if let Some(base) = fold_latin_accent(c) {
            out.push(base);
        } else {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
        }
    }
    out
}

/// Punctuation characters that split WordPiece spans into standalone tokens.
/// Covers ASCII punctuation plus Unicode curly quotes, dashes, ellipsis,
/// guillemets, and common CJK/fullwidth punctuation so words adjacent to
/// Unicode punctuation (e.g. `“hello”`, `well—actually`, `wait…`) tokenize
/// into real pieces instead of `[UNK]`.
#[inline]
pub(crate) fn is_wordpiece_punct(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(
            c,
            '\u{00A1}'
                | '\u{00AB}'
                | '\u{00B7}'
                | '\u{00BB}'
                | '\u{00BF}'
                | '\u{2010}'..='\u{2027}'
                | '\u{2030}'..='\u{205E}'
                | '\u{3001}'..='\u{3003}'
                | '\u{3008}'..='\u{3011}'
                | '\u{3014}'..='\u{301B}'
                | '\u{FF01}'..='\u{FF0F}'
                | '\u{FF1A}'..='\u{FF20}'
                | '\u{FF3B}'..='\u{FF40}'
                | '\u{FF5B}'..='\u{FF65}'
        )
}

#[inline]
fn ends_sentence(c: char) -> bool {
    matches!(c, '.' | '?' | '!')
}

/// Rebuild the cleaned sentence from `words` and their keep probabilities,
/// matching `clean.c`'s capitalization and sentence-terminator preservation
/// with UTF-8 safe character handling.
pub(crate) fn reconstruct_text(
    original: &str,
    words: &[&str],
    scores: &[f32],
    threshold: f32,
) -> String {
    debug_assert_eq!(words.len(), scores.len());
    if words.is_empty() {
        return original.to_string();
    }

    let first_starts_upper = words[0].chars().next().is_some_and(char::is_uppercase);
    let mut out = String::with_capacity(original.len());
    let mut kept = 0usize;
    let mut start = true;
    let mut cut = false;

    for (i, &word) in words.iter().enumerate() {
        let Some(last) = word.chars().next_back() else {
            continue;
        };
        if scores[i] < threshold {
            // A removed word leaves its sentence terminator behind when a
            // sentence follows (or at end of utterance).
            let next_starts_upper =
                i + 1 == words.len() || words[i + 1].chars().next().is_some_and(char::is_uppercase);
            if ends_sentence(last)
                && kept > 0
                && !out.chars().next_back().is_some_and(ends_sentence)
                && next_starts_upper
            {
                while out.ends_with([',', ';']) {
                    out.pop();
                }
                out.push(last);
                start = true;
            }
            cut = true;
            continue;
        }

        if kept > 0 {
            out.push(' ');
        }

        let should_cap = start && cut && (kept > 0 || first_starts_upper);
        if should_cap {
            let mut chars = word.chars();
            if let Some(first) = chars.next() {
                let rest = chars.as_str();
                if first.is_lowercase() && !rest.chars().any(char::is_uppercase) {
                    for uc in first.to_uppercase() {
                        out.push(uc);
                    }
                    out.push_str(rest);
                } else {
                    out.push_str(word);
                }
            }
        } else {
            out.push_str(word);
        }

        kept += 1;
        start = ends_sentence(last);
        cut = false;
    }

    if kept == 0 {
        original.to_string()
    } else {
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Build a minimal valid `DCL1` binary model in memory for unit tests.
    ///
    /// With zeroed encoder weights and LayerNorm gamma=0, every token hidden
    /// state after the encoder equals the last LayerNorm's `beta` vector
    /// (constant), OR with identity-like weights the head directly reflects
    /// token embeddings! Here we let callers provide per-token keep logits via
    /// the embedding + head:
    /// - `word_emb[tid][0]` = desired logit (quantized to int8 with scale 1/10)
    /// - `pos_emb` = 0, `token_type` = 0
    /// - `emb_norm` gamma = 1, beta = 0; `emb_project` = identity
    /// - attention / FFN weights = 0, LayerNorms pass through residual with
    ///   gamma = 1, beta = 0; wait: LayerNorm normalizes mean=0, var=1, so for
    ///   a clean deterministic 2-dim test we set `dim = 2`, `word_emb[tid] = [+a, -a]`
    ///   -> LayerNorm preserves sign (`[+1, -1]` for keep, `[-1, +1]` for delete)!
    /// - `head.w = [+2, -2]` (quantized), `head.b = [0]` -> keep tokens get
    ///   logit `+4` (sigmoid ~0.98), delete tokens get logit `-4` (sigmoid ~0.02)!
    pub(crate) fn build_synthetic_dcl1(
        vocab: &[&str],
        delete_tokens: &[&str],
        positions: usize,
        threshold: f32,
    ) -> Vec<u8> {
        let emb = 2usize;
        let dim = 2usize;
        let layers = 1usize;
        let heads = 1usize;
        let ffn = 2usize;

        let mut vocab_bytes = Vec::new();
        for piece in vocab {
            vocab_bytes.extend_from_slice(piece.as_bytes());
            vocab_bytes.push(0);
        }
        let vb_len = vocab_bytes.len();

        let mut out = Vec::new();
        out.extend_from_slice(&MAGIC_U32.to_le_bytes());
        for v in [vocab.len(), emb, dim, layers, heads, ffn, positions, vb_len] {
            out.extend_from_slice(&(v as i32).to_le_bytes());
        }
        out.extend_from_slice(&threshold.to_le_bytes());
        out.extend_from_slice(&vocab_bytes);
        while out.len() % 4 != 0 {
            out.push(0);
        }

        let push_vec = |buf: &mut Vec<u8>, vals: &[f32]| {
            for &v in vals {
                buf.extend_from_slice(&v.to_le_bytes());
            }
        };
        let push_mat = |buf: &mut Vec<u8>, scales: &[f32], q: &[i8]| {
            push_vec(buf, scales);
            for &b in q {
                buf.push(b as u8);
            }
            while buf.len() % 4 != 0 {
                buf.push(0);
            }
        };
        let push_zero_lin = |buf: &mut Vec<u8>, in_d: usize, out_d: usize| {
            push_mat(buf, &vec![1.0; out_d], &vec![0i8; out_d * in_d]);
            push_vec(buf, &vec![0.0; out_d]);
        };
        let push_id_lin = |buf: &mut Vec<u8>, d: usize| {
            let mut q = vec![0i8; d * d];
            for i in 0..d {
                q[i * d + i] = 1;
            }
            push_mat(buf, &vec![1.0; d], &q);
            push_vec(buf, &vec![0.0; d]);
        };
        let push_id_norm = |buf: &mut Vec<u8>, d: usize| {
            push_vec(buf, &vec![1.0; d]);
            push_vec(buf, &vec![0.0; d]);
        };

        // word_emb: [+1, -1] for keep, [-1, +1] for delete
        let mut we_q = Vec::with_capacity(vocab.len() * emb);
        for piece in vocab {
            if delete_tokens.contains(piece) {
                we_q.extend_from_slice(&[-10i8, 10i8]);
            } else {
                we_q.extend_from_slice(&[10i8, -10i8]);
            }
        }
        push_mat(&mut out, &vec![0.1; vocab.len()], &we_q);
        // pos_emb = 0
        push_mat(&mut out, &vec![1.0; positions], &vec![0i8; positions * emb]);
        // token_type = 0
        push_vec(&mut out, &[0.0; 2]);
        // emb_norm = identity, emb_project = identity
        push_id_norm(&mut out, emb);
        push_id_lin(&mut out, dim);

        // 1 layer: zero attention & FFN deltas, identity norms -> preserves [+1, -1] vs [-1, +1]
        for _ in 0..4 {
            push_zero_lin(&mut out, dim, dim);
        }
        push_id_norm(&mut out, dim);
        push_zero_lin(&mut out, dim, ffn);
        push_zero_lin(&mut out, ffn, dim);
        push_id_norm(&mut out, dim);

        // head: w = [+2, -2], b = 0 -> keep gets +4, delete gets -4
        push_mat(&mut out, &[1.0], &[2i8, -2i8]);
        push_vec(&mut out, &[0.0]);
        out
    }

    fn base_vocab() -> Vec<&'static str> {
        vec![
            "[PAD]", "[UNK]", "[CLS]", "[SEP]", "um", "uh", "like", "hello", "world", "we",
            "should", "meet", "cafe", "naive", "resume", "cesky", "skoda", "don", "'", "t", ",",
            ".", "!", "?", "“", "”", "—", "–", "…", "##ing", "go", "über", "uber",
        ]
    }

    #[test]
    fn rejects_corrupt_and_truncated_models() {
        assert_eq!(
            ElectraCleaner::from_bytes(b"short").unwrap_err(),
            ElectraError::Truncated
        );

        let good = build_synthetic_dcl1(&base_vocab(), &["um"], 16, 0.5);
        assert!(ElectraCleaner::from_bytes(&good).is_ok());

        // Bad magic
        let mut bad_magic = good.clone();
        bad_magic[0] = b'X';
        assert_eq!(
            ElectraCleaner::from_bytes(&bad_magic).unwrap_err(),
            ElectraError::Format
        );

        // Truncated by 1 byte
        assert!(matches!(
            ElectraCleaner::from_bytes(&good[..good.len() - 1]).unwrap_err(),
            ElectraError::Size { .. }
        ));

        // Extra trailing byte
        let mut oversized = good.clone();
        oversized.push(0);
        assert!(matches!(
            ElectraCleaner::from_bytes(&oversized).unwrap_err(),
            ElectraError::Size { .. }
        ));

        // dim not divisible by heads
        let mut bad_heads = good.clone();
        bad_heads[20..24].copy_from_slice(&3i32.to_le_bytes());
        assert!(matches!(
            ElectraCleaner::from_bytes(&bad_heads).unwrap_err(),
            ElectraError::InvalidHeader(_)
        ));

        // NaN threshold
        let mut nan_thresh = good.clone();
        nan_thresh[36..40].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(matches!(
            ElectraCleaner::from_bytes(&nan_thresh).unwrap_err(),
            ElectraError::InvalidHeader(_)
        ));

        // Huge dimensions must never panic or wrap: either Size or InvalidHeader
        let mut huge = good.clone();
        huge[4..8].copy_from_slice(&i32::MAX.to_le_bytes());
        huge[8..12].copy_from_slice(&i32::MAX.to_le_bytes());
        assert!(matches!(
            ElectraCleaner::from_bytes(&huge).unwrap_err(),
            ElectraError::Size { .. } | ElectraError::InvalidHeader(_)
        ));

        // Dimensions whose product overflows 64-bit usize cleanly return InvalidHeader
        let mut overflow = good.clone();
        overflow[12..16].copy_from_slice(&i32::MAX.to_le_bytes()); // dim
        overflow[16..20].copy_from_slice(&i32::MAX.to_le_bytes()); // layers
        overflow[24..28].copy_from_slice(&i32::MAX.to_le_bytes()); // ffn
        assert!(matches!(
            ElectraCleaner::from_bytes(&overflow).unwrap_err(),
            ElectraError::InvalidHeader(_)
        ));
    }

    #[test]
    fn validate_file_matches_from_file() {
        let good = build_synthetic_dcl1(&base_vocab(), &["um"], 16, 0.5);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cleanup.bin");
        std::fs::write(&path, &good).unwrap();
        ElectraCleaner::validate_file(&path).unwrap();
        let loaded = ElectraCleaner::from_file(&path).unwrap();
        assert_eq!(loaded.clean("Um, we should meet."), "We should meet.");

        // Truncate on disk and ensure validate_file catches it
        std::fs::write(&path, &good[..good.len() - 4]).unwrap();
        assert!(matches!(
            ElectraCleaner::validate_file(&path).unwrap_err(),
            ElectraError::Size { .. }
        ));
    }

    #[test]
    fn folds_latin1_and_latin_extended_a_and_combining_marks() {
        assert_eq!(fold_word("Café"), "cafe");
        assert_eq!(fold_word("naïve"), "naive");
        assert_eq!(fold_word("RÉSUMÉ"), "resume");
        assert_eq!(fold_word("Český"), "cesky");
        assert_eq!(fold_word("Škoda"), "skoda");
        assert_eq!(fold_word("Dvořák"), "dvorak");
        assert_eq!(fold_word("İstanbul"), "istanbul");
        assert_eq!(fold_word("Żółć"), "zołc"); // ł has no NFD decomposition
        assert_eq!(fold_word("e\u{0301}clair"), "eclair"); // NFD combining acute
        assert_eq!(fold_word("don’t"), "don't");
        assert_eq!(fold_word("‘quoted’"), "'quoted'");
    }

    #[test]
    fn unicode_punctuation_splits_cleanly_without_unk() {
        let model = build_synthetic_dcl1(&base_vocab(), &["um"], 32, 0.5);
        let cleaner = ElectraCleaner::from_bytes(&model).unwrap();

        let tokenize = |w: &str| {
            let mut ids = Vec::new();
            cleaner.tokenize_word(w, &mut ids);
            ids
        };

        let unk = cleaner.unk_id;
        for word in [
            "“hello”",
            "hello—world",
            "hello–world",
            "hello…",
            "don’t",
            "Café!",
            "Český",
            "Škoda",
            "going",
        ] {
            let ids = tokenize(word);
            assert!(
                !ids.is_empty() && !ids.contains(&unk),
                "word {word:?} produced UNK: {ids:?}"
            );
        }
        // Verify exact token splits on curly quotes and em-dash
        assert_eq!(
            tokenize("“hello”"),
            vec![
                cleaner.vocab["“"],
                cleaner.vocab["hello"],
                cleaner.vocab["”"]
            ]
        );
        assert_eq!(
            tokenize("hello—world"),
            vec![
                cleaner.vocab["hello"],
                cleaner.vocab["—"],
                cleaner.vocab["world"]
            ]
        );
    }

    #[test]
    fn sentence_capitalization_and_trailing_punctuation_preserved_utf8_safe() {
        let words = ["Um,", "über", "world,", "uh.", "Um,", "we", "go."];
        let scores = [0.1, 0.9, 0.9, 0.1, 0.1, 0.9, 0.9];
        assert_eq!(
            reconstruct_text("Um, über world, uh. Um, we go.", &words, &scores, 0.5),
            "Über world. We go."
        );

        // Lowercase opening stays lowercase when opening filler is cut
        let words2 = ["um,", "we", "go."];
        let scores2 = [0.1, 0.9, 0.9];
        assert_eq!(
            reconstruct_text("um, we go.", &words2, &scores2, 0.5),
            "we go."
        );

        // Never erase entire utterance if all words score below threshold
        let all_cut = [0.1, 0.1];
        assert_eq!(
            reconstruct_text("um uh", &["um", "uh"], &all_cut, 0.5),
            "um uh"
        );

        // Preserves camelCase brand names like iPhone when promoted to start
        let brand = ["Um,", "iPhone", "works."];
        let brand_scores = [0.1, 0.9, 0.9];
        assert_eq!(
            reconstruct_text("Um, iPhone works.", &brand, &brand_scores, 0.5),
            "iPhone works."
        );
    }

    #[test]
    fn windows_long_text_on_sentence_boundaries() {
        // Tiny position limit (positions = 8 -> at most 6 wordpieces per window)
        // forces multiple windows across sentences.
        let model = build_synthetic_dcl1(&base_vocab(), &["um", "uh"], 8, 0.5);
        let cleaner = ElectraCleaner::from_bytes(&model).unwrap();
        let input = "Um, we meet. Uh, hello world. Um, we go.";
        assert_eq!(cleaner.clean(input), "We meet. Hello world. We go.");
    }

    #[test]
    fn single_and_multi_threaded_match() {
        let model = build_synthetic_dcl1(&base_vocab(), &["um", "uh"], 32, 0.5);
        let st = ElectraCleaner::from_bytes(&model).unwrap().with_threads(1);
        let mt = ElectraCleaner::from_bytes(&model).unwrap().with_threads(4);
        let words = ["Um,", "hello", "uh", "world."];
        let s1 = st.score_words(&words).unwrap();
        let s2 = mt.score_words(&words).unwrap();
        for (a, b) in s1.iter().zip(s2.iter()) {
            assert!((a - b).abs() < 1e-6, "{a} vs {b}");
        }
    }

    #[test]
    fn erf_approximation_matches_known_values() {
        for (x, expected) in [
            (0.0f32, 0.0f32),
            (0.5, 0.520_499_9),
            (1.0, 0.842_700_8),
            (-1.0, -0.842_700_8),
            (2.0, 0.995_322_3),
            (3.0, 0.999_977_9),
        ] {
            let got = erf_f32(x);
            assert!(
                (got - expected).abs() < 1e-6,
                "erf({x}) = {got}, expected {expected}"
            );
        }
    }

    /// Parity & warm resident latency check against `/tmp/omarchy-bench/cleanup.bin`
    /// when present on disk. Run with:
    /// `cargo test --release --lib electra_cleanup::tests::real_cleanup_bin_parity_and_latency -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_cleanup_bin_parity_and_latency() {
        let path = Path::new("/tmp/omarchy-bench/cleanup.bin");
        assert!(path.exists(), "missing test model at {}", path.display());

        let t_load = std::time::Instant::now();
        let cleaner = ElectraCleaner::from_file(path).expect("load cleanup.bin");
        let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
        eprintln!(
            "Loaded cleanup.bin in {load_ms:.1} ms (simd={:?}, threads={})",
            cleaner.simd, cleaner.num_threads
        );

        let cases = [
            (
                "Um, I think we should meet at four thirty p.m. on Tuesday.",
                "I think we should meet at four thirty p.m. on Tuesday.",
            ),
            ("I actually like it.", "I actually like it."),
            ("Send it to, send it to Maria.", "Send it to Maria."),
            ("I need a flight no I need a hotel.", "I need a hotel."),
            (
                "Well, uh, I was going to say, you know, we should probably ship it on Wednesday instead of, uh, Tuesday.",
                "I was going to say, we should probably ship it on Wednesday instead of, Tuesday.",
            ),
            (
                "Wait, no, actually let's cancel the meeting.",
                "Wait, no, actually let's cancel the meeting.",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(cleaner.clean(input), expected, "input: {input}");
        }

        let long_95 = "So, um, we talked to the team yesterday and, uh, they said the migration is, is mostly done, although there are still, like, a couple of edge cases we need to sort out before Friday. Specifically, the, the staging database had some stale records from last month that caused the, caused the verification job to fail twice overnight. Once we cleared those out and re-ran the script, everything passed cleanly, so, uh, I think we are in pretty good shape to roll this out next week as long as nobody finds any regressions during QA tomorrow afternoon.";
        let expected_95 = "So, we talked to the team yesterday and, they said the migration is mostly done, although there are still, a couple of edge cases we need to sort out before Friday. Specifically, the staging database had some stale records from last month that caused the verification job to fail twice overnight. Once we cleared those out and re-ran the script, everything passed cleanly, so, I think we are in pretty good shape to roll this out next week as long as nobody finds any regressions during QA tomorrow afternoon.";
        assert_eq!(cleaner.clean(long_95), expected_95);

        // Verify scalar 1-thread scores match multi-threaded SIMD scores on real weights
        let mut scalar_cleaner = ElectraCleaner::from_file(path).expect("load scalar");
        scalar_cleaner.simd = SimdKind::Scalar;
        scalar_cleaner.num_threads = 1;
        let sample_words: Vec<&str> = "Um, I think we should meet on Tuesday."
            .split_whitespace()
            .collect();
        let s_simd = cleaner.score_words(&sample_words).unwrap();
        let s_scalar = scalar_cleaner.score_words(&sample_words).unwrap();
        for (a, b) in s_simd.iter().zip(s_scalar.iter()) {
            assert!((a - b).abs() < 1e-4, "SIMD {a} vs scalar {b}");
        }

        // Verify Unicode punctuation and accents tokenize cleanly without [UNK]
        // on the real cleanup.bin vocabulary and clean properly.
        for word in ["“hello”", "Maria—she’s", "café…", "naïve", "Český"] {
            let mut ids = Vec::new();
            cleaner.tokenize_word(word, &mut ids);
            assert!(
                !ids.is_empty() && !ids.contains(&cleaner.unk_id),
                "real cleanup.bin produced [UNK] for {word:?}: {ids:?}"
            );
        }
        assert_eq!(
            cleaner.clean("Send it to, send it to Maria—she’s at the café…"),
            "Send it to Maria—she’s at the café…"
        );

        // Warm resident latency benchmark (15-word & 95-word inputs)
        let short_15 =
            "Um, I think we should probably meet at four thirty p.m. on Tuesday afternoon.";
        for _ in 0..3 {
            let _ = cleaner.clean(short_15);
            let _ = cleaner.clean(long_95);
        }

        let iters = 20;
        let t15 = std::time::Instant::now();
        for _ in 0..iters {
            let _ = cleaner.clean(short_15);
        }
        let ms_15 = t15.elapsed().as_secs_f64() * 1000.0 / iters as f64;

        let t95 = std::time::Instant::now();
        for _ in 0..iters {
            let _ = cleaner.clean(long_95);
        }
        let ms_95 = t95.elapsed().as_secs_f64() * 1000.0 / iters as f64;

        eprintln!("Warm resident latency: 15-word = {ms_15:.2} ms, 95-word = {ms_95:.2} ms");
    }
}
