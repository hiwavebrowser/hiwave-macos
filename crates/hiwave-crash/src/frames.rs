//! Backtraces as text: an address, the image it is in, and the function's name when the executable
//! still has its symbol table (release builds keep it, see `[profile.release]`).

#[cfg(not(target_os = "macos"))]
mod imp {
    pub(crate) fn os_version() -> String {
        String::new()
    }
    pub(crate) fn image_lines() -> String {
        String::new()
    }
    pub(crate) fn here() -> String {
        std::backtrace::Backtrace::force_capture().to_string()
    }
    pub(crate) fn name_frames(text: &str) -> String {
        text.to_string()
    }
}

#[cfg(target_os = "macos")]
// libc marks the Mach-O header deprecated in favour of the mach2 crate. This walk reads the
// same header the process was loaded with; the dependency stays libc.
#[allow(deprecated)]
mod imp {
    use super::demangle;
    use std::ffi::CStr;

    /// The labels [`name_frames`] reads back from a report the signal handler wrote.
    pub(crate) const LOAD: &str = "Loaded at:  0x";
    pub(crate) const SIZE: &str = "Code size:  0x";
    pub(crate) const UUID: &str = "Build id:   ";
    /// The address of a system function: the same after a restart of the app, until a reboot.
    pub(crate) const MARK: &str = "System at:  0x";

    /// The running executable's Mach-O header.
    pub(crate) fn executable_header() -> *const libc::mach_header_64 {
        extern "C" {
            fn _NSGetMachExecuteHeader() -> *const libc::mach_header_64;
        }
        // SAFETY: returns the address of the executable's header, valid for the process's life.
        unsafe { _NSGetMachExecuteHeader() }
    }

    /// `__TEXT`'s size and the build's UUID, from the header's load commands.
    fn image() -> (usize, String) {
        const LC_SEGMENT_64: u32 = 0x19;
        const LC_UUID: u32 = 0x1b;
        let header = executable_header();
        let (mut size, mut uuid) = (0, String::new());
        // SAFETY: the load commands follow the header in the mapped image; `ncmds` and each
        // `cmdsize` were checked by the kernel and dyld when they loaded it.
        unsafe {
            let mut at = header.add(1).cast::<u8>();
            for _ in 0..(*header).ncmds {
                let words = at.cast::<u32>();
                let (cmd, len) = (words.read_unaligned(), words.add(1).read_unaligned() as usize);
                match cmd {
                    LC_SEGMENT_64 if std::slice::from_raw_parts(at.add(8), 7) == b"__TEXT\0" => {
                        size = at.add(32).cast::<u64>().read_unaligned() as usize;
                    }
                    LC_UUID => {
                        uuid = std::slice::from_raw_parts(at.add(8), 16).iter().map(|b| format!("{b:02X}")).collect();
                    }
                    _ => {}
                }
                at = at.add(len);
            }
        }
        (size, uuid)
    }

    fn system_mark() -> usize {
        libc::write as *const () as usize
    }

    pub(crate) fn image_lines() -> String {
        let (size, uuid) = image();
        let load = executable_header() as usize;
        format!("{UUID}{uuid}\n{LOAD}{load:x}\n{SIZE}{size:x}\n{MARK}{:x}\n", system_mark())
    }

    pub(crate) fn os_version() -> String {
        let mut buf = [0u8; 64];
        let mut len = buf.len();
        // SAFETY: writes at most `len` bytes into `buf`.
        let rc = unsafe {
            libc::sysctlbyname(c"kern.osproductversion".as_ptr(), buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0)
        };
        if rc != 0 {
            return String::new();
        }
        CStr::from_bytes_until_nul(&buf).ok().and_then(|s| s.to_str().ok()).unwrap_or_default().to_string()
    }

    struct Named {
        image: String,
        system: bool,
        base: usize,
        symbol: Option<(String, usize)>,
    }

