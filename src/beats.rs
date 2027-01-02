//! Finds the beat of a music track, so cuts can land on it. Method: Ellis, "Beat Tracking by Dynamic Programming" (2007).

use crate::media;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::process::Command;

const RATE: usize = 22050;
/// 5 ms, a sixth of a frame at 30 fps.
const HOP: usize = 110;
const STEP: f64 = HOP as f64 / RATE as f64;
/// Upper edge of each frequency band in Hz. The first is where the kick drum is.
const BANDS: [f32; 5] = [150.0, 400.0, 1200.0, 4000.0, 10000.0];

pub fn find(path: &str, from: f64, to: Option<f64>) -> Result<Value> {
    let m = media::probe(path)?;
    ensure!(m.has_audio, "{} has no sound", m.name);
    let end = to.unwrap_or(from + 120.0).min(m.duration_us.max(m.audio_us) as f64 / 1e6);
    ensure!(from >= 0.0 && end - from >= 4.0, "give at least 4 seconds of music");
    ensure!(end - from <= 900.0, "that is over 15 minutes; give `from` and `to`");
    let out = Command::new(crate::os::tool("ffmpeg"))
        .args(["-v", "error", "-nostdin", "-ss", &from.to_string(), "-t", &(end - from).to_string(), "-i"])
        .arg(path)
        .args(["-vn", "-ac", "1", "-ar", &RATE.to_string(), "-f", "f32le", "-"])
        .output()
        .with_context(|| format!("ffmpeg could not be run; install it with {}", crate::os::GET_FFMPEG))?;
    ensure!(out.status.success(), "ffmpeg could not read {}: {}", m.name, String::from_utf8_lossy(&out.stderr).trim());
    let sound: Vec<f32> = out.stdout.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    let b = track(&sound).with_context(|| format!("no beat was found in {}", m.name))?;
    let at = |i: usize| ((from + i as f64 * STEP) * 1000.0).round() / 1000.0;
    Ok(json!({
        "file": m.name, "from": from, "to": end, "bpm": (b.bpm * 10.0).round() / 10.0, "steady": b.steady,
        "beats": b.beats.iter().map(|i| at(*i)).collect::<Vec<_>>(),
        "bars": b.beats.iter().skip(b.first_bar).step_by(4).map(|i| at(*i)).collect::<Vec<_>>(),
        "hits": b.hits.iter().map(|(i, s)| json!([at(*i), (s * 100.0).round() / 100.0])).collect::<Vec<_>>(),
        "note": "bars are a guess at beat 1 of 4. hits are the strongest sounds, [time, 0 to 1], and can fall between beats.",
    }))
}

struct Beats {
    bpm: f64,
    /// Whether the beats are evenly spaced enough to trust.
    steady: bool,
    /// All in steps of `STEP`.
    beats: Vec<usize>,
    first_bar: usize,
    hits: Vec<(usize, f32)>,
}

/// How sharply the sound gets louder at each step: in every band together, and in the kick's band.
fn onsets(sound: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let steps = sound.len() / HOP;
    let (mut all, mut kick) = (vec![0.0; steps], vec![0.0; steps]);
    let mut lower = vec![0.0; sound.len()];
    for (n, edge) in BANDS.iter().enumerate() {
        // Two gentle low-pass filters in a row; what the previous band already covered is taken away.
        let k = 1.0 - (-std::f32::consts::TAU * edge / RATE as f32).exp();
        let (mut a, mut b) = (0.0, 0.0);
        let low: Vec<f32> = sound
            .iter()
            .map(|x| {
                a += k * (x - a);
                b += k * (a - b);
                b
            })
            .collect();
        let loud: Vec<f32> = (0..steps).map(|i| {
            // 20 ms at a time, so one swing of a bass note doesn't look like a hit.
            let r = (i * HOP).saturating_sub(HOP * 2)..(i * HOP + HOP * 2).min(sound.len());
            let len = r.len() as f32;
            (r.map(|j| (low[j] - lower[j]).powi(2)).sum::<f32>() / len).sqrt()
        }).collect();
        let peak = loud.iter().copied().fold(1e-9, f32::max);
        for i in 3..steps {
            let up = ((1.0 + 100.0 * loud[i] / peak).ln() - (1.0 + 100.0 * loud[i - 3] / peak).ln()).max(0.0);
            all[i] += up;
            if n == 0 {
                kick[i] = up;
            }
        }
        lower = low;
    }
    (all, kick)
}

