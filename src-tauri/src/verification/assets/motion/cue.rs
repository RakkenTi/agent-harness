//! Match a short, distinctive effect in decoded 16 kHz mono PCM. The reported
//! position is the first audible sample of the effect, excluding file padding.
use anyhow::{Result, ensure};

const WINDOW: usize = 320; // 20 ms
const PROBES: usize = 16;

// Centering each window removes DC. Squared sums fit i64 even for the longest
// reference. Products of sums in floating point avoid integer overflow.
#[derive(Default)]
struct Moments {
    x: i64,
    y: i64,
    xx: i64,
    yy: i64,
    xy: i64,
}

impl Moments {
    fn push(&mut self, x: i16, y: i16) {
        let (x, y) = (i64::from(x), i64::from(y));
        self.x += x;
        self.y += y;
        self.xx += x * x;
        self.yy += y * y;
        self.xy += x * y;
    }

    fn centered(self, count: usize) -> Energy {
        let (x, y, n) = (self.x as f64, self.y as f64, count as f64);
        Energy {
            reference: self.xx as f64 - x * x / n,
            audio: self.yy as f64 - y * y / n,
            cross: self.xy as f64 - x * y / n,
        }
    }
}

#[derive(Default)]
struct Energy {
    reference: f64,
    audio: f64,
    cross: f64,
}

impl Energy {
    fn matches(&self, minimum: f64) -> bool {
        self.cross > 0.0
            && self.reference > 0.0
            && self.audio > 0.0
            && self.cross * self.cross >= minimum * minimum * self.reference * self.audio
    }
}

fn compare(reference: &[i16], audio: &[i16]) -> Energy {
    let mut sums = Moments::default();
    for (&x, &y) in reference.iter().zip(audio) {
        sums.push(x, y);
    }
    sums.centered(reference.len())
}

// Probe one extreme in each strip. This only proposes alignments. Never
// accept a match from sparse samples, or skip possible sub-frame offsets.
fn probes(data: &[i16]) -> [usize; PROBES] {
    std::array::from_fn(|i| {
        (i * data.len() / PROBES..(i + 1) * data.len() / PROBES)
            .max_by_key(|&j| {
                if i % 2 == 0 {
                    i32::from(data[j])
                } else {
                    -i32::from(data[j])
                }
            })
            .unwrap()
    })
}

fn probe_score(positions: &[usize; PROBES], reference: &[i16], audio: &[i16]) -> Energy {
    let mut sums = Moments::default();
    for &i in positions {
        sums.push(reference[i], audio[i]);
    }
    sums.centered(PROBES)
}

fn unique_waveform(effect: &[i16]) -> Result<()> {
    // A periodic reference can align many times even if the track has been
    // cropped to exactly one reference length. Look for repeated halves or
    // shorter cycles independently of the video boundaries.
    let half = effect.len() / 2;
    let positions = probes(&effect[..half]);
    let mut remaining = 2_000_000usize;
    for lag in 16..=half {
        if probe_score(&positions, effect, &effect[lag..]).matches(0.94) {
            let overlap = effect.len() - lag;
            ensure!(remaining >= overlap, "Too many possible cue periods.");
            remaining -= overlap;
            ensure!(
                !compare(&effect[..overlap], &effect[lag..]).matches(0.99),
                "The effect repeats periodically. Use a distinctive non-looping cue."
            );
        }
    }
    Ok(())
}

fn windows(len: usize) -> impl Iterator<Item = usize> {
    // Overlap the last window when needed so a partial tail is checked too.
    (0..len - WINDOW).step_by(WINDOW).chain([len - WINDOW])
}

fn verified(effect: &[i16], audio: &[i16], strongest: f64) -> bool {
    let mut total = Energy::default();
    let mut gains = (f64::INFINITY, 0.0_f64);
    for start in windows(effect.len()) {
        let range = start..start + WINDOW;
        let e = compare(&effect[range.clone()], &audio[range]);
        // Require every audible region, including quieter attacks and tails.
        // Keep silent gaps in the aggregate so unrelated audio counts too.
        if e.reference >= (strongest / 2500.0).max(24.0 * 24.0 * WINDOW as f64) {
            if !e.matches(0.65) {
                return false;
            }
            let gain_squared = e.audio / e.reference;
            gains.0 = gains.0.min(gain_squared);
            gains.1 = gains.1.max(gain_squared);
        }
        total.reference += e.reference;
        total.audio += e.audio;
        total.cross += e.cross;
    }
    if gains.1 > 9.0 * gains.0 || !total.matches(0.72) {
        return false;
    }
    if total.matches(0.84) {
        return true;
    }
    // Lossy codecs spread a brief attack over adjacent samples. In the
    // intermediate band also require the energy contours to agree at 5 ms
    // resolution. An envelope match alone cannot identify the source.
    let mut envelope = Energy::default();
    for (a, b) in effect.chunks(WINDOW / 4).zip(audio.chunks(WINDOW / 4)) {
        let e = compare(a, b);
        envelope.reference += e.reference;
        envelope.audio += e.audio;
        envelope.cross += (e.reference.max(0.0) * e.audio.max(0.0)).sqrt();
    }
    envelope.matches(0.96)
}

