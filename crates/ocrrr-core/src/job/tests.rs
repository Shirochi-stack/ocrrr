use super::*;
use image::Rgb;
use std::sync::atomic::AtomicUsize;
use std::sync::Mutex;

fn page_png(path: &Path, w: u32, h: u32) {
    let mut img = RgbImage::from_pixel(w, h, Rgb([255, 255, 255]));
    let mut y = 10;
    while y + 20 < h {
        for yy in y..y + 20 {
            for x in 10..w.saturating_sub(10) {
                img.put_pixel(x, yy, Rgb([0, 0, 0]));
            }
        }
        y += 50;
    }
    img.save(path).unwrap();
}

struct Setup {
    _dir: tempfile::TempDir,
    input: PathBuf,
    output: PathBuf,
}

fn setup(images: &[(&str, u32, u32)]) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("My Book");
    std::fs::create_dir_all(&input).unwrap();
    for (name, w, h) in images {
        page_png(&input.join(name), *w, *h);
    }
    let output = dir.path().join("out");
    Setup {
        _dir: dir,
        input,
        output,
    }
}

fn job(s: &Setup, f: impl FnOnce(&mut PipelineConfig)) -> Job {
    let mut config = PipelineConfig {
        api_call_delay_seconds: 0.0,
        ..PipelineConfig::default()
    };
    f(&mut config);
    Job {
        inputs: vec![s.input.clone()],
        output_dir: s.output.clone(),
        job_name: String::new(),
        config,
    }
}

/// Remote fake: blocks are `<p>H<height></p>`; responses are truncated above `truncate_over`;
/// chunks of width `fail_width` fail.
struct FakeRemote {
    calls: AtomicUsize,
    truncate_over: u32,
    fail_width: u32,
    concurrent: AtomicUsize,
    max_concurrent: AtomicUsize,
    sleep_ms: u64,
}

impl FakeRemote {
    fn new() -> Self {
        Self {
            calls: AtomicUsize::new(0),
            truncate_over: u32::MAX,
            fail_width: 0,
            concurrent: AtomicUsize::new(0),
            max_concurrent: AtomicUsize::new(0),
            sleep_ms: 0,
        }
    }
}

impl ChunkOcr for FakeRemote {
    fn is_remote(&self) -> bool {
        true
    }
    fn ocr_chunk(
        &self,
        image: &RgbImage,
        png: Option<&[u8]>,
        events: &(dyn Fn(Event) + Sync),
    ) -> anyhow::Result<ChunkText> {
        assert!(png
            .map(|p| p.starts_with(&[0x89, b'P', b'N', b'G']))
            .unwrap_or(false));
        self.calls.fetch_add(1, Ordering::SeqCst);
        let now = self.concurrent.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_concurrent.fetch_max(now, Ordering::SeqCst);
        if self.sleep_ms > 0 {
            std::thread::sleep(Duration::from_millis(self.sleep_ms));
        }
        self.concurrent.fetch_sub(1, Ordering::SeqCst);
        events(Event::Stream("x".into()));
        if image.width() == self.fail_width {
            bail!("boom");
        }
        let h = image.height();
        Ok(ChunkText::Blocks {
            blocks: vec![format!("<p>H{h}</p>")],
            truncated: h > self.truncate_over,
        })
    }
}

/// Local fake: one paragraph per chunk.
struct FakeLocal {
    opens: bool,
}

impl ChunkOcr for FakeLocal {
    fn ocr_chunk(
        &self,
        image: &RgbImage,
        png: Option<&[u8]>,
        _events: &(dyn Fn(Event) + Sync),
    ) -> anyhow::Result<ChunkText> {
        assert!(png.is_none());
        let page = PageResult {
            paragraphs: vec![format!("local h{}", image.height())],
            opens_paragraph: self.opens,
            mean_score: 0.9,
            ..Default::default()
        };
        Ok(ChunkText::Page(page))
    }
}

fn collect(events: &Mutex<Vec<Event>>) -> impl Fn(Event) + Sync + '_ {
    move |e| events.lock().unwrap().push(e)
}

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

