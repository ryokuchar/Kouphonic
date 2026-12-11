#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// The library runs the private UI fixtures. Binary tests exercise the
// startup policy without recompiling those fixtures under a second crate.
#[cfg(not(test))]
mod ui;
mod startup_diagnostics;
#[cfg(all(windows, not(test)))]
#[path = "../dev/verification/evaluation_import.rs"]
mod evaluation_import;
#[cfg(not(test))]
fn main() {
    let options = LaunchOptions::parse(std::env::args_os());
    let installation_check = options.installation_check;
    // Storage ownership precedes every interactive window/worker. A competing
    // launcher only requests activation; broker discovery never grants a lock.
    #[cfg(windows)]
    let ownership = if installation_check { None } else {
        match interactive_admission() {
            Ok(Some(owner)) => Some(owner),
            Ok(None) => return,
            Err(error) => { startup_diagnostics::stderr(format_args!("Kouphonic: {error}")); kouphonic::window::show_startup_error(&error.to_string()); std::process::exit(2); }
        }
    };
    // Original main, before any UI/COM/application worker or native codec work.
    #[cfg(windows)]
    unsafe {
        kouphonic::playback::runtime::initialize();
    }
    #[cfg(windows)]
    if installation_check && options.evaluation_import_check {
        if let Err(error) = evaluation_import::run() {
            startup_diagnostics::stderr(format_args!("Kouphonic evaluation import: {error}"));
            std::process::exit(2);
        }
        return;
    }
    // Portable preparation snapshots that original admission; it never loads again.
    #[cfg(all(windows, feature = "portable"))]
    let _installation = match kouphonic::portable::prepare() {
        Ok(installation) => {
            if installation_check {
                match installation.report() {
                    Ok(report) => {
                        println!("{report}");
                        return;
                    }
                    Err(error) => {
                        startup_diagnostics::stderr(format_args!("Kouphonic: {error}"));
                        std::process::exit(2);
                    }
                }
            }
            installation
        }
        Err(error) => {
            startup_diagnostics::stderr(format_args!("Kouphonic: {error}"));
            if !installation_check {
                kouphonic::portable::show_startup_error(&error);
            }
            std::process::exit(2);
        }
    };
    #[cfg(not(all(windows, feature = "portable")))]
    if installation_check {
        startup_diagnostics::stderr(format_args!("Kouphonic: --check-installation requires an opt-in portable build."));
        std::process::exit(2);
    }
    #[cfg(not(windows))]
    if options.request_foreground {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr().lock(),
            "Kouphonic foreground: unsupported"
        );
    }
    let code = run_ui_with_fallback(
        || {
            #[cfg(windows)]
            {
                let (paths, guard) = ownership.as_ref().expect("interactive ownership");
                ui::lifecycle_run_owned(options.foreground_request(true), paths.clone(), guard.clone())
            }
            #[cfg(not(windows))]
            ui::run(options.foreground_request(false))
        },
        native_ui_fallback(
            cfg!(windows),
            cfg!(feature = "portable"),
            cfg!(debug_assertions),
            installation_check,
        ),
        |error| should_present_ui_failure(cfg!(feature = "portable"), error.as_ref()),
        |error| {
            use std::io::Write;
            writeln!(std::io::stderr().lock(), "Kouphonic: {error}")
        },
        |message| {
            #[cfg(windows)]
            kouphonic::window::show_startup_error(message);
            #[cfg(not(windows))]
            let _ = message;
        },
    );
    if code != 0 {
        std::process::exit(code);
    }
}

