//! Speech to text on this computer, with a time for every word. Nothing is uploaded.

use crate::{draft::state_dir, media};
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};
use std::process::Command;
use whisper_rs::{DtwMode, DtwModelPreset, DtwParameters, FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

const MODEL: &str = "ggml-large-v3-turbo.bin";

pub fn transcribe(path: &str, language: Option<&str>, vocabulary: Option<&str>) -> Result<Value> {
    let m = media::probe(path)?;
    ensure!(m.has_audio, "{path} has no sound");
    let model = state_dir().join("models").join(MODEL);
    ensure!(model.is_file(), "the speech model is missing. Download https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{MODEL} (1.6 GB) to {}", model.display());
    let out = Command::new(crate::os::tool("ffmpeg"))
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-vn", "-ac", "1", "-ar", "16000", "-f", "f32le", "-"])
        .output()
        .context("ffmpeg could not be run")?;
    ensure!(out.status.success(), "could not read the sound of {path}: {}", String::from_utf8_lossy(&out.stderr).trim());
    let pcm: Vec<f32> = out.stdout.as_chunks().0.iter().map(|b| f32::from_le_bytes(*b)).collect();

    whisper_rs::install_logging_hooks();
    let mut cp = WhisperContextParameters::default();
    // Word times from the model's own attention; whisper can't combine that with flash attention.
    cp.flash_attn(false).dtw_parameters(DtwParameters { mode: DtwMode::ModelPreset { model_preset: DtwModelPreset::LargeV3Turbo }, ..Default::default() });
    let cx = WhisperContext::new_with_params(&model, cp).context("the speech model would not load")?;
    let mut st = cx.create_state()?;
    let mut p = FullParams::new(SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 });
    p.set_language(Some(language.unwrap_or("auto")));
    p.set_token_timestamps(true);
    p.set_suppress_nst(true);
    p.set_print_progress(false);
    p.set_print_realtime(false);
    p.set_print_timestamps(false);
    // The model copies the style of this text; without it, capitals and punctuation can go missing.
    let v = vocabulary.unwrap_or_default();
    ensure!(!v.contains('\0'), "vocabulary has an invalid character");
    p.set_initial_prompt(&format!("Hello, and welcome. {v}{} Let's get started.", if v.is_empty() || v.ends_with('.') { "" } else { "." }));
    st.full(p, &pcm).context("speech recognition failed")?;

    // Tokens are parts of words, and one character can be split across tokens, so join the bytes first.
    let mut words: Vec<(Vec<u8>, f64)> = vec![];
    for seg in st.as_iter() {
        for i in 0..seg.n_tokens() {
            let t = seg.get_token(i).ok_or_else(|| anyhow!("speech recognition returned a broken result"))?;
            if t.token_id() >= cx.token_eot() {
                continue;
            }
            let (bytes, d) = (t.to_bytes()?, t.token_data());
            // The attention time marks where a token finishes. Punctuation has no sound, so it doesn't count.
            let end = if d.t_dtw >= 0 { d.t_dtw } else { d.t1 } as f64 / 100.0;
            let spoken = String::from_utf8_lossy(bytes).chars().any(char::is_alphanumeric);
            if words.is_empty() || (bytes.starts_with(b" ") && spoken) {
                words.push((bytes.to_vec(), end));
            } else if let Some(w) = words.last_mut() {
                w.0.extend_from_slice(bytes);
                if spoken {
                    w.1 = w.1.max(end);
                }
            }
        }
    }
    let ends: Vec<_> = words.iter().map(|w| (w.1, String::from_utf8_lossy(&w.0).trim().chars().count())).collect();
    let times = spans(&ends, &media::silences(path, -35.0, 0.12, m.duration_us as f64 / 1e6)?);
    let r = |v: f64| (v * 100.0).round() / 100.0;
    let list: Vec<Value> = words.iter().zip(times).map(|(w, (a, z))| json!([String::from_utf8_lossy(&w.0).trim(), r(a), r(z)])).collect();
    let text: String = words.iter().map(|w| String::from_utf8_lossy(&w.0).into_owned()).collect();
    Ok(json!({"language": whisper_rs::get_lang_str(st.full_lang_id_from_state()), "text": text.trim(), "words": list}))
}

/// Turns (word end, letters) into (start, end): a word starts where the one before ended, or after the pause between them.
fn spans(ends: &[(f64, usize)], pauses: &[[f64; 2]]) -> Vec<(f64, f64)> {
    let mut prev = 0.0;
    ends.iter()
        .map(|&(e, letters)| {
            let e = e.max(prev + 0.02);
            let pause = pauses.iter().rfind(|p| p[1] > prev && p[1] < e && p[0] >= prev - 0.25);
            // With music under the voice a pause isn't silent, so also cap how long a word can take to say.
            let start = pause.map_or(prev, |p| p[1]).max(e - 0.25 - 0.09 * letters as f64);
            // The sound of the last word before a pause carries on right up to it.
            let end = pauses.iter().find(|p| p[0] > e && p[0] - e < 0.25).map_or(e, |p| p[0]);
            prev = e;
            (start, end)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::spans;

    #[test]
    fn words_start_after_the_pause() {
        // "tape measure" | pause 2.92 to 3.45 | "it's done"
        assert_eq!(spans(&[(0.5, 4), (0.8, 8), (3.52, 4), (3.9, 6)], &[[0.9, 3.45]]), [(0.0, 0.5), (0.5, 0.9), (3.45, 3.52), (3.52, 3.9)]);
        // Music under the pause: "If" can't last three seconds.
        assert_eq!(spans(&[(1.0, 3), (4.0, 2)], &[])[1], (4.0 - 0.25 - 0.18, 4.0));
    }
}
