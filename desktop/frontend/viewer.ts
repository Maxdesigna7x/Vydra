interface Opened {session:number;name:string;bytes:number}
interface Progress {timing:[string,number][];tables:string[];table:string;stats:Distribution|null;count:number;total:number;done:boolean;revision:number;error:string|null;searching:boolean;searched:number}
interface Preview {keys:string[];id:number;cells:[string,string][]}
interface Detail {id:number;text:string}

const viewer=(()=>{
  const root=dialog('viewer'), list=byId('viewport'),canvas=byId('canvas'), body=byId('visible')
  const search=input('find'),jump=input('jump')
  const rowHeight=36, block=64, maxPixels=8000000
  let session=0,revision=0,total=0,frame=0,pollTimer=0,debounce=0,renderId=0
  let columns:string[]=[], painted='', ready=false,detailId=0
  let schema:string[]=[],selected:string[]=[],recordText='',part=0
  let pageStart=0
  const perPage=50
  const tools=explore(()=>{clearTimeout(debounce);void find()},changeTable,save)
  function paged(){return navigate.value==='pages'}
  function windowSize(){return paged()?Math.min(perPage,Math.max(0,total-pageStart)):total}
  function updatePager(){
    byId('pager').hidden=!paged()
    button('page-back').disabled=pageStart===0
    button('page-next').disabled=pageStart+perPage>=total
    text('page-number',count(total?1+Math.floor(pageStart/perPage):0)+' / '+count(Math.ceil(total/perPage)))
    canvas.style.height=Math.min(maxPixels,windowSize()*rowHeight)+'px'
  }
  function go(i:number){
    if(paged()){pageStart=Math.floor(Math.max(0,Math.min(i,total-1))/perPage)*perPage;updatePager()}
    seek(i-pageStart)
  }
  navigate.onchange=()=>{pageStart=0;updatePager();seek(0)}
  button('page-back').onclick=()=>go(pageStart-perPage)
  button('page-next').onclick=()=>go(pageStart+perPage)
  async function changeTable(name:string){
    clearTimeout(debounce);clearTimeout(pollTimer)
    root.dataset.busy='true';selectBox('table-name').disabled=true
    const old=session
    try{
      const next=await invoke<number>('switch_table',{session,name})
      if(old!==session)return
      session=next;revision=0;ready=false;pageStart=0
      columns=[];selected=[];schema=[];search.value='';jump.value='';search.disabled=true
      tools.reset();invalidate();updateCount(0);list.scrollTo(0,0)
      button('columns').disabled=true;byId('head-row').replaceChildren();text('report-error','')
      text('no-results','');void check()
    }catch(e){fail(e)}finally{selectBox('table-name').disabled=false}
  }
  async function save(format:string,all:boolean){
    try{
      const started=await invoke<boolean>('export_rows',{session,revision,fields:all?schema.slice(0,256):columns,format})
      if(!started)tools.exported('')
    }catch(e){tools.exported(String(e))}
  }
  const chunk=50000
  function showPart(i:number){
    part=i
    const pages=Math.ceil(recordText.length/chunk)
    byId('record-pager').hidden=pages<=1
    button('record-back').disabled=i===0;button('record-next').disabled=i>=pages-1
    text('record-part',(i+1)+' / '+pages)
    text('record-text',recordText.slice(i*chunk,(i+1)*chunk))
    byId('record-text').scrollTop=0
  }
  button('record-back').onclick=()=>showPart(part-1)
  button('record-next').onclick=()=>showPart(part+1)
  const structured=byId('record-fields')
  function detailMode(raw:boolean){
    structured.hidden=raw
    byId('record-text').hidden=!raw
    byId('record-pager').hidden=!raw||recordText.length<=chunk
    text('record-toggle',raw?'Fields':'JSON')
  }
  button('record-toggle').onclick=()=>detailMode(!structured.hidden)
  function fieldsOf(record:unknown,depth=0){
    const dl=document.createElement('dl')
    if(record===null||typeof record!=='object')return dl
    for(const [key,val] of Object.entries(record).slice(0,256)){
      const dt=document.createElement('dt'),dd=document.createElement('dd')
      dt.textContent=key
      if(val!==null&&typeof val==='object'&&depth<8){
        const details=document.createElement('details'),summary=document.createElement('summary')
        summary.textContent=count(Object.keys(val).length)+(Array.isArray(val)?' items':' fields')
        details.append(summary)
        details.ontoggle=()=>{if(details.open&&details.children.length===1)details.append(fieldsOf(val,depth+1))}
        dd.append(details)
      }else dd.textContent=typeof val==='object'?JSON.stringify(val):String(val)
      dl.append(dt,dd)
    }
    return dl
  }
  dialog('record').onclose=()=>{recordText='';text('record-text','');structured.replaceChildren()}
  const picker=dialog('column-modal')
  button('columns-close').onclick=()=>picker.close()
  button('columns').onclick=()=>{
    const keys=Array.from(new Set([...columns,...schema]))
    const chosen=new Set(columns)
    const boxes=keys.map(key=>{
      const label=document.createElement('label'),box=document.createElement('input')
      box.type='checkbox';box.checked=chosen.has(key)
      label.append(box,document.createTextNode(' '+key))
      box.onchange=()=>{
        if(box.checked)chosen.add(key);else chosen.delete(key)
        update()
      }
      return label
    })
    function update(){
      button('columns-apply').disabled=chosen.size===0
      boxes.forEach(label=>{
        const box=label.querySelector('input')!
        box.disabled=chosen.size>=12&&!box.checked
      })
    }
    byId('column-list').replaceChildren(...boxes);update()
    button('columns-apply').onclick=()=>{
      selected=[...chosen];columns=[];invalidate();schedule();picker.close()
    }
    picker.showModal()
  }
  const cache=new Map<number,Promise<Preview[]>>()
  const fail=(error:unknown)=>{text('report-error',String(error));root.dataset.busy='false'}
  const page=(index:number)=>{
    const previous=cache.get(index)
    if(previous)return previous
    const promise=invoke<Preview[]>('report_rows',{session,revision,start:index*block,detail:false,columns:selected})
    cache.set(index,promise)
    if(cache.size>6)cache.delete(cache.keys().next().value!)
    return promise
  }
  function invalidate(){
    cache.clear();renderId++;painted='';body.replaceChildren()
  }
  function scrollRange(){return Math.max(0,list.scrollHeight-list.clientHeight)}
  function virtualRange(){return Math.max(0,windowSize()*rowHeight-list.clientHeight)}
  function seek(i:number){
    list.scrollTop=scrollRange()*Math.max(0,Math.min(virtualRange(),i*rowHeight))/(virtualRange()||1)
    schedule()
  }
  async function detail(index:number){
    const ticket=++detailId
    try{
      const row=await invoke<Detail>('report_rows',{session,revision,start:index,detail:true})
      if(ticket!==detailId||!root.open)return
      text('record-title','Row '+count(row.id))
      // Format outside quoted strings without rounding large numeric identifiers.
      recordText=row.text.length>chunk?row.text:row.text.replace(/"(?:[^"\\]|\\.)*"|,/g,m=>m===','?',\n':m)
      showPart(0)
      const raw=row.text.length>chunk
      button('record-toggle').hidden=raw
      structured.replaceChildren()
      if(!raw)structured.append(fieldsOf(JSON.parse(row.text)))
      detailMode(raw)
      dialog('record').showModal()
    }catch(e){if(ticket===detailId)fail(e)}
  }
  function line(values:string[],index?:number){
    const node=document.createElement(index===undefined?'div':'button')
    node.className='table-line'
    if(index!==undefined){
      node.dataset.index=String(index)
      node.onclick=()=>detail(index)
    }
    for(const value of values){
      const cell=document.createElement('span')
      if(index===undefined&&node.children.length){
        const sort=document.createElement('button')
        sort.textContent=tools.heading(value);sort.dataset.field=value;sort.title='Sort by '+value+' · Right-click to filter';sort.oncontextmenu=e=>{e.preventDefault();tools.filterField(value)}
        sort.onclick=()=>tools.order(value);cell.append(sort)
      }else cell.textContent=value
      cell.title=value;node.append(cell)
    }
    return node
  }
  async function draw(){
    frame=0
    if(!root.open || !total)return
    const y=list.scrollTop*virtualRange()/(scrollRange()||1)
    const first=pageStart+Math.floor(y/rowHeight)
    const start=Math.max(pageStart,first-8),end=pageStart+Math.min(windowSize(),Math.ceil((y+list.clientHeight)/rowHeight)+8)
    const signature=[start,end,revision].join(':')
    text('position',count(first+1)+' – '+count(pageStart+Math.min(windowSize(),Math.ceil((y+list.clientHeight)/rowHeight)))+' of '+count(total))
    if(painted===signature){
      body.style.transform='translateY('+Math.round(list.scrollTop+(start-pageStart)*rowHeight-y)+'px)'
      return
    }
    const ticket=++renderId
    const base=Math.floor(start/block)
    try{
      const parts=await Promise.all(Array.from({length:Math.ceil(end/block)-base},(_,i)=>page(base+i)))
      if(ticket!==renderId||!root.open)return
      const rows=parts.flat().slice(start-base*block,end-base*block)
      if(!columns.length&&rows.length){
        schema=Array.from(new Set([...schema,...rows.flatMap(r=>[...r.keys,...r.cells.map(c=>c[0])])]))
        tools.fields(schema);columns=selected.length?selected:schema.slice(0,12)
        button('columns').disabled=!columns.length
        const widths='84px '+columns.map(()=> 'minmax(160px,1fr)').join(' ')
        root.style.setProperty('--widths',widths)
        root.style.setProperty('--grid-width',(84+columns.length*160)+'px')
        byId('head-row').replaceChildren(line(['#',...columns]))
      }
      const keep=new Map(Array.from(body.children,node=>[Number((node as HTMLElement).dataset.index),node]))
      const nodes:Element[]=[]
      rows.forEach((row,i)=>{
        const old=keep.get(start+i)
        if(old){nodes.push(old);return}
        const cells=new Map(row.cells)
        nodes.push(line([count(row.id),...columns.map(key=>cells.get(key)??'')],start+i))
      })
      body.style.transform='translateY('+Math.round(list.scrollTop+(start-pageStart)*rowHeight-y)+'px)'
      for(const [index,node] of keep)if(index<start||index>=end)node.remove()
      nodes.forEach((node,i)=>{if(body.children[i]!==node)body.insertBefore(node,body.children[i]??null)})
      painted=signature
      if(ready && (base+1)*block<total)void page(base+1).catch(()=>{})
    }catch(e){if(ticket===renderId)fail(e)}
  }
  function schedule(){
    if(!frame)frame=requestAnimationFrame(draw)
  }
  list.addEventListener('scroll',()=>{
    byId('head-row').scrollLeft=list.scrollLeft
    schedule()
  },{passive:true})
  new ResizeObserver(schedule).observe(list)
  function updateCount(n:number){
    if(n!==total){
      if(total%block!==0)cache.delete(Math.floor(total/block))
      total=n;updatePager()
    }
    if(!n){body.replaceChildren();text('position','0 rows')}
    jump.max=String(n);schedule()
  }
  async function check(){
    const id=session, version=revision
    if(!session)return
    try{
      const state=await invoke<Progress>('report_state',{session,close:false})
      if(session!==id||revision!==version||state.revision!==version)return
      if(state.error){invalidate();updateCount(0);fail(state.error);return}
      ready=state.done&&!state.searching
      search.disabled=!state.done;tools.sync(state)
      root.dataset.busy=String(!ready)
      updateCount(state.count)
      text('index-state',!state.done?'Indexing · '+count(state.total)+' rows':
        state.searching?'Searching · '+Math.floor(100*state.searched/Math.max(state.total,1))+'%':
        search.value.trim()?count(state.count)+' matches in '+count(state.total)+' rows':count(state.total)+' rows')
      text('no-results',ready&&!total?'No rows found':'')
      if(!ready)pollTimer=window.setTimeout(check,45)
    }catch(e){if(session===id)fail(e)}
  }
  async function find(){
    clearTimeout(pollTimer);const version=++revision;const id=session
    ready=false;root.dataset.busy="true";pageStart=0;tools.pending();invalidate();updateCount(0);list.scrollTop=0
    if(columns.length)byId('head-row').replaceChildren(line(['#',...columns]))
    text('index-state','Searching…');text('no-results','');text('report-error','')
    try{
      await invoke('find_rows',{session,revision,query:search.value.trim(),options:tools.options()})
      if(version===revision&&session===id)void check()
    }catch(e){if(version===revision&&session===id)fail(e)}
  }
  search.oninput=()=>{clearTimeout(debounce);debounce=window.setTimeout(find,180)}
  search.onkeydown=e=>{if(e.key==='Enter'){clearTimeout(debounce);void find()}}
  list.onwheel=e=>{
    if(virtualRange()>maxPixels && !e.shiftKey && !e.ctrlKey && e.deltaY){
      e.preventDefault()
      const factor=e.deltaMode===1?rowHeight:e.deltaMode===2?list.clientHeight:1
      list.scrollTop+=e.deltaY*factor*scrollRange()/virtualRange()
    }
  }
  jump.onkeydown=e=>{if(e.key==='Enter'&&jump.checkValidity()){e.preventDefault();go(Number(jump.value)-1)}}
  button('last').onclick=()=>go(Math.max(0,total-1))
  button('first').onclick=()=>go(0)
  button('record-close').onclick=()=>dialog('record').close()
  button('viewer-close').onclick=()=>root.close()
  root.onkeydown=e=>{
    if((e.ctrlKey||e.metaKey)&&e.key==='f'){e.preventDefault();search.focus();search.select()}
  }
  root.onclose=()=>{
    clearTimeout(pollTimer);clearTimeout(debounce);detailId++
    if(session)void invoke('report_state',{session,close:true}).catch(()=>{})
    session=0;invalidate();text('record-text','')
  }
  async function open(demo=false){
    if(root.open)return
    text('connection-error','')
    try{
      const info=await invoke<Opened|null>('open_report',{demo})
      if(!info)return
      session=info.session;revision=0;pageStart=0;tools.reset();columns=[];schema=[];selected=[];button('columns').disabled=true;ready=false;search.disabled=true
      text('file-name',info.name);text('file-size',(info.bytes/1048576).toFixed(1)+' MiB')
      search.value='';jump.value=''
      invalidate();updateCount(0);updatePager();text('index-state','Opening…');text('report-error','');text('no-results','')
      byId('head-row').replaceChildren();root.showModal()
      list.scrollTo(0,0);void check()
    }catch(e){text('connection-error',String(e))}
  }
  button('open-report').onclick=()=>open()
  return {open}
})()
