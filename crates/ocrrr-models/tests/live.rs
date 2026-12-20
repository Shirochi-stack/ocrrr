//! Live tests against Hugging Face. Run with `OCRRR_LIVE=1 cargo test -p ocrrr-models --test live -- --nocapture`.

use std::sync::Mutex;

use ocrrr_models::{auto_model, detector_specs, local_models, Language, ModelStore};

fn live() -> bool {
    let on = std::env::var("OCRRR_LIVE")
        .map(|v| v == "1")
        .unwrap_or(false);
    if !on {
        eprintln!("skipped (set OCRRR_LIVE=1)");
    }
    on
}

#[test]
fn registry_files_exist_on_hugging_face() {
    if !live() {
        return;
    }
    let store = ModelStore::new(std::env::temp_dir());
    let mut cache: std::collections::HashMap<String, ocrrr_models::Listing> = Default::default();
    for spec in local_models() {
        let listing = cache.entry(spec.repo.clone()).or_insert_with(|| {
            store
                .hf_files(&spec.repo)
                .unwrap_or_else(|e| panic!("{}: {e}", spec.repo))
        });
        let mut total = 0u64;
        for path in [
            Some(&spec.model),
            spec.dict.as_ref(),
            spec.characters.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            let info = listing
                .get(path)
                .unwrap_or_else(|| panic!("{}: {}/{} missing", spec.key, spec.repo, path));
            let size = info.size.unwrap_or_else(|| panic!("{path}: no size"));
            assert!(size > 0);
            total += size;
        }
        let hint = spec.size_hint as f64;
        assert!(
            (total as f64 - hint).abs() <= 0.02 * total as f64,
            "{}: size_hint {} vs listing {}",
            spec.key,
            spec.size_hint,
            total
        );
        let sha = listing[&spec.model].sha256.as_ref();
        assert!(sha.is_some(), "{}: onnx has no sha256", spec.key);
        println!(
            "ok {:<24} {:>10} bytes  {}/{}",
            spec.key, total, spec.repo, spec.model
        );
    }
    for det in detector_specs() {
        let listing = cache
            .entry(det.repo.clone())
            .or_insert_with(|| store.hf_files(&det.repo).unwrap());
        let size = listing
            .get(&det.model)
            .unwrap_or_else(|| panic!("{} missing", det.model))
            .size
            .unwrap();
        assert!(
            (size as f64 - det.size_hint as f64).abs() <= 0.02 * size as f64,
            "{}: {} vs {}",
            det.key,
            det.size_hint,
            size
        );
        println!(
            "ok {:<24} {:>10} bytes  {}/{}",
            det.key, size, det.repo, det.model
        );
    }
    for &lang in Language::ALL {
        if lang != Language::Auto {
            assert!(auto_model(lang).is_some());
        }
    }
}

#[test]
fn install_english_then_work_offline() {
    if !live() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let spec = auto_model(Language::English).unwrap();
    assert_eq!(spec.key, "ppocrv5-english");
    let store = ModelStore::new(dir.path());
    let last = Mutex::new(None);
    let rec = store
        .ensure_recognizer(spec, &|p| *last.lock().unwrap() = Some(p))
        .unwrap();
    let last = last.into_inner().unwrap().unwrap();
    println!("last progress: {last:?}");
    assert_eq!(last.done, last.total.unwrap());
    assert!(rec.model_path.is_file());
    // dict.txt lines + blank + space
    assert_eq!(rec.characters.first().map(String::as_str), Some("blank"));
    assert_eq!(rec.characters.last().map(String::as_str), Some(" "));
    assert!(rec.characters.len() > 100, "{}", rec.characters.len());
    let ready = dir.path().join(&spec.key).join("ready.json");
    let text = std::fs::read_to_string(&ready).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["repo"], "monkt/paddleocr-onnx");
    assert!(json["listing"]["languages/english/rec.onnx"]["sha256"].is_string());
    assert!(store.is_installed(&spec.key));

    // Second run with an unreachable endpoint: must not need the network.
    let offline = ModelStore::new(dir.path()).with_endpoint("http://127.0.0.1:9");
    let again = offline.ensure_recognizer(spec, &|_| {}).unwrap();
    assert_eq!(again.characters, rec.characters);
    assert_eq!(again.model_path, rec.model_path);

    // And the same through the environment override (mirror support) in a fresh, empty store: fails fast.
    let empty = tempfile::tempdir().unwrap();
    let broken = ModelStore::new(empty.path()).with_endpoint("http://127.0.0.1:9");
    assert!(broken.ensure_recognizer(spec, &|_| {}).is_err());
}

#[test]
fn custom_repo_live() {
    if !live() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let spec =
        ocrrr_models::resolve_custom("https://huggingface.co/cycloneboy/japan_PP-OCRv4_rec_infer")
            .unwrap();
    let store = ModelStore::new(dir.path());
    let rec = store.ensure_recognizer(&spec, &|_| {}).unwrap();
    assert_eq!(rec.spec.model, "model.onnx");
    assert_eq!(rec.spec.dict.as_deref(), Some("japan_dict.txt"));
    assert_eq!(rec.characters.len(), 4401); // matches the model's 4401 output classes
    let err = store
        .ensure_recognizer(
            &ocrrr_models::resolve_custom("shirochi-nonexistent/does-not-exist-123").unwrap(),
            &|_| {},
        )
        .unwrap_err();
    assert!(err.to_string().contains("was not found"), "{err}");
}
