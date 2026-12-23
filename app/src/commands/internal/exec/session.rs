//! The processes of a session, read from /proc and ended by signals.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::commands::internal::exec::error::InternalExecError;
use crate::error::Error;
use crate::fs;
use crate::process;

const PROC: &str = "/proc";
const STAT_MAX: u64 = 4096;
/// How long the processes have to end by themselves after SIGTERM.
const GRACE: Duration = Duration::from_secs(5);
/// How long SIGKILL is sent again to processes that are still there, such as those that a dying one started.
const KILLING: Duration = Duration::from_secs(5);
const INTERVAL: Duration = Duration::from_millis(20);
/// How many scans in a row find no process before that counts although each missed one, since in a busy container some process ends during every scan.
const EMPTY_SCANS: u32 = 5;

/// The session that a process leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Session {
    id: u32,
    /// When the leader started, which tells it from a later process with the same ID.
    started: u64,
}

/// One look at every process.
struct Scan {
    members: Vec<u32>,
    /// A process ended after it was listed, so it may have been of the session and may have started another one that is not in the listing.
    missed: bool,
}

/// What `/proc/<pid>/stat` says of a process.
#[derive(Debug, PartialEq, Eq)]
struct Stat {
    ended: bool,
    session: u32,
    started: u64,
}

impl Session {
    /// The session of the process `pid`, or None when it leads none, since its session then holds processes that are not of the command.
    pub fn led_by(pid: u32) -> Option<Session> {
        let stat = stat(pid)?;
        (stat.session == pid).then_some(Session {
            id: pid,
            started: stat.started,
        })
    }

    /// Ends every process of the session: SIGTERM once to the ones that are there, and SIGKILL to what is left after `GRACE`. What a process starts to clean up gets no SIGTERM. What fails is tried again until the time is over.
    pub fn end(self) -> Result<(), Error> {
        let begin = Instant::now();
        let mut asked = false;
        let mut empty = 0;
        loop {
            let scan = self.scan();
            if let Ok(scan) = &scan
                && scan.members.is_empty()
            {
                empty += 1;
                if !scan.missed || empty == EMPTY_SCANS {
                    return Ok(());
                }
                continue;
            }
            empty = 0;
            let left = scan.and_then(|scan| {
                if begin.elapsed() >= GRACE {
                    send("KILL", &scan.members)?;
                } else if !asked {
                    send("TERM", &scan.members)?;
                    asked = true;
                }
                Ok(scan.members.len())
            });
            if begin.elapsed() > GRACE + KILLING {
                return Err(Error::VerbExec(InternalExecError::ProcessesLeft {
                    count: left?,
                }));
            }
            std::thread::sleep(INTERVAL);
        }
    }

    fn scan(self) -> Result<Scan, Error> {
        let proc = Path::new(PROC);
        let entries = fs::list_dir(proc).map_err(|err| Error::dir("list", proc, err))?;
        let mut members = Vec::new();
        let mut missed = false;
        for pid in entries.iter().filter_map(|(entry, _)| pid(entry)) {
            let Some(stat) = stat(pid) else {
                missed = true;
                continue;
            };
            if stat.session != self.id || stat.ended {
                continue;
            }
            if pid == self.id && stat.started != self.started {
                return Ok(Scan {
                    members: Vec::new(),
                    missed: false,
                });
            }
            members.push(pid);
        }
        Ok(Scan { members, missed })
    }
}

fn send(signal: &str, pids: &[u32]) -> Result<(), Error> {
    process::signal(signal, pids).map_err(|err| {
        Error::VerbExec(InternalExecError::SignalNotSent {
            signal: format!("SIG{signal}"),
            reason: err.to_string(),
        })
    })
}

fn pid(entry: &OsStr) -> Option<u32> {
    entry.to_str()?.parse().ok()
}

fn stat(pid: u32) -> Option<Stat> {
    let path = PathBuf::from(format!("{PROC}/{pid}/stat"));
    match fs::read_limited(&path, STAT_MAX) {
        Ok(bytes) => parse(&String::from_utf8_lossy(&bytes)),
        Err(_) => None,
    }
}

/// The name of the process is in parentheses and may hold any character, so the fields are counted from the last one.
fn parse(text: &str) -> Option<Stat> {
    let (_, rest) = text.rsplit_once(')')?;
    let fields: Vec<&str> = rest.split_ascii_whitespace().collect();
    Some(Stat {
        // The first thread of a process may end before the others, which the state does not tell.
        ended: matches!(*fields.first()?, "Z" | "X") && fields.get(17)?.parse::<u32>().ok()? <= 1,
        session: fields.get(3)?.parse().ok()?,
        started: fields.get(19)?.parse().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stat_is_read_after_the_name_whatever_the_name_holds() {
        let rest = "7 70 71 0 -1 4194304 1 2 3 4 5 6 7 8 20 0 1 0 98765 1000 200";
        for (text, ended) in [
            (format!("70 (sh) S {rest}"), false),
            (format!("70 (a) Z 1 (b) R {rest}"), false),
            (format!("70 (sh) Z {rest}"), true),
            (
                format!("70 (sh) Z {}", rest.replace(" 0 1 0 98765", " 0 2 0 98765")),
                false,
            ),
        ] {
            assert_eq!(
                parse(&text),
                Some(Stat {
                    ended,
                    session: 71,
                    started: 98765
                }),
                "{text}"
            );
        }
        for text in ["", "70 (sh", "70 (sh) S 1 2", "70 (sh) S 7 70 x 0"] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_process_that_leads_no_session_has_none() {
        assert_eq!(Session::led_by(u32::MAX), None);
    }
}
