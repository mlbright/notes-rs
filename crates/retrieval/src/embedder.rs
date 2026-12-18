//! `Retrieval::Embedder` (app/models/retrieval/embedder.rb): embeddings from
//! the pinned bge-small-en-v1.5 int8 model, run with the same ONNX Runtime
//! library as the Reference and a tokenizer that gives its token IDs
//! (decision 7, vectors/embeddings.json).
//!
//! The Reference runs informers' "embedding" pipeline with CLS pooling: the
//! tokenizer truncates to the model's maximum length, the model's first
//! output row is taken, and the vector is normalized in Ruby Floats (f64,
//! with `Array#sum`'s compensated summation) before being packed as float32.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use rails_compat::ruby::float_sum;
use tokenizers::{EncodeOptions, Encoding, Tokenizer, TruncationParams};

pub const MODEL: &str = "Xenova/bge-small-en-v1.5";
pub const REVISION: &str = "ea104dacec62c0de699686887e3f920caeb4f3e3";
pub const DTYPE: &str = "q8";
/// The model's maximum sequence length (tokenizer_config.json).
pub const MAX_TOKENS: usize = 512;

/// bge models embed queries with an instruction prefix and documents without.
pub const QUERY_PREFIX: &str = "Represent this sentence for searching relevant passages: ";

/// Identifies the model that produced an embedding, in `passages.embedding_model`.
pub fn model_key() -> String {
    format!("{MODEL}@{}/{DTYPE}", &REVISION[..7])
}

/// Where the model's files live under a models directory (the Reference's
/// `vendor/models`).
pub fn model_dir(models: &Path) -> PathBuf {
    models.join(MODEL).join(REVISION)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Queries: ONNX Runtime's default thread count, like the Reference's
    /// query session.
    Query,
    /// Documents (Passages): two intra-op threads, like the Reference.
    Document,
}

#[derive(Debug)]
pub struct Unavailable(pub String);

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "embedding model unavailable: {}", self.0)
    }
}

impl std::error::Error for Unavailable {}

fn unavailable(error: impl std::fmt::Display) -> Unavailable {
    Unavailable(error.to_string())
}

static ENVIRONMENT: OnceLock<Result<Arc<Environment>, String>> = OnceLock::new();

/// Loads ONNX Runtime from `library` once per process.
fn environment(library: &Path) -> Result<Arc<Environment>, Unavailable> {
    ENVIRONMENT
        .get_or_init(|| {
            let builder = ort::init_from(library).map_err(|e| e.to_string())?;
            builder.with_name("notes").build().map(Arc::new).map_err(|e| e.to_string())
        })
        .clone()
        .map_err(Unavailable)
}

/// One model session and its tokenizer.
pub struct Embedder {
    kind: Kind,
    tokenizer: Tokenizer,
    options: EncodeOptions,
    session: Mutex<Session>,
    input_names: Vec<String>,
    _environment: Arc<Environment>,
}

impl Embedder {
    /// Loads the model from `models` (a `vendor/models` directory) with the
    /// ONNX Runtime shared library at `library`.
    pub fn load(models: &Path, library: &Path, kind: Kind) -> Result<Embedder, Unavailable> {
        let dir = model_dir(models);
        let environment = environment(library)?;
        let tokenizer = tokenizers::from_file(dir.join("tokenizer.json")).map_err(unavailable)?;
        // One text at a time, so no padding.
        let options = EncodeOptions::default().with_truncation(TruncationParams::new(MAX_TOKENS)).without_padding();
        let mut builder = Session::builder(&environment).map_err(unavailable)?;
        if kind == Kind::Document {
            builder = builder.with_intra_threads(2).map_err(unavailable)?;
        }
        let session = builder.commit_from_file(dir.join("onnx/model_quantized.onnx")).map_err(unavailable)?;
        let input_names = session.inputs().iter().map(|input| input.name().to_string()).collect();
        Ok(Embedder { kind, tokenizer, options, session: Mutex::new(session), input_names, _environment: environment })
    }

    /// The text the model sees: queries get the bge instruction prefix.
    pub fn model_text(&self, text: &str) -> String {
        match self.kind {
            Kind::Query => format!("{QUERY_PREFIX}{text}"),
            Kind::Document => text.to_string(),
        }
    }

    /// Token IDs for `text` as the model receives them (after the prefix and
    /// truncation).
    pub fn token_ids(&self, text: &str) -> Result<Vec<u32>, Unavailable> {
        Ok(self.encode(text)?.ids().to_vec())
    }

    fn encode(&self, text: &str) -> Result<Encoding, Unavailable> {
        let mut encodings = self.tokenizer.encode(self.model_text(text), &self.options).wait().map_err(unavailable)?;
        encodings.pop().ok_or_else(|| Unavailable("no encoding".into()))
    }

    /// The normalized embedding, rounded to float32 as it is stored.
    pub fn embed(&self, text: &str) -> Result<Vec<f32>, Unavailable> {
        let encoding = self.encode(text)?;
        let n = encoding.len();
        let ids: Vec<i64> = encoding.ids().iter().map(|&i| i64::from(i)).collect();
        // Absent when every token is attended to, and when every type ID is 0.
        let mask: Vec<i64> = encoding.attention_mask().map_or(vec![1; n], |m| m.iter().map(|&i| i64::from(i)).collect());
        let types: Vec<i64> = encoding.type_ids().map_or(vec![0; n], |t| t.iter().map(|&i| i64::from(i)).collect());
        let mut inputs = Vec::new();
        for name in &self.input_names {
            let data = match name.as_str() {
                "input_ids" => ids.clone(),
                "attention_mask" => mask.clone(),
                "token_type_ids" => types.clone(),
                other => return Err(Unavailable(format!("unexpected model input {other}"))),
            };
            let tensor = Tensor::from_array(([1_usize, n], data)).map_err(unavailable)?;
            inputs.push((name.clone(), tensor));
        }
        let mut session = self.session.lock().map_err(|_| Unavailable("session lock poisoned".into()))?;
        let outputs = session.run(inputs).map_err(unavailable)?;
        if outputs.len() != 1 {
            return Err(Unavailable(format!("expected one model output, got {}", outputs.len())));
        }
        let (shape, values) = outputs[0].try_extract_tensor::<f32>().map_err(unavailable)?;
        let width = usize::try_from(*shape.last().ok_or_else(|| Unavailable("scalar output".into()))?).map_err(unavailable)?;
        // CLS pooling: the first token's row, as Ruby Floats.
        let row: Vec<f64> = values[..width].iter().map(|&v| f64::from(v)).collect();
        let norm = float_sum(row.iter().map(|v| v * v)).sqrt();
        Ok(row.iter().map(|v| (v / norm) as f32).collect())
    }
}

/// `Passage.pack_embedding`: little-endian float32, the format sqlite-vec reads.
pub fn pack(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// The inverse of [`pack`].
pub fn unpack(bytes: &[u8]) -> Vec<f32> {
    bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect()
}
