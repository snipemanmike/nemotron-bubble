//! Speech recognition: the model list, model downloads, and one small streaming
//! interface (`push` audio, then `finish`) over every supported model.

use anyhow::{Context, Result, anyhow, bail};
use parakeet_rs::{
    CohereASR, ExecutionConfig, Nemotron, NemotronMode, ParakeetTDT, TranscriptMode, Transcriber,
};
use parakeet_rs::ort::environment::Environment;
use std::env;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

pub const SAMPLE_RATE: usize = 16_000;

pub struct ModelInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub detail: &'static str,
    /// Folder under `models\`.
    dir: &'static str,
    /// Pinned to an exact revision so a download can never silently change.
    base_url: &'static str,
    files: &'static [(&'static str, u64)],
}

pub const MODELS: [ModelInfo; 3] = [
    ModelInfo {
        id: "parakeet",
        name: "Parakeet v3",
        detail: "Fastest. 25 languages.",
        dir: "parakeet",
        base_url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/14bad591109f9512ad41f964d38c55b3c5d4a67e",
        files: &[
            ("vocab.txt", 93_939),
            ("decoder_joint-model.int8.onnx", 23_543_873),
            ("encoder-model.int8.onnx", 636_386_400),
        ],
    },
    ModelInfo {
        id: "cohere",
        name: "Cohere Nano",
        detail: "Fewer mistakes, a bit slower. 14 languages.",
        dir: "cohere-nano",
        base_url: "https://huggingface.co/altunenes/parakeet-rs/resolve/6dc29320cd91b7f89552bd27cf2042faebc65f70/cohere-transcribe-2.0-nano",
        files: &[
            ("tokenizer.json", 1_816_684),
            ("decoder_model_merged_quantized.onnx", 391_513),
            ("decoder_model_merged_quantized.onnx.data", 142_659_584),
            ("encoder_model_quantized.onnx", 3_800_514),
            ("encoder_model_quantized.onnx.data", 527_570_944),
        ],
    },
    ModelInfo {
        id: "nemotron",
        name: "Nemotron",
        detail: "Word-by-word live typing. English, 2.5 GB RAM.",
        dir: "nemotron",
        base_url: "https://huggingface.co/altunenes/parakeet-rs/resolve/6dc29320cd91b7f89552bd27cf2042faebc65f70/nemotron-speech-streaming-en-0.6b",
        files: &[
            ("tokenizer.model", 251_056),
            ("decoder_joint.onnx", 35_842_420),
            ("encoder.onnx", 4_026_060),
            ("encoder.onnx.data", 2_477_522_944),
        ],
    },
];

/// Look a model up by id, falling back to the default (first) one.
pub fn model_info(id: &str) -> &'static ModelInfo {
    MODELS.iter().find(|m| m.id == id).unwrap_or(&MODELS[0])
}

impl ModelInfo {
    pub fn download_mb(&self) -> u64 {
        self.files.iter().map(|(_, size)| size).sum::<u64>() / 1_000_000
    }

    /// The folder holding this model, if every file is there. Sizes are not checked
    /// here: older exports of the same model work too.
    pub fn installed_dir(&self) -> Option<PathBuf> {
        let mut candidates = Vec::new();
        if self.id == "nemotron" {
            candidates.extend(env::var_os("NEMOTRON_MODEL_DIR").map(PathBuf::from));
        }
        for root in model_roots() {
            candidates.push(root.join(self.dir));
            if self.id == "nemotron" {
                candidates.push(root.join("nemotron_multi"));
            }
        }
        candidates
            .into_iter()
            .find(|dir| self.files.iter().all(|(name, _)| dir.join(name).exists()))
    }

    /// Download every missing file with the curl that ships with Windows 10+.
    /// Interrupted downloads resume. `progress` gets a percentage.
    pub fn download(&self, progress: impl Fn(u8)) -> Result<()> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let dir = download_root()?.join(self.dir);
        fs::create_dir_all(&dir)?;
        let total: u64 = self.files.iter().map(|(_, size)| size).sum();
        let mut done = 0u64;
        let len = |path: &Path| fs::metadata(path).map(|m| m.len()).unwrap_or(0);

