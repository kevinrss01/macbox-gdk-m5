#!/bin/sh
# Check which render streams follow the macOS default output device. The
# decision code is taken from coreaudio-follow-default-output.patch and
# coreaudio-follow-default-reopen.patch and built natively with a stub for the
# macOS default device query: no Wine, no audio devices, no sound.
# tools/macos/tests/coreaudio-follow-default-reopen.sh is the manual check
# with real devices.
#
# Usage: coreaudio-follow-default-decision.sh [output-patch reopen-patch]
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/../../.." && pwd)
patches="$root/tools/macos/patches"
output_patch=${1:-"$patches/coreaudio-follow-default-output.patch"}
reopen_patch=${2:-"$patches/coreaudio-follow-default-reopen.patch"}
for p in "$output_patch" "$reopen_patch"; do
    [ -r "$p" ] || { echo "Cannot read $p" >&2; exit 1; }
done
cc=${CC:-cc}
tmp=$(mktemp -d "${TMPDIR:-/tmp}/macbox-follow-default.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# The patched side of each hunk: context and added lines without their
# prefix. A piece that runs across two hunks hits the #error line.
patched() {
    awk '/^@@ / { print "#error hunk boundary in an extracted piece"; h = 1; next }
         !h || /^[-\\]/ { next }
         { print substr($0, 2) }' "$1" > "$2"
}
patched "$output_patch" "$tmp/output.txt"
patched "$reopen_patch" "$tmp/reopen.txt"

# extract <piece> <patch> <awk program>
extract() {
    case $2 in
    output) src=$output_patch ;;
    reopen) src=$reopen_patch ;;
    esac
    awk "$3" "$tmp/$2.txt" > "$tmp/$1.c"
    [ -s "$tmp/$1.c" ] || { echo "Cannot find $1 in $src" >&2; exit 1; }
}
extract opt_out output '/^static BOOL follow_default_output\(void\)$/ { f = 1 } f { print } f && /^}$/ { exit }'
extract listed reopen '/^static AudioDeviceID listed_default_output /'
extract to_current reopen '/^static AudioDeviceID listed_default_to_current\(EDataFlow flow, AudioDeviceID id\)$/ { f = 1 } f { print } f && /^}$/ { exit }'
# The default-endpoint step of the endpoint listing loop.
extract list_step reopen '/^        if\(info\[i\]\.id == default_id\)\{$/ { f = 1 } f { print } f && /^        }$/ { exit }'
# Stream creation: where the device is set, then the follow decision.
extract setup reopen '/^    stream->dev_id = dev_id_from_device\(params->device\);$/ { f = 1 } f { print } f && /^    stream->share = params->share;$/ { exit }'
extract create output '/^    stream->follow_default = / { f = 1 } f { print } f && /;$/ { exit }'

cat > "$tmp/test.c" <<'C'
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* The few CoreAudio and Wine names the decision code uses. */
typedef uint32_t AudioDeviceID;
enum { kAudioObjectUnknown = 0 };
typedef int BOOL;
#define TRUE 1
#define FALSE 0
typedef enum { eRender, eCapture, eAll } EDataFlow;

/* Stub for the macOS default output device query. */
static AudioDeviceID system_default = kAudioObjectUnknown;
static AudioDeviceID default_output_dev_id(void)
{
    return system_default;
}

#include "listed.c"
#include "opt_out.c"
#include "to_current.c"

struct coreaudio_stream {
    EDataFlow flow;
    AudioDeviceID dev_id;
    BOOL follow_default;
    int flags, share;
};

/* Stub: the tests name devices by id. */
static AudioDeviceID dev_id_from_device(AudioDeviceID device)
{
    return device;
}

/* Report the endpoints to mmdevapi; returns the index of the default one. */
static unsigned int list_endpoints(EDataFlow flow, AudioDeviceID default_id,
                                   const AudioDeviceID *ids, unsigned int count)
{
    struct { AudioDeviceID id; } info[8];
    struct { EDataFlow flow; unsigned int default_idx; } list = { flow, 0 }, *params = &list;
    unsigned int i;

    for (i = 0; i < count; i++) info[i].id = ids[i];
    for (i = 0; i < count; i++) {
#include "list_step.c"
    }
    return list.default_idx;
}

/* Create a stream on a device: whether it follows the macOS default, and
 * the device it is opened on. */
static BOOL open_stream(EDataFlow flow, AudioDeviceID device, AudioDeviceID *opened)
{
    struct { EDataFlow flow; AudioDeviceID device; int flags, share; } create = { flow, device, 0, 0 },
        *params = &create;
    struct coreaudio_stream new_stream = { eAll, kAudioObjectUnknown, FALSE, 0, 0 }, *stream = &new_stream;
#include "setup.c"
#include "create.c"
    if (opened) *opened = stream->dev_id;
    return stream->follow_default;
}

