#!/bin/sh
# Exercise the bridge's attachment-liveness predicate on synthetic streams.
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/macbox-cb-stores.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
{
    printf '#include <assert.h>\n#include <stdint.h>\n#include <string.h>\ntypedef uint64_t u64;\n'
    awk '/^\/\/ The command stream:/{found=1} found {print} found && /^};/{exit}' "$root/metal-bridge.sh"
    sed -n '/^static u64 direct_render_end(/,/^}/p; /^static int adjacent_clear_kills_store(/,/^}/p; /^static int adjacent_clear_kills_color_store(/,/^}/p' "$root/metal-bridge-submit.sh"
    cat <<'SRC'
#define H(op, len) ((op) | ((u64)(len) << 16))
int main(void)
{
    u64 cur[52] = {[0] = 1, [48] = 128, [49] = 128};
    u64 w[90] = {H(K_DRAW, 6), 0, 0, 0, 0, 0, H(K_END_PASS, 1), H(K_PASS, 53)};
    u64 *next = w + 8;
    memcpy(next, cur, sizeof(cur));
    next[2] = 1;
    w[60] = H(K_DRAW, 6);
    w[66] = H(K_END_PASS, 1);
#define CHECK(words, limit) adjacent_clear_kills_color_store(cur, w, (words), 0, (limit))
    assert(CHECK(67, 67));
    assert(!CHECK(67, 7)); // a new clamp scan could read before clear
    assert(!CHECK(59, 67)); // truncated descriptor
    assert(!CHECK(66, 67)); // missing next pass end
    w[60] = H(K_INDIRECT, 6);
    assert(!CHECK(67, 67)); // possible compute/CB split
    w[60] = H(K_DRAW, 6);
    next[2] = 0;
    assert(!CHECK(67, 67)); // no overwrite
    next[2] = 2;
    assert(!CHECK(67, 67)); // undefined load does not prove a clear
    next[2] = 1;
    next[48] = 64;
    assert(!CHECK(67, 67)); // partial extent
    next[48] = cur[48];
    next[1] = 1;
    assert(!CHECK(67, 67)); // other mip
    next[1] = 0;
    next[0] = 2;
    assert(!CHECK(67, 67)); // another object, possibly an alias
    next[0] = 1;
    next[5] = 2;
    assert(!CHECK(67, 67)); // another attachment
    next[5] = 0;
    cur[44] = 2;
    assert(!CHECK(67, 67)); // stencil target
    cur[44] = 0;
    cur[2] = 256;
    assert(!CHECK(67, 67)); // no store to optimize
    cur[2] = 0;
    w[7] = H(K_BARRIER, 1);
    assert(!CHECK(67, 67)); // no intervening command, even a barrier
    w[7] = H(K_PASS, 53);
    w[60] = H(K_END_PASS, 1);
    assert(CHECK(61, 67));
    w[61] = H(K_PASS, 53);
    assert(!CHECK(67, 67)); // clear might be folded forward

    // A depth store needs a direct full clear of the same sole attachment.
    cur[40] = cur[0];
    cur[0] = 0;
    memcpy(next, cur, sizeof(cur));
    next[42] = 1;
    w[60] = H(K_DRAW, 6);
#define CHECK_DEPTH() adjacent_clear_kills_store(cur, w, 67, 0, 67, 40)
    assert(CHECK_DEPTH());
    assert(!CHECK(67, 67)); // no change to the color-only rule
    cur[42] = 256;
    assert(!CHECK_DEPTH()); // already discards
    cur[42] = 0;
    for (unsigned load = 0; load <= 2; load += 2) {
        next[42] = load;
        assert(!CHECK_DEPTH()); // Load and DontCare are not Clear
    }
    next[42] = 1;
    next[40]++;
    assert(!CHECK_DEPTH()); // distinct resource
    next[40]--;
    next[41] = 1ull << 16;
    assert(!CHECK_DEPTH()); // different slice
    next[41] = 1;
    assert(!CHECK_DEPTH()); // different mip
    next[41] = 0;
    next[49] /= 2;
    assert(!CHECK_DEPTH()); // partial clear
    next[49] = cur[49];
    for (unsigned i = 50; i <= 51; i++) {
        cur[i] = next[i] = 2;
        assert(!CHECK_DEPTH()); // multisampling / layered rendering
        cur[i] = next[i] = 0;
    }
    next[44] = 2;
    assert(!CHECK_DEPTH()); // next pass has stencil
    next[44] = 0;
    cur[44] = 2;
    assert(!CHECK_DEPTH()); // first pass has stencil
    cur[44] = 0;
    next[5 * 7] = 2;
    assert(!CHECK_DEPTH()); // next pass mixes color and depth
    next[5 * 7] = 0;
    cur[0] = 2;
    assert(!CHECK_DEPTH()); // first pass mixes color and depth
    cur[0] = 0;
    w[7] = H(K_BARRIER, 1);
    assert(!CHECK_DEPTH());
    w[7] = H(K_PASS, 53);
    w[60] = H(K_INDIRECT, 6);
    assert(!CHECK_DEPTH());
    w[60] = H(K_DRAW, 6);
    assert(!adjacent_clear_kills_store(cur, w, 67, 0, 7, 40)); // pending hoist
    assert(CHECK_DEPTH());
}
SRC
} | "${CC:-cc}" -x c -std=c11 -Wall -Wextra -Werror - -o "$tmp/check"
"$tmp/check"
