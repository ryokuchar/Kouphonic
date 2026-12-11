//! UI startup failure classification and original-owner retirement.
use slint::{ComponentHandle, PlatformError, Timer};

#[derive(Debug)]
struct UiInitializationError(Box<dyn std::error::Error>);
impl std::fmt::Display for UiInitializationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}
impl std::error::Error for UiInitializationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.0.as_ref())
    }
}
/// Mark a failed UI startup step so the caller can choose its fallback.
pub fn initialize<T, E: std::error::Error + 'static>(
    result: Result<T, E>,
) -> Result<T, Box<dyn std::error::Error>> {
    result.map_err(|error| {
        Box::new(UiInitializationError(Box::new(error))) as Box<dyn std::error::Error>
    })
}
/// Check the startup marker without inspecting or disclosing error text.
pub fn is_initialization_failure(error: &(dyn std::error::Error + 'static)) -> bool {
    error.is::<UiInitializationError>()
}

/// UI thread only. A visible Slint window retains its component and callbacks.
/// Record a hide failure but still release the poll callback/component handles;
/// callers must report this result after their original Application join/error
/// checks. This neither requests nor fabricates worker/output completion.
pub fn retire<V: ComponentHandle>(view: V, poll: Timer) -> Result<(), PlatformError> {
    poll.stop();
    let hidden = view.hide();
    drop(poll);
    drop(view);
    hidden
}
