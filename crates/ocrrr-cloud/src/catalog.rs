//! The cloud model catalog (port of `model_options.py`, plus `google-cloud-vision`).

/// Every cloud/server model id offered in the model dropdown, in order.
pub fn cloud_models() -> &'static [&'static str] {
    todo!("cloud_models")
}

/// True for ids served by a cloud/server provider (catalog entries and recognisable prefixes such
/// as `gpt-`, `gemini-`, `claude-`, `grok-`, `o3`, `lmstudio/`, `ollama/`, `google-cloud-vision`).
pub fn is_cloud_model(model: &str) -> bool {
    let _ = model;
    todo!("is_cloud_model")
}
