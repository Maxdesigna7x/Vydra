'use strict';
const lab = (() => {
  const el=id=>document.getElementById(id);
  const call=(action,data={})=>window.__TAURI__.core.invoke('request',{action,data})
    .catch(e=>{throw new Error(String(e))});
  let offset=0, search='', refresh;
  function mount(fn){
    refresh=fn;
    const bar=document.createElement('div');
    bar.className='lab-bar';
    bar.innerHTML='<input type="search" id="filter" placeholder="Search runs" aria-label="Search runs"><span id="page" aria-live="polite"></span><button class="button quiet" id="prev">Previous</button><button class="button quiet" id="next">Next</button>';
    el('run-queue-heading').after(bar);
    el('prev').onclick=()=>{offset=Math.max(0,offset-50);refresh()};
    el('next').onclick=()=>{offset+=50;refresh()};
    el('filter').oninput=()=>{offset=0;search=el('filter').value.trim();refresh()};
    window.addEventListener('lab-change',refresh);
    el('open-new-task').addEventListener('click',()=>{
      el('source').value='/demo/Example';
      el('output').value='/demo/Output '+new Date().toLocaleTimeString();
    });
    el('resume').textContent='Resume simulation';
    el('check').textContent='Check simulator';
    el('offline').disabled=true;
    el('batch').disabled=true;
    el('device').disabled=true;
    el('advanced').querySelector('.hint').textContent='Simulation only. No models are loaded. Paths are labels and no files are accessed.';
  }
  async function api(path,body){
    const id=path.split('/').at(-1);
    if(path==='/api/config')return {models:[{id:'demo',name:'Demo',installed:true,size:'local',speed:'simulation'}],default_model:'demo',home:'/demo'};
    if(path==='/api/runs' && !body){
      const page=await call('page',{offset,search});
      offset=page.offset;
      el('page').textContent=page.total?(offset+1)+'–'+(offset+page.rows.length)+' / '+page.total:'0 runs';
      el('prev').disabled=!offset;
      el('next').disabled=offset+page.rows.length>=page.total;
      return page.rows;
    }
    if(path.startsWith('/api/browse?')){
      const pathName=new URLSearchParams(path.split('?')[1]).get('path');
      return {path:pathName,parent:'/demo',entries:pathName==='/demo'?['Example','Archive','Sample.fasta'].map((name,i)=>({name,path:'/demo/'+name,directory:i<2})):[]};
    }
    if(path==='/api/check'){
      await call('page',{});
      return {ok:true,log:'Tauri IPC and SQLite responded. Synthetic data only.'};
    }
    if(path.startsWith('/api/log/')){
      const r=await call('get',{id});
      return {log:[r.created_at,r.input,r.stage,'No input or output files used.'].join('\n')};
    }
    if(path==='/api/runs'||path.startsWith('/api/resume/')){
      search=el('filter').value='';offset=0;
      return path==='/api/runs'?call('create',body):call('resume',{id});
    }
    if(path.startsWith('/api/cancel/'))return call('cancel',{id});
    throw Error('Unsupported operation');
  }
  function report(run){
    el('log-dialog').querySelector('h2').textContent='Simulation report';
    el('execution-log').hidden=false;
    el('execution-log').textContent=['Vydra Lab · synthetic task',run.input,run.created_at,run.stage,'Completed 12 / 12 simulated steps. No scientific results.'].join('\n');
    el('log-dialog').showModal();
  }
  return {mount,api,report};
})();
