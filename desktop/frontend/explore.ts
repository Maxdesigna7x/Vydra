interface Rule { field:string; op:string; value:string }
interface Bucket { children:[string,number][]; name:string; rows:number; value:number }
interface Distribution { distinct:number; sum:number; valid:number; overflow:boolean; items:Bucket[]; error?:string }
const selectBox=(id:string)=>byId<HTMLSelectElement>(id)
const navigate=selectBox('view-mode')
function explore(refresh:()=>void,change:(name:string)=>void,save:(format:string,all:boolean)=>void){
  const panel=byId('analysis'),group=selectBox('group'),measure=selectBox('measure'),mode=selectBox('chart-mode')
  const split=selectBox('split')
  const multi=()=>['stack','diagram'].includes(mode.value)
  const tables=selectBox('table-name'), clear=byId('active-filters'), ruleField=selectBox('rule-field')
  const op=selectBox('rule-op'),value=input('rule-text'),toggle=button('chart-toggle')
  let rules:Rule[]=[],sort='',desc=false,summary:Distribution|null=null, matched=0, available=false
  let saving=false,keys:string[]=[]
  const colors=['#ef9c55','#60b4a4','#8299ee','#c990cf','#debe58','#5fa6cf','#ba8170','#98af68','#999']
  const quick=['folder','file','scope']
  function scope(){
    quick.forEach(k=>button('choose-'+k+'-filter').hidden=!keys.includes(k))
    byId('scope-tools').hidden=!quick.some(k=>keys.includes(k))&&!byId('timing').textContent
  }
  function suggestions(){
    const field=ruleField.value
    const values=new Set<string>()
    if(field===group.value&&summary)summary.items.forEach(b=>values.add(b.name))
    const head=Array.from(byId('head-row').querySelectorAll('button')).findIndex(b=>b.dataset.field===field)
    if(head>=0)for(const row of byId('visible').children){
      const v=row.children[head+1]?.textContent
      if(v&&v.length<160)values.add(v)
    }
    byId('rule-values').replaceChildren(...Array.from(values,v=>new Option(v,v)))
  }
  function filterField(name:string){
    if(!available)return
    if(name)ruleField.value=name
    op.value=name?'eq':'has';value.type='text';value.disabled=false;value.required=true;value.value=''
    suggestions();dialog('rule-modal').showModal()
    if(name)value.focus()
  }
  ruleField.onchange=suggestions
  for(const k of quick)button('choose-'+k+'-filter').onclick=()=>filterField(k)
  const operators:Record<string,string>={eq:'=',ne:'≠',has:'contains',empty:'is empty',min:'≥',max:'≤'}
  function options(){
    if(!rules.length&&!sort&&panel.hidden)return null
    return {filters:rules,sort,desc,group:panel.hidden?'':group.value,measure:measure.value,split:multi()?split.value:''}
  }
  function chip(label:string,action:()=>void){
    const b=document.createElement('button');b.className='button';b.textContent=label+' ×';b.title='Remove '+label
    b.onclick=()=>{action();run()};clear.append(b)
  }
  function displayRules(){
    clear.replaceChildren()
    rules.forEach((r,i)=>chip(r.field+' '+operators[r.op]+' '+r.value,()=>rules.splice(i,1)))
    if(sort)chip(sort+(desc?' ↓':' ↑'),()=>{sort='';desc=false})
    if(rules.length||sort){
      const reset=document.createElement('button');reset.className='button';reset.textContent='Clear all';reset.id='reset-rules'
      reset.onclick=()=>{rules=[];sort='';desc=false;input('find').value='';run()}
      clear.append(reset)
    }
    button('filter-toggle').textContent=rules.length?'Filters · '+rules.length:'Filters'
  }
  function run(){displayRules();refresh()}
  function add(rule:Rule){
    if(!rules.some(r=>r.field===rule.field&&r.op===rule.op&&r.value===rule.value))rules.push(rule)
    run()
  }
  function order(field:string){
    if(!available)return
    if(sort===field){if(desc){sort='';desc=false}else desc=true}
    else {sort=field;desc=false}
    run()
  }
  function heading(field:string){return field+(field===sort?(desc?' ↓':' ↑'):'')}
  function fields(names:string[]){
    if(keys.length||!names.length)return
    keys=names.slice();scope()
    const fill=(target:HTMLSelectElement)=>target.replaceChildren(...keys.map(k=>new Option(k,k)))
    fill(group);fill(measure);fill(ruleField);fill(split)
    measure.prepend(new Option('Row count',''));measure.value=''
    group.value=['group','folder','file','scope','status','class'].find(k=>keys.includes(k))||keys[0]
    split.value=keys.find(k=>k!==group.value)||keys[0]
    enable()
  }
  function enable(){
    toggle.disabled=button('filter-toggle').disabled=!available||!keys.length
    button('export').disabled=!available||!matched||saving||!keys.length
  }
  function showGraph(){
    const area=byId('distribution');area.replaceChildren()
    const stats=summary
    if(panel.hidden||!stats)return
    if(stats.overflow){text('chart-info','Too many categories or very long labels. Choose another column.');return}
    const top=stats.items.slice(0,mode.value==='rank'?100:8)
    const percent=(v:number)=>stats.sum?(100*v/stats.sum).toFixed(1)+'%':'—'
    const rest=Math.max(0,stats.sum-top.reduce((a,r)=>a+r.value,0))
    text('chart-info',count(matched)+' rows · '+count(stats.distinct)+' groups · '+(measure.value?'Σ '+count(stats.sum)+' ('+count(stats.valid)+' valid) · ':'')+'Top '+top.length)
    if(!top.length){area.textContent='No results';return}
    if(multi()){
      const map=document.createElement('div');map.className='breakdown '+mode.value
      const palette=new Map<string,string>()
      for(const bucket of top){
        const branch=document.createElement('div');branch.className='branch'
        const parent=document.createElement('button')
        parent.className='parent'
        parent.textContent=(bucket.name||'(empty)')+' · '+count(bucket.value)
        parent.title=parent.textContent
        parent.onclick=()=>add({field:group.value,op:'eq',value:bucket.name})
        branch.append(parent)
        const values=document.createElement('div');values.className='leaves'
        const slices=[...bucket.children]
        const other=bucket.value-slices.reduce((n,[,v])=>n+v,0)
        if(other>1e-8)slices.push(['Other',other])
        slices.forEach(([name,amount],i)=>{
          const leaf=document.createElement('button')
          const remainder=i===bucket.children.length
          const pct=bucket.value?100*amount/bucket.value:0
          if(!palette.has(name))palette.set(name,colors[palette.size%8])
          leaf.style.setProperty('--key',remainder?'#999':palette.get(name)!)
          leaf.style.setProperty('--weight',String(pct))
          leaf.disabled=remainder
          leaf.title=(name||'(empty)')+' · '+count(amount)+' · '+pct.toFixed(1)+'%'
          leaf.setAttribute('aria-label',leaf.title)
          leaf.textContent=mode.value==='diagram'?leaf.title:(pct>=9?leaf.title:'')
          leaf.onclick=()=>{
            rules.push({field:group.value,op:'eq',value:bucket.name})
            add({field:split.value,op:'eq',value:name})
          }
          values.append(leaf)
        })
        branch.append(values);map.append(branch)
      }
      area.append(map);return
    }
    const chart=document.createElement('div');chart.className='bucket-list '+mode.value
    const max=Math.max(1,...top.map(b=>b.value))
    let acc=0
    const segments:string[]=[]
    if(mode.value==='rank'){
      const head=document.createElement('div');head.className='bucket rank-head'
      for(const label of ['Group','Rows','Value','Share','Cumulative']){
        const span=document.createElement('span');span.textContent=label;head.append(span)
      }
      chart.append(head)
    }
    top.forEach((b,i)=>{
      const btn=document.createElement('button')
      btn.className='bucket';btn.title=b.name||'(empty)'
      const color=colors[i%8];btn.style.setProperty('--key',color)
      const from=acc;acc+=b.value
      if(stats.sum)segments.push(color+' '+(100*from/stats.sum)+'% '+(100*acc/stats.sum)+'%')
      const pieces=mode.value==='rank'?[b.name||'(empty)',count(b.rows),count(b.value),percent(b.value),percent(acc)]:[b.name||'(empty)',count(b.value),percent(b.value)]
      for(const s of pieces){const span=document.createElement('span');span.textContent=s;btn.append(span)}
      if(mode.value==='bars'){
        const track=document.createElement('i');track.style.setProperty('--fraction',100*b.value/max+'%');btn.append(track)
      }
      btn.onclick=()=>add({field:group.value,op:'eq',value:b.name})
      chart.append(btn)
    })
    if(mode.value==='ring'&&stats.sum){
      if(rest)segments.push(colors[8]+' '+(100*acc/stats.sum)+'% 100%')
      const ring=document.createElement('div');ring.className='distribution-ring'
      ring.style.background='conic-gradient('+segments.join(',')+')'
      const center=document.createElement('b');center.textContent=count(stats.sum);ring.append(center)
      area.append(ring)
    }
    if(rest>0){
      const footer=document.createElement('small')
      footer.textContent='Remaining groups · '+count(rest)+' · '+percent(rest);chart.append(footer)
    }
    area.append(chart)
  }
  function pending(){
    available=false;enable();text('report-note','')
    if(!panel.hidden){summary=null;text('chart-info','Updating…');text('distribution','')}
  }
  function sync(state:Progress){
    if(!state.done)return
    text('timing',state.timing.map(([key,n])=>key.replace('_seconds','').replaceAll('_',' ')+' '+count(n)+' s').join(' · '))
    scope()
    if(tables.options.length!==state.tables.length){
      tables.replaceChildren(...state.tables.map(t=>new Option(t,t)))
      tables.hidden=state.tables.length<2
    }
    tables.value=state.table
    if(state.searching)return
    available=true;summary=state.stats;matched=state.count
    if(summary?.error){text('report-error',summary.error);summary=null}
    enable();showGraph()
  }
  function reset(){
    byId('scope-tools').hidden=true;text('timing','');keys=[];rules=[];sort='';desc=false;summary=null;panel.hidden=true
    toggle.setAttribute('aria-expanded','false');mode.value='bars';byId('split-label').hidden=true
    tables.replaceChildren();tables.hidden=true;displayRules();pending()
    navigate.value='scroll';byId('pager').hidden=true
  }
  button('report-theme').onclick=()=>button('theme').click()
  tables.onchange=()=>change(tables.value)
  mode.onchange=()=>{
    const changed=byId('split-label').hidden===multi()
    byId('split-label').hidden=!multi()
    if(changed)run();else showGraph()
  }
  split.onchange=group.onchange=measure.onchange=run
  toggle.onclick=()=>{panel.hidden=!panel.hidden;toggle.setAttribute('aria-expanded',String(!panel.hidden));run()}
  button('filter-toggle').onclick=()=>filterField('')
  button('rule-close').onclick=()=>dialog('rule-modal').close()
  op.onchange=()=>{
    value.disabled=op.value==='empty'
    value.required=!value.disabled
    value.type=['min','max'].includes(op.value)?'number':'text'
    value.step='any'
  }
  byId('rule-form').onsubmit=e=>{
    e.preventDefault();dialog('rule-modal').close()
    add({field:ruleField.value,op:op.value,value:value.disabled?'':value.value})
  }
  button('export').onclick=()=>{
    text('export-info',count(matched)+' rows selected')
    dialog('export-modal').showModal()
  }
  button('export-close').onclick=()=>dialog('export-modal').close()
  for(const fmt of ['csv','jsonl'])button('export-'+fmt).onclick=()=>{
    dialog('export-modal').close();saving=true;enable();text('report-note','Saving…')
    save(fmt,selectBox('export-fields').value==='all')
  }
  function exported(message:string){saving=false;enable();text('report-note',message)}
  window.addEventListener('report-export',event=>{
    const result=(event as CustomEvent<{count:number;error?:string}>).detail
    exported(result.error||count(result.count)+' rows exported')
  })
  return {filterField,fields,order,heading,options,pending,sync,reset,exported}
}
