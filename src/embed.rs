//! Turns a text into the vector it is found by: EmbeddingGemma, 4-bit, 768 numbers, on the processor.

use std::path::Path;
use std::sync::Mutex;

use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use tokenizers::Tokenizer;

/// The most tokens the model reads; what a longer text holds beyond them is not found by meaning.
const MAX_TOKENS: usize = 2048;

pub struct Embedder {
    tokenizer: Tokenizer,
    session: Mutex<Session>,
    /// A session lives in its environment.
    _environment: Environment,
}

impl Embedder {
    /// Loads the model from `folder` with the ONNX Runtime library at `runtime`.
    pub fn load(folder: &Path, runtime: &Path) -> Result<Self, String> {
        let model = folder.join("model_q4.onnx");
        let words = folder.join("tokenizer.json");
        for file in [runtime, &model, &words] {
            std::fs::File::open(file).map_err(|e| format!("open {}: {e}", file.display()))?;
        }
        let environment = ort::init_from(runtime)
            .map_err(|e| format!("load {}: {e}", runtime.display()))?
            .build()
            .map_err(|e| format!("start {}: {e}", runtime.display()))?;
        let threads = std::thread::available_parallelism().map_err(|e| format!("count the processors: {e}"))?;
        let session = Session::builder(&environment)
            .map_err(|e| format!("start the model: {e}"))?
            .with_intra_threads(threads.get())
            .map_err(|e| format!("start the model: {e}"))?
            .commit_from_file(&model)
            .map_err(|e| format!("load {}: {e}", model.display()))?;
        let tokenizer = Tokenizer::from_file(&words).map_err(|e| format!("load {}: {e}", words.display()))?;
        Ok(Self { tokenizer, session: Mutex::new(session), _environment: environment })
    }

    /// The vector of `text`, of length 1.
    pub fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
        let words = self.tokenizer.encode(text, true).map_err(|e| format!("split the text into tokens: {e}"))?;
        let length = words.len().min(MAX_TOKENS);
        let tensor = |numbers: &[u32]| {
            let numbers: Vec<i64> = numbers[..length].iter().map(|&n| i64::from(n)).collect();
            Tensor::from_array((vec![1, length as i64], numbers.into_boxed_slice())).map_err(|e| format!("prepare the text: {e}"))
        };
        let (ids, mask) = (tensor(words.get_ids())?, tensor(words.get_attention_mask())?);
        let mut session = self.session.lock().expect("a panic ends the program");
        let found = session.run(ort::inputs![ids, mask]).map_err(|e| format!("run the model: {e}"))?;
        // Output 0 is a vector for each token, output 1 the one for the whole text.
        let (_, vector) = found[1].try_extract_tensor::<f32>().map_err(|e| format!("read the vector: {e}"))?;
        let size = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
        Ok(vector.iter().map(|v| v / size).collect())
    }
}
