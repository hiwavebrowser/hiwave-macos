# CRASH-REPORTS: crash reports that stay on the computer

HiWave writes a report when its own code panics or the process dies of a native crash. Reports are files in the profile. **Nothing is sent anywhere**: `hiwave-crash` has no network code, and there is no setting to turn sending on.

## What is written, and where

`<data dir>/profile/crash-reports/crash-<UTC time>-<pid>-<panic|native>.txt`, mode 0600 in a 0700 directory. The newest 20 are kept, and one run writes at most 10 (one per place in the code).

A report has:

- the version and commit (`HIWAVE_BUILD_COMMIT`, set by a packaged build), the time, the macOS version and CPU;
- what happened: the thread and source line of a panic, or the signal and address of a native crash;
- a backtrace with function names, plus the build id and load address;
- the last 60 log lines.

## What is left out

URLs, page text, titles, form values and file paths. Log lines and panic messages mix the program's words with such values, so they are filtered:

- A piece of a log line is kept only if its bytes lie in the executable's read-only image, that is, if it is a literal of the program. A value comes from the heap or stack and becomes `…`. Numeric and boolean fields are kept.
- Two kinds of literal are dropped too: runs of three characters or less (an encoder's table spells out a value that way) and anything shaped like a host name (a table of known sites would say which one was visited).
- A panic message is kept if it is a literal or a known numbers-only message of the standard library ("index out of bounds: the len is 3 but the index is 7"). Otherwise it is left out, because messages such as "byte index 4 is not a char boundary" quote the text they were reading. The source line is always there.

`HIWAVE_CRASH_REPORT_FULL=1` keeps messages and log text whole, for a developer's own runs.

## The notice

At the next start the chrome shows one bar under the toolbar: "HiWave ran into a problem last time. A report was saved on this computer only." with **Show report**, **Delete** and a close button. It comes once per report. "Show report" opens `hiwave://crash-report`, a page without script that lists the reports as text; like the other `hiwave:` pages, only the browser's own UI can open it. "Delete" deletes every report, and says so if it could not.

The notice is off under `HIWAVE_TEST_HOOKS`, where a harness drives the chrome by position. Reports are still written there.

## Native crashes

The handler covers SIGSEGV, SIGBUS, SIGILL, SIGTRAP, SIGFPE and SIGABRT (an uncaught Objective-C exception ends in SIGABRT). It runs on Rust's alternate signal stack, so it works for a stack overflow. It takes no lock and does not allocate: it copies text prepared at start, walks the frame pointers within the thread's own stack, and writes a `.raw` file. The next start turns the addresses into names and renames it to `.txt`. Names need the same build (compared by build id); system frames also need the same boot.

It then calls the handler that was there, so Rust still prints its stack overflow message, and ends the process with the signal's default action. macOS's own crash report keeps the kind of crash, the address and the frames (checked with a bad memory access and a stack overflow). An abort right after a panic adds a line to the panic's report instead of making a second one.

macOS may also show its own window right after a crash ("quit unexpectedly", with Reopen). HiWave leaves it alone: it comes at once, while our notice comes at the next start; it is the system's, it follows the person's own system settings, and what it sends goes to Apple only if they choose so. To suppress it HiWave would have to end without the signal, which would also take away the system's crash report.

A real-window check must not leave that window on a screen that others use. In a `test-hooks` build with `HIWAVE_TEST_CRASH_EXIT` set, a crash writes its report and ends with exit code 86. The real signal is tested in `hiwave-crash`'s own child processes.

Not covered: SIGKILL (including the system ending the app for memory), a hang, and a crash before `crash_reports::start` in `main`.

## Symbols

The release profile uses `strip = "debuginfo"` rather than `strip = true`, which keeps function names. They are names only: no paths and no line numbers. Measured on develop `70e55104e`, arm64:

| | app binary | compressed (as in the DMG) |
|---|---|---|
| everything stripped (before) | 41.8 MB | 18.0 MB |
| **function names kept** | **47.8 MB** | **19.3 MB** |

Line numbers would need a separate dSYM kept with each release. A report has what `atos` needs to use one: the build id, the load address and every address.
