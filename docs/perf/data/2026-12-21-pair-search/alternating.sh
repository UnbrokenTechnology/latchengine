cd /Users/karen/.karen/work/job-9926
D=$PWD/docs/perf/data/2026-12-21-pair-search
CACHE=/d/kevin-build/worktree-cache/UnbrokenTechnology__latchengine
$HOME/Projects/karen/tools/kevin_build/kevin_build run --timeout 170 --wait 3400 -- bash -c "
cargo build --release -p latch_core --example physics_bench --features tick_profile 2>&1 | tail -1
B=\$(ls $CACHE/job-9926-base-????????????????/release/examples/physics_bench.exe)
A=\$(ls $CACHE/job-9926-????????????????/release/examples/physics_bench.exe)
for i in 1 2 3 4; do for run in before after after before; do echo \"RUN \$run\"; P=\$A; [ \$run = before ] && P=\$B
\$P curve --solvers order_free --sizes 100,200,500,1000,2000 --ticks 60 --repeats 2
\$P curve --solvers order_free --scenes mixed,slide,logs --sizes 20000 --threads 24 --ticks 15 --repeats 2; done; done
for run in before after after before; do echo \"RUN \$run\"; P=\$A; [ \$run = before ] && P=\$B
\$P profile --scenes pile,mixed,slide --sizes 500 --threads 24 --ticks 60 --repeats 5; done" > $D/kevin-alternating.log 2>&1
echo "alternating $?"
