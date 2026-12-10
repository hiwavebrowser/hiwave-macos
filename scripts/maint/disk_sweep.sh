#!/bin/bash
# DISK-SWEEP: hourly clean-up of build leftovers, so a machine does not fill up with targets, idle
# worktrees and old gate runs nobody removed (Pete 2026-12-10: Aftermath kept filling up).
#
#   disk_sweep.sh [--dry-run]
#
# 1. Build targets: `target*` directories under
#      $DISK_SWEEP_WORKTREES/*/          (default ~/Repos/.worktrees)
#      $DISK_SWEEP_GROK/**/  depth <= 4  (default ~/grok)
#      $DISK_SWEEP_C2X/*/                (default ~/c2x)
#    are deleted when nothing in them (to depth 2) changed for 12 h, unless the folder that holds
#    them is on the keep-list (disk_sweep.keep next to this script, or $DISK_SWEEP_KEEP) or busy: a
#    live process has its cwd (lsof) or a command-line argument (ps) inside it.
# 2. Worktrees under $DISK_SWEEP_WORKTREES that are clean (`git status --porcelain` empty), hold no
#    target*, are not kept or busy, and have been idle 7 days are removed with `git worktree
#    remove`. A dirty one is never touched; it is listed in the log (DIRTY).
# 3. Gate store ($HIWAVE_GATE_STORE, default ~/Library/Application Support/hiwave/gate-store):
#    in runs/<run>/ idle 7 days, the heavy subdirs bins/, rs-pair/, ab/, camp/ and board-*work/ are
#    deleted; logs, times.txt, state.json, *.toml and results files stay. A run whose batch a queued
#    or running gate job names ($GATE_QUEUE_DIR/*.cmd, lanes/running/*.cmd) is never touched.
# 4. Every deletion is logged with its size to $DISK_SWEEP_LOG (default
#    ~/Library/Logs/hiwave/disk-sweep.log). When free space is then under $DISK_SWEEP_FLOOR_GB
#    (default 60; 150 on Aftermath, set in its plist), one exchange alert is posted, at most once a
#    day ($DISK_SWEEP_ALERT_CMD, default `null exchange broadcast`).
#
# Safety: deletes only inside the roots above; refuses to run (exit 2, nothing deleted) when a root
# resolves to / or the home directory; never follows a symlink; never kills anything.
set -u
DRY=0
case "${1:-}" in
  --dry-run) DRY=1 ;;
  "") ;;
  -h|--help) sed -n '2,27p' "$0"; exit 0 ;;
  *) echo "usage: $0 [--dry-run]" >&2; exit 2 ;;
esac
# This script's own folder (its keep-list) before leaving the caller's directory: a relative $0
# would not resolve from / (the first dry run read no keep-list that way).
HERE=$(cd "$(dirname "$0")" && pwd -P) || exit 2
cd / || exit 2

WT_ROOT=${DISK_SWEEP_WORKTREES:-$HOME/Repos/.worktrees}
GROK_ROOT=${DISK_SWEEP_GROK:-$HOME/grok}
C2X_ROOT=${DISK_SWEEP_C2X:-$HOME/c2x}
STORE=${HIWAVE_GATE_STORE:-$HOME/Library/Application Support/hiwave/gate-store}
QUEUE=${GATE_QUEUE_DIR:-$HOME/repos/gate-state/queue}
LOG=${DISK_SWEEP_LOG:-$HOME/Library/Logs/hiwave/disk-sweep.log}
KEEP_FILE=${DISK_SWEEP_KEEP:-$HERE/disk_sweep.keep}
FLOOR_GB=${DISK_SWEEP_FLOOR_GB:-60}
TARGET_IDLE_MIN=720       # 12 h
WORKTREE_IDLE_MIN=10080   # 7 days
RUN_IDLE_MIN=10080        # 7 days

mkdir -p "$(dirname "$LOG")" || exit 2
LOGDIR=$(cd "$(dirname "$LOG")" && pwd -P)
log() { local line="[$(date '+%F %T')] $*"; echo "$line"; echo "$line" >> "$LOG"; }

