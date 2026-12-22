/* Standalone disposable Linux PID1: stock Goldfish driver, not Android init or a stock EGL client.
 * No host-side GL or external graphics engine. All config replies and pixels are consumed from the pipe. */
#define _GNU_SOURCE
#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/io.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/sysmacros.h>
#include <time.h>
#include <unistd.h>

#define ACPI_BUS "/sys/bus/acpi/devices"
#define MISC "goldfish_pipe_dprctd"
#define DEVICE "/dev/" MISC

static _Noreturn void fail(const char *reason) {
    dprintf(STDERR_FILENO, "GOLDFISH_FIXTURE_FAIL=%s errno=%d\n", reason, errno);
    for (;;) pause();
}

static int read_line(const char *path, char *out, size_t cap) {
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    ssize_t count = read(fd, out, cap - 1);
    close(fd);
    if (count <= 0 || (size_t)count >= cap - 1) return 0;
    out[count] = '\0';
    return 1;
}

static int real_hid(char name[32]) {
    DIR *dir = opendir(ACPI_BUS);
    if (!dir) return 0;
    struct dirent *entry;
    unsigned matches = 0;
    while ((entry = readdir(dir)) != NULL) {
        const char *id = entry->d_name;
        if (strlen(id) != 11 || strncmp(id, "GFSH0003:", 9) ||
            !isxdigit((unsigned char)id[9]) || !isxdigit((unsigned char)id[10])) continue;
        char path[128], hid[32];
        snprintf(path, sizeof(path), ACPI_BUS "/%.*s/hid", 11, id);
        if (!read_line(path, hid, sizeof(hid)) || strcmp(hid, "GFSH0003\n")) continue;
        memcpy(name, id, 12);
        ++matches;
    }
    closedir(dir);
    return matches == 1;
}

static int driver_bound(const char *id) {
    char path[PATH_MAX], physical[PATH_MAX], platform[PATH_MAX], link[PATH_MAX];
    snprintf(path, sizeof(path), ACPI_BUS "/%s/physical_node", id);
    if (!realpath(path, physical)) return 0;
    snprintf(path, sizeof(path), "/sys/bus/platform/devices/%s", id);
    if (!realpath(path, platform) || strcmp(physical, platform)) return 0;
    snprintf(path, sizeof(path), "/sys/bus/platform/devices/%s/driver", id);
    ssize_t n = readlink(path, link, sizeof(link) - 1);
    if (n <= 0 || (size_t)n >= sizeof(link) - 1) return 0;
    link[n] = '\0';
    const char *last = strrchr(link, '/');
    return last && !strcmp(last + 1, "goldfish_pipe");
}

static int open_misc(void) {
    char hint[64], after;
    unsigned maj, min;
    if (!read_line("/sys/class/misc/" MISC "/dev", hint, sizeof(hint)) ||
        sscanf(hint, "%u:%u%c", &maj, &min, &after) != 3 || after != '\n' || maj != 10 || min >= (1u << 20))
        fail("misc-sysfs-dev-number");
    dev_t id = makedev(maj, min);
    /* The stock kernel need not use devtmpfs. Create only the misc node
     * attested by its actual driver, within this disposable guest initramfs. */
    if (mknod(DEVICE, S_IFCHR | 0600, id) < 0 && errno != EEXIST) fail("misc-mknod");
    struct stat attr;
    if (lstat(DEVICE, &attr) < 0 || !S_ISCHR(attr.st_mode) || attr.st_rdev != id) fail("misc-node-identity");
    int fd = open(DEVICE, O_RDWR | O_CLOEXEC | O_NOFOLLOW);  /* Blocking by design. */
    if (fd < 0 || fstat(fd, &attr) < 0 || !S_ISCHR(attr.st_mode) || attr.st_rdev != id) fail("misc-open");
    return fd;
}


#ifndef GOLDFISH_CONFIG_VARIANT
#define GOLDFISH_CONFIG_VARIANT 0
#endif
#if GOLDFISH_CONFIG_VARIANT < 0 || GOLDFISH_CONFIG_VARIANT > 2
#error "Goldfish config fixture expects A=0, B=1, or comparison holdout=2"
#endif

