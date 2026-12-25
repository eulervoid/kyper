//! Switches of the rules that a run may set in its environment, as `on` or `off`.

use bevy::prelude::*;

/// What the environment `variable` sets a switch to; `None`, with a warning if it says
/// something else, leaves the switch as it is.
pub(crate) fn switch_from_env<S>(variable: &str, on: S, off: S) -> Option<S> {
    let value = std::env::var(variable).ok()?;
    let switch = parse_switch(&value, on, off);
    if switch.is_none() {
        warn!("{variable}: neither on nor off: {value:?}");
    }
    switch
}

fn parse_switch<S>(name: &str, on: S, off: S) -> Option<S> {
    match name {
        "on" => Some(on),
        "off" => Some(off),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_reads_on_and_off() {
        let parse = |name| parse_switch(name, true, false);
        assert_eq!(parse("on"), Some(true));
        assert_eq!(parse("off"), Some(false));
        assert_eq!(parse("1"), None);
    }
}
