#!/usr/bin/env bash
set -eu
export PATH="/usr/bin:$PATH"
root="$(cygpath -u "$KP_ROOT")"
out="$(cygpath -u "$KP_OUT")"
source="$root/native/build-inputs/source"
export PATH="$root/dev/tools/native/make-4.4.1-3-x86_64/usr/bin:$root/dev/tools/native/nasm-2.16.03-1-x86_64/usr/bin:/usr/bin:$PATH"
export TMPDIR="$out/tmp" LC_ALL=C KP_OPUS_SDK="$out/opus-sdk" KP_AVUTIL_SDK="$root/native/build-inputs/sdk"
cat > "$out/pkg-config-opus" <<'PKG'
#!/usr/bin/env bash
set -eu
case "$*" in
 '--version') printf '1.0\n';;
 '--exists --print-errors opus') test -f "$KP_OPUS_SDK/lib/opus.lib";;
 '--cflags --static opus') printf -- '-I%s/include/opus\n' "$KP_OPUS_SDK";;
 '--libs --static opus') printf -- '-L%s/lib -lopus -L%s/lib -lavutil\n' "$KP_OPUS_SDK" "$KP_AVUTIL_SDK";;
 '--variable=includedir --static opus') printf '%s/include\n' "$KP_OPUS_SDK";;
 *) printf 'Unsupported Opus pkg-config query: %s\n' "$*" >&2; exit 1;;
esac
PKG
chmod +x "$out/pkg-config-opus"
mkdir "$out/ffmpeg-build"
cd "$out/ffmpeg-build"
"$source/configure" --toolchain=msvc --arch=x86_64 --target-os=win32 --prefix="$out/sdk" \
 --enable-shared --disable-static --disable-autodetect --disable-programs --disable-doc --disable-debug \
 --disable-everything --disable-network --disable-avdevice --disable-avfilter --disable-swscale \
 --enable-avformat --enable-avcodec --enable-avutil --enable-swresample --enable-protocol=file \
 --enable-demuxer=aac,mov,ogg,wv,wav,flac \
 --enable-decoder=flac,aac,alac,libopus,wavpack,pcm_u8,pcm_s16le,pcm_s24le,pcm_s32le,pcm_f32le,pcm_f64le \
 --enable-parser=aac,opus,flac --enable-libopus --pkg-config="$out/pkg-config-opus" --pkg-config-flags=--static --extra-ldflags=-verbose:lib
make -j"$KP_JOBS"
make install
cp "$out/sdk/bin/"*.lib "$out/sdk/lib/"
