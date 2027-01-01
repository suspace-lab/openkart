// Standalone macOS launcher. Build instructions are in docs/integration/preview.md.
#import <AppKit/AppKit.h>
#import <Metal/Metal.h>
#import <QuartzCore/CAMetalLayer.h>
#import <IOSurface/IOSurface.h>
#include <servers/bootstrap.h>
#include "openkart_preview.h"

#ifdef HOSTED
#import <QuartzCore/QuartzCore.h>
#include <stdatomic.h>

// Only the opt-in benchmark shows a window. AppKit and the Mach receiver
// run on the main thread. The Metal presentation handler runs separately.
static NSWindow *window;
static CAMetalLayer *displayLayer;
static bool displayDue;
static atomic_uint_fast64_t presentedNs;

@interface PreviewRefresh : NSObject
@end
@implementation PreviewRefresh
- (void)tick:(id)sender { displayDue = true; }
@end

uint64_t host_presented_ns(void) {
    return atomic_load(&presentedNs);
}
#endif

static void releaseFrame(mach_port_t reply, OKFrame frame) {
    OKReleaseMessage msg = {0};
    msg.header.msgh_bits = MACH_MSGH_BITS(MACH_MSG_TYPE_MOVE_SEND, 0);
    msg.header.msgh_remote_port = reply;
    msg.header.msgh_id = 2;
    msg.release = ok_release(frame);
    if (mach_msg(&msg.header, MACH_SEND_MSG | MACH_SEND_TIMEOUT, sizeof(msg),
                 0, MACH_PORT_NULL, 0, MACH_PORT_NULL) != KERN_SUCCESS)
        mach_port_deallocate(mach_task_self(), reply);
}

#ifdef HOSTED
// Opt-in test only. Check the imported IOSurface before returning its slot.
static int alphaStatus;
void host_check_showroom_alpha(void) { alphaStatus = -1; }
int host_showroom_alpha_passed(void) { return alphaStatus == 1; }

static bool showroomAlpha(id<MTLTexture> texture) {
    NSUInteger w = texture.width, h = texture.height;
    NSMutableData *pixels = [NSMutableData dataWithLength:w * h * 4];
    if (!pixels) return false;
    [texture getBytes:pixels.mutableBytes bytesPerRow:w * 4
           fromRegion:MTLRegionMake2D(0, 0, w, h) mipmapLevel:0];
    const uint8_t *bgra = pixels.bytes;
    NSUInteger clear = 0, opaque = 0;
    for (NSUInteger i = 0; i < w * h; ++i) {
        const uint8_t *p = bgra + 4 * i;
        if (p[3] == 0 && !(p[0] | p[1] | p[2])) ++clear;
        if (p[3] == 255) ++opaque;
    }
    fprintf(stderr, "Showroom pixels: %lu transparent black, %lu opaque\n",
            (unsigned long)clear, (unsigned long)opaque);
    return clear > 0 && opaque > 0;
}
#endif

