// Standalone Linux launcher. Build instructions are in docs/integration/preview.md.
#define _GNU_SOURCE
#include "openkart_preview.h"
#include <SDL2/SDL.h>
#include <SDL2/SDL_vulkan.h>
#include <vulkan/vulkan.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <unistd.h>

_Static_assert(sizeof(OKVulkanFrame) == 112 && sizeof(OKFrame) == 64 && sizeof(OKRelease) == 24,
               "preview ABI");

static void require(int valid, const char *what) {
    if (!valid) {
        fprintf(stderr, "Preview failed: %s\n", what);
        exit(1);
    }
}
#define VK(call) require((call) == VK_SUCCESS, #call)

// Only the child endpoint survives exec. Closing the viewer leaves the race running.
static pid_t launch(int argc, char **argv, int *endpoint) {
    int pair[2], yes = 1;
    require(argc >= 2, "usage: openkart-preview OPENKART [run options]");
    require(!socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, pair), "socketpair");
    require(!setsockopt(pair[0], SOL_SOCKET, SO_PASSCRED, &yes, sizeof yes), "SO_PASSCRED");
    pid_t pid = fork();
    require(pid != -1, "fork");
    if (!pid) {
        close(pair[0]);
        int fd = fcntl(pair[1], F_DUPFD, 3);
        require(fd >= 3, "child descriptor");
        close(pair[1]);
        require(freopen("/dev/null", "r", stdin) != NULL, "stdin");
        char name[32];
        snprintf(name, sizeof name, "%d", fd);
        char **args = calloc(argc + 3, sizeof *args);
        require(args != NULL, "arguments");
        args[0] = argv[1];
        args[1] = "session";
        args[2] = "--preview-v1";
        args[3] = name;
        for (int n = 2; n < argc; ++n)
            args[n + 2] = argv[n];
        execvp(args[0], args);
        perror("execvp");
        _exit(127);
    }
    close(pair[1]);
    *endpoint = pair[0];
    return pid;
}

static int receive_frame(int socket, pid_t pid, OKVulkanFrame *packet) {
    struct iovec iov = {packet, sizeof *packet};
    union {
        struct cmsghdr align;
        char bytes[CMSG_SPACE(sizeof(int)) + CMSG_SPACE(sizeof(struct ucred))];
    } control;
    struct msghdr msg = {
        .msg_iov = &iov, .msg_iovlen = 1, .msg_control = control.bytes, .msg_controllen = sizeof control};
    ssize_t n;
    do {
        n = recvmsg(socket, &msg, MSG_CMSG_CLOEXEC);
    } while (n < 0 && errno == EINTR);
    // A child can finish with unread releases, resulting in ECONNRESET.
    // Confirm a clean child exit in main before accepting either termination.
    if (!n || (n < 0 && errno == ECONNRESET))
        return -1;
    require(n > 0, "receive");
    require(n == sizeof *packet && !(msg.msg_flags & (MSG_TRUNC | MSG_CTRUNC)), "packet size");
    int fd = -1, trusted = 0;
    for (struct cmsghdr *c = CMSG_FIRSTHDR(&msg); c; c = CMSG_NXTHDR(&msg, c)) {
        require(c->cmsg_level == SOL_SOCKET, "socket metadata");
        if (c->cmsg_type == SCM_RIGHTS && c->cmsg_len == CMSG_LEN(sizeof fd) && fd == -1) {
            memcpy(&fd, CMSG_DATA(c), sizeof fd);
        } else if (c->cmsg_type == SCM_CREDENTIALS && c->cmsg_len == CMSG_LEN(sizeof(struct ucred))) {
            struct ucred cred;
            memcpy(&cred, CMSG_DATA(c), sizeof cred);
            trusted = cred.pid == pid && cred.uid == getuid();
        } else
            require(0, "unexpected ancillary data");
    }
    OKFrame f = packet->frame;
    require(trusted && fd >= 0 && f.pid == (uint32_t)pid && !memcmp(f.magic, "OKP1", 4) && !f.handle &&
                f.sequence && f.generation && f.slot < 3 && f.width && f.width <= 4096 && f.height &&
                f.height <= 4096 && (f.format == 1 || f.format == 2) && !packet->reserved &&
                packet->memory_type < 32,
            "frame descriptor");
    return fd;
}

typedef struct {
    VkImage image;
    VkDeviceMemory memory;
    OKVulkanFrame desc;
} Slot;

