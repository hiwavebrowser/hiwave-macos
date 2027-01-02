#!/bin/bash
# DISK-SWEEP: periodic (launchd, every 6 h by default) clean-up of build leftovers, so a machine does not fill up with cargo targets
# and old gate runs nobody removed (owner 2026-12-10: Aftermath kept filling up).
#
#   disk_sweep.sh [--dry-run]
#
# 1. Cargo targets: `target*` directories holding cargo's CACHEDIR.TAG or .rustc_info.json, under
#      $DISK_SWEEP_WORKTREES/*/          (default ~/Repos/.worktrees)
#      $DISK_SWEEP_GROK/**/  depth <= 4  (default ~/grok)
#      $DISK_SWEEP_C2X/*/                (default ~/c2x)
#    are deleted when nothing in them (to depth 3) changed for 12 h, unless the folder that holds
#    them is on the keep-list (disk_sweep.keep next to this script, or $DISK_SWEEP_KEEP) or busy: a
#    live process has its cwd there (lsof), or names it in its command line or environment
#    (`ps -Eww`, /proc/<pid>/environ on Linux, so a build with only CARGO_TARGET_DIR=<it> counts). Busy is checked again, fresh,
#    right before each deletion. A target* dir without cargo's files is never touched, nor is a
#    symlinked one (logged as SKIP (symlink)).
#    Busy means busy for a process of the SAME USER: on macOS `ps -E` and `lsof -d cwd` show the
#    environment and cwd of our own processes only. Builds, gates and agents all run as this user;
#    a cargo run by another user (or root) is protected only by the 12 h idle rule.
# 2. Worktrees are never removed (R2 on #1852: they free little and hold work). Clean worktrees
#    idle 7 days with no target are listed in the log (report only) as UNPUSHED (a detached HEAD
#    with commits on no branch or remote ref), DIRTY (changed or untracked files), IGNORED-FILES
#    (ignored files other than target*) or IDLE-CLEAN (none of those). Symlinks: SKIP (symlink).
# 3. Gate store ($HIWAVE_GATE_STORE, default ~/Library/Application Support/hiwave/gate-store):
#    in runs/<run>/ idle 2 days ($DISK_SWEEP_RUN_IDLE_MIN; 7 days before KEEP-RULES 2026-12-17), the heavy
#    subdirs bins/, rs-pair/, ab/, camp/ and board-*work/ are
#    deleted; logs, times.txt, state.json, *.toml and results files stay (after 14 days only the small text files: cleanup.py). A run whose batch any
#    queued, held or running job names (every *.cmd under each queue root, done/ excepted) is never
#    touched. Queue roots: $DISK_SWEEP_QUEUES (colon-separated), else $GATE_QUEUE_DIR, else
#    ~/Repos/gate-state/queue and ~/gate-queue; each is resolved through symlinks and read once.
#    FAIL CLOSED: when no queue root exists, the whole gate-store step is skipped and logged
#    ("SKIP gate store"), since a running job's batch could not be protected.
#    Landed batches are the batch merges on develop ($DISK_SWEEP_REPO, $DISK_SWEEP_DEVELOP_REF), never bank/
#    names. The runs of the two newest landed batches, and of any batch numbered past the newest landed one
#    (not landed yet), are never touched either; when no batch merge can be read, no run is touched.
#    bank/ itself is never touched. Only batchNNN names are matched; runs named otherwise (lane or PR
#    runs) are protected by the idle rule alone.
# 4. Every deletion is logged, with what it freed (from df), to $DISK_SWEEP_LOG (default
#    ~/Library/Logs/hiwave/disk-sweep.log). When free space is then under $DISK_SWEEP_FLOOR_GB
#    (default 60; 150 on Aftermath, set in its plist), one exchange alert is posted, at most once a
#    day ($DISK_SWEEP_ALERT_CMD, default `null exchange broadcast`).
#
# Safety: HOME and every root are checked up front, outside any subshell: unset, empty, relative,
# / or the home directory itself stops the run (exit 2, nothing deleted). Deletes only inside the
# roots, never follows a symlink, never kills anything. One sweep at a time: a mkdir lock holding
# the sweep's PID. It is stale only when that PID is dead or is not a disk_sweep (a reused PID), or
# when it has no PID after 10 minutes; a stale lock is taken over under a second mkdir marker, so
# two sweeps can't both take it.
set -u
DRY=0
case "${1:-}" in
  --dry-run) DRY=1 ;;
  "") ;;
  -h|--help) sed -n '2,33p' "$0"; exit 0 ;;
  *) echo "usage: $0 [--dry-run]" >&2; exit 2 ;;