enum {
    WIDTH = 5, HEIGHT = 3, FRAME_BYTES = WIDTH * HEIGHT * 4,
    RC_NUM_CONFIGS = 10004, RC_GET_CONFIGS = 10005, RC_CHOOSE_CONFIG = 10006,
    RC_CREATE_CONTEXT = 10008, RC_DESTROY_CONTEXT = 10009,
    RC_CREATE_SURFACE = 10010, RC_DESTROY_SURFACE = 10011,
    RC_CREATE_COLOR_BUFFER = 10012, RC_CLOSE_COLOR_BUFFER = 10014,
    RC_ATTACH_COLOR_BUFFER = 10015, RC_FLUSH_WINDOW = 10016, RC_MAKE_CURRENT = 10017,
    RC_READ_COLOR_BUFFER = 10023, RC_SET_PUID = 10033,
    GL_CLEAR = 2063, GL_CLEAR_COLOR = 2064, GL_DISABLE = 2086, GL_ENABLE = 2090,
    GL_SCISSOR = 2144, GL_RGBA = 0x1908, GL_UNSIGNED_BYTE = 0x1401,
    GL_SCISSOR_TEST = 0x0c11, GL_COLOR_BUFFER_BIT = 0x4000,
};

static void write_exact(int fd, const void *bytes, size_t n, const char *fault) {
    const uint8_t *cursor = bytes;
    while (n) {
        ssize_t wrote = write(fd, cursor, n);
        if (wrote < 0 && errno == EINTR) continue;
        if (wrote <= 0) fail(fault);
        cursor += (size_t)wrote;
        n -= (size_t)wrote;
    }
}

static void read_exact(int fd, void *bytes, size_t n, const char *fault) {
    uint8_t *cursor = bytes;
    while (n) {
        /* Keep these blocking reads on the actual misc driver, never read
         * samples from initramfs and do not poll a synthetic file. */
        ssize_t got = read(fd, cursor, n);
        if (got < 0 && errno == EINTR) continue;
        if (got <= 0) fail(fault);
        cursor += (size_t)got;
        n -= (size_t)got;
    }
}

static void put32(uint8_t *b, uint32_t value) {
    for (unsigned i = 0; i < 4; ++i) b[i] = (uint8_t)(value >> (8 * i));
}

static uint32_t get32(const uint8_t *b) {
    uint32_t value = 0;
    for (unsigned i = 0; i < 4; ++i) value |= (uint32_t)b[i] << (8 * i);
    return value;
}

static uint32_t read_word(int fd, const char *fault) {
    uint8_t b[4];
    read_exact(fd, b, sizeof(b), fault);
    return get32(b);
}

static void packet(int fd, uint32_t opcode, const uint32_t *words, size_t count) {
    uint8_t wire[192];
    if (count > (sizeof(wire) - 8) / 4) fail("fixture-packet-size");
    const size_t bytes = 8 + count * 4;
    put32(wire, opcode);
    put32(wire + 4, (uint32_t)bytes);
    for (size_t i = 0; i < count; ++i) put32(wire + 8 + i * 4, words[i]);
    write_exact(fd, wire, bytes, "render-wire-write");
}

/* These constraints describe the fixture's actual RGBA8 CPU storage and bounded
 * pbuffer profile. It does not claim an EGL window, ES API conformance or MSAA.
 * Header order is not semantic: look up each actual attribute and reject any
 * missing, duplicate or extra columns before accepting a row. */
enum {
    EGL_BUFFER_SIZE = 0x3020, EGL_ALPHA_SIZE = 0x3021, EGL_BLUE_SIZE = 0x3022,
    EGL_GREEN_SIZE = 0x3023, EGL_RED_SIZE = 0x3024, EGL_DEPTH_SIZE = 0x3025,
    EGL_STENCIL_SIZE = 0x3026, EGL_CONFIG_CAVEAT = 0x3027, EGL_CONFIG_ID = 0x3028,
    EGL_MAX_PBUFFER_HEIGHT = 0x302a, EGL_MAX_PBUFFER_PIXELS = 0x302b,
    EGL_MAX_PBUFFER_WIDTH = 0x302c, EGL_SAMPLES = 0x3031, EGL_SAMPLE_BUFFERS = 0x3032,
    EGL_SURFACE_TYPE = 0x3033, EGL_NONE = 0x3038, EGL_COLOR_BUFFER_TYPE = 0x303f,
    EGL_RENDERABLE_TYPE = 0x3040, EGL_CONFORMANT = 0x3042, EGL_PBUFFER_BIT = 1,
    EGL_RGB_BUFFER = 0x308e, EGL_NON_CONFORMANT_CONFIG = 0x3051,
};

