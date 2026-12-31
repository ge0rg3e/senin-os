// Launched by x11_video.sh under Xvfb with Senin's Openbox configuration.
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
const out = process.env.RESULTS || 'target/x11-video/'+Date.now();
console.log('Results',out);
fs.mkdirSync(dirname(out), {recursive:true});
fs.mkdirSync(out);
const log = fs.openSync(out+'/session.log','w');
const children = [];
function launch(file, args, stdio=['ignore',log,log]) {
  const child = spawn(file,args,{stdio});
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
  launch('openbox',['--config-file',root+'/etc/xdg/senin/openbox.xml']);
  await until(()=>run('xprop','-root','_NET_SUPPORTING_WM_CHECK').includes('window id'),'Openbox');
  process.env.SENIN_X11_APPS='1';
  process.env.SENIN_FRAME_TRACE='1';
  process.env.RUST_LOG='info,senin_compositor::host=debug';
  const trace=()=>fs.readFileSync(out+'/session.log','utf8');
  const server=launch('target/release/senin-compositor',['--session','--desktop','distro/common/background.png']);
  const socket=root+'/senin-'+server.pid+'.sock';
  await until(()=>fs.existsSync(socket),'Senin socket');
  process.env.SENIN_DISPLAY=socket;
  launch('target/release/senin-files',[]);
  await until(()=>/^frame=.* native_bytes=[1-9]/m.test(trace()),'native Files frame');
  await wait(500);
  const desktop=x('getactivewindow');
  assert.equal(x('getwindowname',desktop),'Senin Desktop');
  browser=launch('/opt/brave.com/brave/brave',['--user-data-dir='+root+'/profile','--no-first-run',
    '--no-default-browser-check','--mute-audio','--ozone-platform=x11','--disable-sync',
    '--disable-background-networking','--force-device-scale-factor=1','--window-position=320,100',
    '--window-size=1200,820','--remote-debugging-pipe','about:blank'],['ignore',log,log,'pipe','pipe']);
  cdp=devTools(browser);
  await cdp.init();
  const url=new URL('./video_fixture.html',import.meta.url);
  url.searchParams.set('video',pathToFileURL(process.argv[2]).href);
  await cdp.send('Page.navigate',{url:url.href});
  await until(()=>cdp.ev('document.querySelector("video")?.currentTime > 0.3'),'video playback');
  const id=x('search','--onlyvisible','--name','Senin local video').split('\n')[0];
  const info=()=>run('xwininfo','-id',id);
  await cdp.send('Media.enable');
  await until(()=>cdp.media.kVideoDecoderName,'decoder information');
  function bounds(){
    const [left,top,width,height]=[...info().matchAll(/(?:Absolute upper-left [XY]|Width|Height):\s+(-?\d+)/g)].map(m=>Number(m[1]));
    return {left,top,width,height,right:left+width};
  }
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
    cpu:os.cpus()[0].model,kernel:os.release(),protocol:'X11',output:'Xvfb',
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
  assert.ok(meta.video.counter>0);
  const original=meta.initial;
  const restored=()=>{
    const current=bounds();
    return ['width','height','left','top'].every(k=>current[k]===original[k]);
  };
  async function measure(action,work){
    assert.equal(x('getactivewindow'),id);
    const before=await state(), start=performance.now();
    const data=await work();
    const after=await state();
    const row={action,ms:Math.round(performance.now()-start),frames:after.frames-before.frames,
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
        await wait(35);
        samples.push({delta,ms:Math.round(performance.now()-start),...bounds()});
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
  for(let i=0;i<2;i++){
    await measure('left',()=>drag(true));
    await measure('right',()=>drag(false));
    await measure('maximize-restore',async()=>{
      x('key','super+Up');
      await until(()=>bounds().width>=1920 && bounds().height>original.height,'maximize');
      const maximized=bounds();
      await wait(300);
      x('key','super+Down');
      await until(restored,'restore');
      await wait(300);
      return {maximized};
    });
    await measure('switch',async()=>{
      x('key','alt+Tab');
      await until(()=>x('getactivewindow')===desktop,'Files focus');
      await wait(300);
      x('key','alt+Tab');
      await until(()=>x('getactivewindow')===id,'Brave focus');
      await wait(300);
    });
  }
} finally {
  if(cdp && browser.exitCode===null)await cdp.send('Browser.close',{},null).catch(()=>{});
  await wait(400);
  for(const child of children.reverse())if(child.exitCode===null)child.kill();
  fs.closeSync(log);
}
