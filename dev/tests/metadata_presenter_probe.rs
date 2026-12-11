//! GPL-3.0-only. Injected into copied presenters only; counts executed Rust work.
use std::cell::Cell;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub formats: usize,
    pub decimals: usize,
    pub shared_strings: usize,
    pub setters: usize,
    pub models: usize,
}
thread_local! { static COUNTS: Cell<Counts> = const { Cell::new(Counts { formats: 0, decimals: 0, shared_strings: 0, setters: 0, models: 0 }) }; }
pub fn reset() {
    COUNTS.with(|c| c.set(Counts::default()));
}
pub fn counts() -> Counts {
    COUNTS.with(Cell::get)
}
pub fn format() {
    COUNTS.with(|c| {
        let mut n = c.get();
        n.formats += 1;
        c.set(n);
    });
}
pub fn setter(name: &str, call: impl FnOnce()) {
    COUNTS.with(|c| {
        let mut n = c.get();
        n.setters += 1;
        n.models += usize::from(matches!(name, "source_rows" | "metadata_rows"));
        c.set(n);
    });
    call();
}
pub trait CountInto: Sized {
    fn s8_into<T>(self) -> T
    where
        Self: Into<T>,
    {
        if std::any::type_name::<T>() == std::any::type_name::<slint::SharedString>() {
            COUNTS.with(|c| {
                let mut n = c.get();
                n.shared_strings += 1;
                c.set(n);
            });
        }
        self.into()
    }
}
impl<T> CountInto for T {}
pub trait CountString: std::fmt::Display {
    fn s8_to_string(&self) -> String {
        COUNTS.with(|c| {
            let mut n = c.get();
            n.decimals += 1;
            c.set(n);
        });
        self.to_string()
    }
}
impl<T: std::fmt::Display + ?Sized> CountString for T {}
