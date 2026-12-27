// What the launcher saw when the guest supervisor, guestd, ended badly.
// Numbers only, on one line, so nothing a harness printed can ride along.
// guestd is the process the launcher reaps; no individual harness process is
// identified here.
use std::{fs, os::unix::process::ExitStatusExt, process::ExitStatus};

unsafe extern "C" {
    // struct rusage is two timevals and fourteen longs: 18 longs on LP64.
    fn getrusage(who: i32, usage: *mut [i64; 18]) -> i32;
}

/// Guest-wide OOM kills so far. A rise shows a kill, not which process died.
pub fn oom_kills(vmstat: &str) -> Option<u64> {
    vmstat
        .lines()
        .find_map(|l| l.strip_prefix("oom_kill "))?
        .trim()
        .parse()
        .ok()
}
pub fn read_oom_kills() -> Option<u64> {
    oom_kills(&fs::read_to_string("/proc/vmstat").ok()?)
}
/// Largest resident set, in KiB on Linux, of any child this process has waited
/// for, with that child's own waited descendants.
pub fn children_max_rss() -> Option<u64> {
    let mut usage = [0; 18];
    // SAFETY: the buffer is as large as struct rusage. -1 is RUSAGE_CHILDREN.
    (unsafe { getrusage(-1, &mut usage) } == 0)
        .then(|| u64::try_from(usage[4]).ok())
        .flatten()
}
/// `pomar-exit=code,signal,max_rss_kib,oom_before,oom_after,terminated`, with
/// -1 where a value is unavailable. `terminated` is 1 when the launcher itself
/// had to signal a supervisor that was still running.
pub fn line(
    end: ExitStatus,
    terminated: bool,
    max_rss: Option<u64>,
    oom_before: Option<u64>,
    oom_after: Option<u64>,
) -> String {
    let number = |v: Option<u64>| v.map_or("-1".into(), |v| v.to_string());
    format!(
        "pomar-exit={},{},{},{},{},{}\n",
        end.code().unwrap_or(-1),
        end.signal().unwrap_or(-1),
        number(max_rss),
        number(oom_before),
        number(oom_after),
        u8::from(terminated)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn end(script: &str) -> ExitStatus {
        Command::new("/bin/sh").args(["-c", script]).status().unwrap()
    }
    #[test]
    fn exit_record_counters() {
        assert_eq!(oom_kills("pgfault 9\noom_kill 0\n"), Some(0));
        assert_eq!(oom_kills("oom_kill 3\nother 1\n"), Some(3));
        assert_eq!(oom_kills("oom_kill_disable 1\n"), None);
        assert_eq!(oom_kills("oom_kill many\n"), None);
        assert_eq!(oom_kills(""), None);
    }
    #[test]
    fn exit_record_lines() {
        assert_eq!(
            line(end("exit 7"), false, Some(512), Some(0), Some(1)),
            "pomar-exit=7,-1,512,0,1,0\n"
        );
        assert_eq!(
            line(end("kill -9 $$"), false, None, None, None),
            "pomar-exit=-1,9,-1,-1,-1,0\n"
        );
        assert_eq!(
            line(end("exit 0"), true, Some(1), Some(2), None),
            "pomar-exit=0,-1,1,2,-1,1\n"
        );
        assert!(children_max_rss().is_some_and(|kib| kib > 0));
    }
}