// Validate the kernel-provided sender identity before mapping a surface.
static bool receiveFrame(mach_port_t port, pid_t pid, id<MTLCommandQueue> queue,
                         CAMetalLayer *layer, uint64_t *last) {
    struct { OKFrameMessage msg; mach_msg_max_trailer_t trailer; } data = {0};
    mach_msg_header_t *header = &data.msg.header;
    mach_msg_option_t options = MACH_RCV_MSG | MACH_RCV_TIMEOUT |
        MACH_RCV_TRAILER_TYPE(MACH_MSG_TRAILER_FORMAT_0) |
        MACH_RCV_TRAILER_ELEMENTS(MACH_RCV_TRAILER_AUDIT);
    // Bound hosted waits to 1 ms so the owner can drain its control pipes.
#ifdef HOSTED
    const mach_msg_timeout_t timeout = 1;
#else
    // The standalone viewer receives notifications on the AppKit event loop.
    const mach_msg_timeout_t timeout = 0;
#endif
    if (mach_msg(header, options, 0, sizeof(data), port, timeout, MACH_PORT_NULL) != KERN_SUCCESS)
        return false;
    mach_msg_audit_trailer_t *trailer = (void *)((char *)header + sizeof(OKFrameMessage));
    OKFrame f = data.msg.frame;
    if (header->msgh_size != sizeof(OKFrameMessage) ||
        trailer->msgh_trailer_size < sizeof(*trailer) ||
        trailer->msgh_audit.val[5] != (uint32_t)pid ||
        !(header->msgh_bits & MACH_MSGH_BITS_COMPLEX) ||
        data.msg.body.msgh_descriptor_count != 1 ||
        data.msg.surface.type != MACH_MSG_PORT_DESCRIPTOR ||
        !MACH_PORT_VALID(header->msgh_remote_port) || f.pid != (uint32_t)pid ||
        memcmp(f.magic, "OKP1", 4) || f.format != 1 || f.slot >= 3 ||
        !f.width || f.width > 4096 || !f.height || f.height > 4096) {
        mach_msg_destroy(header);
        return false;
    }
    mach_port_t reply = header->msgh_remote_port;
    IOSurfaceRef surface = IOSurfaceLookupFromMachPort(data.msg.surface.name);
    mach_port_deallocate(mach_task_self(), data.msg.surface.name);
    if (!surface || IOSurfaceGetWidth(surface) != f.width ||
        IOSurfaceGetHeight(surface) != f.height || f.sequence <= *last) {
        if (surface) CFRelease(surface);
        releaseFrame(reply, f);
        return false;
    }
    *last = f.sequence;
    MTLTextureDescriptor *desc = [MTLTextureDescriptor
        texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm
        width:f.width height:f.height mipmapped:NO];
    desc.storageMode = MTLStorageModeShared;
    desc.usage = MTLTextureUsageShaderRead;
    id<MTLTexture> texture = [queue.device newTextureWithDescriptor:desc iosurface:surface plane:0];
    CFRelease(surface);
    if (!texture) { releaseFrame(reply, f); return false; }

    if (!layer) {
#ifdef HOSTED
        if (alphaStatus == -1) alphaStatus = showroomAlpha(texture) ? 1 : 0;
#endif
        // Import and validate only. A displaying owner defers release to GPU completion.
        releaseFrame(reply, f);
        return true;
    }
    CGSize size = CGSizeMake(f.width, f.height);
    if (!CGSizeEqualToSize(size, layer.drawableSize)) layer.drawableSize = size;
    id<CAMetalDrawable> drawable = [layer nextDrawable];
    if (!drawable) { releaseFrame(reply, f); return false; }
    id<MTLCommandBuffer> work = [queue commandBuffer];
    id<MTLBlitCommandEncoder> copy = [work blitCommandEncoder];
    [copy copyFromTexture:texture toTexture:drawable.texture];
    [copy endEncoding];
#ifdef HOSTED
    [drawable addPresentedHandler:^(id<MTLDrawable> d) {
        if (d.presentedTime > 0) atomic_store(&presentedNs, (uint64_t)(d.presentedTime * 1e9));
    }];
#endif
    [work presentDrawable:drawable];
    [work addCompletedHandler:^(id<MTLCommandBuffer> buffer) {
        if (buffer.status == MTLCommandBufferStatusError)
            fprintf(stderr, "Preview GPU failure\n");
        releaseFrame(reply, f);
    }];
    [work commit];
    return true;
}

static mach_port_t listenForFrames(NSString *endpoint) {
    mach_port_t port;
    name_t service;
    if (![endpoint getCString:service maxLength:sizeof(service) encoding:NSASCIIStringEncoding]) return MACH_PORT_NULL;
    // This standalone example runs outside the App Sandbox. A packaged
    // launcher can instead arrange a launchd-managed receive right.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    if (mach_port_allocate(mach_task_self(), MACH_PORT_RIGHT_RECEIVE, &port) ||
        mach_port_insert_right(mach_task_self(), port, port, MACH_MSG_TYPE_MAKE_SEND) ||
        bootstrap_register(bootstrap_port, service, port)) return MACH_PORT_NULL;
#pragma clang diagnostic pop

    return port;
}