static BOOL stream_follows(EDataFlow flow, AudioDeviceID device)
{
    return open_stream(flow, device, NULL);
}

static long opened_on(EDataFlow flow, AudioDeviceID device)
{
    AudioDeviceID opened;
    open_stream(flow, device, &opened);
    return opened;
}

enum { A = 101, B = 102, C = 103, MIC = 201 };
static int failures;

static void expect(const char *what, long got, long want)
{
    printf("%s - %s\n", got == want ? "ok" : "FAIL", what);
    if (got != want) failures++;
}

static void env(const char *value)
{
    if (value) setenv("MACBOX_AUDIO_FOLLOW_DEFAULT", value, 1);
    else unsetenv("MACBOX_AUDIO_FOLLOW_DEFAULT");
}

int main(void)
{
    static const AudioDeviceID outputs[] = { A, B }, inputs[] = { MIC };
    static const char *const on[] = { "1", "", "00", "no" };
    unsigned int i;
    char what[96];

    env(NULL);
    expect("nothing listed, no macOS default: unknown device stays pinned", stream_follows(eRender, C), FALSE);
    /* coreaudio-follow-default-output.patch compares the stream's device
     * with the macOS default, and both are unknown here. */
    expect("nothing listed, no macOS default: kAudioObjectUnknown follows (unknown == unknown)",
           stream_follows(eRender, kAudioObjectUnknown), TRUE);
    system_default = A;
    expect("nothing listed, macOS default A: A follows", stream_follows(eRender, A), TRUE);
    expect("nothing listed, macOS default A: unknown device stays pinned", stream_follows(eRender, C), FALSE);

    expect("render listing reports A as default", list_endpoints(eRender, A, outputs, 2), 0);
    expect("listed A, macOS default A: A follows", stream_follows(eRender, A), TRUE);
    expect("listed A, macOS default A: B stays pinned", stream_follows(eRender, B), FALSE);

    system_default = B;
    expect("switched to B, not listed again: A follows", stream_follows(eRender, A), TRUE);
    expect("switched to B, not listed again: B follows", stream_follows(eRender, B), TRUE);
    expect("switched to B, not listed again: a stream on A is opened on B", opened_on(eRender, A), B);
    expect("switched to B, not listed again: unknown device stays pinned", stream_follows(eRender, C), FALSE);
    expect("switched to B: kAudioObjectUnknown stays pinned", stream_follows(eRender, kAudioObjectUnknown), FALSE);

    expect("capture listing reports its own default", list_endpoints(eCapture, MIC, inputs, 1), 0);
    expect("after capture listing: A still follows", stream_follows(eRender, A), TRUE);
    expect("after capture listing: capture device does not count", stream_follows(eRender, MIC), FALSE);
    expect("capture stream never follows", stream_follows(eCapture, B), FALSE);

    env("0");
    expect("MACBOX_AUDIO_FOLLOW_DEFAULT=0: listed A stays pinned", stream_follows(eRender, A), FALSE);
    expect("MACBOX_AUDIO_FOLLOW_DEFAULT=0: macOS default B stays pinned", stream_follows(eRender, B), FALSE);
    expect("MACBOX_AUDIO_FOLLOW_DEFAULT=0: a stream on A is opened on A", opened_on(eRender, A), A);
    for (i = 0; i < sizeof(on) / sizeof(*on); i++) {
        env(on[i]);
        snprintf(what, sizeof(what), "MACBOX_AUDIO_FOLLOW_DEFAULT=\"%s\": A and B follow", on[i]);
        expect(what, stream_follows(eRender, A) && stream_follows(eRender, B), TRUE);
    }
    env(NULL);

    expect("render listing after the switch reports B as default", list_endpoints(eRender, B, outputs, 2), 1);
    expect("listed B again: B follows", stream_follows(eRender, B), TRUE);
    expect("listed B again: A stays pinned", stream_follows(eRender, A), FALSE);
    expect("listed B again: a stream on A is opened on A", opened_on(eRender, A), A);
    expect("listed B again: unknown device stays pinned", stream_follows(eRender, C), FALSE);
    env("0");
    expect("listed B again, MACBOX_AUDIO_FOLLOW_DEFAULT=0: B stays pinned", stream_follows(eRender, B), FALSE);
    env(NULL);

    if (failures) {
        printf("FAIL: %d follow-default decision checks\n", failures);
        return 1;
    }
    puts("PASS: follow-default decision checks");
    return 0;
}
C

# A piece the patches no longer call must fail the checks, not the build.
"$cc" -std=gnu11 -Wall -Wextra -Werror -Wno-unused-function -O2 -I"$tmp" "$tmp/test.c" -o "$tmp/test"
"$tmp/test"
