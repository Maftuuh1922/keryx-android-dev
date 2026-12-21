#define _GNU_SOURCE
#include <drm.h>
#include <drm_fourcc.h>
#include <drm_mode.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/io.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>
#include "native-vmm-gpu-modules.h"

#define PCI_SYSFS "/sys/bus/pci/devices/0000:00:02.0"
#define WIDTH 640u
#define HEIGHT 480u
#define FLIP_TOKEN UINT64_C(0x4b45525958475055)
#define CONNECTED 1u /* kernel's connector_status_connected */

struct pipeline { uint32_t connector, crtc; struct drm_mode_modeinfo mode; };
struct dumb { uint32_t fb, pitch; uint8_t *pixels; };

static _Noreturn void fail(const char *why) {
    dprintf(STDERR_FILENO, "DRM_FIXTURE_FAIL=%s errno=%d\n", why, errno);
    for (;;) pause();
}

static int call(int fd, unsigned long cmd, void *data) {
    int result;
    do result = ioctl(fd, cmd, data); while (result < 0 && errno == EINTR);
    return result;
}

static int sysfs_eq(const char *path, const char *expected) {
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    char data[64] = {0};
    ssize_t n = read(fd, data, sizeof(data) - 1);
    close(fd);
    return n > 0 && !strcmp(data, expected);
}

static int driver_is(const char *path, const char *expected) {
    char data[PATH_MAX];
    ssize_t n = readlink(path, data, sizeof(data) - 1);
    if (n <= 0 || (size_t)n >= sizeof(data) - 1) return 0;
    data[n] = '\0';
    char *last = strrchr(data, '/');
    return last && !strcmp(last + 1, expected);
}

static int drm_card(void) {
    char pci[PATH_MAX];
    if (!sysfs_eq(PCI_SYSFS "/vendor", "0x1af4\n") || !sysfs_eq(PCI_SYSFS "/device", "0x1050\n") ||
        !driver_is(PCI_SYSFS "/driver", "virtio-pci") || !realpath(PCI_SYSFS, pci)) return -1;
    /* Linux 6.18.69 virtgpu_drv.c uses drm_dev_alloc(..., vdev->dev.parent)
     * for DMA, so cardN/device is the PCI function, not its VirtIO child.
     * Verify the child driver independently, then the DRM UAPI and parent. */
    DIR *children = opendir(PCI_SYSFS);
    if (!children) return -1;
    int bound = 0;
    for (struct dirent *ent; (ent = readdir(children)); ) {
        const char *name = ent->d_name;
        if (strncmp(name, "virtio", 6) || !name[6] ||
            strspn(name + 6, "0123456789") != strlen(name + 6)) continue;
        char link[PATH_MAX];
        int count = snprintf(link, sizeof(link), PCI_SYSFS "/%s/driver", name);
        if (count > 0 && (size_t)count < sizeof(link) && driver_is(link, "virtio_gpu")) {
            bound = 1;
            break;
        }
    }
    closedir(children);
    if (!bound) return -1;
    for (unsigned i = 0; i != 8; ++i) {
        char sysfs[128], device[PATH_MAX];
        snprintf(sysfs, sizeof(sysfs), "/sys/class/drm/card%u/device", i);
        if (!realpath(sysfs, device) || strcmp(device, pci)) continue;
        char node[40], name[64] = {0};
        snprintf(node, sizeof(node), "/dev/dri/card%u", i);
        int fd = open(node, O_RDWR | O_CLOEXEC | O_NOFOLLOW);
        if (fd < 0) continue;
        struct stat st;
        struct drm_version version = { .name_len = sizeof(name) - 1, .name = name };
        if (!fstat(fd, &st) && S_ISCHR(st.st_mode) && !call(fd, DRM_IOCTL_VERSION, &version) &&
            !strcmp(name, "virtio_gpu")) return fd;
        close(fd);
    }
    return -1;
}

