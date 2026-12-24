#!/bin/bash
# Install DISK-SWEEP's periodic launchd job on this machine (run by hand; the owner approves it on Aftermath).
#
#   scripts/maint/install_disk_sweep.sh --floor-gb 60    # the MacBook (no gate queue: gate store skipped)
#   scripts/maint/install_disk_sweep.sh --floor-gb 150   # aftermath (~/gate-queue -> ~/Repos/gate-state/queue)
#
# --interval-hours N: how often launchd runs the sweep (default 1).
# --queues: the gate and lane queue roots (colon-separated); every *.cmd under them except done/
# protects the batch it names. Default: whichever of ~/Repos/gate-state/queue and ~/gate-queue exist,
# resolved through symlinks and deduplicated (on aftermath both are the same folder). With none, the
# sweep never touches the gate store (fail closed), and this installer says so.
#
# 1. Runs the sweep once with --dry-run and stops if it fails.
# 2. Config receipt: copies any plist already installed, and `launchctl print` of the job, to
#    ~/Library/Logs/hiwave/disk-sweep-receipts/<time>/ before anything changes.
# 3. Copies disk_sweep.sh and disk_sweep.keep to ~/Library/Application Support/hiwave/disk-sweep/
#    (the job runs that copy, not a checkout that may be removed), renders the plist into
#    ~/Library/LaunchAgents/com.hiwave.disk-sweep.plist and bootstraps it (bootout first if loaded).
# Uninstall: launchctl bootout gui/$(id -u)/com.hiwave.disk-sweep; rm the plist.
set -eu
FLOOR=""
INTERVAL_H=1
QUEUES=""
QKEYS=" "
for q in "$HOME/Repos/gate-state/queue" "$HOME/gate-queue"; do
  qr=$(cd "$q" 2>/dev/null && pwd -P) || continue
  qk=$(stat -f '%d:%i' "$qr")   # same folder, any spelling or case
  case "$QKEYS" in *" $qk "*) ;; *) QKEYS="$QKEYS$qk "; QUEUES=${QUEUES:+$QUEUES:}$qr ;; esac
done
while [ $# -gt 0 ]; do
  case "$1" in
    --floor-gb) FLOOR=$2; shift 2 ;;
    --queues) QUEUES=$2; shift 2 ;;
    --interval-hours) INTERVAL_H=$2; shift 2 ;;
    *) echo "usage: $0 --floor-gb N [--interval-hours N] [--queues DIR[:DIR]]" >&2; exit 2 ;;
  esac
done
[ -n "$FLOOR" ] || { echo "usage: $0 --floor-gb N" >&2; exit 2; }
case "$INTERVAL_H" in ''|0|*[!0-9]*) echo "--interval-hours must be a whole number >= 1" >&2; exit 2 ;; esac
INTERVAL_S=$((INTERVAL_H * 3600))
[ -n "$QUEUES" ] || echo "WARNING: no gate queue folder here; the sweep will skip the gate store entirely" >&2
SRC=$(cd "$(dirname "$0")" && pwd -P)
DIR="$HOME/Library/Application Support/hiwave/disk-sweep"
PLIST="$HOME/Library/LaunchAgents/com.hiwave.disk-sweep.plist"
LABEL=com.hiwave.disk-sweep

DISK_SWEEP_FLOOR_GB=$FLOOR DISK_SWEEP_QUEUES=$QUEUES bash "$SRC/disk_sweep.sh" --dry-run > /dev/null

R="$HOME/Library/Logs/hiwave/disk-sweep-receipts/$(date +%Y%m%dT%H%M%S)"
mkdir -p "$R"
[ -f "$PLIST" ] && cp "$PLIST" "$R/" || echo "no plist installed before" > "$R/none.txt"
launchctl print "gui/$(id -u)/$LABEL" > "$R/launchctl-print.txt" 2>&1 || true
echo "receipt: $R"

mkdir -p "$DIR" "$HOME/Library/LaunchAgents" "$HOME/Library/Logs/hiwave"
cp "$SRC/disk_sweep.sh" "$SRC/disk_sweep.keep" "$SRC/../gate/cleanup.py" "$SRC/../gate/limits.py" "$SRC/../gate/limits.env" "$DIR/"
sed -e "s#@HOME@#$HOME#g" -e "s#@DIR@#$DIR#g" -e "s#@FLOOR_GB@#$FLOOR#g" -e "s#@QUEUES@#$QUEUES#g" -e "s#@INTERVAL_S@#$INTERVAL_S#g" "$SRC/com.hiwave.disk-sweep.plist.in" > "$PLIST"
plutil -lint "$PLIST"
cp "$PLIST" "$R/installed.plist"
launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
launchctl bootstrap "gui/$(id -u)" "$PLIST"
echo "installed $LABEL (every $INTERVAL_H h, floor $FLOOR GB, queues '${QUEUES:-none}'); log ~/Library/Logs/hiwave/disk-sweep.log"
