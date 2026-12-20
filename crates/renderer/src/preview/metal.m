// A private Mach send right carries each IOSurface. Never publish a global ID.
#import <Foundation/Foundation.h>
#import <IOSurface/IOSurface.h>
#import <Metal/Metal.h>
#include <servers/bootstrap.h>
#include "openkart_preview.h"

_Static_assert(sizeof(OKFrame) == 64 && sizeof(OKRelease) == 24, "preview ABI");

bool ok_preview_open(const char *name, mach_port_t *dst, mach_port_t *acks) {
    if (bootstrap_look_up(bootstrap_port, name, dst) != KERN_SUCCESS) return false;
    if (mach_port_allocate(mach_task_self(), MACH_PORT_RIGHT_RECEIVE, acks) == KERN_SUCCESS)
        return true;
    mach_port_deallocate(mach_task_self(), *dst);
    return false;
}

void ok_preview_close(mach_port_t dst, mach_port_t acks) {
    mach_port_deallocate(mach_task_self(), dst);
    mach_port_mod_refs(mach_task_self(), acks, MACH_PORT_RIGHT_RECEIVE, -1);
}

void *ok_preview_texture(void *raw, uint32_t width, uint32_t height, uint32_t format,
                         mach_port_t *out) {
    @autoreleasepool {
        id<MTLDevice> device = (__bridge id<MTLDevice>)raw;
        if (!device.hasUnifiedMemory) return NULL;
        size_t stride = IOSurfaceAlignProperty(kIOSurfaceBytesPerRow, width * 4);
        NSDictionary *properties = @{
            (__bridge NSString *)kIOSurfaceWidth: @(width),
            (__bridge NSString *)kIOSurfaceHeight: @(height),
            (__bridge NSString *)kIOSurfaceBytesPerElement: @4,
            (__bridge NSString *)kIOSurfaceBytesPerRow: @(stride),
            (__bridge NSString *)kIOSurfacePixelFormat: @(format == 1 ? 'BGRA' : 'RGBA')
        };
        IOSurfaceRef surface = IOSurfaceCreate((__bridge CFDictionaryRef)properties);
        if (!surface) return NULL;
        MTLTextureDescriptor *desc = [MTLTextureDescriptor
            texture2DDescriptorWithPixelFormat:format == 1 ? MTLPixelFormatBGRA8Unorm : MTLPixelFormatRGBA8Unorm
            width:width height:height mipmapped:NO];
        desc.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
        desc.storageMode = MTLStorageModeShared;
        id<MTLTexture> texture = [device newTextureWithDescriptor:desc iosurface:surface plane:0];
        if (texture) *out = IOSurfaceCreateMachPort(surface);
        CFRelease(surface);
        if (!texture || !MACH_PORT_VALID(*out)) return NULL;
        return (__bridge_retained void *)texture;
    }
}

void ok_preview_free(mach_port_t surface) {
    mach_port_deallocate(mach_task_self(), surface);
}

bool ok_preview_send(mach_port_t dst, mach_port_t acks, mach_port_t surface, const OKFrame *frame) {
    OKFrameMessage msg = {0};
    msg.header.msgh_bits = MACH_MSGH_BITS_COMPLEX |
        MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, MACH_MSG_TYPE_MAKE_SEND);
    msg.header.msgh_remote_port = dst;
    msg.header.msgh_local_port = acks;
    msg.header.msgh_id = 1;
    msg.body.msgh_descriptor_count = 1;
    msg.surface.name = surface;
    msg.surface.disposition = MACH_MSG_TYPE_COPY_SEND;
    msg.surface.type = MACH_MSG_PORT_DESCRIPTOR;
    msg.frame = *frame;
    return mach_msg(&msg.header, MACH_SEND_MSG | MACH_SEND_TIMEOUT, sizeof(msg),
                    0, MACH_PORT_NULL, 0, MACH_PORT_NULL) == KERN_SUCCESS;
}

int ok_preview_poll(mach_port_t acks, OKRelease *release) {
    struct { OKReleaseMessage msg; mach_msg_max_trailer_t trailer; } data = {0};
    mach_msg_header_t *header = &data.msg.header;
    kern_return_t result = mach_msg(header, MACH_RCV_MSG | MACH_RCV_TIMEOUT, 0,
                                     sizeof(data), acks, 0, MACH_PORT_NULL);
    if (result == MACH_RCV_TIMED_OUT) return 0;
    if (result != KERN_SUCCESS) return -1;
    if (header->msgh_size != sizeof(OKReleaseMessage) ||
        header->msgh_bits & MACH_MSGH_BITS_COMPLEX || header->msgh_remote_port != MACH_PORT_NULL) {
        mach_msg_destroy(header);
        return -1;
    }
    *release = data.msg.release;
    return 1;
}
