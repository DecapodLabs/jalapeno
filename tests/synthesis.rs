use jalapeno::{
    audio::{Envelope, StreamConfig, Tone, ToneStream},
    visual::{Icon, Shape},
};
use std::{f64::consts::TAU, io};
fn pcm(tone: &Tone) -> Vec<i16> {
    let mut wav = Vec::new();
    tone.write_wav(&mut wav).unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[8..16], b"WAVEfmt ");
    assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 1);
    assert_eq!(
        u32::from_le_bytes(wav[24..28].try_into().unwrap()),
        tone.sample_rate
    );
    assert_eq!(
        u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize,
        wav.len() - 44
    );
    wav[44..]
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes(b.try_into().unwrap()))
        .collect()
}
#[test]
fn tone_has_expected_pitch_headroom_and_fades() {
    let tone = Tone {
        seconds: 1.,
        ..Tone::default()
    };
    let samples = pcm(&tone);
    assert_eq!(samples.len(), 48000);
    assert_eq!(samples[0], 0);
    assert_eq!(*samples.last().unwrap(), 0);
    assert!(
        samples
            .iter()
            .all(|&v| (v as f64).abs() <= 32767. * 0.6 + 0.5)
    );
    let crossings = samples[4800..43200]
        .windows(2)
        .filter(|w| w[0] <= 0 && w[1] > 0)
        .count();
    assert!((crossings as i32 - 352).abs() <= 1);
    assert!(
        samples
            .windows(2)
            .all(|w| (w[0] as i32 - w[1] as i32).abs() < 1200)
    );
}
#[test]
fn additive_partials_are_real_and_nyquist_terms_are_omitted() {
    let fundamental = Tone {
        gain: 0.8,
        seconds: 0.1,
        ..Tone::default()
    };
    let harmonic = Tone {
        harmonics: vec![0., 1.],
        ..fundamental.clone()
    };
    let a = pcm(&fundamental);
    let b = pcm(&harmonic);
    assert_ne!(a, b);
    let projection = |samples: &[i16], hz: f64| {
        samples
            .iter()
            .enumerate()
            .map(|(i, &v)| v as f64 * (TAU * hz * i as f64 / 48000.).sin())
            .sum::<f64>()
            .abs()
    };
    assert!(projection(&b, 880.) > projection(&b, 440.) * 100.);
    let high = Tone {
        hz: 13000.,
        harmonics: vec![0., 1.],
        ..fundamental
    };
    assert!(pcm(&high).iter().all(|&v| v == 0));
}
#[test]
fn silence_determinism_and_parameter_limits() {
    assert!(
        pcm(&Tone {
            gain: 0.,
            ..Tone::default()
        })
        .iter()
        .all(|&v| v == 0)
    );
    assert_eq!(pcm(&Tone::default()), pcm(&Tone::default()));
    for hz in [f64::NAN, f64::INFINITY, 0., -1., 24000.] {
        let mut output = Vec::new();
        assert!(
            Tone {
                hz,
                ..Tone::default()
            }
            .write_wav(&mut output)
            .is_err()
        );
        assert!(output.is_empty());
    }
    for seconds in [f64::NAN, 0., 601.] {
        assert!(
            Tone {
                seconds,
                ..Tone::default()
            }
            .validate()
            .is_err()
        );
    }
    assert!(
        Tone {
            harmonics: vec![f64::NAN],
            ..Tone::default()
        }
        .validate()
        .is_err()
    );
    assert!(
        Tone {
            harmonics: vec![1.; 33],
            ..Tone::default()
        }
        .validate()
        .is_err()
    );
}
#[test]
fn expensive_tones_and_bad_rates_or_gains_are_rejected() {
    assert!(
        Tone {
            sample_rate: 192000,
            seconds: 600.,
            harmonics: vec![1.; 32],
            ..Tone::default()
        }
        .validate()
        .is_err()
    );
    assert!(
        Tone {
            sample_rate: 7999,
            ..Tone::default()
        }
        .validate()
        .is_err()
    );
    assert!(
        Tone {
            gain: f64::NAN,
            ..Tone::default()
        }
        .validate()
        .is_err()
    );
    assert!(
        Tone {
            gain: 1.01,
            ..Tone::default()
        }
        .validate()
        .is_err()
    );
}

