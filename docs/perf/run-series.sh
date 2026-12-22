#!/bin/zsh
# The series behind RESULTS.md, on Kevin (the build machine), one run after
# another; each writes docs/perf/data/<name>.log. From the repository root:
#   docs/perf/run-series.sh [--local]
# --local runs the same on this machine (prefix "local-" instead of "kevin-").
# The whole series takes about an hour on Kevin.
set -u
cd "$(dirname "$0")/../.."
D=docs/perf/data
mkdir -p $D
if [[ "${1:-}" == "--local" ]]; then
  PREFIX=local
  launch() { cargo run --release -p latch_core --example physics_bench --features tick_profile -- "$@"; }
else
  PREFIX=kevin
  KB="${KAREN_ROOT:-$HOME/Projects/karen}/tools/kevin_build/kevin_build"
  launch() { "$KB" run --timeout 170 --wait 1800 -- cargo run --release -p latch_core --example physics_bench --features tick_profile -- "$@"; }
fi
run() { # name, then physics_bench arguments
  local name=$1; shift
  launch "$@" > $D/$PREFIX-$name.log 2>&1
  echo "$PREFIX-$name exit $?" >> $D/progress.txt
}
: > $D/progress.txt
run curve-small curve --sizes 100,200,500,1000,2000,5000,10000,20000 --ticks 50 --repeats 5
run profile profile --sizes 100,1000,5000,20000 --ticks 30 --repeats 3
run rollback rollback --scenes mixed,pile,strewn,slide --sizes 100,1000,5000,20000 --ticks 30
run curve-big curve --sizes 50000,100000 --ticks 30 --repeats 3
run profile-big profile --sizes 100000 --ticks 20 --repeats 2
run spatial curve --scenes pile,mixed,slide --sizes 1000,5000,20000,100000 --ticks 30 --repeats 3 --order spatial --solvers order_free
run threads curve --scenes pile,mixed,slide --sizes 5000,20000 --threads 1,2,4,8,12,24 --ticks 30 --repeats 3 --solvers order_free
echo done >> $D/progress.txt