typedef struct {
    SDL_Window *window;
    VkInstance instance;
    VkSurfaceKHR surface;
    VkPhysicalDevice adapter;
    VkDevice device;
    uint32_t family;
    VkQueue queue;
    VkCommandPool pool;
    VkCommandBuffer commands;
    VkFence ready;
    VkSwapchainKHR swap;
    VkExtent2D extent;
    VkImage *images;
    Slot slots[3];
} View;

static int matches(VkPhysicalDevice gpu, const OKVulkanFrame *packet) {
    VkPhysicalDeviceIDProperties id = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES};
    VkPhysicalDeviceProperties2 props = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                                         .pNext = &id};
    vkGetPhysicalDeviceProperties2(gpu, &props);
    return !memcmp(id.deviceUUID, packet->device_uuid, VK_UUID_SIZE) &&
           !memcmp(id.driverUUID, packet->driver_uuid, VK_UUID_SIZE);
}

static void open_device(View *v, const OKVulkanFrame *packet) {
    uint32_t count = 0;
    VK(vkEnumeratePhysicalDevices(v->instance, &count, NULL));
    VkPhysicalDevice *devices = calloc(count, sizeof *devices);
    require(count && devices, "physical devices");
    VK(vkEnumeratePhysicalDevices(v->instance, &count, devices));
    for (uint32_t i = 0; i < count; ++i)
        if (matches(devices[i], packet)) {
            v->adapter = devices[i];
            break;
        }
    free(devices);
    require(v->adapter != VK_NULL_HANDLE, "matching Vulkan device and driver");
    vkGetPhysicalDeviceQueueFamilyProperties(v->adapter, &count, NULL);
    VkQueueFamilyProperties *families = calloc(count, sizeof *families);
    require(families != NULL, "queue list");
    vkGetPhysicalDeviceQueueFamilyProperties(v->adapter, &count, families);
    for (v->family = 0; v->family < count; ++v->family) {
        VkBool32 present;
        VK(vkGetPhysicalDeviceSurfaceSupportKHR(v->adapter, v->family, v->surface, &present));
        if (present && (families[v->family].queueFlags & VK_QUEUE_GRAPHICS_BIT))
            break;
    }
    free(families);
    require(v->family < count, "presentation queue");
    float priority = 1;
    VkDeviceQueueCreateInfo q = {.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
                                 .queueFamilyIndex = v->family,
                                 .queueCount = 1,
                                 .pQueuePriorities = &priority};
    const char *ext[] = {VK_KHR_SWAPCHAIN_EXTENSION_NAME, VK_KHR_EXTERNAL_MEMORY_FD_EXTENSION_NAME};
    VkDeviceCreateInfo device = {.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
                                 .queueCreateInfoCount = 1,
                                 .pQueueCreateInfos = &q,
                                 .enabledExtensionCount = 2,
                                 .ppEnabledExtensionNames = ext};
    VK(vkCreateDevice(v->adapter, &device, NULL, &v->device));
    vkGetDeviceQueue(v->device, v->family, 0, &v->queue);
    VkCommandPoolCreateInfo pool = {.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
                                    .queueFamilyIndex = v->family};
    VK(vkCreateCommandPool(v->device, &pool, NULL, &v->pool));
    VkCommandBufferAllocateInfo cmd = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
                                       .commandPool = v->pool,
                                       .level = VK_COMMAND_BUFFER_LEVEL_PRIMARY,
                                       .commandBufferCount = 1};
    VK(vkAllocateCommandBuffers(v->device, &cmd, &v->commands));
    VkFenceCreateInfo fence = {.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    VK(vkCreateFence(v->device, &fence, NULL, &v->ready));
}

static void clear_slot(View *v, Slot *slot) {
    vkDestroyImage(v->device, slot->image, NULL);
    vkFreeMemory(v->device, slot->memory, NULL);
    *slot = (Slot){0};
}

static void close_device(View *v) {
    if (!v->device)
        return;
    vkDeviceWaitIdle(v->device);
    for (int i = 0; i < 3; i++)
        clear_slot(v, &v->slots[i]);
    vkDestroySwapchainKHR(v->device, v->swap, NULL);
    free(v->images);
    vkDestroyFence(v->device, v->ready, NULL);
    vkDestroyCommandPool(v->device, v->pool, NULL);
    vkDestroyDevice(v->device, NULL);
    v->adapter = VK_NULL_HANDLE;
    v->device = VK_NULL_HANDLE;
    v->swap = VK_NULL_HANDLE;
    v->images = NULL;
}

