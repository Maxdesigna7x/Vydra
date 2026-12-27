interface Window {
  __TAURI__: {core: {invoke<T>(command:string,args?:Record<string,unknown>):Promise<T>}}
}
const invoke = <T>(command:string,args?:Record<string,unknown>)=>window.__TAURI__.core.invoke<T>(command,args)
function byId<T extends HTMLElement=HTMLElement>(id:string):T {
  const node=document.getElementById(id)
  if(!node) throw Error('Missing element '+id)
  return node as T
}
const input=(id:string)=>byId<HTMLInputElement>(id)
const dialog=(id:string)=>byId<HTMLDialogElement>(id)
const button=(id:string)=>byId<HTMLButtonElement>(id)
const text=(id:string,value:string)=>{byId(id).textContent=value}
const numberFormat=new Intl.NumberFormat()
const count=(n:number)=>numberFormat.format(n)
