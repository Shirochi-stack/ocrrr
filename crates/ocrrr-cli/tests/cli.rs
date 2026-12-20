use assert_cmd::Command;
use predicates::prelude::*;

fn ocrrr() -> Command {
    Command::cargo_bin("ocrrr-cli").unwrap()
}

#[test]
fn version_prints_name_and_version() {
    ocrrr()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::starts_with("ocrrr-cli "));
}

#[test]
fn help_lists_every_flag() {
    let out = ocrrr()
        .arg("--help")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&out);
    for flag in [
        "--model",
        "--api-key",
        "--base-url",
        "--credentials",
        "--batch-size",
        "--api-call-delay",
        "--temperature",
        "--max-output-tokens",
        "--no-streaming",
        "--format",
        "--prompt",
        "--user-prompt",
        "--chunks-only",
        "--use-chunks",
        "--dry-run",
        "--no-resume",
        "--epub",
        "--replace",
        "--cleanup-only",
        "--backup",
        "--skip-pinyin",
        "--skip-romanization",
        "--cut-dedupe",
        "--thinking",
        "--truncation-retries",
        "--output-dir",
        "--job-name",
        "--lang",
        "--no-detector",
        "--list-models",
        "--install-model",
        "--models-dir",
        "--detect-language",
        "--json-events",
        "--quiet",
        "--verbose",
        "--cleanup-file",
        "--lmstudio-url",
        "--ollama-url",
        "OCRRR_API_KEY",
        "EXIT STATUS",
        "EXAMPLES",
    ] {
        assert!(text.contains(flag), "help is missing {flag}");
    }
}

#[test]
fn bad_language_is_a_usage_error() {
    ocrrr().args(["x", "--lang", "klingon"]).assert().code(2);
}

#[test]
fn no_input_is_a_usage_error() {
    ocrrr()
        .assert()
        .code(2)
        .stderr(predicate::str::contains("no input"));
}
