#!/bin/zsh
# The before/after runs of item 3: two programs built from two worktrees, run
# in turn (before, after, after, before) inside one build slot on Kevin.
#   run.sh <worktree before> <worktree after> <log> <physics_bench arguments>
# The "before" program must have been built there already.
set -u
KB="${KAREN_ROOT:-$HOME/Projects/karen}/tools/kevin_build/kevin_build"
before=${1:t} after=${2:t} log=$3
cd $2; shift 3
CACHE=/d/kevin-build/worktree-cache/UnbrokenTechnology__latchengine
"$KB" run --timeout 170 --wait 3400 -- bash -c "
cargo build --release -p latch_core --example physics_bench --features tick_profile 2>&1 | tail -1
B=\$(ls $CACHE/$before-????????????????/release/examples/physics_bench.exe)
A=\$(ls $CACHE/$after-????????????????/release/examples/physics_bench.exe)
for run in before after after before; do
  echo \"RUN \$run\"
  if [ \$run = before ]; then \$B $*; else \$A $*; fi
done" > $log 2>&1
echo "$log: exit $?"
