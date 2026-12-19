//! Boot-mode selection and its session/broker argument contract.
//!
//! PID 1, the non-root session child, and the broker communicate test modes
//! through command-line arguments. This module owns both sides of that
//! contract so the processes cannot drift apart.

/// Self-test selection for the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestMode {
    /// Normal desktop (or shell fallback).
    Off,
    /// Scripted desktop self-test: exercise the desktop with synthetic input,
    /// print markers, and power off. Without a framebuffer this falls back to
    /// the M0 shell smoke test.
    Desktop,
    /// Restore-command self-test (`rustyos.test=restore`): run the restore
    /// command under the session sandbox, check the result, and power off.
    Restore,
    /// Off-disk restore-command self-test (`rustyos.test=restore-offdisk`):
    /// restore from `/mnt/backup/rustyos-backups` as uid 1000, check the
    /// result, and power off.
    RestoreOffdisk,
    /// Session-crash recovery test (`rustyos.test=crash`): the session exits
    /// without a power action after handoff; PID 1 must fall back to the
    /// shell self-test and power off.
    Crash,
    /// Session-timeout recovery test (`rustyos.test=timeout`): the session
    /// never signals display handoff; PID 1 must time out, kill it, fall back
    /// to the shell self-test, and power off.
    Timeout,
    /// Broker-disconnect test (`rustyos.test=broker-disconnect`): the broker
    /// exits after the first presented frame; the session must exit with
    /// no-display code 12 and PID 1 falls back to the shell self-test.
    BrokerDisconnect,
    /// Frame-present failure test (`rustyos.test=present-fail`): the broker
    /// rejects every presented frame, so the initial present fails; the
    /// session must exit with no-display code 12 and PID 1 falls back to the
    /// shell self-test.
    PresentFail,
    /// Later frame-present failure test (`rustyos.test=present-fail-after-first`):
    /// the broker accepts frame 1 and rejects later frames, so a present
    /// triggered after the first frame fails; the session must exit with
    /// no-display code 12 and PID 1 falls back to the shell self-test.
    PresentFailAfterFirst,
    /// Clock-triggered later frame-present failure test
    /// (`rustyos.test=present-fail-after-first-clock`): the broker accepts
    /// frame 1 and rejects later frames, no input is sent, and the
    /// minute-rollover clock present fails; the session must exit with
    /// no-display code 12 and PID 1 falls back to the shell self-test.
    PresentFailAfterFirstClock,
}

impl TestMode {
    /// Parse a `rustyos.test=` value; unknown values select `Off`.
    pub fn parse(value: &str) -> Self {
        match value {
            "restore" => Self::Restore,
            "restore-offdisk" => Self::RestoreOffdisk,
            "crash" => Self::Crash,
            "timeout" => Self::Timeout,
            "broker-disconnect" => Self::BrokerDisconnect,
            "present-fail" => Self::PresentFail,
            "present-fail-after-first" => Self::PresentFailAfterFirst,
            "present-fail-after-first-clock" => Self::PresentFailAfterFirstClock,
            "1" | "on" | "true" | "yes" => Self::Desktop,
            _ => Self::Off,
        }
    }

    /// Return the mode passed to the non-root session child.
    pub fn session_mode(self) -> SessionMode {
        match self {
            Self::Off => SessionMode::Desktop,
            Self::Desktop => SessionMode::Test,
            Self::Restore => SessionMode::Restore { offdisk: false },
            Self::RestoreOffdisk => SessionMode::Restore { offdisk: true },
            Self::Crash => SessionMode::Crash,
            Self::Timeout => SessionMode::Timeout,
            Self::BrokerDisconnect
            | Self::PresentFail
            | Self::PresentFailAfterFirst
            | Self::PresentFailAfterFirstClock => SessionMode::BrokerFailure,
        }
    }

    /// Return the failure argument passed to the broker child, if any.
    pub fn broker_fail_mode(self) -> Option<BrokerFailMode> {
        match self {
            Self::BrokerDisconnect => Some(BrokerFailMode::Disconnect),
            Self::PresentFail => Some(BrokerFailMode::PresentFail),
            Self::PresentFailAfterFirst | Self::PresentFailAfterFirstClock => {
                Some(BrokerFailMode::PresentFailAfterFirst)
            }
            _ => None,
        }
    }
}

/// Test-only broker failure behavior.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrokerFailMode {
    /// Exit after acknowledging frame 1.
    Disconnect,
    /// Reject every presented frame.
    PresentFail,
    /// Accept frame 1 and reject later frames.
    PresentFailAfterFirst,
}

impl BrokerFailMode {
    /// Parse a broker failure argument.
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "disconnect" => Self::Disconnect,
            "present-fail" => Self::PresentFail,
            "present-fail-after-first" => Self::PresentFailAfterFirst,
            _ => return None,
        })
    }

    /// Return the broker command-line argument.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disconnect => "disconnect",
            Self::PresentFail => "present-fail",
            Self::PresentFailAfterFirst => "present-fail-after-first",
        }
    }

    /// True when this mode rejects a present after `accepted_frames` frames
    /// were accepted.
    pub fn rejects_present(self, accepted_frames: u64) -> bool {
        match self {
            Self::Disconnect => false,
            Self::PresentFail => true,
            Self::PresentFailAfterFirst => accepted_frames >= 1,
        }
    }
}