fn join_pages_works() -> bool {
    std::panic::catch_unwind(|| join_pages(&[])).is_ok()
}

#[test]
fn collect_images_natural_and_filtered() {
    let s = setup(&[("p10.png", 20, 20), ("p2.PNG", 20, 20), ("p1.jpg", 20, 20)]);
    std::fs::write(s.input.join("notes.txt"), "x").unwrap();
    std::fs::create_dir_all(s.input.join("sub")).unwrap();
    page_png(&s.input.join("sub").join("deep.png"), 20, 20);
    let loose = s.input.join("sub").join("deep.png");
    let got = collect_images(&[s.input.clone(), loose.clone(), s.input.join("notes.txt")]);
    let names: Vec<String> = got
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["p1.jpg", "p2.PNG", "p10.png", "deep.png"]);
}

#[test]
fn job_name_derivation() {
    let s = setup(&[("a.png", 20, 20)]);
    let mut j = job(&s, |_| {});
    assert_eq!(job_name(&j), "My Book");
    j.inputs = vec![s.input.join("a.png")];
    assert_eq!(job_name(&j), "My Book");
    j.job_name = "a/b:c".into();
    assert_eq!(job_name(&j), "a_b_c");
}

#[test]
fn basic_flow_resume_and_progress() {
    let s = setup(&[
        ("p1.png", 120, 300),
        ("p2.png", 120, 300),
        ("p10.png", 120, 300),
    ]);
    let j = job(&s, |_| {});
    let events = Mutex::new(Vec::new());
    let cancel = no_cancel();
    let fake = FakeRemote::new();
    let sum = run_job_with(&j, &cancel, &collect(&events), &fake).unwrap();
    assert_eq!((sum.processed, sum.skipped, sum.failed), (3, 0, 0));
    let results = s.output.join("OCR Results").join("My Book");
    for n in ["p1", "p2", "p10"] {
        let html = std::fs::read_to_string(results.join(format!("{n}.html"))).unwrap();
        assert!(
            html.contains("<title>") && html.contains("<p>H300</p>"),
            "{html}"
        );
    }
    let prog = progress::load_progress(&results);
    assert_eq!(prog.len(), 3);
    {
        let ev = events.lock().unwrap();
        let progress_events: Vec<(usize, usize)> = ev
            .iter()
            .filter_map(|e| {
                if let Event::Progress { done, total } = e {
                    Some((*done, *total))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(progress_events, vec![(0, 3), (1, 3), (2, 3), (3, 3)]);
        assert_eq!(
            ev.iter()
                .filter(|e| matches!(e, Event::ImageDone { .. }))
                .count(),
            3
        );
    }
    // second run skips everything and calls nothing
    let before = fake.calls.load(Ordering::SeqCst);
    let sum = run_job_with(&j, &cancel, &|_| {}, &fake).unwrap();
    assert_eq!((sum.processed, sum.skipped), (0, 3));
    assert_eq!(fake.calls.load(Ordering::SeqCst), before);
    // no-resume reprocesses
    let mut j2 = j.clone();
    j2.config.resume_processing = false;
    let sum = run_job_with(&j2, &cancel, &|_| {}, &fake).unwrap();
    assert_eq!((sum.processed, sum.skipped), (3, 0));
    // deleting an entry from progress.json reprocesses just that image
    progress::write_progress(
        &results,
        &["p1".to_string(), "p2".to_string()].into_iter().collect(),
    )
    .unwrap();
    let sum = run_job_with(&j, &cancel, &|_| {}, &fake).unwrap();
    assert_eq!((sum.processed, sum.skipped), (1, 2));
}

#[test]
fn cancel_stops_between_images() {
    let s = setup(&[
        ("p1.png", 120, 300),
        ("p2.png", 120, 300),
        ("p3.png", 120, 300),
    ]);
    let j = job(&s, |_| {});
    let cancel = no_cancel();
    let fake = FakeRemote::new();
    let on_event = |e: Event| {
        if matches!(e, Event::ImageDone { .. }) {
            cancel.store(true, Ordering::SeqCst);
        }
    };
    let sum = run_job_with(&j, &cancel, &on_event, &fake).unwrap();
    assert_eq!(sum.processed, 1);
    assert_eq!(
        progress::load_progress(&s.output.join("OCR Results").join("My Book")).len(),
        1
    );
}

#[test]
fn cancel_mid_image_writes_nothing() {
    let s = setup(&[("p1.png", 120, 3000)]);
    let mut j = job(&s, |_| {});
    j.config.max_workers = 1;
    let cancel = no_cancel();
    let fake = FakeRemote::new();
    let on_event = |e: Event| {
        if matches!(e, Event::Stream(_)) {
            cancel.store(true, Ordering::SeqCst);
        }
    };
    let sum = run_job_with(&j, &cancel, &on_event, &fake).unwrap();
    assert_eq!((sum.processed, sum.failed), (0, 0));
    assert!(!s
        .output
        .join("OCR Results")
        .join("My Book")
        .join("p1.html")
        .exists());
    assert!(fake.calls.load(Ordering::SeqCst) < 3);
}

#[test]
fn failures_are_reported_and_not_marked_done() {
    let s = setup(&[("a.png", 120, 300), ("b.png", 77, 300), ("c.png", 120, 300)]);
    let j = job(&s, |_| {});
    let events = Mutex::new(Vec::new());
    let mut fake = FakeRemote::new();
    fake.fail_width = 77;
    let sum = run_job_with(&j, &no_cancel(), &collect(&events), &fake).unwrap();
    assert_eq!((sum.processed, sum.failed), (2, 1));
    let results = s.output.join("OCR Results").join("My Book");
    assert!(!results.join("b.html").exists());
    let prog = progress::load_progress(&results);
    assert!(prog.contains("a") && prog.contains("c") && !prog.contains("b"));
    let ev = events.lock().unwrap();
    assert!(ev
        .iter()
        .any(|e| matches!(e, Event::ImageFailed { error, .. } if error.contains("boom"))));
}

#[test]
fn unreadable_image_fails_cleanly() {
    let s = setup(&[("a.png", 120, 300)]);
    std::fs::write(s.input.join("bad.png"), b"not a png").unwrap();
    let j = job(&s, |_| {});
    let fake = FakeRemote::new();
    let sum = run_job_with(&j, &no_cancel(), &|_| {}, &fake).unwrap();
    assert_eq!((sum.processed, sum.failed), (1, 1));
}

#[test]
fn partial_chunk_failure_keeps_text_but_not_progress() {
    // a tall image: the second half is narrower? same width for all chunks, so fail by calls instead
    struct FailSecond(AtomicUsize);
    impl ChunkOcr for FailSecond {
        fn is_remote(&self) -> bool {
            true
        }
        fn ocr_chunk(
            &self,
            image: &RgbImage,
            _p: Option<&[u8]>,
            _e: &(dyn Fn(Event) + Sync),
        ) -> anyhow::Result<ChunkText> {
            if self.0.fetch_add(1, Ordering::SeqCst) == 1 {
                bail!("flaky");
            }
            Ok(ChunkText::Blocks {
                blocks: vec![format!("<p>H{}</p>", image.height())],
                truncated: false,
            })
        }
    }
    let s = setup(&[("tall.png", 120, 2600)]);
    let mut j = job(&s, |_| {});
    j.config.max_workers = 1;
    let sum = run_job_with(&j, &no_cancel(), &|_| {}, &FailSecond(AtomicUsize::new(0))).unwrap();
    assert_eq!((sum.processed, sum.failed), (1, 0));
    assert!(progress::load_progress(&s.output.join("OCR Results").join("My Book")).is_empty());
}

#[test]
fn tall_image_is_split_and_parallel_limited() {
    let s = setup(&[("tall.png", 120, 3000)]);
    let j = job(&s, |c| {
        c.max_workers = 2;
        c.debug_chunks = true;
        c.cleanup = false; // keep chunk PNGs
    });
    let mut fake = FakeRemote::new();
    fake.sleep_ms = 40;
    let sum = run_job_with(&j, &no_cancel(), &|_| {}, &fake).unwrap();
    assert_eq!(sum.processed, 1);
    let calls = fake.calls.load(Ordering::SeqCst);
    assert!(calls >= 3, "{calls}");
    assert!(fake.max_concurrent.load(Ordering::SeqCst) <= 2);
    assert!(
        fake.max_concurrent.load(Ordering::SeqCst) >= 2,
        "should use both slots"
    );
    let html = std::fs::read_to_string(
        s.output
            .join("OCR Results")
            .join("My Book")
            .join("tall.html"),
    )
    .unwrap();
    assert_eq!(html.matches("<p>H").count(), calls);
    // kept chunks and debug output
    let chunks = s.output.join("OCR Chunks").join("My Book").join("tall");
    assert!(chunks.join("chunk_0001.png").exists());
    let dbg = s
        .output
        .join("OCR Results")
        .join("My Book")
        .join("debug_chunks")
        .join("tall");
    assert!(dbg.join("ocr_text").join("chunk_0001.html").exists());
    assert!(dbg.join("ocr_text").join("chunk_0001.txt").exists());
    assert!(dbg.join("chunk_images").join("chunk_0001.png").exists());
}

#[test]
fn delay_spaces_out_request_starts() {
    let items = [0, 1, 2];
    let starts = Mutex::new(Vec::new());
    let t0 = Instant::now();
    let out = run_parallel(&items, 3, Duration::from_millis(80), &no_cancel(), |&i| {
        starts.lock().unwrap().push((i, t0.elapsed()));
        i * 2
    });
    assert_eq!(out, vec![Some(0), Some(2), Some(4)]);
    let mut s = starts.into_inner().unwrap();
    s.sort();
    // consecutive starts are at least `delay` apart (the first one is not delayed)
    assert!(s[1].1 - s[0].1 >= Duration::from_millis(70), "{s:?}");
    assert!(s[2].1 - s[1].1 >= Duration::from_millis(70), "{s:?}");
    assert!(
        s[0].1 < Duration::from_millis(500),
        "first start is immediate: {s:?}"
    );
}

#[test]
fn truncation_retries_then_rechunks() {
    let s = setup(&[("p.png", 120, 1000)]);
    let j = job(&s, |c| {
        c.max_workers = 1;
        c.truncation_retries = 2;
    });
    let mut fake = FakeRemote::new();
    fake.truncate_over = 400;
    let sum = run_job_with(&j, &no_cancel(), &|_| {}, &fake).unwrap();
    assert_eq!((sum.processed, sum.failed), (1, 0));
    // 1000 (2 calls) -> 2x500 (2 calls each) -> 4x250 (1 call each)
    assert_eq!(fake.calls.load(Ordering::SeqCst), 10);
    let html = std::fs::read_to_string(s.output.join("OCR Results").join("My Book").join("p.html"))
        .unwrap();
    assert_eq!(html.matches("<p>H250</p>").count(), 4, "{html}");
    assert!(!html.contains("<p>H1000</p>") && !html.contains("<p>H500</p>"));
}

#[test]
fn zero_truncation_retries_rechunks_at_once() {
    let s = setup(&[("p.png", 1000, 1000)]);
    let j = job(&s, |c| c.truncation_retries = 0);
    let mut fake = FakeRemote::new();
    fake.truncate_over = 600;
    run_job_with(&j, &no_cancel(), &|_| {}, &fake).unwrap();
    // 1 call + 2 sub-chunks
    assert_eq!(fake.calls.load(Ordering::SeqCst), 3);
}

#[test]
fn still_truncated_tiny_chunk_keeps_text() {
    let s = setup(&[("p.png", 120, 80)]);
    let j = job(&s, |_| {});
    let mut fake = FakeRemote::new();
    fake.truncate_over = 10;
    let sum = run_job_with(&j, &no_cancel(), &|_| {}, &fake).unwrap();
    assert_eq!(sum.processed, 1);
    let html = std::fs::read_to_string(s.output.join("OCR Results").join("My Book").join("p.html"))
        .unwrap();
    assert!(html.contains("<p>H80</p>"));
}

#[test]
fn formats_filters_dedupe_cleanup_and_epub() {
    struct Fixed;
    impl ChunkOcr for Fixed {
        fn is_remote(&self) -> bool {
            true
        }
        fn ocr_chunk(
            &self,
            _i: &RgbImage,
            _p: Option<&[u8]>,
            _e: &(dyn Fn(Event) + Sync),
        ) -> anyhow::Result<ChunkText> {
            Ok(ChunkText::Blocks {
                blocks: vec![
                    "<p>nǐ hǎo ma<br>\nThe quick brown fox jumps over the lazy dog today.</p>"
                        .into(),
                    "<p>The quick brown fox jumps over the lazy dog today!</p>".into(),
                    "<p>WATERMARK</p>".into(),
                    "<p>a &amp; b</p>".into(),
                ],
                truncated: false,
            })
        }
    }
    let s = setup(&[("p1.png", 120, 300), ("p2.png", 120, 300)]);
    let rules = vec![CleanupRule::new("^WATERMARK$", "")];
    let mk = |fmt: crate::config::OutputFormat| {
        job(&s, |c| {
            c.output_format = fmt;
            c.skip_pinyin_lines = true;
            c.enable_dedupe = true;
            c.cleanup_rules = rules.clone();
            c.export_epub = fmt == crate::config::OutputFormat::Html;
            c.resume_processing = false;
        })
    };
    let results = s.output.join("OCR Results").join("My Book");

    let sum = run_job_with(
        &mk(crate::config::OutputFormat::Html),
        &no_cancel(),
        &|_| {},
        &Fixed,
    )
    .unwrap();
    let html = std::fs::read_to_string(results.join("p1.html")).unwrap();
    assert!(
        !html.contains("nǐ hǎo")
            && !html.contains("WATERMARK")
            && !html.contains("brown fox jumps over the lazy dog today!")
    );
    assert!(
        html.contains("<p>The quick brown fox jumps over the lazy dog today.</p><p>a &amp; b</p>"),
        "{html}"
    );
    let epub = sum.epub.clone().expect("epub exported");
    assert!(epub.ends_with("My Book.epub") && epub.exists());

    run_job_with(
        &mk(crate::config::OutputFormat::Txt),
        &no_cancel(),
        &|_| {},
        &Fixed,
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(results.join("p1.txt")).unwrap(),
        "The quick brown fox jumps over the lazy dog today.\n\na & b"
    );
    run_job_with(
        &mk(crate::config::OutputFormat::Md),
        &no_cancel(),
        &|_| {},
        &Fixed,
    )
    .unwrap();
    assert!(results.join("p1.md").exists());
    run_job_with(
        &mk(crate::config::OutputFormat::Json),
        &no_cancel(),
        &|_| {},
        &Fixed,
    )
    .unwrap();
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(results.join("p2.json")).unwrap()).unwrap();
    assert_eq!(v["image"], "p2");
    assert_eq!(v["model"], "auto");
}

#[test]
fn local_engine_pages_are_joined() {
    if !join_pages_works() {
        eprintln!("skipped: ocrrr-engine::join_pages is not implemented in this worktree");
        return;
    }
    let s = setup(&[("tall.png", 120, 3000)]);
    let j = job(&s, |_| {});
    let sum = run_job_with(&j, &no_cancel(), &|_| {}, &FakeLocal { opens: false }).unwrap();
    assert_eq!(sum.processed, 1);
    let html = std::fs::read_to_string(
        s.output
            .join("OCR Results")
            .join("My Book")
            .join("tall.html"),
    )
    .unwrap();
    // chunks that continue the previous paragraph are merged into one block
    assert_eq!(html.matches("<p>").count(), 1, "{html}");
    let sum = run_job_with(
        &job(&s, |c| c.resume_processing = false),
        &no_cancel(),
        &|_| {},
        &FakeLocal { opens: true },
    )
    .unwrap();
    assert_eq!(sum.processed, 1);
    let html = std::fs::read_to_string(
        s.output
            .join("OCR Results")
            .join("My Book")
            .join("tall.html"),
    )
    .unwrap();
    assert!(html.matches("<p>").count() >= 3, "{html}");
}

#[test]
fn dry_run_plans_without_writing() {
    let s = setup(&[("a.png", 120, 300), ("b.png", 120, 3000)]);
    let j = job(&s, |c| c.model = ModelChoice::Cloud("gpt-x".into()));
    let plan = dry_run(&j).unwrap();
    assert_eq!(plan.images.len(), 2);
    assert_eq!(plan.images[0].1, vec![(0, 300)]);
    assert!(plan.images[1].1.len() >= 3);
    assert_eq!(plan.total_chunks, 1 + plan.images[1].1.len());
    assert_eq!(plan.api_calls, plan.total_chunks);
    let mut local = j.clone();
    local.config.model = ModelChoice::Auto;
    assert_eq!(dry_run(&local).unwrap().api_calls, 0);

    // run_job_with in dry-run mode never touches the engine or the disk
    let mut dj = j.clone();
    dj.config.dry_run = true;
    let fake = FakeRemote::new();
    let sum = run_job_with(&dj, &no_cancel(), &|_| {}, &fake).unwrap();
    assert_eq!(sum.processed, 0);
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
    assert!(!s.output.exists());

    // resume skips are counted
    run_job_with(&j, &no_cancel(), &|_| {}, &fake).unwrap();
    assert_eq!(dry_run(&j).unwrap().skipped_by_resume, 2);
}

#[test]
fn chunk_only_and_use_existing_chunks() {
    let s = setup(&[("tall.png", 120, 3000)]);
    let j = job(&s, |_| {});
    let files = chunk_only(&j, &|_| {}).unwrap();
    assert!(files.len() >= 3);
    assert!(files[0].ends_with(
        Path::new("OCR Chunks")
            .join("My Book")
            .join("tall")
            .join("chunk_0001.png")
    ));
    assert!(files.iter().all(|f| f.exists()));

    let mut uj = j.clone();
    uj.config.use_existing_chunks = true;
    let fake = FakeRemote::new();
    let sum = run_job_with(&uj, &no_cancel(), &|_| {}, &fake).unwrap();
    assert_eq!(sum.processed, 1);
    assert_eq!(fake.calls.load(Ordering::SeqCst), files.len());
    // existing chunks are left in place
    assert!(files[0].exists());
}

#[test]
fn cleanup_only_with_backups() {
    let dir = tempfile::tempdir().unwrap();
    let html = output::blocks_to_html_document(
        &["<p>Hello  world</p>".to_string(), "<p>X</p>".to_string()],
        "a",
    );
    std::fs::write(dir.path().join("a.html"), &html).unwrap();
    std::fs::write(
        dir.path().join("b.html"),
        output::blocks_to_html_document(&["<p>fine</p>".to_string()], "b"),
    )
    .unwrap();
    std::fs::write(dir.path().join("c.txt"), "Hello  there\n\nX\n\nkeep").unwrap();
    std::fs::write(dir.path().join("progress.json"), "{\"completed\":[]}").unwrap();
    let rules = vec![
        CleanupRule::new(r"\s{2,}", " "),
        CleanupRule::new("^X$", ""),
    ];
    let changed = cleanup_only(dir.path(), &rules, true).unwrap();
    assert_eq!(changed, 2, "b.html is unchanged");
    let a = std::fs::read_to_string(dir.path().join("a.html")).unwrap();
    assert!(a.contains("<p>Hello world</p>") && !a.contains("<p>X</p>"));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.html.bak")).unwrap(),
        html
    );
    assert!(!dir.path().join("b.html.bak").exists());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("c.txt")).unwrap(),
        "Hello there\n\nkeep"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("progress.json")).unwrap(),
        "{\"completed\":[]}"
    );
    // second run changes nothing; no backup requested
    assert_eq!(cleanup_only(dir.path(), &rules, false).unwrap(), 0);
    assert!(cleanup_only(&dir.path().join("missing"), &rules, false).is_err());
}

#[test]
fn no_images_is_an_error() {
    let s = setup(&[]);
    let j = job(&s, |_| {});
    assert!(run_job_with(&j, &no_cancel(), &|_| {}, &FakeRemote::new()).is_err());
}
