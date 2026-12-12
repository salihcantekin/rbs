//! Same-network pairing with a 6-digit share number (ADR-0203 decision 1): discovery
//! messages, the SPAKE2 run and the guess limits, all sans-IO. The sockets live on the
//! adapter's owner thread, and only while a number is shown (P13).

pub mod discovery;
pub mod pake;

/// Failed runs after which a share number is retired and a new one is shown.
pub const RETIRE_AFTER: u32 = 3;
/// Failed runs in all after which the share stops (`guest_pairing_attacked`).
pub const STOP_AFTER: u32 = 10;
/// Runs the host makes for one typed number.
pub const HOST_RUNS: u32 = 3;

/// What the share does after a run that did not succeed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterFailure {
    /// Keep the number and answer the next run.
    Keep,
    /// Show a new number (and a new announcement id).
    NewNumber,
    /// Stop the share: too many failed runs.
    Stop,
}

/// The share's count of failed runs, for its number and in all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attempts {
    this_number: u32,
    total: u32,
}

impl Attempts {
    /// Counts a failed run (a wrong MAC, an abort or a timeout).
    pub fn failed(&mut self) -> AfterFailure {
        self.this_number += 1;
        self.total += 1;
        if self.total >= STOP_AFTER {
            AfterFailure::Stop
        } else if self.this_number >= RETIRE_AFTER {
            self.this_number = 0;
            AfterFailure::NewNumber
        } else {
            AfterFailure::Keep
        }
    }

    /// Failed runs in all.
    pub fn total(&self) -> u32 {
        self.total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_failures_retire_a_number_and_ten_stop_the_share() {
        let mut a = Attempts::default();
        let got: Vec<_> = (0..10).map(|_| a.failed()).collect();
        use AfterFailure::*;
        assert_eq!(
            got,
            [
                Keep, Keep, NewNumber, Keep, Keep, NewNumber, Keep, Keep, NewNumber, Stop
            ]
        );
        assert_eq!(a.total(), 10);
    }
}