static VkImage import_image(View *v, const OKVulkanFrame *packet, int fd) {
    OKFrame f = packet->frame;
    Slot *slot = &v->slots[f.slot];
    if (slot->image && slot->desc.frame.generation == f.generation) {
        OKFrame old = slot->desc.frame;
        require(f.width == old.width && f.height == old.height && f.format == old.format &&
                    packet->allocation_size == slot->desc.allocation_size &&
                    packet->memory_type == slot->desc.memory_type,
                "changed slot");
        close(fd);
        return slot->image;
    }
    clear_slot(v, slot);
    VkExternalMemoryImageCreateInfo external = {
        .sType = VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_IMAGE_CREATE_INFO,
        .handleTypes = VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD_BIT};
    VkImageCreateInfo image = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,
                               .pNext = &external,
                               .imageType = VK_IMAGE_TYPE_2D,
                               .format =
                                   f.format == 1 ? VK_FORMAT_B8G8R8A8_UNORM : VK_FORMAT_R8G8B8A8_UNORM,
                               .extent = {f.width, f.height, 1},
                               .mipLevels = 1,
                               .arrayLayers = 1,
                               .samples = VK_SAMPLE_COUNT_1_BIT,
                               .tiling = VK_IMAGE_TILING_OPTIMAL,
                               .sharingMode = VK_SHARING_MODE_EXCLUSIVE,
                               .usage = VK_IMAGE_USAGE_TRANSFER_SRC_BIT |
                                        VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_SAMPLED_BIT};
    VkFormatProperties features;
    vkGetPhysicalDeviceFormatProperties(v->adapter, image.format, &features);
    require(features.optimalTilingFeatures & VK_FORMAT_FEATURE_BLIT_SRC_BIT, "blit source");
    VK(vkCreateImage(v->device, &image, NULL, &slot->image));
    VkMemoryRequirements req;
    vkGetImageMemoryRequirements(v->device, slot->image, &req);
    require(req.size == packet->allocation_size && (req.memoryTypeBits & (1u << packet->memory_type)),
            "incompatible allocation");
    VkImportMemoryFdInfoKHR import = {.sType = VK_STRUCTURE_TYPE_IMPORT_MEMORY_FD_INFO_KHR,
                                      .handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD_BIT,
                                      .fd = fd};
    VkMemoryDedicatedAllocateInfo dedicated = {.sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO,
                                               .pNext = &import,
                                               .image = slot->image};
    VkMemoryAllocateInfo memory = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
                                   .pNext = &dedicated,
                                   .allocationSize = req.size,
                                   .memoryTypeIndex = packet->memory_type};
    VK(vkAllocateMemory(v->device, &memory, NULL, &slot->memory)); // consumes fd
    VK(vkBindImageMemory(v->device, slot->image, slot->memory, 0));
    slot->desc = *packet;
    return slot->image;
}

static void create_swapchain(View *v) {
    VkSurfaceCapabilitiesKHR caps;
    VK(vkGetPhysicalDeviceSurfaceCapabilitiesKHR(v->adapter, v->surface, &caps));
    require(caps.supportedUsageFlags & VK_IMAGE_USAGE_TRANSFER_DST_BIT, "swapchain transfer");
    uint32_t count = 0;
    VK(vkGetPhysicalDeviceSurfaceFormatsKHR(v->adapter, v->surface, &count, NULL));
    VkSurfaceFormatKHR *formats = calloc(count, sizeof *formats);
    require(formats != NULL, "surface formats");
    VK(vkGetPhysicalDeviceSurfaceFormatsKHR(v->adapter, v->surface, &count, formats));
    VkFormat format = VK_FORMAT_UNDEFINED;
    for (uint32_t i = 0; i < count; ++i) {
        VkFormat f = formats[i].format;
        if ((f == VK_FORMAT_B8G8R8A8_UNORM || f == VK_FORMAT_R8G8B8A8_UNORM) &&
            formats[i].colorSpace == VK_COLOR_SPACE_SRGB_NONLINEAR_KHR) {
            VkFormatProperties p;
            vkGetPhysicalDeviceFormatProperties(v->adapter, f, &p);
            if (p.optimalTilingFeatures & VK_FORMAT_FEATURE_BLIT_DST_BIT)
                format = f;
        }
    }
    free(formats);
    require(format != VK_FORMAT_UNDEFINED, "UNORM presentation");
    v->extent = caps.currentExtent;
    if (v->extent.width == UINT32_MAX) {
        int w, h;
        SDL_Vulkan_GetDrawableSize(v->window, &w, &h);
        v->extent = (VkExtent2D){w, h};
    }
    require(v->extent.width && v->extent.height, "empty surface");
    VkSwapchainCreateInfoKHR swap = {.sType = VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR,
                                     .surface = v->surface,
                                     .minImageCount = caps.minImageCount,
                                     .imageFormat = format,
                                     .imageColorSpace = VK_COLOR_SPACE_SRGB_NONLINEAR_KHR,
                                     .imageExtent = v->extent,
                                     .imageArrayLayers = 1,
                                     .imageUsage = VK_IMAGE_USAGE_TRANSFER_DST_BIT,
                                     .imageSharingMode = VK_SHARING_MODE_EXCLUSIVE,
                                     .preTransform = caps.currentTransform,
                                     .compositeAlpha = VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR,
                                     .presentMode = VK_PRESENT_MODE_FIFO_KHR,
                                     .clipped = VK_TRUE};
    VK(vkCreateSwapchainKHR(v->device, &swap, NULL, &v->swap));
    VK(vkGetSwapchainImagesKHR(v->device, v->swap, &count, NULL));
    v->images = calloc(count, sizeof *v->images);
    require(v->images != NULL, "swapchain images");
    VK(vkGetSwapchainImagesKHR(v->device, v->swap, &count, v->images));
}