# --- roots: resolved, never / or home -----------------------------------------------------------
HOME_REAL=$(cd "$HOME" 2>/dev/null && pwd -P)
resolve() { (cd "$1" 2>/dev/null && pwd -P); }
ROOTS=""
for r in "$WT_ROOT" "$GROK_ROOT" "$C2X_ROOT" "$STORE"; do
  real=$(resolve "$r") || continue   # a root that does not exist is skipped
  [ -n "$real" ] || continue
  if [ "$real" = "/" ] || [ "$real" = "$HOME_REAL" ]; then
    echo "disk_sweep: refusing to run: root $r resolves to $real" >&2
    log "REFUSED root $r resolves to $real; nothing deleted"
    exit 2
  fi
  ROOTS="$ROOTS$real
"
done
WT_REAL=$(resolve "$WT_ROOT"); GROK_REAL=$(resolve "$GROK_ROOT"); C2X_REAL=$(resolve "$C2X_ROOT")
STORE_REAL=$(resolve "$STORE")

# One sweep at a time (a lock older than 3 h is stale).
LOCK="$LOGDIR/disk-sweep.lock.d"
if ! mkdir "$LOCK" 2>/dev/null; then
  if [ -n "$(find "$LOCK" -maxdepth 0 -mmin +180 2>/dev/null)" ]; then
    rmdir "$LOCK" 2>/dev/null; mkdir "$LOCK" 2>/dev/null || exit 0
  else
    log "another sweep is running ($LOCK); skipped"; exit 0
  fi
fi
trap 'rmdir "$LOCK" 2>/dev/null' EXIT

[ -r "$KEEP_FILE" ] || { echo "disk_sweep: refusing to run: no keep-list at $KEEP_FILE" >&2; log "REFUSED no keep-list at $KEEP_FILE"; exit 2; }
KEEP=$(sed -e 's/#.*//' -e 's/[[:space:]]*$//' -e '/^$/d' "$KEEP_FILE")
[ -n "$KEEP" ] || { echo "disk_sweep: refusing to run: empty keep-list $KEEP_FILE" >&2; exit 2; }
is_kept() { printf '%s\n' "$KEEP" | grep -qxF -- "$(basename "$1")"; }

# Live processes: every cwd (lsof) and every command line (ps), taken once.
BUSY=$( { lsof -nP -d cwd -Fn 2>/dev/null | sed -n 's/^n//p'; ps -axo command= 2>/dev/null; } )
is_busy() {
  printf '%s\n' "$BUSY" | awk -v p="$1" '{ l = $0 " "; if (l == p " " || index(l, p "/") || index(l, p " ")) { f = 1; exit } } END { exit !f }'
}

