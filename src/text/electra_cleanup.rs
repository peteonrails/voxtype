//! Native pure-Rust ELECTRA / multilingual BERT int8 keep/delete disfluency cleaner.
//!
//! Ported from Omarchy's `clean.c` (MIT) and supports both binary formats:
//! - `DCL1` (`0x314c4344`, 40-byte header): English-only uncased ELECTRA-base
//!   encoder with factorized embedding projection (`emb -> dim`).
//! - `DCL2` (`0x324c4344`, 36-byte header): Multilingual 14-language cased BERT
//!   encoder (`emb == dim`, no `token_type` or `emb_project`), CJK
//!   character-as-word splitting with spacing preservation, and multi-script
//!   sentence boundaries (`.?!؟。？！`).
//!
//! Each spoken word is scored with a keep probability; words below the model's
//! threshold are dropped while preserving sentence capitalization, spacing, and
//! trailing punctuation. Because the model can only delete words, it never
//! hallucinates or rewrites.
//!
//! Linear layers quantize token activations to `u8` (offset 128) and execute
//! `u8 × i8` dot products with precomputed per-row weight sums (`sum(q)`),
//! looping weight rows outer / tokens inner across AVX-512 VNNI, AVX-VNNI,
//! exact non-saturating AVX2, or portable scalar kernels.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use thiserror::Error;

/// File magic for English-only `DCL1` (`0x314c4344` little-endian = `"DCL1"`).
pub const MAGIC: [u8; 4] = *b"DCL1";
/// File magic for `DCL1` as a little-endian `u32`.
pub const MAGIC_U32: u32 = 0x314c_4344;
/// File magic for multilingual `DCL2` (`0x324c4344` little-endian = `"DCL2"`).
pub const MAGIC_DCL2: [u8; 4] = *b"DCL2";
/// File magic for `DCL2` as a little-endian `u32`.
pub const MAGIC_DCL2_U32: u32 = 0x324c_4344;
/// `DCL1` fixed header size in bytes (`9 * i32 + f32`).
pub const HEADER_LEN: usize = 40;
/// `DCL2` fixed header size in bytes (`8 * i32 + f32`, no `emb` field).
pub const HEADER_LEN_DCL2: usize = 36;
/// Maximum WordPiece tokens per inference window (including `[CLS]` and `[SEP]`).
pub const MAX_TOKENS: usize = 256;
/// Maximum input characters per WordPiece sub-word (matches BERT `max_input_chars_per_word`).
const MAX_WORDPIECE_CHARS: usize = 100;
/// Maximum bytes per greedy multilingual WordPiece step (matches `clean.c` `DCL2`).
const MAX_DCL2_PIECE_BYTES: usize = 64;
/// Default thread cap (matches `clean.c` cap of 8 threads).
const MAX_THREADS: usize = 8;
/// LayerNorm epsilon (matches BERT/ELECTRA and `clean.c`).
const LAYER_NORM_EPS: f32 = 1e-12;

/// Binary format version of a loaded cleanup model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElectraFormat {
    /// `DCL1`: English-only uncased ELECTRA with `emb -> dim` projection.
    Dcl1,
    /// `DCL2`: 14-language cased BERT encoder without `emb` projection.
    Dcl2,
}

impl ElectraFormat {
    /// Sniff format from the first 4 magic bytes.
    pub fn from_magic(magic: &[u8]) -> Option<Self> {
        if magic.len() < 4 {
            return None;
        }
        match u32::from_le_bytes(magic[0..4].try_into().unwrap()) {
            MAGIC_U32 => Some(Self::Dcl1),
            MAGIC_DCL2_U32 => Some(Self::Dcl2),
            _ => None,
        }
    }

    pub fn header_len(self) -> usize {
        match self {
            Self::Dcl1 => HEADER_LEN,
            Self::Dcl2 => HEADER_LEN_DCL2,
        }
    }

    /// True when the model handles multilingual dictation (`DCL2`).
    pub fn is_multilingual(self) -> bool {
        matches!(self, Self::Dcl2)
    }
}

/// Errors returned while validating or loading a `DCL1`/`DCL2` cleanup model.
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
    format: ElectraFormat,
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
        if bytes.len() < 4 {
            return Err(ElectraError::Truncated);
        }
        let format = ElectraFormat::from_magic(bytes).ok_or(ElectraError::Format)?;
        let header_len = format.header_len();
        if bytes.len() < header_len {
            return Err(ElectraError::Truncated);
        }

        let read_pos = |offset: usize, name: &'static str| -> Result<usize, ElectraError> {
            let v = i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
            if v <= 0 {
                return Err(ElectraError::InvalidHeader(name));
            }
            usize::try_from(v).map_err(|_| ElectraError::InvalidHeader(name))
        };

        let (vocab, emb, dim, layers, heads, ffn, positions, vocab_bytes, threshold) = match format
        {
            ElectraFormat::Dcl1 => (
                read_pos(4, "vocab")?,
                read_pos(8, "emb")?,
                read_pos(12, "dim")?,
                read_pos(16, "layers")?,
                read_pos(20, "heads")?,
                read_pos(24, "ffn")?,
                read_pos(28, "positions")?,
                read_pos(32, "vocab_bytes")?,
                f32::from_le_bytes(bytes[36..40].try_into().unwrap()),
            ),
            ElectraFormat::Dcl2 => {
                let vocab = read_pos(4, "vocab")?;
                let dim = read_pos(8, "dim")?;
                let layers = read_pos(12, "layers")?;
                let heads = read_pos(16, "heads")?;
                let ffn = read_pos(20, "ffn")?;
                let positions = read_pos(24, "positions")?;
                let vocab_bytes = read_pos(28, "vocab_bytes")?;
                let threshold = f32::from_le_bytes(bytes[32..36].try_into().unwrap());
                (
                    vocab,
                    dim,
                    dim,
                    layers,
                    heads,
                    ffn,
                    positions,
                    vocab_bytes,
                    threshold,
                )
            }
        };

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
            format,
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
        let mut total = self.format.header_len();
        let add = |acc: usize, delta: Option<usize>| -> Result<usize, ElectraError> {
            let d = delta.ok_or(ElectraError::InvalidHeader("tensor size overflow"))?;
            acc.checked_add(d)
                .ok_or(ElectraError::InvalidHeader("file size overflow"))
        };

        total = add(total, align4(self.vocab_bytes))?;
        match self.format {
            ElectraFormat::Dcl1 => {
                // word_emb, pos_emb, token_type[0], emb_norm, emb_project
                total = add(total, mat_bytes(self.vocab, self.emb))?;
                total = add(total, mat_bytes(self.positions, self.emb))?;
                total = add(total, vec_bytes(self.emb))?;
                total = add(total, norm_bytes(self.emb))?;
                total = add(total, lin_bytes(self.emb, self.dim))?;
            }
            ElectraFormat::Dcl2 => {
                // word_emb(vocab, dim), pos_emb(positions, dim), emb_norm(dim)
                total = add(total, mat_bytes(self.vocab, self.dim))?;
                total = add(total, mat_bytes(self.positions, self.dim))?;
                total = add(total, norm_bytes(self.dim))?;
            }
        }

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
/// Linear weight matrices also precompute `row_sum[r] = sum_c q[r, c]` at load
/// time for fast `u8 × i8` quantized activation GEMM.
#[derive(Debug, Clone)]
struct Mat {
    scale: Vec<f32>,
    row_sum: Vec<i32>,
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
    AvxVnni,
    #[cfg(target_arch = "x86_64")]
    Avx512Vnni,
}

