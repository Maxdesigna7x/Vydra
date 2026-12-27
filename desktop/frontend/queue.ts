interface Task {
  id:string; input:string; output:string; status:string; stage:string; created_at:string
  elapsed_seconds:number; report_path:string|null;started_timestamp:number|null
}
interface Page {rows:Task[];total:number;offset:number}

;(()=>{
  const call=<T>(action:string,data:Record<string,unknown>={})=>invoke<T>('request',{action,data})
  const root=document.documentElement
  try{root.dataset.theme=localStorage.getItem('vydra-gui-theme')||'dark'}catch{}
  const theme=()=>text('theme',root.dataset.theme==='dark'?'Switch to light':'Switch to dark')
  theme()
  button('theme').onclick=()=>{
    root.dataset.theme=root.dataset.theme==='dark'?'light':'dark'
    try{localStorage.setItem('vydra-gui-theme',root.dataset.theme)}catch{}
    theme()
  }
  const list=byId('run-list'),details=dialog('run-details'),task=dialog('new-task')
  let offset=0, selected='', requestId=0,creating=false
  const label=(path:string)=>path.split(/[\\/]/).filter(Boolean).at(-1)||'—'
  const status=(r:Task)=>r.status[0].toUpperCase()+r.status.slice(1)
  const summary=(r:Task)=>'Demo · Simulation · Output: '+label(r.output)
  const date=new Intl.DateTimeFormat('en-US',{dateStyle:'medium',timeStyle:'short'})
  function show(r:Task){
    selected=r.id
    text('run-title',label(r.input));text('run-input',r.input);text('run-parameters',summary(r))
    text('run-date',date.format(new Date(r.created_at)))
    text('status-badge',status(r));text('status-text',r.stage)
    text('saved-output','Results folder: '+r.output)
    text('checkpoint-status','Simulation only · no files accessed.')
    text('elapsed','Elapsed: '+r.elapsed_seconds+'s')
    const progress=byId<HTMLProgressElement>('progress')
    progress.hidden=r.status!=='running';progress.max=12;progress.value=r.elapsed_seconds
    button('resume').hidden=!['cancelled','interrupted'].includes(r.status)
    button('cancel').hidden=!['running','queued'].includes(r.status)
    button('show-log').disabled=!r.started_timestamp
    text('execution-log',[r.created_at,r.input,r.stage,'No input or output files used.'].join('\n'))
  }
  function card(r:Task){
    const li=document.createElement('li')
    li.className='run';li.dataset.status=r.status
    const open=document.createElement('button')
    open.className='run-summary';open.dataset.run=r.id
    open.title=r.input+'\n'+r.output
    open.innerHTML='<strong></strong><span class="run-status"></span><span class="run-meta"></span><time class="run-time"></time>'
    const fields=[label(r.input),r.status==='running'?r.stage:status(r),summary(r),date.format(new Date(r.created_at))]
    fields.forEach((v,i)=>open.children[i].textContent=v)
    open.onclick=()=>{text('action-error','');show(r);details.showModal()}
    li.append(open)
    if(r.status==='running'){
      const progress=document.createElement('progress')
      progress.className='run-progress';progress.max=12;progress.value=r.elapsed_seconds
      li.append(progress)
    }
    if(r.report_path){
      const report=document.createElement('button')
      const isHtml=r.report_path!=='demo'&&r.report_path.endsWith('.html')
      report.className='button quiet open-report';report.textContent='Report'
      report.title=isHtml?'Open scientific interactive report (informe.html)':'Open the sample table'
      report.onclick=()=>isHtml?void invoke('open_scientific_report',{path:r.report_path}):viewer.open(true)
      li.append(report)
    }
    return li
  }
  async function refresh(){
    const id=++requestId
    try{
      const page=await call<Page>('page',{offset,search:input('filter').value.trim()})
      if(id!==requestId)return
      offset=page.offset
      text('page',page.total?(offset+1)+'–'+(offset+page.rows.length)+' / '+page.total:'0 runs')
      button('prev').disabled=!offset;button('next').disabled=offset+page.rows.length>=page.total
      byId('empty-runs').hidden=!!page.total
      const old=Array.from(list.children)
      page.rows.forEach((r,i)=>{
        const signature=r.id+'|'+r.stage
        if(old[i]?.getAttribute('data-state')===signature)return
        const item=card(r);item.dataset.state=signature
        if(old[i])old[i].replaceWith(item);else list.append(item)
      })
      old.slice(page.rows.length).forEach(node=>node.remove())
      text('start',page.rows.some(r=>['running','queued'].includes(r.status))?'Add to queue':'Start task')
      if(details.open){
        const current=page.rows.find(r=>r.id===selected)??await call<Task>('get',{id:selected})
        if(id===requestId&&current.id===selected)show(current)
      }
    }catch(e){text('connection-error',String(e))}
  }
  button('prev').onclick=()=>{offset=Math.max(0,offset-50);void refresh()}
  button('next').onclick=()=>{offset+=50;void refresh()}
  input('filter').oninput=()=>{offset=0;void refresh()}
  window.addEventListener('lab-change',refresh)
  const closers:Record<string,string>={'details-close':'run-details','task-close':'new-task','advanced-close':'advanced','log-close':'log-dialog','faq-close':'faq-dialog','close-browser':'browser'}
  for(const [key,id] of Object.entries(closers))button(key).onclick=()=>dialog(id).close()
  button('faq-open').onclick=()=>dialog('faq-dialog').showModal()
  button('advanced-open').onclick=()=>dialog('advanced').showModal()
  button('show-log').onclick=()=>dialog('log-dialog').showModal()
  for(const action of ['resume','cancel']){
    button(action).onclick=async()=>{
      try{await call(action,{id:selected});await refresh()}catch(e){text('action-error',String(e))}
    }
  }
  button('open-new-task').disabled=false
  button('start').disabled=false
  button('open-new-task').onclick=()=>{
    input('source').value='/demo/Example'
    input('output').value='/demo/Output '+new Date().toLocaleTimeString()
    text('form-error','');task.showModal();input('source').focus()
  }
  byId('run-form').onsubmit=async event=>{
    event.preventDefault()
    if(creating)return
    creating=button('start').disabled=true
    try{
      const chosenModel=byId<HTMLSelectElement>('model').value||'esm2-150m'
      const chosenDevice=byId<HTMLSelectElement>('device').value||'auto'
      await call('create',{input:input('source').value,output:input('output').value,device:chosenDevice,model:chosenModel,report:input('report').checked})
      task.close();offset=0;input('filter').value='';await refresh()
    }catch(e){text('form-error',String(e))}finally{creating=button('start').disabled=false}
  }
  const model=byId<HTMLSelectElement>('model')
  model.replaceChildren(
    new Option('ESM-2 150M (recommended · default)','esm2-150m',true,true),
    new Option('ESM-2 35M (balanced)','esm2-35m'),
    new Option('ESM-2 8M (fastest)','esm2-8m'),
    new Option('ProstT5 (encoder fp16)','prostt5'),
    new Option('Demo · local simulation','demo')
  )
  text('model-note','Real FASTA paths run natively in Rust + ONNX Runtime + MMseqs2. Demo paths run local simulation.')
  for(const id of ['offline','batch'])input(id).disabled=true
  byId<HTMLSelectElement>('device').disabled=false
  byId('advanced').querySelector('.hint')!.textContent='Native Rust + ONNX Runtime + MMseqs2 engine. Existing FASTA paths execute real inference.'
  text('check','Check engine');text('resume','Resume task')
  button('check').onclick=async()=>{
    byId('check-log').hidden=false
    try{
      await call('page')
      const st=await invoke<Record<string,unknown>>('engine_status')
      text('check-log','Tauri IPC, SQLite and '+String(st.engine||'vydra-engine')+' ready. CUDA: '+(st.cuda_available?'available':'CPU only'))
    }
    catch(e){text('check-log',String(e))}
  }
  let target='source'
  const isFile=()=>target==='source'&&byId<HTMLSelectElement>('mode').value==='file'
  byId('mode').onchange=()=>text('source-label',byId<HTMLSelectElement>('mode').value==='file'?'Demo file':'Input folder')
  function browse(path:string){
    input('browser-path').value=path
    const names=path==='/demo'?['Example','Archive',...(isFile()?['Sample.fasta']:[])]:[]
    byId('entries').replaceChildren(...names.map(name=>{
      const b=document.createElement('button');b.textContent=name
      b.onclick=()=>{
        if(name.endsWith('.fasta')){input(target).value=path+'/'+name;dialog('browser').close()}
        else browse(path+'/'+name)
      }
      return b
    }))
  }
  for(const key of ['source','output'])button('browse-'+key).onclick=()=>{
    target=key;text('browser-title','Choose a demo label')
    byId('new-folder-label').hidden=target!=='output'
    byId('choose-folder').hidden=isFile();input('new-folder').value='Output '+Date.now()
    dialog('browser').showModal();browse('/demo')
  }
  button('go').onclick=()=>browse(input('browser-path').value)
  button('up').onclick=button('home').onclick=()=>browse('/demo')
  button('choose-folder').onclick=()=>{
    input(target).value=input('browser-path').value+(target==='output'?'/'+input('new-folder').value:'')
    dialog('browser').close()
  }
  void refresh()
})()
