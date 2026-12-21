//! Binary entrypoint for Phase 1 Spike 1: Embedded SSH Terminal in Rune.

#![forbid(unsafe_code)]

fn main() {
    rune::run(spike_terminal::app_spec());
}
