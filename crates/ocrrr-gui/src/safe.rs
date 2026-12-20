//! Calls into the other crates that must never take the window down.
//!
//! While the sibling crates were stubs (`todo!()`), every call could panic. The same guard also
//! protects the UI from a bug in a model/engine crate: the panic becomes a value.

use std::panic::{catch_unwind, AssertUnwindSafe};

/// Text of a caught panic payload.
pub fn panic_text(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// Run `f`, turning a panic into `None`.
pub fn safe<T>(f: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(f)).ok()
}

/// Run `f`, turning a panic into `Err(message)`.
pub fn safe_result<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).map_err(panic_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_panics() {
        assert_eq!(safe(|| 3), Some(3));
        assert_eq!(safe(|| -> i32 { panic!("boom") }), None);
        let err = safe_result(|| -> i32 { panic!("boom {}", 7) }).unwrap_err();
        assert!(err.contains("boom 7"));
    }
}
