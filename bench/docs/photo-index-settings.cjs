// Capture the current UI with synthetic, in-memory documentation data.
const {chromium}=require(process.env.PLAYWRIGHT_MODULE||'playwright');
const path=require('node:path');
(async()=>{
 const browser=await chromium.launch({headless:true,...(process.env.PLAYWRIGHT_CHROMIUM?{executablePath:process.env.PLAYWRIGHT_CHROMIUM}:{channel:'chrome'})});
 try{
  for(const lang of ['cn','en']){
   const en=lang==='en';
   const page=await browser.newPage({viewport:{width:1280,height:900},deviceScaleFactor:1,userAgent:'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/130.0.0.0 Safari/537.36'});
   const errors=[];page.on('pageerror',error=>errors.push(error.message));
   const base=`http://127.0.0.1:${process.env.DOCS_PORT||1437}/bench/docs.html?lang=${lang}`;
   const shot=async(name,selector)=>{await page.mouse.move(1279,899);await page.waitForTimeout(250);await(selector?page.locator(selector).last():page).screenshot({path:path.resolve(`docs-site/public/images/${name}-${lang}.png`),animations:'disabled'});console.log(lang,name);};
   await page.goto(base);await page.locator('.sidebar-settings').waitFor();
   await shot('product-ask-home');
   await page.locator('.sidebar-settings').click();
   await page.locator('.settings-nav').getByRole('button',{name:en?'File settings':'文件设置',exact:true}).click();
   await page.locator('.conversion-storage').waitFor();
   await shot('product-file-settings','.settings-dialog');
   const photo=page.getByRole('switch',{name:en?'Parse photos with a vision model':'照片多模态解析',exact:true});
   await photo.click();
   await page.getByRole('button',{name:en?'Photo parsing model':'照片解析模型',exact:true}).waitFor();
   await page.locator('.photo-vision-model').scrollIntoViewIfNeeded();
   await shot('product-photo-settings','.settings-dialog');
   await photo.click();
   const ocr=page.getByRole('switch',{name:en?'Use Windows system OCR when Docling is unavailable':'Docling 不可用时使用 Windows 系统 OCR',exact:true});
   await ocr.scrollIntoViewIfNeeded();
   await shot('product-conversion-storage','.settings-dialog');
   await page.goto(base+'&start=files');await page.locator('.tree-more').first().click();
   await page.getByRole('menuitem',{name:en?'Index settings':'索引设置',exact:true}).click();
   await page.locator('.folder-index-settings').waitFor();
   await shot('product-folder-options','.folder-index-settings');
   if(errors.length)throw Error(errors.join('\n'));
   await page.close();
  }
 }finally{await browser.close();}
})().catch(error=>{console.error(error);process.exit(1)});
