/* Disposable Linux PID1 FBO/texture interoperability fixture, not Android init or a full GLES client. */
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


#ifndef GOLDFISH_FBO_VARIANT
#define GOLDFISH_FBO_VARIANT 0
#endif
#if GOLDFISH_FBO_VARIANT < 0 || GOLDFISH_FBO_VARIANT > 2
#error "Goldfish FBO fixture expects A=0, B=1, or comparison holdout=2"
#endif

enum {
    WIDTH = 8, HEIGHT = 6, FRAME_BYTES = WIDTH * HEIGHT * 4,
    RC_CREATE_CONTEXT = 10008, RC_DESTROY_CONTEXT = 10009,
    RC_CREATE_SURFACE = 10010, RC_DESTROY_SURFACE = 10011,
    RC_CREATE_COLOR_BUFFER = 10012, RC_CLOSE_COLOR_BUFFER = 10014,
    RC_ATTACH_COLOR_BUFFER = 10015, RC_FLUSH_WINDOW = 10016, RC_MAKE_CURRENT = 10017,
    RC_READ_COLOR_BUFFER = 10023, RC_SET_PUID = 10033,
    GL_ACTIVE_TEXTURE = 2048, GL_ATTACH_SHADER = 2049, GL_BIND_ATTRIB_LOCATION = 2050,
    GL_BIND_TEXTURE = 2054, GL_BLEND_FUNC_SEPARATE = 2059,
    GL_CLEAR = 2063, GL_CLEAR_COLOR = 2064, GL_COMPILE_SHADER = 2068,
    GL_CREATE_PROGRAM = 2073, GL_CREATE_SHADER = 2074, GL_DELETE_PROGRAM = 2078,
    GL_DELETE_SHADER = 2080, GL_DELETE_TEXTURES = 2081, GL_DISABLE = 2086, GL_DISABLE_ATTRIB = 2087,
    GL_DRAW_ARRAYS = 2088, GL_ENABLE = 2090, GL_ENABLE_ATTRIB = 2091,
    GL_GEN_TEXTURES = 2101, GL_GET_ATTRIB_LOCATION = 2105,
    GL_GET_PROGRAM_IV = 2112, GL_GET_SHADER_IV = 2115, GL_GET_UNIFORM_LOCATION = 2124,
    GL_LINK_PROGRAM = 2137, GL_TEX_IMAGE_2D = 2153, GL_TEX_PARAMETER_I = 2156, GL_UNIFORM_1I = 2161,
    GL_USE_PROGRAM = 2178, GL_VIEWPORT = 2189, GL_ATTRIB_DATA = 2249, GL_SHADER_STRING = 2254,
    GL_GEN_FRAMEBUFFERS = 2099, GL_BIND_FRAMEBUFFER = 2052, GL_CHECK_FRAMEBUFFER_STATUS = 2062,
    GL_FRAMEBUFFER_TEXTURE_2D = 2095, GL_READ_PIXELS = 2140, GL_DELETE_FRAMEBUFFERS = 2077,
    GL_SCISSOR = 2144, GL_FRAMEBUFFER = 0x8d40, GL_COLOR_ATTACHMENT0 = 0x8ce0,
    GL_FRAMEBUFFER_COMPLETE = 0x8cd5, GL_FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT = 0x8cd7,
    SOURCE_BYTES = 2 * 2 * 4,
    GL_TRIANGLES = 0x0004, GL_SCISSOR_TEST = 0x0c11, GL_RGBA = 0x1908,
    GL_UNSIGNED_BYTE = 0x1401, GL_FLOAT = 0x1406, GL_COLOR_BUFFER_BIT = 0x4000,
    GL_FRAGMENT_SHADER = 0x8b30, GL_VERTEX_SHADER = 0x8b31,
    GL_COMPILE_STATUS = 0x8b81, GL_LINK_STATUS = 0x8b82,
    GL_BLEND = 0x0be2, GL_TEXTURE_2D = 0x0de1, GL_TEXTURE0 = 0x84c0,
    GL_TEXTURE_MAG_FILTER = 0x2800, GL_TEXTURE_MIN_FILTER = 0x2801,
    GL_TEXTURE_WRAP_S = 0x2802, GL_TEXTURE_WRAP_T = 0x2803,
    GL_NEAREST = 0x2600, GL_CLAMP_TO_EDGE = 0x812f,
    GL_ONE = 1, GL_SRC_ALPHA = 0x0302, GL_ONE_MINUS_SRC_ALPHA = 0x0303,
};

