/* This isolated guest fixture reads only /dev/vda. No Android support is claimed. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/fs.h>
#include <stdint.h>
#include <stdio.h>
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
    static const char good[] = "NATIVE_VIRTIO_BLOCK_READ=1\n";
    static const char wrong[] = "NATIVE_VIRTIO_WRONG_SECTOR=1\n";
    const char *proof = check == EXPECTED_CHALLENGE_FNV64 ? good : wrong;
    for (size_t i = 0; proof[i]; ++i)
        outb((unsigned char)proof[i], 0xe9);
    for (;;)
        pause();
}
