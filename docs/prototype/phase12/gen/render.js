const {chromium}=require('playwright');const fs=require('fs');const path=require('path');
const src='/home/user/Jnana/docs/prototype/phase12/project',out=process.argv[2],only=process.argv.slice(3);
const canvas=JSON.parse(fs.readFileSync(src+'/canvas.json')).boards;
(async()=>{const b=await chromium.launch();const pg=await b.newPage();
for(const f of fs.readdirSync(src).filter(x=>x.endsWith('.dc.html')).sort()){const n=f.slice(0,-8);if(only.length&&!only.includes(n))continue;
let h=fs.readFileSync(path.join(src,f),'utf8');let body=h.match(/<x-dc>([\s\S]*)<\/x-dc>/)[1];const helm=(body.match(/<helmet>([\s\S]*?)<\/helmet>/)||[,''])[1];body=body.replace(/<helmet>[\s\S]*?<\/helmet>/,'');
const c=canvas[f];await pg.setViewportSize({width:c.w,height:c.h});await pg.setContent('<html><head>'+helm+'</head><body style="margin:0">'+body+'</body></html>',{waitUntil:'load',timeout:15000}).catch(()=>{});await pg.waitForTimeout(300);await pg.screenshot({path:`${out}/${n}.png`});}
await b.close();})();
