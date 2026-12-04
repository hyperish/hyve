//! Single keys for `hyve dev` (`docs/01-dx-and-dsl.md` §2, "단축키와
//! Ctrl-C"; design §F.8): `h o r u c q` and Enter, without Enter and
//! without echo.
//!
//! The terminal's line mode and echo are turned off through `rustix`'s
//! termios; `ISIG` stays, so Ctrl-C is still a signal that reaches every
//! stage. A guard on the main thread puts the saved modes back on every
//! way out, unwinding included. The reader thread only reads bytes: it
//! never touches the modes, so nothing races the restore.
//!
//! The shell's job control moves `hyve` to the background and back
//! (Ctrl-Z, `bg`, `fg`). There a read of the terminal, or a change of its
//! modes, would stop the whole process group, stages included (SIGTTIN,
//! SIGTTOU): both happen only while `hyve`'s group is in front.

use std::sync::mpsc::Sender;

/// A key that does something.
// Only the Unix reader makes keys; `dev` matches them everywhere.
#[cfg_attr(not(unix), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Key {
    Help,
    Open,
    Restart,
    Urls,
    Clear,
    Quit,
    Enter,
    /// The terminal is gone (its window closed): the session ends as it
    /// does on SIGHUP.
    Gone,
}

#[cfg(any(unix, test))]
impl Key {
    fn from_byte(b: u8) -> Option<Key> {
        Some(match b {
            b'h' | b'?' => Key::Help,
            b'o' => Key::Open,
            b'r' => Key::Restart,
            b'u' => Key::Urls,
            b'c' => Key::Clear,
            b'q' => Key::Quit,
            b'\r' | b'\n' => Key::Enter,
            _ => return None,
        })
    }
}

/// What a byte does to the escape-sequence state: escape sequences (arrow
/// keys and the like) are dropped whole.
#[cfg(any(unix, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Escape {
    #[default]
    None,
    /// After ESC.
    Start,
    /// After `ESC [` or `ESC O`: until a final byte.
    Sequence,
}

/// The key `b` gives, if any, and the next state.
#[cfg(any(unix, test))]
pub(crate) fn feed(state: Escape, b: u8) -> (Option<Key>, Escape) {
    match state {
        Escape::None if b == 0x1b => (None, Escape::Start),
        Escape::None => (Key::from_byte(b), Escape::None),
        Escape::Start if b == b'[' || b == b'O' => (None, Escape::Sequence),
        Escape::Start => (None, Escape::None),
        Escape::Sequence if (0x40..=0x7e).contains(&b) => (None, Escape::None),
        Escape::Sequence => (None, Escape::Sequence),
    }
}

#[cfg(unix)]
mod imp {
    use std::cell::Cell;
    use std::io::Stdin;
    use std::sync::mpsc::Sender;
    use std::time::Duration;

    use rustix::io::{Errno, ioctl_fionread, read};
    use rustix::process::getpgrp;
    use rustix::termios::{
        LocalModes, OptionalActions, SpecialCodeIndex, Termios, tcgetattr, tcgetpgrp, tcsetattr,
    };

    use super::{Escape, Key, feed};

    /// Puts the terminal's modes back when dropped.
    pub(crate) struct Keys {
        saved: Termios,
        keyed: Termios,
        /// Whether the group was in front when last looked at.
        front: Cell<bool>,
    }

    /// Whether this process group is the one in front of the terminal.
    fn front(stdin: &Stdin) -> bool {
        tcgetpgrp(stdin).is_ok_and(|group| group == getpgrp())
    }