    fn name(addr: usize) -> Option<Named> {
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        // SAFETY: `dladdr` looks the address up in the loaded images and never reads through it.
        if unsafe { libc::dladdr(addr as *const libc::c_void, &mut info) } == 0 || info.dli_fname.is_null() {
            return None;
        }
        // SAFETY: the strings belong to loaded images, which are never unloaded here.
        let path = unsafe { CStr::from_ptr(info.dli_fname) }.to_string_lossy().into_owned();
        let symbol = (!info.dli_sname.is_null())
            .then(|| unsafe { CStr::from_ptr(info.dli_sname) }.to_string_lossy().into_owned())
            .filter(|s| !s.ends_with("_mh_execute_header"))
            .map(|s| (demangle(&s), info.dli_saddr as usize));
        Some(Named {
            image: path.rsplit('/').next().unwrap_or_default().to_string(),
            system: path.starts_with("/usr/lib/") || path.starts_with("/System/"),
            base: info.dli_fbase as usize,
            symbol,
        })
    }

    /// `lookup` is in the function the frame is in: one less than a return address.
    fn line(n: usize, addr: usize, lookup: usize, named: Option<Named>) -> String {
        let Some(named) = named else { return format!("#{n:<3} 0x{addr:016x}\n") };
        let at = format!("#{n:<3} 0x{addr:016x} {} + 0x{:x}", named.image, lookup.wrapping_sub(named.base));
        match named.symbol {
            Some((symbol, start)) => format!("{at}  {symbol} + {}\n", lookup.wrapping_sub(start)),
            None => format!("{at}\n"),
        }
    }

    pub(crate) fn here() -> String {
        let mut addrs = [std::ptr::null_mut::<libc::c_void>(); 128];
        // SAFETY: fills at most the array's length.
        let count = unsafe { libc::backtrace(addrs.as_mut_ptr(), addrs.len() as libc::c_int) }.max(0) as usize;
        addrs[..count].iter().enumerate().map(|(n, a)| {
            let lookup = (*a as usize).wrapping_sub(1);
            line(n, *a as usize, lookup, name(lookup))
        }).collect()
    }

    fn hex_after(text: &str, label: &str) -> Option<usize> {
        let line = text.lines().find_map(|l| l.strip_prefix(label))?;
        usize::from_str_radix(line.trim(), 16).ok()
    }

    /// Names for the bare addresses (`#3   0x...`) of a report from an earlier run: the
    /// executable's when it is the same build, the system's when the computer has not restarted.
    pub(crate) fn name_frames(text: &str) -> String {
        let (Some(load), Some(size), Some(mark)) = (hex_after(text, LOAD), hex_after(text, SIZE), hex_after(text, MARK)) else {
            return text.to_string();
        };
        let same_build = text.lines().any(|l| l.strip_prefix(UUID).is_some_and(|id| !id.is_empty() && id == image().1));
        let now = executable_header() as usize;
        let mut out = String::with_capacity(text.len() * 2);
        for raw in text.lines() {
            let frame = raw.strip_prefix('#').and_then(|rest| {
                let (n, addr) = rest.split_once("0x")?;
                Some((n.trim().parse::<usize>().ok()?, usize::from_str_radix(addr.trim(), 16).ok()?))
            });
            let Some((n, addr)) = frame else {
                out.push_str(raw);
                out.push('\n');
                continue;
            };
            // Frame 0 is where it stopped; the others are return addresses.
            let lookup = if n == 0 { addr } else { addr.wrapping_sub(1) };
            let offset = lookup.wrapping_sub(load);
            let named = if offset < size {
                let own = Named { image: "hiwave".into(), system: false, base: load, symbol: None };
                let symbol = same_build.then(|| name(now + offset)).flatten().and_then(|n| n.symbol);
                Some(Named { symbol: symbol.map(|(s, start)| (s, start.wrapping_sub(now).wrapping_add(load))), ..own })
            } else if mark == system_mark() {
                name(lookup).filter(|n| n.system)
            } else {
                None
            };
            out.push_str(&line(n, addr, lookup, named));
        }
        out
    }
}

