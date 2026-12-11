/* GPL-3.0-only. Synthetic development-only encoder; separate from staged SDK. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#pragma warning(push)
#pragma warning(disable:4244) /* Upstream public inline narrowing helpers. */
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/opt.h>
#pragma warning(pop)

#include "../abi/kouphonic_ffmpeg.h"

static void check(int r, const char *what) {
    if (r < 0) { char text[256]; av_strerror(r, text, sizeof(text)); fprintf(stderr, "%s: %s\n", what, text); exit(1); }
}
/* Full-width independent modular formula, with defined unsigned wrapping. */
static int32_t marker(int64_t n, int ch, int bits) {
    uint32_t value = (uint32_t)n * 1664525u + (uint32_t)ch * 1013904223u + 0x9386a5d7u;
    int32_t signed_value; memcpy(&signed_value, &value, sizeof(value));
    return (signed_value >> (32 - bits)) * (int32_t)(1u << (32 - bits));
}
static int second_track = -1;
static void packets(AVCodecContext *c, AVFormatContext *o, AVStream *s, AVPacket *p) {
    int r;
    while ((r = avcodec_receive_packet(c, p)) == 0) {
        av_packet_rescale_ts(p, c->time_base, s->time_base); p->stream_index = s->index;
        AVPacket *copy = second_track >= 0 ? av_packet_clone(p) : NULL;
        if (second_track >= 0 && !copy) exit(8);
        check(av_interleaved_write_frame(o, p), "packet write");
        if (copy) { copy->stream_index = second_track; check(av_interleaved_write_frame(o, copy), "second packet write"); av_packet_free(&copy); }
        av_packet_unref(p);
    }
    if (r != AVERROR(EAGAIN) && r != AVERROR_EOF) check(r, "receive packet");
}
int main(int argc, char **argv) {
    if (argc != 6) return 2;
    const AVCodec *codec = avcodec_find_encoder_by_name(argv[1]); if (!codec) return 3;
    AVCodecContext *c = avcodec_alloc_context3(codec); if (!c) return 4;
    int bits = atoi(argv[4]);
    c->sample_fmt = !strcmp(argv[1], "alac") || !strcmp(argv[1], "wavpack") ?
        (bits == 16 ? AV_SAMPLE_FMT_S16P : AV_SAMPLE_FMT_S32P) : AV_SAMPLE_FMT_FLTP;
    c->sample_rate = 48000; c->time_base = (AVRational){1, 48000};
    c->ch_layout = (AVChannelLayout)AV_CHANNEL_LAYOUT_STEREO; c->bits_per_raw_sample = bits;
    c->bit_rate = 128000; c->strict_std_compliance = FF_COMPLIANCE_EXPERIMENTAL; c->thread_count = 1;
    if (!strcmp(argv[1], "aac")) c->profile = AV_PROFILE_AAC_LOW;
    AVFormatContext *o = NULL; check(avformat_alloc_output_context2(&o, NULL, argv[2], argv[3]), "output allocate");
    if (o->oformat->flags & AVFMT_GLOBALHEADER) c->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
    check(avcodec_open2(c, codec, NULL), "encoder open");
    AVStream *s = avformat_new_stream(o, NULL); if (!s) return 5;
    s->time_base = c->time_base; check(avcodec_parameters_from_context(s->codecpar, c), "parameters");
    int both_default = atoi(argv[5]);
    s->disposition = both_default ? AV_DISPOSITION_DEFAULT : 0;
    AVStream *s2 = avformat_new_stream(o, NULL); if (!s2) return 7;
    s2->time_base = s->time_base; s2->disposition = AV_DISPOSITION_DEFAULT;
    check(avcodec_parameters_from_context(s2->codecpar,c),"second parameters"); second_track=s2->index;
    check(avio_open(&o->pb, argv[3], AVIO_FLAG_WRITE), "fixture create");
    check(avformat_write_header(o, NULL), "header");
    AVFrame *f = av_frame_alloc(); AVPacket *p = av_packet_alloc(); if (!f || !p) return 6;
    int size = c->frame_size; if (!size) size = 1024;
    int64_t target = 32768;
    for (int64_t pos = 0; pos < target;) {
        f->format = c->sample_fmt; f->sample_rate = 48000; f->nb_samples = (int)(target - pos < size ? target - pos : size);
        check(av_channel_layout_copy(&f->ch_layout, &c->ch_layout), "layout");
        check(av_frame_get_buffer(f, 0), "buffer");
        for (int ch = 0; ch < 2; ch++) for (int n = 0; n < f->nb_samples; n++) {
            int32_t x = marker(pos + n, ch, bits);
            if (f->format == AV_SAMPLE_FMT_FLTP) ((float *)f->data[ch])[n] = x / 32768.0f;
            else if (f->format == AV_SAMPLE_FMT_S16P) ((int16_t *)f->data[ch])[n] = (int16_t)(x >> 16);
            else ((int32_t *)f->data[ch])[n] = x;
        }
        f->pts = pos; pos += f->nb_samples;
        check(avcodec_send_frame(c, f), "send frame"); packets(c, o, s, p); av_frame_unref(f);
    }
    check(avcodec_send_frame(c, NULL), "send drain"); packets(c, o, s, p);
    check(av_write_trailer(o), "trailer"); check(avio_closep(&o->pb), "close");
    printf("SYNTHETIC %s %s bits=%d samples=32768 PASS\n", argv[1], argv[2], c->bits_per_raw_sample);
    av_frame_free(&f); av_packet_free(&p); avcodec_free_context(&c); avformat_free_context(o); return 0;
}
