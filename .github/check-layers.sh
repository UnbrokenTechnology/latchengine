#!/usr/bin/env bash
set -euo pipefail

# Check the resolved graph, including renamed, target-specific and optional crates.
tree=$(cargo tree -p latch_core -p latch_net -p latch_services --target all --all-features --prefix none --format '{p}')
if grep -E '^(winit|gilrs|wgpu|cpal|latch_audio|latch_render|latch_runtime) ' <<<"$tree"; then
    echo "Core, intents and character rules must stay headless." >&2
    exit 1
fi
