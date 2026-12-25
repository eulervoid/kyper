//! What the game does with errors that systems and commands return: Bevy's own fallback handler
//! panics, which would end a match over a sound that doesn't play. The binaries set
//! [`log_and_go_on`] instead; tests keep Bevy's, so that they fail on such errors.

use std::{
    collections::HashMap,
    panic::resume_unwind,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

use bevy::ecs::error::{BevyError, ErrorContext, Severity, match_severity};
use bevy::log::warn;

/// How long errors of the same system or command are only counted after one was logged.
const LOG_INTERVAL: Duration = Duration::from_secs(10);

/// Logs the error and goes on, for `App::set_error_handler`. Panics arrive here too, and go on
/// as panics.
pub fn log_and_go_on(mut error: BevyError, context: ErrorContext) {
    if let Some(payload) = error.take_payload() {
        resume_unwind(payload);
    }
    static LOGGED: LazyLock<Mutex<LoggedErrors>> = LazyLock::new(Mutex::default);
    let source = format!("{} `{}`", context.kind(), context.name());
    let skipped = LOGGED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .log(&source, Instant::now());
    let Some(skipped) = skipped else {
        return;
    };
    if skipped > 0 {
        warn!("{skipped} more errors in {source} since the last one logged");
    }
    // An error without a severity counts as `Panic`.
    let severity = error.severity().min(Severity::Error);
    match_severity(error.with_severity(severity), context);
}

/// The errors logged so far, by what they came from: one that comes back every frame must not
/// flood the log.
#[derive(Default)]
struct LoggedErrors(HashMap<String, LastLogged>);

struct LastLogged {
    at: Instant,
    skipped_since: u32,
}

impl LoggedErrors {
    /// Whether to log an error from `source` now: if so, how many were skipped since the last.
    fn log(&mut self, source: &str, now: Instant) -> Option<u32> {
        if let Some(last) = self.0.get_mut(source)
            && now.duration_since(last.at) < LOG_INTERVAL
        {
            last.skipped_since += 1;
            return None;
        }
        let logged = LastLogged {
            at: now,
            skipped_since: 0,
        };
        let last = self.0.insert(source.to_string(), logged);
        Some(last.map_or(0, |last| last.skipped_since))
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;

    use super::*;

    #[derive(Resource)]
    struct Missing;

    #[derive(Resource, Default)]
    struct Runs(u32);

    fn app() -> App {
        let mut app = App::new();
        app.set_error_handler(log_and_go_on).init_resource::<Runs>();
        app
    }

    #[test]
    fn the_app_goes_on_after_errors() {
        let mut app = app();
        app.add_systems(
            Update,
            (
                || -> Result { Err("fails every frame".into()) },
                |_: Res<Missing>| {},
                |mut commands: Commands| {
                    let gone = commands.spawn_empty().id();
                    commands.entity(gone).despawn();
                    commands.entity(gone).insert(Name::new("too late"));
                },
                |mut runs: ResMut<Runs>| runs.0 += 1,
            )
                .chain(),
        );
        app.update();
        app.update();
        assert_eq!(app.world().resource::<Runs>().0, 2);
    }

    #[test]
    #[should_panic(expected = "a real panic")]
    fn panics_go_on_as_panics() {
        let mut app = app();
        app.add_systems(Update, || panic!("a real panic"));
        app.update();
    }

    #[test]
    fn an_error_that_comes_back_is_logged_once_per_interval() {
        let mut logged = LoggedErrors::default();
        let start = Instant::now();
        assert_eq!(logged.log("a", start), Some(0));
        assert_eq!(logged.log("a", start + LOG_INTERVAL / 3), None);
        assert_eq!(logged.log("b", start + LOG_INTERVAL / 3), Some(0));
        assert_eq!(logged.log("a", start + LOG_INTERVAL / 2), None);
        assert_eq!(logged.log("a", start + LOG_INTERVAL), Some(2));
        assert_eq!(logged.log("a", start + LOG_INTERVAL * 2), Some(0));
    }
}