#[test]
fn wav_is_streamed_in_bounded_writes_and_io_failures_propagate() {
    struct Counter {
        bytes: usize,
        largest: usize,
    }
    impl io::Write for Counter {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.bytes += b.len();
            self.largest = self.largest.max(b.len());
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut out = Counter {
        bytes: 0,
        largest: 0,
    };
    let tone = Tone {
        seconds: 3.,
        ..Tone::default()
    };
    tone.write_wav(&mut out).unwrap();
    assert_eq!(out.bytes, 44 + 144000 * 2);
    assert!(out.largest <= 2048);
    assert!(tone.write_wav([0u8; 12].as_mut_slice()).is_err());
}
#[test]
fn icons_are_bounded_closed_harmonic_contours_and_rotate() {
    let mut outputs = std::collections::BTreeSet::new();
    for shape in [Shape::Circle, Shape::Seed, Shape::Spark] {
        let icon = Icon {
            shape,
            ..Icon::default()
        };
        let points = icon.points(128).unwrap();
        for p in &points {
            assert!(p.x >= 2. && p.y >= 2. && p.x <= 126. && p.y <= 126.);
        }
        let first = points[0];
        let last = points[127];
        assert!((first.x - last.x).hypot(first.y - last.y) < 5.);
        assert_ne!(points, Icon { phase: 1., ..icon }.points(128).unwrap());
        let svg = icon.svg().unwrap();
        assert!(svg.contains("Z\""));
        outputs.insert(svg);
    }
    assert_eq!(outputs.len(), 3);
    assert!(
        Icon {
            size: 0,
            ..Icon::default()
        }
        .svg()
        .is_err()
    );
    assert!(
        Icon {
            phase: f64::NAN,
            ..Icon::default()
        }
        .svg()
        .is_err()
    );
    assert!(Icon::default().points(100000).is_err());
}

#[test]
fn stream_block_splitting_is_invariant_across_standard_and_irregular_blocks() {
    let config = StreamConfig {
        hz: 329.6275569128699,
        sample_rate: 48000,
        gain: 0.75,
        harmonics: vec![1., -0.45, 0.25, -0.1, 0.05],
        envelope: Envelope::NONE,
    };
    let total = 4096;
    let mut single = vec![0.0f32; total];
    let mut one_shot = ToneStream::new(&config).unwrap();
    one_shot.fill(&mut single);
    assert_eq!(one_shot.frame(), total as u64);

    for chunk_plan in [
        vec![128; total / 128],
        vec![256; total / 256],
        vec![
            0, 1, 7, 13, 128, 0, 256, 333, 19, 511, 2, 64, 999, 17, 1024, 722, 0,
        ],
    ] {
        assert_eq!(chunk_plan.iter().sum::<usize>(), total);
        let mut chunked = vec![0.0f32; total];
        let mut stream = config.prepare().unwrap();
        let mut offset = 0;
        for size in chunk_plan {
            stream.fill(&mut chunked[offset..offset + size]);
            offset += size;
        }
        assert_eq!(stream.frame(), total as u64);
        assert_eq!(chunked, single);
    }

    // Also verify block-splitting invariance across an active attack + release envelope.
    let env_config = StreamConfig {
        envelope: Envelope::new(0.01, 0.015),
        ..config
    };
    let release_at = 1000;
    let after_release = 1200;
    let mut ref_stream = ToneStream::new(&env_config).unwrap();
    let mut ref_out = vec![0.0f32; release_at + after_release];
    ref_stream.fill(&mut ref_out[..release_at]);
    ref_stream.release();
    ref_stream.fill(&mut ref_out[release_at..]);
    assert!(ref_stream.is_finished());

    let mut split_stream = ToneStream::new(&env_config).unwrap();
    let mut split_out = vec![0.0f32; release_at + after_release];
    let pre_sizes = [0, 37, 128, 256, 19, 300, 260];
    assert_eq!(pre_sizes.iter().sum::<usize>(), release_at);
    let mut pos = 0;
    for size in pre_sizes {
        split_stream.fill(&mut split_out[pos..pos + size]);
        pos += size;
    }
    split_stream.release();
    let post_sizes = [0, 1, 128, 255, 256, 311, 249, 0];
    assert_eq!(post_sizes.iter().sum::<usize>(), after_release);
    for size in post_sizes {
        split_stream.fill(&mut split_out[pos..pos + size]);
        pos += size;
    }
    assert_eq!(split_out, ref_out);
    assert!(split_stream.is_finished());
}

#[test]
fn stream_empty_slice_preserves_phase_and_state() {
    let config = StreamConfig {
        hz: 440.,
        sample_rate: 48000,
        gain: 0.6,
        harmonics: vec![1., 0.3],
        envelope: Envelope::new(0.005, 0.005),
    };
    let mut stream = ToneStream::new(&config).unwrap();
    let mut reference = ToneStream::new(&config).unwrap();

    // Empty slice at start must not advance frame or phase.
    stream.fill(&mut []);
    assert_eq!(stream.frame(), 0);
    assert!(!stream.is_releasing());

    let mut a = [0.0f32; 128];
    let mut b = [0.0f32; 128];
    stream.fill(&mut a);
    reference.fill(&mut b);
    assert_eq!(a, b);
    assert_eq!(stream.frame(), 128);

    // Empty slice mid-attack must not advance state.
    stream.fill(&mut []);
    assert_eq!(stream.frame(), 128);
    stream.fill(&mut a);
    reference.fill(&mut b);
    assert_eq!(a, b);

    // Empty slice mid-release must not advance release progress.
    stream.release();
    reference.release();
    stream.fill(&mut []);
    assert_eq!(stream.frame(), 256);
    assert!(!stream.is_finished());
    stream.fill(&mut a);
    reference.fill(&mut b);
    assert_eq!(a, b);
}

#[test]
fn stream_reset_seek_and_continuous_phase_without_block_edge_fades() {
    let tone = Tone {
        hz: 440.,
        sample_rate: 48000,
        gain: 0.6,
        harmonics: vec![1., 0.25],
        ..Tone::default()
    };
    let mut stream = tone.stream().unwrap();
    let mut first = [0.0f32; 256];
    let mut second = [0.0f32; 256];
    stream.fill(&mut first);
    stream.fill(&mut second);

    // Continuation across block boundary must not dip to zero or restart phase.
    let seam_step = (second[0] - first[255]).abs();
    let interior_max_step = first
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);
    assert!(
        seam_step <= interior_max_step * 1.05,
        "unexpected block-edge discontinuity: seam={seam_step}, interior_max={interior_max_step}"
    );
    assert_ne!(second, first);

    // Reset reproduces the exact initial block.
    stream.reset();
    assert_eq!(stream.frame(), 0);
    let mut after_reset = [0.0f32; 256];
    stream.fill(&mut after_reset);
    assert_eq!(after_reset, first);

    // seek(0) matches reset().
    stream.seek(0);
    let mut after_seek_zero = [0.0f32; 256];
    stream.fill(&mut after_seek_zero);
    assert_eq!(after_seek_zero, first);

    // seek(frame) matches continuous rendering within tight f32 tolerance.
    for target in [1000u64, 48_000u64, 480_000u64] {
        let mut continuous = tone.stream().unwrap();
        let mut discard = [0.0f32; 1024];
        let mut remaining = target as usize;
        while remaining > 0 {
            let step = remaining.min(discard.len());
            continuous.fill(&mut discard[..step]);
            remaining -= step;
        }
        let mut expected = [0.0f32; 256];
        continuous.fill(&mut expected);

        let mut sought = tone.stream().unwrap();
        sought.seek(target);
        assert_eq!(sought.frame(), target);
        let mut actual = [0.0f32; 256];
        sought.fill(&mut actual);

        let max_diff = expected
            .iter()
            .zip(actual.iter())
            .map(|(e, a)| (e - a).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_diff < 1e-6,
            "seek({target}) diverged from continuous stream by {max_diff}"
        );
    }

    // Very large seek (~5.7 hours at 48 kHz) remains finite, bounded, and oscillating.
    let mut long_stream = tone.stream().unwrap();
    long_stream.seek(1_000_000_000);
    let mut late = [0.0f32; 1024];
    long_stream.fill(&mut late);
    assert!(late.iter().all(|v| v.is_finite() && v.abs() <= 0.6 + 1e-6));
    let peak = late.iter().map(|v| v.abs()).fold(0.0f32, f32::max);
    assert!(peak > 0.3, "expected sustained signal after large seek");
}

