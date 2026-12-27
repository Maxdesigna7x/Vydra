const {app,BrowserWindow}=require('electron');
let main;
app.whenReady().then(()=>{
  const url='http://127.0.0.1:'+Number(process.env.LAB_BENCH_PORT)+'/';
  main=new BrowserWindow({width:1220,height:870,minWidth:820,minHeight:600,
    backgroundColor:'#101113',webPreferences:{sandbox:true,contextIsolation:true}});
  main.removeMenu();
  main.webContents.setWindowOpenHandler(()=>({action:'deny'}));
  main.webContents.on('will-navigate',(event,target)=>{if(target!==url) event.preventDefault()});
  main.loadURL(url);
});
app.on('window-all-closed',()=>app.quit());
