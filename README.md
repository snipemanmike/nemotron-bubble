<div align="center">

# Nemotron Bubble

**A tiny, fast push-to-talk dictation bubble for Windows.**

Press your shortcut, speak, and your words appear at the cursor — powered by **on-device** speech recognition.

<img src="docs/demo.gif" width="460" alt="Nemotron Bubble live waveform" />

![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11-0078D6?logo=windows&logoColor=white)
![Built with Rust](https://img.shields.io/badge/built%20with-Rust-CE412B?logo=rust&logoColor=white)
![100% offline](https://img.shields.io/badge/100%25-offline-2ea44f)
![License: MIT](https://img.shields.io/badge/license-MIT-blue)

</div>

---

## Features

- **Push-to-talk**: one shortcut (default `Ctrl+Space`) starts and stops dictation from any app.
- **Fast**: phrases are transcribed while you are still talking, so the text lands a fraction of a second after you stop.
- **Three models**: pick one in settings and the app downloads it for you.
- **Private and offline**: speech never leaves your PC. The internet is only used to download a model.
- **A waveform you can see**: the meter adapts to your microphone, quiet or loud.
- **Out of the way**: a small floating bubble you can drag anywhere, or just the tray icon.
- **Simple insertion**: the text is pasted once when you stop, or typed while you talk if you prefer.

## Models

| Model | Best for | Download | RAM when loaded | Stop to text | Word errors |
| --- | --- | --- | --- | --- | --- |
| **Parakeet v3** (default) | Speed, 25 languages | 660 MB | about 0.8 GB | 0.14 s | 4.0% |
| **Cohere Nano** | Accuracy, 14 languages | 676 MB | about 0.8 GB | 0.16 s | 3.1% |
| **Nemotron** | Word-by-word live typing, English | 2.5 GB | about 2.5 GB | 0.5 s | 4.7% |

Measured on an Intel i9-10850K (CPU only) with 73 short English LibriSpeech clips. Stop to text is the median; it is longer when you stop in the middle of a long sentence. Memory rises by a few hundred MB while transcribing.

## Settings

<img src="docs/settings.png" width="620" alt="Settings window" />

## Requirements

- **Windows 10 or 11** (64-bit) and a microphone.
- Disk space and memory for the model you pick (see above).
- To build from source: the [Rust toolchain](https://rustup.rs) (MSVC).

Turn off *Keep model loaded* to free the memory until your first dictation.

## Quick start

```powershell
git clone https://github.com/snipemanmike/nemotron-bubble.git
cd nemotron-bubble
cargo run --release
```

Click the bubble to open settings, then click a model to download it. Models are stored in the `models` folder.

For Nemotron's multilingual version, run `.\scripts\download-nemotron.ps1 -Multilingual`, or point `$env:NEMOTRON_MODEL_DIR` at your own folder.

## Controls

| Action | How |
| --- | --- |
| Start / stop dictation | your shortcut (default `Ctrl+Space`) |
| Change the shortcut | open settings, click the shortcut, press the new combo |
| Open / close settings | click the bubble **or** the tray icon |
| Move the bubble | drag it |
| Tray menu (start, show/hide, quit) | right-click the tray icon |

## How it works

A small Rust app built directly on the Win32 API, with no Electron and no web view. [`cpal`](https://crates.io/crates/cpal) captures the microphone and [`parakeet-rs`](https://crates.io/crates/parakeet-rs) runs the models on the CPU. `src/asr.rs` holds the models and downloads; `src/main.rs` is everything else. The bubble is a per-pixel-alpha layered window drawn by a small software canvas.

## Build

```powershell
cargo build --release            # the app
cargo test                       # the tests
cargo run --release -- --self-test   # load every downloaded model

# Regenerate the README art (bubble.png, demo.gif, settings.png)
cargo run --release --features assets -- --render-assets docs
```

## Credits

- Speech recognition runtime: [parakeet-rs](https://github.com/altunenes/parakeet-rs).
- [Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) by NVIDIA (CC BY 4.0), [ONNX export](https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx) by istupakov.
- [Cohere Transcribe 2 Nano](https://huggingface.co/CohereLabs/cohere-transcribe-2.0-nano) by Cohere Labs (Apache 2.0).
- [Nemotron Speech Streaming](https://huggingface.co/nvidia/nemotron-speech-streaming-en-0.6b) by NVIDIA.

## License

MIT — see [LICENSE](LICENSE).