#[test]
fn stream_attack_release_envelope_and_retrigger() {
    let tone = Tone {
        hz: 440.,
        sample_rate: 48000,
        gain: 0.8,
        harmonics: vec![1.],
        ..Tone::default()
    };
    // 5 ms attack (240 frames), 10 ms release (480 frames).
    let mut stream = tone
        .stream_with_envelope(Envelope::new(0.005, 0.01))
        .unwrap();
    let mut attack_and_sustain = vec![0.0f32; 2000];
    stream.fill(&mut attack_and_sustain);
    assert_eq!(attack_and_sustain[0], 0.0);
    // Sustained tail remains near full gain with no decay across blocks.
    let sustain_peak = attack_and_sustain[400..]
        .iter()
        .map(|v| v.abs())
        .fold(0.0f32, f32::max);
    assert!(sustain_peak > 0.78 && sustain_peak <= 0.8 + 1e-6);

    stream.release();
    assert!(stream.is_releasing());
    assert!(!stream.is_finished());
    // Idempotent second release call does not restart or disturb release state.
    let mut release_block = vec![0.0f32; 600];
    stream.fill(&mut release_block[..200]);
    assert!(!stream.is_finished());
    stream.release();
    stream.fill(&mut release_block[200..]);
    assert!(stream.is_finished());
    // Release ends cleanly at zero by frame 480 and stays silent afterward.
    assert_eq!(release_block[479], 0.0);
    assert!(release_block[480..].iter().all(|&v| v == 0.0));
    // Smooth seam from sustain into release.
    let seam = (release_block[0] - *attack_and_sustain.last().unwrap()).abs();
    assert!(seam < 0.06, "release start seam too steep: {seam}");

    // Reset after finished clears release and reproduces the initial attack block.
    stream.reset();
    assert!(!stream.is_releasing());
    assert!(!stream.is_finished());
    let mut retriggered = vec![0.0f32; 2000];
    stream.fill(&mut retriggered);
    assert_eq!(retriggered, attack_and_sustain);

    // Mid-attack release fades smoothly from partial attack amplitude without jumping.
    let mut early = tone
        .stream_with_envelope(Envelope::new(0.02, 0.01))
        .unwrap();
    let mut partial_attack = vec![0.0f32; 240];
    early.fill(&mut partial_attack);
    let max_before_release = partial_attack
        .iter()
        .map(|v| v.abs())
        .fold(0.0f32, f32::max);
    assert!(max_before_release < 0.35);
    early.release();
    let mut early_release = vec![0.0f32; 500];
    early.fill(&mut early_release);
    assert!(early.is_finished());
    assert!(
        early_release
            .iter()
            .all(|v| v.abs() <= max_before_release + 0.05)
    );
    assert!(early_release[480..].iter().all(|&v| v == 0.0));

    // Zero release finishes immediately.
    let mut immediate = tone.stream().unwrap();
    immediate.release();
    assert!(immediate.is_finished());
    let mut silence = [1.0f32; 64];
    immediate.fill(&mut silence);
    assert!(silence.iter().all(|&v| v == 0.0));

    // set_envelope validates before mutating and preserves phase on valid update.
    let mut updater = tone.stream().unwrap();
    assert!(updater.set_envelope(Envelope::new(-0.1, 0.0)).is_err());
    assert!(updater.set_envelope(Envelope::new(0.0, 61.0)).is_err());
    let mut pre = [0.0f32; 128];
    updater.fill(&mut pre);
    updater.set_envelope(Envelope::new(0.0, 0.005)).unwrap();
    updater.release();
    let mut post = [0.0f32; 300];
    updater.fill(&mut post);
    assert!(updater.is_finished());
    assert!(post[240..].iter().all(|&v| v == 0.0));
}