        for (name, size) in self.files {
            let target = dir.join(name);
            if len(&target) != *size {
                let part = dir.join(format!("{name}.part"));
                if len(&part) > *size {
                    fs::remove_file(&part)?;
                }
                if len(&part) < *size {
                    let child = Command::new("curl.exe")
                        .args(["-fsSL", "--retry", "3", "--connect-timeout", "20", "-C", "-", "-o"])
                        .arg(&part)
                        .arg(format!("{}/{name}", self.base_url))
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .creation_flags(CREATE_NO_WINDOW)
                        .spawn()
                        .context("could not start curl")?;
                    *lock_download() = Some(child);
                    let status = loop {
                        let polled = match lock_download().as_mut() {
                            Some(child) => child.try_wait()?,
                            None => bail!("download cancelled"),
                        };
                        if let Some(status) = polled {
                            break status;
                        }
                        progress(((done + len(&part)) * 100 / total).min(99) as u8);
                        std::thread::sleep(Duration::from_millis(400));
                    };
                    *lock_download() = None;
                    if !status.success() {
                        bail!("download failed, check your internet connection");
                    }
                }
                if len(&part) != *size {
                    let _ = fs::remove_file(&part);
                    bail!("{name} arrived with the wrong size");
                }
                fs::rename(&part, &target)?;
            }
            done += size;
        }
        Ok(())
    }
}

static DOWNLOAD: Mutex<Option<Child>> = Mutex::new(None);

fn lock_download() -> std::sync::MutexGuard<'static, Option<Child>> {
    DOWNLOAD.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Stop a running download when the app quits. The partial file resumes next time.
pub fn cancel_download() {
    if let Some(mut child) = lock_download().take() {
        let _ = child.kill();
    }
}

/// `models` folders to search: the working directory, then upward from the exe.
/// Walking up matters for "Start with Windows" (working directory is System32) and
/// for the cargo layout, where the exe sits in target\release.
fn model_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(cwd) = env::current_dir() {
        roots.push(cwd.join("models"));
    }
    if let Ok(exe) = env::current_exe() {
        roots.extend(exe.ancestors().skip(1).take(5).map(|dir| dir.join("models")));
    }
    roots
}

/// Reuse the existing `models` folder, or make one next to the exe.
fn download_root() -> Result<PathBuf> {
    if let Some(root) = model_roots().into_iter().find(|root| root.is_dir()) {
        return Ok(root);
    }
    let exe = env::current_exe()?;
    let dir = exe.parent().ok_or_else(|| anyhow!("no folder for the app"))?;
    Ok(dir.join("models"))
}

/// The ONNX Runtime environment. A process may only ever create one, so it is kept and
/// shared by every model loaded.
fn runtime() -> Result<Environment> {
    static RUNTIME: Mutex<Option<Environment>> = Mutex::new(None);
    let mut runtime = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(environment) = runtime.as_ref() {
        return Ok(environment.clone());
    }
    Ok(runtime.insert(parakeet_rs::ort::init().build()?).clone())
}

enum Engine {
    Parakeet(ParakeetTDT),
    Cohere(CohereASR),
    Nemotron(Nemotron),
}

/// A loaded model plus the dictation in progress.
pub struct Recognizer {
    pub id: &'static str,
    engine: Engine,
    audio: Vec<f32>,
    /// Loudness (RMS) of each complete 30 ms frame in `audio`.
    frames: Vec<f32>,
    text: String,
}

const FRAME: usize = SAMPLE_RATE * 30 / 1000;
/// Phrases are transcribed while you are still talking, so stopping only has the last
/// few words left to do. A phrase ends at a pause once it is this long...
const PHRASE_MIN_FRAMES: usize = 5_000 / 30;
/// ...and is cut at its quietest recent moment if no pause shows up by this length.
const PHRASE_MAX_FRAMES: usize = 24_000 / 30;
const PAUSE_FRAMES: usize = 390 / 30;

