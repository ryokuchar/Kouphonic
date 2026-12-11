/* GPL-3.0-only. Diagnostic for the exact configured archive; not Application
 * admission. Official raw .bit records contain big-endian length/final range. */
#define _CRT_SECURE_NO_WARNINGS
#include <opus_multistream.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <math.h>
#include <wchar.h>
#include <windows.h>
#include "kp_heap.h"

extern unsigned kp_opus_avutil_allocator_v1(void);
extern void av_max_alloc(size_t size);
static uint8_t packet[8192];
static float pcm[5760 * 2];
static int16_t out[5760 * 2];
static uint32_t be32(const uint8_t *p) {
    return (uint32_t)p[0] << 24 | (uint32_t)p[1] << 16 |
           (uint32_t)p[2] << 8 | p[3];
}

int main(int argc, char **argv) {
    if (argc != 4 || kp_opus_avutil_allocator_v1() != 1) return 2;
    wchar_t exe[32768], dll[32768];
    if (!GetModuleFileNameW(NULL, exe, 32768) ||
        !GetModuleFileNameW(GetModuleHandleW(L"avutil-60.dll"), dll, 32768)) return 2;
    wchar_t *end = wcsrchr(exe, L'\\');
    if (!end) return 2;
    end[1] = 0;
    if (wcsncmp(exe, dll, wcslen(exe)) || wcscmp(dll + wcslen(exe), L"avutil-60.dll")) return 2;
    av_max_alloc(8u * 1024u * 1024u);
    const int channels = atoi(argv[1]);
    if (channels != 1 && channels != 2) return 2;
    FILE *input = fopen(argv[2], "rb"), *output = fopen(argv[3], "wbx");
    if (!input || !output) return 2;
    const unsigned char mapping[2] = {0, 1};
    int error = OPUS_OK;
    OpusMSDecoder *decoder = opus_multistream_decoder_create(
        48000, channels, 1, channels - 1, mapping, &error);
    if (!decoder || error != OPUS_OK) return 2;
    if (opus_multistream_decoder_ctl(decoder, OPUS_SET_GAIN(0)) != OPUS_OK ||
        opus_multistream_decoder_ctl(decoder, OPUS_SET_PHASE_INVERSION_DISABLED(0)) != OPUS_OK) return 2;
    uint64_t frames = 0, packets = 0;
    int status = 0;
    for (;;) {
        uint8_t header[8];
        size_t got = fread(header, 1, sizeof(header), input);
        if (!got && feof(input) && !ferror(input)) break;
        if (got != sizeof(header)) { status = 3; break; }
        const uint32_t bytes = be32(header), expected_range = be32(header + 4);
        if (!bytes || bytes > sizeof(packet) || fread(packet, 1, bytes, input) != bytes) { status = 3; break; }
        int count = opus_multistream_decode_float(decoder, packet, (opus_int32)bytes, pcm, 5760, 0);
        if (count <= 0 || count > 5760) { status = 4; break; }
        opus_uint32 actual_range = 0;
        if (opus_multistream_decoder_ctl(decoder, OPUS_GET_FINAL_RANGE(&actual_range)) != OPUS_OK || actual_range != expected_range) {
            fprintf(stderr, "Final range mismatch at packet %llu: %u != %u\n",
                    (unsigned long long)packets, actual_range, expected_range);
            status = 5; break;
        }
        for (int i = 0; i < count * channels; ++i) {
            if (!isfinite(pcm[i])) { status = 6; break; }
            double scaled = (double)pcm[i] * 32768.0;
            if (scaled > 32767.0) scaled = 32767.0;
            if (scaled < -32768.0) scaled = -32768.0;
            out[i] = (int16_t)floor(0.5 + scaled);
        }
        if (status || fwrite(out, sizeof(*out), (size_t)(count * channels), output) != (size_t)(count * channels)) { status = 6; break; }
        frames += (uint64_t)count;
        ++packets;
    }
    opus_multistream_decoder_destroy(decoder);
    if (fclose(input) || fclose(output)) status = 7;
    KPHeapStats heap = {0};
    if (kp_heap_stats_v1(1, sizeof(heap), &heap) || heap.live_bytes || heap.pending_bytes || heap.flags) status = 8;
    printf("{\"channels\":%d,\"rate\":48000,\"frames\":%llu,\"range_packets\":%llu,\"range_mismatches\":%u,\"phase_inversion_disabled\":0,\"header_gain_q8\":0,\"status\":%d}\n",
           channels, (unsigned long long)frames, (unsigned long long)packets, status == 5 ? 1u : 0u, status);
    return status;
}
