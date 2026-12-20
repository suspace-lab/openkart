// Preview v1. All integer fields are little-endian. No pointers or pixels.
#pragma once
#include <stdint.h>
typedef struct {
    char magic[4];        // OKP1
    uint32_t slot;
    uint64_t generation;
    uint64_t sequence;
    uint64_t episode;
    double sim_ms;
    uint32_t width, height;
    uint32_t format;      // 1 = BGRA8Unorm, 2 = RGBA8Unorm
    uint32_t pid;
    uint64_t handle;      // DX12 shared HANDLE in the producer, zero on Metal and Vulkan
} OKFrame;

typedef struct {
    char magic[4];        // OKA1
    uint32_t slot;
    uint64_t generation;
    uint64_t sequence;
} OKRelease;

static inline OKRelease ok_release(OKFrame frame) {
    OKRelease release = {{'O','K','A','1'}, frame.slot, frame.generation, frame.sequence};
    return release;
}

#ifdef __APPLE__
#include <mach/mach.h>
#pragma pack(push, 4)
typedef struct {
    mach_msg_header_t header;
    mach_msg_body_t body;
    mach_msg_port_descriptor_t surface;
    OKFrame frame;
} OKFrameMessage;
typedef struct {
    mach_msg_header_t header;
    OKRelease release;
} OKReleaseMessage;
#pragma pack(pop)
#endif

#ifdef __linux__
// One Unix seqpacket with one SCM_RIGHTS descriptor (Vulkan OPAQUE_FD).
typedef struct {
    OKFrame frame;
    uint8_t device_uuid[16], driver_uuid[16];
    uint64_t allocation_size;
    uint32_t memory_type, reserved;
} OKVulkanFrame;
#endif
