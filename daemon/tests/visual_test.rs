#![allow(dead_code)]

#[path = "../src/onset.rs"]
mod onset;
#[path = "../src/visual.rs"]
mod visual;
#[path = "../src/viz.rs"]
mod viz;

use std::time::{Duration, Instant};

use visual::{AudioAnalyzer, AudioVisual, VisualLevels};

fn sine(freq: f32, samples: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples * 4);
    for i in 0..samples {
        let v = (2.0 * std::f32::consts::PI * freq * i as f32 / 48_000.0).sin() * 0.5;
        let s = (v * 32767.0) as i16;
        out.extend_from_slice(&s.to_le_bytes());
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

fn levels_for(pcm: &[u8]) -> VisualLevels {
    AudioAnalyzer::default().analyze(pcm)
}

#[test]
fn silence_is_zero() {
    let levels = levels_for(&vec![0u8; 4800 * 4]);
    assert_eq!(levels, VisualLevels::default());
}

#[test]
fn bass_sine_dominates_the_bass_band() {
    let levels = levels_for(&sine(100.0, 4800));
    assert!(
        levels.bass > levels.mid,
        "bass={} mid={}",
        levels.bass,
        levels.mid
    );
    assert!(
        levels.bass > levels.treble,
        "bass={} treble={}",
        levels.bass,
        levels.treble
    );
    assert!(levels.level > 0.5, "level={}", levels.level);
}

#[test]
fn treble_sine_dominates_the_treble_band() {
    let levels = levels_for(&sine(5000.0, 4800));
    assert!(
        levels.treble > levels.bass,
        "treble={} bass={}",
        levels.treble,
        levels.bass
    );
    assert!(levels.level > 0.5, "level={}", levels.level);
}

#[test]
fn levels_are_bounded_for_any_pcm() {
    let frequencies = [0.0, 40.0, 100.0, 440.0, 1000.0, 5000.0, 12000.0];
    for freq in frequencies {
        let levels = levels_for(&sine(freq, 2048));
        for (name, value) in [
            ("level", levels.level),
            ("bass", levels.bass),
            ("mid", levels.mid),
            ("treble", levels.treble),
        ] {
            assert!((0.0..=1.0).contains(&value), "{name}={value} for {freq} Hz");
            assert!(value.is_finite(), "non-finite {name} for {freq} Hz");
        }
    }
    let odd = levels_for(&[1, 2, 3]);
    assert_eq!(odd, VisualLevels::default());
    let partial = levels_for(&[1, 2, 3, 4, 5]);
    assert!(partial.level <= 1.0 && partial.level.is_finite());
}

#[test]
fn stale_visual_decays_to_zero() {
    let mut visual = AudioVisual::default();
    let now = Instant::now();
    let loud = VisualLevels {
        level: 1.0,
        bass: 1.0,
        mid: 1.0,
        treble: 1.0,
    };
    visual.update_at(loud, now);
    assert_eq!(visual.snapshot_at(now), loud);
    assert_eq!(
        visual.snapshot_at(now + Duration::from_millis(301)),
        VisualLevels::default()
    );
}

/// Three quiet tones, one per band, as stereo with a different phase per channel.
fn chord(samples: usize) -> Vec<u8> {
    let tone = |freq: f32, amp: f32, i: usize| {
        (2.0 * std::f32::consts::PI * freq * i as f32 / 48_000.0).sin() * amp
    };
    let mut out = Vec::with_capacity(samples * 4);
    for i in 0..samples {
        let left = tone(100.0, 0.01, i) + tone(1_000.0, 0.02, i) + tone(8_000.0, 0.04, i);
        let right = tone(100.0, 0.03, i) + tone(1_000.0, 0.02, i) + tone(8_000.0, 0.0, i);
        out.extend_from_slice(&((left * 32_768.0) as i16).to_le_bytes());
        out.extend_from_slice(&((right * 32_768.0) as i16).to_le_bytes());
    }
    out
}

fn close(actual: VisualLevels, level: f32, bass: f32, mid: f32, treble: f32) {
    for (name, got, want) in [
        ("level", actual.level, level),
        ("bass", actual.bass, bass),
        ("mid", actual.mid, mid),
        ("treble", actual.treble, treble),
    ] {
        assert!(
            (got - want).abs() < 0.0015,
            "{name}: got {got}, want {want}"
        );
    }
}

#[test]
fn a_steady_quiet_signal_reads_as_its_decibel_level_in_every_band() {
    // 0.01 of full scale on both channels, held: -40 dB, a third of the way up from -60 dB. The low
    // filters start at rest, so the first chunk has no bass and a little of the other bands.
    close(
        levels_for(&[0x48, 0x01, 0x48, 0x01, 0x48, 0x01, 0x48, 0x01]),
        0.333,
        0.0,
        0.159,
        0.279,
    );
}

#[test]
fn a_chord_reads_as_the_same_levels_on_every_run_and_the_filters_carry_over() {
    let mut analyzer = AudioAnalyzer::default();
    close(analyzer.analyze(&chord(480)), 0.463, 0.363, 0.375, 0.373);
    close(analyzer.analyze(&chord(480)), 0.463, 0.362, 0.383, 0.374);
}

#[test]
fn levels_fall_by_a_fifth_a_chunk_and_never_jump_down() {
    let mut analyzer = AudioAnalyzer::default();
    analyzer.analyze(&chord(480));
    analyzer.analyze(&chord(480));
    // Silence: the total follows 0.82 of the last level (0.463) and 0.18 of nothing; the bands
    // still hear the filters ring out.
    close(
        analyzer.analyze(&vec![0u8; 480 * 4]),
        0.380,
        0.325,
        0.338,
        0.306,
    );
    close(
        analyzer.analyze(&vec![0u8; 480 * 4]),
        0.311,
        0.266,
        0.277,
        0.251,
    );
}