static void write_exact(int fd, const void *bytes, size_t count, const char *fault) {
    const uint8_t *cursor = bytes;
    while (count) {
        ssize_t wrote = write(fd, cursor, count);
        if (wrote < 0 && errno == EINTR) continue;
        if (wrote <= 0) fail(fault);
        cursor += (size_t)wrote;
        count -= (size_t)wrote;
    }
}

static void read_exact(int fd, void *bytes, size_t count, const char *fault) {
    uint8_t *cursor = bytes;
    while (count) {
        ssize_t got = read(fd, cursor, count); /* Actual blocking Goldfish driver read. */
        if (got < 0 && errno == EINTR) continue;
        if (got <= 0) fail(fault);
        cursor += (size_t)got;
        count -= (size_t)got;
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
    uint8_t wire[44];
    if (count > (sizeof(wire) - 8) / 4) fail("texture-fixed-packet-size");
    const size_t bytes = 8 + count * 4;
    put32(wire, opcode);
    put32(wire + 4, (uint32_t)bytes);
    for (size_t i = 0; i < count; ++i) put32(wire + 8 + i * 4, words[i]);
    write_exact(fd, wire, bytes, "texture-fixed-wire-write");
}

static void pio_receipt(const char *line) {
    for (size_t i = 0; line[i]; ++i) outb((uint8_t)line[i], 0xe9);
}

static uint32_t compile_shader(int fd, uint32_t type, const char *source, size_t length) {
    packet(fd, GL_CREATE_SHADER, (const uint32_t[]){type}, 1);
    uint32_t shader = read_word(fd, "shader-create-reply");
    if (!shader) fail("zero-shader-handle");
    uint8_t wire[256];
    if (!length || length > sizeof(wire) - 20 || source[length - 1] != '\0')
        fail("fixture-shader-source-length");
    put32(wire, GL_SHADER_STRING);
    put32(wire + 4, (uint32_t)(20 + length));
    put32(wire + 8, shader);
    put32(wire + 12, (uint32_t)length);
    memcpy(wire + 16, source, length); /* Actual GLSL ES input, with final NUL. */
    put32(wire + 16 + length, (uint32_t)length);
    write_exact(fd, wire, 20 + length, "shader-source-write");
    packet(fd, GL_COMPILE_SHADER, (const uint32_t[]){shader}, 1);
    packet(fd, GL_GET_SHADER_IV, (const uint32_t[]){shader, GL_COMPILE_STATUS, 4}, 3);
    if (read_word(fd, "shader-compile-status-reply") != 1) fail("shader-compilation-failed");
    return shader;
}

static void bind_attribute(int fd, uint32_t program, uint32_t index, const char *name) {
    size_t n = strlen(name) + 1;
    uint8_t wire[32];
    if (n > sizeof(wire) - 20) fail("attribute-name-bound");
    put32(wire, GL_BIND_ATTRIB_LOCATION);
    put32(wire + 4, 20 + (uint32_t)n);
    put32(wire + 8, program);
    put32(wire + 12, index);
    put32(wire + 16, (uint32_t)n);
    memcpy(wire + 20, name, n);
    write_exact(fd, wire, 20 + n, "bind-attribute-write");
}

static uint32_t query_location(int fd, uint32_t query, uint32_t program, const char *name) {
    size_t n = strlen(name) + 1;
    uint8_t wire[32];
    if (n > sizeof(wire) - 16) fail("location-name-bound");
    put32(wire, query);
    put32(wire + 4, 16 + (uint32_t)n);
    put32(wire + 8, program);
    put32(wire + 12, (uint32_t)n);
    memcpy(wire + 16, name, n);
    write_exact(fd, wire, 16 + n, "query-location-write");
    return read_word(fd, "location-reply");
}

static uint32_t link_program(int fd, uint32_t vertex, uint32_t fragment) {
    packet(fd, GL_CREATE_PROGRAM, NULL, 0);
    uint32_t program = read_word(fd, "program-create-reply");
    if (!program) fail("zero-program-handle");
    packet(fd, GL_ATTACH_SHADER, (const uint32_t[]){program, vertex}, 2);
    packet(fd, GL_ATTACH_SHADER, (const uint32_t[]){program, fragment}, 2);
    bind_attribute(fd, program, 0, "a_pos");
    bind_attribute(fd, program, 1, "a_uv");
    packet(fd, GL_LINK_PROGRAM, (const uint32_t[]){program}, 1);
    packet(fd, GL_GET_PROGRAM_IV, (const uint32_t[]){program, GL_LINK_STATUS, 4}, 3);
    if (read_word(fd, "program-link-status-reply") != 1) fail("program-link-failed");
    if (query_location(fd, GL_GET_ATTRIB_LOCATION, program, "a_pos") != 0 ||
        query_location(fd, GL_GET_ATTRIB_LOCATION, program, "a_uv") != 1)
        fail("unexpected-attribute-location");
    return program;
}

static uint32_t setup_texture(int fd) {
    packet(fd, GL_ACTIVE_TEXTURE, (const uint32_t[]){GL_TEXTURE0}, 1);
    packet(fd, GL_GEN_TEXTURES, (const uint32_t[]){1, 4}, 2);
    uint32_t texture = read_word(fd, "texture-generate-reply");
    if (!texture) fail("zero-texture-handle");
    packet(fd, GL_BIND_TEXTURE, (const uint32_t[]){GL_TEXTURE_2D, texture}, 2);
    packet(fd, GL_TEX_PARAMETER_I, (const uint32_t[]){GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST}, 3);
    packet(fd, GL_TEX_PARAMETER_I, (const uint32_t[]){GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST}, 3);
    packet(fd, GL_TEX_PARAMETER_I, (const uint32_t[]){GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE}, 3);
    packet(fd, GL_TEX_PARAMETER_I, (const uint32_t[]){GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE}, 3);
    /* NULL input: allocate storage but do not upload a single source pixel.
     * Every later nonzero source value must come from the FBO commands. */
    packet(fd, GL_TEX_IMAGE_2D,
        (const uint32_t[]){GL_TEXTURE_2D,0,GL_RGBA,2,2,0,GL_RGBA,GL_UNSIGNED_BYTE,0}, 9);
    return texture;
}

static void vertex_data(int fd, uint32_t index, const uint32_t values[12]) {
    uint8_t wire[81];
    put32(wire, GL_ATTRIB_DATA);
    put32(wire + 4, sizeof(wire));
    put32(wire + 8, index);
    put32(wire + 12, 2);       /* Six vec2s. */
    put32(wire + 16, GL_FLOAT);
    wire[20] = 0;              /* GL_FALSE normalized */
    put32(wire + 21, 0);       /* Packed stride; unaligned on the wire. */
    put32(wire + 25, 48);      /* Generated input-buffer length. */
    for (unsigned i = 0; i < 12; ++i) put32(wire + 29 + i * 4, values[i]);
    put32(wire + 77, 48);      /* API data length. */
    write_exact(fd, wire, sizeof(wire), "texture-vertex-data-write");
}

static void quad_vertices(int fd) {
    const uint32_t n = UINT32_C(0xbf800000), p = UINT32_C(0x3f800000);
    const int b = GOLDFISH_FBO_VARIANT == 1;
    const uint32_t l = b ? p : 0, r = b ? 0 : p;
    /* Six CCW positions, BL BR TR / BL TR TL. The shared diagonal
     * avoids every pixel center; GL draws two triangles in one command. */
    const uint32_t xy[] = {n,n, p,n, p,p, n,n, p,p, n,p};
    const uint32_t uv[] = {l,0, r,0, r,p, l,0, r,p, l,p};
    vertex_data(fd, 0, xy);
    vertex_data(fd, 1, uv);
}

/* Analytic expectations, never submitted to the renderer: raw GL rows start
 * at the lower left. The source varies along both axes, so a flipped row or
 * wrong texture orientation cannot accidentally match the pair of scenes. */
static void want_pixel(unsigned x, unsigned y, uint8_t rgba[4]) {
    int b = GOLDFISH_FBO_VARIANT == 1;
    int patch = b ? (x == 1 && y == 1) : (x == 0 && y == 0);
    rgba[0] = (b ? patch : !patch) ? 255 : 0;
    rgba[1] = (b ? !patch : patch) ? 255 : 0;
    rgba[2] = b ? 255 : 0;
    rgba[3] = 255;
}

static void clear_color(int fd, unsigned r, unsigned g, unsigned b) {
    uint32_t one = UINT32_C(0x3f800000);
    packet(fd, GL_CLEAR_COLOR,(const uint32_t[]){r?one:0,g?one:0,b?one:0,one},4);
    packet(fd, GL_CLEAR,(const uint32_t[]){GL_COLOR_BUFFER_BIT},1);
}

static uint32_t render_to_texture(int fd, uint32_t texture) {
    const int b = GOLDFISH_FBO_VARIANT == 1;
    packet(fd, GL_GEN_FRAMEBUFFERS, (const uint32_t[]){1,4},2);
    uint32_t fbo = read_word(fd,"fbo-generation-reply");
    if (!fbo) fail("zero-fbo-name");
    packet(fd, GL_BIND_FRAMEBUFFER,(const uint32_t[]){GL_FRAMEBUFFER,fbo},2);
    packet(fd, GL_CHECK_FRAMEBUFFER_STATUS,(const uint32_t[]){GL_FRAMEBUFFER},1);
    if (read_word(fd,"fbo-unattached-status") != GL_FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT)
        fail("fbo-should-have-no-attachment");
    packet(fd, GL_FRAMEBUFFER_TEXTURE_2D,
        (const uint32_t[]){GL_FRAMEBUFFER,GL_COLOR_ATTACHMENT0,GL_TEXTURE_2D,texture,0},5);
    packet(fd, GL_CHECK_FRAMEBUFFER_STATUS,(const uint32_t[]){GL_FRAMEBUFFER},1);
    if (read_word(fd,"fbo-attached-status") != GL_FRAMEBUFFER_COMPLETE) fail("fbo-incomplete");

    packet(fd, GL_VIEWPORT, (const uint32_t[]){0,0,2,2},4);
    packet(fd, GL_DISABLE, (const uint32_t[]){GL_SCISSOR_TEST},1);
    clear_color(fd,!b,b,b); /* A: red; B: cyan. */
    packet(fd, GL_SCISSOR,(const uint32_t[]){b?1u:0u,b?1u:0u,1,1},4);
    packet(fd, GL_ENABLE,(const uint32_t[]){GL_SCISSOR_TEST},1);
    clear_color(fd,b,!b,b); /* A: green lower left; B: magenta upper right. */

    packet(fd,GL_READ_PIXELS,(const uint32_t[]){0,0,2,2,GL_RGBA,GL_UNSIGNED_BYTE,SOURCE_BYTES},7);
    uint8_t src[SOURCE_BYTES];
    read_exact(fd,src,sizeof(src),"raw-fbo-readpixels-reply");
    for (unsigned y=0;y<2;++y) for (unsigned x=0;x<2;++x) {
        uint8_t expect[4];
        want_pixel(x,y,expect);
        if (memcmp(src+4*(2*y+x),expect,4)) fail("wrong-fbo-source-texel");
    }
    packet(fd, GL_BIND_FRAMEBUFFER,(const uint32_t[]){GL_FRAMEBUFFER,0},2);
    return fbo;
}

static void verify_pixels(const uint8_t actual[FRAME_BYTES]) {
    int b = GOLDFISH_FBO_VARIANT == 1, holdout = GOLDFISH_FBO_VARIANT == 2;
    unsigned wrong_differences = 0;
    for (unsigned y=0;y<HEIGHT;++y) for (unsigned x=0;x<WIDTH;++x) {
        /* This scene's shader uses regular UVs in A, reflected U in B. */
        uint8_t expect[4];
        want_pixel((x >= WIDTH/2) ^ b, y >= HEIGHT/2, expect);
        const uint8_t *got = actual + 4 * (y*WIDTH+x);
        if (memcmp(got,expect,4)) fail("wrong-rasterized-fbo-texture-sample");
        if (holdout && x == 7 && y == 5) expect[0] = 254; /* actual R=255 */
        for (unsigned c=0;c<4;++c) wrong_differences += got[c] != expect[c];
    }
    if (wrong_differences != (holdout?1u:0u)) fail("fbo-rasterized-holdout-mismatch");
}

static void run_fbo_probe(int graphics) {
    /* Config 0 selects an internal fixture surface, not a stock EGL config. */
    packet(graphics, RC_CREATE_CONTEXT, (const uint32_t[]){0, 0, 2}, 3);
    uint32_t context = read_word(graphics, "context-create-reply");
    packet(graphics, RC_CREATE_SURFACE, (const uint32_t[]){0, WIDTH, HEIGHT}, 3);
    uint32_t surface = read_word(graphics, "surface-create-reply");
    packet(graphics, RC_CREATE_COLOR_BUFFER, (const uint32_t[]){WIDTH, HEIGHT, GL_RGBA}, 3);
    uint32_t buffer = read_word(graphics, "buffer-create-reply");
    if (!context || !surface || !buffer) fail("zero-render-resource");
    packet(graphics, RC_ATTACH_COLOR_BUFFER, (const uint32_t[]){surface, buffer}, 2);
    packet(graphics, RC_MAKE_CURRENT, (const uint32_t[]){context, surface, surface}, 3);
    if (read_word(graphics, "bind-reply") != 1) fail("render-current-rejected");

    const char vertex[] =
        "attribute vec2 a_pos; attribute vec2 a_uv; varying vec2 v_uv;"
        "void main(){gl_Position=vec4(a_pos,0.0,1.0);v_uv=a_uv;}";
    const char fragment[] =
        "precision mediump float; varying vec2 v_uv; uniform sampler2D u_tex;"
        "void main(){gl_FragColor=texture2D(u_tex,v_uv);}";
    uint32_t vs = compile_shader(graphics, GL_VERTEX_SHADER, vertex, sizeof(vertex));
    uint32_t fs = compile_shader(graphics, GL_FRAGMENT_SHADER, fragment, sizeof(fragment));
    uint32_t program = link_program(graphics, vs, fs);
    uint32_t sampler = query_location(graphics, GL_GET_UNIFORM_LOCATION, program, "u_tex");
    if (sampler != 0) fail("unexpected-texture-sampler-location");
    packet(graphics, GL_USE_PROGRAM, (const uint32_t[]){program}, 1);
    packet(graphics, GL_UNIFORM_1I, (const uint32_t[]){sampler, 0}, 2);
    uint32_t texture = setup_texture(graphics);
    uint32_t fbo = render_to_texture(graphics,texture);
    packet(graphics, GL_VIEWPORT, (const uint32_t[]){0, 0, WIDTH, HEIGHT}, 4);
    packet(graphics, GL_DISABLE, (const uint32_t[]){GL_SCISSOR_TEST}, 1);
    const uint32_t one = UINT32_C(0x3f800000);
    const uint32_t redgreen = GOLDFISH_FBO_VARIANT == 1 ? one : 0;
    packet(graphics, GL_CLEAR_COLOR, (const uint32_t[]){redgreen, redgreen, one, one}, 4);
    packet(graphics, GL_CLEAR, (const uint32_t[]){GL_COLOR_BUFFER_BIT}, 1);
    packet(graphics, GL_ENABLE, (const uint32_t[]){GL_BLEND}, 1);
    packet(graphics, GL_BLEND_FUNC_SEPARATE,
           (const uint32_t[]){GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA, GL_ONE, GL_ONE_MINUS_SRC_ALPHA}, 4);
    quad_vertices(graphics);
    packet(graphics, GL_ENABLE_ATTRIB, (const uint32_t[]){0}, 1);
    packet(graphics, GL_ENABLE_ATTRIB, (const uint32_t[]){1}, 1);
    packet(graphics, GL_DRAW_ARRAYS, (const uint32_t[]){GL_TRIANGLES, 0, 6}, 3);
    packet(graphics, RC_FLUSH_WINDOW, (const uint32_t[]){surface}, 1);
    if (read_word(graphics, "flush-reply") != 0) fail("render-flush-rejected");
    packet(graphics, RC_READ_COLOR_BUFFER,
           (const uint32_t[]){buffer, 0, 0, WIDTH, HEIGHT, GL_RGBA, GL_UNSIGNED_BYTE, FRAME_BYTES}, 8);
    uint8_t result[FRAME_BYTES];
    read_exact(graphics, result, sizeof(result), "texture-rgba-read");
    verify_pixels(result);

    packet(graphics, GL_DISABLE_ATTRIB, (const uint32_t[]){0}, 1);
    packet(graphics, GL_DISABLE_ATTRIB, (const uint32_t[]){1}, 1);
    packet(graphics, GL_DISABLE, (const uint32_t[]){GL_BLEND}, 1);
    packet(graphics, GL_BIND_TEXTURE, (const uint32_t[]){GL_TEXTURE_2D, 0}, 2);
    packet(graphics, GL_DELETE_FRAMEBUFFERS, (const uint32_t[]){1,4,fbo}, 3);
    packet(graphics, GL_DELETE_TEXTURES, (const uint32_t[]){1, 4, texture}, 3);
    packet(graphics, GL_USE_PROGRAM, (const uint32_t[]){0}, 1);
    packet(graphics, GL_DELETE_PROGRAM, (const uint32_t[]){program}, 1);
    packet(graphics, GL_DELETE_SHADER, (const uint32_t[]){fs}, 1);
    packet(graphics, GL_DELETE_SHADER, (const uint32_t[]){vs}, 1);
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
    const uint8_t flags[4] = {0};
    write_exact(graphics, flags, sizeof(flags), "graphics-flags");
    packet(graphics, RC_SET_PUID, (const uint32_t[]){get32(puid), get32(puid + 4)}, 2);

    run_fbo_probe(graphics);
    pio_receipt(GOLDFISH_FBO_VARIANT == 1 ? "NATIVE_GOLDFISH_FBO_B=1\n" :
                GOLDFISH_FBO_VARIANT == 2 ? "NATIVE_GOLDFISH_FBO_HOLDOUT=1\n" :
                "NATIVE_GOLDFISH_FBO_A=1\n");
    for (;;) pause(); /* Renderer and registered process channels stay open. */
}