esac
die() { echo "disk_sweep: refusing to run: $*" >&2; exit 2; }

# --- HOME and every path, checked here in the main shell (an error inside $(...) would not stop us)
[ -n "${HOME:-}" ] || die "HOME is unset or empty"
case "$HOME" in /*) ;; *) die "HOME is not absolute: $HOME" ;; esac
[ "$HOME" != "/" ] || die "HOME is /"
[ -d "$HOME" ] || die "HOME is not a directory: $HOME"
cd "$HOME" || die "cannot enter HOME"
HOME_REAL=$(pwd -P)
case "$HOME_REAL" in /?*) ;; *) die "HOME resolves to '$HOME_REAL'" ;; esac

# This script's own folder (its keep-list), before leaving the caller's directory.
case "$0" in /*) SELF=$0 ;; *) SELF=$OLDPWD/$0 ;; esac
HERE=$(cd "$(dirname "$SELF")" && pwd -P)
[ -n "$HERE" ] || die "cannot find this script's folder"
cd / || exit 2

WT_ROOT=${DISK_SWEEP_WORKTREES:-$HOME/Repos/.worktrees}
GROK_ROOT=${DISK_SWEEP_GROK:-$HOME/grok}
C2X_ROOT=${DISK_SWEEP_C2X:-$HOME/c2x}
STORE=${HIWAVE_GATE_STORE:-$HOME/Library/Application Support/hiwave/gate-store}
QUEUES=${DISK_SWEEP_QUEUES:-${GATE_QUEUE_DIR:-$HOME/Repos/gate-state/queue:$HOME/gate-queue}}
LOG=${DISK_SWEEP_LOG:-$HOME/Library/Logs/hiwave/disk-sweep.log}
KEEP_FILE=${DISK_SWEEP_KEEP:-$HERE/disk_sweep.keep}
REPO=${DISK_SWEEP_REPO:-$HOME/Repos/hiwave-macos}       # where develop's batch merges are read (landed batches)
DEV_REF=${DISK_SWEEP_DEVELOP_REF:-origin/develop}
FLOOR_GB=${DISK_SWEEP_FLOOR_GB:-60}
TARGET_IDLE_MIN=720       # 12 h
WORKTREE_IDLE_MIN=10080   # 7 days
RUN_IDLE_MIN=${DISK_SWEEP_RUN_IDLE_MIN:-2880}   # 2 days (KEEP-RULES 2026-12-17; was 7)
case "$FLOOR_GB" in ''|*[!0-9]*) die "DISK_SWEEP_FLOOR_GB is not a number: $FLOOR_GB" ;; esac
case "$RUN_IDLE_MIN" in ''|*[!0-9]*) die "DISK_SWEEP_RUN_IDLE_MIN is not a number: $RUN_IDLE_MIN" ;; esac
for v in "$WT_ROOT" "$GROK_ROOT" "$C2X_ROOT" "$STORE" "$LOG" "$KEEP_FILE"; do
  case "$v" in /?*) ;; *) die "a path is empty or relative: '$v'" ;; esac
done

# Each root: resolved in the main shell; / or HOME (or an empty resolution) stops the run.
ROOTS=(); GIVEN=()
WT_REAL=""; GROK_REAL=""; C2X_REAL=""; STORE_REAL=""
check_root() {  # check_root <var> <path>: sets <var> to the resolved path, or "" if it does not exist
  local real=""
  if [ -d "$2" ]; then
    cd "$2" || die "cannot enter root $2"
    real=$(pwd -P)
    cd / || exit 2
    [ -n "$real" ] && [ "$real" != "/" ] && [ "$real" != "$HOME_REAL" ] || die "root $2 resolves to '$real'"
    case "$real" in /?*) ;; *) die "root $2 resolves to '$real'" ;; esac
    ROOTS+=("$real"); GIVEN+=("${2%/}")
  fi
  eval "$1=\$real"
}
check_root WT_REAL "$WT_ROOT"
check_root GROK_REAL "$GROK_ROOT"
check_root C2X_REAL "$C2X_ROOT"
check_root STORE_REAL "$STORE"

LOGDIR=$(dirname "$LOG")
mkdir -p "$LOGDIR" || die "cannot create $LOGDIR"
log() { local line="[$(date '+%F %T')] $*"; echo "$line"; echo "$line" >> "$LOG"; }

# --- the lock: mkdir is atomic; the PID inside says who holds it; stale only when that PID is dead
LOCK="$LOGDIR/disk-sweep.lock.d"
LOCK_STALE_MIN=10
older_than() { [ -n "$(find "$1" -maxdepth 0 -mmin +"$2" 2>/dev/null)" ]; }
# lock_state: prints "live <pid>", "taking" (no PID yet, under 10 min) or "stale <why>".
lock_state() {
  local holder cmd
  holder=$(cat "$LOCK/pid" 2>/dev/null)
  case "$holder" in
    ''|*[!0-9]*)
      if older_than "$LOCK" $LOCK_STALE_MIN; then echo "stale no PID for over $LOCK_STALE_MIN min"; else echo taking; fi
      return ;;
  esac
  kill -0 "$holder" 2>/dev/null || { echo "stale PID $holder is dead"; return; }
  cmd=$(ps -p "$holder" -o command= 2>/dev/null)
  case "$cmd" in *disk_sweep*) echo "live $holder" ;; *) echo "stale PID $holder is not a sweep" ;; esac
}
take_lock() {
  if mkdir "$LOCK" 2>/dev/null; then echo $$ > "$LOCK/pid"; return 0; fi
  local st
  st=$(lock_state)
  case "$st" in
    live*) log "another sweep (PID ${st#live }) holds $LOCK; skipped"; return 1 ;;
    taking) log "lock $LOCK has no PID yet (being taken); skipped"; return 1 ;;
  esac
  # Stale. Take it over under a second marker: only the sweep whose mkdir wins may replace the
  # lock, and it checks again inside, so a lock another sweep has just taken is never removed.
  # A marker left by a sweep killed mid-takeover is itself stale after 10 minutes.
  local mark="$LOCK.takeover"
  if older_than "$mark" $LOCK_STALE_MIN; then rmdir "$mark" 2>/dev/null && log "stale takeover marker removed"; fi
  mkdir "$mark" 2>/dev/null || { log "lock $LOCK is being taken over by another sweep; skipped"; return 1; }
  st=$(lock_state)
  case "$st" in
    stale*)
      rm -rf "$LOCK"
      if mkdir "$LOCK" 2>/dev/null; then
        echo $$ > "$LOCK/pid"; rmdir "$mark"
        log "took over lock $LOCK (${st#stale })"; return 0
      fi ;;
  esac
  rmdir "$mark"
  log "lock $LOCK taken by another sweep; skipped"; return 1
}
take_lock || exit 0
trap '[ "$(cat "$LOCK/pid" 2>/dev/null)" = "$$" ] && rm -rf "$LOCK"' EXIT

[ -r "$KEEP_FILE" ] || die "no keep-list at $KEEP_FILE"
KEEP=$(sed -e 's/#.*//' -e 's/[[:space:]]*$//' -e '/^$/d' "$KEEP_FILE")
[ -n "$KEEP" ] || die "empty keep-list $KEEP_FILE"
KEEP_NL="
$KEEP
"
is_kept() { case "$KEEP_NL" in *"
$(basename "$1")
"*) return 0 ;; esac; return 1; }

# Live processes: every cwd (lsof) and every command line with its environment (ps -Eww). Linux's
# procps has no `ps -E`: there the environments come from /proc/<pid>/environ (our own processes'
# are the readable ones, as with macOS `ps -E`).
snapshot() { BUSY=$( { lsof -nP -d cwd -Fn 2>/dev/null | sed -n 's/^n//p'; { ps -Eww -axo command= 2>/dev/null || ps -ww -axo command= 2>/dev/null; }
  if [ -r /proc/self/environ ]; then for e in /proc/[0-9]*/environ; do tr '\0' '\n' < "$e" 2>/dev/null; done; fi; } ); }
busy_one() {
  awk -v p="$1" '{ l = $0 " "; if (index(l, p "/") || index(l, p " ") || index(l, p ":")) { f = 1; exit } } END { exit !f }' <<< "$BUSY"
}
is_busy() {  # is_busy <dir>: a live process is in it or names it, by its resolved path or by the
             # path under the root as configured (an environment names /var/..., not /private/var/...)
  busy_one "$1" && return 0
  local i
  for i in ${ROOTS[@]+"${!ROOTS[@]}"}; do
    case "$1" in "${ROOTS[$i]}"/*) [ "${GIVEN[$i]}" != "${ROOTS[$i]}" ] && busy_one "${GIVEN[$i]}${1#"${ROOTS[$i]}"}" && return 0 ;; esac
  done
  return 1
}

under_root() {  # the path's parent resolves inside one of the roots (never a root itself)
  local parent r
  parent=$(cd "$(dirname "$1")" 2>/dev/null && pwd -P) || return 1
  [ -n "$parent" ] || return 1
  for r in ${ROOTS[@]+"${ROOTS[@]}"}; do
    case "$parent/$(basename "$1")" in "$r"/?*) return 0 ;; esac
  done
  return 1
}

free_kb() { df -k "$HOME_REAL" | awk 'NR==2 {print $4}'; }
FREED_KB=0
delete() {  # delete <kind> <path> <owner>: the decision is made; check busy fresh, then remove
  local kind=$1 p=$2 owner=$3 before after kb
  [ -L "$p" ] && { log "SKIP symlink $p"; return; }
  under_root "$p" || { log "SKIP outside the roots $p"; return; }
  if [ $DRY = 1 ]; then
    kb=$(du -sk "$p" 2>/dev/null | awk '{print $1}')
    log "WOULD-DELETE $kind ${kb:-0}KB $p"
    FREED_KB=$((FREED_KB + ${kb:-0}))
    return
  fi
  snapshot
  if is_busy "$owner" || is_busy "$p"; then log "KEEP (busy at delete time) $p"; return; fi
  before=$(free_kb)
  if rm -rf -- "$p"; then
    after=$(free_kb)
    kb=$((after - before)); [ "$kb" -lt 0 ] && kb=0
    FREED_KB=$((FREED_KB + kb))
    log "DELETE $kind ${kb}KB $p"
  else
    log "FAILED $kind $p"
  fi
}

recent() { [ -n "$(find "$1" -maxdepth "$2" -mmin "-$3" -print 2>/dev/null | head -1)" ]; }
is_cargo_target() { [ -f "$1/CACHEDIR.TAG" ] || [ -f "$1/.rustc_info.json" ]; }

snapshot
log "sweep start$([ $DRY = 1 ] && echo ' (dry run)'): free $(( $(free_kb) / 1048576 )) GB"

# --- 1. cargo targets ---------------------------------------------------------------------------
sweep_targets() {  # sweep_targets <root> <maxdepth>
  [ -n "$1" ] && [ -d "$1" ] || return 0
  local t owner
  while IFS= read -r t; do
    owner=$(dirname "$t")
    is_cargo_target "$t" || { log "SKIP (not a cargo target) $t"; continue; }
    if is_kept "$owner"; then log "KEEP (keep-list) $t"; continue; fi
    if is_busy "$owner" || is_busy "$t"; then log "KEEP (busy) $t"; continue; fi
    recent "$t" 3 $TARGET_IDLE_MIN && continue
    delete target "$t" "$owner"
  done < <(find "$1" -mindepth 2 -maxdepth "$2" -type d -name 'target*' -prune -print 2>/dev/null)
  while IFS= read -r t; do
    log "SKIP (symlink) $t"
  done < <(find "$1" -mindepth 2 -maxdepth "$2" -type l -name 'target*' -print 2>/dev/null)
}
sweep_targets "$WT_REAL" 2
sweep_targets "$GROK_REAL" 4
sweep_targets "$C2X_REAL" 2

# --- 2. worktrees: report only ------------------------------------------------------------------
if [ -n "$WT_REAL" ]; then
  for w in "$WT_REAL"/*/; do
    w=${w%/}
    if [ -L "$w" ]; then log "SKIP (symlink) $w"; continue; fi
    [ -e "$w/.git" ] || continue
    is_kept "$w" && continue
    is_busy "$w" && continue
    recent "$w" 1 $WORKTREE_IDLE_MIN && continue
    admin=$(git -C "$w" rev-parse --absolute-git-dir 2>/dev/null)
    if [ -n "$admin" ] && [ -n "$(find "$admin/index" "$admin/HEAD" "$admin/logs/HEAD" -mmin -$WORKTREE_IDLE_MIN 2>/dev/null | head -1)" ]; then
      continue
    fi
    [ -n "$(find "$w" -mindepth 1 -maxdepth 1 -name 'target*' -print 2>/dev/null | head -1)" ] && continue
    status=$(git -C "$w" --no-optional-locks status --porcelain --ignored 2>/dev/null) || { log "SKIP (git status failed) $w"; continue; }
    changed=0; ignored=0
    while IFS= read -r line; do
      case "$line" in
        '') ;;
        '!! target'*) ;;
        '!! '*) ignored=$((ignored + 1)) ;;
        *) changed=$((changed + 1)) ;;
      esac
    done <<< "$status"
    # Commits HEAD reaches that no branch and no remote ref holds: lost if the worktree goes.
    unpushed=$(git -C "$w" --no-optional-locks rev-list --count HEAD --not --branches --remotes 2>/dev/null) || unpushed="?"
    detail="$changed changed paths, $ignored ignored (not target*)"
    if [ "$unpushed" != 0 ]; then
      log "UNPUSHED (report only) $w: $unpushed commit(s) on no branch or remote; $detail"
    elif [ "$changed" -gt 0 ]; then
      log "DIRTY (report only) $w: $detail"
    elif [ "$ignored" -gt 0 ]; then
      log "IGNORED-FILES (report only) $w: $detail"
    else
      log "IDLE-CLEAN (report only) $w"
    fi
  done
