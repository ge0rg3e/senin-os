// Run from the repository root with Node 22+, Brave and NVIDIA's nvidia-smi.
// Use a private runtime, browser profile and DevTools pipe for every trial.
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import fs from 'node:fs';
import {setTimeout as wait} from 'node:timers/promises';
import {performance} from 'node:perf_hooks';

const out = process.env.RESULTS || 'target/desktop-benchmark/wayland-video';
fs.mkdirSync(out, {recursive:true});
const seconds = Number(process.env.SECONDS_PER_RUN || 15);
if(!Number.isSafeInteger(seconds)||seconds<1)throw Error('SECONDS_PER_RUN must be a positive integer');
const clips = [['nx3bxwcEfv4',68], ['MJUeEMIGgco',110]];
const modes = process.argv.slice(2);
const traceRows = path => fs.readFileSync(path,'utf8').split('\n')
  .filter(line=>line.startsWith('frame='))
  .map(line=>Object.fromEntries(line.split(' ').map(item=>item.split('='))));

function devTools(browser) {
  let id=0, buf='', sessionId;
  const pending=new Map(), media={};
  browser.stdio[4].setEncoding('utf8');
  browser.stdio[4].on('data',v=>{
    buf+=v;
    let i;
    while ((i=buf.indexOf('\0'))>=0) {
      const obj=JSON.parse(buf.slice(0,i));
      buf=buf.slice(i+1);
      if(obj.method==='Media.playerPropertiesChanged'){
        for(const p of obj.params.properties)
          if(p.name.includes('VideoDecoder') || p.name==='kVideoTracks')media[p.name]=p.value;
      }
      pending.get(obj.id)?.(obj);
      pending.delete(obj.id);
    }
  });
  function send(method,params={},session=sessionId){
    return new Promise((ok,fail)=>{
      const n=++id;
      const timer=setTimeout(()=>{pending.delete(n);fail(Error(method+' timeout'));},15000);
      pending.set(n,o=>{clearTimeout(timer);if(o.error)fail(Error(o.error.message));else ok(o.result);});
      browser.stdio[3].write(JSON.stringify({id:n,method,params,sessionId:session})+'\0');
    });
  }
  async function ev(expression){
    const r=await send('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});
    if(r.exceptionDetails)throw Error(r.exceptionDetails.exception?.description);
    return r.result.value;
  }
  async function init(){
    let target;
    for(let i=0;i<50&&!target;i++){
      await wait(100);
      target=(await send('Target.getTargets')).targetInfos.find(t=>t.type==='page');
    }
    if(!target)throw Error('Brave did not open a tab');
    sessionId=(await send('Target.attachToTarget',{targetId:target.targetId,flatten:true})).sessionId;
    await send('Media.enable');
  }
  return {send,ev,init,media};
}

const state=`(()=>{
  const p=document.querySelector('#movie_player'),v=document.querySelector('video');
  if(!p||!v)return {title:document.title};
  const q=v.getVideoPlaybackQuality();
  return {visibility:document.visibilityState,t:v.currentTime,rate:v.playbackRate,ready:v.readyState,
    width:v.videoWidth,height:v.videoHeight,paused:v.paused,total:q.totalVideoFrames,
    dropped:q.droppedVideoFrames,ad:p.classList.contains('ad-showing'),fps:p.getVideoData?.().fps,
    levels:p.getAvailableQualityLevels?.(),id:p.getVideoData?.().video_id};
})()`;

async function load(cdp,clip,offset){
  for(const field of Object.keys(cdp.media))delete cdp.media[field];
  await cdp.send('Page.navigate',{url:'https://www.youtube.com/watch?v='+clip+'&t='+offset+'s'});
  await wait(3500);
  let selected=false, current;
  for(let i=0;i<45;i++){
    await wait(1000);
    current=await cdp.ev(state);
    // Decline optional cookies only in this throwaway profile.
    if(await cdp.ev(`(()=>{
      const reject=[...document.querySelectorAll('ytd-consent-bump-v2-lightbox button')]
        .find(b=>b.innerText.trim()==='Reject all' && b.getClientRects().length);
      if(!reject)return false;
      reject.click();return true;
    })()`)){selected=false;await wait(2500);continue;}
    if(current.id!==clip || current.ad)continue;
    if(selected && current.paused && current.height===1080){
      const point=await cdp.ev(`(()=>{const b=document.querySelector('.ytp-play-button');const r=b.getBoundingClientRect();
        const x=r.x+r.width/2,y=r.y+r.height/2;
        return b.contains(document.elementFromPoint(x,y))?{x,y}:null;})()`);
      if(point){
        for(const type of ['mousePressed','mouseReleased'])
          await cdp.send('Input.dispatchMouseEvent',{type,...point,button:'left',clickCount:1});
      }
      continue;
    }
    if((!selected || (i%6===5 && current.height!==1080)) && current.levels?.includes('hd1080')){
      await cdp.ev(`(()=>{
        const p=document.querySelector('#movie_player');
        p.mute();p.setPlaybackQualityRange?.('hd1080','hd1080');p.setPlaybackQuality?.('hd1080');
        p.seekTo(${offset},true);p.playVideo();
      })()`);
      await cdp.send('Runtime.evaluate',{expression:"document.querySelector('video').play()",userGesture:true});
      selected=true;
    }else if(selected && current.width===1920 && current.height===1080 && !current.paused &&
      current.ready>=3 && current.t>=offset+2 && current.t<offset+25)return;
  }
  throw Error('1080p unavailable '+JSON.stringify(current));
}

async function stop(process){
  if(!process || process.exitCode!==null || process.signalCode)return;
  const exit=once(process,'exit');
  process.kill();
  const timer=setTimeout(()=>process.kill('SIGKILL'),3000);
  await exit;
  clearTimeout(timer);
}

async function sample(cdp,mode,clip,offset,server,browser,log){
  console.log('Loading',clip,mode);
  await load(cdp,clip,offset);
  const sampler=spawn('python3',['tests/wayland_sample.py',server.pid,browser.pid,seconds].map(String),
    {stdio:['ignore','pipe','inherit']});
  const done=once(sampler,'close');
  let resources='';
  sampler.stdout.on('data',data=>{resources+=data;});
  await Promise.race([
    once(sampler.stdout,'data'),
    done.then(()=>{throw Error('sampler exited before collecting resource data');})
  ]);
  const start=performance.now();
  const first=await cdp.ev(`(()=>{
    const v=document.querySelector('video');
    const b=window.bench={waiting:0,resizes:0,heights:new Set()};
    v.onwaiting=()=>b.waiting++;window.onresize=()=>b.resizes++;
    function tick(){if(window.bench!==b)return;b.heights.add(v.videoHeight);v.requestVideoFrameCallback(tick)}
    v.requestVideoFrameCallback(tick);return ${state}
  })()`);
  const index=traceRows(log).length;
  const [code]=await done;
  if(code)throw Error('resource sampler failed');
  const last=await cdp.ev(`(()=>{const b=window.bench;window.bench=null;
    return {...${state},waiting:b.waiting,resizes:b.resizes,heights:[...b.heights]}})()`);
  const duration=(performance.now()-start)/1000;
  const rows=traceRows(log).slice(index);
  const sum=field=>rows.reduce((n,r)=>n+Number(r[field]),0);
  const total=last.total-first.total,dropped=last.dropped-first.dropped;
  if([first,last].some(r=>r.id!==clip||r.ad||r.paused||r.width!==1920||r.height!==1080||r.visibility!=='visible'||r.rate!==1)
    || last.heights.join()!=='1080'||!Number.isFinite(total)||Math.abs(total/duration-60)>2||Math.abs(last.t-first.t-duration)>0.5||!(sum('dma_frames')>=2) ||
    (mode!=='stationary' && new Set(rows.map(r=>r[mode==='move'?'x':'width'])).size<10))
    throw Error('invalid sample '+JSON.stringify({first,last}));
  const record={mode,clip,duration,first,last,total,dropped,media:cdp.media,
    paints:rows.length,dma:sum('dma_frames'),shm:sum('shm_bytes'),uploads:sum('upload_bytes'),
    ...JSON.parse(resources.trim().split('\n').at(-1))};
  fs.appendFileSync(out+'/samples.jsonl',JSON.stringify(record)+'\n');
  console.log(mode,clip,dropped+'/'+total,'dropped',last.waiting,'waits',record.dma,'DMA updates');
}

async function run(mode,clip,offset){
  if(!['stationary','move','resize'].includes(mode))throw Error('invalid mode');
  const root=fs.mkdtempSync('/tmp/senin-video-');
  const env={...process.env,XDG_RUNTIME_DIR:root,SENIN_FRAME_TRACE:'1',RUST_LOG:'warn',
    SENIN_RENDER_NODE:process.env.SENIN_RENDER_NODE || '/dev/dri/renderD128'};
  for(const key of ['DISPLAY','WAYLAND_DISPLAY','WAYLAND_SOCKET','SENIN_DISPLAY','SENIN_HEADLESS_DRAG'])delete env[key];
  if(mode!=='stationary')env.SENIN_HEADLESS_DRAG=mode;
  const log=out+'/'+mode+'-'+clip+'.trace', fd=fs.openSync(log,'w');
  let server,browser,cdp;
  try{
    server=spawn('target/release/senin-compositor',['--headless','--dmabuf'],{env,stdio:['ignore','ignore',fd]});
    env.WAYLAND_DISPLAY='wayland-senin-'+server.pid;
    for(let i=0;i<100&&!fs.existsSync(root+'/'+env.WAYLAND_DISPLAY);i++)await wait(50);
    if(!fs.existsSync(root+'/'+env.WAYLAND_DISPLAY))throw Error('preview startup failed, see '+log);
    browser=spawn('/opt/brave.com/brave/brave',['--user-data-dir='+root+'/profile','--no-first-run',
      '--no-default-browser-check','--mute-audio','--ozone-platform=wayland','--disable-sync',
      '--remote-debugging-pipe','--autoplay-policy=no-user-gesture-required','about:blank'],
      {env,detached:true,stdio:['ignore','ignore','ignore','pipe','pipe']});
    cdp=devTools(browser);
    await cdp.init();
    await sample(cdp,mode,clip,offset,server,browser,log);
  }finally{
    if(cdp&&browser.exitCode===null)await cdp.send('Browser.close',{},null).catch(()=>{});
    await wait(800);
    await stop(browser);
    await stop(server);
    fs.closeSync(fd);
    fs.rmSync(root,{recursive:true,force:true,maxRetries:5});
  }
}
for(const mode of modes.length?modes:['stationary','move','resize']){
  for(const [clip,offset] of clips)await run(mode,clip,offset);
}
