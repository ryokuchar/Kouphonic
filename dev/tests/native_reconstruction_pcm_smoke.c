/* GPL-3.0-only. Isolated candidate FFmpeg PCM16/seek smoke; no device or product admission. */
#include <stdint.h>
#include <stdio.h>
#include <libavformat/avformat.h>
#include <libavcodec/avcodec.h>
#include <libavutil/error.h>
#include <libavutil/samplefmt.h>
static int fail(const char *where, int code) { char b[AV_ERROR_MAX_STRING_SIZE]; av_strerror(code,b,sizeof b); fprintf(stderr,"%s: %s (%d)\n",where,b,code); return 1; }
static int check(AVCodecContext *c, AVFrame *f, int *cursor) {
 if (f->format != AV_SAMPLE_FMT_S16 || f->ch_layout.nb_channels != 2 || f->sample_rate != 48000) { fprintf(stderr,"unexpected PCM format\n"); return 1; }
 for (int n=0;n<f->nb_samples;n++) for (int ch=0;ch<2;ch++) {
  int expected=(((*cursor+n)*193+ch*997+137)%60001)-30000;
  const int16_t *p=(const int16_t *)f->data[0];
  if (p[2*n+ch]!=expected) { fprintf(stderr,"mismatch frame %d channel %d actual %d expected %d\n",*cursor+n,ch,p[2*n+ch],expected); return 1; }
 }
 *cursor+=f->nb_samples; (void)c; return 0;
}
static int drain(AVCodecContext *c, AVFrame *f, int *cursor) {
 for (;;) { int e=avcodec_receive_frame(c,f); if(e==AVERROR(EAGAIN)||e==AVERROR_EOF)return 0; if(e<0)return fail("receive",e); if(check(c,f,cursor))return 1; av_frame_unref(f); }
}
static int decode(AVFormatContext *fmt, AVCodecContext *c, int stream, int start) {
 AVPacket *p=av_packet_alloc(); AVFrame *f=av_frame_alloc(); int cursor=start,e,rc=1;
 if(!p||!f)goto end;
 while((e=av_read_frame(fmt,p))>=0) { if(p->stream_index==stream){e=avcodec_send_packet(c,p); if(e<0){fail("send",e);goto end;} if(drain(c,f,&cursor))goto end;} av_packet_unref(p); }
 if(e!=AVERROR_EOF){fail("demux",e);goto end;}
 e=avcodec_send_packet(c,NULL); if(e<0&&e!=AVERROR_EOF){fail("flush",e);goto end;} if(drain(c,f,&cursor))goto end;
 if(cursor!=257){fprintf(stderr,"unexpected end %d from %d\n",cursor,start);goto end;}
 printf("verified start=%d frames=%d eof=1\n",start,cursor-start);rc=0;
end: av_packet_free(&p);av_frame_free(&f);return rc;
}
int main(int argc,char **argv) {
 AVFormatContext *fmt=NULL; AVCodecContext *ctx=NULL; const AVCodec *codec; int e,idx,rc=1;
 if(argc!=2)return 2;
 if((e=avformat_open_input(&fmt,argv[1],NULL,NULL))<0)return fail("open",e);
 if((e=avformat_find_stream_info(fmt,NULL))<0){fail("stream-info",e);goto end;}
 idx=av_find_best_stream(fmt,AVMEDIA_TYPE_AUDIO,-1,-1,&codec,0); if(idx<0){fail("stream",idx);goto end;}
 ctx=avcodec_alloc_context3(codec); if(!ctx)goto end;
 if((e=avcodec_parameters_to_context(ctx,fmt->streams[idx]->codecpar))<0){fail("parameters",e);goto end;}
 if((e=avcodec_open2(ctx,codec,NULL))<0){fail("codec-open",e);goto end;}
 if(decode(fmt,ctx,idx,0))goto end;
 if((e=avformat_seek_file(fmt,idx,117,117,117,0))<0){fail("seek",e);goto end;}
 avcodec_flush_buffers(ctx); if(decode(fmt,ctx,idx,117))goto end;
 rc=0;
end: avcodec_free_context(&ctx);avformat_close_input(&fmt);return rc;
}