fi

# --- 3. gate-store runs -------------------------------------------------------------------------
# Queue roots, resolved through symlinks (~/gate-queue is a link to the real queue on Aftermath)
# and deduplicated by device and inode (aftermath's link resolves to .../repos/..., the real path
# is .../Repos/...: one folder on a case-insensitive disk). No root at all: fail closed, the gate
# store is not touched.
QROOTS_NL="
"
QKEYS=" "
IFS=: read -r -a QLIST <<< "$QUEUES"
for q in ${QLIST[@]+"${QLIST[@]}"}; do
  [ -n "$q" ] || continue
  case "$q" in /?*) ;; *) log "queue path is relative, ignored: '$q'"; continue ;; esac
  qr=$(cd "$q" 2>/dev/null && pwd -P) || qr=""
  if [ -z "$qr" ]; then log "queue dir missing: $q"; continue; fi
  qk=$(stat -f '%d:%i' "$qr" 2>/dev/null) || qk=$qr
  case "$QKEYS" in *" $qk "*) continue ;; esac
  QKEYS="$QKEYS$qk "
  QROOTS_NL="$QROOTS_NL$qr
"
done
if [ -n "$STORE_REAL" ] && [ -d "$STORE_REAL/runs" ] && [ "$QROOTS_NL" = "
" ]; then
  log "SKIP gate store: no queue root exists ($QUEUES); a running gate's batch can't be protected, so no run is touched"
  echo "disk_sweep: SKIP gate store: no queue root exists ($QUEUES)" >&2
elif [ -n "$STORE_REAL" ] && [ -d "$STORE_REAL/runs" ]; then
  LIVE_BATCHES=""
  while IFS= read -r q; do
    [ -n "$q" ] || continue
    log "queue root $q"
    LIVE_BATCHES="$LIVE_BATCHES $(find -L "$q" -name done -prune -o -type f -name '*.cmd' -print0 2>/dev/null \
      | xargs -0 cat 2>/dev/null | grep -oE 'batch[0-9]+' | sort -u | tr '\n' ' ')"
  done <<< "$QROOTS_NL"
  # Landed = a batch merge on develop ("Merge pull request #N from <org>/batch/NNN", first parent), read from
  # $DISK_SWEEP_REPO at $DISK_SWEEP_DEVELOP_REF; never from bank/ names, which hold eval entries too (R2 6397057983).
  # A stale fetch only makes the newest landed batch older, so more runs count as not landed: safe. When no batch
  # merge can be read, no run is touched (fail closed).
  LANDED=$(git -C "$REPO" log "$DEV_REF" --first-parent --merges -n 500 --format=%s 2>/dev/null \
    | sed -n 's|^Merge pull request #[0-9]* from [^ /]*/batch/\([0-9][0-9]*\)[a-z]*$|\1|p' | sort -n | tail -2 | tr '\n' ' ')
  NEWEST_LANDED=$(echo $LANDED | awk '{print $NF}')
  if [ -z "$NEWEST_LANDED" ]; then
    log "SKIP gate store runs: no landed batch could be read from $REPO $DEV_REF; no run is touched"
    RUNS_GLOB=""
  else
    log "landed batches kept whole: $LANDED; any batch past ${NEWEST_LANDED} is not landed yet and kept whole"
    RUNS_GLOB=runs
  fi
  for run in ${RUNS_GLOB:+"$STORE_REAL"/runs/*/}; do
    run=${run%/}
    [ -d "$run" ] && [ ! -L "$run" ] || continue
    name=$(basename "$run")
    held=""
    for b in $LIVE_BATCHES; do
      case "$name" in "$b"|"$b"[!0-9]*) held=$b ;; esac
    done
    if [ -n "$held" ]; then log "KEEP (a gate job names $held) $run"; continue; fi
    num=$(echo "$name" | sed -n 's/^batch\([0-9][0-9]*\).*/\1/p')
    if [ -n "$num" ]; then
      case " $LANDED " in *" $num "*) log "KEEP (one of the two newest landed batches) $run"; continue ;; esac
      if [ "$num" -gt "$NEWEST_LANDED" ]; then log "KEEP (batch $num is not landed yet) $run"; continue; fi
    fi
    recent "$run" 2 $RUN_IDLE_MIN && continue
    for sub in "$run"/bins "$run"/rs-pair "$run"/ab "$run"/camp "$run"/board-*work; do
      [ -d "$sub" ] && delete gate-run "$sub" "$run"
    done
  done
fi

# --- the budget: build folders together, old gate runs, saved baselines, job logs (scripts/gate/cleanup.py) -----------
CLEANUP="$HERE/cleanup.py"; [ -f "$CLEANUP" ] || CLEANUP="$HERE/../gate/cleanup.py"
if [ -n "${DISK_SWEEP_NO_BUDGET:-}" ] || [ ! -f "$CLEANUP" ] || [ "$QROOTS_NL" = "
" ] || [ ! -d "$HOME/repos/gate-state/queue" ]; then log "budget sweep skipped (no cleanup.py, or no job queue on this machine)"
else   # its paths come from this HOME alone: a caller's GATE_* (a gate running these tests) must not point it elsewhere
  DRY_ARG=""; [ $DRY = 1 ] && DRY_ARG=--dry-run
  env -u GATE_QUEUE_DIR -u GATE_ARTIFACT_DIR -u CLEANUP_ROOTS GATE_STATE_DIR="$HOME/repos/gate-state" HIWAVE_GATE_STORE="$STORE" \
    python3 "$CLEANUP" sweep $DRY_ARG > "$LOGDIR/disk-sweep.budget.out" 2>&1; BUDGET_RC=$?
  while IFS= read -r l; do log "budget: $l"; done < "$LOGDIR/disk-sweep.budget.out"
  [ $BUDGET_RC = 0 ] || log "BUDGET SWEEP FAILED (exit $BUDGET_RC); the nightly report says so too"
fi

# --- 3b. sg-bench / sg-* retention (7 days default, config-receipt path) -------------------------
SG_BENCH_DIR=${DISK_SWEEP_SG_BENCH_DIR:-$HOME/Repos/gate-state/sg-bench}
SG_RETENTION_DAYS=${DISK_SWEEP_SG_RETENTION_DAYS:-7}
case "$SG_RETENTION_DAYS" in ''|*[!0-9]*) die "DISK_SWEEP_SG_RETENTION_DAYS is not a number: $SG_RETENTION_DAYS" ;; esac
SG_RETENTION_MIN=$((SG_RETENTION_DAYS * 1440))
if [ -d "$SG_BENCH_DIR" ] && [ ! -L "$SG_BENCH_DIR" ]; then
  cd "$SG_BENCH_DIR" || die "cannot enter $SG_BENCH_DIR"
  SG_REAL=$(pwd -P)
  cd / || exit 2
  if [ -n "$SG_REAL" ] && [ "$SG_REAL" != "/" ] && [ "$SG_REAL" != "$HOME_REAL" ]; then
    for sg_entry in "$SG_REAL"/sg-*; do
      [ -e "$sg_entry" ] || continue
      if [ -L "$sg_entry" ]; then log "SKIP (symlink) $sg_entry"; continue; fi
      older_than "$sg_entry" "$SG_RETENTION_MIN" || continue
      if [ $DRY = 1 ]; then
        log "WOULD-DELETE sg-bench $sg_entry"
      else
        rm -rf "$sg_entry" && log "DELETED sg-bench $sg_entry"
      fi
    done
  fi
fi

# --- 4. free space ------------------------------------------------------------------------------
FREE_GB=$(( $(free_kb) / 1048576 ))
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
