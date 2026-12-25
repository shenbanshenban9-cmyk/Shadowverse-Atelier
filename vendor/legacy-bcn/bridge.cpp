#include <cstdint>
#include <mutex>
#include "ProcessDxtc.hpp"
#include "bc7enc.h"

extern "C" __declspec(dllexport)
void atelier_legacy_bcn(const uint32_t* pixels, uint64_t* blocks, uint32_t width, uint32_t height, int format) {
    const uint32_t count = width * height / 16;
    switch (format) {
        case 10: CompressBc1(pixels, blocks, count, width); break;
        case 12: CompressBc3(pixels, blocks, count, width); break;
        case 25: {
            static std::once_flag initialize;
            std::call_once(initialize, bc7enc_compress_block_init);
            bc7enc_compress_block_params config;
            bc7enc_compress_block_params_init(&config);
            CompressBc7(pixels, blocks, count, width, &config);
            break;
        }
    }
}
