#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <sys/io.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>

#define PCI_SYSFS "/sys/bus/pci/devices/0000:00:07.0"

static void short_wait(void) {
    struct timespec delay = { .tv_nsec = 20 * 1000 * 1000 };
    (void)nanosleep(&delay, NULL);
}

static int sysfs_value(const char *path, const char *expected) {
    char data[64] = {0};
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    ssize_t n = read(fd, data, sizeof(data) - 1);
    close(fd);
    return n > 0 && !strcmp(data, expected);
}

static int bound_driver(const char *path, const char *driver) {
    char link[256];
    ssize_t length = readlink(path, link, sizeof(link) - 1);
    if (length < 1 || (size_t)length >= sizeof(link) - 1) return 0;
    link[length] = '\0';
    const char *slash = strrchr(link, '/');
    return !strcmp(slash ? slash + 1 : link, driver);
}

static int has_console_transport(void) {
    if (!sysfs_value(PCI_SYSFS "/vendor", "0x1af4\n") ||
        !sysfs_value(PCI_SYSFS "/device", "0x1043\n") ||
        !bound_driver(PCI_SYSFS "/driver", "virtio-pci")) return 0;
    DIR *directory = opendir(PCI_SYSFS);
    if (!directory) return 0;
    struct dirent *item;
    int found = 0;
    while ((item = readdir(directory)) != NULL) {
        const char *name = item->d_name;
        if (strncmp(name, "virtio", 6) || !name[6] ||
            strspn(name + 6, "0123456789") != strlen(name + 6)) continue;
        char path[512];
        int len = snprintf(path, sizeof(path), PCI_SYSFS "/%s/driver", name);
        if (len > 0 && (size_t)len < sizeof(path) && bound_driver(path, "virtio_console")) {
            found = 1;
            break;
        }
    }
    closedir(directory);
    return found;
}

static int open_port(const char *path, dev_t *identity) {
    int fd = open(path, O_RDWR | O_NOCTTY | O_NONBLOCK | O_CLOEXEC | O_NOFOLLOW);
    if (fd < 0) return -1;
    struct stat info;
    struct termios tty;
    if (fstat(fd, &info) || !S_ISCHR(info.st_mode) || tcgetattr(fd, &tty)) goto failed;
    cfmakeraw(&tty);  /* Keep the exact newline in the tested receipt. */
    if (tcsetattr(fd, TCSANOW, &tty)) goto failed;
    *identity = info.st_rdev;
    return fd;
failed:
    close(fd);
    return -1;
}

static int write_receipt(int fd, const char *bytes) {
    size_t left = strlen(bytes);
    for (unsigned retry = 0; left && retry < 250; ++retry) {
        ssize_t n = write(fd, bytes, left);
        if (n > 0) {
            bytes += n;
            left -= (size_t)n;
        } else if (n == 0 || errno == EAGAIN || errno == EINTR) {
            short_wait();
        } else {
            return -1;
        }
    }
    return left ? -1 : tcdrain(fd);
}

static void fail(const char *reason) {
    dprintf(STDERR_FILENO, "CONSOLE_FIXTURE_FAIL=%s\n", reason);
    for (;;) pause();
}

int main(void) {
    if (getpid() != 1) return 25;
    if (mount("devtmpfs", "/dev", "devtmpfs", MS_NOSUID, "mode=0755") && errno != EBUSY)
        fail("devtmpfs");
    if (mount("sysfs", "/sys", "sysfs", MS_NOSUID | MS_NODEV | MS_NOEXEC, NULL) && errno != EBUSY)
        fail("sysfs");

    dev_t first = 0, second = 0;
    int hvc0 = -1, hvc1 = -1;
    for (unsigned retry = 0; retry < 400; ++retry) {
        if (has_console_transport()) {
            if (hvc0 < 0) hvc0 = open_port("/dev/hvc0", &first);
            if (hvc1 < 0) hvc1 = open_port("/dev/hvc1", &second);
            if (hvc0 >= 0 && hvc1 >= 0) break;
        }
        short_wait();
    }
    if (!has_console_transport()) fail("pci-or-driver");
    if (hvc0 < 0 || hvc1 < 0 || first == second) fail("hvc-nodes");

#ifdef CONSOLE_WRONG_PORT
    if (write_receipt(hvc0, "NATIVE_VIRTIO_CONSOLE_HVC1=1\n") ||
        write_receipt(hvc1, "NATIVE_VIRTIO_CONSOLE_HVC1=HOLDOUT\n")) fail("holdout-write");
#else
    if (write_receipt(hvc0, "NATIVE_VIRTIO_CONSOLE_HVC0=1\n") ||
        write_receipt(hvc1, "NATIVE_VIRTIO_CONSOLE_HVC1=1\n")) fail("console-write");
#endif
    if (ioperm(0xe9, 1, 1)) fail("pio-marker");
    const char completion[] = "NATIVE_VIRTIO_CONSOLE_IO=1\n";
    for (size_t i = 0; i != sizeof(completion) - 1; ++i) outb(completion[i], 0xe9);
    for (;;) pause();
}