static void barrier(View *v, VkImage image, VkImageLayout old, VkImageLayout next, VkAccessFlags before,
                    VkAccessFlags after, uint32_t src, uint32_t dst) {
    VkImageMemoryBarrier b = {.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
                              .image = image,
                              .subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1},
                              .oldLayout = old,
                              .newLayout = next,
                              .srcAccessMask = before,
                              .dstAccessMask = after,
                              .srcQueueFamilyIndex = src,
                              .dstQueueFamilyIndex = dst};
    vkCmdPipelineBarrier(v->commands, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT,
                         VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0, NULL, 0, NULL, 1, &b);
}

static void display(View *v, VkImage image, OKFrame frame) {
    if (!v->swap)
        create_swapchain(v);
    uint32_t index;
    VkResult r = vkAcquireNextImageKHR(v->device, v->swap, 1000000000, VK_NULL_HANDLE, v->ready, &index);
    if (r == VK_ERROR_OUT_OF_DATE_KHR)
        goto reset;
    require(r == VK_SUCCESS || r == VK_SUBOPTIMAL_KHR, "acquire");
    VK(vkWaitForFences(v->device, 1, &v->ready, VK_TRUE, UINT64_MAX));
    VK(vkResetFences(v->device, 1, &v->ready));
    VK(vkResetCommandPool(v->device, v->pool, 0));
    VkCommandBufferBeginInfo begin = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                                      .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
    VK(vkBeginCommandBuffer(v->commands, &begin));
    const uint32_t local = VK_QUEUE_FAMILY_IGNORED, external = VK_QUEUE_FAMILY_EXTERNAL;
    const VkImageLayout general = VK_IMAGE_LAYOUT_GENERAL, src = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                        dst = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    const VkAccessFlags read = VK_ACCESS_TRANSFER_READ_BIT, write = VK_ACCESS_TRANSFER_WRITE_BIT;
    barrier(v, image, general, general, 0, read, external, v->family);
    barrier(v, image, general, src, 0, read, local, local);
    VkImage output = v->images[index];
    barrier(v, output, VK_IMAGE_LAYOUT_UNDEFINED, dst, 0, write, local, local);
    VkClearColorValue black = {.float32 = {0, 0, 0, 1}};
    VkImageSubresourceRange range = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
    vkCmdClearColorImage(v->commands, output, dst, &black, 1, &range);
    barrier(v, output, dst, dst, write, write, local, local);
    int w = v->extent.width, h = v->extent.height;
    double sx = (double)w / frame.width, sy = (double)h / frame.height;
    double scale = sx < sy ? sx : sy;
    int x = (w - (int)(frame.width * scale)) / 2, y = (h - (int)(frame.height * scale)) / 2;
    VkImageSubresourceLayers layer = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
    VkImageBlit blit = {.srcSubresource = layer,
                        .dstSubresource = layer,
                        .srcOffsets = {{0, 0, 0}, {frame.width, frame.height, 1}},
                        .dstOffsets = {{x, y, 0}, {w - x, h - y, 1}}};
    vkCmdBlitImage(v->commands, image, src, output, dst, 1, &blit, VK_FILTER_NEAREST);
    barrier(v, output, dst, VK_IMAGE_LAYOUT_PRESENT_SRC_KHR, write, 0, local, local);
    barrier(v, image, src, general, read, 0, local, local);
    barrier(v, image, general, general, VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT, 0,
            v->family, external);
    VK(vkEndCommandBuffer(v->commands));
    VkSubmitInfo submit = {
        .sType = VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &v->commands};
    VK(vkQueueSubmit(v->queue, 1, &submit, v->ready));
    // This sample waits only on the viewer's GPU. Never acknowledge in-flight work.
    VK(vkWaitForFences(v->device, 1, &v->ready, VK_TRUE, UINT64_MAX));
    VK(vkResetFences(v->device, 1, &v->ready));
    VkPresentInfoKHR present = {.sType = VK_STRUCTURE_TYPE_PRESENT_INFO_KHR,
                                .swapchainCount = 1,
                                .pSwapchains = &v->swap,
                                .pImageIndices = &index};
    r = vkQueuePresentKHR(v->queue, &present);
    if (r == VK_SUCCESS || r == VK_SUBOPTIMAL_KHR)
        return;
    require(r == VK_ERROR_OUT_OF_DATE_KHR, "present");
reset:
    VK(vkDeviceWaitIdle(v->device));
    vkDestroySwapchainKHR(v->device, v->swap, NULL);
    v->swap = VK_NULL_HANDLE;
    free(v->images);
    v->images = NULL;
}

