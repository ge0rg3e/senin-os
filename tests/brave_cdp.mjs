import {setTimeout as wait} from 'node:timers/promises';

export function devTools(browser) {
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
      browser.stdio[3].write(JSON.stringify({id:n,method,params,sessionId:session ?? undefined})+'\0');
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
