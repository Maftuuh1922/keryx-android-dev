// Included only in aosp_goldfish's tests. The returned bytes must actually
// cross guest DMA; merely producing an answer in the renderer is insufficient.
#[test]
#[ignore = "requires the real system EGL/GLES runtime"]
fn stock_display_param_requires_complete_dma_on_live_lease() {
    use keryx_render_rust::bootstrap::DisplayProfile;
    fn command_on(d: &mut Device, r: &mut Ram, id: u32, cmd: u32) -> i32 {
        let at=0x2000+id as usize*0x1000;
        for (off,v) in [(0,cmd),(4,id),(8,u32::MAX)] {
            r.0[at+off..at+off+4].copy_from_slice(&v.to_le_bytes());
        }
        d.access(r,0,true,&mut id.to_le_bytes()).unwrap();
        i32::from_le_bytes(r.0[at+8..at+12].try_into().unwrap())
    }
    fn xfer(d: &mut Device,r: &mut Ram,s: &mut StockRequests,id: u32,cmd: u32,data: &[u8],n: usize) -> Vec<u8> {
        let at=0x2000+id as usize*0x1000;
        r.0[0x5000..0x5000+n].fill(0xac);
        if cmd==4 { r.0[0x5000..0x5000+n].copy_from_slice(data); }
        r.0[at+16..at+20].copy_from_slice(&1u32.to_le_bytes());
        r.0[at+24..at+32].copy_from_slice(&0x5000u64.to_le_bytes());
        r.0[at+2712..at+2716].copy_from_slice(&(n as u32).to_le_bytes());
        assert_eq!(command_on(d,r,id,cmd),n as i32);
        s.receive(d,true).unwrap();
        r.0[0x5000..0x5000+n].to_vec()
    }
    fn put(d:&mut Device,r:&mut Ram,s:&mut StockRequests,id:u32,input:&[u8]){
        xfer(d,r,s,id,4,input,input.len());
    }
    fn wire(ws:&[u32])->Vec<u8>{ws.iter().flat_map(|x|x.to_le_bytes()).collect()}
    let mut d=Device::default();
    let mut r=Ram(vec![0;0x9000]);
    // Deliberately unlike the CI display; hardcoding stock dimensions cannot pass.
    let mut s=StockRequests::host_colors_for_display(DisplayProfile::new(854,512,192,216).unwrap()).unwrap();
    let proof=|s:&StockRequests|{let b=s.bootstrap.as_ref().unwrap(); (b.fb_param_reads,b.fb_param_mask)};
    for (o,v) in [(0x24,4u32),(8,0x1010),(12,64),(24,0x1000)] {
        d.access(&mut r,o,true,&mut v.to_le_bytes()).unwrap();
    }
    for id in [0,1]{
        r.0[0x1000..0x1008].copy_from_slice(&(0x2000+id as u64*0x1000).to_le_bytes());
        r.0[0x1008..0x100c].copy_from_slice(&336u32.to_le_bytes());
        assert_eq!(command_on(&mut d,&mut r,id,1),0);
    }
    put(&mut d,&mut r,&mut s,0,&[GL_PROCESS,&100u32.to_le_bytes()].concat());
    let puid=xfer(&mut d,&mut r,&mut s,0,6,&[],8);
    put(&mut d,&mut r,&mut s,1,&[OPENGLES,&[0;4]].concat());
    put(&mut d,&mut r,&mut s,1,&wire(&[10069,16,1024,1024]));
    xfer(&mut d,&mut r,&mut s,1,6,&[],1028);
    put(&mut d,&mut r,&mut s,1,&wire(&[10000,8]));
    assert_eq!(xfer(&mut d,&mut r,&mut s,1,6,&[],4),1u32.to_le_bytes());
    put(&mut d,&mut r,&mut s,1,&[wire(&[10033,16]),puid].concat());
    // No eglMakeCurrent: display description belongs to the VM, not a GL context.
    for (k,(selector,value)) in [(1u32,854u32),(2,512),(3,192),(4,216),(1,854)].into_iter().enumerate() {
        let before=proof(&s);
        let packet=wire(&[10007,12,selector]);
        put(&mut d,&mut r,&mut s,1,&packet[..7]);
        put(&mut d,&mut r,&mut s,1,&packet[7..]);
        assert_eq!(proof(&s),before);
        let expected=value.to_le_bytes();
        assert_eq!(xfer(&mut d,&mut r,&mut s,1,6,&[],3),expected[..3]);
        assert_eq!(proof(&s),before);
        assert_eq!(xfer(&mut d,&mut r,&mut s,1,6,&[],1),expected[3..]);
        assert_eq!(proof(&s).0 as usize,k+1);
        assert_eq!(proof(&s).1,before.1|(1<<(selector-1)));
    }
    // An unsupported timing parameter has a real signed error reply but must
    // not be reported as an actual configured display capability.
    let before=proof(&s);
    put(&mut d,&mut r,&mut s,1,&wire(&[10007,12,5]));
    assert_eq!(xfer(&mut d,&mut r,&mut s,1,6,&[],4),(-1i32).to_le_bytes());
    assert_eq!(proof(&s),before);
    let display_proof=|s:&StockRequests|{let b=s.bootstrap.as_ref().unwrap(); (b.display_create_reads,b.display_pose_reads)};
    let profile_pose=[10063,32,0,u32::MAX,u32::MAX,854,512,192];
    put(&mut d,&mut r,&mut s,1,&wire(&[10062,12,0]));
    assert_eq!(display_proof(&s),(0,0));
    assert_eq!(xfer(&mut d,&mut r,&mut s,1,6,&[],3),[0;3]);assert_eq!(display_proof(&s),(0,0));
    assert_eq!(xfer(&mut d,&mut r,&mut s,1,6,&[],1),[0]);assert_eq!(display_proof(&s),(1,0));
    let mut wrong=profile_pose;wrong[5]=640;
    put(&mut d,&mut r,&mut s,1,&wire(&wrong));
    assert_eq!(xfer(&mut d,&mut r,&mut s,1,6,&[],4),(-1i32).to_le_bytes());
    assert_eq!(display_proof(&s),(1,0));
    put(&mut d,&mut r,&mut s,1,&wire(&profile_pose));
    assert_eq!(xfer(&mut d,&mut r,&mut s,1,6,&[],3),[0;3]);assert_eq!(display_proof(&s),(1,0));
    assert_eq!(xfer(&mut d,&mut r,&mut s,1,6,&[],1),[0]);assert_eq!(display_proof(&s),(1,1));
    // A reply queued on a lease that closes before its final byte must not count.
    put(&mut d,&mut r,&mut s,1,&wire(&[10007,12,2]));
    xfer(&mut d,&mut r,&mut s,1,6,&[],3);
    let before=proof(&s);
    assert_eq!(command_on(&mut d,&mut r,0,2),0);
    s.receive(&mut d,true).unwrap();
    assert!(!s.bootstrap.as_ref().unwrap().channels.contains_key(&1));
    assert_eq!(proof(&s),before);
}
