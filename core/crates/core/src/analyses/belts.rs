//! Comparison of the vibrations of both belts

use serde::{Deserialize, Serialize};

use super::{Summary, check_max_freq, compute_spectrum, find_kinematics};
use crate::Error;
use crate::compact;
use crate::dsp::numeric::{correlation, covariance, interp_all, max, mean, median, percentile, variance};
use crate::dsp::{Grid, PeakDetection, detect_peaks};
use crate::recording::{Belt, Measurement, Recording, Subject};

const GRAPH_POINTS: usize = 500;
const PEAKS_DETECTION_THRESHOLD: f64 = 0.1; // relative to the highest value of the spectrum
const MAX_PAIRING_DISTANCE: f64 = 10.0; // Hz
const EXPECTED_PEAKS: usize = 2;
/// Mechanical health lost for an unexpected peak as high as the main one
const PEAK_PENALTY: f64 = 30.0;
/// Amplitude ratio under which the difference between the belts is not significant
const SAME_STRENGTH_RATIO: f64 = 1.1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Parameters {
    /// The belts can only be compared when the kinematics is symmetric
    pub kinematics: Option<String>,
    pub max_freq: f64,
}

impl Default for Parameters {
    fn default() -> Self {
        Self { kinematics: None, max_freq: 200.0 }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Data {
    pub freqs: Grid,
    pub belts: [BeltSpectrum; 2],
    /// Same peaks on both belts, from the closest pair to the farthest
    pub paired_peaks: Vec<PeakPair>,
    /// Missing when the belts are not expected to be similar with this kinematics
    pub comparison: Option<Comparison>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BeltSpectrum {
    pub belt: Belt,
    #[serde(serialize_with = "compact::curve")]
    pub psd: Vec<f64>,
    /// Positions of the peaks in `freqs`
    pub peaks: Vec<usize>,
    pub unpaired_peaks: Vec<usize>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PeakPair {
    /// Positions of the peak of each belt in `freqs`
    pub positions: [usize; 2],
    pub freq_delta: f64,
    /// Difference between the heights, in percent of the highest value of both spectrums
    pub amplitude_delta: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Comparison {
    /// Similarity of the shape and frequencies of both curves, in percent
    pub similarity: f64,
    /// Vibration amplitude of the strongest belt relative to the other one
    pub strength_ratio: f64,
    /// Missing when the difference is not significant
    pub stronger_belt: Option<Belt>,
    /// Similarity that also takes the strength into account, in percent
    pub concordance: f64,
    /// Mechanical health, in percent
    pub health: f64,
    pub health_level: HealthLevel,
    pub good_zone: GoodZone,
}

/// Limit of the good values when the spectrum of a belt is drawn against the other one: `x + height * exp(-x / decay)`
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct GoodZone {
    pub height: f64,
    pub decay: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthLevel {
    Excellent,
    Good,
    Acceptable,
    PotentialIssue,
    LikelyIssue,
    IssueDetected,
}

pub fn compute(recording: &mut Recording, parameters: &Parameters) -> Result<Data, Error> {
    check_max_freq(parameters.max_freq)?;
    let mut belts = Vec::new();
    while let Some(measurement) = recording.next_measurement()? {
        belts.push(analyze_belt(&measurement, parameters.max_freq)?);
    }
    let mut belts: [BeltSpectrum; 2] = belts
        .try_into()
        .map_err(|belts: Vec<BeltSpectrum>| Error::WrongMeasurementCount { expected: 2, found: belts.len() })?;

    let freqs = Grid::between(0.0, parameters.max_freq, GRAPH_POINTS);
    let highest = max(&belts[0].psd).max(max(&belts[1].psd));
    let positions = pair_peaks(&freqs, &mut belts);
    let describe_pair = |&[first, second]: &[usize; 2]| PeakPair {
        positions: [first, second],
        freq_delta: (freqs.value(second) - freqs.value(first)).abs(),
        amplitude_delta: (belts[1].psd[second] - belts[0].psd[first]).abs() / highest * 100.0,
    };
    let paired_peaks = positions.iter().map(describe_pair).collect();
    let is_symmetric = matches!(
        find_kinematics(recording, &parameters.kinematics),
        Some("corexy" | "limited_corexy" | "corexz" | "limited_corexz")
    );
    let comparison = is_symmetric.then(|| compare(&belts, &positions, highest));
    Ok(Data { freqs, belts, paired_peaks, comparison })
}

fn analyze_belt(measurement: &Measurement, max_freq: f64) -> Result<BeltSpectrum, Error> {
    let freqs = Grid::between(0.0, max_freq, GRAPH_POINTS);
    let Subject::Belt(belt) = measurement.subject else {
        return Err(Error::UnexpectedMeasurement(measurement.name.clone()));
    };
    let mut spectrum = compute_spectrum(measurement)?;
    spectrum.truncate(max_freq);
    let psd = interp_all(&freqs.values(), &spectrum.freqs.values(), &spectrum.sum);
    let detection = PeakDetection {
        threshold: PEAKS_DETECTION_THRESHOLD * max(&psd),
        relative_height: None,
        window_size: 20,
        vicinity: 15,
    };
    let peaks = detect_peaks(&psd, &detection);
    Ok(BeltSpectrum { belt, psd, unpaired_peaks: peaks.clone(), peaks })
}

/// Associate the closest peaks of both belts, and remove them from the unpaired ones
fn pair_peaks(freqs: &Grid, belts: &mut [BeltSpectrum; 2]) -> Vec<[usize; 2]> {
    let [first, second] = belts;
    let distance = |[a, b]: [usize; 2]| (freqs.value(a) - freqs.value(b)).abs();
    let all_pairs = |peaks1: &[usize], peaks2: &[usize]| -> Vec<[usize; 2]> {
        peaks1.iter().flat_map(|&a| peaks2.iter().map(move |&b| [a, b])).collect()
    };

    let distances: Vec<f64> = all_pairs(&first.peaks, &second.peaks).into_iter().map(distance).collect();
    if distances.is_empty() {
        return Vec::new();
    }
    let spread = percentile(&distances, 75.0) - percentile(&distances, 25.0);
    let threshold = (median(&distances) + 1.5 * spread).min(MAX_PAIRING_DISTANCE);

    let mut paired_peaks = Vec::new();
    loop {
        let mut closest = None;
        let mut min_distance = f64::INFINITY;
        for pair in all_pairs(&first.unpaired_peaks, &second.unpaired_peaks) {
            if distance(pair) <= threshold && distance(pair) < min_distance {
                min_distance = distance(pair);
                closest = Some(pair);
            }
        }
        let Some(pair) = closest else {
            return paired_peaks;
        };
        paired_peaks.push(pair);
        for (belt, peak) in [&mut *first, &mut *second].into_iter().zip(pair) {
            if let Some(position) = belt.unpaired_peaks.iter().position(|&unpaired| unpaired == peak) {
                belt.unpaired_peaks.remove(position);
            }
        }
    }
}

fn compare(belts: &[BeltSpectrum; 2], paired_peaks: &[[usize; 2]], highest: f64) -> Comparison {
    let [first, second] = belts;
    let similarity = correlation(&first.psd, &second.psd).max(0.0) * 100.0; // zero when it is not a number

    let [energy1, energy2] = [first, second].map(|belt| belt.psd.iter().sum::<f64>());
    let strength_ratio = (energy1.max(energy2) / energy1.min(energy2)).sqrt();
    let strongest = if energy1 >= energy2 { first } else { second };

    let concordance = concordance(&first.psd, &second.psd) * 100.0;
    let health = (concordance - unexpected_peaks_penalty(belts, paired_peaks, highest)).clamp(0.0, 100.0);
    Comparison {
        similarity,
        strength_ratio,
        stronger_belt: (strength_ratio >= SAME_STRENGTH_RATIO).then_some(strongest.belt),
        concordance,
        health,
        health_level: health_level(health),
        good_zone: GoodZone { height: 0.35 * highest, decay: 0.6 * highest },
    }
}

/// Lin's concordance: unlike a correlation, it also decreases when one of the signals is stronger
fn concordance(psd1: &[f64], psd2: &[f64]) -> f64 {
    let difference = (mean(psd1) - mean(psd2)).powi(2);
    (2.0 * covariance(psd1, psd2) / (variance(psd1) + variance(psd2) + difference)).max(0.0)
}

/// The highest pairs of peaks are expected, all the other peaks count according to their height
fn unexpected_peaks_penalty(belts: &[BeltSpectrum; 2], paired_peaks: &[[usize; 2]], highest: f64) -> f64 {
    let [first, second] = belts;
    let mut paired_heights: Vec<f64> =
        paired_peaks.iter().map(|&[peak1, peak2]| first.psd[peak1].max(second.psd[peak2])).collect();
    paired_heights.sort_by(|a, b| b.total_cmp(a));

    let unpaired_heights = belts.iter().flat_map(|belt| belt.unpaired_peaks.iter().map(|&peak| belt.psd[peak]));
    let unexpected_heights: f64 = paired_heights.into_iter().skip(EXPECTED_PEAKS).chain(unpaired_heights).sum();
    PEAK_PENALTY * unexpected_heights / highest
}

fn health_level(health: f64) -> HealthLevel {
    match health {
        health if health > 90.0 => HealthLevel::Excellent,
        health if health > 80.0 => HealthLevel::Good,
        health if health > 65.0 => HealthLevel::Acceptable,
        health if health > 45.0 => HealthLevel::PotentialIssue,
        health if health > 25.0 => HealthLevel::LikelyIssue,
        _ => HealthLevel::IssueDetected,
    }
}

impl Data {
    pub fn summary(&self) -> Summary {
        let mut summary = Summary::new();
        if let Some(comparison) = &self.comparison {
            summary.insert("belts_similarity", comparison.similarity);
            summary.insert("belts_strength_ratio", comparison.strength_ratio);
            summary.insert("belts_health", comparison.health);
        }
        summary
    }
}
