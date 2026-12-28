//! Turns a text into the vector it is found by: EmbeddingGemma, 4-bit, 768 numbers, on the processor.
//!
//! One task owns the model. Texts wait in its queue; several runs of the model go on side by side, each with some of the texts
//! that wait, so that many questions at once don't stand in one line. There is one session for each processor.

use std::collections::VecDeque;
use std::path::Path;

use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use tokenizers::Tokenizer;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;

use crate::wrong::Wrong;

/// The most tokens the model reads; what a longer text holds beyond them is not found by meaning.
const MAX_TOKENS: usize = 2048;

/// The words the model was trained to see before a question, and before a text that is to be found.
const QUESTION: &str = "task: search result | query: ";
const MEMORY: &str = "title: none | text: ";

/// The way vectors are made: this model, these words. Whoever changes it raises the number, and the store makes its vectors anew.
pub const WAY: i64 = 1;

/// The most tokens in a run of several texts, each counted as long as the longest: two or three questions. A longer text runs alone.
const RUN_TOKENS: usize = 64;

type Vector = Result<Vec<f32>, String>;

struct Waiting {
    tokens: Vec<i64>,
    answer: oneshot::Sender<Vector>,
}

pub struct Embedder {
    tokenizer: Tokenizer,
    queue: mpsc::UnboundedSender<Waiting>,
}

impl Embedder {
    /// Loads the model from `folder` with the ONNX Runtime library at `runtime`.
    pub async fn load(folder: &Path, runtime: &Path) -> Result<Self, String> {
        let model = folder.join("model_q4.onnx");
        let words = folder.join("tokenizer.json");
        for file in [runtime, &model, &words] {
            std::fs::File::open(file).map_err(|e| format!("open {}: {e}", file.display()))?;
        }
        let environment = ort::init_from(runtime)
            .map_err(|e| format!("load {}: {e}", runtime.display()))?
            .build()
            .map_err(|e| format!("start {}: {e}", runtime.display()))?;
        let mut loading = JoinSet::new();
        for _ in 0..std::thread::available_parallelism().map_err(|e| format!("count the processors: {e}"))?.get() {
            let (environment, model) = (environment.clone(), model.clone());
            loading.spawn_blocking(move || session(&environment, &model));
        }
        let sessions = loading.join_all().await.into_iter().collect::<Result<Vec<_>, _>>()?;
        let tokenizer = Tokenizer::from_file(&words).map_err(|e| format!("load {}: {e}", words.display()))?;
        let (queue, waiting) = mpsc::unbounded_channel();
        tokio::spawn(serve(environment, sessions, waiting));
        Ok(Self { tokenizer, queue })
    }

    /// The vectors of these questions, made side by side.
    pub async fn questions(&self, questions: &[String]) -> Result<Vec<Vec<f32>>, Wrong> {
        self.embed(questions.iter().map(|question| format!("{QUESTION}{question}"))).await
    }

