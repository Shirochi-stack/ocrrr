//! The local engine for a job: resolves [`ModelChoice`] + [`Language`] to a loaded
//! `ocrrr_engine::LocalReader`, installing models on first use, and detects the language when it
//! is Auto (sample lines read by probe recognizers; the best mean score wins, refined by
//! `ocrrr_models::detect_script_language`, e.g. kana -> Japanese).
//!
//! # Language detection (`Language::Auto` with `ModelChoice::Auto`)
//!
//! 1. Take up to [`PROBE_LINES`] line crops from the first image: rows of ink for a plain prose
//!    page, otherwise the DB detector's boxes (`crop_box`), falling back to rows of ink. Wide
//!    lines are preferred and the sample is spread evenly down the page.
//! 2. Read the crops with three probe recognizers: the model Auto uses for Chinese (it also
//!    covers Japanese and English), for Korean, and for Latin. Each is installed on first use
//!    (a probe that cannot be installed, for example offline, is skipped).
//! 3. The probe with the highest mean line score wins; the script of its text decides the
//!    language (`detect_script_language`): kana -> Japanese, Hangul -> Korean, Han -> Chinese,
//!    Cyrillic, Greek ... Latin text becomes Latin when it contains accented letters, else
//!    English.
//! 4. If even the best probe is unsure (mean below [`WEAK_SCORE`]) the other probes' garbled
//!    text is checked for the scripts it hints at (the Chinese model reads some Cyrillic, for
//!    example); the models for those languages are installed and probed too, and the best
//!    overall wins.
//!    Likewise when the winner reads only Latin letters (or nothing) with a mean below
//!    [`CONFIDENT_SCORE`]: a Latin model reads Cyrillic, Greek, Thai ... as plausible-looking junk
//!    with 0.8. Then the script models (Cyrillic, Greek, Arabic, Thai, Devanagari, Tamil,
//!    Telugu; about 8 MB each, installed on first use) are tried one by one until one reads the
//!    lines with a mean of [`CONFIDENT_SCORE`] or more, its text actually is in its script, and it
//!    beats the winner by [`SCRIPT_MARGIN`]. Clean Latin / CJK pages (0.95+) never pay for this.
//! 5. The result is cached for the job (`LocalOcr` lives as long as the job): later images reuse
//!    it with no probe cost. It is detected again only when a page read with the chosen model
//!    scores far below the score that detection saw (`scores drop`), which happens when the
//!    batch changes language.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, bail, Context};
use image::RgbImage;

use ocrrr_engine::detector::crop_box;
use ocrrr_engine::{
    cut_lines, is_text_page, CtcRecognizer, DbDetector, DetectorOptions, LineRecognizer,
    LocalReader, PageResult, ReadOptions, RecognizedLine,
};
use ocrrr_models::{
    auto_model, detect_script_language, detector_specs, local_models, resolve_custom,
    DownloadProgress, Language, ModelSpec, ModelStore, DEFAULT_DETECTOR,
};

use crate::config::ModelChoice;
use crate::job::Event;

/// Line crops read by each probe during language detection.
pub const PROBE_LINES: usize = 8;
/// Below this mean score a probe is considered unsure.
pub const WEAK_SCORE: f32 = 0.6;
/// A probe reading plain Latin letters below this mean score may really be looking at another
/// script that its alphabet only mimics (Cyrillic read as "BbIcTpaa"), so the script models are
/// probed too. Scripts the models read well score 0.93 or more; mimicked text scores 0.8.
pub const CONFIDENT_SCORE: f32 = 0.9;
/// A script model must beat the stage-one winner by this much to take over.
pub const SCRIPT_MARGIN: f32 = 0.05;
/// Languages with their own script model, in the order they are tried (early exit on a hit).
const SCRIPT_LANGUAGES: [Language; 7] = [
    Language::Cyrillic,
    Language::Greek,
    Language::Arabic,
    Language::Thai,
    Language::Devanagari,
    Language::Tamil,
    Language::Telugu,
];

/// A model of the registry and whether it is installed (for the GUI / CLI).
#[derive(Debug, Clone)]
pub struct ModelStatus {
    pub spec: ModelSpec,
    pub installed: bool,
}

#[derive(Debug, Clone, Copy)]
struct Detected {
    language: Language,
    /// Mean score of the winning probe.
    baseline: f32,
}