impl Recognizer {
    pub fn load(info: &'static ModelInfo) -> Result<Self> {
        let dir = info
            .installed_dir()
            .ok_or_else(|| anyhow!("{} is not downloaded yet", info.name))?;
        // Half the logical processors is roughly the number of physical cores.
        let threads = std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(2, 8));
        let config = ExecutionConfig::new()
            .with_environment(runtime()?)
            .with_intra_threads(threads);
        let config = Some(config);
        let engine = match info.id {
            "cohere" => Engine::Cohere(CohereASR::from_pretrained(&dir, config)?),
            "nemotron" => {
                let mut model = Nemotron::from_pretrained(&dir, config)?;
                if model.mode() == NemotronMode::Multilingual {
                    model.set_target_lang("auto")?;
                }
                Engine::Nemotron(model)
            }
            _ => Engine::Parakeet(ParakeetTDT::from_pretrained(&dir, config)?),
        };
        let mut recognizer = Self {
            id: info.id,
            engine,
            audio: Vec::new(),
            frames: Vec::new(),
            text: String::new(),
        };
        // The first run is slower than the rest, so get it out of the way now.
        recognizer.run(vec![0.0; SAMPLE_RATE])?;
        recognizer.reset();
        Ok(recognizer)
    }

    pub fn reset(&mut self) {
        self.audio.clear();
        self.frames.clear();
        self.text.clear();
        if let Engine::Nemotron(model) = &mut self.engine {
            model.reset();
        }
    }

    pub fn text(&self) -> &str {
        self.text.trim()
    }

    /// Feed 16 kHz mono audio. Returns any newly recognized text.
    pub fn push(&mut self, samples: &[f32]) -> Result<String> {
        self.audio.extend_from_slice(samples);
        if let Engine::Nemotron(model) = &self.engine {
            let chunk = model.chunk_samples();
            let mut new = String::new();
            while self.audio.len() >= chunk {
                let audio = self.audio.drain(..chunk).collect();
                new += &self.run(audio)?;
            }
            return Ok(new);
        }

        let before = self.frames.len();
        while (self.frames.len() + 1) * FRAME <= self.audio.len() {
            let start = self.frames.len() * FRAME;
            self.frames.push(rms(&self.audio[start..start + FRAME]));
        }
        if self.frames.len() == before {
            return Ok(String::new());
        }
        match phrase_end(&self.frames) {
            Some(end) => {
                let audio: Vec<f32> = self.audio.drain(..end * FRAME).collect();
                let frames: Vec<f32> = self.frames.drain(..end).collect();
                self.run_phrase(audio, &frames)
            }
            None => Ok(String::new()),
        }
    }

    /// Transcribe whatever is left. `fast` skips Nemotron's extra flush passes.
    pub fn finish(&mut self, fast: bool) -> Result<String> {
        let audio = std::mem::take(&mut self.audio);
        let frames = std::mem::take(&mut self.frames);
        if let Engine::Nemotron(model) = &self.engine {
            let chunk = model.chunk_samples();
            let mut new = String::new();
            if !audio.is_empty() {
                let mut last = audio;
                last.resize(chunk, 0.0);
                new += &self.run(last)?;
            }
            for _ in 0..if fast { 0 } else { 3 } {
                new += &self.run(vec![0.0; chunk])?;
            }
            return Ok(new);
        }
        self.run_phrase(audio, &frames)
    }

    fn run_phrase(&mut self, mut audio: Vec<f32>, frames: &[f32]) -> Result<String> {
        if !has_sound(frames) {
            return Ok(String::new());
        }
        // Models can clip a word that touches the very end, and dislike tiny inputs.
        let padded = (audio.len() + SAMPLE_RATE / 5).max(SAMPLE_RATE);
        audio.resize(padded, 0.0);
        self.run(audio)
    }

    fn run(&mut self, audio: Vec<f32>) -> Result<String> {
        let new = match &mut self.engine {
            // Nemotron does its own spacing between chunks.
            Engine::Nemotron(model) => model.transcribe_chunk(&audio)?,
            Engine::Parakeet(model) => {
                let result = model.transcribe_samples(audio, SAMPLE_RATE as u32, 1, None)?;
                join_phrase(&self.text, &result.text)
            }
            Engine::Cohere(model) => {
                let result = model.transcribe(&audio, None, TranscriptMode::Clean, None)?;
                join_phrase(&self.text, &result.text)
            }
        };
        self.text += &new;
        Ok(new)
    }
}

