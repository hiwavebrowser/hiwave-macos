#!/bin/bash
set -u
cd "$(dirname "$0")"
P=<census2x pages dir>
R=<checkout with tools/stress>
HK=$PWD/bin/parity-capture-hooks-a50b657db
FX=$PWD/bin/parity-capture-flreuse-v2
run() { tag=$1; shift; b=$1; shift; for f in elements-load-2x elements-script-2x; do env "$@" timeout 900 python3 profile_run.py --binary $b --pages $P --file $f --out runs/$tag-$f --repo $R --limit 150 --hooks; done; }
for r in 3 4; do
  run flr-b$r $HK RUST_LOG=warn,rustkit_engine=info
  run flr-f$r $FX RUST_LOG=warn,rustkit_engine=info
done
run flr-fv $FX RUST_LOG=warn,rustkit_engine=info RUSTKIT_FORCED_REUSE=verify
echo BATCH4-DONE