int main(int argc, char **argv) {
    int endpoint;
    pid_t pid = launch(argc, argv, &endpoint);
    View v = {0};
    require(!SDL_Init(SDL_INIT_VIDEO), "SDL video");
    v.window = SDL_CreateWindow("OpenKart preview", SDL_WINDOWPOS_CENTERED, SDL_WINDOWPOS_CENTERED, 640,
                                480, SDL_WINDOW_VULKAN | SDL_WINDOW_RESIZABLE);
    require(v.window != NULL, SDL_GetError());
    unsigned count = 0;
    require(SDL_Vulkan_GetInstanceExtensions(v.window, &count, NULL), "extension count");
    const char **ext = calloc(count, sizeof *ext);
    require(ext && SDL_Vulkan_GetInstanceExtensions(v.window, &count, ext), "extensions");
    VkApplicationInfo app = {.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO,
                             .apiVersion = VK_API_VERSION_1_1};
    VkInstanceCreateInfo info = {.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
                                 .pApplicationInfo = &app,
                                 .enabledExtensionCount = count,
                                 .ppEnabledExtensionNames = ext};
    VK(vkCreateInstance(&info, NULL, &v.instance));
    free(ext);
    require(SDL_Vulkan_CreateSurface(v.window, v.instance, &v.surface), "SDL Vulkan surface");
    uint64_t last = 0, generation = 0, received = 0;
    for (;;) {
        SDL_Event event;
        while (SDL_PollEvent(&event))
            if (event.type == SDL_QUIT)
                goto done;
        struct pollfd p = {.fd = endpoint, .events = POLLIN};
        int result = poll(&p, 1, 10);
        if (!result || (result < 0 && errno == EINTR))
            continue;
        require(result > 0, "poll");
        OKVulkanFrame packet;
        int fd = receive_frame(endpoint, pid, &packet);
        if (fd < 0)
            break;
        OKFrame f = packet.frame;
        if (f.sequence > last && !(SDL_GetWindowFlags(v.window) & SDL_WINDOW_MINIMIZED)) {
            if (generation != f.generation) {
                if (v.device && !matches(v.adapter, &packet))
                    close_device(&v);
                if (!v.device)
                    open_device(&v, &packet);
                generation = f.generation;
            }
            display(&v, import_image(&v, &packet, fd), f);
            last = f.sequence;
            ++received;
        } else
            close(fd);
        OKRelease ack = ok_release(f);
        ssize_t sent;
        do {
            sent = send(endpoint, &ack, sizeof ack, MSG_NOSIGNAL);
        } while (sent < 0 && errno == EINTR);
        if (sent < 0 && (errno == EPIPE || errno == ECONNRESET))
            break;
        require(sent == sizeof ack, "release");
    }
    int status;
    require(waitpid(pid, &status, 0) == pid && WIFEXITED(status) && !WEXITSTATUS(status) && received,
            "child failed or no frames received");
done:
    close(endpoint);
    close_device(&v);
    vkDestroySurfaceKHR(v.instance, v.surface, NULL);
    vkDestroyInstance(v.instance, NULL);
    SDL_DestroyWindow(v.window);
    SDL_Quit();
    fprintf(stderr, "Preview frames: %llu\n", (unsigned long long)received);
    return 0;
}
