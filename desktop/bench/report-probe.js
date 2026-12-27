(async()=>{
 const id=x=>document.getElementById(x), now=()=>performance.now();
 async function until(fn,label){
  const start=now();
  while(!fn()){
   const msg=id('report-error').innerText||id('connection-error').innerText;
   if(msg||now()-start>6000)throw Error(label+' '+msg+' '+id('index-state').innerText+' '+id('position').innerText+' top '+id('viewport').scrollTop+' height '+id('viewport').scrollHeight+' jump '+id('jump').value+' valid '+id('jump').checkValidity()+' '+id('visible').firstElementChild?.dataset.index);
   await new Promise(r=>setTimeout(r,5));
  }
 }
 const tick=()=>new Promise(r=>requestAnimationFrame(r));
 const start=now(); id('open-report').click();
 await until(()=>id('visible').childElementCount,'first page');await tick();await tick();
 const first_ms=now()-start;
 await until(()=>id('viewer').dataset.busy==='false','index');
 const full_ms=now()-start, n=Number(id('jump').max);
 if(!n||id('visible').childElementCount>80)throw Error('virtualization failed');
 const jumps=[];
 for(const p of [0.5,0.1,0.95,0.33,0.75,0.2,0.9,0.45,0,1]){
  const i=Math.floor(p*(n-1)),t=now();
  id('jump').value=String(i+1);
  id('jump').dispatchEvent(new KeyboardEvent('keydown',{key:'Enter'}));
  await until(()=>id('visible').querySelector('[data-index="'+i+'"]'),'jump '+i);
  await tick();jumps.push(now()-t);
 }
 const last=id('visible').lastElementChild;
 if(!last.innerText.includes('needle-final'))throw Error('last row not visible: '+last.innerText);
 last.click();await until(()=>id('record').open,'details');
 if(!id('record-text').textContent.includes('needle-final'))throw Error('wrong detail');
 id('record-close').click();
 const q=now();
 function run(text){
  id('find').value=text;id('find').dispatchEvent(new KeyboardEvent('keydown',{key:'Enter'}));
 }
 run('NEEDLE-FINAL');
 await until(()=>id('viewer').dataset.busy==='false'&&id('jump').max==='1'&&id('visible').firstElementChild?.textContent.includes('needle-final'),'search');
 const search_ms=now()-q;
 run('xxxx-no-such-result');run('');await until(()=>Number(id('jump').max)===n&&!!id('visible').childElementCount,'cancel search');
 id('columns').click();
 const field=id('column-list').querySelector('input');
 if(!field)throw Error('no columns');
 field.click();id('columns-apply').click();
 await until(()=>id('visible').childElementCount&&id('head-row').querySelectorAll('span').length===5,'columns');
 const rows_dom=id('visible').childElementCount;
 return {n,first_ms,full_ms,jumps,search_ms,rows_dom}
})().catch(e=>({error:String(e)})).then(result=>window.__TAURI__.core.invoke('measured',{result}));