#ifdef HOSTED
// The default smoke test has no NSApplication or window.
static id<MTLCommandQueue> hostQueue;
unsigned host_open(const char *name) {
    @autoreleasepool {
        hostQueue = [MTLCreateSystemDefaultDevice() newCommandQueue];
        return hostQueue ? listenForFrames([NSString stringWithUTF8String:name]) : 0;
    }
}
int host_start_display(void) {
    if (@available(macOS 14.0, *)) {
        @autoreleasepool {
            [NSApplication sharedApplication];
            [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
            [NSApp finishLaunching];
            NSScreen *screen = NSScreen.mainScreen;
            if (!screen || !hostQueue) return 0;
            window = [[NSWindow alloc] initWithContentRect:screen.frame
                styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskFullSizeContentView
                backing:NSBackingStoreBuffered defer:NO];
            window.title = @"OpenKart Metal benchmark";
            window.titlebarAppearsTransparent = YES;
            window.releasedWhenClosed = NO;
            window.backgroundColor = NSColor.blackColor;
            window.opaque = YES;
            window.hasShadow = NO;
            displayLayer = [CAMetalLayer layer];
            displayLayer.device = hostQueue.device;
            displayLayer.pixelFormat = MTLPixelFormatBGRA8Unorm;
            displayLayer.framebufferOnly = NO;
            displayLayer.opaque = YES;
            displayLayer.contentsGravity = kCAGravityResizeAspect;
            window.contentView.wantsLayer = YES;
            window.contentView.layer = displayLayer;
            [window orderFrontRegardless];
            CADisplayLink *link = [window displayLinkWithTarget:[PreviewRefresh new]
                                                      selector:@selector(tick:)];
            [link addToRunLoop:NSRunLoop.mainRunLoop forMode:NSRunLoopCommonModes];
            return link != nil;
        }
    }
    return 0;
}

int host_receive(unsigned port, int pid) {
    static uint64_t last;
    @autoreleasepool {
        if (!window) return receiveFrame(port, pid, hostQueue, nil, &last);
        NSEvent *event;
        while ((event = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:NSDate.distantPast
                                              inMode:NSDefaultRunLoopMode dequeue:YES])) {
            [NSApp sendEvent:event];
            if (!window.visible) return -1;
        }
        // Import every frame. Only acquire a drawable once per refresh.
        bool show = displayDue;
        bool imported = receiveFrame(port, pid, hostQueue, show ? displayLayer : nil, &last);
        if (show && imported) {
            displayDue = false;
            [CATransaction flush];
        }
        return imported;
    }
}
#else
int main(int argc, const char **argv) {
    @autoreleasepool {
        if (argc < 2) { fprintf(stderr, "Usage: preview OPENKART [run flags...]\n"); return 2; }
        [NSApplication sharedApplication];
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (!device || !device.hasUnifiedMemory) return 3;
        id<MTLCommandQueue> queue = [device newCommandQueue];
        NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(40,80,640,480)
            styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskResizable
            backing:NSBackingStoreBuffered defer:NO];
        window.title = @"OpenKart preview";
        window.releasedWhenClosed = NO;
        CAMetalLayer *layer = [CAMetalLayer layer];
        layer.device = device;
        layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
        layer.framebufferOnly = NO;
        layer.contentsGravity = kCAGravityResizeAspect;
        window.contentView.wantsLayer = YES;
        window.contentView.layer = layer;
        [window orderFront:nil];

        NSString *suffix = [NSUUID.UUID.UUIDString stringByReplacingOccurrencesOfString:@"-" withString:@""];
        NSString *endpoint = [@"org.openkart.preview." stringByAppendingString:suffix];
        mach_port_t port = listenForFrames(endpoint);
        if (!port) return 4;
        NSTask *child = [[NSTask alloc] init];
        child.executableURL = [NSURL fileURLWithPath:[NSString stringWithUTF8String:argv[1]]];
        NSMutableArray *args = [NSMutableArray arrayWithObjects:@"session", @"--preview-v1", endpoint, nil];
        for (int i=2; i<argc; ++i) [args addObject:[NSString stringWithUTF8String:argv[i]]];
        child.arguments = args;
        child.standardInput = NSFileHandle.fileHandleWithNullDevice;
        __block uint64_t last = 0, received = 0;
        dispatch_source_t source = dispatch_source_create(DISPATCH_SOURCE_TYPE_MACH_RECV,
            port, 0, dispatch_get_main_queue());
        dispatch_source_set_event_handler(source, ^{
            @autoreleasepool {
                if (receiveFrame(port, child.processIdentifier, queue, layer, &last)) ++received;
            }
        });
        dispatch_source_set_cancel_handler(source, ^{
            mach_port_mod_refs(mach_task_self(), port, MACH_PORT_RIGHT_RECEIVE, -1);
        });
        dispatch_resume(source);
        child.terminationHandler = ^(NSTask *task) {
            dispatch_async(dispatch_get_main_queue(), ^{
                fprintf(stderr, "Preview frames: %llu\n", received);
                exit(task.terminationStatus ?: (received ? 0 : 6));
            });
        };
        [NSNotificationCenter.defaultCenter addObserverForName:NSWindowWillCloseNotification
            object:window queue:nil usingBlock:^(NSNotification *note) {
                (void)note;
                dispatch_source_cancel(source);
            }];
        NSError *error = nil;
        if (![child launchAndReturnError:&error]) { NSLog(@"%@",error); return 5; }
        [NSApp run];
    }
    return 0;
}
#endif