#[cfg(all(windows, not(test)))]
fn interactive_admission() -> std::io::Result<Option<(kouphonic::storage::AppPaths, std::sync::Arc<kouphonic::ownership::InstallationGuard>)>> {
    let executable = std::env::current_exe()?;
    let paths = kouphonic::storage::AppPaths::from_executable(&executable)?;
    match kouphonic::ownership::InstallationGuard::acquire(&paths) {
        Ok(guard) => Ok(Some((paths, std::sync::Arc::new(guard)))),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            kouphonic::activation::request(&executable)?;
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

#[derive(Default)]
struct LaunchOptions {
    installation_check: bool,
    evaluation_import_check: bool,
    request_foreground: bool,
}
impl LaunchOptions {
    fn parse(arguments: impl IntoIterator<Item = std::ffi::OsString>) -> Self {
        let mut options = Self::default();
        for argument in arguments {
            options.installation_check |= argument == "--check-installation";
            options.evaluation_import_check |= argument == "--check-evaluation-import";
            options.request_foreground |= argument == "--request-foreground";
        }
        options
    }

    fn foreground_request(&self, windows: bool) -> bool {
        windows && self.request_foreground && !self.installation_check
    }
}

// This message deliberately contains no error text, paths, tags or native detail.
const UI_FAILURE_NOTICE: &str = "Kouphonic could not open or finish its window.\n\nRestart Kouphonic. If this happens again, launch Kouphonic from a terminal with standard error redirected and keep the error output for troubleshooting.";

fn should_present_ui_failure(portable: bool, error: &(dyn std::error::Error + 'static)) -> bool {
    portable || kouphonic::ui_lifetime::is_initialization_failure(error)
}

fn native_ui_fallback(
    windows: bool,
    portable: bool,
    debug_assertions: bool,
    installation_check: bool,
) -> bool {
    windows && !installation_check && (portable || !debug_assertions)
}

fn run_ui_with_fallback<E: std::fmt::Display>(
    run: impl FnOnce() -> Result<(), E>,
    native_visible: bool,
    should_present: impl FnOnce(&E) -> bool,
    emit: impl FnOnce(&E) -> std::io::Result<()>,
    present: impl FnOnce(&'static str),
) -> i32 {
    // Run returns only after its own cleanup/unwind. Never create a Slint error
    // window or rerun initialization from this terminal fallback.
    match run() {
        Ok(()) => 0,
        Err(error) => {
            // A broken/absent stderr must not prevent the visible fallback or
            // replace the established UI failure exit code with a print panic.
            let _ = emit(&error);
            if native_visible && should_present(&error) {
                present(UI_FAILURE_NOTICE);
            }
            1
        }
    }
}

#[cfg(test)]
mod startup_fallback_tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    #[test]
    fn foreground_launch_cli_defaults_and_exact_os_arguments() {
        let parse = |args: &[&str]| LaunchOptions::parse(args.iter().map(std::ffi::OsString::from));
        assert!(!parse(&["Kouphonic"]).foreground_request(true));
        assert!(!parse(&["--request-foreground-extra", "--unknown"]).foreground_request(true));
        assert!(parse(&["--request-foreground", "--request-foreground"]).foreground_request(true));
        assert!(!parse(&["--request-foreground"]).foreground_request(false));
    }

    #[test]
    fn foreground_launch_check_installation_precedes_request_in_both_orders() {
        for args in [
            ["--check-installation", "--request-foreground"],
            ["--request-foreground", "--check-installation"],
        ] {
            let options = LaunchOptions::parse(args.map(std::ffi::OsString::from));
            assert!(options.installation_check);
            assert!(!options.foreground_request(true));
            assert!(!options.foreground_request(false));
        }
    }

    #[test]
    fn startup_fallback_policy_preserves_cli_console_and_portable_choices() {
        for windows in [false, true] {
            for portable in [false, true] {
                for debug in [false, true] {
                    assert!(!native_ui_fallback(windows, portable, debug, true));
                }
            }
        }
        assert!(native_ui_fallback(true, false, false, false));
        assert!(!native_ui_fallback(true, false, true, false));
        assert!(native_ui_fallback(true, true, false, false));
        assert!(native_ui_fallback(true, true, true, false));
        assert!(!native_ui_fallback(false, true, false, false));
    }

    #[test]
    fn startup_fallback_success_has_zero_reports_and_exit_zero() {
        let code = run_ui_with_fallback(
            || Ok::<(), &str>(()),
            true,
            |_| true,
            |_| panic!("Successful UI must not emit an error"),
            |_| panic!("Successful UI must not show a dialog"),
        );
        assert_eq!(code, 0);
    }

    #[test]
    fn startup_fallback_failure_reports_once_without_dialog_path_disclosure() {
        let detail = "Sentinel private path C:\\HiddenFixture\\track.wav";
        let log = RefCell::new(String::new());
        let notices = RefCell::new(Vec::new());
        let code = run_ui_with_fallback(
            || Err::<(), _>(detail),
            true,
            |_| true,
            |error| {
                *log.borrow_mut() = error.to_string();
                Ok(())
            },
            |message| notices.borrow_mut().push(message),
        );
        assert_eq!(code, 1);
        assert_eq!(log.borrow().as_str(), detail);
        assert_eq!(notices.borrow().as_slice(), &[UI_FAILURE_NOTICE]);
        assert!(!notices.borrow()[0].contains("HiddenFixture"));
        assert!(!notices.borrow()[0].contains("track.wav"));
    }

    #[test]
    fn startup_fallback_stderr_failure_still_presents_once_and_exits_one() {
        let count = Cell::new(0);
        let code = run_ui_with_fallback(
            || Err::<(), _>("Generated backend failure"),
            true,
            |_| true,
            |_| Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe)),
            |_| count.set(count.get() + 1),
        );
        assert_eq!(code, 1);
        assert_eq!(count.get(), 1);
    }

    #[test]
    fn startup_fallback_noninteractive_failure_keeps_stderr_and_exit_one() {
        let emitted = Cell::new(0);
        let code = run_ui_with_fallback(
            || Err::<(), _>("Generated window failure"),
            false,
            |_| true,
            |_| {
                emitted.set(emitted.get() + 1);
                Ok(())
            },
            |_| panic!("Headless/console policy must not present a dialog"),
        );
        assert_eq!(code, 1);
        assert_eq!(emitted.get(), 1);
    }

    #[test]
    fn startup_fallback_ordinary_late_failure_keeps_stderr_without_another_dialog() {
        for portable in [false, true] {
            let emitted = Cell::new(0);
            let presented = Cell::new(0);
            let code = run_ui_with_fallback(
                || Err::<(), _>(std::io::Error::other("later cleanup failure")),
                native_ui_fallback(true, portable, false, false),
                |error| should_present_ui_failure(portable, error),
                |_| {
                    emitted.set(emitted.get() + 1);
                    Ok(())
                },
                |message| {
                    assert_eq!(message, UI_FAILURE_NOTICE);
                    presented.set(presented.get() + 1);
                },
            );
            assert_eq!(code, 1);
            assert_eq!(emitted.get(), 1);
            assert_eq!(presented.get(), usize::from(portable));
        }
    }

    #[test]
    fn startup_fallback_runs_after_owned_scope_cleanup() {
        struct Owner(Rc<Cell<bool>>);
        impl Drop for Owner {
            fn drop(&mut self) {
                self.0.set(true);
            }
        }
        let dropped = Rc::new(Cell::new(false));
        let owned = dropped.clone();
        let code = run_ui_with_fallback(
            || {
                let _owner = Owner(owned);
                Err::<(), _>("Generated init failure")
            },
            true,
            |_| true,
            |_| {
                assert!(dropped.get());
                Ok(())
            },
            |_| assert!(dropped.get()),
        );
        assert_eq!(code, 1);
        assert!(dropped.get());
    }
}