static struct pipeline select_pipeline(int fd) {
    uint32_t connectors[16], crtcs[16];
    struct drm_mode_card_res res = {
        .count_connectors = 16, .count_crtcs = 16,
        .connector_id_ptr = (uintptr_t)connectors, .crtc_id_ptr = (uintptr_t)crtcs,
    };
    if (call(fd, DRM_IOCTL_MODE_GETRESOURCES, &res) < 0 || res.count_connectors > 16 ||
        !res.count_crtcs || res.count_crtcs > 16) fail("get-resources");
    for (uint32_t c = 0; c < res.count_connectors; ++c) {
        struct drm_mode_modeinfo modes[128];
        uint32_t encoders[16];
        struct drm_mode_get_connector info = { .connector_id = connectors[c] };
        if (call(fd, DRM_IOCTL_MODE_GETCONNECTOR, &info) < 0) continue;
        info.count_modes = 128;
        info.count_encoders = 16;
        /* GETCONNECTOR writes back available properties, but this test did
         * not allocate property ID/value arrays. Ask only for modes/encoders. */
        info.count_props = 0;
        info.modes_ptr = (uintptr_t)modes;
        info.encoders_ptr = (uintptr_t)encoders;
        if (call(fd, DRM_IOCTL_MODE_GETCONNECTOR, &info) < 0 || info.connection != CONNECTED ||
            !info.count_encoders || info.count_encoders > 16 || info.count_modes > 128) continue;
        int mode = -1;
        for (uint32_t m = 0; m < info.count_modes; ++m) {
            if (modes[m].hdisplay != WIDTH || modes[m].vdisplay != HEIGHT) continue;
            mode = (int)m;
            if (modes[m].type & DRM_MODE_TYPE_PREFERRED) break;
        }
        if (mode < 0) continue;
        for (uint32_t e = 0; e < info.count_encoders; ++e) {
            struct drm_mode_get_encoder enc = { .encoder_id = encoders[e] };
            if (call(fd, DRM_IOCTL_MODE_GETENCODER, &enc) < 0) continue;
            for (uint32_t i = 0; i < res.count_crtcs; ++i)
                if (enc.possible_crtcs & (1u << i))
                    return (struct pipeline) { connectors[c], crtcs[i], modes[mode] };
        }
    }
    fail("no-connected-640x480-mode");
}

static struct dumb create_dumb(int fd) {
    struct drm_mode_create_dumb create = { .width = WIDTH, .height = HEIGHT, .bpp = 32 };
    if (call(fd, DRM_IOCTL_MODE_CREATE_DUMB, &create) < 0 || !create.handle || create.pitch != WIDTH * 4 ||
        create.size < (uint64_t)create.pitch * HEIGHT || create.size > (8u << 20)) fail("create-dumb");
    struct drm_mode_map_dumb map = { .handle = create.handle };
    if (call(fd, DRM_IOCTL_MODE_MAP_DUMB, &map) < 0 || map.offset > INT64_MAX) fail("map-dumb");
    uint8_t *pixels = mmap(NULL, create.size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, (off_t)map.offset);
    if (pixels == MAP_FAILED) fail("mmap-dumb");
    struct drm_mode_fb_cmd2 add = {
        .width = WIDTH, .height = HEIGHT, .pixel_format = DRM_FORMAT_XRGB8888,
        .handles = { create.handle }, .pitches = { create.pitch },
    };
    if (call(fd, DRM_IOCTL_MODE_ADDFB2, &add) < 0 || !add.fb_id) fail("add-fb2");
    return (struct dumb) { add.fb_id, create.pitch, pixels };
}

static void paint(struct dumb fb, int final) {
    for (unsigned y = 0; y < HEIGHT; ++y) for (unsigned x = 0; x < WIDTH; ++x) {
        uint8_t *p = fb.pixels + y * fb.pitch + x * 4;
        p[0] = final ? (uint8_t)((x ^ y) * 7u + 0x2du) : 0x18;
        p[1] = final ? (uint8_t)(x + 5u * y + 0x7bu) : 0x33;
        p[2] = final ? (uint8_t)(3u * x + y + 0x35u) : 0xa6;
        p[3] = 0xff;
#ifdef GPU_BAD_PIXEL
        if (final && x == WIDTH / 2 && y == HEIGHT / 2) p[2] ^= 1u;
#endif
    }
    __sync_synchronize();
}