struct attr { uint32_t key, val; };
static const struct attr offscreen[] = {
    {EGL_RED_SIZE,8}, {EGL_GREEN_SIZE,8}, {EGL_BLUE_SIZE,8}, {EGL_ALPHA_SIZE,8},
    {EGL_BUFFER_SIZE,32}, {EGL_DEPTH_SIZE,0}, {EGL_STENCIL_SIZE,0},
    {EGL_CONFIG_CAVEAT,EGL_NON_CONFORMANT_CONFIG}, {EGL_CONFIG_ID,1},
    {EGL_MAX_PBUFFER_HEIGHT,64}, {EGL_MAX_PBUFFER_WIDTH,64}, {EGL_MAX_PBUFFER_PIXELS,4096},
    {EGL_SAMPLES,0}, {EGL_SAMPLE_BUFFERS,0}, {EGL_SURFACE_TYPE,EGL_PBUFFER_BIT},
    {EGL_COLOR_BUFFER_TYPE,EGL_RGB_BUFFER}, {EGL_RENDERABLE_TYPE,0}, {EGL_CONFORMANT,0}
};
enum { ATTRS = sizeof(offscreen) / sizeof(offscreen[0]), TABLE_BYTES = 2 * ATTRS * 4 };

static void check_table(int fd) {
    packet(fd, RC_NUM_CONFIGS, (const uint32_t[]){4}, 1);
    uint32_t attrs = read_word(fd, "attribute-count-reply");
    uint32_t rows = read_word(fd, "config-count-reply");
    if (attrs != ATTRS || rows != 1) fail("offscreen-table-dimensions");
    packet(fd, RC_GET_CONFIGS, (const uint32_t[]){TABLE_BYTES,TABLE_BYTES}, 2);
    uint8_t bytes[TABLE_BYTES];
    read_exact(fd, bytes, sizeof(bytes), "config-matrix");
    if (read_word(fd,"config-matrix-row-count") != rows) fail("config-matrix-count");
    uint32_t seen = 0;
    for (uint32_t column = 0; column < attrs; ++column) {
        uint32_t key = get32(bytes + column * 4);
        uint32_t val = get32(bytes + (attrs + column) * 4);
        size_t i = 0;
        while (i < ATTRS && key != offscreen[i].key) ++i;
        if (i == ATTRS || (seen & (UINT32_C(1) << i)) || val != offscreen[i].val)
            fail("wrong-or-duplicate-config-attribute");
        seen |= UINT32_C(1) << i;
    }
    if (seen != (UINT32_C(1) << ATTRS) - 1) fail("missing-config-attributes");
}

static uint32_t choose_profile(int fd, uint32_t depth, uint32_t wanted_count) {
    const uint32_t criteria[] = {EGL_SURFACE_TYPE,EGL_PBUFFER_BIT,EGL_RED_SIZE,8,
        EGL_GREEN_SIZE,8,EGL_BLUE_SIZE,8,EGL_ALPHA_SIZE,8,EGL_DEPTH_SIZE,depth,
        EGL_RENDERABLE_TYPE,0,EGL_NONE};
    enum { N = sizeof(criteria)/sizeof(criteria[0]) };
    uint32_t body[N+4];
    body[0] = sizeof(criteria);
    memcpy(body+1, criteria, sizeof(criteria));
    body[N+1] = sizeof(criteria);
    body[N+2] = 4;
    body[N+3] = 1;
    packet(fd, RC_CHOOSE_CONFIG, body, N+4);
    /* Out-array first, then rcChooseConfig's return. A zero index is valid on
     * success only; a zero match count must never be treated as row zero. */
    uint32_t index = read_word(fd,"choose-config-index");
    uint32_t count = read_word(fd,"choose-config-count");
    if (count != wanted_count || (count && index >= 1)) fail("choose-config-projection");
    return index;
}

