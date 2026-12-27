(async()=>{
  const wait=()=>new Promise(r=>requestAnimationFrame(r));
  const id=s=>document.getElementById(s);
  while(!document.querySelector('.run-summary')) {
    if(id('connection-error').textContent) throw Error(id('connection-error').textContent);
    await wait();
  }
  await wait(); await wait();
  const rows=document.querySelectorAll('.run-summary').length;
  const ready=performance.now();
  const start=performance.now();
  document.querySelector('.run-summary').click();
  await wait(); await wait();
  if(!id('run-details').open) throw Error('Details');
  const details=performance.now()-start;
  id('details-close').click();
  id('open-new-task').click();
  if(!id('new-task').open) throw Error('Task');
  id('task-close').click();
  id('faq-open').click();
  if(!id('faq-dialog').open) throw Error('FAQ');
  id('faq-close').click();
  return {rows,ready,details,width:innerWidth,height:innerHeight};
})().catch(e=>({error:String(e)})).then(result=>{
 if(location.hostname==='127.0.0.1') fetch('/ready',{method:'POST',body:JSON.stringify(result)});
 else window.__TAURI__.core.invoke('measured',{result});
});
