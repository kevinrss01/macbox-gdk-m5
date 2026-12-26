#!/bin/sh
# Exercise the actual bridge's pure-C barrier helpers without Metal or assets.
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/macbox-barrier-test.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
{
    sh "$root/metal-barrier-batch.sh"
    echo 'typedef uint64_t u64; enum {'
    sed -n '/^    K_DISPATCH = 1,/,/^};/p; /^static const u64 K_BARRIER_NO_IND =/p; /^static u64 compute_fence_run(/,/^}/p' "$root/metal-bridge.sh"
    cat <<'C'
#include <assert.h>

int main(void)
{
    u64 w[60] = {K_BARRIER | (2u << 16), 42, K_BARRIER | (1u << 16),
                 K_INDIRECT | (17u << 16), 2, 1, 0, 12, 1, 0};
    assert(compute_fence_run(w, 20, 3, 1, 0, 1) == 3);
    assert(!compute_fence_run(w, 19, 3, 1, 0, 1));
    assert(!compute_fence_run(w, 20, 1, 1, 0, 1));
    assert(!compute_fence_run(w, 20, 3, 0, 0, 1));
    w[0] |= K_BARRIER_NO_IND;
    w[2] |= K_BARRIER_NO_IND;
    assert(!compute_fence_run(w, 20, 3, 1, 0, 1));
    assert(compute_fence_run(w, 20, 3, 1, 1, 1) == 3);
    w[2] &= ~K_BARRIER_NO_IND;
    for (int i = 4; i <= 9; i++) {
        if (i == 6 || i == 7) continue;
        w[i] ^= 1;
        assert(!compute_fence_run(w, 20, 3, 1, 0, 0));
        w[i] ^= 1;
    }
    w[3] = K_PASS | (53u << 16);
    assert(!compute_fence_run(w, 56, 3, 1, 0, 1));
    assert(compute_fence_run(w, 56, 3, 1, 0, 0) == 3);
    w[3] = K_UPLOAD | (14u << 16);
    assert(compute_fence_run(w, 17, 3, 1, 0, 1) == 3);
    w[3] = K_DISPATCH | (12u << 16);
    assert(!compute_fence_run(w, 15, 3, 1, 0, 0));
    assert(compute_fence_run(w, 3, 3, 1, 0, 0) == 3);
    assert(!compute_fence_run(w, 1, 3, 1, 0, 0));
    w[0] = K_BARRIER;
    assert(!compute_fence_run(w, 20, 3, 1, 0, 0));

    struct metal_barrier_batch batch = {0};
    assert(!metal_barrier_add(&batch, 0));
    assert(metal_barrier_add(&batch, 110));
    assert(metal_barrier_add(&batch, 110));
    assert(batch.count == 1);
    assert(metal_barrier_add(&batch, 120));
    assert(batch.count == 2);
    assert(batch.resources[0] == 110 && batch.resources[1] == 120);

    size_t before = batch.count;
    for (uintptr_t r = 1; r <= METAL_BARRIER_BATCH_MAX - before; r++)
        assert(metal_barrier_add(&batch, r));
    assert(batch.count == METAL_BARRIER_BATCH_MAX);
    assert(metal_barrier_add(&batch, 120));
    assert(!metal_barrier_add(&batch, 130));
    batch.count = before;  // Rejected batch must not consume its partial append.
    assert(!metal_barrier_contains(&batch, 1));
    assert(metal_barrier_contains(&batch, 120));
    batch.count = 0;  // A dispatch/new encoder invalidates earlier entries.
    assert(!metal_barrier_contains(&batch, 120));
    assert(metal_barrier_add(&batch, 120));

    assert(metal_barrier_scope_covers(3, 1));
    assert(metal_barrier_scope_covers(3, 3));
    assert(metal_barrier_scope_covers(2, 2));
    assert(!metal_barrier_scope_covers(2, 3));
    assert(!metal_barrier_scope_covers(1, 2));
    assert(!metal_barrier_scope_covers(0, 3));
    assert(metal_inline_copy_fill_aligned(1048576, 8 | 16));
    assert(!metal_inline_copy_fill_aligned(1048580, 8 | 16));
    assert(!metal_inline_copy_fill_aligned(1048575, 8 | 16));
    assert(!metal_inline_copy_fill_aligned(1048576, 8 | 17));
    assert(!metal_inline_copy_fill_aligned(0, 0));
    return 0;
}
C
} | "${CC:-cc}" -std=c11 -Wall -Wextra -Werror -x c - -o "$tmp/check"
"$tmp/check"

# Compile the actual Metal 4 mode selection and visibility expressions
# with distinct stand-in flag values. This only tests CPU-side policy.
cmd="$root/metal-bridge-mtl4-cmd.sh"
{
    cat <<'C'
#include <assert.h>
#include <stdlib.h>
#include <string.h>
typedef unsigned MTL4VisibilityOptions;
enum { MTL4VisibilityOptionDevice = 1, MTL4VisibilityOptionResourceAlias = 2 };
C
    sed -n '/^static int mtl4_sync_mode(void)$/,/^}$/p' "$cmd"
    echo 'int main(int argc, char **argv) {'
    sed -n '/^        const MTL4VisibilityOptions q_vis =/,/^        const MTL4VisibilityOptions bar_vis =/p' "$cmd"
    cat <<'C'
    assert(q_vis == 3 && bar_vis == 3);
    assert(argc == 2 && mtl4_sync_mode() == atoi(argv[1]));
    return 0;
}
C
} | "${CC:-cc}" -std=c11 -Wall -Wextra -Werror -x c - -o "$tmp/visibility"
unset MACBOX_MTL4_SYNC_MODE
"$tmp/visibility" 2
MACBOX_MTL4_SYNC_MODE=fence "$tmp/visibility" 1
MACBOX_MTL4_SYNC_MODE=queue "$tmp/visibility" 0
MACBOX_MTL4_SYNC_MODE=both "$tmp/visibility" 2
echo "metal-barrier-batch: ok"