static void pio_receipt(const char *line) {
    for (size_t i = 0; line[i]; ++i) outb((uint8_t)line[i], 0xe9);
}

static void clear_color(int fd, unsigned red, unsigned green, unsigned blue) {
    /* Encode exact IEEE754 bit patterns. Fixture mode does not link GLES/EGL. */
    const uint32_t one = UINT32_C(0x3f800000);
    const uint32_t rgba[] = {red ? one : 0, green ? one : 0, blue ? one : 0, one};
    packet(fd, GL_CLEAR_COLOR, rgba, sizeof(rgba) / sizeof(rgba[0]));
    packet(fd, GL_CLEAR, (const uint32_t[]){GL_COLOR_BUFFER_BIT}, 1);
}

static void verify_pixels(const uint8_t actual[FRAME_BYTES]) {
    const int b = GOLDFISH_CONFIG_VARIANT == 1;
    const int holdout = GOLDFISH_CONFIG_VARIANT == 2;
    unsigned holdout_differences = 0;
    for (unsigned y = 0; y < HEIGHT; ++y) for (unsigned x = 0; x < WIDTH; ++x) {
        /* Raw QPR2 pixel transfer rows start at lower-left y=0. These
         * predicates are an independent guest expectation, never an upload. */
        const int patch_a = x >= 1 && x < 4 && y < 2;
        const int patch_b = x >= 3 && y >= 1;
        const uint8_t rgba[4] = {
            b ? (patch_b ? 255 : 0) : (patch_a ? 0 : 255),
            b ? (patch_b ? 255 : 0) : (patch_a ? 255 : 0),
            b ? 255 : 0, 255
        };
        for (unsigned k = 0; k < 4; ++k) {
            const uint8_t got = actual[(y * WIDTH + x) * 4 + k];
            if (got != rgba[k]) fail("render-independent-pixel-mismatch");
            uint8_t second_expectation = rgba[k];
            if (holdout && x == 4 && y == 2 && k == 0) second_expectation = 254;
            holdout_differences += got != second_expectation;
        }
    }
    if (holdout_differences != (holdout ? 1u : 0u)) fail("render-expected-holdout-mismatch");
}

static void run_config_probe(int graphics) {
    check_table(graphics);
    (void)choose_profile(graphics, 24, 0);  /* Same RGBA request, unsupported depth. */
    uint32_t selected = choose_profile(graphics, 0, 1);
    packet(graphics, RC_CREATE_CONTEXT, (const uint32_t[]){selected, 0, 2}, 3);
    uint32_t context = read_word(graphics, "context-create-reply");
    packet(graphics, RC_CREATE_SURFACE, (const uint32_t[]){selected, WIDTH, HEIGHT}, 3);
    uint32_t surface = read_word(graphics, "surface-create-reply");
    packet(graphics, RC_CREATE_COLOR_BUFFER, (const uint32_t[]){WIDTH, HEIGHT, GL_RGBA}, 3);
    uint32_t buffer = read_word(graphics, "buffer-create-reply");
    if (!context || !surface || !buffer) fail("zero-render-resource");
    packet(graphics, RC_ATTACH_COLOR_BUFFER, (const uint32_t[]){surface, buffer}, 2);
    packet(graphics, RC_MAKE_CURRENT, (const uint32_t[]){context, surface, surface}, 3);
    if (read_word(graphics, "bind-reply") != 1) fail("render-current-rejected");

    packet(graphics, GL_DISABLE, (const uint32_t[]){GL_SCISSOR_TEST}, 1);
    if (GOLDFISH_CONFIG_VARIANT == 1) clear_color(graphics, 0, 0, 1);
    else clear_color(graphics, 1, 0, 0);
    if (GOLDFISH_CONFIG_VARIANT == 1) {
        packet(graphics, GL_SCISSOR, (const uint32_t[]){3, 1, 2, 2}, 4);
        packet(graphics, GL_ENABLE, (const uint32_t[]){GL_SCISSOR_TEST}, 1);
        clear_color(graphics, 1, 1, 1);
    } else {
        packet(graphics, GL_SCISSOR, (const uint32_t[]){1, 0, 3, 2}, 4);
        packet(graphics, GL_ENABLE, (const uint32_t[]){GL_SCISSOR_TEST}, 1);
        clear_color(graphics, 0, 1, 0);
    }
    packet(graphics, RC_FLUSH_WINDOW, (const uint32_t[]){surface}, 1);
    if (read_word(graphics, "flush-reply") != 0) fail("render-flush-rejected");
    packet(graphics, RC_READ_COLOR_BUFFER,
           (const uint32_t[]){buffer, 0, 0, WIDTH, HEIGHT, GL_RGBA, GL_UNSIGNED_BYTE, FRAME_BYTES}, 8);
    uint8_t result[FRAME_BYTES];
    read_exact(graphics, result, sizeof(result), "render-rgba-read");
    verify_pixels(result);

    packet(graphics, RC_MAKE_CURRENT, (const uint32_t[]){0, 0, 0}, 3);
    if (read_word(graphics, "unbind-reply") != 1) fail("render-unbind-rejected");
    packet(graphics, RC_DESTROY_CONTEXT, (const uint32_t[]){context}, 1);
    packet(graphics, RC_DESTROY_SURFACE, (const uint32_t[]){surface}, 1);
    packet(graphics, RC_CLOSE_COLOR_BUFFER, (const uint32_t[]){buffer}, 1);
}