fn detect_simd() -> SimdKind {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx512f")
            && std::arch::is_x86_feature_detected!("avx512vl")
            && std::arch::is_x86_feature_detected!("avx512vnni")
        {
            return SimdKind::Avx512Vnni;
        }
        if std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("avxvnni")
        {
            return SimdKind::AvxVnni;
        }
        if std::arch::is_x86_feature_detected!("avx2") {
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

    fn mat(
        &mut self,
        rows: usize,
        cols: usize,
        compute_row_sums: bool,
    ) -> Result<Mat, ElectraError> {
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

        let row_sum = if compute_row_sums {
            let q = &self.bytes[q_start..q_end];
            let mut sums = Vec::with_capacity(rows);
            for r in 0..rows {
                let row = &q[r * cols..(r + 1) * cols];
                let s: i32 = row.iter().map(|&b| (b as i8) as i32).sum();
                sums.push(s);
            }
            sums
        } else {
            Vec::new()
        };

        Ok(Mat {
            scale,
            row_sum,
            q_range: q_start..q_end,
            rows,
            cols,
        })
    }

    fn lin(&mut self, in_dim: usize, out_dim: usize) -> Result<Lin, ElectraError> {
        let w = self.mat(out_dim, in_dim, true)?;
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

/// Resident int8 ELECTRA (`DCL1`) or multilingual BERT (`DCL2`) keep/delete
/// disfluency cleaner.
pub struct ElectraCleaner {
    header: Header,
    raw: Vec<u8>,
    vocab: HashMap<String, usize>,
    unk_id: usize,
    cls_id: usize,
    sep_id: usize,
    word_emb: Mat,
    pos_emb: Mat,
    /// Present only for `DCL1`.
    token_type: Option<Vec<f32>>,
    emb_norm: Norm,
    /// Present only for `DCL1`.
    emb_project: Option<Lin>,
    layers: Vec<Layer>,
    head: Lin,
    simd: SimdKind,
    num_threads: usize,
}

impl std::fmt::Debug for ElectraCleaner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ElectraCleaner")
            .field("format", &self.header.format)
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
    /// Load a `DCL1` or `DCL2` model from a file on disk.
    pub fn from_file(path: &Path) -> Result<Self, ElectraError> {
        // Validate header + size before allocating the full buffer so a
        // corrupt or mismatched file never causes a huge allocation.
        Self::validate_file(path)?;
        let bytes = std::fs::read(path).map_err(|e| ElectraError::Io(e.to_string()))?;
        Self::from_vec(bytes)
    }

    /// Fast validation of a `DCL1`/`DCL2` file's header, exact byte length, and
    /// vocabulary without loading the ~110 MB int8 weight payload into RAM.
    pub fn validate_file(path: &Path) -> Result<ElectraFormat, ElectraError> {
        let mut file = File::open(path).map_err(|e| ElectraError::Io(e.to_string()))?;
        let file_len = file
            .metadata()
            .map_err(|e| ElectraError::Io(e.to_string()))?
            .len();
        if file_len < 4 {
            return Err(ElectraError::Truncated);
        }
        let mut magic_buf = [0u8; 4];
        file.read_exact(&mut magic_buf)
            .map_err(|e| ElectraError::Io(e.to_string()))?;
        let format = ElectraFormat::from_magic(&magic_buf).ok_or(ElectraError::Format)?;
        let header_len = format.header_len();
        if file_len < header_len as u64 {
            return Err(ElectraError::Truncated);
        }
        let mut hdr_buf = vec![0u8; header_len];
        hdr_buf[..4].copy_from_slice(&magic_buf);
        file.read_exact(&mut hdr_buf[4..])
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
        Ok(header.format)
    }

    /// Load a `DCL1` or `DCL2` model from a borrowed byte slice.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ElectraError> {
        Self::from_vec(bytes.to_vec())
    }

    /// Load a `DCL1` or `DCL2` model taking ownership of `bytes` without copying
    /// the quantized weight payload.
    pub fn from_vec(raw: Vec<u8>) -> Result<Self, ElectraError> {
        let header = Header::parse(&raw)?;
        let expected = header.expected_file_size()?;
        if raw.len() != expected {
            return Err(ElectraError::Size {
                expected,
                actual: raw.len(),
            });
        }

        let header_len = header.format.header_len();
        let vocab_end = header_len + header.vocab_bytes;
        let (vocab, unk_id, cls_id, sep_id) =
            parse_vocab(&raw[header_len..vocab_end], header.vocab)?;

        let tensors_start = header_len
            + align4(header.vocab_bytes).ok_or(ElectraError::InvalidHeader("vocab align"))?;
        let mut cur = Cursor::new(&raw, tensors_start);

        let (word_emb, pos_emb, token_type, emb_norm, emb_project) = match header.format {
            ElectraFormat::Dcl1 => {
                let we = cur.mat(header.vocab, header.emb, false)?;
                let pe = cur.mat(header.positions, header.emb, false)?;
                let tt = cur.vec(header.emb)?;
                let en = cur.norm(header.emb)?;
                let ep = cur.lin(header.emb, header.dim)?;
                (we, pe, Some(tt), en, Some(ep))
            }
            ElectraFormat::Dcl2 => {
                let we = cur.mat(header.vocab, header.dim, false)?;
                let pe = cur.mat(header.positions, header.dim, false)?;
                let en = cur.norm(header.dim)?;
                (we, pe, None, en, None)
            }
        };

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

    /// Model binary format (`DCL1` English-only vs `DCL2` multilingual).
    pub fn format(&self) -> ElectraFormat {
        self.header.format
    }

    /// True when the loaded model supports multilingual dictation (`DCL2`).
    pub fn is_multilingual(&self) -> bool {
        self.header.format.is_multilingual()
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

    /// Tokenize a single word into WordPiece IDs according to the model format:
    /// - `DCL1`: uncased folded WordPiece with punctuation splitting.
    /// - `DCL2`: cased multilingual greedy WordPiece (up to 64 bytes/piece).
    pub fn tokenize_word(&self, word: &str, out: &mut Vec<usize>) {
        match self.header.format {
            ElectraFormat::Dcl1 => self.tokenize_word_dcl1(word, out),
            ElectraFormat::Dcl2 => self.tokenize_word_dcl2(word, out),
        }
    }

    fn tokenize_word_dcl1(&self, word: &str, out: &mut Vec<usize>) {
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

    /// Multilingual cased greedy WordPiece (`DCL2`, matching `cleanup-languages` `clean.c`).
    fn tokenize_word_dcl2(&self, word: &str, out: &mut Vec<usize>) {
        let mut stack_buf = String::with_capacity(MAX_DCL2_PIECE_BYTES + 2);
        let bytes_len = word.len();
        let mut i = 0usize;
        while i < bytes_len {
            let mut max_end = (i + MAX_DCL2_PIECE_BYTES).min(bytes_len);
            while max_end > i && !word.is_char_boundary(max_end) {
                max_end -= 1;
            }
            let mut found = None;
            let mut f = max_end;
            while f > i {
                let piece = &word[i..f];
                if i == 0 {
                    if let Some(&id) = self.vocab.get(piece) {
                        found = Some((id, f));
                        break;
                    }
                }
                stack_buf.clear();
                stack_buf.push_str("##");
                stack_buf.push_str(piece);
                if let Some(&id) = self.vocab.get(stack_buf.as_str()) {
                    found = Some((id, f));
                    break;
                }
                let prev = piece.chars().next_back().unwrap();
                f -= prev.len_utf8();
            }
            match found {
                Some((id, next_i)) => {
                    out.push(id);
                    i = next_i;
                }
                None => {
                    out.push(self.unk_id);
                    let ch = word[i..].chars().next().unwrap();
                    i += ch.len_utf8();
                }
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
                if closes_sentence(words[to - 1]) {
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
            let head_row_sum = self.head.w.row_sum[0];

            let mut act_q = vec![0u8; dim];
            for (offset, &tok_idx) in first_pos.iter().enumerate() {
                let h = &hidden[tok_idx * dim..(tok_idx + 1) * dim];
                let act_scale = quantize_row_u8(h, &mut act_q);
                let dot = dot1_u8_i8_dispatch(self.simd, &act_q, head_w);
                let logit =
                    ((dot - 128 * head_row_sum) as f32) * act_scale * head_scale + head_bias;
                scores[from + offset] = 1.0 / (1.0 + (-logit).exp());
            }

            from = to;
        }

        Some(scores)
    }

    /// Clean `text` by removing words whose keep score falls below `threshold`,
    /// preserving sentence capitalization, spacing (including CJK), and
    /// trailing punctuation. Fails open (returns `text` unchanged) if nothing
    /// would remain or a word cannot fit the model window.
    pub fn clean(&self, text: &str) -> String {
        let spans = split_words(text, self.header.format.is_multilingual());
        if spans.is_empty() {
            return text.to_string();
        }
        let words: Vec<&str> = spans.iter().map(|s| s.text).collect();
        let Some(scores) = self.score_words(&words) else {
            return text.to_string();
        };
        reconstruct_text_spans(text, &spans, &scores, self.header.threshold)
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
        let mut f = vec![0.0f32; n * ffn];

        // Shared quantized activation buffers (u8 around 128 + per-token f32 scale).
        let mut act_dim_q = vec![0u8; n * dim.max(emb)];
        let mut act_dim_s = vec![0.0f32; n];
        let mut act_ffn_q = vec![0u8; n * ffn];
        let mut act_ffn_s = vec![0.0f32; n];

        let threads = self.num_threads.max(1);
        if threads <= 1 {
            let mut e_buf = vec![0.0f32; n * emb];
            self.embed_all_single(ids, &mut e_buf, &mut act_dim_q, &mut act_dim_s, &mut x);
            for layer in &self.layers {
                quantize_rows_u8(&x, dim, 0..n, &mut act_dim_q[..n * dim], &mut act_dim_s);
                self.apply_rows_u8(
                    &layer.q,
                    &act_dim_q[..n * dim],
                    &act_dim_s,
                    0..dim,
                    &mut q,
                    false,
                );
                self.apply_rows_u8(
                    &layer.k,
                    &act_dim_q[..n * dim],
                    &act_dim_s,
                    0..dim,
                    &mut k,
                    false,
                );
                self.apply_rows_u8(
                    &layer.v,
                    &act_dim_q[..n * dim],
                    &act_dim_s,
                    0..dim,
                    &mut v,
                    false,
                );
                attention_range(0..(heads * n), &q, &k, &v, &mut o, n, dim, head_dim);

                quantize_rows_u8(&o, dim, 0..n, &mut act_dim_q[..n * dim], &mut act_dim_s);
                self.apply_rows_u8(
                    &layer.o,
                    &act_dim_q[..n * dim],
                    &act_dim_s,
                    0..dim,
                    &mut q,
                    false,
                );
                for i in 0..n {
                    let xr = &mut x[i * dim..(i + 1) * dim];
                    let qr = &q[i * dim..(i + 1) * dim];
                    for j in 0..dim {
                        xr[j] += qr[j];
                    }
                    layer_norm(&layer.n1, xr);
                }

                quantize_rows_u8(&x, dim, 0..n, &mut act_dim_q[..n * dim], &mut act_dim_s);
                self.apply_rows_u8(
                    &layer.up,
                    &act_dim_q[..n * dim],
                    &act_dim_s,
                    0..ffn,
                    &mut f,
                    true,
                );

                quantize_rows_u8(&f, ffn, 0..n, &mut act_ffn_q, &mut act_ffn_s);
                self.apply_rows_u8(&layer.down, &act_ffn_q, &act_ffn_s, 0..dim, &mut q, false);
                for i in 0..n {
                    let xr = &mut x[i * dim..(i + 1) * dim];
                    let qr = &q[i * dim..(i + 1) * dim];
                    for j in 0..dim {
                        xr[j] += qr[j];
                    }
                    layer_norm(&layer.n2, xr);
                }
            }
            return x;
        }

        // Parallel execution across weight output rows (each weight row is read
        // once total from memory while all `n` quantized `u8` tokens stay hot
        // in L1/L2 cache).
        let barrier = SpinBarrier::new(threads);
        let mut e_buf = if self.emb_project.is_some() {
            vec![0.0f32; n * emb]
        } else {
            Vec::new()
        };
        let e_shared = SharedMutBuf::new(&mut e_buf);
        let x_buf = SharedMutBuf::new(&mut x);
        let q_buf = SharedMutBuf::new(&mut q);
        let k_buf = SharedMutBuf::new(&mut k);
        let v_buf = SharedMutBuf::new(&mut v);
        let o_buf = SharedMutBuf::new(&mut o);
        let f_buf = SharedMutBuf::new(&mut f);
        let aq_dim_buf = SharedMutU8Buf::new(&mut act_dim_q);
        let as_dim_buf = SharedMutBuf::new(&mut act_dim_s);
        let aq_ffn_buf = SharedMutU8Buf::new(&mut act_ffn_q);
        let as_ffn_buf = SharedMutBuf::new(&mut act_ffn_s);
        let attn_items = heads * n;

        let worker = |tid: usize| {
            let tok_rows = split_range(n, threads, tid);
            let dim_rows = split_range(dim, threads, tid);
            let ffn_rows = split_range(ffn, threads, tid);
            let attn_range = split_range(attn_items, threads, tid);

            // Phase 0: Embeddings (+ DCL1 projection if present).
            if let Some(ref emb_proj) = self.emb_project {
                // DCL1: compute normalized emb vectors per token + quantize into aq_dim_buf
                {
                    let e_sub =
                        unsafe { e_shared.slice_mut(tok_rows.start * emb..tok_rows.end * emb) };
                    let aq_sub =
                        unsafe { aq_dim_buf.slice_mut(tok_rows.start * emb..tok_rows.end * emb) };
                    let as_sub = unsafe { as_dim_buf.slice_mut(tok_rows.clone()) };
                    self.embed_dcl1_quantize(tok_rows.clone(), ids, e_sub, aq_sub, as_sub);
                }
                barrier.wait();
                {
                    let aq_ro = unsafe { &aq_dim_buf.as_slice()[..n * emb] };
                    let as_ro = unsafe { as_dim_buf.as_slice() };
                    self.apply_rows_u8_shared(
                        emb_proj,
                        aq_ro,
                        as_ro,
                        dim_rows.clone(),
                        &x_buf,
                        false,
                    );
                }
                barrier.wait();
            } else {
                // DCL2: directly fill normalized `x` per token
                {
                    let x_sub =
                        unsafe { x_buf.slice_mut(tok_rows.start * dim..tok_rows.end * dim) };
                    self.embed_dcl2_into(tok_rows.clone(), ids, x_sub);
                }
                barrier.wait();
            }

            for layer in &self.layers {
                // Quantize `x` -> `aq_dim_buf` (shared across Q, K, V!).
                {
                    let x_ro = unsafe { x_buf.as_slice() };
                    let aq_sub =
                        unsafe { aq_dim_buf.slice_mut(tok_rows.start * dim..tok_rows.end * dim) };
                    let as_sub = unsafe { as_dim_buf.slice_mut(tok_rows.clone()) };
                    quantize_rows_u8_into(x_ro, dim, tok_rows.clone(), aq_sub, as_sub);
                }
                barrier.wait();

                // Q, K, V projections (disjoint output rows `dim_rows`).
                {
                    let aq_ro = unsafe { &aq_dim_buf.as_slice()[..n * dim] };
                    let as_ro = unsafe { as_dim_buf.as_slice() };
                    self.apply_rows_u8_shared(
                        &layer.q,
                        aq_ro,
                        as_ro,
                        dim_rows.clone(),
                        &q_buf,
                        false,
                    );
                    self.apply_rows_u8_shared(
                        &layer.k,
                        aq_ro,
                        as_ro,
                        dim_rows.clone(),
                        &k_buf,
                        false,
                    );
                    self.apply_rows_u8_shared(
                        &layer.v,
                        aq_ro,
                        as_ro,
                        dim_rows.clone(),
                        &v_buf,
                        false,
                    );
                }
                barrier.wait();

                // Multi-head self-attention.
                {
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

                // Quantize `o` -> `aq_dim_buf`.
                {
                    let o_ro = unsafe { o_buf.as_slice() };
                    let aq_sub =
                        unsafe { aq_dim_buf.slice_mut(tok_rows.start * dim..tok_rows.end * dim) };
                    let as_sub = unsafe { as_dim_buf.slice_mut(tok_rows.clone()) };
                    quantize_rows_u8_into(o_ro, dim, tok_rows.clone(), aq_sub, as_sub);
                }
                barrier.wait();

                // O projection -> `q_buf` (reused as residual scratch).
                {
                    let aq_ro = unsafe { &aq_dim_buf.as_slice()[..n * dim] };
                    let as_ro = unsafe { as_dim_buf.as_slice() };
                    self.apply_rows_u8_shared(
                        &layer.o,
                        aq_ro,
                        as_ro,
                        dim_rows.clone(),
                        &q_buf,
                        false,
                    );
                }
                barrier.wait();

                // Fused residual `x += q` + LN1 + quantize `x` -> `aq_dim_buf`.
                {
                    let q_ro = unsafe { q_buf.as_slice() };
                    let x_sub =
                        unsafe { x_buf.slice_mut(tok_rows.start * dim..tok_rows.end * dim) };
                    let aq_sub =
                        unsafe { aq_dim_buf.slice_mut(tok_rows.start * dim..tok_rows.end * dim) };
                    let as_sub = unsafe { as_dim_buf.slice_mut(tok_rows.clone()) };
                    for (local_i, i) in tok_rows.clone().enumerate() {
                        let xr = &mut x_sub[local_i * dim..(local_i + 1) * dim];
                        let qr = &q_ro[i * dim..(i + 1) * dim];
                        for j in 0..dim {
                            xr[j] += qr[j];
                        }
                        layer_norm(&layer.n1, xr);
                        as_sub[local_i] =
                            quantize_row_u8(xr, &mut aq_sub[local_i * dim..(local_i + 1) * dim]);
                    }
                }
                barrier.wait();

                // FFN up + GELU -> `f_buf` (disjoint output rows `ffn_rows`).
                {
                    let aq_ro = unsafe { &aq_dim_buf.as_slice()[..n * dim] };
                    let as_ro = unsafe { as_dim_buf.as_slice() };
                    self.apply_rows_u8_shared(
                        &layer.up,
                        aq_ro,
                        as_ro,
                        ffn_rows.clone(),
                        &f_buf,
                        true,
                    );
                }
                barrier.wait();

                // Quantize `f` -> `aq_ffn_buf`.
                {
                    let f_ro = unsafe { f_buf.as_slice() };
                    let aq_sub =
                        unsafe { aq_ffn_buf.slice_mut(tok_rows.start * ffn..tok_rows.end * ffn) };
                    let as_sub = unsafe { as_ffn_buf.slice_mut(tok_rows.clone()) };
                    quantize_rows_u8_into(f_ro, ffn, tok_rows.clone(), aq_sub, as_sub);
                }
                barrier.wait();

                // FFN down -> `q_buf` (disjoint output rows `dim_rows`).
                {
                    let aq_ro = unsafe { aq_ffn_buf.as_slice() };
                    let as_ro = unsafe { as_ffn_buf.as_slice() };
                    self.apply_rows_u8_shared(
                        &layer.down,
                        aq_ro,
                        as_ro,
                        dim_rows.clone(),
                        &q_buf,
                        false,
                    );
                }
                barrier.wait();

                // Fused residual `x += q` + LN2.
                {
                    let q_ro = unsafe { q_buf.as_slice() };
                    let x_sub =
                        unsafe { x_buf.slice_mut(tok_rows.start * dim..tok_rows.end * dim) };
                    for (local_i, i) in tok_rows.clone().enumerate() {
                        let xr = &mut x_sub[local_i * dim..(local_i + 1) * dim];
                        let qr = &q_ro[i * dim..(i + 1) * dim];
                        for j in 0..dim {
                            xr[j] += qr[j];
                        }
                        layer_norm(&layer.n2, xr);
                    }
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

    fn embed_all_single(
        &self,
        ids: &[usize],
        e_buf: &mut [f32],
        aq: &mut [u8],
        a_scale: &mut [f32],
        x_out: &mut [f32],
    ) {
        let n = ids.len();
        let emb = self.header.emb;
        let dim = self.header.dim;
        if let Some(ref emb_proj) = self.emb_project {
            self.embed_dcl1_quantize(0..n, ids, e_buf, &mut aq[..n * emb], a_scale);
            self.apply_rows_u8(emb_proj, &aq[..n * emb], a_scale, 0..dim, x_out, false);
        } else {
            self.embed_dcl2_into(0..n, ids, x_out);
        }
    }

    fn embed_dcl1_quantize(
        &self,
        tokens: Range<usize>,
        ids: &[usize],
        e_sub: &mut [f32],
        aq_sub: &mut [u8],
        as_sub: &mut [f32],
    ) {
        let emb = self.header.emb;
        let we_q = self.mat_q(&self.word_emb);
        let pe_q = self.mat_q(&self.pos_emb);
        let token_type = self.token_type.as_deref().unwrap();
        for (local_i, i) in tokens.enumerate() {
            let tid = ids[i];
            let we_row = &we_q[tid * emb..(tid + 1) * emb];
            let we_s = self.word_emb.scale[tid];
            let pe_row = &pe_q[i * emb..(i + 1) * emb];
            let pe_s = self.pos_emb.scale[i];
            let er = &mut e_sub[local_i * emb..(local_i + 1) * emb];
            for j in 0..emb {
                er[j] = (we_row[j] as i8) as f32 * we_s
                    + (pe_row[j] as i8) as f32 * pe_s
                    + token_type[j];
            }
            layer_norm(&self.emb_norm, er);
            as_sub[local_i] = quantize_row_u8(er, &mut aq_sub[local_i * emb..(local_i + 1) * emb]);
        }
    }

    fn embed_dcl2_into(&self, tokens: Range<usize>, ids: &[usize], x_sub: &mut [f32]) {
        let dim = self.header.dim;
        let we_q = self.mat_q(&self.word_emb);
        let pe_q = self.mat_q(&self.pos_emb);
        for (local_i, i) in tokens.enumerate() {
            let tid = ids[i];
            let we_row = &we_q[tid * dim..(tid + 1) * dim];
            let we_s = self.word_emb.scale[tid];
            let pe_row = &pe_q[i * dim..(i + 1) * dim];
            let pe_s = self.pos_emb.scale[i];
            let xr = &mut x_sub[local_i * dim..(local_i + 1) * dim];
            for j in 0..dim {
                xr[j] = (we_row[j] as i8) as f32 * we_s + (pe_row[j] as i8) as f32 * pe_s;
            }
            layer_norm(&self.emb_norm, xr);
        }
    }

    /// Compute `y[0..n, rows] = dequant(act_q @ W[rows]^T) + b[rows]` looping
    /// weight rows outer / tokens inner (4-token tiles) so each weight row is
    /// loaded once and reused across all tokens hot in L1.
    fn apply_rows_u8(
        &self,
        lin: &Lin,
        act_q: &[u8],
        act_scale: &[f32],
        rows: Range<usize>,
        y: &mut [f32],
        apply_gelu: bool,
    ) {
        let in_dim = lin.w.cols;
        let out_dim = lin.w.rows;
        let n = act_scale.len();
        let w_all = self.mat_q(&lin.w);

        for r in rows {
            let w_row = &w_all[r * in_dim..(r + 1) * in_dim];
            let w_scale = lin.w.scale[r];
            let bias = lin.b[r];
            let offset = 128 * lin.w.row_sum[r];

            let mut i = 0usize;
            while i + 4 <= n {
                let x0 = &act_q[i * in_dim..(i + 1) * in_dim];
                let x1 = &act_q[(i + 1) * in_dim..(i + 2) * in_dim];
                let x2 = &act_q[(i + 2) * in_dim..(i + 3) * in_dim];
                let x3 = &act_q[(i + 3) * in_dim..(i + 4) * in_dim];
                let [d0, d1, d2, d3] = dot4_u8_i8_dispatch(self.simd, x0, x1, x2, x3, w_row);
                let mut v0 = ((d0 - offset) as f32) * act_scale[i] * w_scale + bias;
                let mut v1 = ((d1 - offset) as f32) * act_scale[i + 1] * w_scale + bias;
                let mut v2 = ((d2 - offset) as f32) * act_scale[i + 2] * w_scale + bias;
                let mut v3 = ((d3 - offset) as f32) * act_scale[i + 3] * w_scale + bias;
                if apply_gelu {
                    v0 = gelu(v0);
                    v1 = gelu(v1);
                    v2 = gelu(v2);
                    v3 = gelu(v3);
                }
                y[i * out_dim + r] = v0;
                y[(i + 1) * out_dim + r] = v1;
                y[(i + 2) * out_dim + r] = v2;
                y[(i + 3) * out_dim + r] = v3;
                i += 4;
            }
            while i < n {
                let xi = &act_q[i * in_dim..(i + 1) * in_dim];
                let d = dot1_u8_i8_dispatch(self.simd, xi, w_row);
                let mut v = ((d - offset) as f32) * act_scale[i] * w_scale + bias;
                if apply_gelu {
                    v = gelu(v);
                }
                y[i * out_dim + r] = v;
                i += 1;
            }
        }
    }

    fn apply_rows_u8_shared(
        &self,
        lin: &Lin,
        act_q: &[u8],
        act_scale: &[f32],
        rows: Range<usize>,
        y: &SharedMutBuf,
        apply_gelu: bool,
    ) {
        let in_dim = lin.w.cols;
        let out_dim = lin.w.rows;
        let n = act_scale.len();
        let w_all = self.mat_q(&lin.w);

        for r in rows {
            let w_row = &w_all[r * in_dim..(r + 1) * in_dim];
            let w_scale = lin.w.scale[r];
            let bias = lin.b[r];
            let offset = 128 * lin.w.row_sum[r];

            let mut i = 0usize;
            while i + 4 <= n {
                let x0 = &act_q[i * in_dim..(i + 1) * in_dim];
                let x1 = &act_q[(i + 1) * in_dim..(i + 2) * in_dim];
                let x2 = &act_q[(i + 2) * in_dim..(i + 3) * in_dim];
                let x3 = &act_q[(i + 3) * in_dim..(i + 4) * in_dim];
                let [d0, d1, d2, d3] = dot4_u8_i8_dispatch(self.simd, x0, x1, x2, x3, w_row);
                let mut v0 = ((d0 - offset) as f32) * act_scale[i] * w_scale + bias;
                let mut v1 = ((d1 - offset) as f32) * act_scale[i + 1] * w_scale + bias;
                let mut v2 = ((d2 - offset) as f32) * act_scale[i + 2] * w_scale + bias;
                let mut v3 = ((d3 - offset) as f32) * act_scale[i + 3] * w_scale + bias;
                if apply_gelu {
                    v0 = gelu(v0);
                    v1 = gelu(v1);
                    v2 = gelu(v2);
                    v3 = gelu(v3);
                }
                // SAFETY: Each thread owns a strictly disjoint `r` range, so
                // `i * out_dim + r` never aliases across threads.
                unsafe {
                    y.write_at(i * out_dim + r, v0);
                    y.write_at((i + 1) * out_dim + r, v1);
                    y.write_at((i + 2) * out_dim + r, v2);
                    y.write_at((i + 3) * out_dim + r, v3);
                }
                i += 4;
            }
            while i < n {
                let xi = &act_q[i * in_dim..(i + 1) * in_dim];
                let d = dot1_u8_i8_dispatch(self.simd, xi, w_row);
                let mut v = ((d - offset) as f32) * act_scale[i] * w_scale + bias;
                if apply_gelu {
                    v = gelu(v);
                }
                unsafe {
                    y.write_at(i * out_dim + r, v);
                }
                i += 1;
            }
        }
    }
}

/// Quantize one token's `f32` activation row into `u8` centered at 128,
/// returning `scale = max(|x|, 1e-9) / 127.0` (matching `clean.c`).
#[inline]
fn quantize_row_u8(x: &[f32], out: &mut [u8]) -> f32 {
    debug_assert_eq!(x.len(), out.len());
    let mut top = 1e-9f32;
    for &v in x {
        top = top.max(v.abs());
    }
    let scale = top / 127.0;
    let inv = 1.0 / scale;
    for (&v, dst) in x.iter().zip(out.iter_mut()) {
        *dst = (v * inv + 128.5) as u8;
    }
    scale
}

fn quantize_rows_u8(
    x: &[f32],
    cols: usize,
    tokens: Range<usize>,
    out_q: &mut [u8],
    out_scale: &mut [f32],
) {
    for i in tokens {
        out_scale[i] = quantize_row_u8(
            &x[i * cols..(i + 1) * cols],
            &mut out_q[i * cols..(i + 1) * cols],
        );
    }
}

fn quantize_rows_u8_into(
    x: &[f32],
    cols: usize,
    tokens: Range<usize>,
    out_q_sub: &mut [u8],
    out_scale_sub: &mut [f32],
) {
    for (local_i, i) in tokens.enumerate() {
        out_scale_sub[local_i] = quantize_row_u8(
            &x[i * cols..(i + 1) * cols],
            &mut out_q_sub[local_i * cols..(local_i + 1) * cols],
        );
    }
}

/// Low-latency spinning barrier for short-lived `std::thread::scope` phases.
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
// thread and separated from shared reads by `SpinBarrier`.
unsafe impl Send for SharedMutBuf {}
unsafe impl Sync for SharedMutBuf {}

impl SharedMutBuf {
    fn new(slice: &mut [f32]) -> Self {
        Self {
            ptr: slice.as_mut_ptr(),
            len: slice.len(),
        }
    }

    #[inline]
    unsafe fn as_slice(&self) -> &[f32] {
        std::slice::from_raw_parts(self.ptr, self.len)
    }

    #[inline]
    #[allow(clippy::mut_from_ref)]
    unsafe fn slice_mut(&self, range: Range<usize>) -> &mut [f32] {
        debug_assert!(range.end <= self.len);
        std::slice::from_raw_parts_mut(self.ptr.add(range.start), range.end - range.start)
    }

    #[inline]
    unsafe fn write_at(&self, index: usize, value: f32) {
        debug_assert!(index < self.len);
        *self.ptr.add(index) = value;
    }
}

/// Thin wrapper for barrier-synchronized disjoint `u8` activation buffers.
#[derive(Clone, Copy)]
struct SharedMutU8Buf {
    ptr: *mut u8,
    len: usize,
}

unsafe impl Send for SharedMutU8Buf {}
unsafe impl Sync for SharedMutU8Buf {}

impl SharedMutU8Buf {
    fn new(slice: &mut [u8]) -> Self {
        Self {
            ptr: slice.as_mut_ptr(),
            len: slice.len(),
        }
    }

    #[inline]
    unsafe fn as_slice(&self) -> &[u8] {
        std::slice::from_raw_parts(self.ptr, self.len)
    }

    #[inline]
    #[allow(clippy::mut_from_ref)]
    unsafe fn slice_mut(&self, range: Range<usize>) -> &mut [u8] {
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

// ---------------------------------------------------------------------------
// Quantized u8 x i8 dot kernels (bit-exact across Scalar, AVX2, AVX-VNNI, AVX-512 VNNI)
// ---------------------------------------------------------------------------

#[inline]
fn dot1_u8_i8_scalar(x: &[u8], w: &[u8]) -> i32 {
    let mut s = 0i32;
    for (&xv, &wv) in x.iter().zip(w.iter()) {
        s += (xv as i32) * ((wv as i8) as i32);
    }
    s
}

#[inline]
fn dot4_u8_i8_scalar(x0: &[u8], x1: &[u8], x2: &[u8], x3: &[u8], w: &[u8]) -> [i32; 4] {
    let mut s0 = 0i32;
    let mut s1 = 0i32;
    let mut s2 = 0i32;
    let mut s3 = 0i32;
    for c in 0..w.len() {
        let wi = (w[c] as i8) as i32;
        s0 += (x0[c] as i32) * wi;
        s1 += (x1[c] as i32) * wi;
        s2 += (x2[c] as i32) * wi;
        s3 += (x3[c] as i32) * wi;
    }
    [s0, s1, s2, s3]
}

#[inline]
fn dot1_u8_i8_dispatch(simd: SimdKind, x: &[u8], w: &[u8]) -> i32 {
    debug_assert_eq!(x.len(), w.len());
    match simd {
        SimdKind::Scalar => dot1_u8_i8_scalar(x, w),
        #[cfg(target_arch = "x86_64")]
        SimdKind::Avx2 => unsafe { dot1_u8_i8_avx2(x, w) },
        #[cfg(target_arch = "x86_64")]
        SimdKind::AvxVnni => unsafe { dot1_u8_i8_avxvnni(x, w) },
        #[cfg(target_arch = "x86_64")]
        SimdKind::Avx512Vnni => unsafe { dot1_u8_i8_avx512vnni(x, w) },
    }
}

#[inline]
fn dot4_u8_i8_dispatch(
    simd: SimdKind,
    x0: &[u8],
    x1: &[u8],
    x2: &[u8],
    x3: &[u8],
    w: &[u8],
) -> [i32; 4] {
    debug_assert_eq!(x0.len(), w.len());
    debug_assert_eq!(x1.len(), w.len());
    debug_assert_eq!(x2.len(), w.len());
    debug_assert_eq!(x3.len(), w.len());
    match simd {
        SimdKind::Scalar => dot4_u8_i8_scalar(x0, x1, x2, x3, w),
        #[cfg(target_arch = "x86_64")]
        SimdKind::Avx2 => unsafe { dot4_u8_i8_avx2(x0, x1, x2, x3, w) },
        #[cfg(target_arch = "x86_64")]
        SimdKind::AvxVnni => unsafe { dot4_u8_i8_avxvnni(x0, x1, x2, x3, w) },
        #[cfg(target_arch = "x86_64")]
        SimdKind::Avx512Vnni => unsafe { dot4_u8_i8_avx512vnni(x0, x1, x2, x3, w) },
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn hsum256_epi32(v: std::arch::x86_64::__m256i) -> i32 {
    use std::arch::x86_64::*;
    let hi = _mm256_extracti128_si256(v, 1);
    let lo = _mm256_castsi256_si128(v);
    let sum128 = _mm_add_epi32(lo, hi);
    let hi64 = _mm_unpackhi_epi64(sum128, sum128);
    let sum64 = _mm_add_epi32(sum128, hi64);
    let hi32 = _mm_shuffle_epi32(sum64, 0x01);
    _mm_cvtsi128_si32(_mm_add_epi32(sum64, hi32))
}

/// Exact non-saturating AVX2 `u8 × i8` dot product (widens `u8 -> i16` and
/// `i8 -> i16` then uses `vpmaddwd`, avoiding `_mm256_maddubs_epi16`'s 16-bit
/// signed saturation at `255 * 127 * 2`).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn dot1_u8_i8_avx2(x: &[u8], w: &[u8]) -> i32 {
    use std::arch::x86_64::*;
    let len = w.len();
    let mut acc0 = _mm256_setzero_si256();
    let mut acc1 = _mm256_setzero_si256();
    let mut c = 0usize;
    let xp = x.as_ptr();
    let wp = w.as_ptr();
    while c + 32 <= len {
        let x0 = _mm256_cvtepu8_epi16(_mm_loadu_si128(xp.add(c).cast::<__m128i>()));
        let w0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(wp.add(c).cast::<__m128i>()));
        acc0 = _mm256_add_epi32(acc0, _mm256_madd_epi16(x0, w0));

        let x1 = _mm256_cvtepu8_epi16(_mm_loadu_si128(xp.add(c + 16).cast::<__m128i>()));
        let w1 = _mm256_cvtepi8_epi16(_mm_loadu_si128(wp.add(c + 16).cast::<__m128i>()));
        acc1 = _mm256_add_epi32(acc1, _mm256_madd_epi16(x1, w1));
        c += 32;
    }
    let mut acc = _mm256_add_epi32(acc0, acc1);
    while c + 16 <= len {
        let xv = _mm256_cvtepu8_epi16(_mm_loadu_si128(xp.add(c).cast::<__m128i>()));
        let wv = _mm256_cvtepi8_epi16(_mm_loadu_si128(wp.add(c).cast::<__m128i>()));
        acc = _mm256_add_epi32(acc, _mm256_madd_epi16(xv, wv));
        c += 16;
    }
    let mut sum = hsum256_epi32(acc);
    while c < len {
        sum += (*xp.add(c) as i32) * ((*wp.add(c) as i8) as i32);
        c += 1;
    }
    sum
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn dot4_u8_i8_avx2(x0: &[u8], x1: &[u8], x2: &[u8], x3: &[u8], w: &[u8]) -> [i32; 4] {
    use std::arch::x86_64::*;
    let len = w.len();
    let mut a0 = _mm256_setzero_si256();
    let mut a1 = _mm256_setzero_si256();
    let mut a2 = _mm256_setzero_si256();
    let mut a3 = _mm256_setzero_si256();
    let mut c = 0usize;
    let p0 = x0.as_ptr();
    let p1 = x1.as_ptr();
    let p2 = x2.as_ptr();
    let p3 = x3.as_ptr();
    let wp = w.as_ptr();
    while c + 16 <= len {
        let wv = _mm256_cvtepi8_epi16(_mm_loadu_si128(wp.add(c).cast::<__m128i>()));
        let v0 = _mm256_cvtepu8_epi16(_mm_loadu_si128(p0.add(c).cast::<__m128i>()));
        let v1 = _mm256_cvtepu8_epi16(_mm_loadu_si128(p1.add(c).cast::<__m128i>()));
        let v2 = _mm256_cvtepu8_epi16(_mm_loadu_si128(p2.add(c).cast::<__m128i>()));
        let v3 = _mm256_cvtepu8_epi16(_mm_loadu_si128(p3.add(c).cast::<__m128i>()));
        a0 = _mm256_add_epi32(a0, _mm256_madd_epi16(v0, wv));
        a1 = _mm256_add_epi32(a1, _mm256_madd_epi16(v1, wv));
        a2 = _mm256_add_epi32(a2, _mm256_madd_epi16(v2, wv));
        a3 = _mm256_add_epi32(a3, _mm256_madd_epi16(v3, wv));
        c += 16;
    }
    let mut s0 = hsum256_epi32(a0);
    let mut s1 = hsum256_epi32(a1);
    let mut s2 = hsum256_epi32(a2);
    let mut s3 = hsum256_epi32(a3);
    while c < len {
        let wi = (*wp.add(c) as i8) as i32;
        s0 += (*p0.add(c) as i32) * wi;
        s1 += (*p1.add(c) as i32) * wi;
        s2 += (*p2.add(c) as i32) * wi;
        s3 += (*p3.add(c) as i32) * wi;
        c += 1;
    }
    [s0, s1, s2, s3]
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,avxvnni")]
unsafe fn dot1_u8_i8_avxvnni(x: &[u8], w: &[u8]) -> i32 {
    use std::arch::x86_64::*;
    let len = w.len();
    let mut acc0 = _mm256_setzero_si256();
    let mut acc1 = _mm256_setzero_si256();
    let mut c = 0usize;
    let xp = x.as_ptr();
    let wp = w.as_ptr();
    while c + 64 <= len {
        let x0 = _mm256_loadu_si256(xp.add(c).cast::<__m256i>());
        let w0 = _mm256_loadu_si256(wp.add(c).cast::<__m256i>());
        acc0 = _mm256_dpbusd_avx_epi32(acc0, x0, w0);

        let x1 = _mm256_loadu_si256(xp.add(c + 32).cast::<__m256i>());
        let w1 = _mm256_loadu_si256(wp.add(c + 32).cast::<__m256i>());
        acc1 = _mm256_dpbusd_avx_epi32(acc1, x1, w1);
        c += 64;
    }
    let mut acc = _mm256_add_epi32(acc0, acc1);
    while c + 32 <= len {
        let xv = _mm256_loadu_si256(xp.add(c).cast::<__m256i>());
        let wv = _mm256_loadu_si256(wp.add(c).cast::<__m256i>());
        acc = _mm256_dpbusd_avx_epi32(acc, xv, wv);
        c += 32;
    }
    let mut sum = hsum256_epi32(acc);
    while c < len {
        sum += (*xp.add(c) as i32) * ((*wp.add(c) as i8) as i32);
        c += 1;
    }
    sum
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,avxvnni")]
unsafe fn dot4_u8_i8_avxvnni(x0: &[u8], x1: &[u8], x2: &[u8], x3: &[u8], w: &[u8]) -> [i32; 4] {
    use std::arch::x86_64::*;
    let len = w.len();
    let mut a0 = _mm256_setzero_si256();
    let mut a1 = _mm256_setzero_si256();
    let mut a2 = _mm256_setzero_si256();
    let mut a3 = _mm256_setzero_si256();
    let mut c = 0usize;
    let p0 = x0.as_ptr();
    let p1 = x1.as_ptr();
    let p2 = x2.as_ptr();
    let p3 = x3.as_ptr();
    let wp = w.as_ptr();
    while c + 32 <= len {
        let wv = _mm256_loadu_si256(wp.add(c).cast::<__m256i>());
        a0 = _mm256_dpbusd_avx_epi32(a0, _mm256_loadu_si256(p0.add(c).cast::<__m256i>()), wv);
        a1 = _mm256_dpbusd_avx_epi32(a1, _mm256_loadu_si256(p1.add(c).cast::<__m256i>()), wv);
        a2 = _mm256_dpbusd_avx_epi32(a2, _mm256_loadu_si256(p2.add(c).cast::<__m256i>()), wv);
        a3 = _mm256_dpbusd_avx_epi32(a3, _mm256_loadu_si256(p3.add(c).cast::<__m256i>()), wv);
        c += 32;
    }
    let mut s0 = hsum256_epi32(a0);
    let mut s1 = hsum256_epi32(a1);
    let mut s2 = hsum256_epi32(a2);
    let mut s3 = hsum256_epi32(a3);
    while c < len {
        let wi = (*wp.add(c) as i8) as i32;
        s0 += (*p0.add(c) as i32) * wi;
        s1 += (*p1.add(c) as i32) * wi;
        s2 += (*p2.add(c) as i32) * wi;
        s3 += (*p3.add(c) as i32) * wi;
        c += 1;
    }
    [s0, s1, s2, s3]
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512vnni")]
unsafe fn dot1_u8_i8_avx512vnni(x: &[u8], w: &[u8]) -> i32 {
    use std::arch::x86_64::*;
    let len = w.len();
    let mut acc0 = _mm512_setzero_si512();
    let mut acc1 = _mm512_setzero_si512();
    let mut c = 0usize;
    let xp = x.as_ptr();
    let wp = w.as_ptr();
    while c + 128 <= len {
        let x0 = _mm512_loadu_si512(xp.add(c).cast());
        let w0 = _mm512_loadu_si512(wp.add(c).cast());
        acc0 = _mm512_dpbusd_epi32(acc0, x0, w0);

        let x1 = _mm512_loadu_si512(xp.add(c + 64).cast());
        let w1 = _mm512_loadu_si512(wp.add(c + 64).cast());
        acc1 = _mm512_dpbusd_epi32(acc1, x1, w1);
        c += 128;
    }
    let mut acc = _mm512_add_epi32(acc0, acc1);
    while c + 64 <= len {
        let xv = _mm512_loadu_si512(xp.add(c).cast());
        let wv = _mm512_loadu_si512(wp.add(c).cast());
        acc = _mm512_dpbusd_epi32(acc, xv, wv);
        c += 64;
    }
    let mut sum = _mm512_reduce_add_epi32(acc);
    while c < len {
        sum += (*xp.add(c) as i32) * ((*wp.add(c) as i8) as i32);
        c += 1;
    }
    sum
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512vnni")]
unsafe fn dot4_u8_i8_avx512vnni(x0: &[u8], x1: &[u8], x2: &[u8], x3: &[u8], w: &[u8]) -> [i32; 4] {
    use std::arch::x86_64::*;
    let len = w.len();
    let mut a0 = _mm512_setzero_si512();
    let mut a1 = _mm512_setzero_si512();
    let mut a2 = _mm512_setzero_si512();
    let mut a3 = _mm512_setzero_si512();
    let mut c = 0usize;
    let p0 = x0.as_ptr();
    let p1 = x1.as_ptr();
    let p2 = x2.as_ptr();
    let p3 = x3.as_ptr();
    let wp = w.as_ptr();
    while c + 64 <= len {
        let wv = _mm512_loadu_si512(wp.add(c).cast());
        a0 = _mm512_dpbusd_epi32(a0, _mm512_loadu_si512(p0.add(c).cast()), wv);
        a1 = _mm512_dpbusd_epi32(a1, _mm512_loadu_si512(p1.add(c).cast()), wv);
        a2 = _mm512_dpbusd_epi32(a2, _mm512_loadu_si512(p2.add(c).cast()), wv);
        a3 = _mm512_dpbusd_epi32(a3, _mm512_loadu_si512(p3.add(c).cast()), wv);
        c += 64;
    }
    let mut s0 = _mm512_reduce_add_epi32(a0);
    let mut s1 = _mm512_reduce_add_epi32(a1);
    let mut s2 = _mm512_reduce_add_epi32(a2);
    let mut s3 = _mm512_reduce_add_epi32(a3);
    while c < len {
        let wi = (*wp.add(c) as i8) as i32;
        s0 += (*p0.add(c) as i32) * wi;
        s1 += (*p1.add(c) as i32) * wi;
        s2 += (*p2.add(c) as i32) * wi;
        s3 += (*p3.add(c) as i32) * wi;
        c += 1;
    }
    [s0, s1, s2, s3]
}

// ---------------------------------------------------------------------------
// Word splitting, WordPiece normalization & text reconstruction
// ---------------------------------------------------------------------------

/// A word token paired with whether whitespace preceded it (`gap`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WordSpan<'a> {
    pub text: &'a str,
    pub gap: bool,
}

/// Chinese/Japanese/fullwidth characters that stand alone as individual words
/// (matching `clean.c`'s `alone()`: UTF-8 lead byte `0xE3..=0xE9` or `0xEF`
/// with second byte `>= 0xBC`).
#[inline]
pub(crate) fn is_cjk_standalone(ch: char) -> bool {
    matches!(ch, '\u{3000}'..='\u{9FFF}' | '\u{FF00}'..='\u{FFEF}')
}

/// Split `text` into words, preserving whether whitespace preceded each word.
/// In multilingual (`DCL2`) mode, CJK/fullwidth characters are split into
/// standalone single-character words with `gap = false` between adjacent CJK
/// characters so reconstruction never injects spurious spaces.
pub(crate) fn split_words(text: &str, split_cjk: bool) -> Vec<WordSpan<'_>> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let ws_start = i;
        while i < bytes.len() {
            let ch = text[i..].chars().next().unwrap();
            if ch.is_whitespace() {
                i += ch.len_utf8();
            } else {
                break;
            }
        }
        if i >= bytes.len() {
            break;
        }

        let gap = i > ws_start && ws_start > 0;
        let word_start = i;
        let first = text[i..].chars().next().unwrap();
        if split_cjk && is_cjk_standalone(first) {
            i += first.len_utf8();
        } else {
            while i < bytes.len() {
                let ch = text[i..].chars().next().unwrap();
                if ch.is_whitespace() || (split_cjk && is_cjk_standalone(ch)) {
                    break;
                }
                i += ch.len_utf8();
            }
        }
        out.push(WordSpan {
            text: &text[word_start..i],
            gap,
        });
    }

    out
}

/// Fold accents in Latin-1 Supplement (`U+00C0..=U+00FF`) and Latin Extended-A
/// (`U+0100..=U+017F`) matching Unicode NFD + strip combining marks + lowercase.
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

/// Punctuation characters that split `DCL1` WordPiece spans into standalone tokens.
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
    matches!(c, '.' | '?' | '!' | '؟' | '。' | '？' | '！')
}

#[inline]
fn closes_sentence(word: &str) -> bool {
    word.chars().next_back().is_some_and(ends_sentence)
}

/// Rebuild cleaned text from whitespace-delimited `words` (convenience wrapper
/// used by existing tests).
#[cfg(test)]
pub(crate) fn reconstruct_text(
    original: &str,
    words: &[&str],
    scores: &[f32],
    threshold: f32,
) -> String {
    let spans: Vec<WordSpan<'_>> = words
        .iter()
        .enumerate()
        .map(|(idx, &text)| WordSpan { text, gap: idx > 0 })
        .collect();
    reconstruct_text_spans(original, &spans, scores, threshold)
}

/// Rebuild the cleaned sentence from `spans` and their keep probabilities,
/// preserving multi-script sentence terminators, Unicode capitalization, and
/// original inter-word spacing (including CJK without inserted spaces).
pub(crate) fn reconstruct_text_spans(
    original: &str,
    spans: &[WordSpan<'_>],
    scores: &[f32],
    threshold: f32,
) -> String {
    debug_assert_eq!(spans.len(), scores.len());
    if spans.is_empty() {
        return original.to_string();
    }

    let first_starts_upper = spans[0].text.chars().next().is_some_and(char::is_uppercase);
    let mut out = String::with_capacity(original.len());
    let mut kept = 0usize;
    let mut start = true;
    let mut cut = false;
    let mut pending_gap = false;

    for (i, span) in spans.iter().enumerate() {
        let word = span.text;
        let Some(last) = word.chars().next_back() else {
            continue;
        };
        pending_gap |= span.gap;

        if scores[i] < threshold {
            // A removed word leaves its sentence terminator behind when a
            // sentence follows (or at end of utterance).
            let next_starts_upper = i + 1 == spans.len()
                || spans[i + 1]
                    .text
                    .chars()
                    .next()
                    .is_some_and(char::is_uppercase);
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

        if kept > 0 && pending_gap {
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
        pending_gap = false;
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

        // 1 layer: zero attention & FFN deltas, identity norms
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

    /// Build a minimal valid multilingual `DCL2` binary model in memory.
    pub(crate) fn build_synthetic_dcl2(
        vocab: &[&str],
        delete_tokens: &[&str],
        positions: usize,
        threshold: f32,
    ) -> Vec<u8> {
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
        out.extend_from_slice(&MAGIC_DCL2_U32.to_le_bytes());
        for v in [vocab.len(), dim, layers, heads, ffn, positions, vb_len] {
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
        let push_id_norm = |buf: &mut Vec<u8>, d: usize| {
            push_vec(buf, &vec![1.0; d]);
            push_vec(buf, &vec![0.0; d]);
        };

        let mut we_q = Vec::with_capacity(vocab.len() * dim);
        for piece in vocab {
            if delete_tokens.contains(piece) {
                we_q.extend_from_slice(&[-10i8, 10i8]);
            } else {
                we_q.extend_from_slice(&[10i8, -10i8]);
            }
        }
        push_mat(&mut out, &vec![0.1; vocab.len()], &we_q);
        push_mat(&mut out, &vec![1.0; positions], &vec![0i8; positions * dim]);
        push_id_norm(&mut out, dim);

        for _ in 0..4 {
            push_zero_lin(&mut out, dim, dim);
        }
        push_id_norm(&mut out, dim);
        push_zero_lin(&mut out, dim, ffn);
        push_zero_lin(&mut out, ffn, dim);
        push_id_norm(&mut out, dim);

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
    fn u8_i8_simd_kernels_are_bit_exact_with_scalar_including_extremes() {
        let len = 195usize; // exercises 128, 64, 32, 16, and scalar tail loops
        let mut x0 = Vec::with_capacity(len);
        let mut x1 = Vec::with_capacity(len);
        let mut x2 = Vec::with_capacity(len);
        let mut x3 = Vec::with_capacity(len);
        let mut w = Vec::with_capacity(len);
        for i in 0..len {
            // Include extreme saturation-prone patterns (255 * 127, 255 * -128)
            if i < 32 {
                x0.push(255u8);
                x1.push(255u8);
                x2.push(1u8);
                x3.push(128u8);
                w.push(if i % 2 == 0 {
                    127i8 as u8
                } else {
                    (-128i8) as u8
                });
            } else if i < 64 {
                x0.push(255u8);
                x1.push(255u8);
                x2.push(255u8);
                x3.push(255u8);
                w.push(127i8 as u8);
            } else {
                x0.push(((i * 37 + 11) % 256) as u8);
                x1.push(((i * 53 + 29) % 256) as u8);
                x2.push(((i * 71 + 3) % 256) as u8);
                x3.push(((i * 19 + 200) % 256) as u8);
                w.push((((i * 41 + 7) % 256) as i32 - 128) as i8 as u8);
            }
        }

        let ref1 = dot1_u8_i8_scalar(&x0, &w);
        let ref4 = dot4_u8_i8_scalar(&x0, &x1, &x2, &x3, &w);
        assert_eq!(ref1, ref4[0]);

        let detected = detect_simd();
        assert_eq!(dot1_u8_i8_dispatch(detected, &x0, &w), ref1);
        assert_eq!(dot4_u8_i8_dispatch(detected, &x0, &x1, &x2, &x3, &w), ref4);

        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("avx2") {
                assert_eq!(unsafe { dot1_u8_i8_avx2(&x0, &w) }, ref1);
                assert_eq!(unsafe { dot4_u8_i8_avx2(&x0, &x1, &x2, &x3, &w) }, ref4);
            }
            if std::arch::is_x86_feature_detected!("avx2")
                && std::arch::is_x86_feature_detected!("avxvnni")
            {
                assert_eq!(unsafe { dot1_u8_i8_avxvnni(&x0, &w) }, ref1);
                assert_eq!(unsafe { dot4_u8_i8_avxvnni(&x0, &x1, &x2, &x3, &w) }, ref4);
            }
            if std::arch::is_x86_feature_detected!("avx512f")
                && std::arch::is_x86_feature_detected!("avx512vl")
                && std::arch::is_x86_feature_detected!("avx512vnni")
            {
                assert_eq!(unsafe { dot1_u8_i8_avx512vnni(&x0, &w) }, ref1);
                assert_eq!(
                    unsafe { dot4_u8_i8_avx512vnni(&x0, &x1, &x2, &x3, &w) },
                    ref4
                );
            }
        }
    }

    #[test]
    fn dcl2_multilingual_model_supports_cjk_spacing_and_multiscript_sentences() {
        let vocab = [
            "[PAD]",
            "[UNK]",
            "[CLS]",
            "[SEP]",
            "Euh",
            "##,",
            "bonjour",
            "le",
            "monde",
            ".",
            "あの",
            "あ",
            "の",
            "今",
            "日",
            "は",
            "。",
            "مرحبا",
            "؟",
            "uber",
            "über",
            "Äh",
            "wir",
            "gehen",
        ];
        let bytes = build_synthetic_dcl2(&vocab, &["Euh", "あ", "Äh"], 32, 0.5);
        let cleaner = ElectraCleaner::from_bytes(&bytes).unwrap();
        assert_eq!(cleaner.format(), ElectraFormat::Dcl2);
        assert!(cleaner.is_multilingual());

        // French cased removal + Unicode capitalization
        assert_eq!(cleaner.clean("Euh, bonjour le monde."), "Bonjour le monde.");
        // German umlaut capitalization
        assert_eq!(cleaner.clean("Äh, über wir gehen."), "Über wir gehen.");
        // CJK splits character-by-character without inserting spaces between kept CJK chars
        assert_eq!(cleaner.clean("あの今日は。"), "の今日は。");
        // Arabic question mark ends sentence window cleanly
        assert!(closes_sentence("مرحبا؟"));
        assert!(closes_sentence("。"));
        assert!(closes_sentence("？"));
        assert!(closes_sentence("！"));

        // Disk validation returns Dcl2
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cleanup_v2.bin");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(
            ElectraCleaner::validate_file(&path).unwrap(),
            ElectraFormat::Dcl2
        );
    }

    #[test]
    fn rejects_corrupt_and_truncated_models() {
        assert_eq!(
            ElectraCleaner::from_bytes(b"short").unwrap_err(),
            ElectraError::Format
        );
        assert_eq!(
            ElectraCleaner::from_bytes(b"DCL1short").unwrap_err(),
            ElectraError::Truncated
        );
        assert_eq!(
            ElectraCleaner::from_bytes(b"DCL2short").unwrap_err(),
            ElectraError::Truncated
        );

        let good = build_synthetic_dcl1(&base_vocab(), &["um"], 16, 0.5);
        assert!(ElectraCleaner::from_bytes(&good).is_ok());

        let mut bad_magic = good.clone();
        bad_magic[0] = b'X';
        assert_eq!(
            ElectraCleaner::from_bytes(&bad_magic).unwrap_err(),
            ElectraError::Format
        );

        assert!(matches!(
            ElectraCleaner::from_bytes(&good[..good.len() - 1]).unwrap_err(),
            ElectraError::Size { .. }
        ));

        let mut oversized = good.clone();
        oversized.push(0);
        assert!(matches!(
            ElectraCleaner::from_bytes(&oversized).unwrap_err(),
            ElectraError::Size { .. }
        ));

        let mut bad_heads = good.clone();
        bad_heads[20..24].copy_from_slice(&3i32.to_le_bytes());
        assert!(matches!(
            ElectraCleaner::from_bytes(&bad_heads).unwrap_err(),
            ElectraError::InvalidHeader(_)
        ));

        let mut nan_thresh = good.clone();
        nan_thresh[36..40].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(matches!(
            ElectraCleaner::from_bytes(&nan_thresh).unwrap_err(),
            ElectraError::InvalidHeader(_)
        ));

        let mut huge = good.clone();
        huge[4..8].copy_from_slice(&i32::MAX.to_le_bytes());
        huge[8..12].copy_from_slice(&i32::MAX.to_le_bytes());
        assert!(matches!(
            ElectraCleaner::from_bytes(&huge).unwrap_err(),
            ElectraError::Size { .. } | ElectraError::InvalidHeader(_)
        ));

        let mut overflow = good.clone();
        overflow[12..16].copy_from_slice(&i32::MAX.to_le_bytes());
        overflow[16..20].copy_from_slice(&i32::MAX.to_le_bytes());
        overflow[24..28].copy_from_slice(&i32::MAX.to_le_bytes());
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
        assert_eq!(
            ElectraCleaner::validate_file(&path).unwrap(),
            ElectraFormat::Dcl1
        );
        let loaded = ElectraCleaner::from_file(&path).unwrap();
        assert_eq!(loaded.clean("Um, we should meet."), "We should meet.");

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
        assert_eq!(fold_word("Żółć"), "zołc");
        assert_eq!(fold_word("e\u{0301}clair"), "eclair");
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

        let words2 = ["um,", "we", "go."];
        let scores2 = [0.1, 0.9, 0.9];
        assert_eq!(
            reconstruct_text("um, we go.", &words2, &scores2, 0.5),
            "we go."
        );

        let all_cut = [0.1, 0.1];
        assert_eq!(
            reconstruct_text("um uh", &["um", "uh"], &all_cut, 0.5),
            "um uh"
        );

        let brand = ["Um,", "iPhone", "works."];
        let brand_scores = [0.1, 0.9, 0.9];
        assert_eq!(
            reconstruct_text("Um, iPhone works.", &brand, &brand_scores, 0.5),
            "iPhone works."
        );
    }

    #[test]
    fn windows_long_text_on_sentence_boundaries() {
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
            "Loaded cleanup.bin in {load_ms:.1} ms (format={:?}, simd={:?}, threads={})",
            cleaner.format(),
            cleaner.simd,
            cleaner.num_threads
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