under_root() {  # the path's parent resolves inside one of the roots (never a root itself)
  local parent real
  parent=$(resolve "$(dirname "$1")") || return 1
  real="$parent/$(basename "$1")"
  printf '%s' "$ROOTS" | while IFS= read -r r; do
    [ -n "$r" ] || continue
    case "$real" in "$r"/*) echo yes; break ;; esac
  done | grep -q yes
}

FREED_KB=0
delete() {  # delete <kind> <path>
  local kind=$1 p=$2 kb
  [ -L "$p" ] && { log "SKIP symlink $p"; return; }
  under_root "$p" || { log "SKIP outside the roots $p"; return; }
  kb=$(du -sk "$p" 2>/dev/null | awk '{print $1}')
  kb=${kb:-0}
  if [ $DRY = 1 ]; then
    log "WOULD-DELETE $kind ${kb}KB $p"
  else
    rm -rf -- "$p" && log "DELETE $kind ${kb}KB $p" || log "FAILED $kind $p"
  fi
  FREED_KB=$((FREED_KB + kb))
}

recent() { [ -n "$(find "$1" -maxdepth "$2" -mmin "-$3" -print 2>/dev/null | head -1)" ]; }

log "sweep start$([ $DRY = 1 ] && echo ' (dry run)'): free $(df -k "$HOME" | awk 'NR==2 {printf "%.0f", $4/1048576}') GB"

# --- 1. build targets ---------------------------------------------------------------------------
sweep_targets() {  # sweep_targets <root> <maxdepth>
  [ -n "$1" ] && [ -d "$1" ] || return 0
  while IFS= read -r t; do
    owner=$(dirname "$t")
    if is_kept "$owner"; then log "KEEP (keep-list) $t"; continue; fi
    if is_busy "$owner"; then log "KEEP (busy) $t"; continue; fi
    if recent "$t" 2 $TARGET_IDLE_MIN; then continue; fi
    delete target "$t"
  done < <(find "$1" -mindepth 2 -maxdepth "$2" -type d -name 'target*' -prune -print 2>/dev/null)
}
sweep_targets "$WT_REAL" 2
sweep_targets "$GROK_REAL" 4
sweep_targets "$C2X_REAL" 2

# --- 2. idle clean worktrees --------------------------------------------------------------------
if [ -n "$WT_REAL" ]; then
  for w in "$WT_REAL"/*/; do
    w=${w%/}
    [ -e "$w/.git" ] && [ ! -L "$w" ] || continue
    is_kept "$w" && continue
    is_busy "$w" && continue
    recent "$w" 1 $WORKTREE_IDLE_MIN && continue
    [ -n "$(find "$w" -mindepth 1 -maxdepth 1 -name 'target*' -print 2>/dev/null | head -1)" ] && continue
    status=$(git -C "$w" status --porcelain 2>/dev/null) || { log "SKIP (git status failed) $w"; continue; }
    if [ -n "$status" ]; then
      log "DIRTY (kept) $w: $(printf '%s\n' "$status" | wc -l | tr -d ' ') changed paths"
      continue
    fi
    common=$(cd "$w" && git rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || continue
    kb=$(du -sk "$w" 2>/dev/null | awk '{print $1}')
    if [ $DRY = 1 ]; then
      log "WOULD-DELETE worktree ${kb}KB $w"
    elif git --git-dir="$common" worktree remove "$w" 2>>"$LOG"; then
      log "DELETE worktree ${kb}KB $w"
    else
      log "FAILED worktree remove $w"
    fi
    FREED_KB=$((FREED_KB + ${kb:-0}))
  done
fi

# --- 3. gate-store runs -------------------------------------------------------------------------
if [ -n "$STORE_REAL" ] && [ -d "$STORE_REAL/runs" ]; then
  LIVE_BATCHES=$(cat "$QUEUE"/*.cmd "$QUEUE"/lanes/running/*.cmd "$HOME"/gate-queue/*.cmd 2>/dev/null \
    | grep -oE 'batch[0-9]+' | sort -u)
  for run in "$STORE_REAL"/runs/*/; do
    run=${run%/}
    name=$(basename "$run")
    held=""
    for b in $LIVE_BATCHES; do
      case "$name" in "$b"|"$b"[!0-9]*) held=$b ;; esac
    done
    if [ -n "$held" ]; then log "KEEP (a gate job names $held) $run"; continue; fi
    recent "$run" 2 $RUN_IDLE_MIN && continue
    for sub in "$run"/bins "$run"/rs-pair "$run"/ab "$run"/camp "$run"/board-*work; do
      [ -d "$sub" ] && delete gate-run "$sub"
    done
  done
fi

# --- 4. free space ------------------------------------------------------------------------------
FREE_GB=$(df -k "$HOME" | awk 'NR==2 {printf "%.0f", $4/1048576}')
log "sweep end: $([ $DRY = 1 ] && echo 'would free' || echo 'freed') $((FREED_KB / 1048576)) GB; free ${FREE_GB} GB (floor ${FLOOR_GB} GB)"
if [ "$FREE_GB" -lt "$FLOOR_GB" ]; then
  STAMP="$LOGDIR/disk-sweep.alerted"
  msg="disk-sweep on $(hostname -s): ${FREE_GB} GB free after the sweep, under the ${FLOOR_GB} GB floor; see $LOG"
  if [ $DRY = 1 ]; then
    log "WOULD-ALERT $msg"
  elif [ -n "$(find "$STAMP" -mmin -1440 2>/dev/null)" ]; then
    log "under the floor; alerted within the last day already"
  else
    if [ -n "${DISK_SWEEP_ALERT_CMD:-}" ]; then
      eval "$DISK_SWEEP_ALERT_CMD" '"$msg"' && touch "$STAMP"
    elif command -v null >/dev/null 2>&1; then
      null exchange broadcast --subject "disk low" --message "$msg" >/dev/null 2>&1 && touch "$STAMP"
    else
      log "ALERT (no exchange CLI on this machine) $msg"; touch "$STAMP"
    fi
    log "ALERT $msg"
  fi
fi
exit 0