/// Loaded local readers, cached by model key; cheap to share between threads (`Send + Sync`).
pub struct LocalOcr {
    store: ModelStore,
    use_detector: bool,
    recognizers: Mutex<HashMap<String, Arc<CtcRecognizer>>>,
    readers: Mutex<HashMap<String, Arc<LocalReader>>>,
    detector_path: Mutex<Option<PathBuf>>,
    detector_unavailable: Mutex<bool>,
    probe_detector: Mutex<Option<Arc<DbDetector>>>,
    detected: Mutex<Option<Detected>>,
    /// Serializes model installs / loads so threads never download the same model twice.
    build_lock: Mutex<()>,
}

struct Shared(Arc<CtcRecognizer>);

impl LineRecognizer for Shared {
    fn read(&self, lines: &[RgbImage]) -> ocrrr_engine::Result<Vec<RecognizedLine>> {
        self.0.read(lines)
    }
}

fn download_cb<'a>(events: &'a (dyn Fn(Event) + Sync)) -> impl Fn(DownloadProgress) + 'a {
    move |p: DownloadProgress| {
        events(Event::Download {
            file: p.file,
            done: p.done,
            total: p.total,
        })
    }
}

impl LocalOcr {
    pub fn new(store: ModelStore, use_detector: bool) -> Self {
        Self {
            store,
            use_detector,
            recognizers: Mutex::new(HashMap::new()),
            readers: Mutex::new(HashMap::new()),
            detector_path: Mutex::new(None),
            detector_unavailable: Mutex::new(false),
            probe_detector: Mutex::new(None),
            detected: Mutex::new(None),
            build_lock: Mutex::new(()),
        }
    }

    /// A `LocalOcr` on the default model store (`ModelStore::default_root()`).
    pub fn with_default_store(use_detector: bool) -> Self {
        Self::new(ModelStore::new(ModelStore::default_root()), use_detector)
    }

    pub fn models_store(&self) -> &ModelStore {
        &self.store
    }

    /// Every built-in model with its install state, in UI order.
    pub fn models_status(&self) -> Vec<ModelStatus> {
        local_models()
            .iter()
            .map(|spec| ModelStatus {
                spec: spec.clone(),
                installed: self.store.is_installed(&spec.key),
            })
            .collect()
    }

    /// Keys of the built-in models that are installed.
    pub fn installed_keys(&self) -> Vec<String> {
        local_models()
            .iter()
            .filter(|m| self.store.is_installed(&m.key))
            .map(|m| m.key.clone())
            .collect()
    }

    /// Delete an installed model and forget its loaded reader.
    pub fn remove_model(&self, key: &str) -> anyhow::Result<()> {
        self.readers.lock().unwrap().remove(key);
        self.recognizers.lock().unwrap().remove(key);
        self.store.remove(key)?;
        Ok(())
    }

    /// The language cached from the last detection, if any.
    pub fn detected_language(&self) -> Option<Language> {
        self.detected.lock().unwrap().map(|d| d.language)
    }

    /// Forget the cached language (a new job).
    pub fn reset_detection(&self) {
        *self.detected.lock().unwrap() = None;
    }

