//! Isolated fixture-only VirtIO 1.2 §5.8 single-touch endpoint, no host input.
//! Used only by a dedicated Linux proof command. One fixed gesture per reset,
//! with a separate fixed negative case. No physical devices or host input.
use std::{io,ops::Range,sync::atomic::{fence,Ordering}};

pub const PCI_DEVICE_ID:u16=0x1052;
pub const DEVICE_NAME:&str="Android Agent Verify Touch";
pub const BAR_BYTES:usize=4096;
pub const COMMON_LEN:u32=56;
pub const NOTIFY_BASE:usize=0x100;
pub const NOTIFY_MULTIPLIER:u32=4;
pub const NOTIFY_LEN:u32=8;
pub const ISR_BASE:usize=0x200;
pub const DEVICE_BASE:usize=0x300;
pub const DEVICE_LEN:u32=136;
pub const AXIS_MAX:u32=32767;
pub const X:u32=8192;
pub const Y:u32=16384;
pub const EVENT_COUNT:usize=6;
const VERSION_1:u64=1<<32;
const DRIVER_OK:u8=4;
const FEATURES_OK:u8=8;
const NEEDS_RESET:u8=64;
const FAILED:u8=128;
const MAX_QUEUE:usize=64;
const MAX_CHAIN:usize=64;
const EV_SYN:u16=0;
const EV_KEY:u16=1;
const EV_ABS:u16=3;
const BTN_TOUCH:u16=330;
const ABS_X:u16=0;
const ABS_Y:u16=1;
const SYN_REPORT:u16=0;
const EVENTS:[(u16,u16,u32);EVENT_COUNT]=[
    (EV_KEY,BTN_TOUCH,1),(EV_ABS,ABS_X,X),(EV_ABS,ABS_Y,Y),(EV_SYN,SYN_REPORT,0),
    (EV_KEY,BTN_TOUCH,0),(EV_SYN,SYN_REPORT,0),
];
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum FixtureGesture {
    #[default]
    Exact,
    WrongX,
}

const FRAMES:[std::ops::Range<usize>;2]=[0..4,4..6];