fn track(sound: &[f32]) -> Option<Beats> {
    let (all, kick) = onsets(sound);
    let n = all.len();
    let mean = all.iter().sum::<f32>() / n as f32;
    let spread = (all.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n as f32).sqrt();
    if spread < 1e-4 {
        return None;
    }
    let sharp: Vec<f32> = all.iter().map(|v| (v - mean) / spread).collect();
    // The tempo is the gap at which the music best repeats itself 1, 2, 3, 4 and 8 beats later, leaning towards 120 beats a minute when
    // several fit. The 3 and the 8 are what tell a real beat from a dotted rhythm, which also repeats but drifts off the bars.
    let gap = |bpm: f64| 60.0 / bpm / STEP;
    let alike: Vec<f64> = (0..(gap(60.0) as usize * 8 + 5).min(n / 2)).map(|lag| (0..n - lag).map(|i| f64::from(sharp[i] * sharp[i + lag])).sum::<f64>() / (n - lag) as f64).collect();
    let peak = |lag: usize, slack: usize| (lag - slack..=lag + slack).filter_map(|l| Some((l, *alike.get(l)?))).max_by(|a, b| a.1.total_cmp(&b.1));
    let (lag, _) = (gap(200.0) as usize..=gap(60.0) as usize)
        .map(|lag| {
            let octaves = (gap(120.0) / lag as f64).log2();
            let fits: Vec<f64> = [1, 2, 3, 4, 8].iter().filter_map(|k| peak(lag * k, k / 2)).map(|p| p.1).collect();
            (lag, fits.iter().sum::<f64>() / fits.len().max(1) as f64 * (-0.5 * (octaves / 0.7).powi(2)).exp())
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    // Eight beats measure the gap more finely than one.
    let gap = [8, 4, 2, 1].iter().find_map(|k| Some(peak(lag * k, k / 2)?.0 as f64 / f64::from(*k as u32)))?;
    let period = gap.round() as usize;
    // Best chain of beats ending at each step: strong onsets, evenly spaced.
    let mut score = sharp.clone();
    let mut back = vec![usize::MAX; n];
    for i in period / 2..n {
        let best = (i.saturating_sub(period * 2)..=i - period / 2).map(|j| (j, score[j] - 400.0 * ((i - j) as f32 / gap as f32).ln().powi(2))).max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((j, s)) = best.filter(|b| b.1 > 0.0) {
            score[i] += s;
            back[i] = j;
        }
    }
    let mut at = (n.saturating_sub(period)..n).max_by(|a, b| score[*a].total_cmp(&score[*b]))?;
    let mut beats = vec![at];
    while back[at] != usize::MAX {
        at = back[at];
        beats.push(at);
    }
    beats.reverse();
    if beats.len() < 4 {
        return None;
    }
    let mut gaps: Vec<usize> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_unstable();
    let even = gaps.iter().filter(|g| g.abs_diff(period) * 20 <= period).count();
    let near = |v: &[f32], i: usize| v[i.saturating_sub(4)..(i + 5).min(n)].iter().copied().fold(0.0, f32::max);
    let first_bar = (0..4).max_by(|a, b| {
        let weight = |s: usize| beats.iter().skip(s).step_by(4).map(|i| near(&kick, *i) + near(&all, *i)).sum::<f32>() / beats.iter().skip(s).step_by(4).count().max(1) as f32;
        weight(*a).total_cmp(&weight(*b))
    })?;
    // Peaks that stand out from everything within 100 ms.
    let top = all.iter().copied().fold(0.0, f32::max);
    let hits = (0..n).filter(|i| all[*i] > top * 0.4 && all[*i] >= near(&all, *i) && all[i.saturating_sub(20)..(i + 21).min(n)].iter().all(|v| *v <= all[*i])).map(|i| (i, all[i] / top)).collect();
    Some(Beats {
        bpm: 60.0 * (beats.len() - 1) as f64 / ((beats[beats.len() - 1] - beats[0]) as f64 * STEP),
        steady: even * 10 >= gaps.len() * 8,
        beats,
        first_bar,
        hits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kicks on every beat with a louder one each bar, and quiet ticks in between.
    fn song(bpm: f64, first: f64) -> Vec<f32> {
        let mut s = vec![0.0f32; RATE * 20];
        let mut hit = |t: f64, hz: f32, gain: f32| {
            let from = (t * RATE as f64) as usize;
            for i in 0..RATE / 10 {
                if let Some(v) = s.get_mut(from + i) {
                    let x = i as f32 / RATE as f32;
                    *v += gain * (-x * 40.0).exp() * (std::f32::consts::TAU * hz * x).sin();
                }
            }
        };
        for n in 0..(20.0 * bpm / 60.0) as usize {
            let t = first + n as f64 * 60.0 / bpm;
            hit(t, 80.0, if n % 4 == 0 { 0.9 } else { 0.5 });
            hit(t + 30.0 / bpm, 5000.0, 0.1);
        }
        s
    }

    #[test]
    fn beats_land_on_the_kicks() {
        for (bpm, first) in [(130.0, 0.2), (92.0, 0.5), (150.0, 0.0)] {
            let b = track(&song(bpm, first)).unwrap();
            let late = b.beats[1..].iter().map(|i| { let x = (*i as f64 * STEP - first) * bpm / 60.0; (x - x.round()) * 60.0 / bpm }).sum::<f64>() / (b.beats.len() - 1) as f64;
            eprintln!("{bpm}: {} late by {late:.4}", b.bpm);
            assert!((b.bpm - bpm).abs() < 0.7 && b.steady, "{bpm}: got {}", b.bpm);
            for i in &b.beats[1..b.beats.len() - 1] {
                let beat = (*i as f64 * STEP - first) * bpm / 60.0;
                assert!((beat - beat.round()).abs() * 60.0 / bpm < 0.025, "{bpm}: beat at {}", *i as f64 * STEP);
            }
            let bar = (b.beats[b.first_bar + 4] as f64 * STEP - first) * bpm / 60.0;
            assert_eq!(bar.round() as i64 % 4, 0, "{bpm}: bar at beat {bar}");
        }
    }

    #[test]
    fn silence_has_no_beat() {
        assert!(track(&vec![0.0; RATE * 10]).is_none());
    }
}