pub(crate) use imp::*;

/// `_ZN4core6option13unwrap_failed17h0123456789abcdefE` as `core::option::unwrap_failed`. A name
/// that is not a (legacy) Rust one is returned as it is.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn demangle(symbol: &str) -> String {
    let parse = || -> Option<String> {
        let mut rest = symbol.trim_start_matches('_').strip_prefix("ZN")?;
        let mut parts: Vec<&str> = Vec::new();
        while !rest.starts_with('E') {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let len: usize = rest.get(..digits)?.parse().ok()?;
            let end = digits.checked_add(len)?;
            parts.push(rest.get(digits..end)?);
            rest = &rest[end..];
        }
        // The last part is the hash.
        if parts.last().is_some_and(|p| p.len() == 17 && p.starts_with('h')) {
            parts.pop();
        } else {
            return None;
        }
        let mut name = parts.iter().map(|p| p.strip_prefix("_$").map_or(p.to_string(), |r| format!("${r}"))).collect::<Vec<_>>().join("::");
        for (code, plain) in [
            ("..", "::"), ("$LT$", "<"), ("$GT$", ">"), ("$RF$", "&"), ("$BP$", "*"), ("$LP$", "("), ("$RP$", ")"),
            ("$C$", ","), ("$SP$", "@"), ("$u20$", " "), ("$u27$", "'"), ("$u5b$", "["), ("$u5d$", "]"),
            ("$u7b$", "{"), ("$u7d$", "}"), ("$u3b$", ";"), ("$u2b$", "+"), ("$u22$", "\""), ("$u7e$", "~"),
        ] {
            name = name.replace(code, plain);
        }
        Some(name)
    };
    parse().unwrap_or_else(|| symbol.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_names_are_readable() {
        assert_eq!(demangle("_ZN4core6option13unwrap_failed17h0123456789abcdefE"), "core::option::unwrap_failed");
        let inner = "_$LT$alloc..vec..Vec$LT$T$GT$$u20$as$u20$core..ops..Drop$GT$";
        assert_eq!(
            demangle(&format!("_ZN{}{inner}4drop17h0123456789abcdefE", inner.len())),
            "<alloc::vec::Vec<T> as core::ops::Drop>::drop"
        );
        for plain in ["objc_msgSend", "_ZN3fooE", "_ZN9999999999999999999999x", "_ZN4co\u{e9}re", ""] {
            assert_eq!(demangle(plain), plain);
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn this_test_is_in_its_own_backtrace() {
        let text = here();
        assert!(text.contains("this_test_is_in_its_own_backtrace"), "{text}");
        assert!(!text.contains('/'), "no paths: {text}");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn an_earlier_runs_addresses_are_named_after_a_move_of_the_executable() {
        #[inline(never)]
        fn landmark() -> usize {
            std::hint::black_box(7)
        }
        landmark();
        let here = landmark as fn() -> usize as usize;
        let lines = image_lines();
        let load = usize::from_str_radix(lines.lines().find_map(|l| l.strip_prefix(LOAD)).unwrap(), 16).unwrap();
        // The earlier run had the executable 16 MiB lower.
        let moved = lines.replace(&format!("{LOAD}{load:x}"), &format!("{LOAD}{:x}", load - 0x100_0000));
        let text = name_frames(&format!("{moved}#0   0x{:016x}\n", here - 0x100_0000));
        assert!(text.contains("landmark + 0"), "{text}");
        let other = moved.replace(UUID, &format!("{UUID}00"));
        let text = name_frames(&format!("{other}#0   0x{:016x}\n", here - 0x100_0000));
        assert!(text.contains("hiwave + 0x") && !text.contains("landmark"), "another build's names are not used: {text}");
    }
}