/// Mode argument shared by the parent and child sides of `--session`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionMode {
    /// Normal desktop session.
    Desktop,
    /// Scripted desktop self-test.
    Test,
    /// Restore a backup from the local root (`offdisk = false`) or the
    /// off-disk root (`offdisk = true`).
    Restore {
        /// Read from `/mnt/backup/rustyos-backups`.
        offdisk: bool,
    },
    /// Exit after display handoff to test crash recovery.
    Crash,
    /// Hang before display handoff to test timeout recovery.
    Timeout,
    /// Run the normal desktop loop for a broker failure test.
    BrokerFailure,
}

impl SessionMode {
    /// Parse the session mode argument; unknown values return `None`.
    pub fn from_arg(value: &str) -> Option<Self> {
        Some(match value {
            "test" => Self::Test,
            "restore" => Self::Restore { offdisk: false },
            "restore-offdisk" => Self::Restore { offdisk: true },
            "crash" => Self::Crash,
            "timeout" => Self::Timeout,
            "broker-failure" => Self::BrokerFailure,
            "desktop" => Self::Desktop,
            _ => return None,
        })
    }

    /// Return the command-line argument for this session mode.
    pub fn as_arg(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Restore { offdisk: false } => "restore",
            Self::Restore { offdisk: true } => "restore-offdisk",
            Self::Crash => "crash",
            Self::Timeout => "timeout",
            Self::BrokerFailure => "broker-failure",
            Self::Desktop => "desktop",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BootOptions;

    #[test]
    fn test_modes_map_to_session_and_broker_modes() {
        let cases = [
            ("1", TestMode::Desktop, SessionMode::Test, None),
            (
                "restore",
                TestMode::Restore,
                SessionMode::Restore { offdisk: false },
                None,
            ),
            (
                "restore-offdisk",
                TestMode::RestoreOffdisk,
                SessionMode::Restore { offdisk: true },
                None,
            ),
            ("crash", TestMode::Crash, SessionMode::Crash, None),
            ("timeout", TestMode::Timeout, SessionMode::Timeout, None),
            (
                "broker-disconnect",
                TestMode::BrokerDisconnect,
                SessionMode::BrokerFailure,
                Some(BrokerFailMode::Disconnect),
            ),
            (
                "present-fail",
                TestMode::PresentFail,
                SessionMode::BrokerFailure,
                Some(BrokerFailMode::PresentFail),
            ),
            (
                "present-fail-after-first",
                TestMode::PresentFailAfterFirst,
                SessionMode::BrokerFailure,
                Some(BrokerFailMode::PresentFailAfterFirst),
            ),
            (
                "present-fail-after-first-clock",
                TestMode::PresentFailAfterFirstClock,
                SessionMode::BrokerFailure,
                Some(BrokerFailMode::PresentFailAfterFirst),
            ),
        ];
        for (value, mode, session, broker) in cases {
            assert_eq!(TestMode::parse(value), mode);
            assert_eq!(
                BootOptions::parse(&format!("rustyos.test={value}")).test_mode,
                mode
            );
            assert_eq!(mode.session_mode(), session);
            assert_eq!(SessionMode::from_arg(session.as_arg()), Some(session));
            assert_eq!(mode.broker_fail_mode(), broker);
        }
        assert_eq!(TestMode::parse("unknown"), TestMode::Off);
        assert_eq!(TestMode::Off.session_mode(), SessionMode::Desktop);
        assert_eq!(TestMode::Off.broker_fail_mode(), None);
        assert_eq!(TestMode::Desktop.session_mode(), SessionMode::Test);
        assert_eq!(SessionMode::from_arg("unknown"), None);
        assert_eq!(SessionMode::Desktop.as_arg(), "desktop");
        for alias in ["1", "on", "true", "yes"] {
            assert_eq!(TestMode::parse(alias), TestMode::Desktop);
        }
        for (value, mode) in [
            ("disconnect", BrokerFailMode::Disconnect),
            ("present-fail", BrokerFailMode::PresentFail),
            (
                "present-fail-after-first",
                BrokerFailMode::PresentFailAfterFirst,
            ),
        ] {
            assert_eq!(BrokerFailMode::parse(value), Some(mode));
            assert_eq!(mode.as_str(), value);
        }
        assert_eq!(BrokerFailMode::parse("other"), None);
        assert!(!BrokerFailMode::Disconnect.rejects_present(1));
        assert!(BrokerFailMode::PresentFail.rejects_present(0));
        assert!(BrokerFailMode::PresentFail.rejects_present(1));
        assert!(!BrokerFailMode::PresentFailAfterFirst.rejects_present(0));
        assert!(BrokerFailMode::PresentFailAfterFirst.rejects_present(1));
    }
}