pub trait GuestMemory{
    fn size(&self)->usize;
    fn read(&self,addr:usize,out:&mut[u8])->io::Result<()>;
    fn write(&mut self,addr:usize,data:&[u8])->io::Result<()>;
}
fn bad(s:&'static str)->io::Error{io::Error::new(io::ErrorKind::InvalidData,s)}
fn read<const N:usize>(m:&impl GuestMemory,a:usize)->io::Result<[u8;N]>{
    let mut v=[0;N];m.read(a,&mut v)?;Ok(v)
}
fn region(m:&impl GuestMemory,a:u64,n:usize)->io::Result<Range<usize>>{
    let a=usize::try_from(a).map_err(|_|bad("touch DMA address overflow"))?;
    let end=a.checked_add(n).filter(|end|*end<=m.size()).ok_or_else(||bad("touch DMA outside registered RAM"))?;
    Ok(a..end)
}
fn overlaps(a:&Range<usize>,b:&Range<usize>)->bool{
    !a.is_empty()&&!b.is_empty()&&a.start<b.end&&b.start<a.end
}

#[derive(Clone,Copy,Default)]
struct Queue{ n:usize,ready:bool,desc:u64,avail:u64,used:u64,seen:u16,tail:u16 }
struct Rings{desc:Range<usize>,avail:Range<usize>,used:Range<usize>}
impl Rings{
    fn zones(&self)->[&Range<usize>;3]{[&self.desc,&self.avail,&self.used]}
    fn touches(&self,r:&Range<usize>)->bool{self.zones().iter().any(|zone|overlaps(zone,r))}
}
impl Queue{
    fn rings(self,m:&impl GuestMemory)->io::Result<Rings>{
        if !self.n.is_power_of_two()||self.n>MAX_QUEUE||self.desc%16!=0||self.avail%2!=0||self.used%4!=0{
            return Err(bad("invalid touch split queue size or alignment"));
        }
        let r=Rings{desc:region(m,self.desc,16*self.n)?,avail:region(m,self.avail,4+2*self.n)?,used:region(m,self.used,4+8*self.n)?};
        if overlaps(&r.desc,&r.avail)||overlaps(&r.desc,&r.used)||overlaps(&r.avail,&r.used){
            return Err(bad("touch split queue regions overlap"));
        }
        Ok(r)
    }
}

#[derive(Default)]
pub struct TouchInput{
    select:u8,subsel:u8, dev_features:u32,drv_features:u32,accepted:u64,
    status:u8,selected:usize, q:[Queue;2],irq:bool,armed:bool,delivered:usize,
    fixture:FixtureGesture,
}
impl TouchInput{
    pub fn asserted(&self)->bool{self.irq}
    pub fn delivered_events(&self)->usize{self.delivered}
    pub fn gesture_completed(&self)->bool{self.delivered==EVENT_COUNT}
    fn active(&self)->bool{self.status&DRIVER_OK!=0&&self.status&(NEEDS_RESET|FAILED)==0}

    /// The test harness calls only after a trusted guest marker confirms evdev
    /// is open, and only for this lab endpoint. No coordinates can be supplied.
    pub fn arm_fixture_gesture(&mut self,m:&mut impl GuestMemory,fixture:FixtureGesture)->io::Result<()>{
        if !self.active()||self.armed{return Err(bad("touch fixture needs a ready driver and a fresh arm"));}
        self.armed=true;
        self.fixture=fixture;
        self.notify(m,0)
    }

    pub fn access(&mut self,m:&mut impl GuestMemory,off:usize,write:bool,data:&mut[u8])->io::Result<()>{
        let end=off.checked_add(data.len()).filter(|n|*n<=BAR_BYTES).ok_or_else(||bad("touch MMIO outside BAR"))?;
        if !matches!(data.len(),1|2|4|8){return Err(bad("invalid touch MMIO width"));}
        if off<COMMON_LEN as usize{
            if end>COMMON_LEN as usize{return Err(bad("touch common MMIO crosses capability"));}
            return if write{self.common_write(m,off,data)}else{self.common_read(off,data)};
        }
        if (NOTIFY_BASE..NOTIFY_BASE+NOTIFY_LEN as usize).contains(&off){
            if !write{data.fill(0);return Ok(());}
            if data.len()!=2||(off-NOTIFY_BASE)%NOTIFY_MULTIPLIER as usize!=0{
                return Err(bad("invalid touch queue notification width or alignment"));
            }
            let i=(off-NOTIFY_BASE)/NOTIFY_MULTIPLIER as usize;
            if usize::from(u16::from_le_bytes(data.try_into().unwrap()))!=i{
                return Err(bad("touch notification queue mismatch"));
            }
            return self.notify(m,i);
        }
        if off==ISR_BASE&&!write&&data.len()==1 {
            data[0]=u8::from(self.irq);self.irq=false;return Ok(());
        }
        if (DEVICE_BASE..DEVICE_BASE+DEVICE_LEN as usize).contains(&off){
            let a=off-DEVICE_BASE;
            let b=end-DEVICE_BASE;
            if b>DEVICE_LEN as usize{return Err(bad("touch device MMIO crosses capability"));}
            if write {
                // Device configuration has exactly two driver-writable bytes.
                if b>2{return Err(bad("touch configuration is read-only outside select/subsel"));}
                for (i,&v) in (a..b).zip(data.iter()){if i==0{self.select=v}else{self.subsel=v}}
            } else {data.copy_from_slice(&self.config()[a..b]);}
            return Ok(());
        }
        if !write {data.fill(0);}
        Ok(())
    }

    fn config(&self)->[u8;DEVICE_LEN as usize] {
        let mut c=[0;DEVICE_LEN as usize];
        c[0]=self.select;c[1]=self.subsel;
        let n=match(self.select,self.subsel){
            (1,0)=>{let name=DEVICE_NAME.as_bytes();c[8..8+name.len()].copy_from_slice(name);name.len()}
            (2,0)=>{let serial=b"native-touch-fixture";c[8..8+serial.len()].copy_from_slice(serial);serial.len()}
            (3,0)=>{
                for (i,v) in [6u16,0x1af4,PCI_DEVICE_ID,1].into_iter().enumerate(){
                    c[8+i*2..10+i*2].copy_from_slice(&v.to_le_bytes());
                }
                8
            }
            (0x10,0)=>{c[8]=1<<1;1} // INPUT_PROP_DIRECT; no routing to physical pointers.
            (0x11,0)=>{c[8]=1;1} // EV_SYN/SYN_REPORT
            (0x11,1)=>{
                let key=BTN_TOUCH as usize;
                c[8+key/8]=1<<(key%8);1+key/8
            }
            (0x11,3)=>{c[8]=3;1} // EV_ABS/ABS_X, ABS_Y only.
            (0x12,0|1)=>{c[12..16].copy_from_slice(&AXIS_MAX.to_le_bytes());20}
            _=>0,
        };
        c[2]=n as u8;
        c
    }

    fn common_read(&self,off:usize,b:&mut[u8])->io::Result<()>{
        let q=self.q.get(self.selected).copied().unwrap_or_default();
        let (value,n)=match off{
            0=>(self.dev_features as u64,4),
            4=>(u64::from(self.dev_features==1),4),
            8=>(self.drv_features as u64,4),
            12=>(if self.drv_features<2{(self.accepted>>(self.drv_features*32))&0xffff_ffff}else{0},4),
            16|26=>(0xffff,2),
            18=>(2,2),
            20=>(self.status as u64,1),
            21=>(0,1), // no asynchronous device-config changes
            22=>(self.selected as u64,2),
            24=>(if self.selected>=2{0}else if q.n==0{MAX_QUEUE as u64}else{q.n as u64},2),
            28=>(u64::from(q.ready),2),
            30=>(if self.selected<2{self.selected as u64}else{0},2),
            32|40|48=>(match off{32=>q.desc,40=>q.avail,_=>q.used},if b.len()==8{8}else{4}),
            36|44|52=>(match off{36=>q.desc,44=>q.avail,_=>q.used}>>32,4),
            _=>return Err(bad("unknown touch common register")),
        };
        if b.len()!=n{return Err(bad("invalid touch common register read width"));}
        b.copy_from_slice(&value.to_le_bytes()[..n]);
        Ok(())
    }

    fn common_write(&mut self,m:&impl GuestMemory,off:usize,b:&[u8])->io::Result<()>{
        let n=match off{
            0|4|8|12|36|44|52=>4,16|18|22|24|26|28|30=>2,20|21=>1,
            32|40|48=>if b.len()==8{8}else{4},
            _=>return Err(bad("unknown touch common register")),
        };
        if b.len()!=n{return Err(bad("invalid touch common register write width"));}
        let mut raw=[0;8];raw[..n].copy_from_slice(b);
        let v=u64::from_le_bytes(raw);
        match off{
            0=>self.dev_features=v as u32,
            8=>self.drv_features=v as u32,
            12 if self.drv_features<2&&self.status&FEATURES_OK==0=>{
                let shift=self.drv_features*32;
                self.accepted=(self.accepted&!(0xffff_ffffu64<<shift))|(v<<shift);
            }
            20=>{
                if v==0{*self=Self::default();return Ok(());}
                let mut want=(v as u8&0x8f)|(self.status&NEEDS_RESET);
                if want&FEATURES_OK!=0&&(self.accepted!=VERSION_1||want&3!=3){want&=!FEATURES_OK;}
                if want&DRIVER_OK!=0&&(want&FEATURES_OK==0||self.q.iter().any(|q|!q.ready)){want&=!DRIVER_OK;}
                self.status=want;
            }
            22=>self.selected=v as usize,
            28 if self.selected<2&&v==1&&!self.q[self.selected].ready=>{
                let i=self.selected;
                let valid=self.q[i].rings(m).and_then(|r|{
                    if self.q[1-i].ready&&self.q[1-i].rings(m)?.zones().iter().any(|z|r.touches(z)){
                        return Err(bad("touch event and status rings overlap"));
                    }
                    Ok(())
                });
                if valid.is_err(){self.status|=NEEDS_RESET}else{self.q[i].ready=true;}
            }
            24|32|36|40|44|48|52 if self.selected<2=>{
                let q=&mut self.q[self.selected];
                if q.ready{return Ok(());}
                if off==24{q.n=v as usize;return Ok(());}
                let at=match off{32|36=>&mut q.desc,40|44=>&mut q.avail,_=>&mut q.used};
                *at=if n==8{v}else if off%8==0{(*at&(u64::MAX<<32))|v}else{(*at&0xffff_ffff)|(v<<32)};
            }
            _=>{}
        }
        Ok(())
    }

    fn notify(&mut self,m:&mut impl GuestMemory,i:usize)->io::Result<()>{
        if !self.active(){return Ok(());}
        let result=if i==0{self.deliver(m)}else{self.drain_status(m)};
        if result.is_err(){self.status|=NEEDS_RESET;}
        result
    }
    fn pending(m:&impl GuestMemory,q:Queue,r:&Rings)->io::Result<usize>{
        let next=u16::from_le_bytes(read(m,r.avail.start+2)?);
        let n=next.wrapping_sub(q.seen) as usize;
        if n>q.n{return Err(bad("touch available index exceeds queue size"));}
        fence(Ordering::Acquire);
        Ok(n)
    }

    fn gather(&self,m:&impl GuestMemory,i:usize,r:&Rings,index:u16)->io::Result<(u16,Vec<Range<usize>>)>{
        let q=self.q[i];
        let other=self.q[1-i].rings(m)?;
        let head=u16::from_le_bytes(read(m,r.avail.start+4+2*(usize::from(index)&(q.n-1)))?);
        let mut at=usize::from(head);
        let mut seen=[false;MAX_QUEUE];
        let mut buffers=Vec::new();
        let mut total=0usize;
        loop{
            if at>=q.n||seen[at]{return Err(bad("touch cyclic or invalid descriptor"));}
            seen[at]=true;
            let d=read::<16>(m,r.desc.start+16*at)?;
            let a=u64::from_le_bytes(d[..8].try_into().unwrap());
            let len=u32::from_le_bytes(d[8..12].try_into().unwrap()) as usize;
            let flags=u16::from_le_bytes(d[12..14].try_into().unwrap());
            if len==0||flags&!3!=0||(flags&2!=0)!=(i==0){
                return Err(bad("touch descriptor direction, size or flags invalid"));
            }
            total=total.checked_add(len).filter(|n|*n<=MAX_CHAIN).ok_or_else(||bad("touch transfer exceeds descriptor budget"))?;
            let candidate=region(m,a,len)?;
            if r.touches(&candidate)||other.touches(&candidate)||buffers.iter().any(|b|overlaps(b,&candidate)){
                return Err(bad("touch buffer aliases a ring or other buffer"));
            }
            buffers.push(candidate);
            if flags&1==0{
                if total<8{return Err(bad("touch buffer shorter than one virtio_input_event"));}
                return Ok((head,buffers));
            }
            at=usize::from(u16::from_le_bytes(d[14..].try_into().unwrap()));
        }
    }

    fn publish(&mut self,m:&mut impl GuestMemory,i:usize,r:&Rings,heads:&[u16],len:u32)->io::Result<()>{
        let q=&mut self.q[i];
        for (j,&head) in heads.iter().enumerate() {
            let slot=usize::from(q.tail.wrapping_add(j as u16))&(q.n-1);
            let entry=r.used.start+4+8*slot;
            m.write(entry,&u32::from(head).to_le_bytes())?;
            m.write(entry+4,&len.to_le_bytes())?;
        }
        let count=heads.len() as u16;
        fence(Ordering::Release);
        m.write(r.used.start+2,&q.tail.wrapping_add(count).to_le_bytes())?;
        q.seen=q.seen.wrapping_add(count);
        q.tail=q.tail.wrapping_add(count);
        fence(Ordering::SeqCst);
        if u16::from_le_bytes(read(m,r.avail.start)?)&1==0{self.irq=true;}
        Ok(())
    }

    fn deliver(&mut self,m:&mut impl GuestMemory)->io::Result<()>{
        if !self.armed||self.gesture_completed(){return Ok(());}
        let r=self.q[0].rings(m)?;
        for frame in FRAMES{
            if frame.start<self.delivered {continue;}
            let count=frame.len();
            let q=self.q[0];
            if Self::pending(m,q,&r)?<count{return Ok(());} // retain entire sample, not partial axes
            let mut entries:Vec<(u16,Vec<Range<usize>>)>=Vec::new();
            for i in 0..count{
                let (head,buffers)=self.gather(m,0,&r,q.seen.wrapping_add(i as u16))?;
                if entries.iter().any(|(h,older)|*h==head||
                    older.iter().any(|a|buffers.iter().any(|b|overlaps(a,b))))
                {return Err(bad("duplicate or overlapping touch sample buffers"));}
                entries.push((head,buffers));
            }
            for (i,(&(kind,code,value),(_,buffers))) in EVENTS[frame.clone()].iter().zip(&entries).enumerate(){
                let value=if frame.start+i==1 && self.fixture==FixtureGesture::WrongX {value+1} else {value};
                let mut data=[0u8;8];
                data[..2].copy_from_slice(&kind.to_le_bytes());
                data[2..4].copy_from_slice(&code.to_le_bytes());
                data[4..].copy_from_slice(&value.to_le_bytes());
                let mut done=0;
                for b in buffers{
                    let n=(data.len()-done).min(b.len());
                    m.write(b.start,&data[done..done+n])?;
                    done+=n;
                    if done==data.len(){break;}
                }
            }
            let heads:Vec<_>=entries.iter().map(|(h,_)|*h).collect();
            self.publish(m,0,&r,&heads,8)?;
            self.delivered=frame.end;
        }
        Ok(())
    }

    fn drain_status(&mut self,m:&mut impl GuestMemory)->io::Result<()>{
        let r=self.q[1].rings(m)?;
        let count=Self::pending(m,self.q[1],&r)?;
        for _ in 0..count{
            let (head,_)=self.gather(m,1,&r,self.q[1].seen)?;
            // No supported host feedback devices. Consume a bounded status
            // descriptor, write no bytes and do not perform any host action.
            self.publish(m,1,&r,&[head],0)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Ram(Vec<u8>);
    impl GuestMemory for Ram {
        fn size(&self)->usize{self.0.len()}
        fn read(&self,addr:usize,out:&mut[u8])->io::Result<()>{
            let e=addr.checked_add(out.len()).ok_or_else(||bad("overflow"))?;
            out.copy_from_slice(self.0.get(addr..e).ok_or_else(||bad("read outside RAM"))?);Ok(())
        }
        fn write(&mut self,addr:usize,data:&[u8])->io::Result<()>{
            let e=addr.checked_add(data.len()).ok_or_else(||bad("overflow"))?;
            self.0.get_mut(addr..e).ok_or_else(||bad("write outside RAM"))?.copy_from_slice(data);Ok(())
        }
    }
    fn io(d:&mut TouchInput,m:&mut Ram,reg:usize,b:&[u8]){d.access(m,reg,true,&mut b.to_vec()).unwrap();}
    fn get<const N:usize>(d:&mut TouchInput,m:&mut Ram,reg:usize)->[u8;N]{
        let mut result=[0;N];d.access(m,reg,false,&mut result).unwrap();result
    }
    fn loc(i:usize)->(usize,usize,usize){let d=0x1000+i*0x2000;(d,d+0x800,d+0xa00)}
    fn ready()->(TouchInput,Ram){
        let mut d=TouchInput::default();
        let mut m=Ram(vec![0;0x10000]);
        io(&mut d,&mut m,20,&[3]);
        io(&mut d,&mut m,8,&1u32.to_le_bytes());
        io(&mut d,&mut m,12,&1u32.to_le_bytes());
        io(&mut d,&mut m,20,&[11]);
        for i in 0..2 {
            let (q,a,u)=loc(i);
            io(&mut d,&mut m,22,&(i as u16).to_le_bytes());
            io(&mut d,&mut m,24,&8u16.to_le_bytes());
            io(&mut d,&mut m,32,&(q as u64).to_le_bytes());
            io(&mut d,&mut m,40,&(a as u64).to_le_bytes());
            io(&mut d,&mut m,48,&(u as u64).to_le_bytes());
            io(&mut d,&mut m,28,&1u16.to_le_bytes());
        }
        io(&mut d,&mut m,20,&[15]);
        (d,m)
    }
    fn post(m:&mut Ram,q:usize,slot:u16,address:usize,len:u32,flags:u16,next:u16){
        let (d,a,_)=loc(q);
        let at=d+usize::from(slot)*16;
        m.write(at,&(address as u64).to_le_bytes()).unwrap();
        m.write(at+8,&len.to_le_bytes()).unwrap();
        m.write(at+12,&flags.to_le_bytes()).unwrap();
        m.write(at+14,&next.to_le_bytes()).unwrap();
        m.write(a+4+usize::from(slot)*2,&slot.to_le_bytes()).unwrap();
        m.write(a+2,&(slot+1).to_le_bytes()).unwrap();
    }
    fn event(d:&mut TouchInput,m:&mut Ram,i:usize)->io::Result<()>{
        d.access(m,NOTIFY_BASE+i*4,true,&mut(i as u16).to_le_bytes())
    }
    fn used(m:&Ram,q:usize)->u16{u16::from_le_bytes(read(m,loc(q).2+2).unwrap())}
    fn select(d:&mut TouchInput,m:&mut Ram,s:u8,sub:u8)->u8{
        io(d,m,DEVICE_BASE,&[s,sub]);get::<1>(d,m,DEVICE_BASE+2)[0]
    }

    #[test]
    fn select_subsel_reports_only_the_fixed_touch_identity_and_absolute_axes(){
        let (mut d,mut m)=ready();
        assert_eq!(get::<2>(&mut d,&mut m,18),[2,0]);
        assert_eq!(select(&mut d,&mut m,1,0) as usize,DEVICE_NAME.len());
        for (i,c) in DEVICE_NAME.bytes().enumerate(){assert_eq!(get::<1>(&mut d,&mut m,DEVICE_BASE+8+i),[c]);}
        assert_eq!(select(&mut d,&mut m,3,0),8);
        assert_eq!(get::<8>(&mut d,&mut m,DEVICE_BASE+8),[6,0,0xf4,0x1a,0x52,0x10,1,0]);
        assert_eq!(select(&mut d,&mut m,0x10,0),1);
        assert_eq!(get::<1>(&mut d,&mut m,DEVICE_BASE+8),[2]);
        assert_eq!(select(&mut d,&mut m,0x11,0),1);
        assert_eq!(get::<1>(&mut d,&mut m,DEVICE_BASE+8),[1]);
        assert_eq!(select(&mut d,&mut m,0x11,1),42);
        assert_eq!(get::<1>(&mut d,&mut m,DEVICE_BASE+8+41),[4]);
        assert_eq!(select(&mut d,&mut m,0x11,3),1);
        assert_eq!(get::<1>(&mut d,&mut m,DEVICE_BASE+8),[3]);
        for axis in [0,1] {
            assert_eq!(select(&mut d,&mut m,0x12,axis),20);
            assert_eq!(u32::from_le_bytes(get(&mut d,&mut m,DEVICE_BASE+8)),0);
            assert_eq!(u32::from_le_bytes(get(&mut d,&mut m,DEVICE_BASE+12)),AXIS_MAX);
            assert_eq!(get::<8>(&mut d,&mut m,DEVICE_BASE+16),[0;8]);
        }
        assert_eq!(select(&mut d,&mut m,0x11,0x11),0); // no LEDs
        assert_eq!(select(&mut d,&mut m,0x12,0x2f),0); // no multitouch slots
        assert_eq!(select(&mut d,&mut m,1,1),0);
        assert!(d.access(&mut m,DEVICE_BASE+2,true,&mut [0xff]).is_err());
    }

    #[test]
    fn no_events_before_arm_and_whole_syn_frames_wait_for_buffers(){
        let (mut d,mut m)=ready();
        for n in 0..3 {post(&mut m,0,n,0x5000+16*usize::from(n),8,2,0);}
        event(&mut d,&mut m,0).unwrap();
        assert_eq!(used(&m,0),0);
        d.arm_fixture_gesture(&mut m,FixtureGesture::Exact).unwrap();
        assert_eq!(used(&m,0),0,"three buffers must not publish an incomplete four-event down frame");
        assert!(!d.asserted());
        post(&mut m,0,3,0x5030,8,2,0);
        event(&mut d,&mut m,0).unwrap();
        assert_eq!(used(&m,0),4);
        assert_eq!(d.delivered_events(),4);
        assert!(!d.gesture_completed());
        assert!(d.asserted());
        assert_eq!(get::<1>(&mut d,&mut m,ISR_BASE),[1]);
        assert!(!d.asserted());
        post(&mut m,0,4,0x5040,8,2,0);
        event(&mut d,&mut m,0).unwrap();
        assert_eq!(used(&m,0),4,"release needs BTN_TOUCH plus SYN");
        post(&mut m,0,5,0x5050,8,2,0);
        event(&mut d,&mut m,0).unwrap();
        assert_eq!(used(&m,0),6);
        assert!(d.gesture_completed());
        let expected=[(1u16,330u16,1u32),(3,0,8192),(3,1,16384),(0,0,0),(1,330,0),(0,0,0)];
        for (i,(kind,code,val)) in expected.into_iter().enumerate(){
            let out=0x5000+i*16;
            assert_eq!(u16::from_le_bytes(read(&m,out).unwrap()),kind);
            assert_eq!(u16::from_le_bytes(read(&m,out+2).unwrap()),code);
            assert_eq!(u32::from_le_bytes(read(&m,out+4).unwrap()),val);
            assert_eq!(u32::from_le_bytes(read(&m,loc(0).2+8+8*i).unwrap()),8);
        }
        assert!(d.arm_fixture_gesture(&mut m,FixtureGesture::Exact).is_err());
        post(&mut m,0,6,0x5060,8,2,0);
        event(&mut d,&mut m,0).unwrap();
        assert_eq!(used(&m,0),6);
    }

    #[test]
    fn holdout_changes_only_one_wire_coordinate_and_still_publishes_all_events(){
        fn contents(fixture:FixtureGesture)->Vec<u8>{
            let (mut d,mut m)=ready();
            for n in 0..6 {post(&mut m,0,n,0x5000+8*usize::from(n),8,2,0);}
            d.arm_fixture_gesture(&mut m,fixture).unwrap();
            assert_eq!(used(&m,0),6);
            assert_eq!(d.delivered_events(),6);
            assert!(d.asserted());
            m.0[0x5000..0x5030].to_vec()
        }
        let reference=contents(FixtureGesture::Exact);
        let holdout=contents(FixtureGesture::WrongX);
        let mut expected=reference;
        expected[12..16].copy_from_slice(&(X+1).to_le_bytes());
        assert_eq!(holdout,expected);
    }

    #[test]
    fn queue_validation_rejects_whole_bad_frame_before_any_guest_write(){
        let (mut d,mut m)=ready();
        for n in 0..3{post(&mut m,0,n,0x5000+16*usize::from(n),8,2,0);}
        post(&mut m,0,3,loc(1).2,8,2,0);
        assert!(d.arm_fixture_gesture(&mut m,FixtureGesture::Exact).is_err());
        assert_eq!(used(&m,0),0);
        assert_eq!(d.delivered_events(),0);
        assert_eq!(read::<8>(&m,0x5000).unwrap(),[0;8]);
        assert_ne!(get::<1>(&mut d,&mut m,20)[0]&NEEDS_RESET,0);
        assert!(!d.asserted());
        let (mut d,mut m)=ready();
        for n in 0..4{post(&mut m,0,n,0x5000,8,2,0);} // distinct heads overlapping the same payload
        assert!(d.arm_fixture_gesture(&mut m,FixtureGesture::Exact).is_err());
        assert_eq!(used(&m,0),0);
    }

    #[test]
    fn status_feedback_has_zero_response_bytes_and_no_injection(){
        let (mut d,mut m)=ready();
        m.write(0x5100,b"noaction").unwrap();
        post(&mut m,1,0,0x5100,8,0,0);
        event(&mut d,&mut m,1).unwrap();
        assert_eq!(used(&m,1),1);
        assert_eq!(u32::from_le_bytes(read(&m,loc(1).2+8).unwrap()),0);
        assert_eq!(read::<8>(&m,0x5100).unwrap(),*b"noaction");
        assert_eq!(d.delivered_events(),0);
        io(&mut d,&mut m,20,&[0]);
        assert!(!d.asserted());
        assert_eq!(d.delivered_events(),0);
        assert!(d.arm_fixture_gesture(&mut m,FixtureGesture::Exact).is_err());
    }
}
