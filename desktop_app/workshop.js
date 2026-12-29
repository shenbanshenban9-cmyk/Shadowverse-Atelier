// Shared by the WebView2 host and the Android WebView. Only native code handles archives and credentials.
window.cardWorkshop = (() => {
  'use strict';
  const pending = new Map();
  // The native host sends no-store. Keep only small thumbnails for unchanged inventory rows.
  // Only reuse a public tile when the authenticated list confirms its content hash.
  // Never persist work metadata, drafts, sessions or account details here.
  const publicTiles=new Map();
  const tileHints=()=>({tiles:[...publicTiles.keys()]});
  const localThumbnails=new WeakMap();
  function rememberThumbnail(img,row){
    if(!row||localThumbnails.has(row))return;
    const save=()=>{
      if(!img.naturalWidth)return;
      const canvas=document.createElement('canvas');
      canvas.width=168;canvas.height=203;
      try{
        canvas.getContext('2d').drawImage(img,0,0,168,203);
        localThumbnails.set(row,canvas.toDataURL('image/webp',.9));
      }catch{/* Some Android providers only allow image display. */}
    };
    if(img.complete)save();else img.onload=save;
  }
  let serial = 0, active;
  function reply(id, result) {
    const job = pending.get(String(id));
    if (!job) return;
    pending.delete(String(id));
    clearTimeout(job.timer);
    if (result?.error) job.reject(new Error(result.error));
    else job.resolve(result);
  }
  function progress(id,state){
    pending.get(String(id))?.onProgress?.(state);
  }
  async function nativeCall(action, params = {}, onProgress) {
    if (!window.mobileMods) {
      const api=window.pywebview.api;
      let done=false,timer;
      if(onProgress){
        const {progressId}=params;
        const poll=async()=>{
          try{
            const state=await api.workshop('download_progress',{progressId});
            if(!done&&state?.stage)onProgress(state);
          }catch{/* The download response determines success or failure. */}
          if(!done)timer=setTimeout(poll,140);
        };
        timer=setTimeout(poll,65);
      }
      try{
        const result = await api.workshop(action, params);
        if (result?.error) throw Error(result.error);
        return result;
      }finally{done=true;clearTimeout(timer)}
    }
    return new Promise((resolve, reject) => {
      const id = String(++serial);
      const timer = setTimeout(() => reply(id, {error:'连接超时，请检查网络后重试'}), action==='download'?660000:300000);
      pending.set(id, {resolve,reject,timer,onProgress});
      try { window.Atelier.workshop(id, action, JSON.stringify(params)); }
      catch (err) { reply(id, {error:err.message}); }
    });
  }

  const labels = {before:'进化前', after:'进化后', header:'进化前', headerAfter:'进化后', emblem:'纹章', faith:'信仰'};
  function modTitle(card,originalName){
    const name=String(card.cardName||'').trim();
    const old=String(card.alias||originalName||'').trim();
    return old&&old!==name?old+'-改-'+name:name;
  }
  const reviewLabels={pending:'待审核',approved:'已通过',rejected:'已退回'};
  const knownStatus=value=>Object.prototype.hasOwnProperty.call(reviewLabels,value);
  const reviewMark=row=>row.mine&&knownStatus(row.status)?
    '<span class="review-state '+row.status+'">'+reviewLabels[row.status]+'</span>':'';
  const safe = value => String(value ?? '').replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;').replaceAll('"','&quot;').replaceAll("'",'&#39;');
  const origin = item => (item.platform === 'android' ? '安卓' : '电脑') + (item.server === 'cn' ? '国服' : '国际服');
  const size = bytes => bytes < 1048576 ? Math.max(1, Math.round(bytes/1024))+' KB' : (bytes/1048576).toFixed(1)+' MB';
  const tags = row => '<span class="tags">'+row.tags.map(t => '<span>'+safe(t)+'</span>').join('')+'</span>';
  const glyph = path => '<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8" aria-hidden="true"><path d="'+path+'"/></svg>';
  const searchIcon = glyph('M17 10.5A6.5 6.5 0 1 1 4 10.5a6.5 6.5 0 0 1 13 0ZM15.5 15.5 21 21');
  const publishIcon = glyph('M12 16V3m-5 5 5-5 5 5M4 15v5h16v-5');
  const downloadIcon = glyph('M12 3v13m-5-5 5 5 5-5M4 16v5h16v-5');
  const heartIcon = glyph('M12 21 3.8 13A5.7 5.7 0 0 1 12 5.1 5.7 5.7 0 0 1 20.2 13Z');
  const accountIcon = glyph('M16 7.5a4 4 0 1 1-8 0 4 4 0 0 1 8 0ZM4 21v-1a6 6 0 0 1 6-6h4a6 6 0 0 1 6 6v1');
  const sortFields = [['downloads','下载量'],['hearts','红心数'],['comments','评论数'],['name','名称'],['published','发布时间']];
  const workKinds = [['','全部'],['mod','MOD'],['bundle','整合包']];
  function kindSwitch(value,change){
    const ctrl=document.createElement('div');
    ctrl.className='kind-switch';
    ctrl.setAttribute('role','radiogroup');
    ctrl.setAttribute('aria-label','作品类型');
    ctrl.innerHTML=workKinds.map(([key,label])=>
      '<button type="button" role="radio" data-kind="'+key+'">'+label+'</button>').join('');
    const buttons=[...ctrl.children];
    let selected=workKinds.findIndex(([key])=>key===value),drag;
    const paint=index=>{
      ctrl.style.setProperty('--position',index);
      buttons.forEach((b,i)=>{
        b.setAttribute('aria-checked',String(i===index));
        b.tabIndex=i===selected?0:-1;
      });
    };
    function choose(index){
      const changed=index!==selected;
      selected=index;
      paint(index);
      buttons[index].focus({preventScroll:true});
      if(changed)change(buttons[index].dataset.kind);
    }
    paint(selected);
    buttons.forEach((b,i)=>b.onclick=()=>choose(i));
    ctrl.onkeydown=e=>{
      const last=buttons.length-1;
      const next={ArrowLeft:selected?selected-1:last,ArrowRight:selected===last?0:selected+1,Home:0,End:last}[e.key];
      if(next!==undefined){e.preventDefault();choose(next)}
    };
    ctrl.onpointerdown=e=>{
      if(e.button===0&&e.isPrimary)drag={id:e.pointerId,x:e.clientX};
    };
    const at=x=>Math.min(buttons.filter(b=>x>=b.getBoundingClientRect().right).length,buttons.length-1);
    ctrl.onpointermove=e=>{
      if(!drag||e.pointerId!==drag.id)return;
      if(!drag.moving){
        if(Math.abs(e.clientX-drag.x)<5)return;
        drag.moving=true;
        ctrl.setPointerCapture(e.pointerId);
      }
      paint(at(e.clientX));
    };
    ctrl.onpointerup=e=>{
      if(!drag||e.pointerId!==drag.id)return;
      const moved=drag.moving;
      drag=null;
      if(moved)choose(at(e.clientX));
    };
    ctrl.onpointercancel=ctrl.onlostpointercapture=e=>{
      if(drag?.id===e.pointerId&&(e.type==='pointercancel'||e.target===ctrl)){drag=null;paint(selected)}
    };
    return ctrl;
  }
  const orderLabel = order=>order==='asc'?'升序':'降序';
  const orderArrow = order=>glyph(order==='asc'?'M12 20V4m-6 6 6-6 6 6':'M12 4v16m-6-6 6 6 6-6');
  const totalCount = n => Number.isSafeInteger(n)&&n>0?n:0;
  function countLabel(n){
    const count=totalCount(n);
    return count>=10000?(count/10000).toFixed(1).replace(/\.0$/,'')+'万':String(count);
  }
  function stats(row){
    const downloads=totalCount(row.downloads),hearts=totalCount(row.hearts);
    const action=row.hearted?'取消收藏':'收藏作品';
    return '<div class="work-stats" data-work="'+safe(row.id)+'"><span class="download-total" title="下载 '+downloads+' 次" aria-label="下载 '+downloads+' 次">'+
      downloadIcon+countLabel(downloads)+'</span><button type="button" class="heart" aria-pressed="'+(row.hearted===true)+
      '" title="'+action+' · '+hearts+'" aria-label="'+action+'，已有 '+hearts+' 颗红心">'+heartIcon+countLabel(hearts)+
      '</button><span class="talk-total" title="评论数" aria-label="'+totalCount(row.comments)+' 条评论">'+
      glyph('M5 4h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2h-8l-6 4v-4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2M8 10h8M8 14h5')+
      countLabel(row.comments)+'</span><small role="status"></small></div>';
  }
  const arrow = glyph('M15 5 8 12l7 7');
  const layers = glyph('M12 2 2 7l10 5 10-5-10-5ZM2 12l10 5 10-5M2 17l10 5 10-5');
  const bundled = row => Array.isArray(row?.cards)&&row.cards.length>1;
  const authorLink = row => /^[a-f0-9]{32}$/.test(row.authorId||'')?
    '<button type="button" class="author-link" aria-label="查看'+safe(row.author)+'的作品" title="'+safe(row.author)+'">'+safe(row.author)+'</button>':safe(row.author);
  function workTile(row,index){
    const changes=[...new Set([...(row.tags||[]),...(row.cards||[]).flatMap(card=>card.tags||[])])];
    const label=[row.title,origin(row),bundled(row)?'整合包 '+row.cards.length+' 张':'MOD',...changes];
    return '<article class="work-item"><button class="tile" data-row="'+index+'" aria-label="'+safe(label.join('，'))+'">'+
      '<span class="image" '+(row.preview?'data-image="'+index+'"':'')+' aria-label="'+safe(row.cardName)+'">'+(row.preview?'':emptyArt)+'</span>'+
      badges(row)+'<span class="caption" title="'+safe(row.title)+'"><span class="caption-text">'+safe(row.title)+'</span></span>'+
      (changes.length?'<span class="work-changes">'+changes.map(t=>'<span>'+safe(t)+'</span>').join('')+'</span>':'')+
      '</button><div class="byline"><span class="new-version" data-new-version="'+safe(row.id)+'" hidden>可更新</span>'+
      reviewMark(row)+authorLink(row)+'</div>'+stats(row)+'</article>';
  }
  const bundleMark = row => bundled(row)?'<span class="bundle-mark">'+layers+'整合包 · '+row.cards.length+' 张</span>':'';
  const access = item => Number.isInteger(item.member)?{id:item.id,member:item.member}:{id:item.id};
  const MAX_CARDS=100;
  function badges(row){
    const pc=row.platform==='pc',cn=row.server==='cn',pack=bundled(row);
    const platform=pc?glyph('M3 4h18v12H3zM12 16v4M8 20h8'):
      glyph('M3 16a9 9 0 0 1 18 0H3ZM7 8 5 4M17 8l2-4M8 12h.2M16 12h.2');
    return '<span class="card-badges" aria-hidden="true">'+
      '<span class="'+(cn?'cn':'global')+'">'+(cn?'国服':'国际服')+'</span>'+
      '<span class="'+(pc?'pc':'android')+'">'+platform+'<span>'+(pc?'PC':'安卓')+'</span></span>'+
      (pack?'<span class="pack" data-count="'+row.cards.length+'">'+layers+'整合包 ×'+row.cards.length+'</span>':'<span class="mod">MOD</span>')+'</span>';
  }
  const emptyArt = '<span class="blank">'+glyph('M5 5h12v16H5zM9 2h11v16M8 13l3-4 3 4-3 4z')+'暂无预览图</span>';

  const filterIcon=glyph('M3 7h4m4 0h10M3 17h10m4 0h4M11 7a2 2 0 1 1-4 0 2 2 0 1 1 4 0ZM17 17a2 2 0 1 1-4 0 2 2 0 1 1 4 0Z');
  const refreshIcon=glyph('M20 10a8 8 0 1 0-1 6M20 4v6h-6');
  const arrowRight=glyph('M4 12h16m-6-6 6 6-6 6');
  const stamp=row=>'<span class="source">'+(row.platform==='pc'?glyph('M3 4h18v12H3zM12 16v4M8 20h8'):glyph('M6 2.5h12v19H6ZM11 18h2'))+origin(row)+'</span>';
  const toolbar=()=>'<div class="mast"><div class="wrap"><button class="back">‹ 返回</button><b>影之工坊</b><small>SHADOWVERSE ATELIER</small><span class="region" hidden></span></div></div>';
  // Bundled with both clients. Reading these documents must never contact the workshop.
  const policyVersion='1.3.1';
  const policyContact=`
    <section class="notice-contact"><h2>反馈与权利请求</h2>
      <p>如需查询、更正或删除个人信息，撤回同意，或反馈侵权和审核问题，请在 QQ 反馈交流群 1107761091 中<strong>私聊管理员</strong>。请勿在群里公开账号、邮箱或其他个人信息，任何时候都不要提供密码和验证码。</p>
    </section>`;
  const overseasNotice=`
    <section><h2>境外处理与服务提供方</h2>
      <p>正式服部署在<strong>日本横滨</strong>。使用在线功能时，账号资料、登录及验证请求、你提交的作品和互动记录会传到境外处理。服务器管理员在维护或恢复数据时可能接触这些信息。</p>
      <p>Cloudflare 提供网络接入与转发，会处理 IP 地址及请求内容。腾讯云 SES 接收邮箱地址和验证邮件内容，用于发送注册或找回密码的验证码。</p>
      <p>如不同意境外处理，请取消注册，仍可使用本地模组功能。已注册用户可退出登录，或在账号设置中注销账号，撤回同意也可联系管理员。</p>
    </section>`;
  const policies={
    terms:{title:'用户协议',body:`
      <p>影之工坊是独立开发的非官方工具。卡牌创意工坊提供模组投稿、下载和交流功能，供个人学习和非商业交流使用。</p>
      <section><h2>账号与安全</h2>
        <p>请使用本人可接收验证码的邮箱注册，妥善保管密码和登录设备。发现异常请及时修改密码或通过绑定邮箱找回账号。</p>
      </section>
      <section><h2>投稿和使用作品</h2>
        <p>请仅投稿有权分享的内容。作品权利归原权利人。投稿即同意工坊为审核、存储、生成预览、展示和提供下载而处理作品。下载他人作品后，请尊重作者的许可范围。</p>
        <p>请勿冒名、侵权、刷量、骚扰、发布广告、恶意文件或违法违规内容。投稿经审核通过后展示。管理员可退回或下架违规作品、处理评论或限制账号。你可以举报违规内容，也可以对审核结果提出异议。</p>
      </section>
      <section><h2>模组风险与停用</h2>
        <p>游戏更新可能使模组失效。修改资源可能导致游戏异常、数据丢失或游戏账号受限，请先备份并遵守游戏规则。可随时退出登录或在账号设置中注销工坊账号。</p>
      </section>`+policyContact},
    privacy:{title:'用户隐私政策',body:`
      <p>本政策说明影之工坊如何处理创意工坊账号和在线内容。仅在本地编辑、管理模组无需注册工坊账号。</p>
      <section><h2>注册与登录</h2>
        <p>我们使用用户名、密码和邮箱验证身份、提供登录及找回密码功能。账号库保存密码的加盐哈希和邮箱摘要。设备保存登录凭据，服务器保存会话摘要，用于保持登录状态。</p>
        <p>为防止滥用，我们使用 IP 地址和请求记录限制频率，并记录注册时同意的政策版本、时间和境外处理选择。</p>
      </section>
      <section><h2>个人主页与作品</h2>
        <p>昵称、你选择的头像与签名、审核通过的投稿及评论可被其他用户看到。投稿时会上传所选模组、预览和作品说明，请勿夹带个人信息。</p>
        <p>工坊记录收藏、点赞和下载计数，用于显示互动和统计。举报、审核及管理记录用于处理违规和申诉。</p>
        <p>关注作者后，工坊会保存关注关系，在「已关注」中展示对方的公开作品。主页会显示关注数和粉丝数，只有本人可查看自己的名单。对方会在粉丝列表看到你。可在对方主页或自己的关注列表取消关注，注销账号时会清除与该账号有关的关注关系。</p>
      </section>`+overseasNotice+`
      <section><h2>管理与保留</h2>
        <p>在个人主页可修改资料，账号设置中可修改密码、退出登录或自助注销。我们在提供服务期间保留必要的账号信息。注销后会删除账号资料、解除邮箱绑定、终止各设备登录、下架作品并清理评论正文与互动。</p>
        <p>必要的审核记录和保留他人回复所需的匿名结构可能继续存在。注销不会同步清除管理员手工保存的灾备副本。如需核实或申请清理，请私聊管理员。注销也不会删除本机模组、备份或他人已下载的副本。</p>
      </section>`+policyContact},
    overseas:{title:'境外处理告知',body:overseasNotice+policyContact}
  };
  const entryNotice = () => `
      <header><h1>卡牌创意工坊使用须知</h1></header>
      <div class="notice-body" tabindex="0" role="region" aria-label="使用须知正文">
        <p>欢迎来到卡牌创意工坊！这里是供玩家自由创作、分享模组与交流创意的社区。为了维护良好的创作环境，请在使用前仔细阅读以下内容。</p>
        <section class="notice-rules">
          <h2>一、投稿规范</h2>
          <ul>
            <li>禁止上传含有<strong>色情低俗、暴力血腥、政治敏感、歧视侮辱</strong>等不当内容的作品。</li>
            <li>禁止发布<strong>广告引流、商业推广</strong>及其他与模组无关的内容。</li>
            <li>请尊重原创作者，禁止未经授权转载、盗用他人作品或冒充原创。</li>
            <li>禁止上传恶意文件、损坏的模组以及与标题、预览内容严重不符的作品。</li>
            <li>禁止恶意刷取下载量、红心数或重复投稿。</li>
          </ul>
        </section>
        <section>
          <h2>二、审核机制</h2>
          <p>所有投稿均需经过<strong>人工审核</strong>，审核通过后方可公开展示。</p>
          <p>被退回的作品可在<strong>「待审核」</strong>中查看具体原因，修改后重新提交。对于违反社区规范的作品，管理员有权进行退回或下架处理。</p>
        </section>
        <section>
          <h2>三、使用须知</h2>
          <ul>
            <li>在作者主页关注后，可在「已关注」查看其公开作品。在自己的主页点关注数或粉丝数即可查看名单，也可以从关注列表取消关注。</li>
            <li>下载的模组会自动尝试适配当前平台及区服，部分资源可能存在兼容性问题。</li>
            <li>请在使用模组前<strong>妥善备份原始游戏资源</strong>。</li>
            <li>游戏版本更新可能导致部分模组失效，请及时检查模组的适用性。</li>
          </ul>
        </section>
        <section class="notice-disclaimer">
          <h2>四、免责声明</h2>
          <p><strong>影之工坊为个人独立开发的非官方第三方工具，与游戏官方及其运营商不存在任何隶属、合作或授权关系。</strong></p>
          <ol>
            <li>创意工坊中的作品由用户自行制作并上传，作品内容及观点仅代表投稿者个人，不代表影之工坊及开发者的立场。</li>
            <li>投稿者应确保其上传的内容拥有合法的使用及传播权限，并对自身的投稿行为承担相应责任。</li>
            <li>修改游戏本地资源可能存在<strong>游戏异常、数据丢失、账号处罚或封禁</strong>等风险。请自行了解游戏官方相关规定，谨慎决定是否使用。</li>
            <li>在法律允许的范围内，因用户自行修改游戏资源、使用第三方模组、操作不当或违反游戏相关规定所产生的损失，由用户自行承担。</li>
            <li>本工具仅供个人学习与非商业交流使用，禁止利用本工具及平台作品从事违法违规或未经授权的商业活动。</li>
          </ol>
        </section>
        <section class="notice-contact">
          <h2>五、侵权与反馈</h2>
          <p>如发现违规内容或认为某项作品侵犯了您的合法权益，请联系开发者并提供相关证明，核实后将及时处理。</p>
          <p><strong>QQ 反馈交流群　1107761091</strong></p>
        </section>
        <p class="notice-consent">点击「我已阅读并同意」即表示您已阅读并理解上述内容，知悉相关风险并自愿使用创意工坊。</p>
      </div>
      <footer>
        <button type="button" class="notice-exit">退出创意工坊</button>
        <button type="button" class="primary notice-accept">我已阅读并同意</button>
      </footer>`;
  const fan='<div class="fan" aria-hidden="true">'+[1,2,3].map(()=>'<i><svg viewBox="0 0 130 180" fill="none" stroke="currentColor"><rect x="6" y="6" width="118" height="168" rx="6"/><path d="M6 45 65 7l59 38v90l-59 38-59-38zM65 28l44 62-44 62-44-62z"/><circle cx="65" cy="90" r="38"/><path fill="currentColor" d="M65 39Q69 85 97 90 69 95 65 141 61 95 33 90 61 85 65 39Z"/></svg></i>').join('')+'</div>';
  const facetsCount=obj=>Object.values(obj).reduce((n,v)=>n+v.length,0);
  const cardIds=c=>Array.from(new Set([String(c.id),...(c.catalogIds||[]).map(String)])).filter(s=>/^\d{8}$/.test(s));
  const cardValues=c=>({
    cost:[Math.min(8,Number(c.cost))],type:[c.typ==null?Number(c.type)-1:({1:0,4:1,2:2,3:2})[c.typ]],
    job:[Number(c.job)],rar:[Number(c.rar??c.rarity)-1],pack:c.catalogPacks||c.packs||[c.pack],
    alternate:[!!(c.hasVariants||c.alternate)]
  });
  function accepts(c,criteria,modified){
    if(!facetsCount(criteria))return true;
    const values=cardValues(c);
    if(criteria.status?.length)values.status=[cardIds(c).some(id=>modified?.has(id))?0:1];
    return Object.entries(criteria).every(([k,v])=>!v.length||v.some(i=>values[k]?.includes(i)));
  }
  const COVER_WIDTH=848,COVER_HEIGHT=1024;
  function encodeCover(canvas,avatar=false){
    for(const quality of [.89,.8,.68,.54,.4]){
      const data=canvas.toDataURL('image/jpeg',quality);
      if(data.startsWith('data:image/jpeg;base64,')&&data.length<=(avatar?49152:800000))return data;
    }
    throw Error(avatar?'头像过大，请重新裁切':'封面过大，请缩小图片后重试');
  }
  async function coverData(url) {
    if (!url) return '';
    const img = new Image();
    if (window.mobileMods) img.crossOrigin='anonymous';
    img.src = url;
    await img.decode();
    const canvas = document.createElement('canvas');
    const ratio = Math.min(1, 900 / Math.max(img.naturalWidth, img.naturalHeight));
    canvas.height = Math.max(1,Math.round(img.naturalHeight*ratio));
    canvas.width = Math.max(1,Math.round((img.naturalWidth === img.naturalHeight ? COVER_WIDTH/COVER_HEIGHT : img.naturalWidth/img.naturalHeight)*canvas.height));
    canvas.getContext('2d').drawImage(img,0,0,canvas.width,canvas.height);
    return encodeCover(canvas);
  }

  // The ledger stamps each imported component. The minimum version of a work
  // alone cannot tell us which parts of a partially updated bundle are old.
  function updatePlan(record,latest,incomplete){
    const {cards,modVersion,partVersions,partBaseline=1,partMatches={}}=latest;
    if(!record||!Number.isSafeInteger(modVersion)||modVersion<1||!Array.isArray(cards))
      throw Error('作品更新信息无效，请重新检查。');
    // Missing or inconsistent deltas must never turn into a full update.
    // Keep new downloads and other installed works usable on older servers.
    function unavailable(){incomplete.add(latest.id);return null}
    if(!Array.isArray(partVersions)&&record.modVersion>=modVersion)return null;
    if(!Array.isArray(partVersions)||partVersions.length!==cards.length||
       !Number.isSafeInteger(partBaseline)||partBaseline<1||partBaseline>modVersion||
       !partMatches||typeof partMatches!=='object'||Array.isArray(partMatches))return unavailable();
    const selection={},owners=new Set(),unknown={},seen=new Set();
    let fromVersion=modVersion;
    for(const [i,card] of cards.entries()){
      const key=String(card.cardId),prior=record.selection?.[key],stamps=partVersions[i];
      if(seen.has(key)||!Array.isArray(card.changes)||!Array.isArray(stamps)||
         stamps.length!==card.changes.length||new Set(card.changes).size!==stamps.length)
        return unavailable();
      seen.add(key);
      if(!Array.isArray(prior))continue;
      const changed=[];
      for(const [j,part] of card.changes.entries()){
        if(!prior.includes(part))continue;
        const version=record.versions?.[key]?.[part]??record.modVersion;
        if(!Number.isSafeInteger(version)||version<1)throw Error('安装记录异常，请检查本地模组。');
        const last=stamps[j],matches=partMatches[i+'.'+j]??[];
        if(!Number.isSafeInteger(last)||last<partBaseline||last>modVersion||
           !Array.isArray(matches)||matches.some(r=>!Array.isArray(r)||r.length!==2||
             !r.every(Number.isSafeInteger)||r[0]<partBaseline||r[0]>r[1]||r[1]>=last))
          return unavailable();
        if(version>=last||matches.some(([lo,hi])=>lo<=version&&version<=hi))continue;
        if(version<partBaseline)(unknown[key]??=[]).push(part);
        changed.push(part);
        fromVersion=Math.min(fromVersion,version);
      }
      if(!changed.length)continue;
      // Android represents this name pair as one edit. Never implicitly add
      // a previously uninstalled edit when a later release exposes both.
      if(window.mobileMods&&key==='10734120'&&changed.some(isName)&&card.changes.filter(isName).length===2){
        if(!card.changes.filter(isName).every(p=>prior.includes(p)))return unavailable();
        for(const p of card.changes.filter(isName))if(!changed.includes(p))changed.push(p);
      }
      selection[key]=changed;
      owners.add(String(record.owners?.[key]??key));
    }
    if(!owners.size)return null;
    return {...latest,selection,unknown,versions:record.versions,fromVersion,cardIds:[...owners]};
  }
  function isName(part){return part==='卡名'||part==='召唤物'}
  // Compare the destination's edited parts, never the artwork name, download
  // history or version number. The two inbox formats use different labels.
  function conflictIndex(items){
    if(!Array.isArray(items))throw Error('无法读取本机模组，请刷新后重试。');
    const index=new Map();
    const part=(group,id,label)=>{
      if(group==='stages')return '背景';
      if(group==='leaders')return '主战者';
      if(group==='homes')return ['主界面','主界面待恢复'].includes(label)?'主界面画面':label;
      if(label==='取景')return '战场取景';
      if(label==='卡图')return '卡面';
      if(label==='纹章'||label==='信仰')return '纹章与信仰';
      if(window.mobileMods&&id==='10734120'&&isName(label))return '卡名';
      return label;
    };
    for(const item of items){
      const {group}=item,id=String(item.id);
      const key=group+'-'+id;
      let local=index.get(key);
      if(!local){
        local={id,blocked:false,parts:new Set(),name:''};
        index.set(key,local);
      }
      // Only native owner aliases are safe here. Catalogue search aliases
      // include other cards that merely share a picture.
      for(const alias of item.aliasIds||[])index.set(group+'-'+alias,local);
      if(item.enabled===false||item.conflict||item.damaged)local.blocked=true;
      else{
        local.name=item.name||'';
        for(const tag of item.tags||[])local.parts.add(part(group,id,tag));
      }
    }
    return function check(item,ownerId){
      // A single workshop entry has both a publication id and a cardId.
      const group=item.group||'cards',id=ownerId??item.ownerId??item.cardId??item.id;
      const local=index.get(group+'-'+id);
      const conflicts=local?[...new Set(item.tags)].filter(tag=>local.parts.has(part(group,local.id,tag))):[];
      return {blocked:!!local?.blocked,conflicts,localName:local?.name||''};
    };
  }
  async function scanVersions(send,current){
    const {items}=await send('installed');
    const installed=new Map(items.map(item=>[item.id,item]));
    const ids=[...installed.keys()],available=new Map(),incomplete=new Set();
    for(let i=0;i<ids.length;i+=50){
      if(!current())throw Error('检查已取消');
      const batch=ids.slice(i,i+50);
      const response=await send('updates',{ids:batch});
      for(const latest of response.items){
        if(!batch.includes(latest.id))throw Error('作品编号不匹配，请重新检查。');
        const plan=updatePlan(installed.get(latest.id),latest,incomplete);
        if(plan)available.set(latest.id,plan);
      }
    }
    if(!current())throw Error('检查已取消');
    return {installed,available,incomplete};
  }
  // Keep only a short-lived snapshot for the current local shelf. The workshop
  // checks again with its authenticated session before opening an update.
  let shelfScan;
  function invalidateUpdates(){shelfScan=null}
  function checkUpdates(server,force=false){
    if(!force&&shelfScan&&shelfScan.server===server&&Date.now()<shelfScan.expires)return shelfScan.job;
    const slot=shelfScan={server,expires:Infinity};
    slot.job=(async()=>{
      const info=await nativeCall('info');
      if(server&&server!==info.server)throw Error('区服已切换，请刷新模组管理器。');
      const state=await scanVersions(nativeCall,()=>slot===shelfScan);
      slot.expires=Date.now()+60000;
      return state;
    })().catch(err=>{
      if(shelfScan===slot)invalidateUpdates();
      throw err;
    });
    return slot.job;
  }
  function open(loadLocal,onClose,library,updateId) {
    if (active) return;
    const getLocal=force=>loadLocal(force,()=>call('inventory'));
    const dialog = document.createElement('dialog');
    dialog.id='card-workshop';
    dialog.setAttribute('aria-label','卡牌创意工坊');
    const panel = document.createElement('div');
    panel.toggleAttribute('data-mobile',!!window.mobileMods);
    dialog.append(panel);
    const ui = panel.attachShadow({mode:'open'});
    ui.innerHTML = '<link rel="stylesheet" href="workshop.css">'+
      '<div class="shell" data-page="login">'+toolbar()+'<main tabindex="-1"></main></div>';
    const $ = selector => ui.querySelector(selector);
    const main = $('main'), shell = $('.shell');
    const stylesReady=new Promise(resolve=>{
      const link=$('link');
      link.onload=()=>resolve(true);
      link.onerror=()=>resolve(false);
    });
    const reduced=matchMedia('(prefers-reduced-motion: reduce)');
    const scrolling=new Map();
    function fitCaption(box){
      const text=box.firstElementChild;
      const travel=text.offsetWidth-box.clientWidth;
      const old=scrolling.get(text);
      if(old?.travel===travel&&!reduced.matches)return;
      old?.animation.cancel();
      scrolling.delete(text);
      if(travel<=0||!box.clientWidth||reduced.matches||!text.animate)return;
      // Each end rests for 1.3 seconds, regardless of the title length.
      const duration=Math.max(1200,travel/32*1000)+1300;
      const rest=650/duration;
      const start={transform:'translateX(0)'},end={transform:'translateX(-'+travel+'px)'};
      const animation=text.animate([start,{...start,offset:rest},{...end,offset:1-rest},end],
        {duration,delay:650,iterations:Infinity,direction:'alternate',easing:'linear'});
      scrolling.set(text,{animation,travel});
    }
    const captionSizes=new ResizeObserver(entries=>{
      const boxes=new Set(entries.map(({target})=>target.closest('.caption')));
      for(const box of boxes)if(box?.isConnected)fitCaption(box);
    });
    const refitCaptions=()=>main.querySelectorAll('.caption').forEach(fitCaption);
    reduced.addEventListener?.('change',refitCaptions);
    function stopCaptions(){
      captionSizes.disconnect();
      for(const {animation} of scrolling.values())animation.cancel();
      scrolling.clear();
    }
    const running=new Map();
    function motion(el,frames,duration=310,delay=0,easing='cubic-bezier(.2,.82,.25,1)'){
      if(!el?.animate||reduced.matches)return;
      running.get(el)?.cancel();
      const anim=el.animate(frames,{duration,delay,easing,fill:'backwards'});
      running.set(el,anim);
      anim.onfinish=anim.oncancel=()=>{if(running.get(el)===anim)running.delete(el)};
      return anim;
    }
    function stopMotion(){
      for(const anim of running.values())anim.cancel();
      running.clear();
    }
    reduced.addEventListener?.('change',stopMotion);
    function enter(el,x,y,delay=0){
      motion(el,[{opacity:.34,transform:'translate('+x+'px,'+y+'px)'},{opacity:1,transform:'none'}],320,delay);
    }
    let info, busy=false, token=0, view='', local=[], listTop=0, localTop=0, data, keyword='';
    let selectedFilters={}, localFilters={}, catalog=[], byId=new Map(), drawerClose, searchJob, closeZoom;
    const filters={q:'',platform:'',server:'',scope:'',page:1};
    let workKind='',updateGroup=0;
    let requestedWork=typeof updateId==='string'?updateId:'';
    const enterUpdates=!!updateId;
    const sorting={sort:'published',order:'desc'};
    try{
      const saved=JSON.parse(localStorage.getItem('atelier-workshop-sort'));
      if(sortFields.some(([key])=>key===saved?.sort)&&['asc','desc'].includes(saved.order)){
        sorting.sort=saved.sort;sorting.order=saved.order;
      }
    }catch{}
    const heartRequests=new Set();
    let installed=new Map(), available=new Map(), incomplete=new Set(), updateCheck=null, checkGeneration=0;
    let paintDetail;
    function refreshVersions(force=false){
      if(!force&&updateCheck)return updateCheck;
      const generation=++checkGeneration;
      const current=()=>generation===checkGeneration&&dialog.open;
      updateCheck=scanVersions(call,current).then(result=>{
        if(!current())return;
        installed=result.installed;
        available=result.available;
        incomplete=result.incomplete;
        const badge=$('.update-count');
        if(badge)badge.textContent=available.size?countLabel(available.size):'';
        for(const el of main.querySelectorAll('[data-new-version]'))
          el.hidden=!available.has(el.dataset.newVersion);
        paintDetail?.();
      });
      updateCheck.catch(()=>{if(current())updateCheck=null});
      return updateCheck;
    }
    let account,accountBack,accountExpired,identityVersion=0,authorPage=null;
    let myProfile=null,profileEditor=null,firstPage=null,followTask=null;
    let operations,receivedAt,operationsTimer;
    const expandedNotices=new Set();
    const submissionStatus='<div id="submission-status" role="status" hidden></div>';
    let noticeBox=null,noticeAccepted=false;
    let editing=null;
    const picked=new Set();
    let multi=false,draftPack=null,updatingBundle=null;
    const cache=new Map(),loads=new Map();
    let observer,stopVoice,inbox;
    // Keep the detail DOM and its selected artwork alive. The slot reuses the
    // regular inbox styles without replacing the page that opened the workshop.
    function showInbox(afterChange){
      if(busy||inbox)return;
      stopVoice?.(true);
      const root=document.createElement('section'),slot=document.createElement('slot');
      root.slot=slot.name='inbox';
      root.setAttribute('aria-label','待导入');
      inbox={root,slot,top:shell.scrollTop,focus:ui.activeElement,afterChange};
      main.hidden=true;
      shell.append(slot);
      panel.append(root);
      shell.scrollTop=0;
      $('.back').classList.add('ms-inbox-back');
      $('.back').focus({preventScroll:true});
      library.pendingMods(root);
    }
    function refreshInbox(changed=false){
      if(changed){
        library.imported();
        data=null;
        refreshVersions(true).catch(()=>{});
      }
      if(!inbox)return;
      inbox.changed=true;
      return library.pendingMods(inbox.root);
    }
    async function readCards(){
      const result=await library.catalog();
      if(result===catalog)return;
      catalog=result;
      byId=new Map();
      for(const c of catalog)if(!c.catalogHidden)for(const id of cardIds(c))byId.set(id,c);
    }
    function back(){
      if(noticeBox){closeNotice();dialog.close();return true}
      if(closeZoom){closeZoom();return true}
      if(profileEditor){profileEditor();return true}
      if(accountBack){accountBack();return true}
      if(busy)return true;
      if(inbox){
        if(library.inboxBusy())return true;
        const previous=inbox;
        inbox=null;
        previous.slot.remove();previous.root.remove();
        $('.back').classList.remove('ms-inbox-back');
        main.hidden=false;
        if(previous.changed)previous.afterChange();
        shell.scrollTop=previous.top;
        (previous.focus||$('.get'))?.focus({preventScroll:true});
        return true;
      }
      if(drawerClose){drawerClose();return true}
      if(view==='choose'&&updatingBundle){
        const previous=updatingBundle;
        updatingBundle=null;
        detail(previous);
      }
      else if(view==='detail'||view==='choose')showList(true);
      else if(view==='compose'){
        if(updatingBundle||!editing)choose(true);
        else if(editing.fromList)showList(true);
        else detail(editing.row);
      }
      else if(view==='relations')leaveRelations();
      else if(view==='list'&&authorPage)leaveAuthor();
      else dialog.close();
      return true;
    }
    dialog.oncancel=e=>{e.preventDefault();back()};
    // Chromium may send a non-cancelable second dialog cancel on consecutive Esc presses.
    dialog.onkeydown=e=>{
      if(e.key!=='Escape'||e.defaultPrevented||e.isComposing)return;
      const target=e.composedPath()[0];
      if(target?.matches?.('select,input[type=search]')&&!accountBack)return;
      e.preventDefault();
      if(!e.repeat)back();
    };
    $('.back').onclick=back;
    // Keep the user's wallpaper without allowing the underlying page to show through.
    function wallpaper(){
      const layer=document.getElementById('workshop-wallpaper')?.firstElementChild;
      shell.classList.toggle('wall',!!layer);
      if(layer){
        if(!$('.wallpaper'))shell.insertAdjacentHTML('afterbegin','<div class="wallpaper"></div>');
        $('.wallpaper').style.cssText=layer.style.cssText;
      }
    }
    wallpaper();
    const watch=new MutationObserver(wallpaper);
    watch.observe(document.documentElement,{attributes:true,attributeFilter:['class']});
    document.body.append(dialog);
    dialog.showModal();
    active={back,refreshInbox};
    let presenceTimer, sending=false, reported=false, leaving=false;
    const visible=()=>!!account && dialog.open && !document.hidden && !leaving;
    async function presence(){
      clearTimeout(presenceTimer);
      const on=visible();
      if(sending||(!on&&!reported))return;
      sending=true;
      reported=on;
      try{await nativeCall('account',{op:'presence',state:on?'1':'0'})}
      catch{/* Offline clients age out. Never interrupt a workshop action. */}
      finally{
        sending=false;
        if(visible()!==on)presence();
        else if(on)presenceTimer=setTimeout(presence,25000);
      }
    }
    document.addEventListener('visibilitychange',presence);
    dialog.onclose=()=>{
      leaving=true;
      document.removeEventListener('visibilitychange',presence);
      presence();
      clearTimeout(operationsTimer);
      closeNotice();
      stopVoice?.();
      reduced.removeEventListener?.('change',stopMotion);
      reduced.removeEventListener?.('change',refitCaptions);
      stopCaptions();
      stopMotion();
      closeZoom?.();clearTimeout(searchJob);watch.disconnect();checkGeneration++;token++;observer?.disconnect();cache.clear();dialog.remove();
      active=null;
      onClose?.();
    };
    function page(kind,html){
      paintDetail=null;
      stopVoice?.();
      closeZoom?.();drawerClose?.();clearTimeout(searchJob);
      const depth={login:0,list:0,relations:1,choose:1,detail:1,compose:2};
      const travel=shell.clientWidth<600?10:20;
      const dx=!view?0:depth[kind]>depth[view]?travel:-travel*.8;
      const changed=view!==kind;
      stopMotion();
      view=kind;
      shell.dataset.page=kind;
      main.className='wrap';main.onkeydown=null;
      observer?.disconnect();
      stopCaptions();
      main.innerHTML=html;
      shell.scrollTop=0;
      if(changed){
        enter($('.crumb,.heading'),dx,5);
        enter($('.tools,.picker'),dx,7,22);
        enter($('.viewer'),dx,8,12);
        enter($('.split>.panel,.split>.detail-side'),dx,10,40);
      }
      return ++token;
    }
    async function identify(){
      if(!info)info=await call('info');
      const badge=$('.region');
      badge.textContent=info.server==='cn'?'国服模式':'国际服模式';
      badge.hidden=false;
    }
    function problem(err) {
      const message = String(err?.message || '暂时无法完成操作');
      return /failed to fetch|couldn.t connect|connection refused|failed to connect|could not connect|connect timed out|ECONNREFUSED/i.test(message) ?
        '暂时无法连接卡牌创意工坊，请确认服务已启动。' : message;
    }
    // Use the list's server clock even if the device's time is off. Cached pages
    // must not restart the timer or reverse an earlier status refresh.
    function serverTime(){
      return operations?.now?operations.now+Math.max(0,(Date.now()-receivedAt)/1000):Date.now()/1000;
    }
    function paused(){
      return operations?.submissionsOpen===false&&(!operations.resumeAt||operations.resumeAt>serverTime());
    }
    function setOperations(value){
      // Earlier servers have no operations field. A successful list still enables publishing.
      if(operations?.revision!==value?.revision)expandedNotices.clear();
      operations=value||{};
      receivedAt=Date.now();
      paintOperations();
    }
    function syncSubmissionButtons(){
      const locked=!operations||paused();
      for(const button of main.querySelectorAll('[data-submission]')){
        button.disabled=locked||busy;
        if(locked)button.setAttribute('aria-describedby','submission-status');
        else button.removeAttribute('aria-describedby');
      }
    }
    async function refreshOperations(){
      const id=token;
      const button=$('.check-submissions');
      if(!button||button.disabled)return;
      button.disabled=true;
      button.textContent='刷新中…';
      try{
        const result=await call('list',{page:1,cardIds:[]});
        if(dialog.open&&id===token&&button.isConnected)setOperations(result.operations);
      }catch{
        if(button.isConnected){button.textContent='刷新失败，重试';button.disabled=false}
      }
    }
    function paintOperations(){
      clearTimeout(operationsTimer);
      syncSubmissionButtons();
      const gate=$('#submission-status'),board=$('.workshop-news');
      const now=serverTime(),closed=paused();
      let next=closed&&operations.resumeAt?operations.resumeAt:Infinity;
      if(gate){
        gate.hidden=!closed;
        if(closed){
          const resume=operations.resumeAt?'预计 '+new Date(operations.resumeAt*1000).toLocaleString('zh-CN')+' 恢复':'恢复时间待定';
          gate.innerHTML='<div><strong>暂停投稿</strong><span>'+safe(resume)+'</span>'+
            (operations.reason?'<p>'+safe(operations.reason)+'</p>':'')+'</div>'+
            '<button type="button" class="check-submissions">刷新状态</button>';
          gate.querySelector('button').onclick=refreshOperations;
        }else gate.replaceChildren();
      }
      if(board){
        const news=Array.isArray(operations?.announcements)?operations.announcements:[];
        const visible=news.filter(item=>{
          if(!item?.enabled||!item.title||item.endAt&&item.endAt<=now)return false;
          if(item.startAt>now){next=Math.min(next,item.startAt);return false}
          if(item.endAt)next=Math.min(next,item.endAt);
          return true;
        });
        board.hidden=!visible.length;
        board.innerHTML=visible.map(item=>{
          const level=['important','maintenance'].includes(item.level)?item.level:'info';
          const label={info:'公告',important:'重要',maintenance:'维护'}[level];
          return '<details class="news-item '+level+'"'+(expandedNotices.has(item.id)?' open':'')+'>'+
            '<summary><b>'+label+'</b><span><strong>'+safe(item.title)+'</strong>'+
            '<span aria-hidden="true">'+safe(item.text)+'</span></span></summary>'+
            '<p>'+safe(item.text)+'</p></details>';
        }).join('');
        for(const [index,element] of [...board.children].entries()){
          const key=visible[index].id;
          element.ontoggle=()=>{
            if(!element.isConnected)return;
            if(element.open)expandedNotices.add(key);else expandedNotices.delete(key);
          };
        }
      }
      if(Number.isFinite(next))operationsTimer=setTimeout(paintOperations,Math.min(2147483647,Math.ceil((next-now)*1000)+10));
    }
    function closeNotice(){
      noticeBox?.close();
      noticeBox?.remove();
      noticeBox=null;
    }
    async function showEntryNotice(current){
      // Only wait for finite entrance animations, never the looping title marquees.
      await Promise.allSettled(Array.from(running.values(),anim=>anim.finished));
      if(!await stylesReady)throw Error('创意工坊样式加载失败，请重新进入。');
      // Give the completed list a visible paint even with motion disabled.
      let painted=false;
      while(current()&&dialog.open&&account&&view==='list'&&!noticeAccepted&&!noticeBox){
        await new Promise(resolve=>requestAnimationFrame(resolve));
        const visible=!document.hidden&&shell.clientHeight>0&&main.clientHeight>0;
        if(visible&&painted)break;
        painted=visible;
      }
      if(!current()||!dialog.open||!account||view!=='list'||noticeAccepted||noticeBox)return;
      noticeBox=document.createElement('dialog');
      noticeBox.className='workshop-notice workshop-document';
      noticeBox.setAttribute('aria-label','卡牌创意工坊使用须知');
      noticeBox.innerHTML=entryNotice();
      ui.append(noticeBox);
      noticeBox.oncancel=e=>{e.preventDefault();e.stopPropagation();back()};
      $('.notice-exit').onclick=back;
      $('.notice-accept').onclick=()=>{
        noticeAccepted=true;
        closeNotice();
        main.inert=false;
        main.focus({preventScroll:true});
        if(requestedWork&&current()){
          const row=data?.items.find(item=>item.id===requestedWork);
          requestedWork='';
          // A targeted result is not a complete page. Back must fetch all updates.
          if(row&&available.has(row.id)){
            data=null;
            detail(row,'',true);
          }
        }
      };
      noticeBox.showModal();
      $('.notice-body').focus({preventScroll:true});
    }
    function lockWorkshop(){
      closeNotice();
      clearTimeout(operationsTimer);operations=null;expandedNotices.clear();
      firstPage=null;publicTiles.clear();originals.clear();
      profileEditor?.(true);
      setAccount(null,true);
      authorPage=editing=updatingBundle=null;
      selectedFilters={};workKind='';
      Object.assign(filters,{q:'',platform:'',server:'',scope:'',page:1});
      if(inbox){
        inbox.slot.remove();inbox.root.remove();inbox=null;
        main.hidden=false;$('.back').classList.remove('ms-inbox-back');
      }
      page('login','');
    }
    function expireSession(){
      lockWorkshop();
      if(accountExpired)accountExpired();
      else openAccount('登录已过期，请重新登录');
    }
    function startWorkshop(){
      if(enterUpdates){
        firstPage=null;
        filters.scope='updates';
      }
      showList();
    }
    async function call(action,params,onProgress){
      const protectedAction=action!=='account'||['profile','saveProfile','deleteAccount','follow','relations'].includes(params?.op);
      if(protectedAction&&!account)throw Error('请先登录工坊账号');
      const owner=identityVersion;
      try{
        const result=await nativeCall(action,params,onProgress);
        if(protectedAction&&owner!==identityVersion)throw Error('登录状态已变化');
        return result;
      }catch(err){
        if(protectedAction&&owner===identityVersion&&dialog.open&&problem(err).includes('登录已过期')){
          expireSession();
        }
        throw err;
      }
    }
    function paintAccount(){
      const button=$('.account-entry');
      if(!button)return;
      const label=account?'我的主页，'+account.nickname:'登录工坊账号';
      button.title=label;
      button.setAttribute('aria-label',label);
      button.classList.toggle('signed',!!account);
      button.innerHTML=(account?portrait(myProfile||account):accountIcon)+'<span>'+safe(account?.nickname||'登录')+'</span>';
    }
    function setAccount(value,force=false){
      const next=value?.username?{username:value.username,nickname:value.nickname}:null;
      const changed=force||account?.username!==next?.username||account?.nickname!==next?.nickname;
      account=next;
      if(changed){
        presence();
        myProfile=null;
        followTask=null;
        identityVersion++;
        invalidateUpdates();checkGeneration++;updateCheck=null;installed=new Map();available=new Map();incomplete=new Set();
        data=null;cache.clear();loads.clear();heartRequests.clear();
        draftPack=null;picked.clear();listTop=0;
      }
      paintAccount();
      return changed;
    }
    function openAccount(reason=''){
      if((busy&&account)||accountBack)return;
      const box=document.createElement('dialog');
      box.className='account-box';
      box.setAttribute('aria-labelledby','account-title');
      ui.append(box);
      const find=selector=>box.querySelector(selector);
      const titles={status:'工坊账号',profile:'我的账号',login:'登录工坊账号',register:'注册工坊账号',deleteAccount:'注销工坊账号',
        password:'修改密码',nickname:'修改昵称',claim:'合并本机投稿与红心'};
      titles.checkResetCode='找回密码';
      titles.resetPassword='设置新密码';
      const submitLabels={login:'登录',register:'注册',password:'保存新密码',nickname:'保存昵称',claim:'确认合并',
        checkResetCode:'验证邮箱',resetPassword:'重置密码并登录',deleteAccount:'永久注销账号'};
      const action=(key,label,style='')=>'<button type="button" data-account="'+key+'" class="'+style+'">'+label+'</button>';
      const policyLink=key=>action(key,'《'+policies[key].title+'》','text policy-link');
      const policyLinks='<div class="policy-links">'+policyLink('terms')+policyLink('privacy')+'</div>';
      let policyBox=null;
      function closePolicy(){
        if(!policyBox)return;
        policyBox.close();policyBox.remove();policyBox=null;
      }
      function openPolicy(key){
        if(policyBox)return;
        const policy=policies[key];
        policyBox=document.createElement('dialog');
        policyBox.className='account-policy workshop-document';
        policyBox.setAttribute('aria-labelledby','policy-title');
        policyBox.innerHTML='<header><h1 id="policy-title">'+policy.title+'</h1><span>版本 '+policyVersion+'</span></header>'+
          '<div class="notice-body" role="region" aria-label="'+policy.title+'正文" tabindex="0">'+policy.body+'</div>'+
          '<footer><button class="primary" type="button">返回'+(step==='register'?'注册':step==='login'?'登录':'账号设置')+'</button></footer>';
        ui.append(policyBox);
        policyBox.oncancel=e=>{e.preventDefault();e.stopPropagation();closePolicy()};
        policyBox.querySelector('button').onclick=closePolicy;
        policyBox.showModal();
        policyBox.querySelector('.notice-body').focus({preventScroll:true});
      }
      const emailHint='请填写正确的邮箱地址';
      function validEmail(value){
        const [local,...parts]=value.split('@');
        if(value.length>254||parts.length!==1||!/^[a-zA-Z0-9_+%.-]{1,64}$/.test(local)||
          local.startsWith('.')||local.endsWith('.')||local.includes('..'))return false;
        const labels=parts[0].split('.');
        return labels.length>1&&labels.every(s=>/^[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?$/.test(s));
      }
      const field=(name,label,hint,type='text',value='',autocomplete='off')=>'<label>'+label+'<input name="'+name+'" type="'+type+
        '" autocomplete="'+autocomplete+'"'+(autocomplete==='username'?' inputmode="email"':'')+
        ' autocapitalize="none" spellcheck="false" required placeholder="'+hint+'" value="'+safe(value)+'"></label>';
      let step,working=false,works=0,hearts=0,captchaId='',countdown,challengeRequest=0,resendAt=0,sentTo='',requestId=0;
      let resetProof=null;
      const mailStep=mode=>mode==='register'||mode==='checkResetCode';
      function close(){
        closePolicy();
        clearInterval(countdown);challengeRequest++;requestId++;
        resetProof=null;
        accountBack=accountExpired=null;
        box.close();box.replaceChildren();box.remove();
        if(!account){dialog.close();return}
        if(view==='login')startWorkshop();
        $('.account-entry,.profile-settings')?.focus({preventScroll:true});
      }
      accountBack=()=>{
        if(policyBox){closePolicy();return}
        if(working)return;
        if(step==='register'||step==='checkResetCode')render('login');
        else if(step==='resetPassword')render('checkResetCode');
        else if(['claim','nickname','password','deleteAccount'].includes(step))render('profile');
        else close();
      };
      accountExpired=()=>{
        requestId++;
        working=false;
        render('login');
        message('登录已过期，请重新登录');
      };
      box.oncancel=e=>{e.preventDefault();e.stopPropagation();accountBack?.()};
      box.onclick=e=>{
        const target=e.target.closest('[data-account]');
        if(!target||working)return;
        const op=target.dataset.account;
        if(Object.prototype.hasOwnProperty.call(policies,op))openPolicy(op);
        else if(op==='close')close();
        else if(op==='back')accountBack();
        else if(op==='captcha')refreshCaptcha();
        else if(op==='sendCode')sendCode();
        else if(op==='logout'||op==='status')request(op);
        else render(op);
      };
      function content(mode){
        if(mode==='status')return '<p role="status">正在读取账号…</p>';
        if(mode==='profile'){
          return '<div class="account-id"><strong>'+safe(account.nickname)+'</strong><span>@'+safe(account.username)+'</span></div>'+
            '<div class="account-edit">'+action('nickname','修改昵称')+action('password','修改密码')+'</div>'+
            (works||hearts?'<div class="account-local">本机历史投稿 '+works+' 件 · 红心 '+hearts+' 个</div>'+
            action('claim','合并本机投稿与红心'):'')+
            policyLinks+'<div class="account-end">'+action('logout','退出登录')+action('deleteAccount','注销账号','text danger')+'</div>';
        }
        if(mode==='deleteAccount')return '<section class="delete-summary"><strong>永久注销 @'+safe(account.username)+'</strong>'+
          '<p>所有设备会退出登录。账号资料和邮箱绑定将删除，投稿会下架，评论正文、点赞、收藏及关注关系将清理。注销后无法恢复。</p></section>'+
          '<p>本机模组、备份和他人已下载的副本会保留。匿名回复结构、必要的审核记录和历史备份可能继续保留。</p>'+
          field('password','当前密码','输入密码验证身份','password','','current-password')+
          '<label class="account-check"><input type="checkbox" name="deleteConfirmed" required><span>我了解上述影响，确认永久注销这个账号</span></label>';
        if(mode==='claim')return '<p>将本机访客的全部投稿（已发布、待审核、已退回）和红心转入 <b>@'+
          safe(account.username)+'</b>，共 '+works+' 件投稿、'+hearts+' 个红心。</p>'+
          '<p>合并后，访客将无法再管理这些投稿，重复红心只算一次。</p>';
        let html='';
        if(mode==='checkResetCode')html+='<p>请使用注册时绑定的邮箱接收验证码。</p>';
        if(mode==='resetPassword')html+='<p>邮箱已验证。重置后，其他设备需要重新登录。</p>';
        if(mode==='login')html+=field('username','用户名或邮箱','请输入用户名或邮箱','text','','username');
        if(mode==='register')html+=field('username','用户名','4–24 位英文字母、数字或下划线');
        if(mode==='register'||mode==='nickname')html+=field('nickname','昵称','1–20 个字符','text',account?.nickname);
        if(mode==='register')html+='<section class="account-consent" aria-label="注册前请阅读并选择">'+
          '<div class="account-check"><input id="policy-agree" type="checkbox" required aria-labelledby="policy-label">'+
          '<span id="policy-label"><label for="policy-agree">我已阅读并同意</label>'+policyLink('terms')+'和'+policyLink('privacy')+'</span></div>'+
          '<div class="account-check"><input id="overseas-agree" type="checkbox" required aria-labelledby="overseas-label">'+
          '<span id="overseas-label"><label for="overseas-agree">我同意将账号与在线内容传至日本横滨处理。</label>'+policyLink('overseas')+'</span></div>'+
          '<span class="consent-note" role="alert"></span></section>';
        if(mailStep(mode))html+=field('email','邮箱',emailHint,'email',sentTo,'email')+
          '<div class="verification-row"><label>图形验证码<input name="captchaCode" autocomplete="off" maxlength="5" autocapitalize="characters" placeholder="不区分大小写"></label>'+
          '<button type="button" class="captcha" data-account="captcha" title="点击换一张" aria-label="更换图形验证码">换一张</button></div>'+
          '<div class="verification-row"><label>邮箱验证码<input name="emailCode" inputmode="numeric" autocomplete="one-time-code" maxlength="6" required placeholder="6 位数字"></label>'+
          action('sendCode','获取验证码','send-code')+'</div><span class="send-note" role="status"></span>'+
          '<span class="mail-hint">没收到邮件？请核对邮箱，并查看垃圾邮件或广告邮件。</span>';
        if(mode==='password'||mode==='login')html+=field('password',mode==='login'?'密码':'当前密码','请输入密码','password','','current-password');
        if(['register','password','resetPassword'].includes(mode)){
          html+=field(mode==='register'?'password':'newPassword',mode==='register'?'密码':'新密码','10–128 个字符','password','','new-password')+
            field('confirm','确认密码','请再次输入密码','password','','new-password');
        }
        return html;
      }
      function render(mode){
        closePolicy();
        clearInterval(countdown);challengeRequest++;captchaId='';
        if(mode!=='resetPassword')resetProof=null;
        if(mode==='login'){sentTo='';resendAt=0}
        step=mode;
        const submit=submitLabels[mode];
        const deleting=mode==='deleteAccount';
        const cancel=mode==='claim'||mode==='nickname'||mode==='password'||deleting;
        box.dataset.step=mode;
        box.innerHTML='<header><h2 tabindex="-1" id="account-title">'+titles[mode]+'</h2>'+
          '<button type="button" aria-label="关闭" data-account="close">'+glyph('M6 6l12 12M6 18 18 6')+'</button></header>'+
          '<form novalidate autocomplete="off">'+content(mode)+
          '<p class="account-message" role="alert"></p>'+
          (submit?'<div class="account-commit">'+(cancel?action('back','取消'):'')+'<button class="primary" type="submit">'+submit+'</button></div>':'')+
          (mode==='login'?'<div class="account-links">'+action('register','注册账号','text')+action('checkResetCode','忘记密码？','text')+'</div>'+policyLinks:
            mailStep(mode)?action('back','返回登录','text'):
            mode==='resetPassword'?action('back','返回邮箱验证','text'):'')+'</form>';
        find('form').onsubmit=submitForm;
        if(deleting){
          const update=()=>{find('[type=submit]').disabled=working||!find('[name=deleteConfirmed]').checked||!find('[name=password]').value};
          find('form').oninput=update;
          update();
        }
        if(!box.open)box.showModal();
        box.scrollTop=0;
        find('h2').focus({preventScroll:true});
        if(mode==='register')find('.account-consent').onchange=e=>{
          e.target.removeAttribute('aria-invalid');
          find('.consent-note').textContent='';
        };
        if(mailStep(mode)){
          refreshCaptcha();
          syncSend();
        }
      }
      function message(text){
        const note=find('.account-message');
        note.classList.remove('success');
        note.textContent=text;
        if(text)note.scrollIntoView({block:'nearest'});
      }
      function syncSend(){
        clearInterval(countdown);
        const button=find('.send-code');
        if(!button)return;
        const seconds=Math.ceil((resendAt-Date.now())/1000);
        button.disabled=working||seconds>0||!captchaId;
        button.textContent=seconds>0?seconds+' 秒后重发':sentTo?'重新发送':'获取验证码';
        if(seconds>0)countdown=setInterval(syncSend,1000);
      }
      async function refreshCaptcha(){
        const n=++challengeRequest;
        const button=find('.captcha');
        captchaId='';
        button.disabled=true;
        button.textContent='加载中…';
        syncSend();
        find('[name=captchaCode]').value='';
        try{
          const result=await call('account',{op:'captcha'});
          if(n!==challengeRequest||!box.open)return;
          if(!/^[a-f0-9]{32}$/.test(result?.captchaId)||!/^data:image\/png;base64,[a-zA-Z0-9+/]+=*$/.test(result?.captchaImage))
            throw Error('验证码加载失败');
          const image=new Image();
          image.alt='图形验证码，点击换一张';
          image.src=result.captchaImage;
          await image.decode();
          if(n!==challengeRequest||!box.open)return;
          button.replaceChildren(image);
          captchaId=result.captchaId;
        }catch(err){
          if(n!==challengeRequest||!box.open)return;
          button.textContent='点击重试';
          if(!find('.account-message').textContent)message(problem(err));
        }finally{
          if(n===challengeRequest&&box.open){button.disabled=working;syncSend()}
        }
      }
      function hasConsent(){
        if(step!=='register')return true;
        for(const [selector,hint] of [['#policy-agree','请先阅读并同意用户协议和用户隐私政策'],['#overseas-agree','请单独确认是否同意境外处理']]){
          const check=find(selector);
          if(!check.checked){
            check.setAttribute('aria-invalid','true');
            find('.consent-note').textContent=hint;
            check.focus();
            return false;
          }
        }
        return true;
      }
      async function sendCode(){
        if(working||!captchaId||Date.now()<resendAt)return;
        if(!hasConsent())return;
        const email=find('[name=email]'),code=find('[name=captchaCode]'),note=find('.send-note');
        if(!validEmail(email.value.trim())){message(emailHint);email.focus();return}
        if(!/^[a-z0-9]{5}$/i.test(code.value.trim())){message('请输入图片中的 5 位字符');code.focus();return}
        const target=email.value.trim();
        working=true;
        message('');
        note.textContent='正在发送…';
        const controls=box.querySelectorAll('input,button');
        for(const el of controls)el.disabled=true;
        try{
          const resetting=step==='checkResetCode';
          const result=await call('account',{op:resetting?'sendResetCode':'sendCode',email:target,captchaId,captchaCode:code.value.trim()});
          if(!box.open||!dialog.open)return;
          if(result?.sent!==true)throw Error('验证码未发送，请重试');
          sentTo=target;
          resendAt=Date.now()+1000*(result.retryAfter||60);
          note.textContent=resetting?'如果该邮箱已绑定工坊账号，你会收到一封邮件。验证码 10 分钟内有效。':'已发至 '+target+'，10 分钟内有效。';
          find('[name=emailCode]').value='';
        }catch(err){
          if(box.open){note.textContent='';message(problem(err))}
        }finally{
          working=false;
          if(box.open&&mailStep(step)){
            for(const el of controls)el.disabled=false;
            if(resendAt>Date.now())find('[name=emailCode]').focus();
            refreshCaptcha();
          }
        }
      }
      function submitForm(e){
        e.preventDefault();
        if(working||!submitLabels[step])return;
        const fields=e.currentTarget.elements;
        const values=Object.fromEntries(new FormData(e.currentTarget));
        const invalid=(key,text)=>{
          message(text);
          fields[key].setAttribute('aria-invalid','true');
          fields[key].focus();
        };
        for(const el of box.querySelectorAll('[aria-invalid]'))el.removeAttribute('aria-invalid');
        if('username' in values){
          values.username=values.username.trim();
          const isUsername=/^[a-zA-Z0-9_]{4,24}$/.test(values.username);
          if(step==='login'){
            if(!isUsername&&!validEmail(values.username))return invalid('username','请输入正确的用户名或邮箱地址');
          }else if(!isUsername)return invalid('username','用户名限 4–24 位英文字母、数字或下划线');
        }
        if('nickname' in values){
          values.nickname=values.nickname.trim();
          if(!values.nickname||[...values.nickname].length>20)return invalid('nickname','昵称需为 1–20 个字符');
        }
        if(!hasConsent())return;
        if(mailStep(step)){
          values.email=values.email.trim();
          values.emailCode=values.emailCode.trim();
          delete values.captchaCode;
          if(!validEmail(values.email))return invalid('email',emailHint);
          if(!/^\d{6}$/.test(values.emailCode))return invalid('emailCode','请填写 6 位邮箱验证码');
        }
        for(const key of ['password','newPassword']){
          if(!(key in values))continue;
          const length=[...values[key]].length;
          if(length<10||length>128)return invalid(key,'密码需为 10–128 个字符');
        }
        if('confirm' in values&&values.confirm!==(values.newPassword??values.password))return invalid('confirm','两次输入的密码不一致');
        delete values.confirm;
        if(step==='deleteAccount'){
          if(!fields.deleteConfirmed.checked)return invalid('deleteConfirmed','请确认已了解注销影响');
          return request(step,{password:values.password,confirm:true});
        }
        if(step==='register')Object.assign(values,{privacyVersion:policyVersion,overseasConsent:true});
        if(step==='resetPassword'&&!resetProof){render('checkResetCode');return}
        request(step,step==='resetPassword'?{...resetProof,...values}:values);
      }
      async function request(op,values={}){
        const current=++requestId;
        const status=op==='status';
        const controls=box.querySelectorAll('button:not(:disabled),input');
        if(status&&!box.open&&!account)page('login',waiting('正在读取账号'));
        else if(status)render('status');
        else{
          working=true;
          for(const el of controls)el.disabled=true;
          message('正在处理…');
        }
        try{
          // On desktop the first authenticated list also validates the saved session.
          const initial=status&&!account&&!window.mobileMods&&!enterUpdates?{firstPage:{...sorting,...tileHints()}}:{};
          const result=await call('account',{op,...values,...initial});
          if(!dialog.open||current!==requestId)return;
          if(op==='deleteAccount'){
            if(result?.deleted!==true||result.account!==null)throw Error('未确认注销结果，请核对账号状态');
            works=hearts=0;requestedWork='';noticeAccepted=false;
            lockWorkshop();render('login');
            message('工坊账号已注销。本机模组和备份已保留。');
            find('.account-message').classList.add('success');
            return;
          }
          if(op==='checkResetCode'){
            if(result?.verified!==true)throw Error('邮箱验证码无效，请重新输入');
            resetProof=values;
            render('resetPassword');
            return;
          }
          if(!result||!('account' in result))throw Error('未收到账号信息，请重试');
          if(status&&account&&!result.account)throw Error('登录已过期，请重新登录');
          if(!result.account){
            lockWorkshop();render('login');return;
          }
          const entering=!account;
          if(entering&&status)firstPage=result.firstPage||null;
          if(setAccount(result.account,!status)){
            if(authorPage)authorPage.profile=null;
            filters.page=1;
            if(entering)startWorkshop();
            else showList();
          }
          if(status||op==='claim'){
            works=Number(result.deviceWorks)||0;
            hearts=Number(result.deviceHearts)||0;
          }
          if(entering||op==='login'||op==='register'||op==='resetPassword')close();
          else render(account?'profile':'login');
        }catch(err){
          if(!dialog.open||current!==requestId)return;
          const error=problem(err);
          if(error.includes('登录已过期')){
            lockWorkshop();render('login');
          }else if(op==='resetPassword'&&error.includes('验证码')){
            render('checkResetCode');
          }else if(status){
            if(!box.open){page('login','');render('status')}
            find('form').innerHTML='<p class="account-message" role="alert"></p>'+action('status','重试')+action('logout','在本机退出登录','text')+policyLinks;
          }else{
            for(const el of controls)el.disabled=false;
            if(op==='deleteAccount'){
              find('[name=password]').value='';
              find('[name=deleteConfirmed]').checked=false;
              find('[type=submit]').disabled=true;
            }
          }
          message(error);
        }finally{
          if(current===requestId)working=false;
          if(current===requestId&&mailStep(step)&&box.open){
            find('.captcha').disabled=false;
            syncSend();
          }
        }
      }
      if(account===null){render('login');if(reason)message(reason)}
      else request('status');
    }
    function updateStats(row,patch,error=''){
      const p=authorPage?.profile;
      if(p&&row.authorId===p.authorId){
        for(const key of ['hearts','downloads']){
          if(Number.isSafeInteger(patch[key]))p[key]=Math.max(0,p[key]+patch[key]-totalCount(row[key]));
        }
        if(view==='list')renderProfile(p);
      }
      Object.assign(row,patch);
      const cached=data?.items?.find(item=>item.id===row.id);
      if(cached)Object.assign(cached,patch);
      for(const el of main.querySelectorAll('.work-stats')){
        if(el.dataset.work!==row.id)continue;
        const focus=ui.activeElement===el.querySelector('.heart');
        const holder=document.createElement('template');
        holder.innerHTML=stats(cached||row);
        el.replaceChildren(...holder.content.firstChild.childNodes);
        el.querySelector('small').textContent=error;
        bindStats(el,cached||row);
        if(focus)el.querySelector('.heart').focus({preventScroll:true});
      }
    }
    function bindStats(el,row){
      const button=el.querySelector('.heart');
      button.setAttribute('aria-busy',String(heartRequests.has(row.id)));
      button.onclick=async()=>{
        if(heartRequests.has(row.id))return;
        const hearted=!row.hearted,owner=identityVersion;
        heartRequests.add(row.id);
        button.setAttribute('aria-busy','true');
        let result={},error='';
        try{
          const state=await call('heart',{id:row.id,hearted});
          if(state.hearted!==hearted||!Number.isSafeInteger(state.hearts)||state.hearts<0)
            throw Error('红心状态未同步，请刷新重试');
          result={hearts:state.hearts,hearted};
        }catch(e){error=problem(e)}
        finally{
          if(owner===identityVersion){
            heartRequests.delete(row.id);
            updateStats(row,result,error);
            if(!error&&sorting.sort==='hearts')data=null;
            if(!error&&filters.scope==='favorites'&&!hearted){
              data=null;
              if(view==='list')showList(true);
            }
          }
        }
      };
    }
    const waiting = text => '<div class="empty" role="status"><i></i>'+safe(text)+'</div>';
    const empty = (title,action='') => '<div class="empty" role="status"><strong>'+safe(title)+'</strong>'+action+'</div>';
    // The service accepts up to seven decimal digits for either remote list.
    const remotePages=(total,size)=>Math.min(9999999,Math.max(1,Math.ceil(total/size)));
    function pageControls(choice=false){
      return (choice?'<div class="pages choice-paging" hidden>':'<div class="pages">')+
        '<button type="button" class="earlier'+(choice?' prev-choice':'')+'">上一页</button>'+
        (choice?'<select aria-label="选择卡牌页码"></select>':'<span class="page-position"></span>')+
        '<button type="button" class="later'+(choice?' next-choice':'')+'">下一页</button>'+
        '<div class="page-jump"><input type="text" inputmode="numeric" enterkeyhint="go" autocomplete="off" aria-label="输入页码" placeholder="页码">'+
        '<button type="button">跳转</button></div><span class="page-error" role="alert"></span></div>';
    }
    function bindPages(el,current,pages,go){
      const prev=el.querySelector('.earlier'),next=el.querySelector('.later');
      prev.disabled=current<=1;next.disabled=current>=pages;
      prev.onclick=()=>go(current-1);next.onclick=()=>go(current+1);
      const select=el.querySelector('select');
      if(select){
        if(select.options.length!==pages)
          select.replaceChildren(...Array.from({length:pages},(_,i)=>new Option((i+1)+' / '+pages,i)));
        select.selectedIndex=current-1;
        select.onchange=()=>go(select.selectedIndex+1);
      }else el.querySelector('.page-position').textContent=current+' / '+pages;
      const input=el.querySelector('input'),error=el.querySelector('.page-error');
      input.value='';
      const clear=()=>{error.textContent='';input.removeAttribute('aria-invalid')};
      input.oninput=clear;
      clear();
      const jump=()=>{
        const value=input.value.trim().replace(/[０-９]/g,c=>String.fromCharCode(c.charCodeAt(0)-0xfee0));
        const n=Number(value);
        if(!/^[0-9]+$/.test(value)||!Number.isSafeInteger(n)||n<1||n>pages){
          error.textContent='请输入 1 到 '+pages+' 之间的整数页码';
          input.setAttribute('aria-invalid','true');
          input.focus();input.select();
          return;
        }
        clear();
        if(n!==current)go(n);
        else input.value='';
      };
      el.querySelector('.page-jump button').onclick=jump;
      input.onkeydown=e=>{
        if(e.key!=='Enter'||e.isComposing||e.keyCode===229)return;
        e.preventDefault();e.stopPropagation();jump();
      };
    }
    const field = placeholder => '<label class="find">'+searchIcon+'<input type="search" aria-label="'+placeholder+'" placeholder="'+placeholder+'" maxlength="100"></label>';
    function renderArt(node,url) {
      if (!url) { node.innerHTML=emptyArt; return; }
      const img=new Image();
      img.alt=node.getAttribute('aria-label')||'卡牌预览';
      img.onerror=()=>{ if(node.contains(img)) node.innerHTML=emptyArt; };
      img.src=url;
      node.replaceChildren(img);
    }
    const previewKey=(item,variant)=>item.id+'/'+item.revision+'/'+(item.member??'cover')+'/'+variant;
    async function preview(item,variant) {
      const key=previewKey(item,variant);
      if (cache.has(key)) return cache.get(key);
      if(loads.has(key))return loads.get(key);
      const request={...access(item),variant};
      if(variant==='thumb'&&item.status==='approved'&&/^[0-9a-f]{64}$/.test(item.thumbHash))
        request.thumbHash=item.thumbHash;
      const task=call('preview',request).then(({url})=>{
        if(loads.get(key)!==task)return;
        if (!url?.startsWith('data:image/webp;base64,')) throw Error('预览格式无效');
        if(cache.size>=50)cache.delete(cache.keys().next().value);
        cache.set(key,url);
        // Independently fetched images may have changed while the list was open.
        if(variant==='thumb'&&item.status==='approved'&&url.length<=100000&&
            /^[0-9a-f]{64}$/.test(item.thumbHash)&&crypto.subtle){
          const version=identityVersion;
          const bytes=Uint8Array.from(atob(url.split(',')[1]),c=>c.charCodeAt(0));
          crypto.subtle.digest('SHA-256',bytes).then(buffer=>{
            const hash=Array.from(new Uint8Array(buffer),n=>n.toString(16).padStart(2,'0')).join('');
            if(dialog.open&&version===identityVersion&&hash===item.thumbHash)rememberTile(hash,url);
          }).catch(()=>{});
        }
        return url;
      }).finally(()=>{if(loads.get(key)===task)loads.delete(key)});
      loads.set(key,task);
      return task;
    }
    function rememberTile(hash,url){
      publicTiles.delete(hash);
      if(publicTiles.size>=24)publicTiles.delete(publicTiles.keys().next().value);
      publicTiles.set(hash,url);
    }
    function seedTiles(rows){
      for(const row of rows){
        const hash=row.thumbHash;
        if(!row.preview||row.status!=='approved'||!/^[0-9a-f]{64}$/.test(hash))continue;
        const url=row.thumbUrl||publicTiles.get(hash);
        if(typeof url!=='string'||url.length>100000||!url.startsWith('data:image/webp;base64,'))continue;
        rememberTile(hash,url);
        if(cache.size>=50)cache.delete(cache.keys().next().value);
        cache.set(previewKey(row,'thumb'),url);
      }
    }
    const originals=new Map();
    function reference(row){
      const cardId=String(row.cardId);
      if(!originals.has(cardId)){
        if(originals.size>=48)originals.delete(originals.keys().next().value);
        originals.set(cardId,call('display',{cardId,light:true}).catch(()=>{
          originals.delete(cardId);return null;
        }));
      }
      return originals.get(cardId);
    }
    function faceKey(row){
      return row.variants?.find(k=>/^(before|after)[2-4]?$/.test(k))||'';
    }
    function loadArt(url,cors=false){
      return new Promise((resolve,reject)=>{
        if(!url)return reject(Error('缺少图像'));
        const img=new Image();
        if(cors)img.crossOrigin='anonymous';
        img.onload=()=>resolve(img);
        img.onerror=()=>reject(Error('未能读取图像'));
        img.src=url;
      });
    }
    // The original is clipped on the left. Pointer travel changes only the clipping edge.
    function revealPair(box,original){
      const line=document.createElement('span');
      line.className='divider';line.setAttribute('aria-hidden','true');
      original.className='unmodified';original.alt='原卡图';original.draggable=false;
      if(original.naturalWidth===original.naturalHeight)original.style.objectFit='fill';
      box.classList.add('paired');
      box.append(original,line);
      let start=null,dragged=false;
      function position(clientX){
        const rect=box.getBoundingClientRect();
        const t=Math.min(1,Math.max(0,(clientX-rect.left)/rect.width));
        box.style.setProperty('--split',100*t+'%');
      }
      box.onpointerdown=e=>{
        dragged=false;
        if(e.pointerType==='mouse'||!e.isPrimary)return;
        start={id:e.pointerId,x:e.clientX,y:e.clientY};
      };
      box.onpointerenter=e=>{if(e.pointerType==='mouse')position(e.clientX)};
      box.onpointermove=e=>{
        if(e.pointerType==='mouse'){position(e.clientX);return}
        if(start?.id!==e.pointerId)return;
        if(!dragged){
          const dx=Math.abs(e.clientX-start.x),dy=Math.abs(e.clientY-start.y);
          if(dx<6||dy>dx)return;
          dragged=true;
          box.setPointerCapture(e.pointerId);
        }
        position(e.clientX);
      };
      box.onpointerleave=e=>{
        if(e.pointerType==='mouse')box.style.removeProperty('--split');
      };
      box.onpointercancel=box.onpointerup=()=>{start=null};
      box.onclick=e=>{if(dragged){e.preventDefault();e.stopPropagation();dragged=false}};
    }
    async function compareArt(box,row,pic){
      const key=faceKey(row);
      if(!key)return;
      const meta=await reference(row);
      const art=row.variantArt?.[key],kind=key.startsWith('after')?'after':'before';
      const face=meta?.visuals?.find(v=>v.kind===kind&&(art?String(v.art)===String(art):!v.variant));
      if(!face?.original||!box.contains(pic)||!box.isConnected)return;
      const image=await loadArt(face.original).catch(()=>null);
      if(!image||!box.isConnected||!box.contains(pic))return;
      revealPair(box,image);
    }
    function lazyArt(rows,id) {
      // Keep work that hasn't started tied to the visible region, also on fast scrolls.
      const queue=new Set(),visible=new Set(),loaded=new WeakSet(),pairs=new Map();
      let loading=0,comparing=0;
      // Local originals can require a game-file decode. Never block the next cover on it.
      function compare(){
        if(token!==id||observer!==watcher)return;
        for(const [node,args] of pairs){
          if(comparing>=2)break;
          if(!visible.has(node))continue;
          pairs.delete(node);
          watcher.unobserve(node);
          if(!node.isConnected)continue;
          comparing++;
          compareArt(...args).catch(()=>{}).finally(()=>{comparing--;compare()});
        }
      }
      function pump() {
        if(token!==id||observer!==watcher)return;
        for(const node of queue) {
          if(loading>=4)break;
          queue.delete(node);
          if(!node.isConnected)continue;
          loaded.add(node);
          const row=rows[Number(node.dataset.image)];
          loading++;
          preview(row,'thumb').then(url=>{
            if(token!==id||observer!==watcher||!node.isConnected)return;
            renderArt(node,url);
            const pic=node.firstElementChild;
            pic.draggable=false;
            if(node.closest('.strip')&&!bundled(row)){pairs.set(node,[node,row,pic]);compare()}
            else watcher.unobserve(node);
          }).catch(()=>{
            watcher.unobserve(node);
            if(token===id&&observer===watcher&&node.isConnected)renderArt(node,'');
          }).finally(()=>{loading--;pump()});
        }
      }
      const watcher=new IntersectionObserver(entries=>{
        if(token!==id||observer!==watcher)return;
        for(const {target,isIntersecting} of entries){
          if(!isIntersecting){visible.delete(target);queue.delete(target);continue}
          visible.add(target);
          if(!loaded.has(target))queue.add(target);
        }
        pump();compare();
      },{root:shell, rootMargin:'140px'});
      observer=watcher;
      for(const el of ui.querySelectorAll('[data-image]'))watcher.observe(el);
    }

    const buttons=(count,localMode)=>'<button class="tools-toggle" aria-expanded="false" aria-haspopup="dialog">'+filterIcon+'筛选'+(count?'<b>'+count+'</b>':'')+'</button>'+
      '<button class="refresh" aria-label="'+(localMode?'刷新本机模组':'刷新作品')+'" title="'+(localMode?'刷新本机模组':'刷新作品')+'">'+refreshIcon+'</button>';
    function localMatches(criteria,text){
      const q=text.toLowerCase().trim();
      return local.map((x,i)=>[x,i]).filter(([x])=>{
        const c=byId.get(x.cardId)||x.metadata;
        return (!q||[x.cardName,x.alias,x.cardId,c?.originalName,c?.original,c?.search,...(c?.catalogNames||[]),...x.tags].join(' ').toLowerCase().includes(q))&&
          accepts(c,criteria);
      });
    }
    function openDrawer(button,title,sortMode=false){
      const d=$('.drawer');
      const close=()=>{
        drawerClose=null;button.setAttribute('aria-expanded','false');
        window.removeEventListener('resize',close);
        d.close();d.hidden=true;d.replaceChildren();
        d.classList.remove('sort-drawer');
        d.removeAttribute('style');
        if(button.isConnected)button.focus({preventScroll:true});
      };
      drawerClose=close;
      d.hidden=false;
      d.classList.toggle('sort-drawer',sortMode);
      d.setAttribute('aria-label',title);
      d.innerHTML=sortMode?'<section></section>':'<header><h2>'+title+'</h2><button class="text clear">重置</button></header><section></section>'+
        '<footer><button class="cancel">取消</button><button class="primary apply">确定</button></footer>';
      d.oncancel=e=>{e.preventDefault();close()};
      d.onclick=e=>{if(e.target===d){const r=d.getBoundingClientRect();if(e.clientX<r.left||e.clientX>r.right||e.clientY<r.top||e.clientY>r.bottom)close()}};
      if(!sortMode)d.querySelector('.cancel').onclick=close;
      button.setAttribute('aria-expanded','true');
      return {d,close};
    }
    function sortDialog(button,apply){
      if(drawerClose)return;
      const {d,close}=openDrawer(button,'作品排序',true);
      const section=d.querySelector('section');
      section.innerHTML=sortFields.map(([key,label])=>{
        const current=sorting.sort===key;
        const order=current?(sorting.order==='asc'?'desc':'asc'):(key==='name'?'asc':'desc');
        const hint=current?'改为'+orderLabel(order):'按'+label+orderLabel(order);
        return '<button type="button" data-sort="'+key+'" data-next="'+order+'" aria-pressed="'+current+
          '" title="'+hint+'" aria-label="'+label+'，'+hint+'">'+label+(current?orderArrow(sorting.order):'')+'</button>';
      }).join('');
      section.onclick=e=>{
        const b=e.target.closest('[data-sort]');if(!b)return;
        sorting.sort=b.dataset.sort;sorting.order=b.dataset.next;
        close();
        try{localStorage.setItem('atelier-workshop-sort',JSON.stringify(sorting))}catch{}
        apply();
      };
      section.onkeydown=e=>{
        if(!['ArrowUp','ArrowDown'].includes(e.key))return;
        e.preventDefault();
        const items=Array.from(section.children),i=items.indexOf(e.target);
        items[(i+items.length+(e.key==='ArrowUp'? -1:1))%items.length].focus();
      };
      d.showModal();
      const pad=8,room=window.innerHeight-pad;
      const overflow=button.getBoundingClientRect().bottom+pad+d.offsetHeight-room;
      if(overflow>0)shell.scrollTop+=overflow;
      const anchor=button.getBoundingClientRect();
      const top=Math.min(anchor.bottom+pad,room-d.offsetHeight);
      d.style.top=Math.max(pad,top)+'px';
      d.style.left=Math.max(pad,Math.min(anchor.right,window.innerWidth-pad)-d.offsetWidth)+'px';
      window.addEventListener('resize',close);
      section.querySelector('[data-sort][aria-pressed=true]').focus({preventScroll:true});
    }
    function filterDialog(localMode,apply){
      if(drawerClose)return;
      const {d,close}=openDrawer($('.tools-toggle'),'卡牌筛选');
      const draft=JSON.parse(JSON.stringify(localMode?localFilters:selectedFilters));
      if(!localMode){
        if(filters.platform)draft.platform=[filters.platform];
        if(filters.server)draft.server=[filters.server];
      }
      const groups=[...library.optionGroups];
      const section=d.querySelector('section'),ok=d.querySelector('.apply');
      const options=()=>[
        ...(localMode?[]:[['platform','平台',['电脑','安卓'],['pc','android']],['server','区服',['国服','国际服'],['cn','global']]]),
        ...groups,
        ...(!localMode?[['status','本机修改状态',['已修改的卡牌','未修改的卡牌']]]:[]),
      ];
      function count(){
        ok.textContent=localMode?'显示 '+localMatches(draft,keyword).length+' 项':'应用筛选';
      }
      function draw(){
        const position=section.scrollTop;
        section.innerHTML='<label class="alternate"><input type="checkbox" '+(draft.alternate?.length?'checked':'')+'>仅显示拥有异画的卡牌</label>'+
          options().map(([key,title,items,values])=>'<fieldset class="'+key+'"><legend>'+title+'</legend>'+
            items.map((s,i)=>'<button data-key="'+key+'" data-index="'+i+'" aria-pressed="'+!!draft[key]?.includes(values?values[i]:i)+'">'+safe(s)+'</button>').join('')+
            (!items.length?'<small>请先在设置中读取游戏资源</small>':'')+'</fieldset>').join('');
        section.querySelector('input').onchange=e=>{draft.alternate=e.target.checked?[true]:[];count()};
        section.scrollTop=position;
        count();
      }
      section.onclick=e=>{
        const b=e.target.closest('button');if(!b)return;
        const key=b.dataset.key,i=+b.dataset.index;
        const values=options().find(g=>g[0]===key)[3],value=values?values[i]:i;
        const chosen=new Set(draft[key]||[]);
        if(chosen.has(value))chosen.delete(value);
        else {if(key==='platform'||key==='server')chosen.clear();chosen.add(value)}
        draft[key]=[...chosen];draw();
        section.querySelector('[data-key="'+key+'"][data-index="'+i+'"]')?.focus({preventScroll:true});
      };
      d.querySelector('.clear').onclick=()=>{for(const key of Object.keys(draft))delete draft[key];draw()};
      ok.onclick=()=>{
        if(localMode)localFilters=draft;
        else{
          filters.platform=draft.platform?.[0]||'';
          filters.server=draft.server?.[0]||'';
          delete draft.platform;delete draft.server;
          selectedFilters=draft;
        }
        close();apply();
      };
      draw();d.showModal();
      readCards().catch(()=>{}).then(()=>{
        if(drawerClose!==close)return;
        const packs=new Set([...catalog].filter(c=>!c.catalogHidden).sort((a,b)=>a.packId-b.packId).flatMap(c=>c.catalogPacks||c.packs||[c.pack]).filter(Boolean));
        if(packs.delete('衍生物'))packs.add('衍生物');
        groups.push(['pack','卡包',[...packs],[...packs]]);draw();
      });
    }
    function portrait(p){
      const image=p.avatar;
      return '<i class="portrait" aria-hidden="true">'+
        (image&&image.length<=49152&&/^data:image\/jpeg;base64,[A-Za-z0-9+/]+=*$/.test(image)?
          '<img src="'+image+'" alt="">':safe(Array.from(p.nickname||'影')[0]))+'</i>';
    }
    async function loadProfile(authorId){
      const {profile:p}=await call('account',{op:'profile',authorId});
      if(!p||!/^[a-f0-9]{32}$/.test(p.authorId)||!p.nickname||
          (authorId?p.authorId!==authorId:p.own!==true))throw Error('无法读取个人资料，请刷新重试');
      return p;
    }
    const relationLabels={following:'关注',followers:'粉丝'};
    const validCount=n=>Number.isSafeInteger(n)&&n>=0;
    function hasRelations(p){
      return validCount(p?.following)&&validCount(p.followers)&&
        typeof p.isFollowing==='boolean'&&typeof p.canFollow==='boolean';
    }
    function socialCounts(p){
      if(!hasRelations(p))return '';
      return '<div class="social-counts">'+Object.entries(relationLabels).map(([kind,label])=>{
        const content='<b title="'+p[kind]+'">'+countLabel(p[kind])+'</b> '+label;
        return p.own?'<button type="button" data-relations="'+kind+'">'+content+arrow+'</button>':
          '<span>'+content+'</span>';
      }).join('')+'</div>';
    }
    function followButton(p){
      const label=p.isFollowing?'取消关注':'关注';
      return '<button type="button" class="follow-toggle'+(p.isFollowing?'':' primary')+'" aria-pressed="'+p.isFollowing+
        '" aria-label="'+label+' '+safe(p.nickname)+'"'+(followTask?' disabled':'')+'>'+
        (p.isFollowing?'':glyph('M5 12h14M12 5v14'))+label+'</button>';
    }
    // Serialize mutations and any navigation that needs to read their result.
    // A network error leaves the previous state visible, never a guessed toggle.
    async function toggleFollow(p,button){
      if(!account||followTask||!button.isConnected||p.own||p.authorId===authorPage?.relations?.owner)return;
      const id=token,owner=identityVersion,state=!p.isFollowing;
      for(const b of main.querySelectorAll('.follow-toggle'))b.disabled=true;
      button.setAttribute('aria-busy','true');
      const problemBox=button.closest('.person,.author-heading').querySelector('.follow-error');
      problemBox.textContent='';
      const request=call('account',{op:'follow',authorId:p.authorId,state:state?'1':'0'});
      followTask=request;
      let fresh;
      try{
        const {profile}=await request;
        if(!hasRelations(profile)||profile.authorId!==p.authorId||profile.own||!profile.nickname||profile.isFollowing!==state)
          throw Error('关注状态未同步，请刷新后再试');
        fresh=profile;
      }catch(err){
        if(id===token&&owner===identityVersion)problemBox.textContent=problem(err);
      }finally{
        if(followTask===request){
          followTask=null;
          for(const b of main.querySelectorAll('.follow-toggle'))b.disabled=false;
          button.removeAttribute('aria-busy');
        }
      }
      if(!fresh||owner!==identityVersion||!dialog.open)return;
      for(let a=authorPage;a;a=a.previous.parent){
        if(a.id===p.authorId)a.profile=fresh;
        else if(a.profile?.own)a.profile=null;
      }
      if(id!==token)return;
      if(view==='relations')showRelations(shell.scrollTop);
      else if(view==='list'&&authorPage?.id===p.authorId){
        renderProfile(fresh);
        $('.follow-toggle')?.focus({preventScroll:true});
      }
    }
    function openRelations(kind){
      if(!authorPage?.profile?.own||!account||busy)return;
      authorPage.relations={owner:authorPage.id,kind,page:1,backTop:shell.scrollTop};
      showRelations();
    }
    function leaveRelations(){
      if(!authorPage?.relations)return;
      listTop=authorPage.relations.backTop;
      authorPage.relations=null;
      authorPage.profile=null;
      showList(true);
    }
    async function showRelations(top=0){
      const state=authorPage?.relations;
      if(!account||!state)return;
      const {kind,page:n}=state;
      const id=page('relations','<div class="crumb"><button type="button" class="text relations-back">返回个人主页</button><span>/</span>我的'+relationLabels[kind]+'</div>'+
        '<section class="panel people"><div class="people-head"><div class="tabs">'+
        Object.entries(relationLabels).map(([key,label])=>'<button type="button" data-people="'+key+'" aria-pressed="'+(kind===key)+'">我的'+label+'</button>').join('')+
        '</div><span class="people-total" role="status"></span><button type="button" class="refresh" aria-label="刷新名单">'+refreshIcon+'</button></div>'+
        '<div class="people-content">'+waiting('正在读取名单')+'</div></section>');
      $('.relations-back').onclick=leaveRelations;
      $('.refresh').onclick=()=>showRelations(top);
      const turn=value=>{state.page=value;showRelations()};
      for(const b of main.querySelectorAll('[data-people]'))b.onclick=()=>{
        if(kind!==b.dataset.people){state.kind=b.dataset.people;turn(1)}
      };
      const target=$('.people-content');
      try{
        if(followTask)await followTask.catch(()=>{});
        if(id!==token)return;
        const result=await call('account',{op:'relations',kind,page:String(n)});
        if(id!==token)return;
        const {items,total,pageSize}=result;
        if(result.page!==n||pageSize!==12||!validCount(total)||!Array.isArray(items)||items.length>pageSize||
            items.some(p=>!p||!/^[a-f0-9]{32}$/.test(p.authorId)||p.authorId===state.owner||
              !p.nickname||typeof p.isFollowing!=='boolean'))
          throw Error('无法确认名单内容，请刷新或检查工坊服务版本。');
        const pages=remotePages(total,pageSize);
        if(n>pages){turn(pages);return}
        $('.people-total').textContent=total+' 人';
        if(!items.length){
          target.innerHTML=empty(kind==='following'?'还没有关注作者':'还没有粉丝');
          return;
        }
        target.innerHTML=items.map(p=>'<div class="person"><button type="button" class="person-open">'+portrait(p)+
          '<span><b dir="auto">'+safe(p.nickname)+'</b>'+(p.signature?'<small dir="auto">'+safe(p.signature)+'</small>':'')+'</span></button>'+
          followButton(p)+'<span class="follow-error" role="alert"></span></div>').join('')+(pages>1?pageControls():'');
        target.querySelectorAll('.person').forEach((el,i)=>{
          const b=el.querySelector('.follow-toggle');
          el.querySelector('.person-open').onclick=()=>openAuthor(items[i]);
          b.onclick=()=>toggleFollow(items[i],b);
        });
        if(pages>1)bindPages(target.querySelector('.pages'),n,pages,turn);
        shell.scrollTop=top;
      }catch(err){
        if(id!==token)return;
        target.innerHTML=empty(problem(err),'<button type="button" class="text retry">重试</button>');
        $('.retry').onclick=()=>showRelations(top);
      }
    }
    function profileHeader(p){
      const metrics=[['works','公开作品'],['hearts','收到红心'],['downloads','下载量']];
      const edit=glyph('M14 5l5 5M4 20l5-1L21 7l-4-4L5 15z');
      // Engraved arcs and stars stay vector sharp at every WebView density.
      const foil='<svg class="orbit-art" viewBox="0 0 780 110" aria-hidden="true" fill="none" xmlns="http://www.w3.org/2000/svg">'+
        '<g stroke="currentColor"><path d="M0 109 780 17M0 110 780 79M170 0 780 94"/>'+
        '<g transform="translate(474 60) rotate(-14)"><ellipse rx="308" ry="59"/><ellipse rx="316" ry="63"/>'+
        '<ellipse rx="219" ry="51" transform="rotate(30)"/><circle r="96"/><circle r="89"/><circle r="41"/>'+
        '<path d="M-70 0H70M0 -70V70M-34 -34 34 34M34 -34 -34 34"/></g></g>'+
        '<path fill="currentColor" d="m474 10 6 42 33 8-33 6-6 43-7-43-32-6 32-8zm-173 50 3 12 10 3-10 3-3 12-3-12-10-3 10-3zm332-37 3 10 10 3-10 3-3 10-3-10-10-3 10-3z"/></svg>';
      return '<div class="profile-strip">'+foil+'</div><div class="profile-body">'+
        portrait(p)+'<div class="profile-copy"><h1 dir="auto">'+safe(p.nickname)+'</h1>'+
        '<p dir="auto">'+safe(p.signature||(p.own?'写一句签名，介绍一下自己吧。':'还没有填写个人签名。'))+'</p>'+socialCounts(p)+
        '<span class="follow-error" role="alert"></span></div>'+
        '<dl class="profile-stats">'+metrics.map(([key,label])=>'<div><dt>'+label+'</dt><dd title="'+totalCount(p[key])+'">'+countLabel(p[key])+'</dd></div>').join('')+'</dl></div>'+
        (p.own?'<div class="profile-buttons"><button type="button" class="profile-edit">'+edit+'编辑资料</button>'+
          '<button type="button" class="profile-settings" title="账号设置" aria-label="账号设置">'+
          glyph('M10 2h4l.7 2.5 2 .9 2.4-1.2 2.5 3.9-2 1.9v4l2 1.9-2.5 3.9-2.4-1.2-2 .9L14 22h-4l-.7-2.5-2-.9-2.4 1.2-2.5-3.9 2-1.9v-4l-2-1.9 2.5-3.9 2.4 1.2 2-.9z M16 12a4 4 0 1 1-8 0 4 4 0 1 1 8 0')+
          '</button></div>':hasRelations(p)&&(p.canFollow||p.isFollowing)?'<div class="profile-buttons">'+followButton(p)+'</div>':'');
    }
    function renderProfile(p){
      const heading=$('.author-heading');
      if(!heading)return;
      heading.innerHTML=profileHeader(p);
      if(p.own){
        myProfile=p;
        $('.profile-edit').onclick=()=>editProfile(p);
        $('.profile-settings').onclick=()=>openAccount();
        for(const b of heading.querySelectorAll('[data-relations]'))b.onclick=()=>openRelations(b.dataset.relations);
      }else{
        const b=heading.querySelector('.follow-toggle');
        if(b)b.onclick=()=>toggleFollow(p,b);
      }
    }
    function editProfile(profile){
      if(!profile.own||profileEditor||busy)return;
      const box=document.createElement('dialog');
      box.className='account-box profile-editor';
      box.setAttribute('aria-labelledby','profile-editor-title');
      box.innerHTML='<header><h2 id="profile-editor-title">编辑资料</h2><button type="button" aria-label="关闭">'+glyph('M6 6l12 12M6 18 18 6')+'</button></header>'+
        '<form novalidate><div class="photo-edit"><button type="button" class="avatar-view" aria-label="选择头像"></button>'+
        '<div><button type="button" class="avatar-select">更换头像</button><button type="button" class="text avatar-clear">移除</button>'+
        '<p>支持 JPG、PNG 和 WebP</p></div><input type="file" hidden accept="image/*"></div>'+
        '<label>昵称<input name="nickname" value="'+safe(profile.nickname)+'" placeholder="1–20 个字符" required></label>'+
        '<label>个人签名<input name="signature" value="'+safe(profile.signature)+'" placeholder="写一句话介绍自己"><small></small></label>'+
        '<p class="account-message" role="alert"></p><div class="account-commit"><button type="button" class="cancel">取消</button>'+
        '<button class="primary" type="submit">保存资料</button></div></form>';
      ui.append(box);
      const find=s=>box.querySelector(s),form=find('form'),file=find('[type=file]'),status=find('.account-message');
      const nick=find('[name=nickname]'),signature=find('[name=signature]');
      const save=find('[type=submit]'),select=find('.avatar-select'),clear=find('.avatar-clear'),photo=find('.avatar-view');
      let avatar=profile.avatar,saving=false,reading=false;
      function preview(){
        photo.innerHTML=portrait({nickname:nick.value.trim()||profile.nickname,avatar});
        clear.hidden=!avatar;
        const length=Array.from(signature.value).length;
        find('small').textContent=length+' / 80';
        find('small').classList.toggle('over-limit',length>80);
      }
      const close=(force=false)=>{
        if(saving&&!force)return;
        profileEditor=null;
        box.close();box.remove();
        $('.profile-edit')?.focus({preventScroll:true});
      };
      profileEditor=close;
      box.oncancel=e=>{e.preventDefault();e.stopPropagation();close()};
      find('header button').onclick=find('.cancel').onclick=()=>close();
      nick.oninput=signature.oninput=preview;
      clear.onclick=()=>{avatar='';preview();status.textContent=''};
      select.onclick=photo.onclick=()=>file.click();
      file.onchange=async()=>{
        const image=file.files?.[0];file.value='';
        if(!image||reading||saving)return;
        reading=true;
        photo.disabled=select.disabled=clear.disabled=save.disabled=true;
        let url;
        try{
          status.textContent='';
          if(image.size>24*1024*1024)throw Error('请选择 24 MB 以内的图片');
          if(!/^image\/(png|jpe?g|webp)$/i.test(image.type)&&!(!image.type&&/\.(png|jpe?g|webp)$/i.test(image.name)))
            throw Error('请选择 JPG、PNG 或 WebP 图片');
          url=URL.createObjectURL(image);
          const img=new Image();img.src=url;
          await img.decode();
          if(!box.open)return;
          const result=await cropCover(img,null,true);
          if(result&&box.open){avatar=result.preview;preview()}
        }catch(err){status.textContent=err instanceof DOMException?'图片读取失败，请重新选择':problem(err)}
        finally{
          if(url)URL.revokeObjectURL(url);
          reading=false;
          photo.disabled=select.disabled=clear.disabled=save.disabled=false;
        }
      };
      form.onsubmit=async e=>{
        e.preventDefault();
        if(reading||saving)return;
        const name=nick.value.trim(),bio=signature.value.trim();
        if(!name||Array.from(name).length>20){status.textContent='昵称需为 1–20 个字符';nick.focus();return}
        if(Array.from(bio).length>80){status.textContent='个人签名最多 80 个字符';signature.focus();return}
        saving=true;
        for(const control of box.querySelectorAll('button,input'))control.disabled=true;
        save.textContent='正在保存…';status.textContent='';
        try{
          const {profile:p}=await call('account',{op:'saveProfile',nickname:name,signature:bio,avatar});
          if(!box.open||!dialog.open)return;
          if(!p?.own||p.authorId!==profile.authorId)throw Error('个人资料未同步，请刷新重试');
          setAccount({...account,nickname:p.nickname},true);
          myProfile=p;
          authorPage.profile=p;
          if(authorPage.previous.detail?.authorId===p.authorId)authorPage.previous.detail.author=p.nickname;
          close(true);
          showList();
        }catch(error){
          if(!box.open)return;
          status.textContent=problem(error);
          for(const control of box.querySelectorAll('button,input'))control.disabled=false;
          saving=false;save.textContent='保存资料';
        }
      };
      preview();box.showModal();
    }
    function openAuthor(row,fromDetail=false,authorId=row?.authorId||''){
      if(!account||busy)return;
      if(!authorPage||authorPage.id!==authorId){
        authorPage={id:authorId,profile:null,previous:{
          parent:authorPage,
          filters:{...filters},selectedFilters,workKind,top:fromDetail?listTop:shell.scrollTop,
          detail:fromDetail?row:null,scroll:shell.scrollTop
        }};
      }else if(fromDetail){showList(true);return}
      selectedFilters={};workKind='';
      Object.assign(filters,{q:'',platform:'',server:'',scope:'',page:1});
      showList();
      main.focus({preventScroll:true});
    }
    function leaveAuthor(){
      if(!authorPage||busy)return;
      const saved=authorPage.previous;
      authorPage=saved.parent;
      Object.assign(filters,saved.filters);
      selectedFilters=saved.selectedFilters;workKind=saved.workKind;
      data=null;listTop=saved.top;
      if(authorPage?.relations)showRelations(saved.top);
      else if(saved.detail){
        detail(saved.detail);
        shell.scrollTop=saved.scroll;
      }else showList(true);
    }
    async function query(){
      const request={...filters,mine:['published','queue'].includes(filters.scope)};
      if(authorPage)request.authorId=authorPage.id;
      if(filters.scope==='favorites')request.favorites=true;
      if(filters.scope==='following'&&!authorPage)request.following=true;
      if(filters.scope==='updates'){
        await refreshVersions();
        if(!available.size){
          // Deep links can open this empty tab without ever requesting a page of works.
          const state=operations||(await call('list',{page:1,cardIds:[]})).operations;
          return {items:[],total:0,account,operations:state};
        }
        const ids=[...available.keys()];
        if(requestedWork&&available.has(requestedWork))request.workIds=[requestedWork];
        else{
          updateGroup=Math.min(updateGroup,Math.floor((ids.length-1)/500));
          request.workIds=ids.slice(updateGroup*500,(updateGroup+1)*500);
        }
      }
      if(filters.scope!=='queue'){
        Object.assign(request,sorting);
        if(workKind)request.kind=workKind;
      }
      if(!request.mine)delete request.scope;
      if(facetsCount(selectedFilters)){
        await readCards();
        if(!catalog.length)throw Error('请先在设置中读取游戏资源，或清除卡牌筛选。');
        const modified=selectedFilters.status?.length?await library.modifiedIds():null;
        request.cardIds=Array.from(new Set(catalog.filter(c=>!c.catalogHidden&&accepts(c,selectedFilters,modified)).flatMap(cardIds)));
      }
      const initial=filters.scope||authorPage?null:firstPage;firstPage=null;
      if(!window.mobileMods)Object.assign(request,tileHints());
      const result=initial||await call('list',request);
      if(request.following&&result.following!==true)throw Error('当前工坊服务暂不支持「已关注」，请等待服务端更新。');
      if(result.moderation!==1)throw Error('作品库尚未启用审核，请重启新版测试服务。');
      if(request.workIds&&result.items?.some(row=>!request.workIds.includes(row.id)))
        throw Error('更新列表有变动，请重新检查。');
      if(request.authorId&&result.items?.some(row=>row.authorId!==request.authorId))
        throw Error('作品库未能按作者筛选，请刷新后重试。');
      if(request.mine&&result.resubmission!==1)throw Error('请重启新版测试服务后查看投稿。');
      if(!Array.isArray(result.items)||result.items.some(row=>!knownStatus(row.status)||
         (request.mine&&!row.mine)||((request.scope==='queue')!==(row.status!=='approved'))))
        throw Error('作品的审核状态无效，请刷新。');
      return result;
    }
    function showList(restore=false){
      if(!account)return;
      main.inert=!noticeAccepted;
      editing=null;
      updatingBundle=null;
      if(!restore)listTop=0;
      const count=facetsCount(selectedFilters)+Number(!!filters.platform)+Number(!!filters.server);
      const creator=['published','queue'].includes(filters.scope);
      const heading=authorPage?
        '<div class="crumb"><button type="button" class="text author-back">返回'+(authorPage.previous.parent?.relations?'名单':authorPage.previous.detail?'作品详情':'作品列表')+'</button><span>/</span>个人主页</div>'+
        '<section class="author-heading" aria-label="个人资料"></section><div class="tools profile-tools"><h2>公开作品</h2>':
        '<div class="heading"><h1>卡牌创意工坊</h1><div class="account-actions">'+
        '<button class="account-entry"></button><button class="primary publish" data-submission>'+glyph('M5 12h14M12 5v14')+'发布模组</button></div></div>'+
        submissionStatus+'<section class="workshop-news" aria-label="工坊公告" hidden></section>'+
        '<div class="tools"><div class="tabs"><button data-tab="all">发现作品</button><button data-tab="following">已关注</button><button data-tab="favorites">我的收藏</button>'+
        '<button data-tab="updates">可更新<span class="update-count" aria-live="polite">'+(available.size?countLabel(available.size):'')+'</span></button>'+
        '<button data-tab="creator">我的投稿</button></div>';
      const id=page('list',heading+
        '<form class="search">'+field(authorPage?'搜索此作者的作品':'搜索卡名、编号或作者')+'</form>'+buttons(count,false)+'</div>'+
        (creator?'<nav class="submission-scopes" aria-label="我的投稿"><button data-tab="mine">已发布</button><button data-tab="queue">待审核与退回</button></nav>':'')+
        (filters.scope==='updates'?'<div class="updates-head"><b>本机可更新</b><span role="status"></span></div>':'')+
        '<dialog class="drawer" aria-label="卡牌筛选" hidden></dialog><div class="results">'+waiting('正在读取作品')+'</div>');
      const input=$('.search input');
      input.value=filters.q;
      paintAccount();
      paintOperations();
      if(authorPage){
        $('.author-back').onclick=leaveAuthor;
        if(authorPage.profile&&!followTask)renderProfile(authorPage.profile);
        else $('.author-heading').innerHTML=waiting('正在读取个人资料');
        if(!restore)enter($('.author-heading'),0,6);
      }else $('.account-entry').onclick=()=>openAuthor();
      const inQueue=filters.scope==='queue';
      const results=$('.results');
      // Keep the thumb, focus and sorting control in place between responses.
      if(!inQueue){
        results.innerHTML='<section class="gallery" aria-label="'+(authorPage?'作者作品':{published:'我的发布',following:'已关注作者的作品',favorites:'我的收藏',updates:'可更新'}[filters.scope]||'发现作品')+'">'+
          '<div class="rail-head"><div class="summary"><span class="work-count" aria-live="polite"></span></div>'+
          '<button class="sort-toggle" aria-expanded="false" aria-haspopup="dialog"></button></div>'+
          '<div class="work-list">'+waiting('正在读取作品')+'</div></section>';
        $('.summary').prepend(kindSwitch(workKind,kind=>{
          workKind=kind;
          filters.q=input.value.trim();filters.page=1;
          reload();
        }));
        const sortButton=$('.sort-toggle');
        sortButton.onclick=()=>sortDialog(sortButton,()=>{
          filters.q=input.value.trim();filters.page=1;
          reload();
          sortButton.focus({preventScroll:true});
        });
      }
      const list=inQueue?results:$('.work-list');
      if(!authorPage){
        // A full local inventory can hold the game lock. Only warm it on publishing intent.
        const publish=$('.publish');
        const warm=()=>{
          if(dialog.open&&noticeAccepted&&token===id&&!busy&&!publish.disabled)getLocal(false).catch(()=>{});
        };
        publish.onpointerenter=e=>{if(e.pointerType==='mouse')warm()};
        publish.onfocus=warm;
        publish.onclick=()=>{
          if(busy||publish.disabled||paused())return;
          listTop=shell.scrollTop;picked.clear();multi=false;draftPack=null;localTop=0;choose();
        };
      }
      const reset=()=>{Object.assign(filters,{platform:'',server:'',q:'',page:1});selectedFilters={};showList()};
      for(const b of ui.querySelectorAll('[data-tab]')){
        const scope={all:'',queue:'queue',mine:'published',creator:'published',following:'following',favorites:'favorites',updates:'updates'}[b.dataset.tab];
        b.setAttribute('aria-pressed',String(b.dataset.tab==='creator'?creator:filters.scope===scope));
        b.onclick=()=>{
          const previous=$('.tabs [aria-pressed=true]');
          if(b.getAttribute('aria-pressed')==='true')return;
          const left=previous?.offsetLeft,width=previous?.offsetWidth;
          if(scope==='updates'){
            updateGroup=0;selectedFilters={};workKind='';
            Object.assign(filters,{platform:'',server:'',q:''});
            refreshVersions(true).catch(()=>{});
          }else if(filters.scope==='updates'||b.dataset.tab==='creator'){
            selectedFilters={};workKind='';
            Object.assign(filters,{platform:'',server:'',q:''});
          }else filters.q=input.value.trim();
          filters.scope=scope;filters.page=1;showList();
          const next=$('.tabs [aria-pressed=true]');
          if(!next||!width||!next.offsetWidth)return;
          if(next.parentElement.scrollWidth>next.parentElement.clientWidth)next.scrollIntoView({block:'nearest',inline:'nearest'});
          next.style.setProperty('--tab-x',(left-next.offsetLeft)+'px');
          next.style.setProperty('--tab-ratio',width/next.offsetWidth);
          next.classList.add('glide');
        };
      }
      const search=()=>{
        clearTimeout(searchJob);
        const text=input.value.trim();
        if(text===filters.q)return;
        filters.q=text;filters.page=1;
        reload();
      };
      $('.search').onsubmit=e=>{e.preventDefault();search()};
      const queueSearch=e=>{clearTimeout(searchJob);if(!e.isComposing)searchJob=setTimeout(search,300)};
      input.oninput=input.oncompositionend=queueSearch;
      $('.tools-toggle').onclick=()=>filterDialog(false,()=>{filters.q=input.value.trim();filters.page=1;showList()});
      $('.refresh').onclick=()=>{
        if(authorPage)authorPage.profile=null;
        info=null;filters.q=input.value.trim();refreshVersions(true).catch(()=>{});showList();
      };
      function exhibit(rows,total){
        const pages=remotePages(total,20);
        const hasFilter=count||filters.q;
        if(filters.scope==='updates'){
          const head=$('.updates-head'),message=head.querySelector('span');
          const missing=requestedWork&&!rows.some(r=>r.id===requestedWork);
          message.textContent=missing?'所选作品暂无可用更新，请检查版本或上架状态。':
            installed.size?'已检查 '+installed.size+' 件已导入作品 · '+available.size+' 件可更新':'本区服暂无工坊安装记录';
          if(incomplete.size)message.textContent+=' · '+incomplete.size+' 件缺少增量清单';
          head.querySelector('select')?.remove();
          if(available.size>500){
            const groups=document.createElement('select');
            groups.setAttribute('aria-label','分批查看更新，每批最多 500 件');
            for(let i=0;i<available.size;i+=500)groups.add(new Option('第 '+(i+1)+'–'+Math.min(i+500,available.size)+' 件',i/500));
            groups.value=String(updateGroup);
            groups.onchange=()=>{updateGroup=Number(groups.value);filters.page=1;reload()};
            head.append(groups);
          }
        }
        if(!inQueue)$('.work-count').textContent=total+' 件';
        if(!rows.length){
          if(!hasFilter&&!workKind&&filters.scope==='following'){
            list.innerHTML=empty('暂无已关注作者的作品','<button class="text discover">去发现作品</button>');
            $('.discover').onclick=()=>$('[data-tab=all]').click();
            return;
          }
          if(!hasFilter&&!workKind&&['favorites','updates'].includes(filters.scope)){
            list.innerHTML=empty(filters.scope==='favorites'?'点亮作品的红心即可收藏':incomplete.size?'部分作品缺少增量清单，请稍后刷新':'暂无可更新的模组');
            return;
          }
          if(!hasFilter&&(!filters.scope||inQueue||workKind)){
            list.innerHTML=empty(inQueue?'暂无待审核或已退回的投稿':workKind==='bundle'?'暂无整合包':'暂无模组');
            return;
          }
          list.innerHTML='<div class="zero"><div><h2>'+(hasFilter?'没有匹配的作品':'还没有发布记录')+'</h2>'+
          '<button class="primary reset-empty"'+(hasFilter?'':' data-submission')+'>'+(hasFilter?'清空筛选':'选择本机卡牌')+arrowRight+'</button></div>'+fan+'</div>';
          $('.reset-empty').onclick=()=>hasFilter?reset():$('.publish').click();
          if(!hasFilter)decorate($('.fan'));
          return;
        }
        const paging=pages>1?pageControls():'';
        if(inQueue){
          const summary='<div class="summary"><h2>审核进度</h2><span>'+total+' 件</span>'+
            (hasFilter?'<button class="text reset">清除筛选 ×</button>':'')+'</div>';
          list.innerHTML='<section class="gallery submissions">'+summary+rows.map((row,i)=>
            '<article><button class="image" data-view="'+i+'" '+(row.preview?'data-image="'+i+'"':'')+' aria-label="预览'+safe(row.title)+'">'+(row.preview?'':emptyArt)+'</button>'+
            '<div class="submission-title"><div class="eyebrow">'+reviewMark(row)+stamp(row)+bundleMark(row)+'</div><h2>'+safe(row.title)+'</h2>'+
            '<p class="credit">'+safe(row.cardName)+' · '+safe(row.cardId)+' · '+new Date(row.createdAt*1000).toLocaleDateString('zh-CN')+'</p></div>'+
            (row.status==='rejected'?reasonBox(row):'')+
            '<div class="actions">'+(row.status==='rejected'?'<button class="primary revise" data-submission data-edit="'+i+'">重新编辑</button>':'')+
            '<button data-view="'+i+'">查看投稿</button></div></article>'
          ).join('')+paging+'</section>';
          for(const button of ui.querySelectorAll('[data-view],[data-edit]'))button.onclick=()=>{
            listTop=shell.scrollTop;
            if(button.hasAttribute('data-edit'))compose(null,rows[Number(button.dataset.edit)],true);
            else detail(rows[Number(button.dataset.view)]);
          };
        }else if(filters.scope==='updates'){
          list.innerHTML='<div class="update-list">'+rows.map((row,i)=>{
            const plan=available.get(row.id);
            if(!plan)return '';
            const summary=updateSummary(plan);
            return '<article class="update-row">'+
              '<button class="image" data-view="'+i+'" '+(row.preview?'data-image="'+i+'"':'')+' aria-label="查看'+safe(row.title)+'">'+(row.preview?'':emptyArt)+'</button>'+
              '<div class="edition-body"><button class="text edition-name" data-view="'+i+'" title="'+safe(row.title)+'">'+safe(row.title)+'</button>'+
              '<div class="edition-meta"><b>'+versionRange(plan)+'</b><span>'+safe(summary)+'</span></div>'+
              '<p>'+safe(row.changeLog||plan.changeLog||'作者未填写本版说明')+'</p></div>'+
              '<button class="primary update-now" data-update="'+i+'">增量更新</button></article>';
          }).join('')+'</div>'+paging;
          for(const button of list.querySelectorAll('[data-view],[data-update]'))button.onclick=()=>{
            const auto=button.hasAttribute('data-update');
            listTop=shell.scrollTop;
            detail(rows[Number(auto?button.dataset.update:button.dataset.view)],'',auto);
          };
        }else{
          list.innerHTML='<div class="strip">'+rows.map(workTile).join('')+'</div>'+paging;
        }
        if(!restore)enter(list.firstElementChild,0,9);
        if(inQueue&&hasFilter)$('.reset').onclick=reset;
        if(pages>1)bindPages(list.querySelector('.pages'),filters.page,pages,n=>{filters.page=n;showList()});
        if(inQueue||filters.scope==='updates'){
          lazyArt(rows,id);
          if(restore)shell.scrollTop=listTop;
          return;
        }
        const strip=$('.strip');
        for(const tile of strip.querySelectorAll('.tile')){
          const row=rows[Number(tile.dataset.row)];
          const article=tile.parentElement;
          article.querySelector('[data-new-version]').hidden=!available.has(row.id);
          const by=article.querySelector('.author-link');
          if(by)by.onclick=()=>openAuthor(row);
          const caption=tile.querySelector('.caption');
          captionSizes.observe(caption);
          captionSizes.observe(caption.firstElementChild);
          bindStats(article.querySelector('.work-stats'),row);
          tile.onclick=()=>{
            listTop=shell.scrollTop;
            detail(row);
          };
        }
        strip.onkeydown=e=>{
          const tile=e.target.closest('.tile');
          if(!tile||!['ArrowLeft','ArrowRight'].includes(e.key))return;
          e.preventDefault();
          const item=tile.parentElement;
          const next=e.key==='ArrowLeft'?item.previousElementSibling:item.nextElementSibling;
          next?.querySelector('.tile')?.focus();
        };
        lazyArt(rows,id);
        if(restore)shell.scrollTop=listTop;
      }
      let requestNo=0;
      async function reload(allowCache=false){
        const n=++requestNo;
        observer?.disconnect();observer=null;
        stopCaptions();
        if(!allowCache){listTop=0;data=null}
        if(!inQueue){
          const label=sortFields.find(([key])=>key===sorting.sort)[1];
          const sortButton=$('.sort-toggle');
          sortButton.innerHTML=label+orderArrow(sorting.order);
          sortButton.setAttribute('aria-label','排序，按'+label+orderLabel(sorting.order));
          const summary=$('.summary');
          if(count||filters.q){
            if(!$('.reset'))summary.insertAdjacentHTML('beforeend','<button class="text reset">清除筛选 ×</button>');
            $('.reset').onclick=reset;
          }else $('.reset')?.remove();
          $('.work-count').textContent='';
          list.innerHTML=waiting('正在读取作品');
        }
        try{
          await identify();
          if(followTask)await followTask.catch(()=>{});
          if(id!==token||n!==requestNo)return;
          if(authorPage){
            if(!authorPage.profile){
              const p=await loadProfile(authorPage.id);
              if(id!==token||n!==requestNo)return;
              authorPage.profile=p;
            }
            if(!$('.profile-body'))renderProfile(authorPage.profile);
            authorPage.id=authorPage.profile.authorId;
          }
          const reused=allowCache&&data;
          const result=reused||await query();
          if(id!==token||n!==requestNo)return;
          if(!result.account||result.account.username!==account?.username){
            expireSession();return;
          }
          setAccount(result.account);
          if(!reused&&(!operations||operations!==result.operations))setOperations(result.operations);
          seedTiles(result.items);
          if(typeof result.selfAvatar==='string'){
            myProfile={nickname:account.nickname,avatar:result.selfAvatar};
            paintAccount();
          }else if(!myProfile&&!noticeAccepted){
            const version=identityVersion;
            loadProfile('').then(p=>{
              if(dialog.open&&version===identityVersion&&!myProfile){myProfile=p;paintAccount()}
            }).catch(()=>{});
          }
          if(!updateCheck)refreshVersions().catch(()=>{});
          data=result;
          if(!result.items.length&&filters.page>1){
            const last=remotePages(result.total,20);
            filters.page=last<filters.page?last:1;
            showList();return;
          }
          observer?.disconnect();
          exhibit(result.items,result.total);
          syncSubmissionButtons();
          if(!noticeAccepted)await showEntryNotice(()=>id===token&&n===requestNo);
        }catch(err){
          if(id!==token||n!==requestNo)return;
          if(authorPage&&!authorPage.profile){
            const fallback=$('.author-heading');
            fallback.innerHTML=authorPage.id?'':'<button type="button" class="profile-settings">账号设置</button>';
            if(!authorPage.id)$('.profile-settings').onclick=()=>openAccount();
          }
          if(!noticeAccepted){
            main.inert=false;
            for(const el of main.querySelectorAll('.heading,.tools,.rail-head'))el.inert=true;
          }
          const message=problem(err);
          const aboutConnection=/连接|网络|超时|服务未启动|端口/.test(message);
          list.innerHTML='<div class="zero problem"><div><h2>'+(aboutConnection?'作品库连接失败':'无法载入作品')+'</h2><p>'+safe(message)+'</p>'+
            '<button class="primary retry">'+refreshIcon+'重试</button>'+(count||filters.q?'<button class="text clear-result">清除筛选</button>':'')+'</div></div>';
          $('.retry').onclick=()=>{info=null;showList()};
          if($('.clear-result'))$('.clear-result').onclick=reset;
        }
      }
      reload(restore);
    }
    async function decorate(deck){
      try{
        await readCards();
        if(!deck?.isConnected)return;
        const candidates=catalog.map((c,i)=>({c,i})).filter(({c})=>!c.catalogHidden&&Number(c.rar??c.rarity)===4);
        const ids=['10244110','10264110','10124110'];
        Array.from(deck.children).forEach((el,i)=>{
          const pick=candidates.find(({c})=>String(c.id)===ids[i])||candidates[i];
          if(!pick)return;
          const img=new Image();img.alt='';
          img.onload=()=>{if(deck.isConnected)el.replaceChildren(img)};
          if(!window.mobileMods&&pick.c.art)img.src='card-hover-image?i='+pick.i+'&art='+encodeURIComponent(pick.c.art);
          else if(pick.c.image&&!pick.c.image.startsWith('Card/Header/'))img.src='https://atelier.invalid/thumb/'+encodeURIComponent(pick.c.image);
        });
      }catch{/* The decorative card backs also work without a local game. */}
    }
    function zoomVisual(node,title){
      if(closeZoom)return;
      const box=document.createElement('dialog');
      box.className='art-zoom';
      box.setAttribute('aria-label',title);
      box.innerHTML='<div><b>'+safe(title)+'</b><button type="button" class="text">关闭</button></div>';
      box.append(node.cloneNode(true));
      ui.append(box);
      const enlarged=box.lastElementChild;
      function origin(){
        const a=node.getBoundingClientRect(),b=enlarged.getBoundingClientRect();
        if(!a.width||!b.width||!a.height||!b.height)return 'scale(.96)';
        const x=a.left-b.left+(a.width-b.width)/2,y=a.top-b.top+(a.height-b.height)/2;
        const side=node.closest('.print-card');
        const angle=side&&!side.closest('.single')?(side.classList.contains('current')?9:-13):0;
        return 'translate('+x+'px,'+y+'px) rotate('+angle+'deg) scale('+Math.min(a.width/b.width,a.height/b.height)+')';
      }
      let closing=false;
      closeZoom=()=>{
        if(closing)return;
        closing=true;
        const anim=motion(enlarged,[{opacity:1,transform:'none'},{opacity:.2,transform:origin()}],160,0,'cubic-bezier(.4,0,.65,.45)');
        if(anim)anim.finished.then(()=>box.close(),()=>box.close());else box.close();
      };
      box.querySelector('button').onclick=closeZoom;
      box.onclick=e=>{if(e.target===box)closeZoom()};
      box.oncancel=e=>{e.preventDefault();closeZoom()};
      box.onclose=()=>{closeZoom=null;box.remove()};
      box.showModal();
      motion(enlarged,[{opacity:.45,transform:origin()},{opacity:1,transform:'none'}],370);
    }
    function printCard(meta,name,url,side){
      const node=document.createElement('button');
      node.className='print-card '+side;
      node.type='button';
      const title=(side==='original'?'原卡':'现卡')+' · '+name;
      node.setAttribute('aria-label','放大查看'+title);
      const valid=n=>n!=null&&Number.isFinite(Number(n));
      const stats=meta.typ!==1||[meta.attack,meta.health].every(valid);
      const framed=meta.frame&&valid(meta.cost)&&stats;
      const pip=(key,num)=>'<span class="pip '+key+'">'+Number(num)+'</span>';
      node.innerHTML='<span class="print-face'+(framed?'':' unframed')+'"><img class="painting" alt="">'+
        (framed?'<img class="rim" alt=""><span class="engraving" style="font-size:'+Math.min(6.8,62/Math.max(1,[...name].length))+'cqw">'+safe(name)+'</span>'+
          pip('cost',meta.cost)+(meta.typ===1?pip('atk',meta.attack)+pip('hp',meta.health):''):'')+'</span>';
      const face=node.firstChild,painting=face.querySelector('.painting');
      if(framed){
        const rim=face.querySelector('.rim');
        rim.onerror=()=>face.classList.add('unframed');
        rim.src=meta.frame;
      }
      node.onclick=()=>{if(painting.naturalWidth)zoomVisual(face,title)};
      painting.onerror=()=>{
        node.disabled=true;
        node.innerHTML='<span class="missing">'+(side==='original'?'原图不可用':'卡图不可用')+'</span>';
      };
      painting.src=url;
      return node;
    }
    // Only the portable recipe and a preview image leave the workshop server.
    // Resolve texture names locally, just like the editor's live preview.
    async function playFoil(meta,art,mode,face,canvas,alive){
      const mobile=!!window.mobileMods;
      if(mode.startsWith('custom:')){
        return FoilStudio.play(canvas,face,mode.replaceAll('\\/','/'),tex=>{
          if(!alive())throw Error('预览已关闭');
          if(!mobile)return 'foil-texture?'+new URLSearchParams({tex});
          const src=Atelier.foilTexture(tex);
          if(!src?.startsWith('data:image/'))throw Error('游戏缺少闪卡素材，请先下载完整资源。');
          return src;
        });
      }
      if(!/^(common(?::frost|:silk)?|original|[0-9]{7,12})$/.test(mode))throw Error('暂不支持这份闪卡配方');
      let material;
      if(mobile)material=JSON.parse(Atelier.foilPreview(art,mode));
      else{
        if(!Number.isInteger(meta.index))throw Error('请先读取这张卡的本地游戏资源');
        const res=await fetch('foil-preview?'+new URLSearchParams({i:meta.index,art,action:mode}));
        if(!res.ok)throw Error('当前区服缺少对应的闪卡素材');
        material=await res.json();
      }
      if(material.error)throw Error(material.error);
      if(!alive())return;
      const mask=material.mask?await loadPicture(material.mask):null;
      return {node:canvas,dispose:await foilWebGL(canvas,face,material,mask)};
    }
    async function openFoilPreview(item,local,meta,visuals,name,kind){
      if(closeZoom)return;
      const box=document.createElement('dialog');
      box.className='art-zoom foil-player';
      box.setAttribute('aria-label','闪卡预览');
      box.innerHTML='<div><b></b><button type="button" class="text">关闭</button></div>'+
        '<section aria-live="polite"></section><nav aria-label="切换闪卡" hidden></nav>';
      box.querySelector('b').textContent='闪卡预览 · '+name;
      const stage=box.querySelector('section'),nav=box.querySelector('nav');
      let sequence=0,dispose;
      const release=()=>{sequence++;dispose?.();dispose=null};
      const close=()=>{release();if(box.open)box.close()};
      closeZoom=close;
      box.querySelector('button').onclick=close;
      box.oncancel=e=>{e.preventDefault();close()};
      box.onclick=e=>{if(e.target===box)close()};
      box.onclose=()=>{release();if(closeZoom===close)closeZoom=null;box.remove()};
      ui.append(box);box.showModal();
      const showMessage=(text,retry)=>{
        stage.textContent=text;
        if(!retry)return;
        const button=document.createElement('button');
        button.textContent='重试';button.className='text';button.onclick=retry;
        stage.append(button);
      };
      const cardId=String(item.cardId);
      const choices=Object.entries(item.variantArt||{}).filter(([key])=>/^(before|after)[2-4]?$/.test(key));
      async function play(entry){
        release();
        const id=sequence,alive=()=>box.open&&box.isConnected&&sequence===id;
        for(const b of nav.children)b.setAttribute('aria-pressed',String(b.dataset.art===entry.art));
        showMessage('正在载入闪卡…');
        try{
          const v=entry.visual,key=entry.key;
          const url=local?v?.current:key?await preview(item,key):v?.original;
          if(!url)throw Error('未找到对应的卡面，请先读取本地游戏资源');
          if(!alive())return;
          const face=await loadPicture(url);
          if(!alive())return;
          const canvas=document.createElement('canvas');
          canvas.width=848;canvas.height=1024;
          const result=await playFoil(meta,entry.art,entry.mode,face,canvas,alive);
          if(!alive()){result?.dispose();return}
          dispose=result.dispose;
          const frame=printCard(meta,name,url,'current').firstChild;
          result.node.className='painting';
          frame.querySelector('.painting').replaceWith(result.node);
          stage.replaceChildren(frame);enter(frame,0,10);
        }catch(err){
          if(alive())showMessage(problem(err),()=>play(entry));
        }
      }
      async function load(){
        showMessage('正在读取闪卡配方…');
        try{
          const result=await call('foil',local?{cardId}:access(item));
          if(!box.open)return;
          if(String(result.cardId)!==cardId||!Array.isArray(result.effects))throw Error('闪卡与当前卡牌不匹配');
          const effects=[];
          for(const effect of result.effects){
            const art=String(effect.art);
            if(!/^[0-9]{7,12}$/.test(art)||typeof effect.mode!=='string'||effects.some(e=>e.art===art))continue;
            const visual=visuals.find(v=>String(v.art)===art&&['before','after'].includes(v.kind));
            const key=choices.find(([,id])=>String(id)===art)?.[0];
            const state=visual?.kind||key?.replace(/[2-4]$/,'')||(Number(art)%2?'after':'before');
            effects.push({art,mode:effect.mode,key,visual,state});
          }
          if(!effects.length){showMessage('这份模组没有可预览的闪卡配方');return}
          effects.sort((a,b)=>Number(a.state==='after')-Number(b.state==='after'));
          nav.replaceChildren();
          for(const entry of effects){
            const b=document.createElement('button');b.type='button';b.dataset.art=entry.art;
            const variants=effects.filter(e=>e.state===entry.state);
            b.textContent=labels[entry.state]+(variants.length>1?' · '+(variants.indexOf(entry)+1):'');
            b.onclick=()=>play(entry);nav.append(b);
          }
          nav.hidden=effects.length===1;
          const first=effects.find(e=>e.key===kind)||effects.find(e=>e.state===kind)||effects[0];
          if(nav.hidden)box.querySelector('b').textContent='闪卡预览 · '+name+' · '+labels[first.state];
          await play(first);
        }catch(err){if(box.open)showMessage(problem(err),load)}
      }
      await load();
    }
    function artName(group){return group?'异画 '+group:'原画'}
    function artMenu(parent,label,groups,initial,change,prefix=''){
      const options=[...new Set(groups)].sort((a,b)=>a-b);
      if(options.length<2&&!options[0])return null;
      const select=document.createElement('select');
      select.className='art-switch';
      select.setAttribute('aria-label',label);
      for(const group of options)select.add(new Option(prefix+artName(group),String(group)));
      select.value=String(initial);
      select.onchange=()=>change(Number(select.value));
      parent.append(select);
      return select;
    }
    // A preview key is a server ordinal, never a local style number.
    function previewGroups(visuals,variants,item,meta,local){
      const refs=Array.isArray(meta.fieldViews)?meta.fieldViews:[];
      const rows=visuals.filter(v=>['before','after','header','headerAfter'].includes(v.kind))
        .map(v=>({...v,group:v.variant||0,changed:local&&v.modified}));
      const known=new Set(rows.map(v=>v.group));
      const unknown=new Map();
      for(const k of variants){
        const match=/^(before|after|headerAfter|header)([2-4]?)$/.exec(k);
        if(!match)continue;
        const kind=match[1],art=item.variantArt?.[k];
        let row=rows.find(v=>v.kind===kind&&(art?String(v.art)===String(art):v.group===(Number(match[2]||1)-1)));
        if(!row){
          const evolved=kind==='after'||kind==='headerAfter';
          const ref=art&&refs.find(r=>String(evolved?r.after:r.before)===String(art));
          const related=art&&rows.find(v=>String(v.art)===String(art));
          let group=ref?.group??related?.group;
          if(group==null){
            const key=art?String(Number(art)-(evolved?1:0)):'ordinal-'+match[2];
            if(!unknown.has(key)){
              let next=Number(match[2]||1)-1;
              while(known.has(next))next++;
              unknown.set(key,next);known.add(next);
            }
            group=unknown.get(key);
          }
          rows.push(row={kind,art,group});
        }
        row.key=k;row.changed=true;
      }
      const changed=local?refs.filter(r=>r.values?.length===12&&r.defaults?.length===12&&r.values.some((x,i)=>Math.abs(x-r.defaults[i])>1e-6)):(item.fieldViews||[]);
      const focus=changed.map(r=>r.art?refs.find(f=>String(f.before)===String(r.art))?.group:r.group).find(n=>n!=null)??rows.find(v=>v.changed)?.group;
      return {rows,focus};
    }
    // Server "emblem" denotes the CRT path, not the mechanic. Resolve its
    // art against the local master. Old "faith" keys are profile avatars.
    function symbolRows(visuals,variants,item,local){
      const rows=visuals.filter(v=>v.kind==='emblem'||v.kind==='faith')
        .map(v=>({...v,group:v.variant||0,changed:local&&!!v.modified,url:local&&v.modified?v.current:v.original}));
      for(const key of variants){
        if(!/^emblem[2-4]?$/.test(key))continue;
        const art=item.variantArt?.[key];
        const row=art!=null?rows.find(v=>String(v.art)===String(art)):
          rows.length===1&&variants.filter(k=>/^emblem[2-4]?$/.test(k)).length===1?rows[0]:null;
        if(row){row.key=key;row.changed=true}
      }
      const changed=new Set(rows.filter(r=>r.changed).map(r=>r.kind));
      return rows.filter(r=>changed.has(r.kind)&&(r.url||r.key));
    }
    // A clip index is an address in the post, not an art number. Older posts
    // contain only media IDs. Match those to a single local bank, using the
    // PC bank ID as well when present. Never infer an edition from list order.
    function voiceEditions(tracks,sources){
      if(!Array.isArray(tracks))return [];
      const valid=n=>Number.isSafeInteger(n)&&n>=0&&n<=0xffffffff;
      const ids=values=>Array.isArray(values)?[...new Set(values.filter(valid))].sort((a,b)=>a-b):[];
      const byMedia=new Map(),byPair=new Map();
      function remember(map,key,source){
        if(!map.has(key))map.set(key,source);
        else if(map.get(key)!==source)map.set(key,null);
      }
      for(const bank of Array.isArray(sources)?sources:[]){
        const groups=ids(bank?.groups);
        if(!groups.length||!Array.isArray(bank.keys))continue;
        for(const key of bank.keys){
          if(!Array.isArray(key)||key.length!==2||!key.every(valid))continue;
          remember(byMedia,String(key[1]),groups);
          remember(byPair,key.join('/'),groups);
        }
      }
      return tracks.filter(t=>Number.isInteger(t?.index)&&t.index>=0&&t.index<1000).map(t=>{
        let groups=ids(t.groups);
        if(!groups.length&&valid(t.variant))groups=[t.variant];
        if(!groups.length)groups=(t.bank==null?byMedia.get(String(t.media)):byPair.get(t.bank+'/'+t.media))||[];
        return {...t,groups,edition:groups.join(',')||'unknown'};
      });
    }
    function voicePlayer(panel,item,tracks,local,focus){
      if(!panel)return;
      if(!Array.isArray(tracks)||!tracks.length){
        if(local){
          const note=document.createElement('p');
          note.className='samples';
          note.textContent='语音预览 · 未检测到可投稿的语音。如有替换，请先核对语音和原始备份。';
          panel.insertBefore(note,panel.querySelector(':scope > .feedback,:scope > .actions'));
          stopVoice=pauseOnly=>{if(!pauseOnly){note.remove();stopVoice=null}};
        }
        return;
      }
      const group=document.createElement('section');
      group.className='samples';
      group.innerHTML='<h3>语音试听 · '+tracks.length+' 段</h3><div><select aria-label="选择投稿语音"></select><button type="button" aria-pressed="false">播放</button></div><p role="status"></p>';
      const menu=group.querySelector('select'),button=group.querySelector('button'),message=group.lastChild;
      const choices=new Map(tracks.map(t=>[t.edition,t.groups]));
      const first=tracks.find(t=>t.edition===String(focus))||tracks.find(t=>t.groups.includes(focus))||tracks[0];
      function fill(selected){
        menu.replaceChildren();
        for(const track of tracks){
          if(track.edition!==selected)continue;
          const label='语音 '+String(menu.length+1).padStart(2,'0');
          menu.add(new Option(label+(track.media?' · '+track.media:''),String(track.index)));
        }
      }
      if(choices.size>1||!choices.has('0')){
        const picker=document.createElement('select');
        picker.className='art-switch';
        picker.setAttribute('aria-label','试听画版');
        for(const [key,groups] of [...choices].sort((a,b)=>(a[1][0]??Infinity)-(b[1][0]??Infinity))){
          const title=!groups.length?'画版未识别':(groups.length>1?'共用 · ':'')+groups.map(artName).join(' / ');
          picker.add(new Option(title,key));
        }
        picker.value=first.edition;
        picker.onchange=()=>{stop();fill(picker.value)};
        group.firstChild.append(picker);
      }
      fill(first.edition);
      if(!menu.length)return;
      const footer=panel.querySelector('.feedback,.actions');
      panel.insertBefore(group,footer?.parentElement===panel?footer:null);
      let player=null,request=0,playing=false;
      function stop(){
        request++;playing=false;
        if(player){
          player.onended=player.onerror=null;
          player.pause();player.removeAttribute('src');player.load();player=null;
        }
        button.setAttribute('aria-pressed','false');
        button.textContent='播放';message.textContent='';
      }
      stopVoice=(pauseOnly=false)=>{stop();if(!pauseOnly){group.remove();stopVoice=null}};
      menu.onchange=stop;
      button.onclick=async()=>{
        if(playing){stop();return}
        const current=++request;
        playing=true;message.textContent='';button.textContent='取消';
        button.setAttribute('aria-pressed','true');
        try{
          const params=local?{cardId:String(item.cardId)}:access(item);
          const {url}=await call('voice',{...params,index:Number(menu.value)});
          if(request!==current||!group.isConnected)return;
          if(!/^data:audio\/wav;base64,/.test(url)&&!/^https:\/\/atelier\.invalid\/workshop-voice\/[a-f0-9]{32}$/.test(url))throw Error('语音格式无效');
          player=new Audio();
          player.onended=stop;
          player.onerror=()=>{stop();message.textContent='语音播放失败，请重试'};
          player.src=url;
          await player.play();
          if(request===current)button.textContent='停止';
        }catch(err){
          if(current===request){stop();message.textContent=problem(err)}
        }
      };
    }
    function fieldMask(frame){
      // Android provides the frame only. Use the same connected opening as its editor.
      const canvas=document.createElement('canvas');
      canvas.width=canvas.height=256;
      const ctx=canvas.getContext('2d');
      ctx.drawImage(frame,0,0,256,256);
      const pixels=ctx.getImageData(0,0,256,256);
      const seen=new Uint8Array(65536),queue=new Int32Array(65536);
      let read=0,end=0;
      function push(i){
        if(i>=0&&i<65536&&!seen[i]&&pixels.data[4*i+3]<=8){seen[i]=1;queue[end++]=i}
      }
      push(128*256+128);
      while(read<end){
        const i=queue[read++];
        if(i%256)push(i-1);
        if(i%256!==255)push(i+1);
        push(i-256);push(i+256);
      }
      for(let i=0;i<seen.length;i++)pixels.data[4*i+3]=seen[i]*255;
      ctx.putImageData(pixels,0,0);
      return canvas;
    }
    function paintField(canvas,picture,uv,state,frame,mask){
      const ctx=canvas.getContext('2d');
      const [w,h,x,y]=uv.slice(state*4,state*4+4);
      if(!(w>0&&h>0))throw Error('无效取景范围');
      const [left,bottom,u,v]=state===2?[.012,.348,.974,.594]:[.065,.075,.868,.86];
      const box=state===2?[29,52,198,149]:[64,49,128,154];
      ctx.clearRect(0,0,256,256);
      ctx.drawImage(picture,(x+w*left)*picture.width,(1-y-h*(bottom+v))*picture.height,
        w*u*picture.width,h*v*picture.height,...(frame?box:[0,0,box[2],box[3]]));
      if(!frame)return;
      ctx.globalCompositeOperation='destination-in';
      ctx.drawImage(mask||fieldMask(frame),0,0,256,256);
      ctx.globalCompositeOperation='source-over';
      ctx.drawImage(frame,0,0,256,256);
    }
    function showFields(holder,item,meta,local,visuals,variants,focus,rows){
      const valid=a=>Array.isArray(a)&&a.length===12&&a.every(Number.isFinite);
      const references=Array.isArray(meta.fieldViews)?meta.fieldViews:[];
      const submitted=local?[]:(item.fieldViews||[]);
      const candidates=[];
      for(const f of submitted){
        const ref=references.find(r=>f.art?r.art===f.art:r.group===(f.group||0));
        candidates.push({...ref,...f,before:f.art||ref?.before,group:ref?.group??f.group});
      }
      for(const ref of references){
        if(candidates.some(c=>c.before===ref.before))continue;
        const modified=local?visuals.some(v=>v.modified&&['before','after'].includes(v.kind)&&(v.art===ref.before||v.art===ref.after)):
          variants.some(k=>/^(before|after)[2-4]?$/.test(k)&&
            (item.variantArt?.[k]?[ref.before,ref.after].includes(item.variantArt[k]):!ref.group));
        const changed=local&&valid(ref.values)&&valid(ref.defaults)&&ref.values.some((x,i)=>Math.abs(x-ref.defaults[i])>1e-6);
        if(modified||changed||valid(local?ref.values:ref.defaults)){
          candidates.push({...ref,values:local?ref.values:ref.defaults});
        }
      }
      if(!candidates.length)return;
      candidates.sort((a,b)=>Number(b.group===focus)-Number(a.group===focus));
      const section=document.createElement('section');
      section.className='battle-views';
      section.innerHTML='<h3>战场取景</h3><div class="battle-row"></div>';
      const row=section.lastChild;
      holder.prepend(section);
      const frames=new Map();
      function frameFor(state){
        if(!frames.has(state)){
          const spec=meta.fieldFrames?.[state];
          frames.set(state,spec?.frame?Promise.all([loadArt(spec.frame,true),spec.mask?loadArt(spec.mask,true):null]).catch(()=>[]):Promise.resolve([]));
        }
        return frames.get(state);
      }
      let epoch=0;
      function render(f){
        const generation=++epoch;
        row.replaceChildren();
        if(!valid(f.values)){row.textContent='未找到对应取景参数';return}
        const images=new Map();
        function picture(state){
          const kind=state?'after':'before',art=f[kind]||(state&&/^\d{1,14}$/.test(f.before)?String(Number(f.before)+1):null);
          if(!images.has(kind)){
            const v=visuals.find(v=>v.kind===kind&&(art?v.art===art:(v.variant||0)===(f.group||0)));
            const key=rows.find(r=>r.kind===kind&&(art?String(r.art)===String(art):r.group===f.group))?.key;
            const task=key?preview(item,key):Promise.resolve(local?v?.current:v?.original);
            images.set(kind,task.then(url=>loadArt(url,true)));
          }
          return images.get(kind);
        }
        ['常态','进化','超进化'].forEach(async(label,state)=>{
          const btn=document.createElement('button');
          btn.type='button';btn.disabled=true;
          btn.innerHTML='<canvas width="256" height="256"></canvas><span>'+label+'</span>';
          btn.setAttribute('aria-label','查看'+label+'取景');
          row.append(btn);
          try{
            const [img,[frame,mask]]=await Promise.all([picture(state),frameFor(state)]);
            if(!btn.isConnected||generation!==epoch)return;
            const cv=btn.firstChild;
            if(!frame){cv.width=state===2?198:128;cv.height=state===2?149:154}
            paintField(cv,img,f.values,state,frame,mask);
            const result=new Image();result.alt=label+'取景';result.src=cv.toDataURL();
            cv.replaceWith(result);
            if(!frame)btn.lastChild.textContent=label+' · 无框';
            btn.disabled=false;
            btn.onclick=()=>zoomVisual(result,label+'取景');
          }catch{
            if(btn.isConnected){btn.firstChild.remove();btn.lastChild.textContent=label+' · 暂不可用'}
          }
        });
      }
      if(candidates.length>1||candidates[0].group){
        const menu=document.createElement('select');
        menu.setAttribute('aria-label','战场取景卡面');
        candidates.forEach((c,i)=>menu.add(new Option(c.group===0?'原画':c.group?'异画 '+c.group:c.art||'卡面 '+(i+1),String(i))));
        menu.onchange=()=>render(candidates[menu.selectedIndex]);
        section.firstChild.append(menu);
      }
      render(candidates[0]);
    }
    // Workshop preview files are separate from the viewer's own installed mod.
    async function showcase(host,item,local=false,onOriginalName){
      stopVoice?.();
      const viewRoot=document.createElement('div');
      viewRoot.className='showcase';
      viewRoot.innerHTML=waiting('正在读取卡面');
      host.replaceChildren(viewRoot);
      const alive=()=>viewRoot.isConnected;
      const cardId=String(item.cardId);
      const voiceIndex=!local&&Array.isArray(item.voices)&&item.voices.length>0;
      let meta=await call('display',{cardId,local,voiceIndex}).catch(()=>null);
      if(!alive())return;
      if(!meta||String(meta.cardId)!==cardId)meta={};
      const visuals=Array.isArray(meta.visuals)?meta.visuals:[];
      const variants=local?[]:(item.variants||[]);
      const tracks=voiceEditions(local?meta.voices:item.voices,meta.voiceIndex);
      const currentName=String(item.cardName||meta.name||'');
      let originalName=(local&&item.alias)||meta.originalName;
      if(!originalName&&visuals.length){
        if(!catalog.length)await readCards().catch(()=>{});
        if(!alive())return;
        const c=catalog.find(c=>String(c.id)===cardId);
        originalName=c?.originalName||c?.original;
      }
      originalName=String(originalName||meta.name||currentName);
      onOriginalName?.(originalName);
      const extras=symbolRows(visuals,variants,item,local);
      const {rows:artRows,focus:artFocus}=previewGroups(visuals,variants,item,meta,local);
      // Keep explicit visual changes ahead of audio. A shared or unidentified
      // bank cannot by itself establish that an alternate painting was edited.
      const voiceFocus=tracks.find(t=>t.groups.length===1)?.groups[0];
      const focus=artFocus??extras.find(v=>v.changed)?.group??voiceFocus??0;
      voicePlayer(host.closest('.split').querySelector('.panel'),item,tracks,local,focus);
      const faces=artRows.filter(v=>v.kind==='before'||v.kind==='after');
      const hasCover=item.preview&&!faces.some(v=>v.key)&&(item.hasCover||!variants.length);
      if((hasCover||local&&item.cover)&&!faces.some(v=>!v.group&&v.kind==='before'))faces.push({group:0,kind:'before'});
      let active=faces.find(v=>v.changed)?.group??faces.find(v=>v.group===focus)?.group??faces[0]?.group??0;
      const states=['before','after'].filter(k=>faces.some(v=>v.kind===k));
      const preferred=()=>faces.find(v=>v.group===active&&v.changed)?.kind||faces.find(v=>v.group===active)?.kind;
      let selected=preferred();
      viewRoot.innerHTML='<div class="comparison-stage"><div class="deck"></div></div>'+
        (states.length>1?'<div class="variants">'+states.map(k=>'<button type="button" data-variant="'+k+'">'+labels[k]+'</button>').join('')+'</div>':'')+
        '<div class="supplements"></div>';
      const stage=viewRoot.firstChild,deck=stage.firstChild;
      const chips=viewRoot.querySelectorAll('[data-variant]');
      if(item.tags?.includes('闪卡')){
        const foil=document.createElement('button');
        foil.type='button';foil.className='view-foil';
        foil.innerHTML=glyph('M10 3c0 5-3 8-8 8 5 0 8 3 8 9 0-6 3-9 8-9-5 0-8-3-8-8ZM19 2v6m-3-3h6m-3 10v6m-3-3h6')+'查看闪卡';
        foil.onclick=()=>openFoilPreview(item,local,meta,visuals,currentName,
          viewRoot.querySelector('[data-variant][aria-pressed=true]')?.dataset.variant||selected);
        stage.append(foil);
      }
      let sequence=0;
      async function draw(kind){
        const n=++sequence;
        selected=kind;
        for(const chip of chips){
          chip.disabled=!faces.some(v=>v.group===active&&v.kind===chip.dataset.variant);
          chip.setAttribute('aria-pressed',String(chip.dataset.variant===kind));
        }
        if(chips.length)chips[0].parentNode.dataset.active=kind;
        const entry=faces.find(v=>v.group===active&&v.kind===kind);
        const original=entry?.hasBaseline===false?'':entry?.original;
        const remote=entry?.key||!active&&kind==='before'&&hasCover;
        const marker=kind==='after'?'进化后':'进化前';
        if(!deck.querySelector('.print-card'))deck.innerHTML=waiting('正在载入'+marker+'卡面');
        deck.setAttribute('aria-busy','true');
        try{
          const url=local?entry?.current||(!active&&kind==='before'?item.cover:''):
            remote?await preview(item,entry?.key||''):original;
          if(!alive()||n!==sequence)return;
          if(!url){deck.innerHTML=emptyArt;return}
          deck.className='deck';
          deck.replaceChildren();
          if(original)deck.append(printCard(meta,originalName,original,'original'));
          else deck.classList.add('single');
          deck.append(printCard(meta,currentName,url,'current'));
          for(const face of deck.querySelectorAll('.print-face')){
            const current=face.parentElement.classList.contains('current');
            const x=current?-13:13,tilt=current?-4:4;
            motion(face,[{opacity:.48,transform:'translate('+x+'px,12px) rotate('+tilt+'deg) scale(.96)'},
              {opacity:1,transform:'none'}],n===1?440:310,current?38:0);
          }
          if(!original)deck.insertAdjacentHTML('beforeend','<span class="mod-tag">现卡 · 暂无可核验的原图</span>');
          if(original)deck.insertAdjacentHTML('beforeend',(picker?'':'<span class="base-tag">原卡</span>')+'<span class="mod-tag">现卡</span>');
        }catch{
          if(!alive()||n!==sequence)return;
          deck.innerHTML=empty('卡面加载失败','<button type="button">重试</button>');
          deck.querySelector('button').onclick=()=>draw(kind);
        }finally{
          if(n===sequence)deck.removeAttribute('aria-busy');
        }
      }
      for(const chip of chips)chip.onclick=()=>draw(chip.dataset.variant);
      const picker=artMenu(stage,'原卡与现卡画版',faces.map(v=>v.group),active,g=>{
        active=g;
        draw(faces.some(v=>v.group===g&&v.kind===selected)?selected:preferred());
      },'原卡 · ');
      if(selected)draw(selected);
      else stage.hidden=true;
      const holder=viewRoot.querySelector('.supplements');
      for(const v of artRows)if(v.kind.startsWith('header'))extras.push({...v,url:local?v.current:v.original});
      showFields(holder,item,meta,local,visuals,variants,focus,artRows);
      for(const [title,types] of [['横幅',['header','headerAfter']],['纹章',['emblem']],['信仰',['faith']]]){
        const rows=types.flatMap(kind=>extras.filter(e=>e.kind===kind));
        if(!rows.length)continue;
        const group=document.createElement('section');
        group.className=types.length>1?'banners':'symbols';
        group.innerHTML='<h3>'+title+'</h3><div></div>';
        const block=group.lastChild;
        holder.append(group);
        const initial=rows.find(r=>r.changed)?.group??rows.find(r=>r.group===focus)?.group??rows[0].group;
        artMenu(group.firstChild,title+'画版',rows.map(r=>r.group),initial,banners);
        banners(initial);
        function banners(variant){
         block.replaceChildren();
         for(const row of rows){
          if(row.group!==variant)continue;
          const linked=types.length===1&&row.art&&!faces.some(f=>String(f.art)===String(row.art))&&!row.group&&faces.length;
          const edition=types.length>1?'':(linked?'关联图标 '+row.art:artName(row.group))+(row.changed?'':' · 未改动');
          const label=types.length>1?labels[row.kind]+'横幅':edition?edition+' · '+title:title;
          const btn=document.createElement('button');
          btn.type='button';
          btn.setAttribute('aria-label','放大查看'+label);
          if(types.length>1||edition){
            const caption=document.createElement('span');
            caption.textContent=types.length>1?labels[row.kind]:edition;
            btn.append(caption);
          }
          const picture=document.createElement('img');
          picture.alt=label;
          btn.append(picture);
          const img=btn.querySelector('img');
          block.append(btn);
          btn.onclick=()=>{if(img.naturalWidth)zoomVisual(img,label)};
          const fail=()=>{
            if(!btn.isConnected)return;
            btn.disabled=true;btn.textContent=label+'暂不可用';
          };
          img.onerror=fail;
          if(row.key)preview(item,row.key).then(url=>{if(alive()&&btn.isConnected)img.src=url}).catch(()=>{
            if(!alive())return;
            btn.textContent=label+'加载失败，重试';
            btn.onclick=()=>showcase(host,item,local,onOriginalName);
          });
          else img.src=row.url;
         }
        }
      }
      if(stage.hidden&&!holder.childElementCount){stage.innerHTML=emptyArt;stage.hidden=false}
    }
    function reasonBox(row) {
      return '<p class="review-reason"><b>退回原因</b>'+safe(row.reason)+'</p>';
    }
    function browseCards(row,localMode,select,onOriginalName){
      const host=$('.viewer');
      if(!bundled(row)){
        select(row);
        showcase(host,row,localMode,onOriginalName);
        return;
      }
      host.innerHTML='<nav class="members" aria-label="整合包卡牌">'+
        '<button type="button" aria-label="上一张" class="previous">'+arrow+'</button>'+
        '<label><span class="position" aria-live="polite"></span><select aria-label="切换卡牌"></select></label>'+
        '<button type="button" aria-label="下一张" class="next">'+arrow+'</button></nav><div class="member-art"></div>';
      const menu=$('.members select'),art=$('.member-art'),count=row.cards.length;
      row.cards.forEach((card,n)=>menu.add(new Option(card.cardName+' · '+card.cardId,String(n))));
      let index=0;
      function turn(n,dx=0){
        if((dx&&busy)||!host.isConnected||closeZoom)return;
        index=(n+count)%count;
        menu.selectedIndex=index;
        $('.members .position').textContent=(index+1)+' / '+count;
        const card=row.cards[index];
        const item=localMode?card:{...card,id:row.id,revision:row.revision,member:index};
        select(item);
        showcase(art,item,localMode);
        if(dx)enter(art,dx*20,0);
      }
      $('.members .previous').onclick=()=>turn(index-1,-1);
      $('.members .next').onclick=()=>turn(index+1,1);
      menu.onchange=()=>turn(menu.selectedIndex,Math.sign(menu.selectedIndex-index));
      main.onkeydown=e=>{
        if(e.target.closest('input,textarea,select,[contenteditable]')||e.altKey||e.ctrlKey||e.metaKey||closeZoom)return;
        const d=e.key==='ArrowLeft'?-1:e.key==='ArrowRight'?1:0;
        if(d){e.preventDefault();turn(index+d,d)}
      };
      let start=null;
      art.onpointerdown=e=>{
        start=e.pointerType!=='mouse'&&e.isPrimary&&e.target.closest('.comparison-stage')?
          {x:e.clientX,y:e.clientY,id:e.pointerId}:null;
      };
      art.onpointercancel=()=>{start=null};
      art.onpointerup=e=>{
        if(!start||start.id!==e.pointerId)return;
        const x=e.clientX-start.x,y=e.clientY-start.y;
        start=null;
        if(Math.abs(x)>44&&Math.abs(x)>Math.abs(y)*1.5){
          const d=x<0?1:-1;
          turn(index+d,d);
        }
      };
      turn(0);
    }
    function versionRange(plan){
      const versions=new Set();
      for(const [id,parts] of Object.entries(plan.selection))
        for(const part of parts)versions.add(plan.versions?.[id]?.[part]??plan.fromVersion);
      const range=versions.size>1?plan.fromVersion+'–'+Math.max(...versions):plan.fromVersion;
      return '第 '+range+' 版 → 第 '+plan.modVersion+' 版';
    }
    function updateSummary(plan){
      const parts=Object.values(plan.selection).flat(),n=Object.keys(plan.selection).length;
      return n+' 张卡 · '+parts.length+' 项（'+[...new Set(parts)].join('、')+'）';
    }
    function selectImport(row,button,checkConflict,submit){
      if(busy||drawerClose)return;
      const cards=bundled(row)?row.cards:[row],record=installed.get(row.id);
      const plan=available.get(row.id);
      const {d,close}=openDrawer(button,plan?'确认更新范围':bundled(row)?'整合包选装':'选择导入内容');
      const body=d.querySelector('section'),toggle=d.querySelector('.clear'),apply=d.querySelector('.apply');
      const prior=record?.selection,defaults=plan?.selection||(incomplete.has(row.id)?{}:prior);
      let manual=!plan;
      const unverified=plan&&Object.keys(plan.unknown).length;
      const selector=document.createElement('div');
      if(record){
        selector.className='update-prompt';
        selector.innerHTML=(plan?'<strong>'+versionRange(plan)+'</strong><p>'+safe(row.changeLog||plan.changeLog||'作者未填写本版说明')+'</p>':'')+
          '<p class="choice-hint"></p>'+
          '<button type="button" class="text prior-choice">'+(plan?'恢复增量选择':'恢复原选择')+'</button>'+
          (plan?'<button type="button" class="text manual-choice">自由选装</button>':'');
        body.append(selector);
      }
      const controls=cards.map(card=>{
        const key=String(card.cardId);
        const {blocked:unavailable,conflicts,localName}=checkConflict(card,record?.owners?.[key]);
        const parts=[...new Set(card.tags)];
        const selected=new Set(unavailable?[]:parts.filter(p=>!defaults||defaults[key]?.includes(p)));
        const field=document.createElement('div');
        field.className='install-member';
        field.innerHTML='<label><input type="checkbox"><b>'+safe(card.cardName)+'</b><small>'+safe(key)+'</small></label>'+
          '<div class="install-parts">'+parts.map(p=>'<button type="button">'+safe(p)+'</button>').join('')+'</div>';
        const check=field.querySelector('input'),buttons=[...field.querySelectorAll('button')];
        if(unavailable){
          field.classList.add('blocked-member');
          field.insertAdjacentHTML('beforeend','<p>已停用或存在冲突，请先在模组管理器中核对并启用。</p>');
          check.disabled=true;
          buttons.forEach(b=>b.disabled=true);
        }
        const allowed=part=>!unavailable&&(manual||defaults[key]?.includes(part));
        function all(on){
          selected.clear();
          if(on)parts.filter(allowed).forEach(p=>selected.add(p));
        }
        check.onchange=()=>{all(check.checked);paint()};
        function group(p){
          return window.mobileMods&&key==='10734120'&&isName(p)?parts.filter(isName):[p];
        }
        if(!unavailable&&group('卡名').length===2)
          field.insertAdjacentHTML('beforeend','<p class="paired-note">这张卡的卡名和召唤物需要一起选择。</p>');
        for(const p of selected)group(p).filter(allowed).forEach(v=>selected.add(v));
        for(const p of plan?.unknown[key]||[])group(p).forEach(v=>selected.delete(v));
        const initial=[...selected];
        if(plan)buttons.forEach((b,i)=>{
          const part=parts[i],version=record.versions?.[key]?.[part]??record.modVersion;
          const state=!prior?.[key]?.includes(part)?'未选装':group(part).some(p=>plan.unknown[key]?.includes(p))?'待核对':
            defaults[key]?.includes(part)?'第 '+version+' 版':'无变化';
          const label=document.createElement('small');
          label.textContent=state;
          b.append(label);
        });
        const warning=document.createElement('p');
        if(!unavailable&&conflicts.length){
          warning.className='install-impact';
          field.append(warning);
          buttons.forEach((b,i)=>{
            if(!conflicts.includes(parts[i]))return;
            b.classList.add('has-local-edit');
            const badge=document.createElement('small');
            badge.textContent='本地已改';
            b.append(badge);
          });
        }
        buttons.forEach((b,i)=>b.onclick=()=>{
          if(!allowed(parts[i]))return;
          const on=!selected.has(parts[i]);
          for(const part of group(parts[i]))on?selected.add(part):selected.delete(part);
          paint();
        });
        body.append(field);
        const overlaps=()=>conflicts.filter(p=>selected.has(p));
        return {key,selected,all,overlaps,
          skip(){for(const p of conflicts)group(p).forEach(v=>selected.delete(v))},
          restore(){selected.clear();initial.forEach(p=>selected.add(p))},paint(){
          const count=parts.filter(allowed).length;
          check.disabled=!count;
          check.checked=!!count&&selected.size===count;
          check.indeterminate=selected.size>0&&!check.checked;
          buttons.forEach((b,i)=>{
            b.disabled=!allowed(parts[i]);
            b.setAttribute('aria-pressed',String(selected.has(parts[i])));
          });
          if(conflicts.length){
            const active=overlaps();
            warning.hidden=!active.length;
            warning.textContent=active.length?'导入将覆盖「'+(localName||card.cardName)+'」的'+active.join('、')+'。':'';
          }
          return !count||check.checked;
        }};
      });
      const review=document.createElement('div');
      review.className='install-review';
      review.innerHTML='<label><input type="checkbox"><span></span></label><button type="button">跳过冲突</button>';
      const consent=review.querySelector('input'),skip=review.querySelector('button');
      body.after(review);
      skip.onclick=()=>{controls.forEach(c=>c.skip());paint()};
      consent.onchange=()=>{apply.disabled=!consent.checked};
      if(record)selector.querySelector('.prior-choice').onclick=()=>{
        manual=!plan;
        controls.forEach(c=>c.restore());paint();
      };
      if(plan)selector.querySelector('.manual-choice').onclick=()=>{
        manual=!manual;
        if(!manual)controls.forEach(c=>c.restore());
        paint();
      };
      let full;
      function paint(){
        if(record){
          selector.querySelector('.choice-hint').textContent=(manual?
            (plan?'可额外选装或重新下载任意项目。':incomplete.has(row.id)?'暂无增量清单，请手动选择要下载的项目。':'已勾选上次导入的内容。'):
            '只更新已安装且有变化的项目。'+(unverified?'部分旧版没有比对记录，待核对项请手动勾选。':''));
          if(plan)selector.querySelector('.manual-choice').textContent=manual?'返回增量更新':'自由选装';
        }
        full=controls.map(c=>c.paint()).every(Boolean);
        toggle.textContent=full?'清空选择':'全选';
        const count=controls.filter(c=>c.selected.size).length;
        const overlaps=controls.reduce((sum,c)=>sum+c.overlaps().length,0);
        review.hidden=!overlaps;
        // An acknowledgement never carries over to a different selection.
        consent.checked=false;
        review.querySelector('span').textContent='同意导入时覆盖 '+overlaps+' 项本地改动';
        apply.textContent=count?(manual?'下载所选':'下载更新')+(cards.length>1?' · '+count+' 张':''):'请选择内容';
        apply.disabled=!count||!!overlaps;
      }
      toggle.onclick=()=>{controls.forEach(c=>c.all(!full));paint()};
      apply.onclick=()=>{
        if(apply.disabled||(!review.hidden&&!consent.checked))return;
        const selection=Object.fromEntries(controls.filter(c=>c.selected.size).map(c=>[c.key,[...c.selected]]));
        if(!Object.keys(selection).length)return;
        close();submit(selection);
      };
      paint();d.showModal();
    }
    function reportWork(row,button,status,comment=null){
      if(busy||drawerClose)return;
      const {d,close}=openDrawer(button,comment?'举报评论':'举报作品');
      d.querySelector('.clear').remove();
      const body=d.querySelector('section'),apply=d.querySelector('.apply');
      const title=comment?comment.nickname+' · '+comment.body:row.title+' · 第 '+(row.modVersion||1)+' 版';
      const reasons=['色情低俗','暴力血腥','政治敏感','广告引流',...(comment?['辱骂骚扰','刷屏灌水']:['侵权搬运','恶意或损坏文件']),'其他'];
      const hint=comment?'可补充涉及的具体问题':'可注明涉及的卡牌、具体问题或出处';
      body.innerHTML='<p class="report-title">'+safe(title)+'</p>'+
        '<fieldset><legend>举报原因</legend>'+reasons
          .map(v=>'<button type="button" aria-pressed="false">'+v+'</button>').join('')+'</fieldset>'+
        '<label class="report-note">补充说明<textarea rows="4" maxlength="500" placeholder="'+hint+'" ></textarea></label>'+
        '<div class="feedback error" role="alert"></div>';
      const note=body.querySelector('textarea'),buttons=body.querySelectorAll('button');
      let category='';
      apply.textContent='提交举报';
      function validate(){apply.disabled=!category||(category==='其他'&&!note.value.trim())}
      note.oninput=validate;
      for(const b of buttons)b.onclick=()=>{
        category=b.textContent;
        for(const option of buttons)option.setAttribute('aria-pressed',String(option===b));
        note.placeholder=category==='其他'?'请填写举报原因':hint;
        validate();
      };
      apply.onclick=async()=>{
        if(busy||apply.disabled)return;
        busy=true;
        for(const el of d.querySelectorAll('button,textarea'))el.disabled=true;
        try{
          if(comment)await call('comments',{id:row.id,body:{op:'report',target:comment.id,category,detail:note.value.trim()}});
          else await call('report',{id:row.id,revision:row.revision,category,detail:note.value.trim()});
          status.classList.remove('error');
          status.textContent='举报已提交，等待审核。';
          button.disabled=true;
          button.textContent='已举报';
          close();
        }catch(err){
          body.querySelector('.feedback').textContent=problem(err);
          for(const el of d.querySelectorAll('button,textarea'))el.disabled=false;
        }finally{busy=false}
      };
      validate();d.showModal();
    }
    function discussion(row){
      const box=$('.discussion');
      const find=q=>box.querySelector(q);
      const smile=glyph('M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0M8 14q4 5 8 0M9 9v1m6-1v1');
      const thumb=glyph('M7 10v11H3V10h4l5-8c3 0 3 3 2 7h5c2 0 3 1 2 4l-2 6q-.5 2-3 2H7');
      const sync=glyph('M20 11a8 8 0 1 0-2 7M20 4v7h-7');
      const faces=Array.from('😀😂🥹😊😍🥰😎🤔😭😅🤣😳😇😋😴😮🤩🥳😤😢👍👎👏🙏🤝💪🎉🔥💯✨💖🌸');
      box.innerHTML='<div class="talk-head"><h2>评论<span>'+totalCount(row.comments)+'</span></h2><span class="talk-sent" role="status"></span>'+
        '<button class="talk-refresh" aria-label="刷新评论" title="刷新评论">'+sync+'</button></div>'+
        '<div class="talk-editor"><div class="talk-target" hidden><span></span><button aria-label="取消回复">取消回复</button></div>'+
        '<textarea rows="2" aria-label="评论内容" placeholder="说说这个模组的使用感受…"></textarea>'+
        '<div class="talk-bar"><button class="talk-face" aria-label="选择表情" aria-expanded="false">'+smile+'</button>'+
        '<span class="talk-size">0 / 500</span><button class="primary talk-send" disabled>发送</button></div>'+
        '<div class="talk-faces" hidden>'+faces.map(f=>'<button type="button">'+f+'</button>').join('')+'</div></div>'+
        '<p class="talk-message" role="status"></p><div class="talk-list" role="region" tabindex="0" aria-label="评论列表"></div>';
      const input=find('textarea'),send=find('.talk-send'),toggle=find('.talk-face'),facesBox=find('.talk-faces'),
        list=find('.talk-list'),target=find('.talk-target'),status=find('.talk-message');
      const request=body=>call('comments',{id:row.id,body});
      let replying=null,posting=false,epoch=0,posted=0;
      // Let the list and editor use native scrolling. Wheel over the fixed header
      // also belongs to this panel, including when the list has no overflow.
      box.addEventListener('wheel',e=>{
        if(e.ctrlKey||!e.deltaY)return;
        const area=e.target.closest('.talk-list,textarea,.talk-faces,.talk-message');
        if(area&&area.scrollHeight>area.clientHeight)return;
        e.preventDefault();
        list.scrollTop+=e.deltaY*(e.deltaMode===1?16:e.deltaMode===2?list.clientHeight:1);
      },{passive:false});
      const showError=e=>{status.textContent=problem(e);status.classList.add('error')};
      const clearMessage=()=>{status.textContent='';status.classList.remove('error');find('.talk-sent').textContent=''};
      function total(value){
        if(!Number.isSafeInteger(value)||value===row.comments)return;
        find('h2 span').textContent=value;
        updateStats(row,{comments:value});
        if(sorting.sort==='comments')data=null;
      }
      function validate(){
        const n=Array.from(input.value).length;
        find('.talk-size').textContent=n+' / 500';
        find('.talk-size').classList.toggle('error',n>500);
        send.disabled=posting||!input.value.trim()||n>500;
      }
      function picker(open){
        facesBox.hidden=!open;toggle.setAttribute('aria-expanded',String(open));
      }
      function replyTo(c){
        replying=c;target.hidden=!c;
        target.firstChild.textContent=c?'回复 '+c.nickname:'';
        send.textContent=c?'回复':'发送';
        if(c)input.focus({preventScroll:true});
      }
      target.lastChild.onclick=()=>replyTo(null);
      toggle.onclick=()=>picker(facesBox.hidden);
      facesBox.onclick=e=>{
        const b=e.target.closest('button');if(!b)return;
        input.setRangeText(b.textContent,input.selectionStart,input.selectionEnd,'end');
        input.focus({preventScroll:true});validate();
      };
      list.addEventListener('pointerdown',()=>picker(false));
      input.oninput=validate;
      input.onkeydown=e=>{
        if((e.ctrlKey||e.metaKey)&&e.key==='Enter'&&!e.isComposing){e.preventDefault();send.click()}
      };
      box.onkeydown=e=>{
        if(e.key==='Escape'&&!facesBox.hidden){e.preventDefault();e.stopPropagation();picker(false);toggle.focus()}
      };
      function render(c,avatars,root){
        const el=document.createElement('div');
        el.className='talk-item';
        el.dataset.comment=c.id;
        el.dataset.likes=c.likes||0;
        el.dataset.created=c.createdAt||0;
        if(c.removed){
          el.innerHTML='<p class="talk-removed">该评论已删除</p>';
        }else{
          const date=new Date(c.createdAt*1000);
          el.innerHTML='<button class="talk-user" aria-label="查看'+safe(c.nickname)+'的主页">'+
            portrait({nickname:c.nickname,avatar:avatars[c.authorId]})+'<span dir="auto">'+safe(c.nickname)+'</span></button>'+
            (c.creator?'<span class="talk-creator">作者</span>':'')+
            '<p class="talk-body" dir="auto">'+(root&&c.replyTo?'<span>回复 '+safe(c.replyTo)+'　</span>':'')+safe(c.body)+'</p>'+
            '<div class="talk-tools"><time title="'+safe(date.toLocaleString('zh-CN'))+'">'+(date.getFullYear()===new Date().getFullYear()?'':date.getFullYear()+'/')+
            (date.getMonth()+1)+'/'+date.getDate()+' '+date.toTimeString().slice(0,5)+'</time>'+
            '<button class="talk-like"></button><button class="talk-reply">回复</button><button class="talk-action">'+
            (c.mine?'删除':c.reported?'已举报':'举报')+'</button></div><div class="talk-result" role="status"></div>';
          el.querySelector('.talk-user').onclick=()=>openAuthor(row,true,c.authorId);
          const like=el.querySelector('.talk-like'),action=el.querySelector('.talk-action'),result=el.querySelector('.talk-result');
          function drawLike(){
            like.setAttribute('aria-pressed',String(c.liked));
            like.setAttribute('aria-label',(c.liked?'取消点赞':'点赞')+'，'+c.likes+' 赞');
            like.innerHTML=thumb+' '+countLabel(c.likes);
          }
          drawLike();
          like.onclick=async()=>{
            like.disabled=true;result.textContent='';
            try{
              const state=await request({op:'like',target:c.id,liked:!c.liked});
              c.liked=state.liked;c.likes=state.likes;drawLike();
              el.dataset.likes=c.likes;
              if(el.isConnected)place(el.parentElement,el);
            }catch(e){result.textContent=problem(e)}finally{like.disabled=false}
          };
          el.querySelector('.talk-reply').onclick=()=>!posting&&replyTo({...c,root:root||c.id});
          action.disabled=!!c.reported;
          action.onclick=()=>{
            if(posting)return;
            if(!c.mine){reportWork(row,action,result,c);return}
            const {d,close}=openDrawer(action,'删除评论');
            d.querySelector('.clear').remove();
            d.querySelector('section').textContent='确定删除这条评论吗？删除后无法恢复。';
            const yes=d.querySelector('.apply');
            yes.textContent='确认删除';
            yes.onclick=async()=>{
              yes.disabled=true;
              try{
                const state=await request({op:'delete',target:c.id});
                if(!box.isConnected)return;
                close();total(state.total);
                if(replying?.id===c.id)replyTo(null);
                reload();
              }catch(e){close();result.textContent=problem(e)}
            };
            d.showModal();
          };
        }
        if(!root){
          const replies=document.createElement('div');
          replies.className='talk-replies';replies.hidden=true;
          const expand=document.createElement('button');
          expand.dataset.count=c.replies;expand.className='talk-expand';expand.hidden=!c.replies;
          expand.textContent='展开 '+c.replies+' 条回复';
          expand.setAttribute('aria-expanded','false');
          expand.onclick=()=>{
            replies.hidden=!replies.hidden;
            expand.setAttribute('aria-expanded',String(!replies.hidden));
            expand.textContent=replies.hidden?'展开 '+expand.dataset.count+' 条回复':'收起回复';
            if(!replies.hidden&&!replies.childNodes.length)load(replies,c.id);
          };
          el.append(expand,replies);
        }
        return el;
      }
      function more(container,root,hint=document.createElement('button')){
        hint.className='talk-more';hint.disabled=false;
        hint.textContent=root?'更多回复':'加载更多评论';
        hint.onclick=()=>{hint.remove();load(container,root)};
        if(!hint.parentNode)container.append(hint);
      }
      // Merge newly sent rows and later pages without rebuilding open threads.
      function place(container,item,fresh=false){
        const next=Array.from(container.children).find(other=>{
          if(other===item)return false;
          if(!other.classList.contains('talk-item'))return true;
          const diff=Number(item.dataset.likes)-Number(other.dataset.likes);
          return diff>0||(!diff&&(fresh||Number(item.dataset.created)>Number(other.dataset.created)));
        })||null;
        if(item.parentNode===container&&item.nextElementSibling===next)return;
        const top=list.getBoundingClientRect().top;
        const anchor=fresh&&next&&next.getBoundingClientRect().top<top?next:null;
        const before=anchor?.getBoundingClientRect().top;
        container.insertBefore(item,next);
        if(anchor)list.scrollTop+=anchor.getBoundingClientRect().top-before;
      }
      async function load(container,root=''){
        const generation=epoch,atStart=posted;
        // A local zero-like post may still be behind unseen popular pages.
        const offset=container.querySelectorAll(':scope > .talk-item:not([data-pending])').length;
        const hint=document.createElement('button');
        hint.className='talk-more';hint.textContent='正在加载…';hint.disabled=true;
        container.append(hint);
        try{
          const res=await request({op:'list',target:root,offset});
          if(!hint.isConnected||generation!==epoch)return;
          if(atStart===posted)total(res.total);
          for(const c of res.items){
            if(!/^[a-f0-9]{32}$/.test(c.id))continue;
            const existing=container.querySelector('[data-comment="'+c.id+'"]');
            if(existing)delete existing.dataset.pending;
            else place(container,render(c,res.avatars||{},root));
          }
          if(res.more){
            more(container,root,hint);
          }else{
            hint.remove();
            if(!root&&!list.children.length)list.innerHTML='<p class="talk-empty">暂无评论</p>';
          }
        }catch(e){
          hint.textContent=problem(e)+' · 点击重试';hint.disabled=false;
          hint.onclick=()=>{hint.remove();load(container,root)};
        }
      }
      function reload(){
        if(posting)return;
        epoch++;list.replaceChildren();replyTo(null);clearMessage();return load(list);
      }
      function insertSent(res,parent,text){
        const thread=parent&&list.querySelector('[data-comment="'+parent.root+'"]');
        const dest=thread?thread.querySelector('.talk-replies'):list;
        const authorId=myProfile?.authorId||'';
        const item=render({id:res.id,body:text,nickname:account.nickname,authorId,
          createdAt:Date.now()/1000,mine:true,creator:!!row.mine,likes:0,liked:false,
          replies:0,replyTo:parent?.nickname},{[authorId]:myProfile?.avatar},parent?.root||'');
        list.querySelector('.talk-empty')?.remove();
        if(thread){
          const button=thread.querySelector('.talk-expand');
          if(Number(button.dataset.count)&&!dest.childNodes.length)more(dest,parent.root);
          button.dataset.count=Number(button.dataset.count)+1;
          button.hidden=dest.hidden=false;
          button.textContent='收起回复';button.setAttribute('aria-expanded','true');
        }
        if(dest.querySelector(':scope > .talk-more')&&!dest.querySelector(':scope > [data-likes="0"]:not([data-pending])')){
          item.dataset.pending='';
        }
        place(dest,item,true);
        enter(item,0,5);
      }
      find('.talk-refresh').onclick=reload;
      send.onclick=async()=>{
        if(posting||send.disabled)return;
        const parent=replying,text=input.value.trim();
        clearMessage();picker(false);posting=true;input.disabled=toggle.disabled=find('.talk-refresh').disabled=true;validate();
        try{
          const res=await request({op:'post',target:parent?.id||'',text});
          if(!box.isConnected)return;
          if(!res.ok||!/^[a-f0-9]{32}$/.test(res.id))throw Error('发送未确认，请刷新评论');
          posted++;total(res.total);input.value='';replyTo(null);
          if(!list.querySelector('[data-comment="'+res.id+'"]'))insertSent(res,parent,text);
          find('.talk-sent').textContent=parent?'回复已发送':'评论已发送';
        }catch(e){showError(e)}
        finally{posting=false;input.disabled=toggle.disabled=find('.talk-refresh').disabled=false;validate()}
      };
      reload();
    }
    function bindDetailAuthor(row){
      const button=$('.credit .author-link');
      if(!button)return;
      button.onclick=()=>openAuthor(row,true);
      const name=document.createElement('span');
      name.textContent=row.author;
      button.replaceChildren(name);
      const paint=p=>{
        button.querySelector('.portrait')?.remove();
        button.insertAdjacentHTML('afterbegin',portrait(p));
        const img=button.querySelector('img');
        if(img)img.onerror=()=>paint({nickname:row.author});
      };
      const known=authorPage?.profile?.authorId===row.authorId?authorPage.profile:row.mine?myProfile:null;
      paint(known||{nickname:row.author});
      if(!known){
        // A delayed profile must never replace the next work's portrait.
        loadProfile(row.authorId).then(p=>{
          if(button.isConnected)paint(p);
        }).catch(()=>{});
      }
    }
    function detail(row,notice='',autoUpdate=false) {
      editing=null;
      const match=row.platform===info.platform && row.server===info.server;
      const approved=row.status==='approved',rejected=row.status==='rejected';
      const removeText=approved?'下架':rejected?'删除投稿':'撤回投稿';
      const confirmation=approved?'下架后，其他人将无法下载。已下载的文件会保留。':
        rejected?'删除这条投稿和退回记录？本机模组会保留。':'撤回后，这份模组将退出审核队列。本机模组会保留。';
      const pack=bundled(row);
      const id=page('detail','<div class="crumb"><button class="text root">'+(authorPage?'作者主页':'卡牌创意工坊')+'</button><span>/</span>'+(pack?'整合包预览':'模组预览')+'</div>'+
        '<div class="split"><section class="viewer"></section><div class="detail-side"><article class="panel"><div class="eyebrow">'+stamp(row)+bundleMark(row)+reviewMark(row)+'</div>'+
        (pack?'<button class="detail-cover" type="button" aria-label="放大整合包封面" hidden><img alt="整合包封面"></button>':'')+
        '<h1>'+safe(row.title)+'</h1><div class="credit detail-credit">'+authorLink(row)+'<time>'+new Date(row.createdAt*1000).toLocaleDateString('zh-CN')+'</time></div>'+
        (approved?stats(row):'')+
        '<section class="version-info" aria-label="作品版本"><strong>第 '+safe(row.modVersion||1)+' 版</strong>'+
        (approved?'<span class="version-state"></span>':'')+
        (row.changeLog?'<p><b>更新说明</b> '+safe(row.changeLog)+'</p>':'')+'</section>'+
        '<dl><dt>对应卡牌</dt><dd class="member-name"></dd>'+
        '<dt>制作版本</dt><dd>影之工坊 '+safe(row.version)+'</dd><dt>改动项</dt><dd class="member-tags"></dd></dl>'+
        (row.description?'<p class="description">'+safe(row.description)+'</p>':'')+
        (rejected?reasonBox(row):'')+
        (row.mine&&(rejected||approved&&!row.updateStatus)?submissionStatus:'')+
        '<div class="actions">'+(approved?'<button class="primary get" aria-haspopup="dialog">'+downloadIcon+
        '<span class="get-label"></span></button><small class="package-size">整包 '+size(row.size)+'</small>':'')+
        (approved&&!row.mine?'<button class="text flag">举报</button>':'')+
        (approved&&row.mine?(row.updateStatus?'<small>'+(row.updateStatus==='pending'?'更新审核中':'更新已退回，请在待审核中修改')+'</small>':
          '<button class="text new-edition" data-submission>发布更新</button>'):'')+
        (row.mine&&rejected?'<button class="primary revise" data-submission>重新编辑</button>':'')+
        (row.mine?'<button class="text remove">'+removeText+'</button>':'')+'</div>'+
        (approved?'<div class="download-progress" hidden><progress aria-label="下载进度" max="1"></progress><div><span role="status"></span><small></small><button type="button" class="text cancel-download">取消下载</button></div></div>':'')+
        '<div class="feedback" role="status">'+safe(notice)+'</div>'+
        '<div class="confirm" hidden><p>'+confirmation+'</p><button class="keep">取消</button><button class="danger">确认'+removeText+'</button></div>'+
        '</article>'+(approved?'<section class="discussion" aria-label="评论区"></section>':'')+'</div></div><dialog class="drawer" hidden></dialog>');
      $('.root').onclick=()=>{if(!busy)showList(true)};
      paintOperations();
      bindDetailAuthor(row);
      if(approved){bindStats($('.panel .work-stats'),row);discussion(row)}
      if(pack){
        const button=$('.detail-cover'),img=button.firstChild;
        preview(row,'').then(url=>{
          if(id!==token)return;
          img.onload=()=>{button.hidden=false};
          img.src=url;
          button.onclick=()=>zoomVisual(img,'整合包封面');
        }).catch(()=>{});
      }
      browseCards(row,false,item=>{
        $('.member-name').innerHTML=safe(item.cardName)+' <small>'+safe(item.cardId)+'</small>';
        $('.member-tags').innerHTML=tags(item);
      });
      const status=$('.feedback');
      const get=$('.get'),getLabel=get?.innerHTML,meter=$('.download-progress');
      const resetDownload=()=>{
        get.innerHTML=getLabel;
        get.onclick=()=>chooseParts();
        status.textContent='';
        paintDetail?.();
      };
      if(approved){
        paintDetail=()=>{
          if(id!==token)return;
          const plan=available.get(row.id),record=installed.get(row.id);
          const version=$('.version-info');
          version.classList.toggle('has-update',!!plan);
          version.querySelector('strong').textContent=plan?versionRange(plan):'第 '+(row.modVersion||1)+' 版';
          version.querySelector('.version-state').textContent=plan?updateSummary(plan):record?'已导入':'';
          const label=get.querySelector('.get-label');
          const note=get.parentElement.querySelector('.package-size');
          if(note)note.textContent=plan?'仅下载勾选项':incomplete.has(row.id)?'缺少增量清单':'整包 '+size(row.size);
          if(label)label.textContent=plan?'增量更新':pack?'选择卡牌与内容':'选择导入内容';
        };
        paintDetail();
      }
      const cancel=meter?.querySelector('.cancel-download');
      let activeId='',cancelling=false;
      if(cancel)cancel.onclick=async()=>{
        if(!activeId||cancelling)return;
        const progressId=activeId;
        cancelling=cancel.disabled=true;
        cancel.textContent='正在取消…';
        try{
          // A fast click may arrive before the download registers on the host.
          while(progressId===activeId){
            const result=await call('cancel_download',{progressId});
            if(activeId!==progressId||result.cancelled)return;
            if(!result.missing){cancel.hidden=true;return}
            await new Promise(resolve=>setTimeout(resolve,100));
          }
        }catch(err){
          if(progressId===activeId){
            cancelling=cancel.disabled=false;
            cancel.textContent='取消下载';
            status.textContent=problem(err);
          }
        }
      };
      function report(state){
        if(cancelling||state.stage==='cancelled')return;
        cancel.hidden=state.stage==='convert';
        const bar=meter.firstChild,caption=meter.querySelector('span'),amount=meter.querySelector('small');
        const total=Number(state.total)||0;
        const received=Math.max(0,Number(state.received)||0);
        const label=state.stage==='prepare'?'正在准备所选内容':state.stage==='verify'?'正在校验文件':
          state.stage==='convert'?(match?'正在准备导入':'正在转换为'+origin(info)):'正在下载';
        if(caption.textContent!==label)caption.textContent=label;
        if(total>0){
          bar.max=total;
          bar.value=Math.min(total,received);
          const percent=Math.floor(100*bar.value/total);
          amount.textContent=(received?size(bar.value):'0 KB')+' / '+size(total)+' · '+percent+'%';
        }else{
          bar.removeAttribute('value');
          amount.textContent=received?size(received):'';
        }
        meter.hidden=false;
      }
      const run=async (action,selection)=>{
        if(busy || (action==='download'&&!approved))return;
        busy=true;
        const buttons=ui.querySelectorAll('.actions button,.confirm button');
        for(const button of buttons)button.disabled=true;
        status.classList.remove('error');
        status.textContent=action==='remove'?'正在'+removeText+'…':'';
        if(action==='download'){
          activeId=Array.from(crypto.getRandomValues(new Uint32Array(4)),n=>n.toString(16).padStart(8,'0')).join('');
          cancelling=cancel.disabled=false;
          cancel.textContent='取消下载';
          report({stage:'prepare'});
        }
        try {
          const {id,sha256,platform,server,size,cardId}=row;
          const params={id,sha256,platform,server,size,cardId,status:row.status};
          if(action==='download'&&pack)params.cardIds=row.cards.map(c=>String(c.cardId));
          if(action==='download')Object.assign(params,{targetPlatform:info.platform,targetServer:info.server,
            progressId:activeId,selection,revision:row.revision,modVersion:row.modVersion||1});
          const res=await call(action,params,action==='download'?report:null);
          if(action==='remove'){
            data=null;cache.clear();showList();
          }else {
            if(!res.cancelled&&res.counted!==false){
              updateStats(row,{downloads:totalCount(row.downloads)+1});
              if(sorting.sort==='downloads')data=null;
            }
            status.textContent=res.cancelled?'已取消下载':(res.message||'已放入「待导入」');
            if(res.inbox && !res.cancelled){
              get.textContent='查看待导入';
              get.onclick=()=>showInbox(resetDownload);
            }
            if(!res.cancelled && window.mobileMods)window.updateInbox?.();
          }
        }catch(err){status.classList.add('error');status.textContent=problem(err)}
        finally{
          activeId='';
          if(meter)meter.hidden=true;
          busy=false;
          for(const button of buttons)button.disabled=false;
          syncSubmissionButtons();
        }
      };
      async function chooseParts(requireUpdate=false){
        if(busy||get.disabled)return;
        get.disabled=true;
        try{
          await refreshVersions();
          if(id!==token)return;
          const plan=available.get(row.id);
          if(requireUpdate===true&&!plan){
            status.textContent='暂无可更新的选装内容，请重新检查。';return;
          }
          if(plan&&(plan.modVersion!==(row.modVersion||1)||(plan.sha256&&row.sha256&&plan.sha256!==row.sha256))){
            status.textContent='作品版本已变化，请返回并刷新列表。';
            data=null;
            return;
          }
          status.textContent='正在核对本机模组…';
          const readMobile=()=>call('inventory');
          let check;
          if(library.conflictInventory)check=conflictIndex(await library.conflictInventory(readMobile));
          else{
            // Legacy shelf hosts only expose the list of paused entries.
            const blocked=new Set(installed.has(row.id)&&library.updateBlocked?await library.updateBlocked(readMobile):[]);
            check=(card,owner)=>({blocked:blocked.has(String(owner??card.cardId)),conflicts:[]});
          }
          if(id!==token||!dialog.open)return;
          status.textContent='';
          selectImport(row,get,check,selection=>run('download',selection));
        }catch(err){
          if(id===token)status.textContent=problem(err);
        }finally{get.disabled=false}
      }
      if(approved){
        get.onclick=()=>chooseParts();
        if(autoUpdate)chooseParts(true);
      }
      const flag=$('.flag'),edition=$('.new-edition');
      if(flag)flag.onclick=()=>reportWork(row,flag,status);
      if(edition)edition.onclick=()=>{
        if(busy||paused())return;
        if(!match){status.textContent='请在'+origin(row)+'使用本机模组发布更新。';return}
        if(pack){
          updatingBundle=row;
          picked.clear();multi=true;draftPack={};keyword='';localFilters={};localTop=0;
          choose(false,true,true);
          return;
        }
        compose(null,row);
      };
      if(row.mine&&rejected)$('.revise').onclick=()=>{if(!busy)compose(null,row)};
      if(row.mine){
        $('.remove').onclick=()=>{$('.confirm').hidden=false;$('.remove').hidden=true;$('.keep').focus()};
        $('.keep').onclick=()=>{$('.confirm').hidden=true;$('.remove').hidden=false};
        $('.danger').onclick=()=>run('remove');
      }
    }
    let choicePage=0;
    async function choose(restore=false,force=false,initial=false){
      if(paused()){showList(true);return}
      if(!restore)choicePage=0;
      const pageSize=48;
      const paging=pageControls(true);
      const count=facetsCount(localFilters);
      const packLabel=()=>multi?'取消多选':layers+'多选发布整合包';
      const id=page('choose','<div class="heading"><h1>'+(updatingBundle?'更新整合包':'选择卡牌')+'</h1><span class="total"></span></div>'+
        '<div class="picker">'+field('搜索卡名、编号或改动')+buttons(count,true)+'</div><dialog class="drawer" aria-label="卡牌筛选" hidden></dialog>'+
        paging+'<section class="choices">'+waiting('正在读取本机模组')+'</section>'+paging+
        '<div class="pack-tools"><button class="multi primary" aria-pressed="'+multi+'">'+packLabel()+'</button>'+
        '<div class="pack-actions" hidden><strong aria-live="polite"></strong><button class="text clear-picks">清空</button><button class="primary prepare">下一步</button></div></div>');
      const input=$('.picker input');
      input.value=keyword;
      $('.refresh').onclick=()=>choose(false,true);
      if(window.mobileMods){
        const repair=document.createElement('button');
        repair.className='text';
        repair.textContent='找回遗漏的改动';
        repair.onclick=async()=>{
          if(repair.disabled||!window.confirm('将对照工坊原始备份与游戏文件，补录能确认归属的卡面和语音。不会改写游戏。继续吗？'))return;
          repair.disabled=true;repair.textContent='正在核对…';
          try{
            const {count}=await call('recoverInventory');
            if(id!==token)return;
            window.alert(count?'已补录 '+count+' 项资源，请核对再投稿。':'未找到可补录的资源。缺少原始备份时，请使用原素材重新保存。');
            choose(false,true);
          }catch(e){if(id===token){repair.disabled=false;repair.textContent='找回遗漏的改动';window.alert(problem(e))}}
        };
        $('.refresh').after(repair);
      }
      $('.tools-toggle').disabled=input.disabled=$('.multi').disabled=true;
      try{
        const [,rows]=await Promise.all([identify(),restore?local:getLocal(true)]);
        if(id!==token)return;
        if(force){catalog=[];byId.clear()}
        local=rows;
        if(local.length&&!window.mobileMods)await readCards().catch(()=>{});
        if(id!==token)return;
        $('.tools-toggle').disabled=input.disabled=false;
        const byKey=new Map(local.map(item=>[item.key,item]));
        const originals=new Set(updatingBundle?.cards.map(c=>String(c.cardId)));
        if(initial&&updatingBundle){
          const index=new Map(local.map(item=>[String(item.cardId),item.key]));
          for(const cardId of originals)if(index.has(cardId))picked.add(index.get(cardId));
        }
        for(const key of picked)if(!byKey.has(key))picked.delete(key);
        const dock=$('.pack-actions'),next=$('.prepare'),toggle=$('.multi');
        toggle.hidden=!!updatingBundle;
        toggle.disabled=!local.length&&!multi;
        function selection(){
          dock.parentElement.classList.toggle('selecting',multi);
          dock.hidden=!multi;
          const order=new Map([...picked].map((key,i)=>[key,i+1]));
          for(const b of ui.querySelectorAll('[data-choice]')){
            if(!multi){
              b.removeAttribute('aria-pressed');b.disabled=false;
              continue;
            }
            const n=order.get(local[Number(b.dataset.choice)].key);
            b.setAttribute('aria-pressed',String(!!n));
            b.querySelector('.pick-no').textContent=n||'';
            b.disabled=!n&&picked.size>=MAX_CARDS;
          }
          dock.querySelector('strong').textContent=picked.size===MAX_CARDS?'已选满 100 张':picked.size?'已选 '+picked.size+' 张':'至少选择 2 张';
          $('.clear-picks').disabled=!picked.size;
          const missing=updatingBundle&&![...picked].some(key=>originals.has(String(byKey.get(key)?.cardId)));
          if(missing)dock.querySelector('strong').textContent='至少保留 1 张原卡';
          next.disabled=picked.size<2||!!missing;
        }
        toggle.onclick=()=>{
          multi=!multi;picked.clear();draftPack=null;
          toggle.setAttribute('aria-pressed',String(multi));
          toggle.innerHTML=packLabel();
          selection();
        };
        $('.clear-picks').onclick=()=>{picked.clear();selection()};
        next.onclick=()=>{
          if(picked.size<2||busy)return;
          localTop=shell.scrollTop;
          const cards=[...picked].map(key=>byKey.get(key));
          compose({...cards[0],cards},updatingBundle);
        };
        const pagers=ui.querySelectorAll('.choice-paging');
        function turn(n){
          choicePage=n;draw();
          $('.choice-paging select').focus({preventScroll:true});
          shell.scrollTop=0;
        }
        function draw(){
          keyword=input.value;
          const matches=localMatches(localFilters,keyword);
          const pages=Math.ceil(matches.length/pageSize);
          choicePage=Math.max(0,Math.min(choicePage,pages-1));
          for(const p of pagers){
            p.hidden=pages<2;
            if(p.hidden)continue;
            bindPages(p,choicePage+1,pages,n=>turn(n-1));
          }
          const current=matches.slice(choicePage*pageSize,(choicePage+1)*pageSize);
          $('.total').textContent=matches.length+' 张';
          $('.choices').innerHTML=current.length?current.map(([x,i])=>
           '<button class="choice" data-choice="'+i+'"><img loading="lazy" decoding="async" crossorigin="anonymous" src="'+safe(localThumbnails.get(x.metadata)||x.cover)+'" alt=""><span><strong>'+safe(x.cardName)+'</strong><small>'+safe(x.cardId)+'</small>'+tags(x)+'</span>'+arrow+'<span class="pick-no" aria-hidden="true"></span></button>').join(''):
           empty(local.length?'没有符合条件的卡牌':'当前区服没有已启用的卡牌模组',local.length?'<button class="text reset">清空筛选</button>':'');
          if($('.reset'))$('.reset').onclick=()=>{keyword='';localFilters={};localTop=choicePage=0;choose(true)};
          for(const b of ui.querySelectorAll('[data-choice]')){
            const row=local[Number(b.dataset.choice)];
            rememberThumbnail(b.querySelector('img'),row.metadata);
            b.onclick=()=>{
              if(!multi){localTop=shell.scrollTop;compose(row);return}
              if(picked.has(row.key))picked.delete(row.key);
              else if(picked.size<MAX_CARDS)picked.add(row.key);
              selection();
            };
          }
          selection();
        }
        $('.tools-toggle').onclick=()=>filterDialog(true,()=>{localTop=choicePage=0;choose(true)});
        input.oninput=input.oncompositionend=e=>{
          if(e.isComposing||keyword===input.value)return;
          choicePage=0;draw();shell.scrollTop=0;
        };
        draw();
        if(restore)shell.scrollTop=localTop;
      }catch(err){
        if(id===token){$('.choices').innerHTML=empty(problem(err));$('.pack-tools').hidden=true}
      }
    }
    // Position is in output pixels, independent of WebView size, DPI and device rotation.
    function cropCover(img,previous,avatar=false){
      const w=avatar?192:COVER_WIDTH,h=avatar?192:COVER_HEIGHT;
      const fit=Math.max(w/img.naturalWidth,h/img.naturalHeight);
      const iw=img.naturalWidth*fit,ih=img.naturalHeight*fit;
      const box=document.createElement('dialog');
      const subject=avatar?'头像':'封面';
      box.className='cover-crop'+(avatar?' avatar-crop':'');
      box.setAttribute('aria-label',avatar?'裁切头像':'裁切整合包封面');
      box.innerHTML='<header><h2>裁切'+subject+'</h2><span>'+w+' × '+h+' px</span></header>'+
        '<div class="crop-mat"><div class="crop-frame" tabindex="0" autofocus aria-label="拖动图片或用方向键调整位置"></div></div>'+
        '<div class="crop-tools"><input type="range" aria-label="缩放'+subject+'" min="100" max="500" step="1"><output></output>'+
        '<button class="text crop-reset" type="button">重置</button></div>'+
        '<footer><button class="crop-cancel" type="button">取消</button><button class="primary crop-apply" type="button">确认裁切</button></footer>';
      const frame=box.querySelector('.crop-frame'),slider=box.querySelector('input'),label=box.querySelector('output');
      const mat=frame.parentElement,pointers=new Map();
      img.draggable=false;img.alt='';
      frame.append(img);
      let x,y,zoom;
      const clamp=(n,lo,hi)=>Math.max(lo,Math.min(hi,n));
      function draw(){
        x=clamp(x,w-iw*zoom,0);y=clamp(y,h-ih*zoom,0);
        img.style.width=iw*zoom/w*100+'%';
        img.style.left=x/w*100+'%';img.style.top=y/h*100+'%';
        slider.value=Math.round(zoom*100);
        label.textContent=slider.value+'%';
      }
      function reset(){
        zoom=1;x=(w-iw)/2;y=(h-ih)/2;draw();
      }
      function move(scale,atX=w/2,atY=h/2,dx=0,dy=0){
        const next=clamp(scale,1,5);
        x=atX+dx-(atX-x)*next/zoom;y=atY+dy-(atY-y)*next/zoom;
        zoom=next;draw();
      }
      function point(e){
        const r=frame.getBoundingClientRect();
        return {x:(e.clientX-r.left)*w/r.width,y:(e.clientY-r.top)*h/r.height};
      }
      function gesture(){
        const [a,b]=pointers.values();
        if(!b)return {...a,span:1};
        return {x:(a.x+b.x)/2,y:(a.y+b.y)/2,span:Math.max(1,Math.hypot(b.x-a.x,b.y-a.y))};
      }
      mat.onpointerdown=e=>{
        if(e.button!==0||pointers.size>=2)return;
        mat.setPointerCapture(e.pointerId);
        pointers.set(e.pointerId,point(e));
        mat.classList.add('moving');
      };
      mat.onpointermove=e=>{
        if(!pointers.has(e.pointerId))return;
        const a=gesture();
        pointers.set(e.pointerId,point(e));
        const b=gesture();
        move(zoom*b.span/a.span,a.x,a.y,b.x-a.x,b.y-a.y);
      };
      mat.onpointerup=mat.onpointercancel=mat.onlostpointercapture=e=>{
        pointers.delete(e.pointerId);
        if(!pointers.size)mat.classList.remove('moving');
      };
      mat.addEventListener('wheel',e=>{
        e.preventDefault();
        const p=point(e);
        move(zoom*Math.exp(-e.deltaY*(e.deltaMode ? .04 : .0015)),p.x,p.y);
      },{passive:false});
      frame.onkeydown=e=>{
        const dir={ArrowLeft:[-1,0],ArrowRight:[1,0],ArrowUp:[0,-1],ArrowDown:[0,1]}[e.key];
        if(!dir)return;
        e.preventDefault();
        const step=e.shiftKey?20:2;
        move(zoom,w/2,h/2,dir[0]*step,dir[1]*step);
      };
      slider.oninput=()=>move(Number(slider.value)/100);
      box.querySelector('.crop-reset').onclick=reset;
      if(previous){({x,y,zoom}=previous);draw()}else reset();
      ui.append(box);
      return new Promise((resolve,reject)=>{
        function finish(value,error){
          if(closeZoom!==cancel)return;
          closeZoom=null;
          box.onclose=null;box.close();box.remove();
          if(error)reject(error);else resolve(value);
        }
        const cancel=()=>finish(null);
        closeZoom=cancel;
        box.oncancel=e=>{e.preventDefault();cancel()};
        box.onclose=box.querySelector('.crop-cancel').onclick=cancel;
        box.querySelector('.crop-apply').onclick=()=>{
          try{
            const canvas=document.createElement('canvas');
            canvas.width=w;canvas.height=h;
            const ctx=canvas.getContext('2d',{alpha:false});
            ctx.fillStyle='#fff';ctx.fillRect(0,0,w,h);
            ctx.imageSmoothingQuality='high';
            ctx.drawImage(img,x,y,iw*zoom,ih*zoom);
            finish({preview:encodeCover(canvas,avatar),crop:{x,y,zoom}});
          }catch(error){finish(null,error)}
        };
        try{box.showModal()}catch(error){finish(null,error)}
      });
    }
    function compose(card,original=null,fromList=false) {
      if(!operations||paused())return;
      const updating=original?.status==='approved';
      if(original&&(!original.mine||(!updating&&original.status!=='rejected')))return;
      editing=original?{row:original,fromList}:null;
      const source=card||original;
      const pack=bundled(source);
      const draft=pack&&(!original||updating)?(draftPack??={}):{};
      const defaultName=pack?Array.from(source.cardName).slice(0,77).join('')+'整合包':modTitle(source);
      const canReplace=original&&original.platform===info.platform&&original.server===info.server;
      if(!account)return;
      const id=page('compose','<div class="crumb"><button class="text root">'+(updatingBundle?'更新整合包':original?(fromList?'待审核':'模组预览'):'选择卡牌')+'</button><span>/</span>'+(updating?'发布更新':original?'重新编辑':'发布模组')+'</div>'+
        '<div class="split"><section class="viewer"></section>'+
        '<form class="panel editor"><div class="eyebrow">'+stamp(original||info)+bundleMark(source)+'</div><h1>'+safe(source.cardName)+'</h1><p class="credit"><span class="member-id">'+safe(source.cardId)+'</span> · 影之工坊 <span class="version">'+safe((original||info).version)+'</span></p>'+
        (updating?'<div class="version-info">更新至第 '+safe((original.modVersion||1)+1)+' 版 · 审核通过后替换旧版</div>':original?reasonBox(original):'')+
        '<div class="changes"><span>改动项</span>'+tags(source)+'</div>'+
        (original?'<div class="revision-file"><strong>沿用原投稿文件</strong>'+(canReplace?'<button class="text replace" type="button">改用本机新版</button>':'<span>请在'+origin(original)+'更换文件</span>')+'</div>':'')+
        (pack?'<div class="cover-field"><div class="cover-row"><button type="button" class="cover-pick"><span class="cover-slot">'+publishIcon+'</span><span>整合包封面 <em>必填</em><small>上传封面</small></span></button><button type="button" class="text recrop" hidden>调整裁切</button></div><input hidden class="cover-file" type="file" accept="image/*"><p role="status"></p></div>':'')+
        '<label>'+(pack?'整合包名称':'模组名称')+'<input name="title" required maxlength="80" value="'+safe(original?original.title:(draft.title??defaultName))+'"></label>'+
        '<label>作者昵称<input name="author" readonly value="'+safe(account.nickname)+'"></label>'+
        (updating||original?.updateId?'<label>更新说明<textarea name="changeLog" required rows="3" maxlength="500" placeholder="本次修改了哪些内容？"></textarea></label>':'')+
        '<label>作品说明<textarea name="description" rows="3" maxlength="1500" placeholder="选填"></textarea></label>'+
        submissionStatus+'<div class="feedback" role="status"></div><div class="actions"><button type="submit" class="primary" data-submission>'+publishIcon+(original?'重新提交审核':'提交审核')+'</button></div></form></div>');
      $('.root').onclick=back;
      paintOperations();
      const form=$('form'),status=$('.feedback');
      form.elements.description.value=original?.description||draft.description||'';
      if(form.elements.changeLog&&!updating)form.elements.changeLog.value=original.changeLog||'';
      const titleField=form.elements.namedItem('title');
      if(updatingBundle)for(const k of ['title','description','changeLog']){
        if(draft[k]!==undefined)form.elements.namedItem(k).value=draft[k];
      }
      let edited=false;
      titleField.oninput=()=>{edited=true};
      let reading=false;
      if(pack){
        const pick=$('.cover-pick'),file=$('.cover-file'),slot=$('.cover-slot'),hint=$('.cover-field p'),recrop=$('.recrop');
        const showCover=url=>{
          if(id!==token)return;
          const img=new Image();img.alt='封面预览';img.src=url;
          slot.replaceChildren(img);
          pick.querySelector('small').textContent='更换封面';
          recrop.hidden=false;
        };
        if(draft.preview)showCover(draft.preview);
        else if(original)preview(original,'').then(url=>{if(!draft.preview)showCover(url)}).catch(()=>{
          if(id===token&&!draft.preview)hint.textContent='原封面暂时无法预览，可沿用或重新选择';
        });
        pick.onclick=()=>file.click();
        file.onchange=()=>{
          const image=file.files?.[0];file.value='';
          if(image)editCover(image);
        };
        recrop.onclick=()=>editCover(draft.source||slot.querySelector('img')?.src,draft.crop);
        async function editCover(source,previous){
          if(!source||busy||reading||closeZoom||id!==token)return;
          reading=true;pick.disabled=recrop.disabled=true;hint.textContent='正在读取封面…';
          let url;
          try{
            if(typeof source!=='string'){
              if(!/^image\/(png|jpe?g|webp|bmp|avif)$/i.test(source.type)&&!(!source.type&&/\.(png|jpe?g|webp|bmp|avif)$/i.test(source.name)))throw Error();
              url=URL.createObjectURL(source);
            }
            const img=new Image();
            img.src=url||source;
            await img.decode();
            hint.textContent='';
            if(id!==token)return;
            const result=await cropCover(img,previous);
            if(!result||id!==token)return;
            Object.assign(draft,result,{source});
            showCover(draft.preview);
            status.textContent='';
          }catch{hint.textContent='封面读取失败，请重新选择 JPG、PNG 或 WebP 图片'}
          finally{
            if(url)URL.revokeObjectURL(url);
            reading=false;pick.disabled=recrop.disabled=busy;
          }
        }
        if(!original||updating)form.oninput=e=>{
          if(e.target.name)draft[e.target.name]=e.target.value;
        };
      }
      function paint(){
        $('.version').textContent=card?info.version:original.version;
        if(original){
          $('.revision-file strong').textContent=card?'已选本机新版':'沿用原投稿文件';
          if(canReplace)$('.replace').textContent=card?'恢复原投稿文件':'改用本机新版';
          if(updating){
            $('.revision-file strong').textContent=card?'已选本机新版':'需要本机模组';
            $('.replace').textContent=pack?'更改选卡':'重新读取';
          }
        }
        browseCards(card||original,!!card,item=>{
          $('.editor h1').textContent=item.cardName;
          $('.member-id').textContent=item.cardId;
          $('.changes .tags').outerHTML=tags(item);
        },name=>{
          if(!pack&&!original&&!edited)titleField.value=modTitle(card,name);
        });
      }
      paint();
      const buttons=form.querySelectorAll('button');
      function lock(value){
        busy=value;
        for(const button of buttons)button.disabled=value;
        syncSubmissionButtons();
      }
      if(canReplace)$('.replace').onclick=async()=>{
        if(busy)return;
        if(updatingBundle){choose(true);return}
        status.textContent='';
        if(card&&!updating){card=null;paint();return}
        if(updating)card=null;
        lock(true);
        status.textContent='正在读取本机模组…';
        try{
          const rows=await getLocal(true);
          if(token!==id)return;
          const lookup=new Map(rows.map(item=>[String(item.cardId),item]));
          const cards=(pack?original.cards:[original]).map(c=>{
            const current=lookup.get(String(c.cardId));
            if(!current)throw Error('未找到「'+c.cardName+'」的已启用模组，请先在本机保存并启用修改。');
            return current;
          });
          card=pack?{...cards[0],cards}:cards[0];
          status.textContent='';
          paint();
        }catch(err){status.textContent=problem(err)}
        finally{lock(false)}
      };
      if(updating&&!card)$('.replace').click();
      form.onsubmit=async e=>{
        e.preventDefault();
        if(busy||paused())return;
        if(reading){status.textContent='正在处理封面，请稍候';return}
        if(pack&&!original&&!draft.preview){
          status.textContent='请先上传整合包封面';$('.cover-pick').focus();return;
        }
        const input=Object.fromEntries(new FormData(form));
        for(const k of Object.keys(input))input[k]=input[k].trim();
        if(updating&&!card){status.textContent='请先读取对应的本机模组';return}
        if(form.elements.changeLog&&!input.changeLog){status.textContent='请填写更新说明';return}
        if(!input.author||!input.title){status.textContent='请填写模组名称和作者昵称';return;}
        if([...input.title].length>80){status.textContent='模组名称最多 80 字，请缩短后再提交';titleField.focus();return;}
        lock(true);
        status.textContent=card?'正在打包并提交审核…':'正在重新提交审核…';
        try {
          let result;
          if(card){
            const chosen=pack?card.cards:[card];
            const fresh=new Map((await getLocal(true)).map(x=>[String(x.cardId),x]));
            if(token!==id)return;
            const previous=new Map((original?.cards||[original]).filter(Boolean).map(x=>[String(x.cardId),x]));
            const removed=[];
            for(const item of chosen){
              const now=fresh.get(String(item.cardId));
              if(!now||now.key!==item.key||now.tags.length!==item.tags.length||item.tags.some(t=>!now.tags.includes(t)))
                throw Error('「'+item.cardName+'」的改动已变化，请重新选卡。');
              const missing=previous.get(String(item.cardId))?.tags?.filter(t=>!now.tags.includes(t));
              if(missing?.length)removed.push(item.cardName+'（'+missing.join('、')+'）');
            }
            if(removed.length&&!window.confirm('以下改动在本机没有检测到，新版将不包含这些内容。\n'+removed.join('\n')+'\n仍要提交吗？'))return;
            const {key,cardId,cardName,tags}=card;
            const preview=pack?draft.preview||'':await coverData(card.cover).catch(()=>'');
            const members=pack?{cards:card.cards.map(({key,cardId})=>({key:String(key),cardId:String(cardId)}))}:{};
            const target=updating?{updateId:original.id,revision:original.revision}:original?{resubmitId:original.id,revision:original.revision}:{};
            result=await call('publish',{key,cardId,cardName,tags,preview,server:info.server,...members,...input,...target});
          }else{
            const cover=pack?{bundle:true,preview:draft.preview||''}:{};
            result=await call('resubmit',{id:original.id,revision:original.revision,...input,...cover});
          }
          const {item,duplicate}=result;
          if(!item?.mine||!knownStatus(item.status)||(updating?(item.updateId!==original.id||item.status!=='pending'):
             original&&(item.id!==original.id||item.status!=='pending'||item.revision<=original.revision)))
            throw Error('未收到新的审核状态，请在「待审核」中刷新确认。');
          if(token!==id)return;
          authorPage=null;
          cache.clear();data=null;listTop=0;selectedFilters={};draftPack=null;updatingBundle=null;picked.clear();
          workKind='';
          Object.assign(filters,{q:'',platform:'',server:'',scope:item.status==='approved'?'published':'queue',page:1});
          detail(item,duplicate?'已提交过这份模组，已打开原投稿。':original?'已重新提交，等待审核。':'已提交，审核通过后才会公开。');
        } catch(err){
          const message=problem(err);
          if(token===id&&message.includes('暂停投稿')){
            // A manager can pause while this draft is open. Keep edits in place,
            // block repeat submissions, and recheck only the empty filtered list.
            status.textContent='';
            setOperations({...operations,now:serverTime(),submissionsOpen:false,resumeAt:0,reason:message});
            refreshOperations();
          }else status.textContent=message;
        }
        finally{lock(false)}
      };
    }
    openAccount();
  }
  return {open,reply,progress,checkUpdates,invalidateUpdates,conflictIndex,clearTiles:()=>publicTiles.clear(),refreshInbox:changed=>active?.refreshInbox(changed),back:()=>active?.back()||false};
})();
