#!/bin/sh
# Manual check that a render stream reopened on the default endpoint follows
# the macOS output device. It plays a quiet tone through Wine and, every few
# seconds, closes the stream and opens a new one on the default endpoint, as
# a client does after its stream fails; the pitch alternates low and high.
#
# Start it on one output device and switch macOS to another while it plays
# (plug in or connect headphones, or pick another device in Sound settings).
# Every tone after the switch must come from the new device. A driver that
# pins reopened streams plays them on the device the run started on.
#
# Usage: coreaudio-follow-default-reopen.sh [streams] [milliseconds each]
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/../../.." && pwd)
wine=${WINE:-"$root/target/wine-cx/bin/wine"}
if [ ! -x "$wine" ] && [ -z "${WINE:-}" ]; then
    wine="$HOME/Library/Caches/macbox-gdk/target/wine-cx/bin/wine"
fi
[ -x "$wine" ] || { echo "Set WINE to the CrossOver wine executable." >&2; exit 1; }
wineserver="$(dirname -- "$wine")/wineserver"
[ -x "$wineserver" ] || { echo "Cannot find wineserver next to wine." >&2; exit 1; }
cc=${MINGW_CC:-x86_64-w64-mingw32-gcc}
tmp=$(mktemp -d "${TMPDIR:-/tmp}/macbox-coreaudio.XXXXXX")
export WINEPREFIX="$tmp/prefix"
export WINESERVER="$wineserver"
cleanup() {
    if [ -d "$WINEPREFIX" ]; then
        "$wineserver" -w
    fi
    rm -rf "$tmp"
}
trap cleanup EXIT

"$cc" -std=gnu11 -Wall -Wextra -Werror -O2 -x c - -lole32 -luuid -o "$tmp/probe.exe" <<'PROBE'
// Synthetic WASAPI probe. Each stream is a new client on the default endpoint.
#define COBJMACROS
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <initguid.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>

#define BUFFER_DURATION_100NS 2000000
#define LEVEL 0.08

static BOOL checked(const char *operation, HRESULT result)
{
    if (FAILED(result)) {
        fprintf(stderr, "%s failed: HRESULT 0x%08lx\n", operation, (unsigned long)result);
        return FALSE;
    }
    return TRUE;
}

static BOOL play(IMMDeviceEnumerator *enumerator, double hertz, DWORD milliseconds)
{
    IMMDevice *device = NULL;
    IAudioClient *client = NULL;
    IAudioRenderClient *render = NULL;
    WAVEFORMATEX format = {.wFormatTag = WAVE_FORMAT_IEEE_FLOAT, .nChannels = 2,
                           .nSamplesPerSec = 48000, .wBitsPerSample = 32};
    UINT32 capacity = 0;
    BOOL ok = FALSE;

    format.nBlockAlign = format.nChannels * sizeof(float);
    format.nAvgBytesPerSec = format.nSamplesPerSec * format.nBlockAlign;
    if (!checked("IMMDeviceEnumerator::GetDefaultAudioEndpoint",
                 IMMDeviceEnumerator_GetDefaultAudioEndpoint(enumerator, eRender, eConsole,
                                                             &device)) ||
        !checked("IMMDevice::Activate", IMMDevice_Activate(device, &IID_IAudioClient,
                   CLSCTX_INPROC_SERVER, NULL, (void **)&client)) ||
        !checked("IAudioClient::Initialize",
                 IAudioClient_Initialize(client, AUDCLNT_SHAREMODE_SHARED,
                                         AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                                         BUFFER_DURATION_100NS, 0, &format, NULL)) ||
        !checked("IAudioClient::GetBufferSize", IAudioClient_GetBufferSize(client, &capacity)) ||
        !checked("IAudioClient::GetService",
                 IAudioClient_GetService(client, &IID_IAudioRenderClient, (void **)&render)) ||
        !checked("IAudioClient::Start", IAudioClient_Start(client))) {
        goto cleanup;
    }

    double phase = 0.0;
    double step = 2.0 * 3.14159265358979323846 * hertz / format.nSamplesPerSec;
    ULONGLONG deadline = GetTickCount64() + milliseconds;
    while (GetTickCount64() < deadline) {
        UINT32 padding = 0;
        BYTE *bytes = NULL;
        if (!checked("IAudioClient::GetCurrentPadding",
                     IAudioClient_GetCurrentPadding(client, &padding))) goto cleanup;
        UINT32 room = capacity - padding;
        if (room) {
            if (!checked("IAudioRenderClient::GetBuffer",
                         IAudioRenderClient_GetBuffer(render, room, &bytes))) goto cleanup;
            float *samples = (float *)bytes;
            for (UINT32 i = 0; i < room; ++i) {
                float sample = (float)(sin(phase) * LEVEL);
                phase += step;
                samples[2 * i] = sample;
                samples[2 * i + 1] = sample;
            }
            if (!checked("IAudioRenderClient::ReleaseBuffer",
                         IAudioRenderClient_ReleaseBuffer(render, room, 0))) goto cleanup;
        }
        Sleep(20);
    }
    ok = TRUE;

cleanup:
    if (client) IAudioClient_Stop(client);
    if (render) IAudioRenderClient_Release(render);
    if (client) IAudioClient_Release(client);
    if (device) IMMDevice_Release(device);
    return ok;
}

int main(int argc, char **argv)
{
    int streams = argc > 1 ? atoi(argv[1]) : 12;
    int milliseconds = argc > 2 ? atoi(argv[2]) : 5000;
    if (argc > 3 || streams < 1 || milliseconds < 1) {
        fprintf(stderr, "usage: wasapi_reopen_probe.exe [streams] [milliseconds each]\n");
        return 2;
    }

    IMMDeviceEnumerator *enumerator = NULL;
    int status = 1;
    if (!checked("CoInitializeEx", CoInitializeEx(NULL, COINIT_MULTITHREADED))) return status;
    if (!checked("CoCreateInstance(MMDeviceEnumerator)",
                 CoCreateInstance(&CLSID_MMDeviceEnumerator, NULL, CLSCTX_INPROC_SERVER,
                                  &IID_IMMDeviceEnumerator, (void **)&enumerator))) {
        goto cleanup;
    }
    for (int i = 0; i < streams; ++i) {
        printf("Stream %d of %d: %s tone\n", i + 1, streams, i % 2 ? "high" : "low");
        fflush(stdout);
        if (!play(enumerator, i % 2 ? 660.0 : 440.0, (DWORD)milliseconds)) goto cleanup;
    }
    puts("Done: every tone after the output switch should have come from the new device");
    status = 0;

cleanup:
    if (enumerator) IMMDeviceEnumerator_Release(enumerator);
    CoUninitialize();
    return status;
}
PROBE

# An isolated prefix leaves the installed runtime and user prefixes alone.
WINEDEBUG=-all WINEMSYNC=1 \
    WINEDLLOVERRIDES='mscoree,mshtml=;winedbg.exe=d;winemenubuilder.exe=d' \
    "$wine" "$tmp/probe.exe" "$@"