#[test]
fn stream_validation_nyquist_headroom_and_wav_parity() {
    for hz in [f64::NAN, f64::INFINITY, 0., -1., 24000.] {
        assert!(
            ToneStream::new(&StreamConfig {
                hz,
                ..StreamConfig::default()
            })
            .is_err()
        );
    }
    for sample_rate in [0, 7999, 192001] {
        assert!(
            ToneStream::new(&StreamConfig {
                sample_rate,
                ..StreamConfig::default()
            })
            .is_err()
        );
    }
    for gain in [f64::NAN, f64::INFINITY, -0.01, 1.01] {
        assert!(
            ToneStream::new(&StreamConfig {
                gain,
                ..StreamConfig::default()
            })
            .is_err()
        );
    }
    for harmonics in [
        vec![],
        vec![1.; 33],
        vec![f64::NAN],
        vec![f64::INFINITY],
        vec![1.01],
        vec![-1.01],
    ] {
        assert!(
            ToneStream::new(&StreamConfig {
                harmonics,
                ..StreamConfig::default()
            })
            .is_err()
        );
    }
    for envelope in [
        Envelope::new(f64::NAN, 0.),
        Envelope::new(-0.001, 0.),
        Envelope::new(60.1, 0.),
        Envelope::new(0., f64::INFINITY),
        Envelope::new(0., -0.5),
        Envelope::new(0., 61.),
    ] {
        assert!(
            ToneStream::new(&StreamConfig {
                envelope,
                ..StreamConfig::default()
            })
            .is_err()
        );
    }

    // Near-Nyquist harmonic is omitted completely.
    let all_above_nyquist = ToneStream::new(&StreamConfig {
        hz: 13000.,
        sample_rate: 48000,
        gain: 0.8,
        harmonics: vec![0., 1.],
        envelope: Envelope::NONE,
    })
    .unwrap();
    assert_eq!(all_above_nyquist.active_partial_count(), 0);
    let mut silent_stream = all_above_nyquist;
    let mut buf = [1.0f32; 256];
    silent_stream.fill(&mut buf);
    assert!(buf.iter().all(|&v| v == 0.0));

    // Omitted near-Nyquist harmonic still contributes to normalization headroom.
    let mut headroom_stream = ToneStream::new(&StreamConfig {
        hz: 13000.,
        sample_rate: 48000,
        gain: 0.8,
        harmonics: vec![1., 1.],
        envelope: Envelope::NONE,
    })
    .unwrap();
    assert_eq!(headroom_stream.active_partial_count(), 1);
    let mut headroom_buf = vec![0.0f32; 1024];
    headroom_stream.fill(&mut headroom_buf);
    let peak = headroom_buf.iter().map(|v| v.abs()).fold(0.0f32, f32::max);
    assert!(peak > 0.35 && peak <= 0.4 + 1e-6);

    // Zero gain yields exact +0.0 silence.
    let mut zero_gain = ToneStream::new(&StreamConfig {
        gain: 0.,
        ..StreamConfig::default()
    })
    .unwrap();
    let mut zero_buf = [1.0f32; 128];
    zero_gain.fill(&mut zero_buf);
    assert!(zero_buf.iter().all(|&v| v.to_bits() == 0.0f32.to_bits()));

    // Sustained interior matches Tone::write_wav PCM16 within 1 LSB.
    let tone = Tone {
        hz: 440.,
        seconds: 0.1,
        sample_rate: 48000,
        gain: 0.7,
        harmonics: vec![1., 0.3, -0.2],
    };
    let wav_pcm = pcm(&tone);
    let mut stream = tone.stream().unwrap();
    let mut float_samples = vec![0.0f32; wav_pcm.len()];
    stream.fill(&mut float_samples);
    for i in 480..wav_pcm.len() - 480 {
        let quantized = (float_samples[i] as f64 * i16::MAX as f64).round() as i16;
        assert!(
            (quantized as i32 - wav_pcm[i] as i32).abs() <= 1,
            "mismatch at frame {i}: stream={quantized} wav={}",
            wav_pcm[i]
        );
    }
}