static void wait_flip(int fd, uint32_t crtc) {
    for (unsigned i = 0; i < 12; ++i) {
        struct pollfd file = { .fd = fd, .events = POLLIN };
        if (poll(&file, 1, 500) <= 0 || !(file.revents & POLLIN)) continue;
        uint8_t bytes[1024];
        ssize_t n = read(fd, bytes, sizeof(bytes));
        for (size_t at = 0; n > 0 && at + sizeof(struct drm_event) <= (size_t)n; ) {
            struct drm_event event;
            memcpy(&event, bytes + at, sizeof(event));
            if (event.length < sizeof(event) || event.length > (size_t)n - at) fail("drm-event-shape");
            if (event.type == DRM_EVENT_FLIP_COMPLETE && event.length == sizeof(struct drm_event_vblank)) {
                struct drm_event_vblank flip;
                memcpy(&flip, bytes + at, sizeof(flip));
                if (flip.user_data == FLIP_TOKEN && (!flip.crtc_id || flip.crtc_id == crtc)) return;
            }
            at += event.length;
        }
    }
    fail("page-flip-event");
}

static void dirty(int fd, uint32_t fb) {
    struct drm_clip_rect clip = { .x2 = WIDTH, .y2 = HEIGHT };
    struct drm_mode_fb_dirty_cmd cmd = { .fb_id = fb, .num_clips = 1, .clips_ptr = (uintptr_t)&clip };
    if (call(fd, DRM_IOCTL_MODE_DIRTYFB, &cmd) < 0) fail("dirty-fb");
}

int main(void) {
    if (getpid() != 1) return 25;
    if (mount("devtmpfs", "/dev", "devtmpfs", MS_NOSUID, "mode=0755") && errno != EBUSY) fail("devtmpfs");
    if (mount("sysfs", "/sys", "sysfs", MS_NOSUID | MS_NODEV | MS_NOEXEC, NULL) && errno != EBUSY) fail("sysfs");
    for (size_t i = 0; gpu_modules[i]; ++i) {
        int fd = open(gpu_modules[i], O_RDONLY | O_CLOEXEC | O_NOFOLLOW);
        if (fd < 0 || (syscall(SYS_finit_module, fd, "", 0) < 0 && errno != EEXIST)) fail(gpu_modules[i]);
        close(fd);
    }
    int fd = -1;
    for (unsigned i = 0; i < 150 && fd < 0; ++i) {
        fd = drm_card();
        if (fd < 0) (void)nanosleep(&(struct timespec) { .tv_nsec = 20 * 1000 * 1000 }, NULL);
    }
    if (fd < 0 || call(fd, DRM_IOCTL_SET_MASTER, NULL) < 0) fail("open-virtio-drm-card");
    struct drm_get_cap cap = { .capability = DRM_CAP_DUMB_BUFFER };
    if (call(fd, DRM_IOCTL_GET_CAP, &cap) < 0 || cap.value != 1) fail("dumb-buffer-cap");
    struct pipeline view = select_pipeline(fd);
    struct dumb initial = create_dumb(fd), final = create_dumb(fd);
    paint(initial, 0);
    paint(final, 1);
    struct drm_mode_crtc set = {
        .set_connectors_ptr = (uintptr_t)&view.connector, .count_connectors = 1,
        .crtc_id = view.crtc, .fb_id = initial.fb, .mode_valid = 1, .mode = view.mode,
    };
    if (call(fd, DRM_IOCTL_MODE_SETCRTC, &set) < 0) fail("set-crtc");
    dirty(fd, initial.fb);
    struct drm_mode_crtc_page_flip flip = {
        .crtc_id = view.crtc, .fb_id = final.fb, .flags = DRM_MODE_PAGE_FLIP_EVENT, .user_data = FLIP_TOKEN,
    };
    if (call(fd, DRM_IOCTL_MODE_PAGE_FLIP, &flip) < 0) fail("request-page-flip");
    wait_flip(fd, view.crtc);
    struct drm_mode_crtc observed = { .crtc_id = view.crtc };
    if (call(fd, DRM_IOCTL_MODE_GETCRTC, &observed) < 0 || observed.fb_id != final.fb || !observed.mode_valid)
        fail("verify-active-fb");
    dirty(fd, final.fb);
    if (ioperm(0xe9, 1, 1)) fail("guest-write-completion");
    const char done[] = "NATIVE_VIRTIO_GPU_DRM_FLIP=1\n";
    for (size_t i = 0; i < sizeof(done) - 1; ++i) outb(done[i], 0xe9);
    for (;;) pause();
}
