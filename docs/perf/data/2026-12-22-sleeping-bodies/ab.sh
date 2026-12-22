#!/bin/bash
# Before (the base commit's sources in .bench-ab/base) and after (this
# worktree), in turn, in one session on one machine.
ALL="curve --sizes 1000,20000 --threads 1,0 --solvers order_free --ticks 50 --repeats 5"
SLEEPY="curve --scenes pile,strewn,sparse --sizes 2000,5000,10000,50000,100000 --threads 1,0 --solvers order_free --ticks 30 --repeats 3"
[ -f Cargo.lock ] && cp Cargo.lock .bench-ab/base/Cargo.lock
# The two source trees must not share build files: cargo names them alike.
if [ "${1:-}" != second ]; then
  cargo clean 2>&1 | tail -1
  rm -rf .bench-ab/target-base
fi
env | grep -i "^CARGO" | sed "s/^/# env /"
bench() { # side name args
  local side=$1 name=$2; shift 2
  echo "@@@ BEGIN $side-$name"
  if [ "$side" = before ]; then
    # Its own folders for everything cargo writes: cargo names the build files of the two trees alike.
    CARGO_TARGET_DIR="$PWD/.bench-ab/target-base" CARGO_BUILD_BUILD_DIR="$PWD/.bench-ab/target-base/build-dir" \
      cargo run --release --manifest-path .bench-ab/base/Cargo.toml -p latch_core --example physics_bench --features tick_profile -- "$@" 2>&1
  else
    cargo run --release -p latch_core --example physics_bench --features tick_profile -- "$@" 2>&1
  fi
  echo "@@@ END $side-$name exit $?"
}
if [ "${1:-}" = second ]; then
  # After the nearness test was rewritten in whole numbers: tests first, then the new build twice around the base.
  echo "@@@ BEGIN tests"
  cargo test --workspace --lib --bins --tests --no-fail-fast 2>&1
  echo "@@@ END tests exit $?"
  echo "@@@ BEGIN clippy"
  cargo clippy --workspace --lib --bins --tests 2>&1
  echo "@@@ END clippy exit $?"
  bench after all-3 $ALL
  bench before all-3 $ALL
  bench after sleepy-3 $SLEEPY
  bench before sleepy-3 $SLEEPY
  bench after all-4 $ALL
  bench after sleepy-4 $SLEEPY
  echo "@@@ BEGIN after-profile"
  cargo run --release -p latch_core --example physics_bench --features tick_profile -- profile --scenes pile,strewn,sparse --sizes 1000,20000 --ticks 30 --repeats 3 2>&1
  echo "@@@ END after-profile exit $?"
  exit 0
fi
for round in 1 2; do
  bench before all-$round $ALL
  bench after all-$round $ALL
  bench before sleepy-$round $SLEEPY
  bench after sleepy-$round $SLEEPY
done
echo "@@@ BEGIN after-profile"
cargo run --release -p latch_core --example physics_bench --features tick_profile -- profile --scenes pile,strewn,sparse --sizes 1000,20000 --ticks 30 --repeats 3 2>&1
echo "@@@ END after-profile exit $?"
echo "@@@ BEGIN tests"
cargo test --workspace --lib --bins --tests --no-fail-fast 2>&1
echo "@@@ END tests exit $?"
echo "@@@ BEGIN clippy"
cargo clippy --workspace --lib --bins --tests 2>&1
echo "@@@ END clippy exit $?"