/// The phrase with a leading space if it follows earlier text.
fn join_phrase(before: &str, phrase: &str) -> String {
    let phrase = phrase.trim();
    if before.is_empty() || phrase.is_empty() {
        phrase.to_string()
    } else {
        format!(" {phrase}")
    }
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|v| v * v).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

/// The loudness that 90% of frames stay under: a stand-in for "speech level" that works
/// for quiet and loud microphones alike.
fn loud_level(frames: &[f32]) -> f32 {
    let mut sorted = frames.to_vec();
    sorted.sort_by(f32::total_cmp);
    sorted.get(sorted.len() * 9 / 10).copied().unwrap_or(0.0)
}

/// Only rules out a muted or dead-silent microphone; the models handle ordinary noise.
fn has_sound(frames: &[f32]) -> bool {
    frames.iter().filter(|&&f| f > 0.0003).count() >= 3
}

/// Where to cut a finished phrase, in frames, or None to keep listening.
fn phrase_end(frames: &[f32]) -> Option<usize> {
    let n = frames.len();
    if n < PHRASE_MIN_FRAMES {
        return None;
    }
    let quiet = loud_level(frames) * 0.15;
    if frames[n - PAUSE_FRAMES..].iter().all(|&f| f <= quiet) {
        return Some(n);
    }
    if n < PHRASE_MAX_FRAMES {
        return None;
    }
    // No pause: cut in the middle of the quietest 210 ms of the last 8 seconds.
    const WINDOW: usize = 7;
    let from = n - 8_000 / 30;
    (from..=n - WINDOW)
        .min_by(|&a, &b| {
            let sum = |i: usize| frames[i..i + WINDOW].iter().sum::<f32>();
            sum(a).total_cmp(&sum(b))
        })
        .map(|i| i + WINDOW / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phrase_waits_for_a_pause() {
        let mut frames = vec![0.1; PHRASE_MIN_FRAMES + 20];
        assert_eq!(phrase_end(&frames), None);
        frames.extend(vec![0.001; PAUSE_FRAMES]);
        assert_eq!(phrase_end(&frames), Some(frames.len()));
    }

    #[test]
    fn short_phrases_are_never_cut() {
        let mut frames = vec![0.1; 40];
        frames.extend(vec![0.0; PAUSE_FRAMES]);
        assert_eq!(phrase_end(&frames), None);
    }

    #[test]
    fn pauses_work_on_a_very_quiet_mic() {
        let mut frames = vec![0.002; PHRASE_MIN_FRAMES];
        frames.extend(vec![0.0001; PAUSE_FRAMES]);
        assert_eq!(phrase_end(&frames), Some(frames.len()));
    }

    #[test]
    fn nonstop_speech_is_cut_at_its_quietest_point() {
        let mut frames = vec![0.1; PHRASE_MAX_FRAMES];
        let dip = PHRASE_MAX_FRAMES - 100;
        frames[dip..dip + 7].fill(0.05);
        assert_eq!(phrase_end(&frames), Some(dip + 3));
    }

    #[test]
    fn silence_is_ignored() {
        assert!(!has_sound(&[0.0; 100]));
        assert!(has_sound(&[0.002; 100]));
    }

    #[test]
    fn phrases_join_with_one_space() {
        assert_eq!(join_phrase("", " Hello. "), "Hello.");
        assert_eq!(join_phrase("Hello.", " There."), " There.");
        assert_eq!(join_phrase("Hello.", "  "), "");
    }
}