pub(super) fn match_cue(track: &[i16], reference: &[i16]) -> Result<usize> {
    ensure!(
        (WINDOW..=1_441_600).contains(&track.len())
            && (WINDOW..=160_000).contains(&reference.len()),
        "Supply 16 kHz mono audio up to 90.1 seconds and an effect of 20 ms to 10 seconds."
    );
    let baseline = if reference[..32]
        .iter()
        .all(|&v| v.abs_diff(reference[0]) <= 16)
    {
        i32::from(reference[0])
    } else {
        0
    };
    let level = |v: &i16| (i32::from(*v) - baseline).abs();
    let peak = reference.iter().map(level).max().unwrap();
    let audible = |v: &i16| level(v) >= (peak / 50).max(64);
    let start = reference
        .iter()
        .position(audible)
        .unwrap_or(reference.len());
    let end = reference.iter().rposition(audible).map_or(0, |i| i + 1);
    ensure!(
        end >= start + WINDOW && end - start <= track.len(),
        "The cue is silent, too short or longer than the video audio."
    );
    let effect = &reference[start..end];
    ensure!(
        effect
            .windows(2)
            .filter(|w| w[0].abs_diff(w[1]) >= 8)
            .take(24)
            .count()
            == 24,
        "The cue has insufficient waveform variation."
    );
    let mut anchor = 0;
    let mut strongest = 0.0;
    for offset in windows(effect.len()) {
        let samples = &effect[offset..offset + WINDOW];
        let power = compare(samples, samples).reference;
        if power > strongest {
            strongest = power;
            anchor = offset;
        }
    }
    ensure!(
        strongest >= 64.0 * 64.0 * WINDOW as f64,
        "The cue is silent or constant."
    );
    unique_waveform(effect)?;

    let key = &effect[anchor..anchor + WINDOW];
    let positions = probes(key);
    let mut candidates = Vec::new();
    let mut comparisons = 0;
    for start in 0..=track.len() - effect.len() {
        let clip = &track[start + anchor..start + anchor + WINDOW];
        if !probe_score(&positions, key, clip).matches(0.60) {
            continue;
        }
        comparisons += 1;
        ensure!(
            comparisons <= 32_768,
            "Too many similar sounds to isolate the cue."
        );
        let e = compare(key, clip);
        if e.matches(0.72) && e.audio >= 24.0 * 24.0 * WINDOW as f64 {
            candidates.push((start, e.cross / (e.reference * e.audio).sqrt()));
        }
    }
    // Try the best alignments first. Adjacent samples can be nearly identical
    // after encoding, but a separate occurrence cannot prove a unique onset.
    candidates.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut found: Option<usize> = None;
    let mut remaining = 12_000_000usize;
    for (start, _) in candidates {
        if found.is_some_and(|offset| offset.abs_diff(start) <= 16) {
            continue;
        }
        ensure!(
            remaining >= effect.len(),
            "Cue alignment is too ambiguous to verify."
        );
        remaining -= effect.len();
        if verified(effect, &track[start..start + effect.len()], strongest) {
            ensure!(found.is_none(), "The effect has multiple plausible onsets.");
            found = Some(start);
        }
    }
    found.ok_or_else(|| {
        anyhow::anyhow!("No complete, distinctive match for the effect in the video audio.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn burst(mut seed: u32) -> Vec<i16> {
        // Synthetic percussive noise with a quieter tail and definite edges.
        (0..8 * WINDOW)
            .map(|i| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                if i == 0 || i == 8 * WINDOW - 1 {
                    4000
                } else {
                    (seed as i16) / (3 + i / WINDOW) as i16
                }
            })
            .collect()
    }

    #[test]
    fn finds_off_grid_onset_with_padding_gain_dc_and_noise() {
        let effect = burst(91);
        let mut reference = vec![300; 777];
        reference.extend(effect.iter().map(|x| x + 300));
        reference.extend([300; 855]);
        let mut track = vec![-600; 9843];
        track.extend(
            effect
                .iter()
                .zip(burst(74))
                .map(|(x, noise)| x / 4 - 600 + noise / 40),
        );
        track.extend([-600; 529]);
        assert_eq!(match_cue(&track, &reference).unwrap(), 9843);
        assert_eq!(match_cue(&effect, &effect).unwrap(), 0);
    }

    #[test]
    fn rejects_missing_unrelated_and_truncated_regions() {
        let effect = burst(91);
        assert!(match_cue(&burst(15), &effect).is_err());
        assert!(match_cue(&[0; 3200], &effect).is_err());
        assert!(match_cue(&[1400; 3200], &effect).is_err());
        assert!(match_cue(&effect[..effect.len() - 1], &effect).is_err());
        for part in [1, 4, 7] {
            let mut edited = effect.clone();
            edited[part * WINDOW..(part + 1) * WINDOW].fill(0);
            assert!(match_cue(&edited, &effect).is_err());
            edited[part * WINDOW..(part + 1) * WINDOW].copy_from_slice(&burst(5)[..WINDOW]);
            assert!(match_cue(&edited, &effect).is_err());
        }
    }

    #[test]
    fn rejects_identical_occurrences_and_periodic_references() {
        let effect = burst(91);
        let track = [&effect[..], &[0; 160], &effect[..]].concat();
        assert!(match_cue(&track, &effect).is_err());
        for repeated in [
            effect.repeat(2),
            [5000, 2000, -5000, -2000].repeat(800),
            (0..3200)
                .map(|i| (5000.0 * (i as f64 * 0.171).sin()) as i16)
                .collect(),
        ] {
            assert!(match_cue(&repeated, &repeated).is_err());
        }
    }

    #[test]
    fn rejects_empty_constant_and_over_budget_audio() {
        let effect = burst(91);
        for reference in [
            vec![],
            vec![0; 900],
            vec![i16::MIN; 900],
            vec![50; 900],
            effect[..WINDOW - 1].to_vec(),
            vec![0; 160_001],
        ] {
            assert!(match_cue(&effect, &reference).is_err());
        }
        let mut long_track = vec![0; 1_441_601];
        long_track[..effect.len()].copy_from_slice(&effect);
        assert!(match_cue(&long_track, &effect).is_err());
    }
}
