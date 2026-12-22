/* Disposable x86-64 Linux PID 1 for the specific Keryx PCI device. Not a host tool,
 * physical-memory mapper, general-purpose device utility, or Android driver. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/io.h>
#include <sys/mman.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <unistd.h>
#define PCI "/sys/bus/pci/devices/0000:00:09.0"
enum { PAGE=4096, AREA=64*1024*1024, COMMAND=0, STATUS=4, SIZE=12, OFFSET=20, PHYS=44 };
static _Noreturn void fail(const char *why){
    dprintf(2,"ADDRESS_SPACE_FIXTURE_FAIL=%s\n",why);for(;;)pause();
}
static int eq(const char *path,const char *want){
    char line[56];int fd=open(path,O_RDONLY|O_CLOEXEC|O_NOFOLLOW);if(fd<0)return 0;
    ssize_t n=read(fd,line,sizeof(line));close(fd);return n==(ssize_t)strlen(want)&&!memcmp(line,want,(size_t)n);
}
static int bar(const char *path,off_t length){
    int fd=open(path,O_RDWR|O_CLOEXEC|O_NOFOLLOW);struct stat st;
    if(fd<0||fstat(fd,&st)||!S_ISREG(st.st_mode)||st.st_size!=length)fail("qualified-resource");
    return fd;
}
static void store(volatile uint32_t *r,int n,uint32_t v){r[n/4]=v;__sync_synchronize();}
static uint32_t load(volatile uint32_t *r,int n){__sync_synchronize();return r[n/4];}
static void set64(volatile uint32_t *r,int n,uint64_t v){store(r,n,(uint32_t)v);store(r,n+4,(uint32_t)(v>>32));}
static uint64_t get64(volatile uint32_t *r,int n){uint64_t lo=load(r,n),hi=load(r,n+4);return lo|(hi<<32);}
static void cmd(volatile uint32_t *r,uint32_t op){store(r,COMMAND,op);if(load(r,STATUS))fail("command-status");}
static uint64_t alloc(volatile uint32_t *r){
    set64(r,SIZE,PAGE);cmd(r,1);uint64_t n=get64(r,SIZE),off=get64(r,OFFSET);
    if(n!=PAGE||off>AREA-PAGE||off%PAGE)fail("allocation-bounds");
    return off;
}
static volatile uint8_t *map_page(int fd,uint64_t off){
    void*p=mmap(NULL,PAGE,PROT_READ|PROT_WRITE,MAP_SHARED,fd,(off_t)off);
    if(p==MAP_FAILED)fail("owned-page-mapping");
    return p;
}
static uint8_t pattern(unsigned i,unsigned salt){return (uint8_t)((i*67u+(i>>5)+salt)%251u+1u);}
static void verify(volatile uint8_t *p,unsigned salt){
    for(unsigned i=0;i<PAGE;i++)if(p[i]!=(salt?pattern(i,salt):0))fail("page-contents");
}
static void fill(volatile uint8_t *p,unsigned salt){for(unsigned i=0;i<PAGE;i++)p[i]=pattern(i,salt);__sync_synchronize();}
static void drop(volatile uint32_t *r,volatile uint8_t *p,uint64_t off){
    if(munmap((void*)p,PAGE))fail("unmap-page");
    set64(r,OFFSET,off);cmd(r,2);
}
int main(void){
    if(getpid()!=1)return 25; /* Must do nothing when built or invoked on the host. */
    if(mount("sysfs","/sys","sysfs",MS_NOSUID|MS_NODEV|MS_NOEXEC,NULL)&&errno!=EBUSY)fail("mount-sysfs");
    if(!eq(PCI "/vendor","0x607d\n")||!eq(PCI "/device","0xf153\n"))fail("pci-id");
    /* Never take control away from a bound kernel driver. Stock-driver proof is a different job. */
    struct stat st;if(lstat(PCI "/driver",&st)==0||errno!=ENOENT)fail("driver-owns-device");
    FILE *fp=fopen(PCI "/resource","re");unsigned long long lo[2],hi[2],flags[2];
    if(!fp)fail("no-resources");
    for(int i=0;i<2;i++)if(fscanf(fp,"%llx %llx %llx",&lo[i],&hi[i],&flags[i])!=3||!(flags[i]&0x200))fail("resource-kind");
    fclose(fp);
    if(lo[0]!=0xd8100000ULL||hi[0]-lo[0]!=PAGE-1||lo[1]!=0xe0000000ULL||hi[1]-lo[1]!=AREA-1)fail("resource-identity");
    if(eq(PCI "/enable","0\n")){
        int fd=open(PCI "/enable",O_WRONLY|O_CLOEXEC|O_NOFOLLOW);
        if(fd<0||write(fd,"1\n",2)!=2)fail("enable-resource");
        close(fd);
    }
    int mmio=bar(PCI "/resource0",PAGE),ap=bar(PCI "/resource1",AREA);
    volatile uint32_t *r=mmap(NULL,PAGE,PROT_READ|PROT_WRITE,MAP_SHARED,mmio,0);
    if((void*)r==MAP_FAILED)fail("bar0-map");
    store(r,8,PAGE);set64(r,PHYS,lo[1]);
    if(load(r,8)!=PAGE||get64(r,PHYS)!=lo[1])fail("configuration-echo");
    uint64_t a=alloc(r),b=alloc(r);if(a==b)fail("aliased-live-allocations");
    volatile uint8_t *pa=map_page(ap,a),*pb=map_page(ap,b);verify(pa,0);verify(pb,0);
    fill(pa,19);fill(pb,131);verify(pa,19);verify(pb,131);
    drop(r,pa,a);uint64_t c=alloc(r);
    /* First-fit reuse is a property of this implementation, not a universal ABI claim. */
    if(c!=a||c==b)fail("first-fit-reuse");
    volatile uint8_t *pc=map_page(ap,c);verify(pc,0);verify(pb,131);
    fill(pc,71);verify(pc,71);verify(pb,131);
    drop(r,pc,c);drop(r,pb,b);
    if(munmap((void*)r,PAGE)||close(mmio)||close(ap)||ioperm(0xe9,1,1))fail("release-or-receipt");
    const char *p="NATIVE_GOLDFISH_ADDRESS_SPACE=1\n";
    while(*p)outb((uint8_t)*p++,0xe9);
    for(;;)pause();
}
