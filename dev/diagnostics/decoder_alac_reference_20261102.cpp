// GPL-3.0-only. Test-only driver of the unmodified Apple ALAC codec API.
// Original input PCM and independently emitted cookie/packets stay distinct.
#include "ALACEncoder.h"
#include "ALACDecoder.h"
#include "ALACBitUtilities.h"
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <stdexcept>
#include <vector>

static void require(bool value, const char* message) {
    if (!value) throw std::runtime_error(message);
}
static void write32(std::ofstream& out, uint32_t value) {
    uint8_t bytes[4] = {uint8_t(value), uint8_t(value >> 8), uint8_t(value >> 16), uint8_t(value >> 24)};
    out.write(reinterpret_cast<char*>(bytes), 4);
}
int main(int argc, char** argv) {
    try {
        require(argc == 7, "bits channels rate input.raw packets.bin cookie.bin");
        const unsigned bits = unsigned(std::strtoul(argv[1], nullptr, 10));
        const unsigned channels = unsigned(std::strtoul(argv[2], nullptr, 10));
        const unsigned rate = unsigned(std::strtoul(argv[3], nullptr, 10));
        require((bits == 20 || bits == 32) && (channels == 1 || channels == 2), "D06 profile");
        require(rate >= 8000 && rate <= 96000, "reference rate");
        require(!std::filesystem::exists(argv[5]) && !std::filesystem::exists(argv[6]), "fresh outputs required");
        std::ifstream input(argv[4], std::ios::binary | std::ios::ate);
        require(bool(input), "input open");
        const auto length = input.tellg();
        const unsigned stride = ((bits + 7) / 8) * channels;
        require(length > 0 && length <= 1024 * 1024 && uint64_t(length) % stride == 0, "input extent");
        input.seekg(0);
        std::vector<uint8_t> original(static_cast<size_t>(length));
        input.read(reinterpret_cast<char*>(original.data()), length);
        require(bool(input), "input read");
        AudioFormatDescription source{};
        source.mSampleRate = rate;
        source.mFormatID = kALACFormatLinearPCM;
        source.mFormatFlags = kALACFormatFlagIsSignedInteger | (bits == 20 ? kALACFormatFlagIsAlignedHigh : kALACFormatFlagIsPacked);
        source.mBytesPerPacket = source.mBytesPerFrame = stride;
        source.mFramesPerPacket = 1;
        source.mChannelsPerFrame = channels;
        source.mBitsPerChannel = bits;
        AudioFormatDescription encoded{};
        encoded.mSampleRate = rate;
        encoded.mFormatID = kALACFormatAppleLossless;
        encoded.mFormatFlags = bits == 20 ? 2 : 4;
        encoded.mFramesPerPacket = 4096;
        encoded.mChannelsPerFrame = channels;
        ALACEncoder encoder;
        encoder.SetFrameSize(4096);
        require(encoder.InitializeEncoder(encoded) == 0, "Apple encoder init");
        uint32_t cookie_size = encoder.GetMagicCookieSize(channels);
        require(cookie_size == 24, "independent mono/stereo cookie extent");
        std::vector<uint8_t> cookie(cookie_size);
        encoder.GetMagicCookie(cookie.data(), &cookie_size);
        require(cookie_size == 24 && cookie[5] == bits && cookie[9] == channels, "emitted cookie profile");
        ALACDecoder decoder;
        require(decoder.Init(cookie.data(), cookie_size) == 0, "independent Apple decoder init");
        std::ofstream packets(argv[5], std::ios::binary);
        require(bool(packets), "packet output open");
        size_t offset = 0;
        unsigned count = 0;
        std::vector<uint8_t> packet(4096 * channels * 5 + 256);
        std::vector<uint8_t> decoded(4096 * channels * 4 + 256);
        while (offset < original.size()) {
            const unsigned frames = unsigned(std::min<size_t>(4096, (original.size() - offset) / stride));
            int32_t size = int32_t(frames * stride);
            require(encoder.Encode(source, encoded, original.data() + offset, packet.data(), &size) == 0, "Apple real encode");
            require(size > 0 && size < int32_t(packet.size()), "encoded extent");
            BitBuffer buffer;
            BitBufferInit(&buffer, packet.data(), uint32_t(size));
            uint32_t actual = 0;
            require(decoder.Decode(&buffer, decoded.data(), 4096, channels, &actual) == 0 && actual == frames, "Apple independent decode/count");
            require(std::equal(decoded.begin(), decoded.begin() + frames * stride, original.begin() + offset), "Apple PCM roundtrip mismatch");
            write32(packets, uint32_t(size));
            write32(packets, frames);
            packets.write(reinterpret_cast<char*>(packet.data()), size);
            require(bool(packets), "packet output write");
            offset += frames * stride;
            ++count;
        }
        require(encoder.Finish() == 0, "Apple encoder finish");
        encoder.GetMagicCookie(cookie.data(), &cookie_size);
        std::ofstream config(argv[6], std::ios::binary);
        config.write(reinterpret_cast<char*>(cookie.data()), cookie_size);
        require(bool(config), "cookie output write");
        std::printf("APPLE_REAL_ENCODE bits=%u channels=%u rate=%u frames=%llu packets=%u original_pcm_roundtrip=true\n", bits, channels, rate, static_cast<unsigned long long>(original.size() / stride), count);
        return 0;
    } catch (const std::exception& error) {
        std::fprintf(stderr, "%s\n", error.what());
        return 1;
    }
}
