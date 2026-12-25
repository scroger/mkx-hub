//! Shared by the UI and background workers. Only the launcher selects a language.
use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set_english(value: bool) {
    ENGLISH.store(value, Ordering::Relaxed);
}

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// Select at the point where a message is created. Both format strings are
/// checked by Rust and only the selected branch evaluates its arguments.
#[macro_export]
macro_rules! tr {
    ($ru:literal, $en:literal $(,)?) => {
        if $crate::english() { $en } else { $ru }
    };
    (format, $ru:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::english() {
            format!($en $(, $arg)*)
        } else {
            format!($ru $(, $arg)*)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workers_use_the_current_language() {
        let name = "Китана";
        set_english(true);
        assert_eq!(
            std::thread::spawn(move || {
                tr!(format, "Игрок {name} · {}", "Player {name} · {}", 2)
            })
            .join()
            .unwrap(),
            "Player Китана · 2"
        );
        set_english(false);
        assert_eq!(tr!("Победа", "Win"), "Победа");
    }
}