#[test]
fn stream_sustained_bounded_queue_godot_pattern_with_underrun_accounting() {
    // Models Godot AudioStreamGeneratorPlayback: bounded stereo ring queue fed
    // from mono ToneStream::fill blocks with stereo pan/interleave, no WAV I/O,
    // and explicit underrun counting on the consumer side.
    const CAPACITY: usize = 2048;
    const QUANTUM: usize = 256;
    struct BoundedStereoQueue {
        buf: Vec<[f32; 2]>,
        read: usize,
        write: usize,
        len: usize,
    }
    impl BoundedStereoQueue {
        fn new(capacity: usize) -> Self {
            Self {
                buf: vec![[0.0; 2]; capacity],
                read: 0,
                write: 0,
                len: 0,
            }
        }
        fn frames_available(&self) -> usize {
            self.buf.len() - self.len
        }
        fn push_mono_panned(&mut self, mono: &[f32], left_gain: f32, right_gain: f32) -> usize {
            let count = mono.len().min(self.frames_available());
            for &sample in &mono[..count] {
                self.buf[self.write] = [sample * left_gain, sample * right_gain];
                self.write = (self.write + 1) % self.buf.len();
                self.len += 1;
            }
            count
        }
        fn drain_callback(&mut self, out: &mut [[f32; 2]]) -> usize {
            let available = out.len().min(self.len);
            for slot in &mut out[..available] {
                *slot = self.buf[self.read];
                self.read = (self.read + 1) % self.buf.len();
                self.len -= 1;
            }
            for slot in &mut out[available..] {
                *slot = [0.0, 0.0];
            }
            out.len() - available
        }
    }

    let mut stream = ToneStream::new(&StreamConfig {
        hz: 440.,
        sample_rate: 48000,
        gain: 0.6,
        harmonics: vec![1., 0.25],
        envelope: Envelope::NONE,
    })
    .unwrap();
    let mut queue = BoundedStereoQueue::new(CAPACITY);
    let mut mono_scratch = [0.0f32; 512];
    let mut callback_buf = [[0.0f32; 2]; QUANTUM];
    let mut steady_underruns = 0usize;
    let mut steady_left = Vec::with_capacity(400 * QUANTUM);

    // Pre-fill bounded queue before starting playback.
    while queue.frames_available() > 0 {
        let n = queue.frames_available().min(mono_scratch.len());
        stream.fill(&mut mono_scratch[..n]);
        queue.push_mono_panned(&mono_scratch[..n], 0.8, 0.6);
    }

    // Sustain 400 callbacks (102,400 frames = ~2.13 seconds) with zero underruns.
    for _ in 0..400 {
        let missing = queue.drain_callback(&mut callback_buf);
        if missing > 0 {
            steady_underruns += 1;
        }
        for frame in callback_buf {
            steady_left.push(frame[0]);
            assert!(frame[0].abs() <= 0.48 + 1e-5);
            assert!(frame[1].abs() <= 0.36 + 1e-5);
        }
        let need = queue.frames_available().min(mono_scratch.len());
        stream.fill(&mut mono_scratch[..need]);
        assert_eq!(
            queue.push_mono_panned(&mono_scratch[..need], 0.8, 0.6),
            need
        );
    }
    assert_eq!(steady_underruns, 0);
    // Verify sustained 440 Hz pitch across the 2-second stream with no phase resets.
    let crossings = steady_left[4800..52800]
        .windows(2)
        .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
        .count();
    assert!((crossings as i32 - 440).abs() <= 1);

    // Simulate producer stall until queue drains, proving measurable underrun accounting.
    let mut stall_underruns = 0usize;
    let mut missed_frames = 0usize;
    for _ in 0..12 {
        let missing = queue.drain_callback(&mut callback_buf);
        if missing > 0 {
            stall_underruns += 1;
            missed_frames += missing;
        }
    }
    assert!(
        stall_underruns >= 3,
        "expected measurable underruns during stall"
    );
    assert!(missed_frames >= 3 * QUANTUM);
}
