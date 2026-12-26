# One checkout and one build folder that the workers' lane jobs use in turn, instead of a tree of 7 to 20 GB each. Source it:
#
#   . "$HOME/repos/gate-tools/scripts/gate/shared_build.sh" engine     # or: app
#   at <full sha>                                # the checkout stands there, clean of everything but what was built
#   run cargo test -p rustkit-engine --lib --features headless -- some_tests
#   halves test -p rustkit-engine --lib --features headless      # the whole suite: two halves side by side (two_halves.py), not in one row
#
# engine: tests of the engine and the crates below it. app: hiwave-app, its tests and builds. The job stands in the checkout then ($S).
# The folder belongs to this job until its shell ends, so what `run` tests was built from what stands there: `run` says the commit
# and the changed files first, and ends 97 when the checkout moved meanwhile. Copy a binary you need later: the next job builds over it.
# No wait for disk space in the job: the lanes start none below DISK_BUILD_MIN_GB, and one that waits keeps the only build place.
SHARED_KIND=$1
case "$SHARED_KIND" in engine|app) ;; *) echo "shared_build.sh: engine or app, not '$SHARED_KIND'"; exit 96 ;; esac
SHARED=${GATE_ARTIFACT_DIR:-${GATE_STATE_DIR:-$HOME/repos/gate-state}/artifacts}/shared-$SHARED_KIND
S=$SHARED/wt
export CARGO_TARGET_DIR=$SHARED/target CARGO_INCREMENTAL=0 RUST_MIN_STACK=8388608 GIT_TERMINAL_PROMPT=0

shared_born() { ps -o lstart= -p "$1" 2>/dev/null; }   # a pid alone may be another process by now

shared_take() {   # 30 minutes at most: the lanes run one build at a time, so nobody should be there
  local end=$((SECONDS + ${SHARED_WAIT_S:-1800})) who
  mkdir -p "$SHARED"
  until ( set -C; echo "$$ $(shared_born $$)" > "$SHARED/holder" ) 2>/dev/null; do
    who=$(cat "$SHARED/holder" 2>/dev/null)
    if [ -n "$who" ] && [ "$(shared_born "${who%% *}")" != "${who#* }" ]; then   # its job is gone
      mv "$SHARED/holder" "$SHARED/holder.$$" 2>/dev/null || continue
      # another one that waited was faster and this is its claim: it goes back
      [ "$(cat "$SHARED/holder.$$")" = "$who" ] || mv -n "$SHARED/holder.$$" "$SHARED/holder"
      rm -f "$SHARED/holder.$$"
      continue
    fi
    [ $SECONDS -lt $end ] || { echo "shared build ($SHARED_KIND): still in use by pid ${who%% *}"; return 1; }
    sleep 5
  done
}

at() {   # the full sha: a name would be what the clone took it for, not what it is by now
  SHARED_AT=""
  [[ $1 =~ ^[0-9a-f]{40}$ ]] || { echo "at: the full 40 characters, not '$1'"; return 2; }
  rm -f "$S/.git/index.lock"   # of a job that was killed: the checkout is ours now
  git -C "$S" fetch -q origin "$1" 2>/dev/null || git -C "$S" cat-file -e "$1^{commit}" 2>/dev/null || { echo "no commit $1"; return 2; }
  git -C "$S" checkout -q -f --detach "$1" && git -C "$S" clean -qffdx || { echo "no checkout of $1"; return 2; }
  SHARED_AT=$(git -C "$S" rev-parse HEAD) SHARED_SEEN="" SHARED_FILES=""
  echo "##### $SHARED_AT"
}

run() {   # a command that builds and tests, right here
  local files now rc
  [ -n "${SHARED_AT:-}" ] || { echo "at <commit> first"; return 97; }
  files=$(git -C "$S" status --porcelain -uall | cut -c4-)
  now=$(git -C "$S" diff HEAD | shasum; echo "$files")
  if [ "$now" != "$SHARED_SEEN" ]; then   # a file unpacked or put back with an old date would pass for one that is built already
    (cd "$S" && while IFS= read -r f; do [ -z "$f" ] || [ ! -e "$f" ] || touch "$f"; done <<< "$files"$'\n'"$SHARED_FILES")
    SHARED_SEEN=$now SHARED_FILES=$files
  fi
  echo "== at $(git -C "$S" rev-parse --short=9 HEAD)${files:+, changed: $(echo $files)}: $*"
  "$@"; rc=$?
  [ "$(git -C "$S" rev-parse HEAD)" = "$SHARED_AT" ] && [ "$(head -1 "$SHARED/holder" 2>/dev/null)" = "$$ $(shared_born $$)" ] ||
    { echo "the checkout moved meanwhile: no result"; return 97; }
  return $rc
}

SHARED_TOOLS=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
halves() { run python3 "$SHARED_TOOLS/two_halves.py" "$@"; }

shared_take || exit 96
[ -d "$S/.git" ] || { rm -rf "$S"; git clone -q --no-checkout "${SHARED_FROM:-$HOME/repos/gate-tools}" "$S" &&
  git -C "$S" remote set-url origin "${SHARED_ORIGIN:-https://github.com/hiwavebrowser/hiwave-macos.git}"; } || exit 96
if [ -d "$CARGO_TARGET_DIR" ] && [ "$(du -sk "$CARGO_TARGET_DIR" | cut -f1)" -gt $((${SHARED_MAX_GB:-40} * 1048576)) ]; then
  echo "shared build ($SHARED_KIND) over ${SHARED_MAX_GB:-40} GB: built again from cold"
  rm -rf "$CARGO_TARGET_DIR"
fi
cd "$S" || exit 96
