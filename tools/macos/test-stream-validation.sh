#!/bin/sh
# Compile only the CPU record validator, with no Metal frameworks or device.
set -eu
cd "$(dirname "$0")/../.."
tmp=$(mktemp -d "${TMPDIR:-/tmp}/macbox-validation.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
# Generate headers with the real Rust writer. Only record framing crosses
# the pipe, never pointers or other payloads. Nothing creates a GPU device.
cp tools/macos/test-stream-records.rs "$tmp/main.rs"
cp crates/gdk-gpu/src/metal/stream.rs crates/gdk-gpu/src/pipeline/cadence.rs "$tmp/"
rustc --edition 2024 --cfg test "$tmp/main.rs" -o "$tmp/write"
"$tmp/write" > "$tmp/headers"
{
    cat <<'C'
#include <assert.h>
#include <stdint.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stddef.h>
#include <string.h>
typedef uint64_t u64;
C
    awk '/^\/\/ The command stream: 64-bit words/{p=1} p{print} p && /^};/{exit}' tools/macos/metal-bridge.sh
    awk '/^static _Atomic int failed_gpu_work;/{p=1} /^static os_unfair_lock shared_event_lock/{p=0} p{print}' tools/macos/metal-bridge.sh
    awk '/^struct submit_args /{p=1} /^#include "mtl4_cmd.h"/{p=0} p{print}' tools/macos/metal-bridge-submit.sh
    cat <<'C'
#define H(kind, n) ((u64)(kind) | ((u64)(n) << 16))
static unsigned dispatched;
static void check(const u64 *w, size_t count, size_t valid_words)
{
    struct submit_args a = {.stream=(uintptr_t)w, .words=count, .ok=1, .drains=3, .drain_empty=5, .drain_ns=7};
    int ok = validate_submit_stream(&a);
    if (ok) dispatched++;
    assert(ok == (count == valid_words));
    if (!ok) {
        assert(!a.ok && a.bad == valid_words && !a.drains && !a.drain_empty && !a.drain_ns);
        assert(a.serial >> 32 == 0xDEAD0001);
        if (w) assert((a.serial & 0xffffff) == (w[valid_words] & 0xffffff));
    }
}
int main(void)
{
    u64 emitted[4096];
    size_t words = fread(emitted, sizeof(u64), 4096, stdin);
    assert(words > 0 && words < 4096 && feof(stdin) && !ferror(stdin));
    check(emitted, words, words);
    check(NULL, 0, 0);
    check(NULL, 1, 0);
    // Unknown or truncated tail after a valid prefix, including a split
    // and a temporal operation. No prefix is dispatched on rejection.
    u64 data[1024] = {0};
    size_t i=0;
    for (unsigned r=0; r<2; r++) {
        for (unsigned j=0; j<17; j++) {
            data[i] = H(K_DETILE_UPLOAD, 14); i += 14;
            data[i++] = H(K_BARRIER, 1);
        }
        if (!r) {
            assert(i==255);
            data[i]=H(0xff,1);
            check(data,i+1,i);
            data[i] = H(K_TEMPORAL_UPSCALE, 16); i += 16;
        }
    }
    assert(i==526);
    check(data, i, i);
    unsigned previous=dispatched;
    for (unsigned kind=0; kind<=0xffff; kind++) {
        if ((kind >= 1 && kind <= 23) || (kind >= 25 && kind <= 35)) continue;
        data[i]=H(kind,1);
        check(data, i+1, i);
    }
    data[i]=H(K_DISPATCH,12);
    check(data, i+11, i);
    data[i]=H(K_BARRIER,0);
    check(data, i+1, i);
    assert(dispatched==previous);

    // All fixed-length opcodes, ignoring flags in high header bits.
    const unsigned legal[] = {0,12,1,6,5,53,1,3,8,2,2,3,3,6,6,9,7,14,14,11,16,17,2,6,0,8,9,7,16,7,8,14,14,7,2,4};
    for (unsigned k=1; k<=35; k++) {
        if (k==24) continue;
        u64 rec[70] = {0};
        rec[0]=H(k,legal[k]) | ((u64)1<<36);
        check(rec,legal[k],legal[k]);
        for (unsigned j=1; j<legal[k]; j++) check(rec,j,0);
        rec[0]=H(k,legal[k]+1);
        if (k!=K_BARRIER) check(rec,legal[k]+1,0);
        rec[0]=H(k,0);
        check(rec,1,0);
    }
    for (unsigned n=0; n<=17; n++) {
        for (unsigned k=0; k<4; k++) {
            unsigned tag[]={K_VIEWPORTS,K_SCISSORS,K_VERTEX_BUFFERS,K_EXPAND_RECTS_INDIRECT};
            unsigned stride[]={3,2,4,1};
            unsigned count=k==3 ? 6 : 1;
            unsigned len=(k==3 ? 9 : 2)+stride[k]*n;
            u64 rec[72]={H(tag[k],len)};
            rec[count]=n;
            check(rec,len,n<=16?len:0);
            rec[count]=UINT64_MAX;
            check(rec,len,0);
            rec[0]=H(tag[k],1);
            check(rec,1,0);
        }
    }
    for (unsigned n=1; n<=10; n++) {
        u64 rec[10]={H(K_BARRIER,n)};
        check(rec,n,n<=9?n:0);
    }
    data[i]=H(K_DRAIN,2);
    check(data,i+2,i+2);
    data[i+2]=H(0xff,1);
    check(data,i+3,i+2);
    struct submit_args retry={.stream=(uintptr_t)data, .words=i, .ok=1, .serial=777};
    assert(!reject_after_gpu_error(&retry));
    stop_gpu_submissions();
    stop_gpu_submissions();
    assert(gpu_submission_blocked());
    assert(reject_after_gpu_error(&retry));
    assert(!retry.ok && retry.serial==0xDEAD000200000000ull);
    puts("CPU stream validation and fault latch passed");
    return 0;
}
C
} > "$tmp/check.c"
cc -std=c11 -O2 -Wall -Wextra -Werror "$tmp/check.c" -o "$tmp/check"
"$tmp/check" < "$tmp/headers"
