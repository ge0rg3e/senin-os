// Xvfb hosts either the X11 desktop with Openbox or the nested Wayland preview.
import {spawn, execFileSync} from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import {dirname} from 'node:path';
import assert from 'node:assert/strict';
import {pathToFileURL} from 'node:url';
import {setTimeout as wait} from 'node:timers/promises';
import {devTools} from './brave_cdp.mjs';

const root = process.env.XDG_RUNTIME_DIR;
if (!root?.startsWith('/tmp/senin-x11-video-') || !process.env.XAUTHORITY?.includes('xvfb-run'))
  throw Error('Run bash tests/x11_video.sh VIDEO');
const protocol = process.argv[3];
const wayland = protocol === 'wayland';
const out = process.env.RESULTS || 'target/'+protocol+'-video/'+Date.now();
console.log('Results',out);
fs.mkdirSync(dirname(out), {recursive:true});
fs.mkdirSync(out);
const log = fs.openSync(out+'/session.log','w');
const children = [];
function launch(file, args, stdio=['ignore',log,log], env=process.env) {
  const child = spawn(file,args,{stdio,env});
  children.push(child);
  return child;
}
function run(cmd,...args) {
  return execFileSync(cmd,args.map(String),{encoding:'utf8',timeout:5000,stdio:['ignore','pipe','ignore']}).trim();
}
const x = (...args)=>run('xdotool',...args);
async function until(test, what) {
  for(let i=0;i<150;i++){
    if(children.some(c=>c.exitCode!==null || c.signalCode)) throw Error('process exited, see '+out+'/session.log');
    if(await test())return;
    await wait(100);
  }
  throw Error('timeout waiting for '+what);
}
let browser, cdp;
try {
  if(!wayland){
    launch('openbox',['--config-file',root+'/etc/xdg/senin/openbox.xml']);
    await until(()=>run('xprop','-root','_NET_SUPPORTING_WM_CHECK').includes('window id'),'Openbox');
    process.env.SENIN_X11_APPS='1';
  }
  process.env.SENIN_FRAME_TRACE='1';
  process.env.RUST_LOG='info,senin_compositor::host=debug';
  const trace=()=>fs.readFileSync(out+'/session.log','utf8');
  const server=launch('target/release/senin-compositor',[wayland?'--wayland':'--session','--desktop','distro/common/background.png']);
  const socket=root+'/senin-'+server.pid+'.sock';
  await until(()=>fs.existsSync(socket),'Senin socket');
  const env={...process.env,SENIN_DISPLAY:socket};
  let desktop;
  if(wayland){
    // Xvfb hosts only the nested compositor. Senin manages both clients.
    env.WAYLAND_DISPLAY='wayland-senin-'+server.pid;
    env.XDG_SESSION_TYPE='wayland';
    delete env.DISPLAY;
    delete env.XAUTHORITY;
    await until(()=>fs.existsSync(root+'/'+env.WAYLAND_DISPLAY),'Wayland socket');
    desktop=x('search','--sync','--onlyvisible','--name','^Senin Desktop$').split('\n')[0];
    x('windowsize',desktop,1920,1080,'windowfocus',desktop);
    await until(()=>x('getwindowgeometry','--shell',desktop).includes('HEIGHT=1080'),'host resize');
  }
  launch('target/release/senin-files',[],undefined,env);
  await until(()=>/^frame=.* native_bytes=[1-9]/m.test(trace()),'native Files frame');
  await wait(500);
  if(!wayland)desktop=x('getactivewindow');
  assert.equal(x('getwindowname',desktop),'Senin Desktop');
  const frameRows=()=>trace().split('\n').filter(line=>/^frame=.* width=\d+$/.test(line));
  const fieldsOf=line=>Object.fromEntries(line.split(' ').map(item=>item.split('=')));
  function focused(){
    const fields=fieldsOf(frameRows().at(-1));
    const [left,top,width,height]=['x','y','width','height'].map(k=>Number(fields[k]));
    assert.ok([left,top,width,height].every(Number.isFinite),'rebuild compositor with x/y frame tracing');
    return {left,top,width,height,right:left+width};
  }
  const files=wayland?focused():null;
  browser=launch('/opt/brave.com/brave/brave',['--user-data-dir='+root+'/profile','--no-first-run',
    '--no-default-browser-check','--mute-audio','--ozone-platform='+protocol,'--disable-sync',
    '--disable-gpu','--disable-background-networking','--force-device-scale-factor=1','--window-position=320,100',
    '--window-size=1200,820','--remote-debugging-pipe','about:blank'],['ignore',log,log,'pipe','pipe'],env);
  cdp=devTools(browser);
  await cdp.init();
  const url=new URL('./video_fixture.html',import.meta.url);
  url.searchParams.set('video',pathToFileURL(process.argv[2]).href);
  await cdp.send('Page.navigate',{url:url.href});
  await until(()=>cdp.ev('document.querySelector("video")?.currentTime > 0.3'),'video playback');
  if(wayland)await until(()=>/^frame=.* shm_bytes=[1-9]/m.test(trace()),'Wayland browser frame');
  const id=wayland?desktop:x('search','--onlyvisible','--name','Senin local video').split('\n')[0];
  const info=()=>run('xwininfo','-id',id);
  await cdp.send('Media.enable');
  await until(()=>cdp.media.kVideoDecoderName,'decoder information');
  function bounds(){
    if(wayland)return focused();
    const [left,top,width,height]=[...info().matchAll(/(?:Absolute upper-left [XY]|Width|Height):\s+(-?\d+)/g)].map(m=>Number(m[1]));
    return {left,top,width,height,right:left+width};
  }
  // Wayland clients cannot choose a global position. Use the resize grips
  // before the timed runs to match the initial X11 bounds exactly.
  if(wayland){
    async function corner(x0,y0,dx,dy){
      x('mousemove',x0,y0,'sleep',0.15,'mousedown',1,'sleep',0.12,
        'mousemove',x0+dx,y0+dy,'sleep',0.25,'mouseup',1);
      await wait(200);
    }
    const b=bounds();
    await corner(b.left+9,b.top+9,320-b.left,100-b.top);
    const c=bounds();
    await corner(c.right-10,c.top+c.height-10,1520-c.right,920-c.top-c.height);
  }
  assert.deepEqual(bounds(),{left:320,top:100,width:1200,height:820,right:1520});
  const state=()=>cdp.ev(`(()=>{
    const v=document.querySelector('video'),q=v.getVideoPlaybackQuality();
    return {visible:document.visibilityState,frames:q.totalVideoFrames,dropped:q.droppedVideoFrames,
      counter:Number(document.querySelector('output').value),width:v.videoWidth,height:v.videoHeight,
      scale:devicePixelRatio,paused:v.paused};
  })()`);
  const gpu=(await cdp.send('SystemInfo.getInfo',{},null)).gpu;
  const target=trace().split('\n').find(line=>line.includes('nested output frame target'));
  const meta={
    revision:run('git','rev-parse','HEAD'),date:new Date().toISOString(),
    cpu:os.cpus()[0].model,kernel:os.release(),protocol,output:'Xvfb',
    browser:run('/opt/brave.com/brave/brave','--version'),
    display:run('xrandr','--current'),driver:run('dpkg-query','-W','xvfb'),
    frameTarget:target,media:cdp.media,acceleration:gpu.featureStatus,
    renderer:fs.readFileSync(socket.replace(/\.sock$/,'.renderer'),'utf8').trim(),
    initial:bounds(),video:await state()
  };
  fs.writeFileSync(out+'/environment.json',JSON.stringify(meta,null,2));
  assert.equal(meta.video.width,1920);
  assert.equal(meta.video.height,1080);
  assert.equal(meta.video.scale,1);
  assert.equal(meta.media.kIsPlatformVideoDecoder,'false');
  assert.equal(meta.acceleration.gpu_compositing,'disabled_software');
  assert.ok(meta.video.counter>0);
  const original=meta.initial;
  const restored=()=>{
    const current=bounds();
    return ['width','height','left','top'].every(k=>current[k]===original[k]);
  };
  const waitUntil=deadline=>wait(Math.max(0,deadline-performance.now()));
  async function measure(action,work){
    assert.ok(wayland?restored():x('getactivewindow')===id);
    const index=frameRows().length;
    const before=await state(), start=performance.now();
    const data=await work();
    const after=await state();
    const ms=Math.round(performance.now()-start);
    const rows=frameRows().slice(index).map(fieldsOf);
    const paint=rows.map(r=>Number(r.paint_us)).sort((a,b)=>a-b);
    // Use the start of callback-bearing paints as a scheduling proxy.
    // Never bridge two actions or count missing trace rows as a client stall.
    const sum=key=>rows.reduce((n,r)=>n+Number(r[key]),0);
    const contiguous=rows.every((r,i)=>!i || Number(r.frame)===Number(rows[i-1].frame)+1);
    const starts=rows.filter(r=>Number(r.callbacks)>0).map(r=>Number(r.start_us));
    const gaps=starts.slice(1).map((t,i)=>t-starts[i]);
    const row={action,ms,frames:after.frames-before.frames,
      firstFrame:Number(rows[0]?.frame),lastFrame:Number(rows.at(-1)?.frame),
      callbacks:sum('callbacks'),commits:sum('wayland_commits'),
      waitingAck:sum('waiting_ack'),superseded:sum('superseded'),
      callbackGapsOver25ms:contiguous && gaps.length ? gaps.filter(t=>t>25000).length : null,
      paints:rows.length,paintP95us:paint[Math.ceil(paint.length*0.95)-1],
      shmBytes:sum('shm_bytes'),
      dropped:after.dropped-before.dropped,counter:after.counter,final:bounds(),...data};
    fs.appendFileSync(out+'/samples.jsonl',JSON.stringify(row)+'\n');
    console.log(action,row.ms,'ms',row.dropped+'/'+row.frames,'dropped',row.final);
    assert.ok(row.frames>0 && after.counter>before.counter && !after.paused);
    assert.equal(after.visible,'visible');
  }
  async function drag(left){
    const edge=left?original.left+1:original.right-2;
    const y=original.top+Math.floor(original.height/2);
    const fixed=left?'right':'left';
    const samples=[];
    x('mousemove',edge,y,'sleep',0.12,'mousedown',1,'sleep',0.12);
    try {
      const start=performance.now();
      for(const delta of [30,60,90,120,150,180,210,240,180,120,60,0,60,120,180,240,180,120,60,0]){
        x('mousemove',edge+(left?delta:-delta),y);
        await waitUntil(start+samples.length*50+40);
        samples.push({delta,ms:Math.round(performance.now()-start),...bounds()});
        await waitUntil(start+samples.length*50);
      }
      await wait(120);
    } finally { x('mouseup',1); }
    await until(restored,'original width after drag');
    const widths=samples.map(s=>s.width);
    assert.ok(widths[7]<=original.width-180 && widths[11]>=original.width-60 &&
              widths[15]<=original.width-180,'missing resize reversal');
    assert.ok(samples.every(s=>s[fixed]===original[fixed]),'opposite edge moved');
    return {samples};
  }
  // Verify that the fixture reached X11 before timing any gestures.
  await wait(2000);
  const image=execFileSync('xwd',['-root','-silent'],{maxBuffer:16*1024*1024});
  const field=i=>image.readUInt32BE(i*4);
  assert.equal(field(11),32);
  const row=field(0)+field(19)*12+field(12)*(original.top+Math.floor(original.height/2));
  const colors=[];
  for(let col=original.left;col<original.right;col++)colors.push(image.readUInt32LE(row+4*col)&0xffffff);
  assert.ok(colors.indexOf(0x00ffff)>=0 && colors.lastIndexOf(0xffff00)-colors.indexOf(0x00ffff)>original.width-50,
            'missing contrasting page edges');
  // Start each trial on the same part of the looping video.
  await cdp.ev(`new Promise(resolve=>{
    const v=document.querySelector('video');
    v.onseeked=()=>v.requestVideoFrameCallback(()=>resolve(true));
    v.currentTime=0;
  })`);
  await wait(500);
  for(let i=0;i<2;i++){
    await measure('left',()=>drag(true));
    await measure('right',()=>drag(false));
    await measure('maximize-restore',async()=>{
      const start=performance.now();
      x('key','super+Up');
      await until(()=>bounds().width>=1920 && bounds().height>original.height,'maximize');
      const maximized=bounds();
      await waitUntil(start+900);
      x('key','super+Down');
      await until(restored,'restore');
      await waitUntil(start+1800);
      return {maximized};
    });
    await measure('switch',async()=>{
      const start=performance.now();
      x('key','alt+Tab');
      await until(()=>wayland?focused().width===files.width:x('getactivewindow')===desktop,'Files focus');
      await waitUntil(start+600);
      x('key','alt+Tab');
      await until(()=>wayland?restored():x('getactivewindow')===id,'Brave focus');
      await waitUntil(start+1200);
    });
  }
} finally {
  if(cdp && browser.exitCode===null)await cdp.send('Browser.close',{},null).catch(()=>{});
  await wait(400);
  for(const child of children.reverse())if(child.exitCode===null)child.kill();
  fs.closeSync(log);
}