    /// The vectors by which memories with these texts are found.
    pub async fn memories(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, Wrong> {
        self.embed(texts.iter().map(|text| format!("{MEMORY}{text}"))).await
    }

    /// The vectors of `texts`, each of length 1.
    async fn embed(&self, texts: impl Iterator<Item = String>) -> Result<Vec<Vec<f32>>, Wrong> {
        let mut answers = Vec::new();
        for text in texts {
            let words = self.tokenizer.encode(text, true).map_err(|e| Wrong::Broke(format!("split the text into tokens: {e}")))?;
            let tokens = words.get_ids().iter().take(MAX_TOKENS).map(|&n| i64::from(n)).collect();
            let (answer, vector) = oneshot::channel();
            self.queue.send(Waiting { tokens, answer }).expect("the model's task lives as long as its queue");
            answers.push(vector);
        }
        let mut vectors = Vec::new();
        for answer in answers {
            vectors.push(answer.await.expect("every text is answered").map_err(Wrong::Broke)?);
        }
        Ok(vectors)
    }
}

fn session(environment: &Environment, model: &Path) -> Result<Session, String> {
    Session::builder(environment)
        .map_err(|e| format!("start the model: {e}"))?
        // A run stays on the thread it begins on: more threads would spend most of their time waking each other.
        .with_intra_threads(1)
        .map_err(|e| format!("start the model: {e}"))?
        .commit_from_file(model)
        .map_err(|e| format!("load {}: {e}", model.display()))
}

/// A session lives in its environment.
async fn serve(_environment: Environment, mut free: Vec<Session>, mut queue: mpsc::UnboundedReceiver<Waiting>) {
    let mut waiting = VecDeque::new();
    let mut runs = JoinSet::new();
    let mut new = Vec::new();
    loop {
        while !waiting.is_empty()
            && let Some(session) = free.pop()
        {
            let texts = next(&mut waiting);
            runs.spawn_blocking(|| run(session, texts));
        }
        tokio::select! {
            count = queue.recv_many(&mut new, 64) => match count {
                0 => return,
                _ => waiting.extend(new.drain(..)),
            },
            Some(session) = runs.join_next() => free.push(session.expect("a panic ends the program")),
        }
    }
}

/// The texts of the next run, those that wait the longest.
fn next(waiting: &mut VecDeque<Waiting>) -> Vec<Waiting> {
    let mut texts: Vec<Waiting> = Vec::new();
    let mut longest = 0;
    while let Some(text) = waiting.front() {
        longest = longest.max(text.tokens.len());
        if !texts.is_empty() && longest * (texts.len() + 1) > RUN_TOKENS {
            break;
        }
        texts.extend(waiting.pop_front());
    }
    texts
}

fn run(mut session: Session, texts: Vec<Waiting>) -> Session {
    let vectors = vectors(&mut session, &texts);
    for (n, text) in texts.into_iter().enumerate() {
        // Whoever asked may be gone.
        _ = text.answer.send(vectors.as_ref().map(|v| v[n].clone()).map_err(String::clone));
    }
    session
}

fn vectors(session: &mut Session, texts: &[Waiting]) -> Result<Vec<Vec<f32>>, String> {
    let longest = texts.iter().map(|t| t.tokens.len()).max().unwrap_or(0);
    let tensor = |number: fn(Option<&i64>) -> i64| {
        let numbers: Vec<i64> = texts.iter().flat_map(|t| (0..longest).map(move |n| number(t.tokens.get(n)))).collect();
        Tensor::from_array((vec![texts.len() as i64, longest as i64], numbers.into_boxed_slice()))
            .map_err(|e| format!("prepare the text: {e}"))
    };
    let tokens = tensor(|token| token.copied().unwrap_or(0))?;
    let mask = tensor(|token| i64::from(token.is_some()))?;
    let found = session.run(ort::inputs![tokens, mask]).map_err(|e| format!("run the model: {e}"))?;
    // Output 0 is a vector for each token, output 1 the one for the whole text.
    let (_, numbers) = found[1].try_extract_tensor::<f32>().map_err(|e| format!("read the vector: {e}"))?;
    Ok(numbers
        .chunks_exact(numbers.len() / texts.len())
        .map(|vector| {
            let size = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
            vector.iter().map(|v| v / size).collect()
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(lengths: &[usize]) -> Vec<usize> {
        let mut waiting: VecDeque<Waiting> =
            lengths.iter().map(|&n| Waiting { tokens: vec![1; n], answer: oneshot::channel().0 }).collect();
        std::iter::from_fn(|| Some(next(&mut waiting).len()).filter(|&n| n > 0)).collect()
    }

    #[test]
    fn questions_run_together_and_a_long_text_alone() {
        assert_eq!(runs(&[25; 5]), [2, 2, 1]);
        assert_eq!(runs(&[25, 25, 2048, 25]), [2, 1, 1]);
    }
}