int main(void) {
    if (getpid() != 1) return 25;
    if (mount("sysfs", "/sys", "sysfs", MS_NOSUID | MS_NODEV | MS_NOEXEC, NULL) && errno != EBUSY) fail("sysfs");
    char id[32];
    if (!real_hid(id)) fail("acpi-hid-not-enumerated");
    int module = open("/modules/goldfish_pipe.ko", O_RDONLY | O_CLOEXEC | O_NOFOLLOW);
    if (module < 0 || (syscall(SYS_finit_module, module, "", 0) < 0 && errno != EEXIST)) fail("stock-module-load");
    close(module);
    int bound = 0;
    for (unsigned i = 0; i < 150; ++i) {
        if (driver_bound(id)) { bound = 1; break; }
        (void)nanosleep(&(struct timespec){ .tv_nsec = 20 * 1000 * 1000 }, NULL);
    }
    if (!bound) fail("no-driver-bound-to-acpi-platform-device");

    int process = open_misc(), graphics = open_misc();
    if (ioperm(0xe9, 1, 1)) fail("pio-permission");
    pio_receipt("NATIVE_GOLDFISH_DRIVER=1\n");

    const char process_service[] = "pipe:GLProcessPipe";
    const char render_service[] = "pipe:opengles";
    write_exact(process, process_service, sizeof(process_service), "process-selector");
    uint8_t confirm[4];
    put32(confirm, 100);
    write_exact(process, confirm, sizeof(confirm), "process-confirm");
    uint8_t puid[8];
    read_exact(process, puid, sizeof(puid), "process-puid-read");
    if (get32(puid) == 0 && get32(puid + 4) == 0) fail("zero-puid");

    write_exact(graphics, render_service, sizeof(render_service), "graphics-selector");
    const uint8_t client_flags[4] = {0};
    write_exact(graphics, client_flags, sizeof(client_flags), "graphics-flags");
    packet(graphics, RC_SET_PUID, (const uint32_t[]){get32(puid), get32(puid + 4)}, 2);

    run_config_probe(graphics);
    pio_receipt(GOLDFISH_CONFIG_VARIANT == 1 ? "NATIVE_GOLDFISH_CONFIG_B=1\n" :
                GOLDFISH_CONFIG_VARIANT == 2 ? "NATIVE_GOLDFISH_CONFIG_HOLDOUT=1\n" :
                "NATIVE_GOLDFISH_CONFIG_A=1\n");
    for (;;) pause(); /* Renderer and process pipes remain open through proof. */
}
