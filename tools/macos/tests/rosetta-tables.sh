#!/bin/sh
# Rosetta frees an old table of indirect branches when a thread exits. The
# bridge's stopped thread has to keep them, take no processor time, and let the
# oldest go as it is renewed. Apple silicon with Rosetta only.
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
[ "$(uname -s)" = Darwin ] && arch -x86_64 /usr/bin/true 2> /dev/null && [ "$(sysctl -in hw.optional.arm64)" = 1 ] ||
    { echo "rosetta-tables: skipped (needs Rosetta)"; exit 0; }
tmp=$(mktemp -d "${TMPDIR:-/tmp}/macbox-rosetta-tables-test.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
code=$(sed -n '/^struct table_keeper {/,/^static void keep_rosetta_tables_once(void)$/p' "$root/metal-bridge-submit.sh")
[ -n "$code" ] || { echo "rosetta-tables: the bridge's code is gone" >&2; exit 1; }
once=$(sed -n '/^static void keep_rosetta_tables_once(void)$/,/^}/p' "$root/metal-bridge-submit.sh" | sed 1d)
{
    cat <<'C'
#include <mach/mach.h>
#include <mach/mach_vm.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/sysctl.h>
#include <unistd.h>
C
    printf '%s\n%s\n' "$code" "$once"
    cat <<'C'
static int tables(uint64_t *smallest)
{
    mach_vm_address_t a = 0; mach_vm_size_t n; natural_t depth = 0; int count = 0;
    vm_region_submap_info_data_64_t i; mach_msg_type_number_t c;
    *smallest = UINT64_MAX;
    for (;;) {
        c = VM_REGION_SUBMAP_INFO_COUNT_64;
        if (mach_vm_region_recurse(mach_task_self(), &a, &n, &depth, (vm_region_recurse_info_t)&i, &c)) return count;
        if (i.is_submap) { depth++; continue; }
        if (i.user_tag == VM_MEMORY_ROSETTA_INDIRECT_BRANCH_MAP) { count++; if (n < *smallest) *smallest = n; }
        a += n;
    }
}
static uint8_t *code_page; static long made;
static void run(long more)
{
    for (long end = made + more; made < end; made++) ((void (*)(void))(code_page + made * 16))();
}
static void *nothing(void *p) { return p; }
static void one_thread_exits(void) { pthread_t t; if (!pthread_create(&t, NULL, nothing, NULL)) pthread_join(t, NULL); }
static long used_us(void) { struct rusage u; getrusage(RUSAGE_SELF, &u); return (u.ru_utime.tv_sec + u.ru_stime.tv_sec) * 1000000L + u.ru_utime.tv_usec + u.ru_stime.tv_usec; }
int main(int argc, char **argv)
{
    int keep = argc > 1; uint64_t least, before; (void)argv;
    long most = 400000;
    code_page = mmap(NULL, most * 16, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    memset(code_page, 0xc3, most * 16);
    mprotect(code_page, most * 16, PROT_READ | PROT_EXEC);
    keeper_seconds = 2;
    if (keep) keep_rosetta_tables_once();
    run(20000);
    int grown = tables(&before);
    one_thread_exits();
    int left = tables(&least);
    if (!keep) { printf("without: %d tables, %d after a thread exits\n", grown, left); return left < grown ? 0 : 3; }
    if (left != grown || least != before) { fprintf(stderr, "FAIL: %d tables became %d\n", grown, left); return 1; }
    run(200000);
    grown = tables(&before);
    one_thread_exits();
    left = tables(&least);
    if (left != grown || least != before) { fprintf(stderr, "FAIL: %d tables became %d after growing\n", grown, left); return 1; }
    long spent = used_us();
    sleep(7);
    spent = used_us() - spent;
    one_thread_exits();
    int renewed = tables(&least);
    printf("with: %d tables kept, %d after renewal, %ld us of processor in 7 s\n", left, renewed, spent);
    if (renewed >= left) { fprintf(stderr, "FAIL: nothing was let go\n"); return 1; }
    if (spent > 500000) { fprintf(stderr, "FAIL: the stopped thread runs\n"); return 1; }
    return 0;
}
C
} > "$tmp/test.c"
xcrun clang -arch x86_64 -O2 -Wall -Wextra -Werror "$tmp/test.c" -o "$tmp/test"
"$tmp/test" || [ $? = 3 ] || exit 1
"$tmp/test" keep
MACBOX_ROSETTA_TABLES=0 "$tmp/test" keep 2> /dev/null && { echo "rosetta-tables: the switch does nothing" >&2; exit 1; }
echo "rosetta-tables: ok"