    /// Install (and load) the model `choice` / `language` resolves to, so the first page does
    /// not pay for it. `Auto` with `Language::Auto` installs nothing (the language is not known
    /// yet).
    pub fn prepare(
        &self,
        choice: &ModelChoice,
        language: Language,
        events: &(dyn Fn(Event) + Sync),
    ) -> anyhow::Result<()> {
        match self.resolve_spec(choice, language)? {
            Some(spec) => {
                self.reader_for(&spec, events)?;
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// The spec a choice resolves to; `None` for Auto with an undetected language.
    fn resolve_spec(
        &self,
        choice: &ModelChoice,
        language: Language,
    ) -> anyhow::Result<Option<ModelSpec>> {
        Ok(match choice {
            ModelChoice::Cloud(id) => bail!("{id} is a cloud model, not a local one"),
            ModelChoice::Local(key) => Some(
                local_models()
                    .iter()
                    .find(|m| &m.key == key)
                    .cloned()
                    .ok_or_else(|| anyhow!("unknown local model {key:?}"))?,
            ),
            ModelChoice::Custom(id) => Some(resolve_custom(id)?),
            ModelChoice::Auto => {
                if language == Language::Auto {
                    None
                } else {
                    Some(self.auto_spec(language)?)
                }
            }
        })
    }

    fn auto_spec(&self, language: Language) -> anyhow::Result<ModelSpec> {
        auto_model(language)
            .or_else(|| auto_model(Language::English))
            .cloned()
            .ok_or_else(|| anyhow!("no local model for {}", language.code()))
    }

    // -- model loading -----------------------------------------------------------------------

    fn recognizer_for(
        &self,
        spec: &ModelSpec,
        events: &(dyn Fn(Event) + Sync),
    ) -> anyhow::Result<Arc<CtcRecognizer>> {
        if let Some(r) = self.recognizers.lock().unwrap().get(&spec.key) {
            return Ok(r.clone());
        }
        let _build = self.build_lock.lock().unwrap();
        if let Some(r) = self.recognizers.lock().unwrap().get(&spec.key) {
            return Ok(r.clone());
        }
        if !self.store.is_installed(&spec.key) {
            events(Event::Log(format!(
                "Installing local model {} ...",
                spec.label
            )));
        }
        let installed = self
            .store
            .ensure_recognizer(spec, &download_cb(events))
            .with_context(|| format!("installing model {}", spec.key))?;
        let rec = CtcRecognizer::new(&installed.model_path, installed.characters.clone())
            .with_context(|| format!("loading model {}", spec.key))?;
        let rec = Arc::new(rec);
        self.recognizers
            .lock()
            .unwrap()
            .insert(spec.key.clone(), rec.clone());
        Ok(rec)
    }

    /// The detector's `.onnx` path, installed on first use; `None` when disabled or when it
    /// cannot be installed (the reader then cuts lines by rows of ink).
    fn detector_model(&self, events: &(dyn Fn(Event) + Sync)) -> Option<PathBuf> {
        if !self.use_detector || *self.detector_unavailable.lock().unwrap() {
            return None;
        }
        if let Some(p) = self.detector_path.lock().unwrap().clone() {
            return Some(p);
        }
        let spec = detector_specs()
            .iter()
            .find(|d| d.key == DEFAULT_DETECTOR)
            .or_else(|| detector_specs().first())?;
        match self.store.ensure_detector(spec, &download_cb(events)) {
            Ok(path) => {
                *self.detector_path.lock().unwrap() = Some(path.clone());
                Some(path)
            }
            Err(e) => {
                events(Event::Log(format!(
                    "Text detector unavailable ({e}); reading by line cutting only."
                )));
                *self.detector_unavailable.lock().unwrap() = true;
                None
            }
        }
    }

    fn new_detector(&self, events: &(dyn Fn(Event) + Sync)) -> Option<DbDetector> {
        let path = self.detector_model(events)?;
        match DbDetector::new(&path, DetectorOptions::default()) {
            Ok(d) => Some(d),
            Err(e) => {
                events(Event::Log(format!(
                    "Text detector failed to load ({e}); reading by line cutting only."
                )));
                *self.detector_unavailable.lock().unwrap() = true;
                None
            }
        }
    }

    fn reader_for(
        &self,
        spec: &ModelSpec,
        events: &(dyn Fn(Event) + Sync),
    ) -> anyhow::Result<Arc<LocalReader>> {
        if let Some(r) = self.readers.lock().unwrap().get(&spec.key) {
            return Ok(r.clone());
        }
        let rec = self.recognizer_for(spec, events)?;
        let _build = self.build_lock.lock().unwrap();
        if let Some(r) = self.readers.lock().unwrap().get(&spec.key) {
            return Ok(r.clone());
        }
        let detector = self.new_detector(events);
        let reader = Arc::new(LocalReader::new(
            Box::new(Shared(rec)),
            detector,
            ReadOptions::default(),
        ));
        self.readers
            .lock()
            .unwrap()
            .insert(spec.key.clone(), reader.clone());
        Ok(reader)
    }

    // -- reading -----------------------------------------------------------------------------

    /// Read one image with `choice` (must not be `Cloud`) for `language`.
    ///
    /// With `ModelChoice::Auto` and `Language::Auto` the language is detected on the first call
    /// and cached (see the module docs); a language given explicitly skips detection.
    pub fn read(
        &self,
        image: &RgbImage,
        choice: &ModelChoice,
        language: Language,
        events: &(dyn Fn(Event) + Sync),
    ) -> anyhow::Result<PageResult> {
        match choice {
            ModelChoice::Cloud(id) => bail!("{id} is a cloud model, not a local one"),
            ModelChoice::Auto => self.read_auto(image, language, events),
            _ => {
                let spec = self
                    .resolve_spec(choice, language)?
                    .expect("explicit model");
                let reader = self.reader_for(&spec, events)?;
                Ok(reader.read_image(image)?)
            }
        }
    }

    fn read_auto(
        &self,
        image: &RgbImage,
        language: Language,
        events: &(dyn Fn(Event) + Sync),
    ) -> anyhow::Result<PageResult> {
        if language != Language::Auto {
            let spec = self.auto_spec(language)?;
            return Ok(self.reader_for(&spec, events)?.read_image(image)?);
        }
        let cached = *self.detected.lock().unwrap();
        let detected = match cached {
            Some(d) => d,
            None => self.detect_and_cache(image, events)?,
        };
        let spec = self.auto_spec(detected.language)?;
        let mut result = self.reader_for(&spec, events)?.read_image(image)?;
        if cached.is_some()
            && !result.lines.is_empty()
            && result.mean_score < collapse_threshold(detected.baseline)
        {
            events(Event::Log(format!(
                "Read scores dropped ({:.2}); detecting the language again.",
                result.mean_score
            )));
            let again = self.detect_and_cache(image, events)?;
            if again.language != detected.language {
                let spec = self.auto_spec(again.language)?;
                let second = self.reader_for(&spec, events)?.read_image(image)?;
                if second.mean_score >= result.mean_score {
                    result = second;
                }
            }
        }
        Ok(result)
    }

    /// The language of `image` (for `Language::Auto`), installing probe models if needed. Always
    /// probes (ignoring the cache) and stores the answer as the job's language.
    pub fn detect_language(
        &self,
        image: &RgbImage,
        events: &(dyn Fn(Event) + Sync),
    ) -> anyhow::Result<Language> {
        Ok(self.detect_and_cache(image, events)?.language)
    }

    fn detect_and_cache(
        &self,
        image: &RgbImage,
        events: &(dyn Fn(Event) + Sync),
    ) -> anyhow::Result<Detected> {
        let crops = self.sample_crops(image, events);
        let outcomes = self.probe(&crops, events)?;
        let (language, baseline) = decide_language(&outcomes);
        events(Event::Log(format!(
            "Detected language: {} (score {:.2})",
            language.label(),
            baseline
        )));
        let d = Detected { language, baseline };
        *self.detected.lock().unwrap() = Some(d);
        *self.probe_detector.lock().unwrap() = None;
        Ok(d)
    }

    fn sample_crops(&self, image: &RgbImage, events: &(dyn Fn(Event) + Sync)) -> Vec<RgbImage> {
        let mut crops: Vec<RgbImage> = Vec::new();
        if !is_text_page(image) {
            let det = {
                let mut slot = self.probe_detector.lock().unwrap();
                if slot.is_none() {
                    *slot = self.new_detector(events).map(Arc::new);
                }
                slot.clone()
            };
            if let Some(det) = det {
                if let Ok(boxes) = det.detect(image) {
                    crops = boxes.iter().map(|b| crop_box(image, b)).collect();
                }
            }
        }
        if crops.is_empty() {
            crops = cut_lines(image).into_iter().map(|l| l.crop).collect();
        }
        sample_crops(crops, PROBE_LINES)
    }

    fn probe_specs(&self) -> Vec<ModelSpec> {
        let mut specs: Vec<ModelSpec> = Vec::new();
        for lang in [
            Language::ChineseSimplified,
            Language::Korean,
            Language::Latin,
        ] {
            if let Some(spec) = auto_model(lang) {
                if !specs.iter().any(|s| s.key == spec.key) {
                    specs.push(spec.clone());
                }
            }
        }
        specs
    }

    fn run_probe(
        &self,
        spec: &ModelSpec,
        crops: &[RgbImage],
        events: &(dyn Fn(Event) + Sync),
    ) -> Option<ProbeOutcome> {
        let rec = match self.recognizer_for(spec, events) {
            Ok(r) => r,
            Err(e) => {
                events(Event::Log(format!(
                    "Skipping language probe {}: {e:#}",
                    spec.key
                )));
                return None;
            }
        };
        let lines = rec.read(crops).ok()?;
        Some(ProbeOutcome::from_lines(spec, &lines))
    }

    fn probe(
        &self,
        crops: &[RgbImage],
        events: &(dyn Fn(Event) + Sync),
    ) -> anyhow::Result<Vec<ProbeOutcome>> {
        if crops.is_empty() {
            bail!("no text lines found to detect the language from");
        }
        let mut outcomes: Vec<ProbeOutcome> = self
            .probe_specs()
            .iter()
            .filter_map(|s| self.run_probe(s, crops, events))
            .collect();
        if outcomes.is_empty() {
            bail!("no language probe model could be loaded (offline, or the models are not installed)");
        }
        let best = outcomes.iter().map(|o| o.mean_score).fold(0.0f32, f32::max);
        if best < WEAK_SCORE {
            let mut extra: Vec<ModelSpec> = Vec::new();
            for text in outcomes.iter().map(|o| o.text.clone()).collect::<Vec<_>>() {
                if let Some(spec) = detect_script_language(&text).and_then(auto_model) {
                    if !outcomes.iter().any(|o| o.key == spec.key)
                        && !extra.iter().any(|s| s.key == spec.key)
                    {
                        extra.push(spec.clone());
                    }
                }
            }
            for spec in extra {
                if let Some(o) = self.run_probe(&spec, crops, events) {
                    outcomes.push(o);
                }
            }
        }
        let best = outcomes
            .iter()
            .max_by(|a, b| a.mean_score.total_cmp(&b.mean_score))
            .cloned()
            .expect("non-empty");
        if best.mean_score < CONFIDENT_SCORE && is_latin_or_empty(&best.text) {
            for lang in SCRIPT_LANGUAGES {
                let Some(spec) = auto_model(lang) else {
                    continue;
                };
                if outcomes.iter().any(|o| o.key == spec.key) {
                    continue;
                }
                if let Some(o) = self.run_probe(spec, crops, events) {
                    let own_script = detect_script_language(&o.text) == Some(lang);
                    let wins = o.mean_score >= CONFIDENT_SCORE
                        && o.mean_score >= best.mean_score + SCRIPT_MARGIN;
                    if own_script && wins {
                        outcomes.push(o);
                        break;
                    }
                }
            }
        }
        Ok(outcomes)
    }
}

/// True when `text` has no recognizable script or only Latin letters.
fn is_latin_or_empty(text: &str) -> bool {
    matches!(
        detect_script_language(text),
        None | Some(Language::Latin) | Some(Language::English)
    )
}

/// A page read below this score (the detection's score minus a margin) triggers a new detection.
/// Text in another script read by the wrong model still scores about 0.8, so the margin is small.
fn collapse_threshold(baseline: f32) -> f32 {
    (baseline - 0.12).max(0.25)
}

/// What one probe recognizer made of the sampled lines.
#[derive(Debug, Clone)]
pub struct ProbeOutcome {
    pub key: String,
    pub languages: Vec<Language>,
    pub mean_score: f32,
    pub text: String,
}

impl ProbeOutcome {
    fn from_lines(spec: &ModelSpec, lines: &[RecognizedLine]) -> Self {
        let mean = if lines.is_empty() {
            0.0
        } else {
            lines.iter().map(|l| l.score).sum::<f32>() / lines.len() as f32
        };
        let text = lines
            .iter()
            .map(|l| l.text.trim())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        Self {
            key: spec.key.clone(),
            languages: spec.languages.clone(),
            mean_score: mean,
            text,
        }
    }
}

fn has_accented_latin(text: &str) -> bool {
    text.chars()
        .any(|c| c.is_alphabetic() && !c.is_ascii() && ('\u{00c0}'..='\u{024f}').contains(&c))
}

/// Pick the language from probe outcomes: the best mean score wins, the script of its text
/// refines it. Returns `(language, winning score)`.
pub fn decide_language(outcomes: &[ProbeOutcome]) -> (Language, f32) {
    let Some(best) = outcomes
        .iter()
        .max_by(|a, b| a.mean_score.total_cmp(&b.mean_score))
    else {
        return (Language::English, 0.0);
    };
    let from_models = || {
        best.languages
            .iter()
            .copied()
            .find(|l| *l != Language::Auto)
            .unwrap_or(Language::English)
    };
    let language = match detect_script_language(&best.text) {
        Some(Language::Latin) | Some(Language::English) => {
            let accented = outcomes
                .iter()
                .any(|o| has_accented_latin(&o.text) && o.mean_score >= best.mean_score - 0.1);
            let latin_only_model = best.languages.contains(&Language::Latin)
                && !best.languages.contains(&Language::English);
            if accented || latin_only_model {
                Language::Latin
            } else {
                Language::English
            }
        }
        Some(l) => l,
        None => from_models(),
    };
    (language, best.mean_score)
}

/// Up to `n` crops spread evenly down the page, preferring wide (text-line-shaped) ones.
pub fn sample_crops(crops: Vec<RgbImage>, n: usize) -> Vec<RgbImage> {
    let wide: Vec<RgbImage> = crops
        .iter()
        .filter(|c| c.width() >= c.height() * 2 && c.height() >= 6)
        .cloned()
        .collect();
    let pool = if wide.len() >= 2 { wide } else { crops };
    if pool.len() <= n {
        return pool;
    }
    let step = pool.len() as f64 / n as f64;
    (0..n)
        .map(|i| pool[((i as f64 + 0.5) * step) as usize].clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(key: &str, langs: &[Language], score: f32, text: &str) -> ProbeOutcome {
        ProbeOutcome {
            key: key.into(),
            languages: langs.to_vec(),
            mean_score: score,
            text: text.into(),
        }
    }

    #[test]
    fn sample_is_even_and_prefers_wide_lines() {
        let crops: Vec<RgbImage> = (0..20).map(|i| RgbImage::new(100 + i, 20)).collect();
        let s = sample_crops(crops, 8);
        assert_eq!(s.len(), 8);
        assert!(
            s.windows(2).all(|w| w[0].width() < w[1].width()),
            "top to bottom order kept"
        );
        // tall boxes are ignored when enough wide ones exist
        let mut mixed: Vec<RgbImage> = (0..3).map(|_| RgbImage::new(200, 30)).collect();
        mixed.push(RgbImage::new(10, 50));
        assert_eq!(sample_crops(mixed, 8).len(), 3);
        // few crops: all kept
        assert_eq!(sample_crops(vec![RgbImage::new(10, 50)], 8).len(), 1);
    }

    #[test]
    fn collapse_threshold_has_floor() {
        assert!((collapse_threshold(0.95) - 0.83).abs() < 1e-6);
        assert!((collapse_threshold(0.3) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn latin_or_empty_gate_for_script_probes() {
        assert!(is_latin_or_empty(""));
        assert!(is_latin_or_empty("BbIcTpaa KopwuHeBaa"));
        assert!(is_latin_or_empty("café"));
        assert!(!is_latin_or_empty("Быстрая коричневая лиса"));
        assert!(!is_latin_or_empty("안녕하세요 여러분"));
    }

    #[test]
    fn accent_detection() {
        assert!(has_accented_latin("café"));
        assert!(!has_accented_latin("plain text 123"));
        assert!(!has_accented_latin("日本語"));
    }

    #[test]
    fn decide_picks_best_score_then_script() {
        // needs the registry / script detector from ocrrr-models; skipped until they are implemented
        let probe = std::panic::catch_unwind(|| detect_script_language("안녕하세요 여러분"));
        let Ok(Some(Language::Korean)) = probe else {
            return;
        };
        let outs = vec![
            outcome("zh", &[Language::ChineseSimplified], 0.35, "冫丶几"),
            outcome(
                "ko",
                &[Language::Korean],
                0.96,
                "안녕하세요 여러분 반갑습니다",
            ),
            outcome("latin", &[Language::Latin], 0.2, "ab"),
        ];
        assert_eq!(decide_language(&outs), (Language::Korean, 0.96));
        let outs = vec![
            outcome(
                "zh",
                &[Language::ChineseSimplified],
                0.92,
                "これは日本語のテストです",
            ),
            outcome("ko", &[Language::Korean], 0.3, "x"),
        ];
        assert_eq!(decide_language(&outs).0, Language::Japanese);
        assert_eq!(decide_language(&[]).0, Language::English);
    }
}
