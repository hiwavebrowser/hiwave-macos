#!/bin/bash
# install_lanes.sh --lanes N --load N: the lanes runner starts at login (so after a reboot) and again whenever it ends.
# On 2026-12-22 a reboot left it dead for 27 hours. launchd agent com.hiwave.lanes, KeepAlive.
#   - Loading it never touches a live runner: a second one refuses to start (one_instance.sh) and launchd tries again every
#     minute, so it takes over when the live one ends. Running jobs outlive a runner (AbandonProcessGroup) and are adopted.
#   - An agent of the login session: after a reboot nothing runs before someone logs in.
# OFF:      launchctl disable gui/$(id -u)/com.hiwave.lanes; launchctl bootout gui/$(id -u)/com.hiwave.lanes
#           (running jobs go on; the runner itself stops)
# ON again: launchctl enable gui/$(id -u)/com.hiwave.lanes, then this script. RESTART: kill the pid in lanes.log.
set -eu
usage() { echo "usage: $0 --lanes N --load N" >&2; exit 2; }
LANES="" LOAD=""
while [ $# -gt 0 ]; do case $1 in --lanes) LANES=${2:-}; shift 2 || usage ;; --load) LOAD=${2:-}; shift 2 || usage ;; *) usage ;; esac; done
for n in "$LANES" "$LOAD"; do case $n in ''|*[!0-9]*) usage ;; esac; done
HERE=$(cd "$(dirname "$0")" && pwd -P); STATE="${GATE_STATE_DIR:-$HOME/repos/gate-state}"; A="$HOME/Library/LaunchAgents"; P="$A/com.hiwave.lanes.plist"
grep -q '^one_instance lanes' "$HERE/aftermath_lanes.sh" || { echo "this lanes runner does not refuse a second instance" >&2; exit 1; }
R="$STATE/receipts/lanes-$(date +%Y%m%dT%H%M%S)"; mkdir -p "$R" "$A"
[ -f "$P" ] && cp "$P" "$R/before.plist"
python3 - "$HERE" "$STATE" "$LANES" "$LOAD" "$P" "$HOME" <<'PY'
import plistlib, sys
here, state, lanes, load, out, home = sys.argv[1:]
path = ":".join([home + "/.venvs/gate/bin", home + "/.local/bin", "/opt/homebrew/bin", "/opt/homebrew/opt/rustup/bin", home + "/.cargo/bin",
                 "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"])
with open(out, "wb") as f:
    plistlib.dump({"Label": "com.hiwave.lanes", "ProgramArguments": ["/bin/bash", here + "/aftermath_lanes.sh"],
                   "KeepAlive": True, "RunAtLoad": True, "ThrottleInterval": 60, "LimitLoadToSessionType": "Aqua",
                   "ProcessType": "Interactive",    # else macOS slows it, and every job with it, as background work
                   "AbandonProcessGroup": True,     # its jobs go on when it ends
                   "StandardOutPath": state + "/lanes-launchd.log", "StandardErrorPath": state + "/lanes-launchd.log",
                   "EnvironmentVariables": {"PATH": path, "HOME": home, "LANG": "en_US.UTF-8", "GATE_STATE_DIR": state,
                                            "AFTERMATH_LANES": lanes, "AFTERMATH_LANES_LOAD": load}}, f)
PY
plutil -lint "$P" >/dev/null; cp "$P" "$R/after.plist"
if [ -z "${INSTALL_LANES_NO_LOAD:-}" ]; then
  G="gui/$(id -u)"
  launchctl bootout "$G/com.hiwave.lanes" 2>/dev/null || true
  # The old entry goes once its runner has ended (up to 5 s, it may be in a sleep). Until then bootstrap fails, and nothing
  # would be loaded at the end.
  i=0
  while launchctl print "$G/com.hiwave.lanes" >/dev/null 2>&1; do
    i=$((i + 1)); [ "$i" -le "${INSTALL_LANES_WAIT_S:-60}" ] || { echo "the old com.hiwave.lanes is still going away; run this again" >&2; exit 1; }
    sleep 1
  done
  launchctl bootstrap "$G" "$P" || { echo "NOT LOADED: no lanes runner starts. Try: launchctl bootstrap $G $P" >&2; exit 1; }
fi
echo "com.hiwave.lanes: $LANES lanes, load $LOAD, from $HERE; receipt $R"
