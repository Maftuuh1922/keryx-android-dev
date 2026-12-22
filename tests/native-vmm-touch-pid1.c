#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <linux/input.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/io.h>
#include <sys/ioctl.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/sysmacros.h>
#include <time.h>
#include <unistd.h>

#define PCI_SYSFS "/sys/bus/pci/devices/0000:00:08.0"
#define BIT_BYTES(top) ((top) / 8u + 1u)
#define EXPECTED_NAME "Android Agent Verify Touch"

static _Noreturn void fail(const char *reason) {
    dprintf(STDERR_FILENO, "TOUCH_FIXTURE_FAIL=%s errno=%d\n", reason, errno);
    for (;;) pause();
}

static int sysfs_value(const char *path, const char *want) {
    char data[96] = {0};
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    ssize_t n = read(fd, data, sizeof(data) - 1);
    close(fd);
    return n > 0 && !strcmp(data, want);
}

static int driver_is(const char *path, const char *want) {
    char target[PATH_MAX];
    ssize_t n = readlink(path, target, sizeof(target) - 1);
    if (n < 1 || (size_t)n >= sizeof(target) - 1) return 0;
    target[n] = '\0';
    const char *base = strrchr(target, '/');
    return base && !strcmp(base + 1, want);
}

static int check_ancestry(unsigned index, char *sysfs, size_t sysfs_size) {
    char pci[PATH_MAX], target[PATH_MAX], driver[PATH_MAX];
    if (!sysfs_value(PCI_SYSFS "/vendor", "0x1af4\n") ||
        !sysfs_value(PCI_SYSFS "/device", "0x1052\n") || !driver_is(PCI_SYSFS "/driver", "virtio-pci") ||
        !realpath(PCI_SYSFS, pci)) return 0;
    snprintf(sysfs, sysfs_size, "/sys/class/input/event%u/device", index);
    size_t n = strlen(pci);
    if (!realpath(sysfs, target) || strncmp(target, pci, n) || target[n] != '/') return 0;
    const char *child = target + n + 1;
    if (strncmp(child, "virtio", 6)) return 0;
    const char *digits = child + 6;
    size_t count = strspn(digits, "0123456789");
    if (!count || count > 9 || strncmp(digits + count, "/input/", 7)) return 0;
    int len = snprintf(driver, sizeof(driver), "%s/%.*s/driver", pci, (int)(6 + count), child);
    return len > 0 && (size_t)len < sizeof(driver) && driver_is(driver, "virtio_input");
}

static int has_bit(const uint8_t *bits, unsigned n) {
    return (bits[n / 8] >> (n % 8)) & 1;
}

static int valid_device(int fd) {
    char name[64] = {0};
    struct input_id id;
    uint8_t types[BIT_BYTES(EV_MAX)] = {0};
    uint8_t keys[BIT_BYTES(KEY_MAX)] = {0};
    uint8_t positions[BIT_BYTES(ABS_MAX)] = {0};
    uint8_t properties[BIT_BYTES(INPUT_PROP_MAX)] = {0};
    uint8_t key_state[BIT_BYTES(KEY_MAX)] = {0};
    if (ioctl(fd, EVIOCGNAME(sizeof(name) - 1), name) < 0 || strcmp(name, EXPECTED_NAME) ||
        ioctl(fd, EVIOCGID, &id) < 0 || id.bustype != BUS_VIRTUAL || id.vendor != 0x1af4 ||
        id.product != 0x1052 || id.version != 1 ||
        ioctl(fd, EVIOCGBIT(0, sizeof(types)), types) < 0 ||
        ioctl(fd, EVIOCGBIT(EV_KEY, sizeof(keys)), keys) < 0 ||
        ioctl(fd, EVIOCGBIT(EV_ABS, sizeof(positions)), positions) < 0 ||
        ioctl(fd, EVIOCGPROP(sizeof(properties)), properties) < 0 ||
        ioctl(fd, EVIOCGKEY(sizeof(key_state)), key_state) < 0 ||
        !has_bit(types, EV_SYN) || !has_bit(types, EV_KEY) || !has_bit(types, EV_ABS) ||
        has_bit(types, EV_REL) || !has_bit(properties, INPUT_PROP_DIRECT) ||
        has_bit(properties, INPUT_PROP_POINTER) || has_bit(key_state, BTN_TOUCH)) return 0;
    for (unsigned i = 0; i <= KEY_MAX; ++i) if (has_bit(keys, i) != (i == BTN_TOUCH)) return 0;
    for (unsigned i = 0; i <= ABS_MAX; ++i) if (has_bit(positions, i) != (i == ABS_X || i == ABS_Y)) return 0;
    for (unsigned i = ABS_X; i <= ABS_Y; ++i) {
        struct input_absinfo axis;
        if (ioctl(fd, EVIOCGABS(i), &axis) < 0 || axis.minimum != 0 || axis.maximum != 32767 ||
            axis.value != 0 || axis.fuzz != 0 || axis.flat != 0 || axis.resolution != 0) return 0;
    }
    return 1;
}

