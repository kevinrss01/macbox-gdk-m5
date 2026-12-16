#!/bin/sh
# Exercise the production scan on synthetic command streams, without a GPU.
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/macbox-clamp-scan.XXXXXX")
trap 'rm -f "$tmp/check"; rmdir "$tmp"' EXIT
{
    printf '#include <assert.h>\n#include <stdint.h>\ntypedef uint64_t u64;\n'
    awk '/^\/\/ The command stream:/{found=1} found {print} found && /^};/{exit}' "$root/metal-bridge.sh"
    sed -n '/^static const u64 K_BARRIER_NO_IND =/p' "$root/metal-bridge.sh"
    sed -n '/^static u64 m4_render_clamp_count(/,/^}/p' "$root/metal-bridge-mtl4-cmd.sh"
    cat <<'SRC'
#define H(op, len) ((op) | ((u64)(len) << 16))
int main(void)
{
    u64 w[256] = {
        H(K_PASS, 53), [53] = H(K_INDIRECT, 17), 0, 1, 0, 16, 1,
        [70] = H(K_END_PASS, 1), H(K_BARRIER, 1) | K_BARRIER_NO_IND,
        H(K_PASS, 53), [125] = H(K_EXPAND_RECTS_INDIRECT, 9),
        [134] = H(K_INDIRECT, 17), 1, 2, 0, 20, 2,
        [151] = H(K_END_PASS, 1), H(K_BARRIER, 1),
        H(K_PASS, 53), [206] = H(K_INDIRECT, 17), 0, 3, 0, 16, 1,
        [223] = H(K_END_PASS, 1)
    };
    u64 end = 0, offsets[3] = {0};
#define COUNT(start, k) m4_render_clamp_count(w, 224, start, k, offsets, &end)
    assert(COUNT(53, 0) == 2 && end == 152);
    // Deliberately leave offsets zero. A redundant scan would find a job.
    assert(COUNT(125, 1) == 0 && end == 152);
    assert(COUNT(206, 2) == 1 && end == 224);
    end = 0;
    offsets[0] = 16;
    assert(COUNT(53, 0) == 1);
    offsets[0] = 0;
    w[58] = 0;
    end = 0;
    assert(COUNT(53, 0) == 1 && end == 152);
    w[58] = 1;
    w[135] = 2; // An indirect dispatch ends the region.
    end = 0;
    assert(COUNT(53, 0) == 1 && end == 134);
    assert(COUNT(206, 2) == 1 && end == 224);
    w[135] = 0;
    w[71] = H(K_COPY, 1);
    end = 0;
    assert(COUNT(53, 0) == 1 && end == 71);
    assert(COUNT(125, 1) == 1 && end == 152);
    // Even an empty pass belongs to the scanned region at the exact end.
    assert(COUNT(152, 2) == 0 && end == 152);
    end = 0;
    assert(m4_render_clamp_count(w, 54, 53, 0, offsets, &end) == 0 && end == 53);
    w[53] = 0;
    end = 0;
    assert(COUNT(53, 0) == 0 && end == 53);
}
SRC
} | "${CC:-cc}" -std=c11 -O2 -Wall -Wextra -Werror -x c - -o "$tmp/check"
"$tmp/check"
