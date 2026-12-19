/* Local narrow adapter; upstream zlib sources remain unmodified. No libc,
 * syscalls, global allocator or host calls: allocation uses the Rust owner. */
#include "zlib.h"
int kart_canonical_deflate9(const unsigned char *input, unsigned int length,
                            unsigned char *output, unsigned int capacity,
                            unsigned int *written, alloc_func allocate,
                            free_func release) {
    z_stream stream = {0};
    stream.zalloc = allocate;
    stream.zfree = release;
    int status = deflateInit2(&stream, 9, Z_DEFLATED, 15, 8, Z_DEFAULT_STRATEGY);
    if (status != Z_OK) return status;
    stream.next_in = (Bytef *)input;
    stream.avail_in = length;
    stream.next_out = output;
    stream.avail_out = capacity;
    status = deflate(&stream, Z_FINISH);
    *written = (unsigned int)stream.total_out;
    int ended = deflateEnd(&stream);
    return status == Z_STREAM_END ? ended : status;
}