static int find_touchscreen(void) {
    for (unsigned i = 0; i < 32; ++i) {
        char sysfs[100], node[40], devnum[48];
        if (!check_ancestry(i, sysfs, sizeof(sysfs))) continue;
        snprintf(node, sizeof(node), "/dev/input/event%u", i);
        int fd = open(node, O_RDONLY | O_NONBLOCK | O_CLOEXEC | O_NOFOLLOW);
        if (fd < 0) continue;
        struct stat st;
        if (fstat(fd, &st) == 0 && S_ISCHR(st.st_mode)) {
            snprintf(sysfs, sizeof(sysfs), "/sys/class/input/event%u/dev", i);
            snprintf(devnum, sizeof(devnum), "%u:%u\n", major(st.st_rdev), minor(st.st_rdev));
            if (sysfs_value(sysfs, devnum) && valid_device(fd)) return fd;
        }
        close(fd);
    }
    return -1;
}

static void send_pio(unsigned short port, const char *line) {
    for (size_t i = 0; line[i]; ++i) outb((uint8_t)line[i], port);
}

int main(void) {
    if (getpid() != 1) return 25;
    if (mount("devtmpfs", "/dev", "devtmpfs", MS_NOSUID, "mode=0755") && errno != EBUSY) fail("devtmpfs");
    if (mount("sysfs", "/sys", "sysfs", MS_NOSUID | MS_NODEV | MS_NOEXEC, NULL) && errno != EBUSY) fail("sysfs");
    const char *modules[] = {"/modules/evdev.ko", "/modules/virtio_input.ko"};
    for (size_t i = 0; i < sizeof(modules) / sizeof(modules[0]); ++i) {
        int fd = open(modules[i], O_RDONLY | O_CLOEXEC | O_NOFOLLOW);
        if (fd < 0 || (syscall(SYS_finit_module, fd, "", 0) < 0 && errno != EEXIST)) fail(modules[i]);
        close(fd);
    }
    int fd = -1;
    for (unsigned retry = 0; retry < 200 && fd < 0; ++retry) {
        fd = find_touchscreen();
        if (fd < 0) (void)nanosleep(&(struct timespec) { .tv_nsec = 20 * 1000 * 1000 }, NULL);
    }
    if (fd < 0) fail("no-verified-evdev-touchscreen");
    if (ioperm(0xe9, 2, 1)) fail("pio-permission");
    const struct { uint16_t type, code; int32_t value; } expected[] = {
        {EV_KEY, BTN_TOUCH, 1}, {EV_ABS, ABS_X, 8192}, {EV_ABS, ABS_Y, 16384},
        {EV_SYN, SYN_REPORT, 0}, {EV_KEY, BTN_TOUCH, 0}, {EV_SYN, SYN_REPORT, 0},
    };
    int holdout = 0;
    size_t seen = 0, total = sizeof(expected) / sizeof(expected[0]);
    /* Arm only after opening and validating the actual evdev client. */
    send_pio(0xea, "NATIVE_VIRTIO_TOUCH_ARM=1\n");
    for (unsigned attempt = 0; attempt < 16 && seen < total; ++attempt) {
        struct pollfd waiting = { .fd = fd, .events = POLLIN };
        int ready = poll(&waiting, 1, 500);
        if (ready == 0 || (ready < 0 && errno == EINTR)) continue;
        if (ready < 0 || (waiting.revents & (POLLERR | POLLHUP | POLLNVAL))) fail("poll-evdev");
        if (!(waiting.revents & POLLIN)) continue;
        struct input_event events[8];
        ssize_t bytes = read(fd, events, sizeof(events));
        if (bytes < 0 && (errno == EAGAIN || errno == EINTR)) continue;
        if (bytes <= 0 || (size_t)bytes % sizeof(events[0])) fail("partial-evdev-read");
        for (size_t i = 0; i < (size_t)bytes / sizeof(events[0]); ++i, ++seen) {
            const struct input_event *e = &events[i];
            if (seen >= total || e->type != expected[seen].type || e->code != expected[seen].code)
                fail("unexpected-evdev-type-or-order");
            if (e->type == EV_ABS && e->code == ABS_X && e->value == 8193) holdout = 1;
            else if (e->type != EV_SYN && e->value != expected[seen].value) fail("unexpected-evdev-value");
        }
    }
    if (seen != total) fail("did-not-observe-complete-touch-down-and-up");
    uint8_t keys[BIT_BYTES(KEY_MAX)] = {0};
    if (ioctl(fd, EVIOCGKEY(sizeof(keys)), keys) < 0 || has_bit(keys, BTN_TOUCH)) fail("unexpected-final-key-state");
    send_pio(0xe9, holdout ? "NATIVE_VIRTIO_TOUCH_HOLDOUT=1\n" : "NATIVE_VIRTIO_TOUCH=1\n");
    for (;;) pause();
}
