//! How many files and connections this process may have open. A macOS app starts with 256, and each
//! connection, WebSocket and open file is one.

/// What the app asks for. macOS refuses a soft limit above 10,240 when the hard one is unlimited.
#[cfg(unix)]
const WANTED: u64 = 10_240;

#[cfg(unix)]
fn limits() -> std::io::Result<libc::rlimit> {
    let mut limits = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit writes one rlimit to the pointer, which is a live local.
    match unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limits) } {
        0 => Ok(limits),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// The present soft limit, where the system has one.
pub fn open_file_limit() -> Option<u64> {
    #[cfg(unix)]
    return limits().ok().map(|l| l.rlim_cur as u64);
    #[cfg(not(unix))]
    None
}

/// Raise this process's soft limit to 10,240, or to the hard limit where that is lower. Never lowers it.
/// Returns the limit from now on.
#[cfg(unix)]
pub fn raise_open_file_limit() -> std::io::Result<u64> {
    let mut limits = limits()?;
    let wanted = WANTED.min(limits.rlim_max as u64);
    if (limits.rlim_cur as u64) < wanted {
        limits.rlim_cur = wanted as libc::rlim_t;
        // SAFETY: setrlimit reads one rlimit from the pointer, which is a live local.
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limits) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(limits.rlim_cur as u64)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const CHILD: &str = "HIWAVE_TEST_OPEN_FILES_CHILD";

    /// In a process of its own that starts as a macOS app does, with 256: the limit is the whole process's.
    #[test]
    fn the_limit_is_raised_from_256_and_never_lowered() {
        if std::env::var_os(CHILD).is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "open_files::tests::the_limit_is_raised_from_256_and_never_lowered", "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && text.contains("1 passed"), "{text}{}", String::from_utf8_lossy(&out.stderr));
            return;
        }
        let mut low = limits().unwrap();
        let hard = low.rlim_max as u64;
        assert!(hard > 256, "a hard limit of {hard} leaves nothing to raise");
        low.rlim_cur = 256;
        // SAFETY: as in raise_open_file_limit.
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &low) }, 0);
        assert_eq!(open_file_limit(), Some(256));

        let raised = raise_open_file_limit().unwrap();
        assert_eq!(raised, WANTED.min(hard));
        assert_eq!(open_file_limit(), Some(raised));
        // The process can have that many: past 256 files are open at once.
        let open: Vec<_> = (0..300.min(raised - 50)).map(|_| std::fs::File::open("/dev/null").unwrap()).collect();
        drop(open);

        assert_eq!(raise_open_file_limit().unwrap(), raised, "asked again, nothing changes");
    }
}