    impl Keys {
        /// Turns single keys on, when standard input is the terminal this
        /// process group is in front of, and `CI` is unset. Each key goes
        /// to `keys`.
        pub(crate) fn start(keys: Sender<Key>) -> Option<Keys> {
            use std::io::IsTerminal;
            let stdin = std::io::stdin();
            if !stdin.is_terminal() || std::env::var_os("CI").is_some() {
                return None;
            }
            // `hyve dev &` must not read from the terminal (SIGTTIN).
            if !front(&stdin) {
                return None;
            }
            let saved = tcgetattr(&stdin).ok()?;
            let mut keyed = saved.clone();
            keyed
                .local_modes
                .remove(LocalModes::ICANON | LocalModes::ECHO);
            keyed.local_modes.insert(LocalModes::ISIG);
            keyed.special_codes[SpecialCodeIndex::VMIN] = 1;
            keyed.special_codes[SpecialCodeIndex::VTIME] = 0;
            tcsetattr(&stdin, OptionalActions::Now, &keyed).ok()?;
            std::thread::spawn(move || read_keys(&keys));
            Some(Keys {
                saved,
                keyed,
                front: Cell::new(true),
            })
        }

        /// Turns the keys on again when the terminal has come back: after
        /// the shell's `fg` of a stopped `hyve` (`resumed`, SIGCONT), or of
        /// one that ran in the background (`bg`), which sends no signal.
        /// The shell put its own modes back meanwhile.
        pub(crate) fn again(&self, resumed: bool) {
            let stdin = std::io::stdin();
            let front = front(&stdin);
            let was = self.front.replace(front);
            if front && (resumed || !was) {
                let _ = tcsetattr(&stdin, OptionalActions::Now, &self.keyed);
            }
        }
    }

    impl Drop for Keys {
        fn drop(&mut self) {
            // In the background the shell has the terminal, in its own
            // modes.
            let stdin = std::io::stdin();
            if front(&stdin) {
                let _ = tcsetattr(&stdin, OptionalActions::Now, &self.saved);
            }
        }
    }

    /// Reads keys while the group is in front, and only bytes that are
    /// already there (`FIONREAD`): a read that waited could be left waiting
    /// when `bg` moves the group back, and would then stop it. A terminal
    /// that answers with an error or an end is gone (`Key::Gone`); where it
    /// says nothing (macOS), the SIGHUP that comes with its end does.
    fn read_keys(keys: &Sender<Key>) {
        let stdin = std::io::stdin();
        let mut state = Escape::None;
        let mut bytes = [0u8; 64];
        loop {
            let waiting = match ioctl_fionread(&stdin) {
                Ok(n) => n,
                Err(Errno::INTR) => 0,
                Err(_) => break,
            };
            if waiting == 0 || !front(&stdin) {
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            let n = match read(&stdin, &mut bytes) {
                Ok(0) => break,
                Ok(n) => n,
                Err(Errno::INTR | Errno::AGAIN) => continue,
                Err(_) => break,
            };
            for &b in &bytes[..n] {
                let (key, next) = feed(state, b);
                state = next;
                if let Some(key) = key {
                    if keys.send(key).is_err() {
                        return;
                    }
                }
            }
        }
        let _ = keys.send(Key::Gone);
    }
}

#[cfg(not(unix))]
mod imp {
    use std::sync::mpsc::Sender;

    use super::Key;

    /// No single keys here (Windows): Ctrl-C stops.
    pub(crate) struct Keys;

    impl Keys {
        pub(crate) fn start(_keys: Sender<Key>) -> Option<Keys> {
            None
        }

        pub(crate) fn again(&self, _resumed: bool) {}
    }
}

pub(crate) use imp::Keys;

/// Starts the keys, or says there are none.
pub(crate) fn start(keys: Sender<Key>) -> Option<Keys> {
    Keys::start(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(bytes: &[u8]) -> Vec<Key> {
        let mut state = Escape::None;
        let mut out = Vec::new();
        for &b in bytes {
            let (key, next) = feed(state, b);
            state = next;
            out.extend(key);
        }
        out
    }

    #[test]
    fn letters_are_keys_and_escape_sequences_are_dropped() {
        assert_eq!(keys(b"hq"), [Key::Help, Key::Quit]);
        assert_eq!(
            keys(b"\x1b[Ao\x1bOBu\r"),
            [Key::Open, Key::Urls, Key::Enter]
        );
        assert_eq!(keys(b"\x1b[1;5Cc"), [Key::Clear]);
        assert_eq!(keys(b"xyz"), []);
        assert_eq!(keys(b"r"), [Key::Restart]);
    }
}
