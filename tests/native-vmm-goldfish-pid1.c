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

int main(void) {
    if (getpid() != 1) return 25;
    if (mount("sysfs", "/sys", "sysfs", MS_NOSUID | MS_NODEV | MS_NOEXEC, NULL) && errno != EBUSY) fail("sysfs");
    char id[32];
    if (!real_hid(id)) fail("acpi-hid-not-enumerated");
    int module = open("/modules/goldfish_pipe.ko", O_RDONLY | O_CLOEXEC | O_NOFOLLOW);
    if (module < 0 || (syscall(SYS_finit_module, module, "", 0) < 0 && errno != EEXIST)) fail("stock-module-load");
    close(module);
    int found = 0;
    for (unsigned attempt = 0; attempt != 150; ++attempt) {
        if (driver_bound(id)) { found = 1; break; }
        (void)nanosleep(&(struct timespec) { .tv_nsec = 20 * 1000 * 1000 }, NULL);
    }
    if (!found) fail("no-driver-bound-to-acpi-platform-device");
    int fd = open_misc();
    dprintf(STDERR_FILENO, "GOLDFISH_FIXTURE_DRIVER=GFSH0003/goldfish_pipe\n");
    if (ioperm(0xe9, 1, 1)) fail("pio-permission");
    const char driver_receipt[] = "NATIVE_GOLDFISH_DRIVER=1\n";
    for (size_t i = 0; i < sizeof(driver_receipt)-1; ++i) outb((uint8_t)driver_receipt[i], 0xe9);
    const char request[] = "NATIVE_GOLDFISH_PIPE_REQ=1\n";
    const char expected[] = "NATIVE_GOLDFISH_PIPE_REPLY=1\n";
    const char holdout[] = "NATIVE_GOLDFISH_PIPE_REPLY=0\n";
    /* Send the fixture request whole. A genuine blocking read must then
     * encounter EMPTY and request a wake; polling isn't equivalent. */
    ssize_t n;
    do n = write(fd, request, sizeof(request) - 1); while (n < 0 && errno == EINTR);
    if (n != (ssize_t)(sizeof(request) - 1)) fail("request-write");
    char received[sizeof(expected) - 1];
    size_t read_count = 0;
    while (read_count < sizeof(received)) {
        n = read(fd, received + read_count, sizeof(received) - read_count);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) fail("blocking-reply-read");
        read_count += (size_t)n;
    }
    const char *proof = NULL;
    if (!memcmp(received, expected, sizeof(received))) proof = "NATIVE_GOLDFISH_PIPE=1\n";
    else if (!memcmp(received, holdout, sizeof(received))) proof = "NATIVE_GOLDFISH_PIPE_HOLDOUT=1\n";
    if (!proof) fail("wrong-whole-reply");
    for (size_t i = 0; proof[i]; ++i) outb((uint8_t)proof[i], 0xe9);
    for (;;) pause(); /* Keep the verified pipe open until VMM stops the fixture. */
}
