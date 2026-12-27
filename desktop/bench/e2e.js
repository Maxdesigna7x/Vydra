// Run only on the ephemeral SQLite database in LAB_SAMPLE mode.
(async()=>{
  const el=id=>document.getElementById(id);
  const click=id=>el(id).click();
  const until=async (predicate,name)=>{
    for(let i=0;i<200;i++){
      if(predicate())return;
      await new Promise(r=>setTimeout(r,40));
    }
    throw Error(name+' '+el('connection-error').textContent+' '+el('form-error').textContent);
  };
  const first=()=>document.querySelector('.run-summary');
  const filter=text=>{el('filter').value=text;el('filter').dispatchEvent(new Event('input'))};
  await until(first,'initial load');
  click('next');
  await until(()=>el('page').textContent.startsWith('51'),'next');
  click('prev');
  await until(()=>el('page').textContent.startsWith('1–'),'previous');
  filter('Task 1000');
  await until(()=>document.querySelectorAll('.run-summary').length===1,'filter');
  document.querySelector('.open-report').click();
  await until(()=>el('viewer').open&&el('visible').childElementCount,'report');
  click('viewer-close');
  click('open-new-task');
  click('advanced-open');
  click('check');
  await until(()=>el('check-log').textContent.includes('SQLite'),'IPC');
  click('advanced-close');
  click('browse-source');
  await until(()=>el('entries').children.length>0,'virtual folders');
  click('choose-folder');
  click('start');
  await until(()=>document.querySelector('[data-status=running]'),'start');
  first().click();
  click('show-log');
  await until(()=>el('execution-log').textContent.includes('running'),'log');
  click('log-close');
  click('cancel');
  await until(()=>!el('resume').hidden,'cancel');
  click('resume');
  await until(()=>el('status-badge').textContent==='Running','resume');
  await until(()=>el('status-text').textContent.includes('1/12'),'progress');
  click('details-close');
  const theme=document.documentElement.dataset.theme;
  click('theme');
  if(theme===document.documentElement.dataset.theme)throw Error('theme');
  return {ok:true};
})().catch(e=>({error:String(e)})).then(result=>window.__TAURI__.core.invoke('measured',{result}));
