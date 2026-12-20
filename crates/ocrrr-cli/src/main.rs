//! `ocrrr` command line: every flag of the Python `ocr_pipeline.py` CLI, plus local model
//! options (`--model auto|<local key>|hf:<repo>|<cloud id>`, `--lang`, `--list-models`,
//! `--install-model`).

fn main() -> anyhow::Result<()> {
    println!("ocrrr {}", ocrrr_core::VERSION);
    Ok(())
}
