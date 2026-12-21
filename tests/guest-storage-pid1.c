/* Isolated Linux fixture. Only the dual mode can write to a dedicated scratch sector. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/fs.h>
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/io.h>
#include <sys/ioctl.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>

struct module_entry { const char *path; const char *parameters; };
#include "guest-storage-plan.h"

static void fail(const char *why)
{
    dprintf(STDERR_FILENO, "STORAGE_FIXTURE_FAIL=%s errno=%d\n", why, errno);
    _exit(25);
}

#ifdef STORAGE_REQUIRE_PCI
#define PCI_STOCK "/sys/bus/pci/devices/0000:00:03.0"
#define PCI_SCRATCH "/sys/bus/pci/devices/0000:00:06.0"

static void require_pci_id(const char *path, const char *expected)
{
    char value[32];
    int fd = open(path, O_RDONLY | O_CLOEXEC | O_NOFOLLOW);
    if (fd < 0)
        fail("pci-id-open");
    ssize_t size = read(fd, value, sizeof value);
    close(fd);
    size_t expected_size = strlen(expected);
    if (size < 0 || (size_t)size != expected_size || memcmp(value, expected, expected_size) != 0)
        fail("pci-id");
}

static int at_endpoint(const char *pci, const char *disk)
{
    char endpoint[PATH_MAX], ancestor[PATH_MAX], path[128];
    snprintf(path, sizeof path, "/sys/class/block/%s/device", disk);
    if (!realpath(pci, endpoint) || !realpath(path, ancestor))
        return 0;
    size_t endpoint_len = strlen(endpoint);
    return strncmp(ancestor, endpoint, endpoint_len) == 0 &&
           strncmp(ancestor + endpoint_len, "/virtio", 7) == 0;
}

static void require_pci_device(const char *pci)
{
    char path[128];
    snprintf(path, sizeof path, "%s/vendor", pci);
    require_pci_id(path, "0x1af4\n");
    snprintf(path, sizeof path, "%s/device", pci);
    require_pci_id(path, "0x1042\n");
}

#ifdef STORAGE_REQUIRE_DUAL
static int open_pci_disk(const char *pci, int flags)
{
    require_pci_device(pci);
    for (int retry = 0; retry < 120; ++retry) {
        for (char suffix = 'a'; suffix <= 'h'; ++suffix) {
            char disk[] = "vda", path[] = "/dev/vda";
            disk[2] = suffix;
            path[7] = suffix;
            if (at_endpoint(pci, disk)) {
                int fd = open(path, flags | O_CLOEXEC | O_NOFOLLOW);
                if (fd >= 0)
                    return fd;
            }
        }
        usleep(50000);
    }
    fail("dual-pci-disk-not-found");
    return -1;
}

static void write_scratch(void)
{
    int fd = open_pci_disk(PCI_SCRATCH, O_RDWR | O_DIRECT);
    struct stat st;
    int ro = 1;
    if (fstat(fd, &st) < 0 || !S_ISBLK(st.st_mode) || ioctl(fd, BLKROGET, &ro) < 0 || ro != 0)
        fail("scratch-device-not-writable");
    const off_t offset = 40 * 512; /* Free sector between GPT table and first partition. */
    _Alignas(4096) unsigned char payload[512], observed[512];
    if (pread(fd, observed, sizeof observed, offset) != sizeof observed)
        fail("scratch-before-pread");
    for (size_t i = 0; i < sizeof payload; ++i) {
        if (observed[i] != 0)
            fail("scratch-sector-not-empty");
        payload[i] = (i * 19 + 13) & 0xff;
    }
    if (pwrite(fd, payload, sizeof payload, offset) != sizeof payload || fsync(fd) != 0)
        fail("scratch-write-or-flush");
    if (pread(fd, observed, sizeof observed, offset) != sizeof observed ||
        memcmp(observed, payload, sizeof observed) != 0)
        fail("scratch-readback");
    close(fd);
}
#else
static void require_pci_disk(void)
{
    require_pci_device(PCI_SCRATCH);
    if (!at_endpoint(PCI_SCRATCH, "vda"))
        fail("pci-ancestry");
}
#endif
#endif

int main(void)
{
    if (getpid() != 1)
        return 25;

    for (const struct module_entry *m = module_plan; m->path; ++m) {
        int fd = open(m->path, O_RDONLY | O_CLOEXEC | O_NOFOLLOW);
        if (fd < 0)
            fail("module-open");
        /* Host decompressed the vendor .ko.xz files without replacing ELF bytes. */
        if (syscall(SYS_finit_module, fd, m->parameters, 0) < 0 && errno != EEXIST) {
            dprintf(STDERR_FILENO, "STORAGE_MODULE=%s\n", m->path);
            fail("module-load");
        }
        close(fd);
    }
    if (mount("devtmpfs", "/dev", "devtmpfs", MS_NOSUID | MS_NOEXEC, "mode=0755") < 0 && errno != EBUSY)
        fail("devtmpfs");
#ifdef STORAGE_REQUIRE_PCI
    if (mount("sysfs", "/sys", "sysfs", MS_RDONLY | MS_NOSUID | MS_NODEV | MS_NOEXEC, NULL) < 0 && errno != EBUSY)
        fail("sysfs");
#endif

#ifdef STORAGE_REQUIRE_DUAL
    int disk = open_pci_disk(PCI_STOCK, O_RDONLY);
#else
    int disk = -1;
    for (int i = 0; i < 120; ++i) {
        disk = open("/dev/vda", O_RDONLY | O_CLOEXEC | O_NOFOLLOW);
        if (disk >= 0)
            break;
        if (errno != ENOENT && errno != ENXIO)
            fail("disk-open");
        usleep(50000);
    }
    if (disk < 0)
        fail("disk-not-found");
#ifdef STORAGE_REQUIRE_PCI
    require_pci_disk();
#endif
#endif

    struct stat st;
    int ro = 0;
    if (fstat(disk, &st) < 0 || !S_ISBLK(st.st_mode))
        fail("not-a-block-device");
    if (ioctl(disk, BLKROGET, &ro) < 0 || ro != 1)
        fail("guest-device-not-read-only");

    unsigned char sector[512];
    ssize_t count = pread(disk, sector, sizeof sector, CHALLENGE_OFFSET);
    if (count != sizeof sector)
        fail("pread");
    close(disk);

    /* A test checksum only; the challenge bytes are never placed in initramfs. */
    uint64_t check = UINT64_C(14695981039346656037);
    for (size_t i = 0; i < sizeof sector; ++i)
        check = (check ^ sector[i]) * UINT64_C(1099511628211);
    if (ioperm(0xe9, 1, 1) != 0)
        fail("proof-port");
    /* Use the dedicated PIO port for both outcomes; tty stderr is not proof. */
#ifdef STORAGE_REQUIRE_DUAL
    static const char good[] = "NATIVE_VIRTIO_DUAL_READ_WRITE=1\n";
    if (check != EXPECTED_CHALLENGE_FNV64)
        fail("payload-checksum");
    write_scratch();
    const char *proof = good;
#else
    static const char good[] = "NATIVE_VIRTIO_BLOCK_READ=1\n";
    static const char wrong[] = "NATIVE_VIRTIO_WRONG_SECTOR=1\n";
    const char *proof = check == EXPECTED_CHALLENGE_FNV64 ? good : wrong;
#endif
    for (size_t i = 0; proof[i]; ++i)
        outb((unsigned char)proof[i], 0xe9);
    for (;;)
        pause();
}
