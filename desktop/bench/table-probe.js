// All interaction stays inside the isolated viewer profile. No report values are logged.
(async()=>{
 const el=id=>document.getElementById(id),click=id=>el(id).click(),now=()=>performance.now();
 const rows=()=>Number(el('jump').max);
 const cells=()=>el('visible').children;
 const busy=()=>el('viewer').dataset.busy==='true';
 const frame=()=>new Promise(r=>requestAnimationFrame(r));
 const choose=(id,val)=>{el(id).value=val;el(id).dispatchEvent(new Event('change'))};
 async function until(test,label){
   const start=now();
   while(!test()){
     const error=el('report-error').textContent||el('connection-error').textContent;
     if(error||now()-start>15000)throw Error(label+': '+error+' '+el('index-state').textContent+' rows='+rows());
     await new Promise(r=>setTimeout(r,10))
   }
 }
 const start=now();click('open-report');
 await until(()=>cells().length,'open');await frame();await frame();
 const first=now()-start;
 await until(()=>!busy()&&el('table-name').options.length,'index');
 const indexed=now()-start;
 const tables={};
 for(const option of Array.from(el('table-name').options)){
   if(el('table-name').value!==option.value){
     choose('table-name',option.value);
     await until(()=>!busy()&&cells().length&&el('table-name').value===option.value&&el('table-name').options.length,'switch');
   }
   tables[option.value]=rows();
 }
 const largest=Object.entries(tables).sort((a,b)=>b[1]-a[1])[0];
 if(el('table-name').value!==largest[0]){
   choose('table-name',largest[0]);
   await until(()=>!busy()&&cells().length&&rows()===largest[1],'largest')
 }
 const n=rows();
 const t=now();
 click('chart-toggle');
 await until(()=>!busy()&&el('distribution').querySelector('button'),'chart');
 const chart=now()-t;
 choose('chart-mode','stack')
 await until(()=>!busy()&&el('distribution').querySelector('.stack .leaves button'),'stack')
 choose('chart-mode','diagram')
 await until(()=>el('distribution').querySelector('.diagram .leaves button'),'diagram')
 choose('chart-mode','ring');
 await until(()=>el('distribution').querySelector('.distribution-ring'),'ring');
 choose('chart-mode','rank');
 await until(()=>el('distribution').querySelector('.rank-head'),'rank');
 const groupCount=Number(el('distribution').querySelector('button').children[1].textContent.replace(/\D/g,''));
 el('distribution').querySelector('button').click();
 await until(()=>!busy()&&rows()===groupCount&&cells().length,'category filter');
 click('reset-rules');await until(()=>!busy()&&rows()===n&&cells().length,'reset');
 click('chart-toggle');await until(()=>!busy()&&rows()===n&&cells().length,'close chart');
 const headers=()=>Array.from(el('head-row').querySelectorAll('button'));
 if(!headers().some(b=>['count','length','Evaluables','value'].includes(b.textContent))){
   click('columns')
   const labels=Array.from(el('column-list').querySelectorAll('label'));
   const target=labels.find(x=>x.textContent.trim()==='length')
   if(target){
     labels.find(x=>x.querySelector('input').checked).querySelector('input').click()
     target.querySelector('input').click()
   }
   click('columns-apply')
   await until(()=>cells().length&&headers().some(b=>b.textContent==='length'),'choose numeric field')
 }
 const col=headers().findIndex(b=>['count','length','Evaluables','value'].includes(b.textContent));
 if(col<0)throw Error('numeric heading missing');
 const val=()=>Number(cells()[0].children[col+1].textContent);
 const s=now();
 headers()[col].click();await until(()=>!busy()&&cells().length&&headers()[col].textContent.includes('↑'),'ascending');
 const sort=now()-s, low=val();
 headers()[col].click();await until(()=>!busy()&&cells().length&&headers()[col].textContent.includes('↓'),'descending');
 if(!(val()>=low))throw Error('order');
 click('filter-toggle');choose('rule-field',headers()[col].textContent.slice(0,-2));choose('rule-op','min');
 el('rule-text').value=String(low);click('rule-apply');
 await until(()=>!busy()&&rows()===n&&cells().length,'numeric filter');
 choose('view-mode','pages');
 if(n>50){click('page-next');await until(()=>el('visible').firstElementChild?.dataset.index==='50','paging')}
 click('last');await until(()=>el('visible').lastElementChild?.dataset.index===String(n-1),'last row');
 el('visible').lastElementChild.click();await until(()=>el('record').open,'details');click('record-close');
 for(const ext of ['csv','jsonl']){
    click('export');click('export-'+ext);
    await until(()=>el('report-note').textContent.includes('rows exported'),'export '+ext)
 }
 return {n,tables,first_ms:first,index_ms:indexed,chart_ms:chart,sort_ms:sort,dom:cells().length};
})().catch(e=>({error:String(e)})).then(result=>window.__TAURI__.core.invoke('measured',{result}));
