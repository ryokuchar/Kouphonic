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

static void check(int r, const char *what) {
    if (r < 0) { char text[256]; av_strerror(r, text, sizeof(text)); fprintf(stderr, "%s: %s\n", what, text); exit(1); }
}
static int marker(int64_t n, int ch) { return (int)((n * 193 + ch * 997 + 137) % 60001) - 30000; }
static void packets(AVCodecContext *c, AVFormatContext *o, AVStream *s, AVPacket *p) {
    int r;
    while ((r = avcodec_receive_packet(c, p)) == 0) {
        av_packet_rescale_ts(p, c->time_base, s->time_base); p->stream_index = s->index;
        check(av_interleaved_write_frame(o, p), "packet write"); av_packet_unref(p);
    }
    if (r != AVERROR(EAGAIN) && r != AVERROR_EOF) check(r, "receive packet");
}
int main(int argc, char **argv) {
    if (argc < 5 || argc > 6) return 2;
    const AVCodec *codec = avcodec_find_encoder_by_name(argv[1]); if (!codec) return 3;
    AVCodecContext *c = avcodec_alloc_context3(codec); if (!c) return 4;
    int bits = atoi(argv[4]);
    int rate = argc == 6 ? atoi(argv[5]) : 48000;
    int channels = !strcmp(argv[4], "mono") ? 1 : 2;
    c->sample_fmt = !strcmp(argv[1], "alac") || !strcmp(argv[1], "wavpack") ?
        (bits == 16 ? AV_SAMPLE_FMT_S16P : AV_SAMPLE_FMT_S32P) : AV_SAMPLE_FMT_FLTP;
    c->sample_rate = rate; c->time_base = (AVRational){1, rate};
    c->ch_layout = channels == 1 ? (AVChannelLayout)AV_CHANNEL_LAYOUT_MONO : (AVChannelLayout)AV_CHANNEL_LAYOUT_STEREO; c->bits_per_raw_sample = bits;
    c->bit_rate = 128000; c->strict_std_compliance = FF_COMPLIANCE_EXPERIMENTAL; c->thread_count = 1;
    if (!strcmp(argv[1], "aac")) c->profile = AV_PROFILE_AAC_LOW;
    AVFormatContext *o = NULL; check(avformat_alloc_output_context2(&o, NULL, argv[2], argv[3]), "output allocate");
    if (!strcmp(argv[2], "mp4")) check(av_opt_set_int(o->priv_data, "movie_timescale", rate, 0), "movie timescale");
    if (o->oformat->flags & AVFMT_GLOBALHEADER) c->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
    check(avcodec_open2(c, codec, NULL), "encoder open");
    AVStream *s = avformat_new_stream(o, NULL); if (!s) return 5;
    s->time_base = c->time_base; check(avcodec_parameters_from_context(s->codecpar, c), "parameters");
    check(avio_open(&o->pb, argv[3], AVIO_FLAG_WRITE), "fixture create");
    check(avformat_write_header(o, NULL), "header");
    AVFrame *f = av_frame_alloc(); AVPacket *p = av_packet_alloc(); if (!f || !p) return 6;
    int size = c->frame_size; if (!size) size = 1024;
    int64_t target = 32777;
    for (int64_t pos = 0; pos < target;) {
        f->format = c->sample_fmt; f->sample_rate = rate; f->nb_samples = (int)(target - pos < size ? target - pos : size);
        check(av_channel_layout_copy(&f->ch_layout, &c->ch_layout), "layout");
        check(av_frame_get_buffer(f, 0), "buffer");
        for (int ch = 0; ch < channels; ch++) for (int n = 0; n < f->nb_samples; n++) {
            int x = marker(pos + n, ch);
            if (f->format == AV_SAMPLE_FMT_FLTP) ((float *)f->data[ch])[n] = x / 32768.0f;
            else if (f->format == AV_SAMPLE_FMT_S16P) ((int16_t *)f->data[ch])[n] = (int16_t)x;
            else ((int32_t *)f->data[ch])[n] = x * 65536;
        }
        f->pts = pos; pos += f->nb_samples;
        check(avcodec_send_frame(c, f), "send frame"); packets(c, o, s, p); av_frame_unref(f);
    }
    check(avcodec_send_frame(c, NULL), "send drain"); packets(c, o, s, p);
    check(av_write_trailer(o), "trailer"); check(avio_closep(&o->pb), "close");
    printf("SYNTHETIC %s %s bits=%d samples=32777 PASS\n", argv[1], argv[2], c->bits_per_raw_sample);
    av_frame_free(&f); av_packet_free(&p); avcodec_free_context(&c); avformat_free_context(o); return 0;
}

